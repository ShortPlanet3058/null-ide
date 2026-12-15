//! Changing the text: edits and undo steps, typing, deleting, new lines, lists, tabs, the clipboard, and the twin on the other side.

use super::*;

/// Undo and redo: the steps back and forward, and the last edit (what joins the next one to its step).
pub(super) struct History {
    pub(super) undo: Vec<Snapshot>,
    pub(super) redo: Vec<Snapshot>,
    /// The last edit, for grouping undo steps: its kind, when, and where the caret ended.
    pub(super) last_edit: Option<(EditKind, Instant, usize)>,
}

impl Editor {
    pub(super) fn record_undo(&mut self, kind: EditKind) {
        // A command run on every cursor is a single undo step.
        if self.batch.as_ref().is_some_and(|b| b.recorded) {
            return;
        }
        let now = Instant::now();
        let grouped = matches!(self.history.last_edit, Some((last, at, _)) if last == kind && kind != EditKind::Other && now - at < UNDO_GROUP);
        if !grouped {
            let (selection, extra) = match &mut self.batch {
                Some(batch) => (batch.before[0], batch.before[1..].to_vec()),
                None => (self.selection, self.extra.iter().map(|c| c.selection).collect()),
            };
            self.history.undo.push(Snapshot {
                text: self.buffer.rope().clone(),
                version: self.buffer.version(),
                selection,
                extra,
            });
            if self.history.undo.len() > 1000 {
                self.history.undo.remove(0);
            }
        }
        self.history.redo.clear();
        self.history.last_edit = Some((kind, now, self.selection.head));
        if let Some(batch) = &mut self.batch {
            batch.recorded = true;
        }
    }

    pub(super) fn edit(&mut self, range: Range<usize>, text: &str, kind: EditKind, cx: &mut Context<Self>) {
        if self.view_only {
            return;
        }
        if kind == EditKind::Other {
            self.close_completion(cx);
        }
        if self.starts_undo_step(&range, text, kind) {
            self.history.last_edit = None;
        }
        // Typing in a tag's name types in its pair's too.
        let linked = matches!(kind, EditKind::Typing | EditKind::Deleting).then(|| self.linked_tag(&range)).flatten();
        self.record_undo(kind);
        self.repeat_before_edit(&range, text, kind);
        self.vim_before_edit(&range, text.chars().count());
        let mut end = self.buffer.replace(range.clone(), text);
        if let Some(linked) = linked {
            end = self.mirror_tag(linked, range.clone(), end - range.start, end);
        }
        if let Some((_, _, caret)) = &mut self.history.last_edit
            && self.batch.is_none()
        {
            *caret = end;
        }
        self.selection = Selection::caret(end);
        self.marked = None;
        self.goal_column = None;
        self.text_changed(cx);
        self.repeat_shown_when_settled(cx);
        cx.emit(EditorEvent::Edited);
        self.touch(cx);
    }

    /// Whether this edit starts a new undo step even right after another of its kind:
    /// undo takes back a word at a time, and never more than one place's typing.
    fn starts_undo_step(&self, range: &Range<usize>, text: &str, kind: EditKind) -> bool {
        let Some((last, _, caret)) = self.history.last_edit else { return false };
        if last != kind || kind == EditKind::Other {
            return false;
        }
        // Typing somewhere else (with several cursors, every cursor moves: skip that).
        let elsewhere = self.batch.is_none() && range.start != caret && range.end != caret;
        // A new line, or a new word after a space.
        let new_line = text.contains('\n');
        let new_word = kind == EditKind::Typing
            && text.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_')
            && range.start > 0
            && self.buffer.char_at(range.start - 1).is_some_and(char::is_whitespace);
        elsewhere || new_line || new_word
    }

    pub(super) fn delete_or(&mut self, range: impl FnOnce(&Self) -> Range<usize>, cx: &mut Context<Self>) {
        let range = if self.selection.is_empty() { range(self) } else { self.selection.range() };
        if !range.is_empty() {
            self.edit(range, "", EditKind::Deleting, cx);
            self.completion_after_delete(cx);
        }
    }

    pub(super) fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            if this.empty_pair_around_caret(cx) {
                let head = this.selection.head;
                return this.edit(head - 1..head + 1, "", EditKind::Deleting, cx);
            }
            this.delete_or(
                |this| {
                    let head = this.selection.head;
                    let (line, col) = this.buffer.point(head);
                    let before = this.buffer.line_text(line).chars().take(col).collect::<String>();
                    let width = this.style.indent.width();
                    if col > 0 && before.chars().all(|c| c == ' ') && this.style.indent != IndentStyle::Tabs {
                        let stop = (col - 1) / width * width;
                        return head - (col - stop)..head;
                    }
                    this.left_of(head)..head
                },
                cx,
            );
        });
    }

    pub(super) fn backspace_word(&mut self, _: &BackspaceWord, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.delete_or(|this| this.word_left_of(this.selection.head)..this.selection.head, cx);
        });
    }

    pub(super) fn backspace_line(&mut self, _: &BackspaceLine, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.delete_or(
                |this| {
                    let (line, _) = this.caret_point();
                    this.buffer.line_to_char(line)..this.selection.head
                },
                cx,
            );
        });
    }

    pub(super) fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.delete_or(|this| this.selection.head..this.right_of(this.selection.head), cx);
        });
    }

    pub(super) fn delete_word(&mut self, _: &DeleteWord, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.delete_or(|this| this.selection.head..this.word_right_of(this.selection.head), cx);
        });
    }

    pub(super) fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            let mut range = this.selection.range();
            let (line, col) = this.buffer.point(range.start);
            let line_text = this.buffer.line_text(line);
            if this.continue_markdown(range.clone(), line, col, &line_text, cx)
                || this.continue_comment(range.clone(), line, col, &line_text, cx)
            {
                return;
            }
            // The indentation up to the caret only: Enter inside it doesn't double it.
            let indent: String = line_text.chars().take(col).take_while(|c| *c == ' ' || *c == '\t').collect();
            // YAML: the next key of a `- key: value` item goes under the first.
            let indent = match this.language_name() {
                "YAML" => crate::word_blocks::yaml_item_indent(&line_text.chars().take(col).collect::<String>())
                    .unwrap_or(indent),
                _ => indent,
            };
            // On a line of only spaces, those spaces don't stay behind.
            if line_text.chars().take(col).all(|c| c == ' ' || c == '\t') && col > 0 {
                range.start = this.buffer.line_to_char(line);
            }
            let before = range.start.checked_sub(1).and_then(|i| this.buffer.char_at(i));
            let after = this.buffer.char_at(range.end);
            // Python blocks open with a colon.
            let python_block = before == Some(':') && this.language_name() == "Python";
            // Between a tag and its closing one (`<div>|</div>`), as between braces.
            let between_tags = matches!(this.language_name(), "HTML" | "JavaScript" | "TSX")
                && before == Some('>')
                && line_text.chars().skip(col).collect::<String>().trim_start().starts_with("</")
                && {
                    let head: String = line_text.chars().take(col).collect();
                    head.rfind('<').is_some_and(|lt| !head[lt..].starts_with("</") && !head.ends_with("/>"))
                };
            // Ruby, Lua, the shell, YAML: `do`, `then`, `key:`…
            let word_block =
                crate::word_blocks::opens(this.language_name(), &line_text.chars().take(col).collect::<String>());
            let opens = matches!(before, Some('{' | '(' | '[')) || python_block || between_tags || word_block;
            // Python: after `return`, `pass`, `break`, `continue` or `raise`, the block is over.
            let ends_block = this.language_name() == "Python" && {
                let word =
                    line_text.trim_start().split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("");
                matches!(word, "return" | "pass" | "break" | "continue" | "raise")
                    && line_text.chars().skip(col).all(char::is_whitespace)
                    && !opens
            };
            let unit = this.style.indent.unit();
            let indent = match indent.strip_suffix(unit.as_str()) {
                Some(out) if ends_block => out.to_string(),
                _ => indent,
            };
            let inner = format!("{indent}{}", if opens { unit } else { String::new() });
            // The file's own line break: "\r\n" in a Windows file.
            let nl = this.style.line_ending.text();
            if opens
                && (between_tags
                    || matches!(
                        (before, after),
                        (Some('{'), Some('}')) | (Some('('), Some(')')) | (Some('['), Some(']'))
                    ))
            {
                let text = format!("{nl}{inner}{nl}{indent}");
                let caret = range.start + nl.chars().count() + inner.chars().count();
                this.edit(range, &text, EditKind::Other, cx);
                this.selection = Selection::caret(caret);
            } else {
                this.edit(range, &format!("{nl}{inner}"), EditKind::Other, cx);
            }
        });
        // A new line is a good moment for a suggestion (the body after `def f():`...).
        self.schedule_ghost(None, cx);
    }

    /// Enter in a Markdown list or quote: the next line starts the next item (an empty
    /// item ends the list instead). False when it isn't one, or the caret is in code.
    fn continue_markdown(
        &mut self,
        range: Range<usize>,
        line: usize,
        col: usize,
        line_text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_markdown() || !range.is_empty() {
            return false;
        }
        let before: String = line_text.chars().take(col).collect();
        let Some((next, empty)) = crate::markdown::view::continuation(&before) else { return false };
        // Inside a fenced code block, Enter is just Enter.
        let mut fence: Option<String> = None;
        for l in 0..line {
            let text = self.buffer.line_text(l);
            let text = text.trim_start();
            match &fence {
                Some(open) if crate::markdown::view::closes(text, open) => fence = None,
                Some(_) => {}
                None => fence = crate::markdown::view::fence_of(text).map(str::to_string),
            }
        }
        if fence.is_some() {
            return false;
        }
        let start = self.buffer.line_to_char(line);
        if empty && line_text.chars().skip(col).all(char::is_whitespace) {
            // An empty item: the marker goes, and the list ends here.
            self.edit(start..start + self.buffer.line_len(line), "", EditKind::Other, cx);
            return true;
        }
        // A list numbered all the same on purpose (`1.` `1.`) goes on that way.
        let next = match self.list_lines(line).and_then(|(lines, at)| crate::markdown::view::same_number(&lines, at)) {
            Some(n) => {
                let indent = next.len() - next.trim_start().len();
                let digits = next[indent..].chars().take_while(char::is_ascii_digit).count();
                if digits > 0 { format!("{}{n}{}", &next[..indent], &next[indent + digits..]) } else { next }
            }
            None => next,
        };
        let nl = self.style.line_ending.text();
        self.edit(range, &format!("{nl}{next}"), EditKind::Other, cx);
        // A numbered item added in the middle: the ones after it count on.
        self.renumber_list(line + 1, cx);
        true
    }

    /// The lines near `line` (a list isn't thousands of lines long), and where `line` is
    /// among them.
    fn list_lines(&self, line: usize) -> Option<(Vec<String>, usize)> {
        let window = line.saturating_sub(2000)..(line + 2000).min(self.buffer.len_lines());
        (line < window.end).then(|| (window.clone().map(|l| self.buffer.line_text(l)).collect(), line - window.start))
    }

    /// Numbered Markdown lists around `line` brought back in order (see
    /// `markdown_view::renumbered`), as part of the edit just made: one undo takes back both.
    pub(super) fn renumber_list(&mut self, line: usize, cx: &mut Context<Self>) {
        if !self.is_markdown() || self.in_fence(line) {
            return;
        }
        let Some((lines, at)) = self.list_lines(line) else { return };
        let start_line = line - at;
        let changes = crate::markdown::view::renumbered(&lines, at);
        if changes.is_empty() {
            return;
        }
        let point = |o: usize| self.buffer.point(o);
        let (mut anchor, mut head) = (point(self.selection.anchor), point(self.selection.head));
        for (i, text) in changes.iter().rev() {
            let l = start_line + i;
            let old_len = self.buffer.line_len(l);
            let start = self.buffer.line_to_char(l);
            self.buffer.replace(start..start + old_len, text);
            let grew = text.chars().count() as isize - old_len as isize;
            // The selection's ends after the number move with the line's text.
            for end in [&mut anchor, &mut head] {
                if end.0 == l && end.1 > 0 {
                    end.1 = (end.1 as isize + grew).max(0) as usize;
                }
            }
        }
        let offset = |(l, c): (usize, usize)| self.buffer.offset(l, c);
        self.selection = Selection { anchor: offset(anchor), head: offset(head) };
        self.text_changed(cx);
        cx.emit(EditorEvent::Edited);
        cx.notify();
    }

    pub(super) fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        self.tab_key(cx);
    }

    pub(crate) fn tab_key(&mut self, cx: &mut Context<Self>) {
        if self.multi_cursor() && self.batch.is_none() {
            if self.all_selections().iter().any(|s| !s.is_empty()) {
                self.merge_cursors_on_shared_lines();
            }
            return self.for_each_cursor(cx, |this, cx| this.tab_key(cx));
        }
        // With anything selected, Tab indents the selected lines (Shift+Tab outdents).
        // This is the easy way on every keyboard layout; Cmd+] / Cmd+[ need [ and ],
        // which on many non-US Mac keyboards take several keys already.
        if !self.selection.is_empty() {
            return self.indent_lines(cx);
        }
        // In a Markdown table, Tab goes to the next cell.
        if self.table_step(true, cx) {
            return;
        }
        // In a Markdown list item, Tab nests the item, wherever the caret is in it.
        if self.is_markdown() {
            let line = self.buffer.point(self.selection.head).0;
            let text = self.buffer.line_text(line);
            let is_item =
                crate::markdown::view::continuation(&text).is_some_and(|(next, _)| !next.trim().starts_with('>'));
            if is_item {
                return self.indent_lines(cx);
            }
        }
        // In HTML, an abbreviation before the caret (`ul>li*3`) becomes its tags.
        if self.expand_abbreviation(cx) {
            return;
        }
        let range = self.selection.range();
        let text = match self.style.indent {
            IndentStyle::Tabs => "\t".to_string(),
            // Spaces up to the next indentation stop.
            IndentStyle::Spaces(n) => " ".repeat(n - self.buffer.point(range.start).1 % n),
        };
        self.edit(range, &text, EditKind::Typing, cx);
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_selections(cx);
    }

    /// With nothing selected, Cut takes the whole line, as Copy copies it.
    pub(super) fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let whole_lines = self.all_selections().iter().all(|s| s.is_empty());
        if !self.copy_selections(cx) {
            return;
        }
        if whole_lines {
            self.merge_cursors_on_shared_lines();
            return self.for_each_cursor(cx, |this, cx| this.delete_lines(cx));
        }
        self.for_each_cursor(cx, |this, cx| {
            if !this.selection.is_empty() {
                this.edit(this.selection.range(), "", EditKind::Other, cx);
            }
        });
    }

    pub(super) fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(true, cx);
    }

    /// Pastes code as it was copied, without moving it to the indentation where it goes.
    pub(super) fn paste_as_is(&mut self, _: &PasteAsIs, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(false, cx);
    }

    fn paste_clipboard(&mut self, adjust: bool, cx: &mut Context<Self>) {
        let Some(item) = crate::system_clipboard::read(cx) else { return };
        // An image (a screenshot) pasted in Markdown: saved next to the file, linked here.
        if self.is_markdown() && item.text().is_none() {
            let image = item.entries().iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::Image(image) => Some(image.clone()),
                _ => None,
            });
            if let Some(image) = image {
                return self.paste_image(image, cx);
            }
        }
        let Some(text) = item.text() else { return };
        // A web address pasted over some words in Markdown links them: [words](address).
        if adjust
            && self.is_markdown()
            && self.extra.is_empty()
            && let Some(link) = markdown_link(&self.buffer.slice(self.selection.range()), text.trim())
        {
            return self.edit(self.selection.range(), &link, EditKind::Other, cx);
        }
        // Cells copied from a spreadsheet, pasted in Markdown: a table, on lines of its own
        // (not in a code fence: that's code).
        if adjust
            && self.is_markdown()
            && self.extra.is_empty()
            && !self.in_fence(self.buffer.point(self.selection.range().start).0)
            && let Some(table) = crate::markdown::view::table_from_cells(&text)
        {
            let (_, column) = self.buffer.point(self.selection.range().start);
            let table = if column > 0 { format!("\n\n{table}") } else { table };
            let table = match self.style.line_ending {
                crate::file_style::LineEnding::Crlf => table.replace('\n', "\r\n"),
                crate::file_style::LineEnding::Lf => table,
            };
            return self.edit(self.selection.range(), &table, EditKind::Other, cx);
        }
        // Copied from a web page or a document, pasted in Markdown: its formatting as
        // Markdown (headings, links, bold, lists…). ⌥⇧⌘V pastes the plain text.
        if adjust
            && self.is_markdown()
            && self.extra.is_empty()
            && !self.in_fence(self.buffer.point(self.selection.range().start).0)
            && let Some(markdown) =
                crate::markdown::from_html::clipboard_html().and_then(|html| formatted_paste(&html, &text))
        {
            // Blocks (headings, lists…) go on lines of their own; a phrase goes in the line.
            let range = self.selection.range();
            let (_, column) = self.buffer.point(range.start);
            let (end_line, end_column) = self.buffer.point(range.end);
            let first = markdown.lines().next().unwrap_or("");
            let numbered = first
                .split_once(['.', ')'])
                .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            let blocks = markdown.contains('\n') || numbered || first.starts_with(['#', '-', '>', '|', '`', '~']);
            let text_after = end_column < self.buffer.line_len(end_line);
            let markdown = match (blocks && column > 0, blocks && text_after) {
                (true, true) => format!("\n\n{markdown}\n\n"),
                (true, false) => format!("\n\n{markdown}"),
                (false, true) => format!("{markdown}\n\n"),
                (false, false) => markdown,
            };
            let markdown = match self.style.line_ending {
                crate::file_style::LineEnding::Crlf => markdown.replace('\n', "\r\n"),
                crate::file_style::LineEnding::Lf => markdown,
            };
            return self.edit(self.selection.range(), &markdown, EditKind::Other, cx);
        }
        let kind = item.metadata().cloned().unwrap_or_default();
        let before = self.buffer.revision();
        // Pasted line breaks become the file's own.
        let text = text.replace("\r\n", "\n");
        let text = match self.style.line_ending {
            crate::file_style::LineEnding::Crlf => text.replace('\n', "\r\n"),
            crate::file_style::LineEnding::Lf => text,
        };
        self.paste_text(text, &kind, adjust, cx);
        // Asked for: the pasted code formatted, by the language server, just it.
        if adjust
            && self.extra.is_empty()
            && cx.global::<Settings>().format_on_paste_for(self.language_name())
            && !self.is_prose()
        {
            // Where the text went (a whole line goes above the caret's, not at it): the paste's
            // one edit says.
            let pasted = self.buffer.edits_since(before).and_then(|mut edits| {
                let edit = edits.next()?;
                edits.next().is_none().then_some((edit.start_byte, edit.new_end_byte))
            });
            if let Some((start, end)) = pasted {
                let rope = self.buffer.rope();
                self.format_pasted(rope.byte_to_char(start)..rope.byte_to_char(end), cx);
            }
        }
    }

    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(true, cx);
    }

    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.step_history(false, cx);
    }

    pub(super) fn step_history(&mut self, undo: bool, cx: &mut Context<Self>) {
        let (from, to) = if undo {
            (&mut self.history.undo, &mut self.history.redo)
        } else {
            (&mut self.history.redo, &mut self.history.undo)
        };
        let Some(snapshot) = from.pop() else { return };
        let extra = self.extra.iter().map(|c| c.selection).collect();
        to.push(Snapshot {
            text: self.buffer.rope().clone(),
            version: self.buffer.version(),
            selection: self.selection,
            extra,
        });
        self.buffer.restore_version(snapshot.text, snapshot.version);
        self.selection = snapshot.selection;
        self.extra = snapshot.extra.into_iter().map(|selection| Cursor { selection, goal: None }).collect();
        self.history.last_edit = None;
        self.marked = None;
        self.text_changed(cx);
        cx.emit(EditorEvent::Edited);
        self.touch(cx);
    }

    /// Opens a second copy of `source` (the same file on the other side): its text (unsaved
    /// edits included), its caret, its style. The language server is left to the first.
    pub fn twin(source: TwinSource, lsp: Option<Entity<LspStore>>, cx: &mut Context<Self>) -> Self {
        let read_only = is_read_only(&source.path);
        let mut buffer = Buffer::from_text(&source.text);
        if source.dirty {
            buffer.mark_unsaved();
        }
        let mut editor = Self::new(buffer, Some(source.path), cx);
        editor.style = source.style;
        editor.encoding = source.encoding;
        // (Before its git base: a notebook's is read as its cells.)
        editor.notebook = source.notebook;
        editor.on_disk = source.on_disk;
        editor.lsp_follower = true;
        editor.read_only = read_only;
        if let Some(lsp) = lsp {
            editor.attach_lsp(lsp, cx);
        }
        editor.reload_git_base(cx);
        let (line, column, top) = source.view;
        editor.restore_view(line, column, top, cx);
        editor.set_bookmarks(source.bookmarks, cx);
        editor.choose_language(source.language, cx);
        editor
    }

    /// What a second copy of this editor's file starts from.
    pub fn twin_source(&self) -> Option<TwinSource> {
        Some(TwinSource {
            text: self.buffer.to_string(),
            dirty: self.buffer.is_dirty(),
            path: self.path.clone()?,
            style: self.style.clone(),
            encoding: self.encoding,
            view: self.view_state(),
            bookmarks: self.bookmarks.clone(),
            language: self.chosen_language,
            notebook: self.notebook.clone(),
            on_disk: self.on_disk,
        })
    }

    /// Replays the other copy's edits here, keeping this side's carets where they were in
    /// the text. Without the edits (after an undo there), takes its whole text.
    pub fn apply_twin_edits(
        &mut self,
        edits: Option<Vec<crate::buffer::Edit>>,
        text: &Rope,
        saved: bool,
        cx: &mut Context<Self>,
    ) {
        self.record_undo(EditKind::Typing);
        match edits {
            Some(edits) => {
                for edit in edits {
                    let rope = self.buffer.rope();
                    let start = rope.byte_to_char(edit.start_byte.min(rope.len_bytes()));
                    let end = rope.byte_to_char(edit.old_end_byte.min(rope.len_bytes()));
                    let added = edit.text.chars().count();
                    let shift = |o: usize| {
                        if o <= start {
                            o
                        } else if o >= end {
                            o + added - (end - start)
                        } else {
                            start + added
                        }
                    };
                    self.selection =
                        Selection { anchor: shift(self.selection.anchor), head: shift(self.selection.head) };
                    for cursor in &mut self.extra {
                        cursor.selection =
                            Selection { anchor: shift(cursor.selection.anchor), head: shift(cursor.selection.head) };
                    }
                    self.buffer.replace(start..end, &edit.text);
                }
            }
            None => {
                let (line, column) = self.caret_point();
                self.buffer.replace(0..self.buffer.len_chars(), &text.to_string());
                self.single_cursor();
                self.selection = Selection::caret(self.buffer.offset(line, column));
            }
        }
        if saved {
            self.buffer.mark_saved();
        }
        self.text_changed(cx);
        cx.notify();
    }
}
