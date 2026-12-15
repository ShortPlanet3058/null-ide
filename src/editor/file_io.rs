//! The file on disk: opening and reading it, saving it, its encoding, line endings and indent.

use super::*;

impl Editor {
    /// Opens `path`, or an empty buffer that will be saved there if it doesn't exist yet.
    pub fn open(path: PathBuf, lsp: Option<Entity<LspStore>>, cx: &mut Context<Self>) -> Self {
        let began = crate::trace::on().then(|| (path.clone(), std::time::Instant::now()));
        let read = Self::read_file(path);
        Self::from_read(read, began, lsp, cx)
    }

    /// `path` read for opening: its text decoded and made a buffer (its fingerprint taken).
    /// Needs nothing of the app: a very big file is read off the main thread (see
    /// `opening`), then made an editor with `from_read`.
    pub fn read_file(path: PathBuf) -> ReadFile {
        let _opening = crate::trace::step(|| format!("read {}", path.display()));
        let read = {
            let _step = crate::trace::step(|| "  read and decoded".into());
            crate::encoding::read(&path)
        };
        // An image, or a file that isn't text: shown (by `from_read`), not made a buffer.
        let preview = crate::preview::of(&path, &read.as_ref().map(|(t, _)| t.as_str()).map_err(|e| e.kind()));
        let made = match (&read, &preview) {
            (Ok((text, _)), None) => {
                // A notebook: its cells as text to write in.
                let cells = is_notebook_path(&path).then(|| crate::notebook::to_cells_text(text)).flatten();
                let _step = crate::trace::step(|| "  buffer made (and the file's fingerprint)".into());
                // A big file's fingerprint taken meanwhile, on another core (46 ms of 170 MB).
                const BESIDE_FROM: usize = 4 * 1024 * 1024;
                let (buffer, on_disk) = if text.len() > BESIDE_FROM {
                    std::thread::scope(|s| {
                        let print = s.spawn(|| fingerprint(text));
                        let buffer = Buffer::from_text(cells.as_deref().unwrap_or(text));
                        (buffer, print.join().unwrap_or_else(|_| fingerprint(text)))
                    })
                } else {
                    (Buffer::from_text(cells.as_deref().unwrap_or(text)), fingerprint(text))
                };
                Some((cells, buffer, on_disk))
            }
            _ => None,
        };
        let (stamp, read_only) = (disk_stamp(&path), is_read_only(&path));
        ReadFile { path, read, made, preview, stamp, read_only }
    }

    /// An editor of a file read (see `read_file`).
    pub fn from_read(
        read: ReadFile,
        began: Option<(PathBuf, std::time::Instant)>,
        lsp: Option<Entity<LspStore>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let ReadFile { path, read, made, preview, stamp, read_only } = read;
        // An image, or a file that isn't text: shown, never edited or saved over.
        if let Some(preview) = preview {
            let mut editor = Self::new(Buffer::new(), Some(path), cx);
            editor.preview = Some(preview);
            editor.read_bytes();
            return editor;
        }
        let (text, encoding) = read.unwrap_or_default();
        let (cells, buffer, on_disk) = made.unwrap_or_else(|| (None, Buffer::new(), fingerprint("")));
        let mut editor = {
            let _step = crate::trace::step(|| "  editor made".into());
            Self::new(buffer, Some(path), cx)
        };
        if cells.is_some() {
            editor.notebook = Some(text.clone());
            // In its kernel's language (Python's colours, not JSON's).
            let named = crate::notebook::language(&text).and_then(|name| {
                let names = language_names();
                names.into_iter().find(|n| n.eq_ignore_ascii_case(&name))
            });
            if let Some(kind) = named.and_then(language_by_name) {
                editor.choose_language(Some(kind), cx);
            }
        }
        let _rest = crate::trace::step(|| "  git base, language server".into());
        editor.trace_opened = began;
        editor.on_disk = Some(on_disk);
        editor.measure_longest_line(cx);
        editor.find_conflicts_meanwhile(cx);
        editor.disk_stamp = stamp;
        editor.read_only = read_only;
        editor.encoding = encoding;
        // A notebook opens as it reads, its cells (its JSON isn't written by hand: ⌘⇧V
        // shows it); one that doesn't read as a notebook, as the text it is.
        editor.reading = editor.is_notebook() && crate::notebook::is_notebook(&text);
        editor.reload_git_base(cx);
        if let Some(lsp) = lsp {
            editor.attach_lsp(lsp, cx);
        }
        editor
    }

    /// A very big file while it's read off the main thread: an empty, untouchable stand-in
    /// (it says so), that its tab swaps for the editor once read. Where it was asked to
    /// show (a line, a place in a session) is kept for that one.
    pub fn stand_in(path: PathBuf, bytes: u64, cx: &mut Context<Self>) -> Self {
        let mut editor = Self::new(Buffer::new(), Some(path), cx);
        editor.view_only = true;
        editor.opening = Some(Opening { bytes, view: None, unsaved: None });
        editor
    }

    /// A stand-in still reading its file (see `stand_in`).
    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// Where a stand-in was asked to show, for the editor taking its place.
    pub fn view_asked(&self) -> Option<(usize, usize, Option<usize>)> {
        self.opening.as_ref().and_then(|o| o.view)
    }

    /// The unsaved text a stand-in was given, to bring back once its file is read.
    pub fn unsaved_asked(&self) -> Option<String> {
        self.opening.as_ref().and_then(|o| o.unsaved.clone())
    }

    /// Picks up a change made to the file outside Null. Unsaved edits are never
    /// overwritten; the reload itself can be undone.
    pub fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        self.reload(false, cx);
    }

    /// The file as it is on disk now, unsaved edits or not (after they were discarded).
    /// False when it couldn't be read: the text stays as it was.
    pub fn revert_to_disk(&mut self, cx: &mut Context<Self>) -> bool {
        self.reload(true, cx);
        match &self.notebook {
            Some(json) => crate::notebook::to_cells_text(json).is_some_and(|cells| cells == self.buffer.to_string()),
            None => self.on_disk == Some(fingerprint(&self.buffer.to_string())),
        }
    }

    pub(super) fn reload(&mut self, discard_edits: bool, cx: &mut Context<Self>) {
        // (A stand-in: its file's being read already.)
        if self.opening.is_some() {
            return;
        }
        if self.check_missing(cx) {
            return;
        }
        let Some(path) = &self.path else { return };
        let read = crate::encoding::read(path);
        if self.preview.is_some() {
            let text = read.as_ref().map(|(t, _)| t.as_str()).map_err(|e| e.kind());
            let now = crate::preview::of(path, &text);
            // Readable now (its permissions were fixed), or text now (written again as text): it
            // opens as text after all.
            let readable_now = now.is_none() && read.is_ok();
            let was = matches!(
                self.preview,
                Some(crate::preview::Preview::Unreadable { .. } | crate::preview::Preview::NotText { .. })
            );
            if !(readable_now && was) {
                self.preview = now.or(self.preview.take());
                self.read_bytes();
                return cx.notify();
            }
            self.preview = None;
            self.views.binary = None;
        }
        // Not written since Null read or wrote it: nothing to read again (and the encoding
        // it was reopened in isn't guessed again).
        let stamp = disk_stamp(path);
        // (Made read-only, or writable, since: that changes no time on the file.)
        self.read_only = is_read_only(path);
        if !discard_edits && self.on_disk.is_some() && stamp.is_some() && stamp == self.disk_stamp {
            return;
        }
        let Ok((text, encoding)) = read else { return };
        self.disk_stamp = stamp;
        // What Null itself last wrote (the watcher saw a save, typing has gone on since):
        // nothing changed on disk, unless another app wrote it in another encoding.
        if !discard_edits && self.on_disk == Some(fingerprint(&text)) {
            self.encoding = encoding;
            return;
        }
        self.on_disk = Some(fingerprint(&text));
        self.encoding = encoding;
        // Changed on disk under unsaved edits (asked about below): a notebook stays one,
        // whatever's on disk now (a half-written file, a merge's conflict).
        if self.buffer.is_dirty() && !discard_edits && self.notebook.is_some() {
            if crate::notebook::is_notebook(&text) {
                self.notebook = Some(text);
            }
            self.disk_changed = true;
            cx.emit(EditorEvent::ChangedOnDisk);
            return;
        }
        let text = self.shown_from_disk(text);
        if text == self.buffer.to_string() {
            self.disk_changed = false;
            return;
        }
        if self.buffer.is_dirty() && !discard_edits {
            self.disk_changed = true;
            cx.emit(EditorEvent::ChangedOnDisk);
            return;
        }
        self.disk_changed = false;
        let (line, column) = self.caret_point();
        self.record_undo(EditKind::Other);
        self.buffer.replace(0..self.buffer.len_chars(), &text);
        self.buffer.mark_saved();
        self.single_cursor();
        self.selection = Selection::caret(self.buffer.offset(line, column));
        self.text_changed(cx);
        cx.emit(EditorEvent::ReadFromDisk);
        cx.notify();
    }

    /// Saved as another file (Save As): one that isn't a notebook takes the cells as they
    /// are, as text (a rename keeps the notebook, which the file on disk still is).
    pub fn saving_as(&mut self, path: &Path) {
        if !is_notebook_path(path) {
            self.notebook = None;
        }
    }

    /// What's shown of the file's text as read from disk: a notebook's cells as text to
    /// write in (its JSON kept, to write them back into); anything else as it is.
    fn shown_from_disk(&mut self, text: String) -> String {
        if self.is_notebook()
            && let Some(cells) = crate::notebook::to_cells_text(&text)
        {
            self.notebook = Some(text);
            return cells;
        }
        self.notebook = None;
        text
    }

    /// Notes whether the file is gone from disk; true when it is.
    pub fn check_missing(&mut self, cx: &mut Context<Self>) -> bool {
        let missing = self.path.as_ref().is_some_and(|p| !crate::project_fs::exists(p));
        if missing != self.missing {
            self.missing = missing;
            cx.notify();
        }
        missing
    }

    /// Gives the buffer a new file (after a rename, or the first save of an untitled file).
    pub fn set_path(&mut self, path: PathBuf, lsp: Option<Entity<LspStore>>, cx: &mut Context<Self>) {
        self.missing = false;
        self.disk_changed = false;

        self.release_lsp(cx);
        self.spans.clear();
        self.colouring.spans_for = None;
        // A new name can bring other rules (.editorconfig sections, Go's tabs).
        self.style = crate::file_style::FileStyle::for_file(
            Some(&path),
            &self.buffer.slice(0..self.buffer.len_chars().min(200_000)),
            cx.global::<Settings>()
                .indent_for(language_pick::by_path(&path).map_or(language_pick::PLAIN, |k| k.name())),
        );
        // What's there now (moved: the same file; saved as over another: that one, which
        // the save goes over as asked): what a later save checks the disk against.
        self.on_disk = crate::project_fs::read(&path).ok().and_then(|bytes| {
            crate::encoding::decode_exactly(&bytes, self.encoding)
                .or_else(|| crate::encoding::decode_as(bytes, self.encoding))
                .map(|text| fingerprint(&text))
        });
        self.disk_stamp = disk_stamp(&path);
        self.read_only = is_read_only(&path);
        self.path = Some(path);
        // A name that says nothing: the first line may (`run.sh` renamed `run`).
        self.first_line_language = if self.path.as_deref().and_then(language_pick::by_path).is_none() {
            language_pick::from_first_line(&self.buffer.rope().line(0).chars().take(200).collect::<String>())
        } else {
            None
        };
        // Chosen while untitled, and now what its name says: nothing left to remember.
        if self.chosen_language.is_some()
            && self.chosen_language == self.path.as_deref().and_then(language_pick::by_path)
        {
            self.chosen_language = None;
        }
        self.colouring.highlighter = highlighter_for(self.language(), &self.buffer);
        self.start_colouring(cx);
        self.folds.forget_foldable();
        *self.cached.brackets.borrow_mut() = None;
        // Now that its language is known (name, first line, or chosen): its indentation.
        self.indent_as_language(cx);
        self.rehighlight();
        if let Some(lsp) = lsp {
            self.attach_lsp(lsp, cx);
        }
        self.reload_git_base(cx);
        cx.notify();
    }

    pub(super) fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        self.save_from_keyboard(cx);
    }

    /// Writes the buffer to its file. Returns false if there's no file or writing failed.
    /// Changes made as one undo step, the caret staying on its line and column: (char
    /// range, new text), in any order, not overlapping.
    pub(crate) fn apply_char_edits(&mut self, mut edits: Vec<(Range<usize>, String)>, cx: &mut Context<Self>) {
        if edits.is_empty() {
            return;
        }
        let (line, col) = self.caret_point();
        self.record_undo(EditKind::Other);
        edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
        for (range, text) in edits {
            self.buffer.replace(range, &text);
        }
        self.single_cursor();
        self.selection = Selection::caret(self.buffer.offset(line, col));
        self.goal_column = None;
        self.text_changed(cx);
        cx.emit(EditorEvent::Edited);
        cx.notify();
    }

    /// What saving tidies, as the file's .editorconfig asks: spaces at line ends, the
    /// final line break, and stray "\n" breaks in a "\r\n" file (not in one written with
    /// both on purpose). Saved by itself (auto save), the lines being typed on keep their
    /// spaces: the one just typed after `return` isn't taken away.
    pub(super) fn tidy_for_save(&mut self, by_itself: bool, cx: &mut Context<Self>) {
        let style = self.style.clone();
        let text = self.buffer.to_string();
        let typing_on: Vec<usize> = if by_itself {
            self.all_selections().iter().map(|s| self.buffer.point(s.head).0).collect()
        } else {
            Vec::new()
        };
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut trailing: Option<usize> = None; // where a run of spaces at the end of a line starts
        let mut previous = None;
        let mut count = 0;
        let mut line = 0;
        let mut chars = text.chars().enumerate().peekable();
        while let Some((i, c)) = chars.next() {
            match c {
                ' ' | '\t' => {
                    trailing.get_or_insert(i);
                }
                '\n' | '\r' => {
                    let keep = typing_on.contains(&line);
                    if let Some(start) = trailing.take().filter(|_| style.trim_trailing && !keep) {
                        edits.push((start..i, String::new()));
                    }
                    if c == '\n'
                        && previous != Some('\r')
                        && style.line_ending == crate::file_style::LineEnding::Crlf
                        && !style.mixed_endings
                    {
                        edits.push((i..i, "\r".into()));
                    }
                    // Lines counted as the buffer counts them: a lone "\r" ends one too.
                    if c == '\n' || chars.peek().is_none_or(|(_, next)| *next != '\n') {
                        line += 1;
                    }
                }
                _ => trailing = None,
            }
            previous = Some(c);
            count = i + 1;
        }
        if let Some(start) = trailing.filter(|_| style.trim_trailing && !typing_on.contains(&line)) {
            edits.push((start..count, String::new()));
        }
        if style.final_newline == Some(true) && !text.is_empty() && !text.ends_with('\n') {
            edits.push((count..count, style.line_ending.text().into()));
        }
        self.apply_char_edits(edits, cx);
    }

    /// Saves the file as UTF-8 from now on: the text stays, its bytes change on the next save.
    pub fn use_utf8(&mut self, cx: &mut Context<Self>) {
        self.set_encoding(crate::encoding::Encoding::Utf8, cx);
    }

    /// Saves the file in `encoding` from now on: the text stays, its bytes change on the
    /// next save. Not when the text has a character the encoding can't hold.
    pub fn set_encoding(&mut self, encoding: crate::encoding::Encoding, cx: &mut Context<Self>) {
        if self.encoding == encoding || self.preview.is_some() {
            return;
        }
        if let Err(c) = crate::encoding::encode(&self.buffer.to_string(), encoding) {
            let message = crate::i18n::t_with(
                "{0} can't hold “{c}”: the file stays {1}.",
                &[("0", (encoding.label())), ("c", &c.to_string()), ("1", (self.encoding.label()))],
            );
            return self.show_notice(self.selection.head, message, cx);
        }
        self.encoding = encoding;
        self.buffer.mark_unsaved();
        cx.emit(EditorEvent::Edited);
        cx.emit(EditorEvent::EncodingChanged(encoding));
        cx.notify();
    }

    /// Reads the file again as `encoding`, for one taken for another (its accents
    /// garbled), or not taken for text at all (UTF-16 without its mark). Not over unsaved
    /// changes, nor when its bytes aren't text in it.
    pub fn reopen_with(&mut self, encoding: crate::encoding::Encoding, cx: &mut Context<Self>) {
        let was_text = self.preview.is_none();
        if let Err(why) = self.reread_as(encoding, cx) {
            return self.show_notice(self.selection.head, why, cx);
        }
        // The copy on the other side reads it too; one that just became text gets what
        // text has (its language server).
        cx.emit(EditorEvent::Reread { encoding, became_text: !was_text });
    }

    /// The file read again as `encoding` (see `reopen_with`), or why not. Not a change that
    /// can be undone: the text is what's on disk, the edits before it are of another.
    pub fn reread_as(&mut self, encoding: crate::encoding::Encoding, cx: &mut Context<Self>) -> Result<(), String> {
        let text_or_not = matches!(self.preview, None | Some(crate::preview::Preview::NotText { .. }));
        let Some(path) = self.path.clone().filter(|_| text_or_not) else { return Ok(()) };
        if self.buffer.is_dirty() {
            return Err("Save or undo the changes first: this reads the file again.".into());
        }
        let bytes = crate::project_fs::read(&path).map_err(|_| "The file couldn't be read.".to_string())?;
        let text = crate::encoding::decode_exactly(&bytes, encoding)
            .ok_or_else(|| crate::i18n::t_with("This file isn't {0} text.", &[("0", (encoding.label()))]))?;
        // Text after all: shown, and written, as text is (its line endings, its indentation).
        if self.preview.take().is_some() {
            self.views.binary = None;
            self.style = crate::file_style::FileStyle::for_file(
                Some(&path),
                &text[..text.floor_char_boundary(200_000)],
                cx.global::<Settings>().indent_for(self.language_name()),
            );
            self.reload_git_base(cx);
        }
        self.encoding = encoding;
        self.on_disk = Some(fingerprint(&text));
        self.disk_stamp = disk_stamp(&path);
        self.read_only = is_read_only(&path);
        self.history.undo.clear();
        self.history.redo.clear();
        self.history.last_edit = None;
        let text = self.shown_from_disk(text);
        if text != self.buffer.to_string() {
            let (line, column) = self.caret_point();
            self.buffer.replace(0..self.buffer.len_chars(), &text);
            self.buffer.mark_saved();
            self.single_cursor();
            self.selection = Selection::caret(self.buffer.offset(line, column));
            self.text_changed(cx);
        }
        cx.notify();
        Ok(())
    }

    /// Talks to the language server from now on (a file that just became text).
    pub fn connect_lsp(&mut self, lsp: Entity<LspStore>, cx: &mut Context<Self>) {
        if self.lsp.is_none() {
            self.attach_lsp(lsp, cx);
        }
    }

    pub fn set_line_ending(&mut self, ending: crate::file_style::LineEnding, cx: &mut Context<Self>) {
        self.style.line_ending = ending;
        let mut edits = Vec::new();
        let mut previous = None;
        for (i, c) in self.buffer.rope().chars().enumerate() {
            match (ending, c, previous) {
                (crate::file_style::LineEnding::Crlf, '\n', p) if p != Some('\r') => edits.push((i..i, "\r".into())),
                (crate::file_style::LineEnding::Lf, '\n', Some('\r')) => edits.push((i - 1..i, String::new())),
                _ => {}
            }
            previous = Some(c);
        }
        self.apply_char_edits(edits, cx);
        cx.notify();
    }

    /// Indents with this from now on, and the lines already there are made to (2 spaces
    /// to 4, spaces to tabs).
    pub fn set_indent(&mut self, indent: IndentStyle, cx: &mut Context<Self>) {
        let from = std::mem::replace(&mut self.style.indent, indent);
        if from != indent {
            self.reindent_file(from, indent, cx);
        }
        cx.notify();
    }

    /// Saves over a file that changed on disk, once that was asked.
    pub fn overwrite_disk(&mut self, cx: &mut Context<Self>) -> bool {
        self.disk_changed = false;
        self.save_to_disk(cx)
    }

    /// Saves without being asked to (auto save): as `save_to_disk`, but the lines being
    /// typed on keep their trailing spaces.
    pub fn save_by_itself(&mut self, cx: &mut Context<Self>) -> bool {
        self.saving_as_is = false;
        self.saving_by_itself = true;
        let saved = self.save_to_disk(cx);
        self.saving_by_itself = false;
        saved
    }

    /// "Save Without Formatting": written exactly as it is, not formatted and not tidied
    /// (spaces at line ends, the final line break), as a one-off.
    pub fn save_as_is(&mut self, cx: &mut Context<Self>) -> bool {
        self.saving_as_is = true;
        self.save_to_disk(cx)
    }

    pub fn save_to_disk(&mut self, cx: &mut Context<Self>) -> bool {
        // Nothing to write: what's shown is the file itself (or a stand-in, its file not
        // read yet: never written over with nothing).
        if self.preview.is_some() || self.opening.is_some() {
            return true;
        }
        if self.path.is_none() {
            cx.emit(EditorEvent::NeedsPath);
            return false;
        }
        if self.disk_changed {
            cx.emit(EditorEvent::SaveConflict);
            return false;
        }
        // Changed on disk since it was read, unseen (a file outside the project, a change the
        // watcher missed): asked about, as one seen is, not written over. Read only when its
        // size or time changed, and as its own encoding (one reopened in isn't guessed again).
        if let (Some(path), Some(read)) = (&self.path, self.on_disk)
            && disk_stamp(path) != self.disk_stamp
            && let Ok(bytes) = crate::project_fs::read(path)
        {
            let now = crate::encoding::decode_exactly(&bytes, self.encoding)
                .or_else(|| crate::encoding::decode_as(bytes, self.encoding))
                .map(|text| fingerprint(&text));
            if now != Some(read) {
                // Known now: saving over it once asked ("Save Mine") goes ahead.
                self.on_disk = now;
                self.disk_stamp = disk_stamp(path);
                self.read_only = is_read_only(path);
                self.disk_changed = true;
                cx.emit(EditorEvent::SaveConflict);
                return false;
            }
        }
        // Named but never written, and a file there now (made since, elsewhere): asked
        // about as one changed on disk is (Save Mine writes over it); saving by itself
        // (auto save), not written and not asked: the next save asks.
        if self.unborn
            && let Some(path) = &self.path
            && crate::project_fs::exists(path)
        {
            self.unborn = false;
            self.disk_stamp = disk_stamp(path);
            self.disk_changed = true;
            if !self.saving_by_itself {
                cx.emit(EditorEvent::SaveConflict);
            }
            return false;
        }
        if !std::mem::take(&mut self.saving_as_is) {
            let by_itself = self.saving_by_itself;
            self.tidy_for_save(by_itself, cx);
        }
        let Some(path) = &self.path else { return false };
        // Deleted on disk with its folder, or new in folders not made yet: saving makes them.
        if (self.missing || self.unborn)
            && let Some(parent) = path.parent()
        {
            crate::project_fs::create_dir_all(parent).ok();
        }
        let text = self.buffer.to_string();
        // A notebook: its cells written back into its JSON (never the cells' text as it).
        let text = match &self.notebook {
            Some(json) => match crate::notebook::with_cells(json, &text) {
                Some(json) => json,
                None => {
                    cx.emit(EditorEvent::SaveFailed("Couldn't write the cells back into the notebook.".into()));
                    return false;
                }
            },
            None => text,
        };
        let bytes = match crate::encoding::encode(&text, self.encoding) {
            Ok(bytes) => bytes,
            Err(c) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let encoding = self.encoding.label();
                cx.emit(EditorEvent::SaveFailed(crate::i18n::t_with(
                    "Couldn't save {name}: {encoding} has no “{c}”. Click {encoding} below to save it as UTF-8.",
                    &[("name", &name.to_string()), ("encoding", encoding), ("c", &c.to_string())],
                )));
                return false;
            }
        };
        match crate::fs_ops::write_file(path, &bytes) {
            Ok(()) => {
                self.on_disk = Some(fingerprint(&text));
                if self.notebook.is_some() {
                    self.notebook = Some(text.clone());
                }
                self.disk_stamp = disk_stamp(path);
                self.read_only = is_read_only(path);
                self.missing = false;
                self.unborn = false;
                self.disk_changed = false;
                self.buffer.mark_saved();
                self.lsp_saved(cx);
                cx.emit(EditorEvent::Saved);
                cx.notify();
                true
            }
            Err(err) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                cx.emit(EditorEvent::SaveFailed(crate::i18n::t_with(
                    "Couldn't save {name}: {err}",
                    &[("name", &name.to_string()), ("err", &err.to_string())],
                )));
                false
            }
        }
    }
}
