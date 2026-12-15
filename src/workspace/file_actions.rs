//! What can be done with the open file: copy it as code or rich text, link to a line, compare it.

use super::*;

impl Workspace {
    /// The selected lines (or the caret's) on the clipboard as Markdown, to paste in an
    /// issue or a chat: where they're from, then the code fenced, its common indentation off.
    pub(super) fn copy_as_code_block(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let root = editor
            .read(cx)
            .path()
            .map_or_else(|| self.roots.primary().to_path_buf(), |p| self.roots.root_for(p).to_path_buf());
        let e = editor.read(cx);
        let range = e.selection.range();
        let (first, _) = e.buffer.point(range.start);
        let (mut last, col) = e.buffer.point(range.end);
        if col == 0 && last > first {
            last -= 1;
        }
        let lines: Vec<String> = (first..=last).map(|l| e.buffer.line_text(l)).collect();
        let name = match e.path() {
            Some(path) => path.strip_prefix(&root).unwrap_or(path).display().to_string(),
            None => "Untitled".into(),
        };
        let ext = e.path().and_then(|p| p.extension()).and_then(|x| x.to_str()).unwrap_or("").to_string();
        let block = code_block(&name, &ext, first + 1, last + 1, &lines);
        crate::system_clipboard::write(cx, gpui::ClipboardItem::new_string(block));
        let what =
            if first == last { format!("line {}", first + 1) } else { format!("lines {}–{}", first + 1, last + 1) };
        self.show_notice(crate::i18n::t_with("Copied {what} as a code block.", &[("what", &what.to_string())]), cx);
    }

    /// Markdown (the selection, or the whole file) on the clipboard as formatted text too:
    /// pasted in Mail, Notes or Docs it keeps its headings, bold and links; in code, it's
    /// the Markdown.
    pub(super) fn copy_as_rich_text(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        // Code: in its colours, as it shows here.
        if !editor.read(cx).is_markdown() {
            let range = editor.read(cx).selection.range();
            let whole = range.is_empty();
            let range = if whole { 0..editor.read(cx).buffer.len_chars() } else { range };
            let source = editor.read(cx).buffer.slice(range.clone());
            let html = editor.update(cx, |e, cx| e.colored_html(range, cx));
            let item = gpui::ClipboardItem::new_string(source.clone());
            if !crate::markdown::html::copy_rich(&source, &html) {
                crate::system_clipboard::write(cx, item.clone());
            }
            crate::clipboard_history::remember(&item, cx);
            return self.show_notice("Copied with colours.".into(), cx);
        }
        let e = editor.read(cx);
        let range = e.selection.range();
        let whole = range.is_empty();
        let source = if whole { e.buffer.to_string() } else { e.buffer.slice(range) };
        let item = gpui::ClipboardItem::new_string(source.clone());
        if !crate::markdown::html::copy_rich(&source, &crate::markdown::html::fragment(&source)) {
            crate::system_clipboard::write(cx, item.clone());
        }
        crate::clipboard_history::remember(&item, cx);
        self.show_notice("Copied as rich text.".into(), cx);
    }

    /// Revert to Saved: the file as it was last saved, as one step ⌘Z takes back.
    pub(super) fn revert_to_saved(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let (has_file, dirty) = {
            let e = editor.read(cx);
            (e.path().is_some_and(|p| p.exists()), e.buffer.is_dirty())
        };
        if !has_file {
            return self.show_notice("This file isn't saved anywhere yet.".into(), cx);
        }
        if !dirty {
            return self.show_notice("Nothing to revert: it's as it was saved.".into(), cx);
        }
        let back = editor.update(cx, |e, cx| {
            let back = e.revert_to_disk(cx);
            // Changed and changed back: the same text, saved.
            if back && e.buffer.is_dirty() {
                e.buffer.mark_saved();
                cx.emit(crate::editor::EditorEvent::Edited);
                cx.notify();
            }
            back
        });
        if !back {
            return self.show_notice("Couldn't read the saved file: your changes are still here.".into(), cx);
        }
        let undo = ui::keys(&crate::editor::Undo, "⌘Z", cx);
        self.show_notice(
            crate::i18n::t_with(
                "Back as it was saved: {undo} brings your changes back.",
                &[("undo", &undo.to_string())],
            ),
            cx,
        );
    }

    /// Organize Imports: the language server's own (sorted, the unused ones gone), for the
    /// whole file, as its quick fixes are applied.
    pub(super) fn organize_imports(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor() else { return };
        let e = editor.read(cx);
        let Some(path) = e.path().map(Path::to_path_buf) else { return };
        if !self.lsp.read(cx).serves(&path) {
            return self.show_notice("No language server for this file: nothing to organise imports with.".into(), cx);
        }
        let last = e.buffer.len_lines().saturating_sub(1);
        let end = lsp_types::Position::new(last as u32, e.buffer.line_text(last).encode_utf16().count() as u32);
        let range = lsp_types::Range::new(lsp_types::Position::new(0, 0), end);
        let only = Some(vec![lsp_types::CodeActionKind::SOURCE_ORGANIZE_IMPORTS]);
        let request = self.lsp.read(cx).code_actions_of(&path, range, Vec::new(), only);
        cx.spawn(async move |this, cx| {
            let actions = request.await;
            this.update(cx, |this, cx| {
                // No action for it: the server's own command, when it has one (pyright).
                let command = || this.lsp.read(cx).organize_command(&path).map(lsp_types::CodeActionOrCommand::Command);
                match organize_action(actions).or_else(command) {
                    Some(action) => this.run_fix(path, action, cx),
                    None => this.show_notice("The language server has no imports to organise here.".into(), cx),
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn copy_line_link(&mut self, cx: &mut Context<Self>) {
        self.line_link(false, cx);
    }

    /// The link to the selected lines (or the caret's), copied, or opened in the browser.
    pub(super) fn line_link(&mut self, open: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let (path, first, last) = {
            let e = editor.read(cx);
            let Some(path) = e.path().map(Path::to_path_buf) else {
                return self.show_notice("Save the file first.".into(), cx);
            };
            let range = e.selection.range();
            let (first, _) = e.buffer.point(range.start);
            let (mut last, col) = e.buffer.point(range.end);
            // A selection ending at the start of a line doesn't take that line.
            if col == 0 && last > first {
                last -= 1;
            }
            (path, first + 1, last + 1)
        };
        cx.spawn(async move |this, cx| {
            let link = cx.background_executor().spawn(async move { git::line_link(&path, first, last) }).await;
            this.update(cx, |this, cx| {
                let notice = match link {
                    Ok(link) if open => {
                        cx.open_url(&link);
                        return;
                    }
                    Ok(link) => {
                        crate::system_clipboard::write(cx, gpui::ClipboardItem::new_string(link));
                        if first == last {
                            crate::i18n::t_with("Copied a link to line {first}.", &[("first", &first.to_string())])
                        } else {
                            crate::i18n::t_with(
                                "Copied a link to lines {first}–{last}.",
                                &[("first", &first.to_string()), ("last", &last.to_string())],
                            )
                        }
                    }
                    Err(error) => {
                        crate::i18n::t_with("Couldn't make a link: {error}", &[("error", &error.to_string())])
                    }
                };
                this.show_notice(notice, cx);
            })
            .ok();
        })
        .detach();
    }

    /// What changed since the last save, each change kept or taken back to the file on disk.
    pub(super) fn compare_with_saved(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return self.show_notice("This file hasn't been saved yet.".into(), cx);
        };
        let Ok((saved, _)) = crate::encoding::read(&path) else {
            return self.show_notice("Couldn't read the saved file.".into(), cx);
        };
        self.compare_editor(&editor, saved, "Since it was saved", "Nothing changed since it was saved.", cx);
    }

    /// The file against the clipboard: each difference kept, or changed to the clipboard's.
    pub(super) fn compare_with_clipboard(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let Some(clipboard) = crate::system_clipboard::read(cx).and_then(|item| item.text()) else {
            return self.show_notice("The clipboard has no text.".into(), cx);
        };
        self.compare_editor(&editor, clipboard, "Against the clipboard", "Same as the clipboard.", cx);
    }

    /// Compare with File…: a file picked in the files' list, then the open one against it.
    pub(super) fn pick_file_to_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        self.open_palette_with(PaletteKind::Files, Some("Compare with a file".into()), Vec::new(), window, cx);
        // After opening it: opening the palette closes any before it, which forgets this.
        self.compare_from = Some(editor);
    }

    /// The open file against `path`: each difference kept, or changed to the other file's.
    pub(super) fn compare_with_file(&mut self, editor: &Entity<Editor>, path: &Path, cx: &mut Context<Self>) {
        let Ok((other, _)) = crate::encoding::read(path) else {
            return self.show_notice("Couldn't read that file.".into(), cx);
        };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.compare_editor(
            editor,
            other,
            &crate::i18n::t_with("Against {name}", &[("name", &name.to_string())]),
            &crate::i18n::t_with("Same as {name}.", &[("name", &name.to_string())]),
            cx,
        );
    }

    fn compare_editor(
        &mut self,
        editor: &Entity<Editor>,
        base: String,
        what: &str,
        same: &str,
        cx: &mut Context<Self>,
    ) {
        let changed = editor.update(cx, |editor, cx| {
            editor.start_review(base, cx);
            editor.in_review()
        });
        let notice = if changed { format!("{what}: each change can be kept or taken back.") } else { same.to_string() };
        self.show_notice(notice, cx);
    }

    /// The file against how it was in `commit`: what changed since shows as changes to
    /// keep, or take back to that version, one by one.
    pub(super) fn compare_with(
        &mut self,
        path: &Path,
        commit: git::FileCommit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let encoding = crate::encoding::read(path).map(|(_, e)| e).unwrap_or_default();
        let Some(before) = git::file_at(path, &commit, encoding) else {
            return self.show_notice(
                crate::i18n::t_with("Couldn't read the file as of {0}.", &[("0", &commit.short.to_string())]),
                cx,
            );
        };
        self.open_file(path.to_path_buf(), window, cx);
        let Some(editor) = self.active_editor().cloned() else { return };
        let since = crate::i18n::t_with(
            "Since {0} “{1}”",
            &[("0", &commit.short.to_string()), ("1", &commit.subject.to_string())],
        );
        self.compare_editor(
            &editor,
            before,
            &since,
            &crate::i18n::t_with("Unchanged since {0}.", &[("0", &commit.short.to_string())]),
            cx,
        );
    }

    /// The file against a version Null wrote over: what changed since, to keep or take back.
    pub(super) fn compare_with_version(
        &mut self,
        path: &Path,
        saved: &crate::local_history::Saved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let encoding = crate::encoding::read(path).map(|(_, e)| e).unwrap_or_default();
        let Some(before) = saved.text(encoding) else {
            return self.show_notice("Couldn't read that version.".into(), cx);
        };
        self.open_file(path.to_path_buf(), window, cx);
        let Some(editor) = self.active_editor().cloned() else { return };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let ago = git::ago(saved.time / 1000, now);
        let (what, same) = (
            crate::i18n::t_with("Against the version saved {ago}", &[("ago", &ago.to_string())]),
            crate::i18n::t_with("Same as the version saved {ago}.", &[("ago", &ago.to_string())]),
        );
        self.compare_editor(&editor, before, &what, &same, cx);
    }
}
