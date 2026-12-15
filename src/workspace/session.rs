//! The session: what's open, saved now and then and brought back at launch.

use super::*;

impl Workspace {
    /// The project as it is now: tabs with their caret and scroll, open folders, terminal, window.
    pub(super) fn session(&self, cx: &App) -> crate::session::Session {
        let tabs = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let editor = tab.editor.read(cx);
                let (line, column, top_line) = editor.view_state();
                Some(crate::session::TabState {
                    path: editor.path()?.to_path_buf(),
                    line,
                    column,
                    top_line,
                    side: tab.side,
                    folds: editor.folded_regions(),
                    breakpoints: editor.breakpoints.clone(),
                    conditions: editor.breakpoint_conditions.clone(),
                    bookmarks: editor.bookmarks.clone(),
                    language: editor.chosen_language().map(str::to_string),
                    pinned: tab.pinned,
                })
            })
            .collect::<Vec<_>>();
        // The active tab among those saved (untitled tabs aren't).
        let active = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        let right = self.shown_editor(1).and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        crate::session::Session {
            roots: self.roots.all()[1..].to_vec(),
            active: active.and_then(|p| tabs.iter().position(|t| t.path == p)),
            shown_right: right.and_then(|p| tabs.iter().position(|t| t.path == p)),
            split_ratio: self.is_split().then_some(self.split_ratio),
            terminal_height: (self.terminal_panel.height != TERMINAL_HEIGHT).then_some(self.terminal_panel.height),
            sidebar_width: (self.sidebar_base != SIDEBAR_WIDTH).then_some(self.sidebar_base),
            stacked: self.is_split() && self.stacked,
            tabs,
            expanded: self.tree.read(cx).expanded_folders(),
            recent_files: self.recent_files.iter().take(20).cloned().collect(),
            searches: self.project_search.read(cx).history.clone(),
            terminal_open: self.terminal_panel.open.on,
            window: self.window_state,
        }
    }

    pub(super) fn save_session(&self, cx: &App) {
        if self.waiting_for.is_some() {
            return;
        }
        self.session(cx).save(self.roots.primary());
    }

    /// Saves a moment after things settle, rather than on every change.
    pub(super) fn schedule_session_save(&mut self, cx: &mut Context<Self>) {
        self.session_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            this.update(cx, |this, cx| this.save_session(cx)).ok();
        }));
    }

    /// Opens the project as it was: its tabs (caret and scroll included), folders and terminal.
    pub fn restore_session(&mut self, session: crate::session::Session, window: &mut Window, cx: &mut Context<Self>) {
        // The window's other folders first (those still there), so their folders open below.
        let others: Vec<PathBuf> =
            session.roots.iter().filter(|r| crate::remote::is_remote(r) || r.is_dir()).cloned().collect();
        // (Each added, whichever were already there.)
        if others.into_iter().filter(|r| self.roots.add(r.clone())).count() > 0 {
            self.roots_changed(window, cx);
        }
        self.tree.update(cx, |tree, cx| tree.expand_folders(&session.expanded, cx));
        self.window_state = session.window;
        for tab in &session.tabs {
            let side = tab.side.min(1);
            let other_side_copy = self
                .tabs
                .iter()
                .find(|t| t.side != side && t.editor.read(cx).path() == Some(tab.path.as_path()))
                .map(|t| t.editor.clone());
            match other_side_copy {
                Some(source) => self.add_twin(&source, side, window, cx),
                None => self.open_file_on(tab.path.clone(), Some(side), window, cx),
            }
            if let Some(editor) = self.active_editor() {
                editor.update(cx, |editor, cx| {
                    editor.restore_folds(&tab.folds, cx);
                    let lines = editor.buffer.len_lines();
                    editor.breakpoints = tab.breakpoints.iter().copied().filter(|&l| l < lines).collect();
                    editor.breakpoint_conditions =
                        tab.conditions.iter().filter(|(l, _)| editor.breakpoints.contains(l)).cloned().collect();
                    editor.bookmarks = tab.bookmarks.iter().copied().filter(|&l| l < lines).collect();
                    if let Some(name) = &tab.language {
                        editor.choose_language(crate::editor::language_by_name(name), cx);
                    }
                    editor.restore_view(tab.line, tab.column, tab.top_line, cx)
                });
            }
            // The tab opened for it (a file gone since opens none: nothing to pin).
            if tab.pinned
                && let Some(opened) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.side == side && t.editor.read(cx).path() == Some(tab.path.as_path()))
            {
                opened.pinned = true;
            }
        }
        self.keep_pinned_first();
        if let Some(ratio) = session.split_ratio {
            self.split_ratio = ratio.clamp(0.2, 0.8);
        }
        if let Some(width) = session.sidebar_width {
            self.sidebar_base = width.clamp(SIDEBAR_MIN, SIDEBAR_MAX);
        }
        if let Some(height) = session.terminal_height {
            self.terminal_panel.height = height.max(80.);
        }
        self.stacked = session.stacked;
        // What the right side showed, then the tab that had the keyboard.
        if let Some(right) = session.shown_right.and_then(|i| session.tabs.get(i)) {
            self.open_file(right.path.clone(), window, cx);
        }
        if let Some(active) = session.active.and_then(|i| session.tabs.get(i)) {
            self.open_file(active.path.clone(), window, cx);
        }
        let searches = session.searches.clone();
        self.project_search.update(cx, |search, _| search.history = searches);
        // Opening the tabs moved each to the front of the recent files: put the saved order back.
        for path in session.recent_files.iter().rev() {
            self.recent_files.retain(|p| p != path);
            self.recent_files.insert(0, path.clone());
        }
        if session.terminal_open && !self.terminal_panel.open.on {
            self.toggle_terminal(&ToggleTerminal, window, cx);
        }
        if self.tabs.is_empty() {
            window.focus(&self.focus_handle);
        }
        // Unsaved work from last time, if Null didn't get to close properly.
        self.restore_backups(window, cx);
        // Opening the tabs again isn't somewhere to go back to.
        self.places.back.clear();
        self.places.forward.clear();
    }
}
