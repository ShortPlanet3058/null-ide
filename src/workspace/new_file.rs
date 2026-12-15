//! A new file named first (⌘N): its name typed in its tab, the file's language following
//! as it's typed (colours, snippets, its language server). Return names it, in the folder of
//! the file being worked on; nothing is written until it's saved, and saving needs no
//! dialog. Esc takes the new file back. Any file's name is asked for again the same way (a
//! double-click on its tab, or its menu's Rename…): one on disk is renamed there.

use super::*;
use crate::text_input::{TextInput, TextInputEvent};

impl Workspace {
    /// ⌘N: a new tab, its name asked for right away.
    pub(super) fn new_untitled(&mut self, _: &NewUntitled, window: &mut Window, cx: &mut Context<Self>) {
        // (One already being named: settled first, as clicking away would.)
        self.file_name_left(window, cx);
        let dir = self
            .active_editor()
            .and_then(|e| e.read(cx).path()?.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| self.active_root(cx));
        let editor = cx.new(|cx| Editor::new(Default::default(), None, cx));
        self.add_tab(editor.clone(), window, cx);
        self.name_file(editor, dir, "", window, cx);
    }

    /// A copy of `editor`'s text (unsaved edits too) in a new tab beside it, its name asked
    /// for: "name copy.rs" to type over, in the same folder. Written when saved; Esc drops it.
    pub(super) fn duplicate_tab(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        self.file_name_left(window, cx);
        let read = editor.read(cx);
        let text = read.buffer.to_string();
        let path = read.path().map(Path::to_path_buf);
        let dir = path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_else(|| self.active_root(cx));
        let name = path
            .as_ref()
            .and_then(|p| crate::fs_ops::copy_name(p, &dir).ok())
            .and_then(|copy| copy.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let copy = cx.new(|cx| {
            let mut copy = Editor::new(crate::buffer::Buffer::from_text(&text), None, cx);
            // Not on disk anywhere yet: closing it asks.
            copy.buffer.mark_unsaved();
            copy
        });
        self.add_tab(copy.clone(), window, cx);
        self.name_file(copy, dir, &name, window, cx);
    }

    /// A new file at `path`, named already (⌘P, "Create src/x.rs"): its tab, its language,
    /// nothing written until it's saved. One there by now is opened instead.
    pub(super) fn open_new_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if crate::project_fs::exists(&path) {
            return self.open_file(path, window, cx);
        }
        let lsp = self.lsp.clone();
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(Default::default(), None, cx);
            editor.set_path(path, Some(lsp), cx);
            editor.unborn = true;
            editor
        });
        self.add_tab(editor.clone(), window, cx);
        window.focus(&editor.focus_handle(cx));
        self.refresh_title(window, cx);
        self.schedule_session_save(cx);
    }

    /// Asks for `editor`'s file's name in its tab, in `dir`, starting from `name`.
    pub(super) fn name_file(
        &mut self,
        editor: Entity<Editor>,
        dir: PathBuf,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Name, with its extension", cx);
            input.set_text(name, cx);
            // Named before: its name without the extension selected, to type over.
            let stem = name.rfind('.').filter(|&dot| dot > 0).unwrap_or(name.len());
            input.select_range(0..stem, cx);
            input
        });
        window.focus(&input.focus_handle(cx));
        // The bars back in sight (faded while typing in a file): the name is typed in one.
        self.chrome.set(true, FADE_IN, FADE_OUT);
        let typed = cx.subscribe(&input, |this, _, _: &TextInputEvent, cx| this.file_name_typed(cx));
        // Clicking away keeps a name that can be used, and takes back a new file without one.
        let left = cx.on_blur(&input.focus_handle(cx), window, |this, window, cx| this.file_name_left(window, cx));
        self.file_naming = Some(FileNaming { editor, input, dir, problem: None, _subscriptions: vec![typed, left] });
        self.file_name_typed(cx);
    }

    /// The editor whose file is being named, if any.
    pub(super) fn naming_editor(&self) -> Option<&Entity<Editor>> {
        self.file_naming.as_ref().map(|n| &n.editor)
    }

    /// As the name is typed: the file in the language it says, and a name that can't be
    /// used said so at once.
    fn file_name_typed(&mut self, cx: &mut Context<Self>) {
        let Some(naming) = &mut self.file_naming else { return };
        let name = naming.input.read(cx).text().trim().to_string();
        let kind = crate::editor::language_by_path(Path::new(&name));
        naming.editor.update(cx, |editor, cx| editor.choose_language(kind, cx));
        let own = naming.editor.read(cx).path().map(Path::to_path_buf);
        naming.problem = if name.is_empty() { None } else { file_name_problem(&naming.dir, &name, own.as_deref()) };
        cx.notify();
    }

    /// Return: the file named (written when it's saved), the keys back in it.
    pub(super) fn confirm_file_name(&mut self, _: &ConfirmFileName, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = &mut self.file_naming else { return };
        let name = naming.input.read(cx).text().trim().to_string();
        let own = naming.editor.read(cx).path().map(Path::to_path_buf);
        let problem = match name.is_empty() {
            true => Some(crate::i18n::t("Type a name").to_string()),
            false => file_name_problem(&naming.dir, &name, own.as_deref()),
        };
        if problem.is_some() {
            naming.problem = problem;
            return cx.notify();
        }
        let Some(naming) = self.file_naming.take() else { return };
        let path = naming.dir.join(&name);
        // A file on disk: renamed there (and in all that names it), its tab following.
        let on_disk = own.as_ref().filter(|_| !naming.editor.read(cx).unborn).cloned();
        if let Some(from) = on_disk {
            naming.editor.update(cx, |editor, cx| editor.choose_language(None, cx));
            if from != path {
                if let Some(parent) = path.parent().filter(|p| !crate::project_fs::exists(p))
                    && let Err(e) = crate::project_fs::create_dir_all(parent)
                {
                    let e = crate::i18n::t_with("Couldn't create the folder: {e}", &[("e", &e.to_string())]);
                    return self.show_notice(e, cx);
                }
                self.rename_file(from, path, cx);
            }
            window.focus(&naming.editor.focus_handle(cx));
            return cx.notify();
        }
        let lsp = self.lsp.clone();
        naming.editor.update(cx, |editor, cx| {
            editor.set_path(path, Some(lsp), cx);
            // What its name says now, not what it said while typed.
            editor.choose_language(None, cx);
            editor.unborn = true;
        });
        if let Some(ix) = self.tabs.iter().position(|t| t.editor == naming.editor) {
            self.activate(ix, window, cx);
        }
        window.focus(&naming.editor.focus_handle(cx));
        self.refresh_title(window, cx);
        self.schedule_session_save(cx);
        cx.notify();
    }

    /// Esc: a new file taken back (its tab closed), or one being named again left as it was.
    pub(super) fn cancel_file_name(&mut self, _: &CancelFileName, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = self.file_naming.take() else { return };
        let named_before = naming.editor.read(cx).path().is_some();
        naming.editor.update(cx, |editor, cx| editor.choose_language(None, cx));
        match self.tabs.iter().position(|t| t.editor == naming.editor) {
            Some(ix) if !named_before => self.remove_tab(ix, window, cx),
            Some(ix) => {
                self.activate(ix, window, cx);
                window.focus(&naming.editor.focus_handle(cx));
            }
            None => {}
        }
        cx.notify();
    }

    /// The field left (clicked away, another ⌘N): a name that can be used is kept;
    /// otherwise as Esc.
    fn file_name_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = &self.file_naming else { return };
        let name = naming.input.read(cx).text().trim().to_string();
        let own = naming.editor.read(cx).path().map(Path::to_path_buf);
        if !name.is_empty() && file_name_problem(&naming.dir, &name, own.as_deref()).is_none() {
            self.confirm_file_name(&ConfirmFileName, window, cx);
        } else {
            self.cancel_file_name(&CancelFileName, window, cx);
        }
    }

    /// A file's name asked for again in its tab (a double-click on its name, its menu's
    /// Rename…): a file not saved yet is just named again; one on disk is renamed (moved,
    /// with "folder/name"), what names it following, as a rename in the files does.
    pub(super) fn rename_in_tab(&mut self, editor: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else { return };
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| self.active_root(cx));
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.name_file(editor.clone(), dir, &name, window, cx);
    }

    /// The field in a tab, in place of its name: the language's logo as typed, and the
    /// folder it goes in (or what's wrong with the name).
    pub(super) fn render_file_naming(&self, theme: &Theme, cx: &App) -> Option<AnyElement> {
        let naming = self.file_naming.as_ref()?;
        let name = naming.input.read(cx).text().trim().to_string();
        let logo = crate::file_icons::for_path(Path::new(&name))
            .map(|logo| svg().path(logo).size(px(11.)).flex_none().text_color(theme.muted));
        let root = self.roots.root_for(&naming.dir);
        let folder = match naming.dir.strip_prefix(root) {
            Ok(inside) if inside.as_os_str().is_empty() => {
                root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            }
            Ok(inside) => inside.display().to_string(),
            Err(_) => naming.dir.display().to_string(),
        };
        let (said, color) = match &naming.problem {
            Some(problem) => (crate::i18n::t(problem.clone()).to_string(), theme.error),
            None => (crate::i18n::t_with("in {folder}", &[("folder", &folder)]), theme.faint),
        };
        Some(
            div()
                .key_context("FileName")
                .debug_selector(|| "file naming".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .children(logo)
                .child(
                    div()
                        .w(px(170.))
                        .px(px(4.))
                        .rounded(px(ui::R_KEY))
                        .border_1()
                        .border_color(if naming.problem.is_some() { theme.error } else { theme.caret })
                        .text_color(theme.foreground)
                        .child(naming.input.clone()),
                )
                .child(
                    div().flex_none().max_w(px(220.)).truncate().text_size(px(ui::T_SM)).text_color(color).child(said),
                )
                .into_any_element(),
        )
    }
}

/// What's wrong with `name` for a new file in `dir`, if anything: a name that isn't one,
/// or a file already there (`own`: where the file being named again already is, not in
/// the way of itself).
fn file_name_problem(dir: &Path, name: &str, own: Option<&Path>) -> Option<String> {
    if let Err(problem) = crate::fs_ops::check_name(name, true) {
        return Some(problem);
    }
    let path = dir.join(name);
    (Some(path.as_path()) != own && crate::project_fs::exists(&path))
        .then(|| crate::i18n::t_with("{name} is already there", &[("name", name)]))
}
