//! Saving, and backups of unsaved work.

use super::*;

impl Workspace {
    /// Saves `editor` once typing has paused, unless it's typed in again first.
    pub(super) fn save_after_pause(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let weak = editor.downgrade();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AutoSave::PAUSE).await;
            if let Some(editor) = weak.upgrade() {
                cx.update(|cx| Self::save_if_named(&editor, cx)).ok();
                this.update(cx, |this, _| this.auto_saves.remove(&editor.entity_id())).ok();
            }
        });
        self.auto_saves.insert(editor.entity_id(), task);
    }

    /// Saves a file with unsaved changes, if it has a name to save under.
    pub(super) fn save_if_named(editor: &Entity<Editor>, cx: &mut App) {
        let e = editor.read(cx);
        // Not over a file that changed on disk: that waits for a save that asks.
        if e.buffer.is_dirty() && e.path().is_some() && !e.disk_changed {
            editor.update(cx, |editor, cx| editor.save_by_itself(cx));
        }
    }

    /// The keys gone into a terminal: with files saving when left, the files shown are
    /// saved (a build or a test run there then sees them as they're shown).
    pub(super) fn went_to_the_terminal(&mut self, cx: &mut Context<Self>) {
        if cx.global::<Settings>().auto_save != AutoSave::WhenLeaving {
            return;
        }
        let shown: Vec<Entity<Editor>> = self.shown.iter().flatten().cloned().collect();
        for editor in shown {
            Self::save_if_named(&editor, cx);
        }
    }

    /// Saves every open file that has a name.
    pub(super) fn save_named_tabs(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            let dirty = tab.editor.read(cx).buffer.is_dirty() && tab.editor.read(cx).path().is_some();
            if dirty {
                tab.editor.update(cx, |editor, cx| editor.save_to_disk(cx));
            }
        }
    }

    /// Keeps the unsaved work in Null's own folder a moment after typing stops, so a
    /// crash or a forced quit doesn't lose it.
    pub(super) fn schedule_backup(&mut self, cx: &mut Context<Self>) {
        const PAUSE: Duration = Duration::from_secs(2);
        self.backup_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            this.update(cx, |this, cx| this.write_backups(cx)).ok();
        }));
    }

    /// Whether any open file has changes not saved.
    pub fn has_unsaved(&self, cx: &App) -> bool {
        self.tabs.iter().any(|t| t.editor.read(cx).buffer.is_dirty())
    }

    /// The unsaved files: path (None for a new one) and text, a file open twice once.
    /// The unsaved files: path, text, and whether the file changed on disk under the edits.
    pub(super) fn unsaved_files(&self, cx: &App) -> Vec<(Option<PathBuf>, String, bool)> {
        let mut unsaved: Vec<(Option<PathBuf>, String, bool)> = Vec::new();
        for tab in &self.tabs {
            let editor = tab.editor.read(cx);
            let path = editor.path().map(Path::to_path_buf);
            if editor.buffer.is_dirty() && (path.is_none() || !unsaved.iter().any(|(p, _, _)| *p == path)) {
                unsaved.push((path, editor.buffer.to_string(), editor.disk_changed));
            }
        }
        unsaved
    }

    pub(super) fn backups_of(unsaved: Vec<(Option<PathBuf>, String, bool)>) -> Vec<crate::session::Backup> {
        unsaved
            .into_iter()
            .map(|(path, text, changed_on_disk)| {
                // Changed on disk under the edits: no fingerprint, so the file reads as
                // changed when they're brought back, and saving asks first (the disk as it
                // is now would make that change look like the one the edits started from).
                let disk = path.as_deref().filter(|_| !changed_on_disk).and_then(crate::session::disk_fingerprint);
                crate::session::Backup { path, text, disk }
            })
            .collect()
    }

    pub(super) fn write_backups(&mut self, cx: &mut Context<Self>) {
        // (A `--wait` window keeps nothing for the project: it's git's message, not its work.)
        if self.waiting_for.is_some() {
            return;
        }
        let root = self.roots.primary().to_path_buf();
        let unsaved = self.unsaved_files(cx);
        let turn = crate::session::backup_turn();
        cx.background_executor()
            .spawn(async move { crate::session::save_backups_in_turn(&root, &Self::backups_of(unsaved), turn) })
            .detach();
    }

    /// Null quitting without asking (logging out, the Mac restarting): unsaved work is
    /// kept now, not a moment later, so it comes back next time.
    pub(super) fn write_backups_now(&mut self, cx: &mut Context<Self>) {
        if self.quitting || self.waiting_for.is_some() {
            return;
        }
        let root = self.roots.primary().to_path_buf();
        let turn = crate::session::backup_turn();
        crate::session::save_backups_in_turn(&root, &Self::backups_of(self.unsaved_files(cx)), turn);
    }

    /// ⌘⇧N: another window, on a folder chosen for it.
    pub(super) fn new_window(&mut self, _: &NewWindow, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open in New Window".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = Self::chosen(paths.await, &this, PathFor::NewWindow, cx) else { return };
            if let Some(folder) = paths.into_iter().next() {
                cx.update(|_, cx| crate::open_project_window(folder, None, cx)).ok();
            }
        })
        .detach();
    }

    /// After opening a project: unsaved work left from last time comes back, unsaved.
    pub(super) fn restore_backups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.roots.primary().to_path_buf();
        let backups = crate::session::load_backups(&root);
        if backups.is_empty() {
            return;
        }
        let mut changed_on_disk = 0;
        for backup in &backups {
            // A notebook's unsaved cells (or its JSON, from an older Null), into a copy that
            // writes them back the same way; else a new file holds them, the notebook untouched.
            let text = match &backup.path {
                Some(path) if path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ipynb")) => {
                    let (opened, _) = crate::encoding::read(path).unwrap_or_default();
                    let as_cells = crate::notebook::to_cells_text(&opened).is_some();
                    let backup_is_json = crate::notebook::is_notebook(&backup.text);
                    match (as_cells, backup_is_json) {
                        (true, true) => crate::notebook::to_cells_text(&backup.text),
                        (true, false) | (false, true) => Some(backup.text.clone()),
                        (false, false) => None,
                    }
                }
                _ => Some(backup.text.clone()),
            };
            let (path, text) = match text {
                Some(text) => (backup.path.clone(), text),
                None => (None, backup.text.clone()),
            };
            let editor = match &path {
                Some(path) if path.is_file() => {
                    if backup.disk != crate::session::disk_fingerprint(path) {
                        changed_on_disk += 1;
                    }
                    self.open_file(path.clone(), window, cx);
                    self.tabs
                        .iter()
                        .find(|t| t.editor.read(cx).path() == Some(path.as_path()))
                        .map(|t| t.editor.clone())
                }
                // No file (a new one, or since deleted): a new file holding the text.
                _ => {
                    let editor = cx.new(|cx| Editor::new(Default::default(), None, cx));
                    self.add_tab(editor.clone(), window, cx);
                    Some(editor)
                }
            };
            let disk_changed = path.as_ref().is_some_and(|p| backup.disk != crate::session::disk_fingerprint(p));
            if let Some(editor) = editor {
                editor.update(cx, |editor, cx| {
                    editor.restore_unsaved(&text, cx);
                    // Written over a file that changed since: saving asks first.
                    editor.disk_changed |= disk_changed && editor.buffer.is_dirty();
                });
            }
        }
        let files = if backups.len() == 1 {
            "1 file".to_string()
        } else {
            crate::i18n::t_with("{0} files", &[("0", &(backups.len()).to_string())])
        };
        let mut notice = crate::i18n::t_with(
            "Brought back unsaved changes to {files} from last time",
            &[("files", &files.to_string())],
        );
        if changed_on_disk > 0 {
            notice.push_str(", though a file changed on disk since: check before saving");
        }
        self.show_notice(notice, cx);
    }

    /// Save from anywhere in the window: the open file is saved even when the
    /// keyboard is in the tree or the terminal.
    pub(super) fn save_active(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        // ⌘S while a new file is being named: named as typed, then saved there.
        if self.file_naming.is_some() {
            self.confirm_file_name(&ConfirmFileName, window, cx);
            if self.file_naming.is_some() {
                return;
            }
        }
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.save_from_keyboard(cx));
        }
    }

    pub(super) fn save_without_formatting(
        &mut self,
        _: &SaveWithoutFormatting,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.save_as_is(cx));
        }
    }

    pub(super) fn save_all(&mut self, _: &SaveAll, _: &mut Window, cx: &mut Context<Self>) {
        let dirty: Vec<Entity<Editor>> =
            self.tabs.iter().map(|t| t.editor.clone()).filter(|e| e.read(cx).buffer.is_dirty()).collect();
        let count = dirty.len();
        // (Untitled ones, and ones changed on disk, are asked about instead: not failures.)
        let unsaved: Vec<String> = dirty
            .into_iter()
            .filter_map(|e| {
                e.update(cx, |e, cx| {
                    let failed = !e.save_to_disk(cx) && e.path().is_some() && !e.disk_changed;
                    failed.then(|| e.file_name())
                })
            })
            .collect();
        // (All saved: nothing to say.)
        if count > 1 && !unsaved.is_empty() {
            self.show_notice(
                crate::i18n::t_with(
                    "Couldn't write {0}; the rest are saved.",
                    &[("0", &(unsaved.join(", ")).to_string())],
                ),
                cx,
            );
        }
    }

    pub(super) fn save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_editor().is_some_and(|e| e.read(cx).preview.is_some()) {
            return self.show_notice("Only text files are saved from Null.".into(), cx);
        }
        if let Some(editor) = self.active_editor().cloned() {
            self.ask_where_to_save(editor, window, cx);
        }
    }

    /// Asks for a location, then saves the editor there.
    /// Saving a file that changed on disk under unsaved edits: which version stays.
    pub(super) fn resolve_save_conflict(
        &mut self,
        editor: Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = editor.read(cx).file_name();
        let answer = crate::modal::ask(
            window,
            PromptLevel::Warning,
            &crate::i18n::t_with(
                "{name} changed on disk since you started editing it.",
                &[("name", &name.to_string())],
            ),
            Some("Saving writes your version over it. Reloading takes the one on disk, losing your edits."),
            &["Save Mine", "Reload from Disk", "Cancel"],
            cx,
        );
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            editor
                .update(cx, |editor, cx| match answer {
                    Ok(0) => {
                        editor.overwrite_disk(cx);
                    }
                    Ok(1) => {
                        editor.revert_to_disk(cx);
                    }
                    _ => {}
                })
                .ok();
        })
        .detach();
    }

    pub(super) fn ask_where_to_save(&mut self, editor: Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let current = editor.read(cx).path().map(Path::to_path_buf);
        let dir =
            current.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_else(|| self.active_root(cx));
        // Untitled: a name from what it holds (`Trip to Lyon.md`, `untitled.py`).
        let name = match current.as_ref().and_then(|p| p.file_name()) {
            Some(name) => name.to_string_lossy().into_owned(),
            None => editor.read(cx).suggested_name(),
        };
        let answer = cx.prompt_for_new_path(&dir, Some(&name));
        let lsp = self.lsp.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = answer.await else { return };
            this.update_in(cx, |this, window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.saving_as(&path);
                    editor.set_path(path.clone(), Some(lsp), cx);
                    editor.save_to_disk(cx);
                });
                if let Some(ix) = this.tabs.iter().position(|t| t.editor == editor) {
                    this.activate(ix, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }
}
