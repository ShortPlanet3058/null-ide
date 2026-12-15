//! Colouring the text: parsing, highlights, the longest line, and coloured copies (HTML).

use super::*;

/// Colouring the text: the highlighter, the colours worked out and for which part, the longest line, and parsing in the background.
pub(super) struct Colouring {
    pub(super) highlighter: Option<Highlighter>,
    /// The buffer revision and byte range `spans` cover.
    pub(super) spans_for: Option<(u64, Range<usize>)>,
    /// Lines pinned at the top, coloured without a grammar: for a (revision, line).
    pub(super) pinned_spans: Vec<((u64, usize), Vec<Span>)>,
    /// The longest line's width in columns, for the buffer revision it was measured at.
    pub(super) longest_line: std::cell::Cell<(u64, usize)>,
    /// A big file's longest line, being measured in the background as it opens.
    pub(super) measuring_longest: Option<Task<()>>,
    /// A big file's first syntax tree, being made in the background, and how to stop it.
    pub(super) parse_task: Option<Task<()>>,
    pub(super) parse_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// …or wanted, once the file's first drawn.
    pub(super) parse_wanted: bool,
}

impl Editor {
    /// A big file's longest line, measured in the background (59 ms of 170 MB held up its
    /// first drawing): until then, scrolling sideways goes as far as the rows on screen.
    pub(super) fn measure_longest_line(&mut self, cx: &mut Context<Self>) {
        if self.buffer.rope().len_bytes() <= BIG_FILE {
            return;
        }
        let (rope, revision) = (self.buffer.rope().clone(), self.buffer.revision());
        self.colouring.measuring_longest = Some(cx.spawn(async move |this, cx| {
            let cols = cx.background_executor().spawn(async move { longest_in_bytes(&rope) }).await;
            this.update(cx, |this, cx| {
                // (Edited since: those lines are measured from here, next time it's asked.)
                if this.colouring.longest_line.get().0 == u64::MAX {
                    this.colouring.longest_line.set((revision, cols));
                }
                this.colouring.measuring_longest = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// The file's syntax, first made: for a file of an ordinary size, when it's first drawn
    /// (coloured from then; a tab restored out of sight costs nothing until it's shown),
    /// else in the background (a big file shows as plain text for a moment, then in
    /// colour), so opening it never waits long.
    pub(super) fn start_colouring(&mut self, _: &mut Context<Self>) {
        /// Up to this size, made when first needed: about 150 ms at most on this 2018 Mac.
        const WHEN_DRAWN_UP_TO: usize = 512 * 1024;
        self.stop_parsing();
        let Some(highlighter) = &mut self.colouring.highlighter else { return };
        if self.buffer.rope().len_bytes() <= WHEN_DRAWN_UP_TO {
            return;
        }
        // Made when it's first drawn (a tab restored out of sight costs nothing until then).
        highlighter.parsing = true;
        self.colouring.parse_wanted = true;
    }

    /// A background parse no longer wanted (another language, another file, closed): stopped.
    fn stop_parsing(&mut self) {
        if let Some(cancel) = self.colouring.parse_cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.colouring.parse_task = None;
        self.colouring.parse_wanted = false;
    }

    /// A big file's first syntax tree, started in the background as it's first drawn.
    pub(crate) fn parse_if_wanted(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.colouring.parse_wanted) {
            return;
        }
        let Some(highlighter) = &mut self.colouring.highlighter else { return };
        // (Made here meanwhile, for something asked for: nothing to wait for.)
        if highlighter.tree().is_some() {
            highlighter.parsing = false;
            return;
        }
        let _step = crate::trace::step(|| "  syntax tree started in the background".into());
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let parse = highlighter.background_parse(&self.buffer, cancel.clone());
        self.colouring.parse_cancel = Some(cancel);
        self.colouring.parse_task = Some(cx.spawn(async move |this, cx| {
            let made = cx.background_executor().spawn(async move { parse() }).await;
            this.update(cx, |this, cx| {
                this.colouring.parse_cancel = None;
                let Some(highlighter) = &mut this.colouring.highlighter else { return };
                match made {
                    Some((tree, revision)) => highlighter.install(tree, revision),
                    // (Couldn't: made here when next needed.)
                    None => highlighter.parsing = false,
                }
                crate::trace::mark("syntax tree made in the background");
                // Coloured now, folds, tag pairs and all.
                this.colouring.spans_for = None;
                this.colouring.pinned_spans.clear();
                this.folds.forget_foldable();
                this.cached.tag_pair = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// Brings everything derived from the text up to date after it changes. Colours
    /// follow when the lines are next drawn.
    pub(super) fn rehighlight(&mut self) {
        self.refresh_search();
    }

    /// The widest line in columns (tabs at full width). Measured over the whole file once;
    /// after typing, only the edited lines, so it can stay a little wide after a long line
    /// shrinks (some extra room to scroll) but never costs a pass over the file.
    pub(crate) fn longest_line(&self) -> usize {
        let width = |line: ropey::RopeSlice| {
            // A very long line counts a column a character, as it's drawn (see `wrap::LONG_LINE`).
            if line.len_chars() > crate::wrap::LONG_LINE {
                return line.len_chars();
            }
            line.chars().filter(|c| *c != '\n' && *c != '\r').fold(0, |col, c| col + crate::wrap::char_columns(c, col))
        };
        let (revision, cols) = self.colouring.longest_line.get();
        if revision == self.buffer.revision() {
            return cols;
        }
        // Being measured (see `measure_longest_line`): the rows on screen meanwhile.
        if revision == u64::MAX && self.colouring.measuring_longest.is_some() {
            return 0;
        }
        let rope = self.buffer.rope();
        let last = self.buffer.len_lines().saturating_sub(1);
        let cols = match self.buffer.edits_since(revision).filter(|_| revision != u64::MAX) {
            Some(edits) => edits
                .flat_map(|e| e.start.0..=e.new_end.0)
                .map(|line| width(rope.line(line.min(last))))
                .fold(cols, usize::max),
            // A big file is measured a column a character: counting columns through every
            // character of a 70 MB log took half a second, on opening and after each undo.
            // The rows on screen are measured as drawn, so a wide one still scrolls fully.
            // (In bytes, from where the line breaks are: ropey's line by line took 275 ms on a
            // 170 MB log. An accented line counts a little wide: only more room to scroll.)
            None if rope.len_bytes() > BIG_FILE => longest_in_bytes(rope),
            None => rope.lines().map(width).max().unwrap_or(0),
        };
        self.colouring.longest_line.set((self.buffer.revision(), cols));
        cols
    }

    /// Makes sure `spans` colours `lines`: the syntax tree catches up with the edits
    /// (only what changed is parsed again), then the lines around the view are
    /// coloured, with some room so scrolling a little needs nothing new.
    /// Makes sure `spans` colours the bytes `wanted` (what's on screen): the syntax tree
    /// catches up with the edits (only what changed is parsed again), then the lines
    /// around are coloured, with some room so scrolling a little needs nothing new.
    pub(crate) fn highlight_bytes(&mut self, wanted: Range<usize>) {
        /// Lines coloured beyond the view on each side, so scrolling doesn't colour again…
        const ROOM: usize = 120;
        /// …but after an edit, only a few: what's on screen is what's needed now (colouring
        /// all the room took 3 ms a keystroke on a big file).
        const ROOM_AFTER_EDIT: usize = 10;
        /// The room never goes past this many bytes either side: on a minified file's one
        /// long line, a few lines of room were the whole file.
        const MAX_ROOM_BYTES: usize = 32 * 1024;
        if self.colouring.highlighter.is_none() {
            return self.basic_highlight(wanted, MAX_ROOM_BYTES);
        }
        let Some(highlighter) = &mut self.colouring.highlighter else { return };
        // (The first tree still being made: plain text until it comes.)
        if !highlighter.ready(&self.buffer) {
            self.spans.clear();
            self.colouring.spans_for = None;
            return;
        }
        let revision = self.buffer.revision();
        let edited = match &self.colouring.spans_for {
            Some((r, range)) if *r == revision => {
                if range.start <= wanted.start && range.end >= wanted.end {
                    return;
                }
                false
            }
            Some(_) => true,
            None => false,
        };
        highlighter.sync(&self.buffer);
        let room = if edited { ROOM_AFTER_EDIT } else { ROOM };
        let rope = self.buffer.rope();
        let len = rope.len_bytes();
        let first = rope.byte_to_line(wanted.start.min(len));
        let last = rope.byte_to_line(wanted.end.min(len));
        let start =
            self.buffer.line_to_byte(first.saturating_sub(room)).max(wanted.start.saturating_sub(MAX_ROOM_BYTES));
        let end = self.buffer.line_to_byte(last + 1 + room).min(wanted.end + MAX_ROOM_BYTES).min(len);
        let range = start..end.max(wanted.end.min(len));
        self.spans = highlighter.spans(self.buffer.rope(), range.clone());
        self.colouring.spans_for = Some((revision, range));
    }

    /// A language without a grammar (see `basic_syntax`): its spans around `wanted`.
    fn basic_highlight(&mut self, wanted: Range<usize>, room: usize) {
        let Some(basic) = self.basic_syntax() else { return };
        let rope = self.buffer.rope();
        // Too big to colour this way (it may have just grown past it): no colours, not old ones.
        if rope.len_bytes() > crate::basic_syntax::MAX_BYTES {
            self.spans.clear();
            self.colouring.spans_for = None;
            return;
        }
        let revision = self.buffer.revision();
        if let Some((r, range)) = &self.colouring.spans_for
            && *r == revision
            && range.start <= wanted.start
            && wanted.end <= range.end
        {
            return;
        }
        let text: Vec<u8> = rope.bytes().collect();
        let range = wanted.start.saturating_sub(room)..(wanted.end + room).min(text.len());
        self.spans = crate::basic_syntax::spans(&text, range.clone(), basic);
        self.colouring.spans_for = Some((revision, range));
    }

    /// In a CSV or TSV file: the column the caret is in (from 1), and its name from the
    /// first line, when it has one.
    pub fn data_column(&self) -> Option<(usize, Option<String>)> {
        let delimiter = self.basic_syntax()?.delimiter?;
        // Drawn with the status bar, every frame: worked out once per caret place.
        let key = (self.buffer.revision(), self.selection.head);
        if let Some((k, found)) = &*self.cached.data_column.borrow()
            && *k == key
        {
            return found.clone();
        }
        let rope = self.buffer.rope();
        let found = (rope.len_bytes() <= crate::basic_syntax::MAX_BYTES).then(|| {
            let text: Vec<u8> = rope.bytes().collect();
            let delimiter = crate::basic_syntax::delimiter_of(&text, delimiter);
            let at = rope.char_to_byte(self.selection.head);
            let (record, column, names_end) = crate::basic_syntax::place_in_columns(&text, at, delimiter);
            let names = String::from_utf8_lossy(&text[..names_end]);
            let (names, _) = crate::basic_syntax::fields(&names, delimiter, 0);
            // A name, not a first row of data: short, and not on that row itself.
            let name = names
                .get(column)
                .map(|n| n.trim())
                .filter(|n| !n.is_empty() && record > 0 && n.chars().count() <= 40)
                .map(str::to_string);
            (column + 1, name)
        });
        *self.cached.data_column.borrow_mut() = Some((key, found.clone()));
        found
    }

    /// The text in `range` (chars) as HTML, in the colours and font it shows in: to paste
    /// into Keynote, Pages or Mail as it looks here.
    pub fn colored_html(&mut self, range: Range<usize>, cx: &App) -> String {
        let rope = self.buffer.rope();
        let (start, end) = (rope.char_to_byte(range.start), rope.char_to_byte(range.end));
        self.highlight_bytes(start..end);
        let spans = self.spans_with_meaning(start..end).unwrap_or_else(|| self.spans.clone());
        let theme = cx.global::<Theme>();
        let pieces: Vec<(Range<usize>, gpui::Hsla)> = spans
            .iter()
            .filter(|(r, s)| r.end > start && r.start < end && *s != crate::theme::Syntax::Plain)
            .map(|(r, s)| (r.start.max(start) - start..r.end.min(end) - start, theme.syntax(*s)))
            .collect();
        let font = cx.try_global::<crate::fonts::Fonts>().map(|f| f.code.to_string()).unwrap_or_default();
        crate::markdown::html::colored_code(
            &self.buffer.slice(range),
            &pieces,
            theme.foreground,
            theme.background,
            &font,
        )
    }

    /// The scanner colouring this file when Null has no grammar for it (Swift, Kotlin…).
    pub fn basic_syntax(&self) -> Option<&'static crate::basic_syntax::Basic> {
        if self.colouring.highlighter.is_some() {
            return None;
        }
        match self.kind()? {
            language_pick::Kind::Basic(basic) => Some(basic),
            _ => None,
        }
    }

    /// The colours of one line, for a line shown away from the others (pinned at the top).
    pub(crate) fn line_spans(&mut self, line: usize) -> Vec<Span> {
        let start = self.buffer.line_to_byte(line);
        let end = self.buffer.line_to_byte(line + 1);
        if let Some((revision, range)) = &self.colouring.spans_for
            && *revision == self.buffer.revision()
            && range.start <= start
            && end <= range.end
        {
            // Positions stay in the whole text's bytes, as the other spans are.
            let first = self.spans.partition_point(|(r, _)| r.end <= start);
            return self.spans[first..].iter().take_while(|(r, _)| r.start < end).cloned().collect();
        }
        // Without a grammar: this line alone, leaving what's on screen as it was coloured.
        if self.colouring.highlighter.is_none() {
            let Some(basic) = self.basic_syntax() else { return Vec::new() };
            let rope = self.buffer.rope();
            if rope.len_bytes() > crate::basic_syntax::MAX_BYTES {
                return Vec::new();
            }
            // Pinned lines are drawn every frame: each kept until the text changes.
            let key = (self.buffer.revision(), line);
            if let Some((_, spans)) = self.colouring.pinned_spans.iter().find(|(k, _)| *k == key) {
                return spans.clone();
            }
            let text: Vec<u8> = rope.bytes().take(end).collect();
            let spans = crate::basic_syntax::spans(&text, start..end, basic);
            self.colouring.pinned_spans.retain(|((revision, _), _)| *revision == key.0);
            self.colouring.pinned_spans.push((key, spans.clone()));
            return spans;
        }
        let Some(highlighter) = &mut self.colouring.highlighter else { return Vec::new() };
        if !highlighter.ready(&self.buffer) {
            return Vec::new();
        }
        highlighter.spans(self.buffer.rope(), start..end)
    }

    // ---------- find & replace ----------
}
