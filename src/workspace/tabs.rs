//! Tabs: opening files into them, the two sides, closing, pinning, switching, moving.

use super::*;

impl Workspace {
    pub(super) fn active_editor(&self) -> Option<&Entity<Editor>> {
        self.active.and_then(|ix| self.tabs.get(ix)).map(|tab| &tab.editor)
    }

    /// Opens a file in a tab, or switches to it if it's already open (on either side).
    pub fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file_on(path, None, window, cx);
    }

    /// Opens a file on `side`, or the side being worked in.
    pub(super) fn open_file_on(
        &mut self,
        path: PathBuf,
        side: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file_as(path, side, false, window, cx);
    }

    /// A file looked at in passing (one click in the files): in the passing tab, which it
    /// replaces, unless it's open already.
    pub(super) fn open_file_passing(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let passing = cx.global::<Settings>().preview_tabs;
        self.open_file_as(path, None, passing, window, cx);
    }

    /// Opens a file (see `open_file_on`). Opened on purpose (not `passing`), it's kept: a
    /// passing tab showing it stays.
    fn open_file_as(
        &mut self,
        path: PathBuf,
        side: Option<usize>,
        passing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Open on both sides: the copy on the side asked for (or being worked in).
        let wanted = side.unwrap_or_else(|| self.focused_side());
        let copies: Vec<usize> =
            (0..self.tabs.len()).filter(|&i| self.tabs[i].editor.read(cx).path() == Some(path.as_path())).collect();
        if let Some(&ix) = copies.iter().find(|&&i| self.tabs[i].side == wanted).or(copies.first()) {
            if !passing {
                self.tabs[ix].passing = false;
            }
            self.activate(ix, window, cx);
            return;
        }
        // The one passing on that side gives way (it was never edited, or it'd be kept).
        let gives_way = passing
            .then(|| {
                self.tabs
                    .iter()
                    .find(|t| t.passing && t.side == wanted && !t.pinned && !t.editor.read(cx).buffer.is_dirty())
            })
            .flatten()
            .map(|t| t.editor.clone());
        let lsp = self.lsp.clone();
        // A very big file: its tab at once, a stand-in until it's read in the background (a
        // gigabyte would hold the window still for seconds).
        // (One on a server too: reading it waits on the network.)
        let remote = crate::remote::is_remote(&path);
        let meta = if remote { None } else { std::fs::metadata(&path).ok() };
        // A pipe, socket or device isn't a file to read: reading a pipe waits for whoever
        // writes to it (the window would hang on it), a device never ends.
        if meta.as_ref().is_some_and(|m| !m.is_file() && !m.is_dir()) {
            let name =
                path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
            return self.show_notice(
                crate::i18n::t_with(
                    "{name} isn't a file Null can open (a pipe, socket or device).",
                    &[("name", &name.to_string())],
                ),
                cx,
            );
        }
        let size = meta.map_or(0, |m| m.len());
        let editor = if size > READ_IN_BACKGROUND_FROM || remote {
            let editor = cx.new(|cx| Editor::stand_in(path.clone(), size, cx));
            self.read_in_background(editor.clone(), path, window, cx);
            editor
        } else {
            cx.new(|cx| Editor::open(path, Some(lsp), cx))
        };
        self.add_tab_on(editor.clone(), side, window, cx);
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.editor == editor) {
            tab.passing = passing;
        }
        if let Some(old) = gives_way.and_then(|old| self.tabs.iter().position(|t| t.editor == old)) {
            self.remove_tab(old, window, cx);
            // Only looked at: not for Reopen Closed Tab.
            self.recently_closed.pop();
        }
    }

    /// A very big file read off the main thread, then its editor in its stand-in's place
    /// (in its tab, shown where it was, with the keyboard if it had it). Closed meanwhile:
    /// nothing.
    fn read_in_background(
        &mut self,
        stand_in: Entity<Editor>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let began = crate::trace::on().then(|| (path.clone(), std::time::Instant::now()));
        cx.spawn_in(window, async move |this, cx| {
            let read = cx.background_executor().spawn(async move { Editor::read_file(path) }).await;
            this.update_in(cx, |this, window, cx| this.swap_in(stand_in, read, began, window, cx)).ok();
        })
        .detach();
    }

    fn swap_in(
        &mut self,
        stand_in: Entity<Editor>,
        read: crate::editor::ReadFile,
        began: Option<(PathBuf, std::time::Instant)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.tabs.iter().position(|t| t.editor == stand_in) else { return };
        let lsp = self.lsp.clone();
        let editor = cx.new(|cx| Editor::from_read(read, began, Some(lsp), cx));
        // Unsaved text from last time (kept after a crash, or by keep_unsaved), then where
        // it was: on the file as read.
        if let Some(text) = stand_in.read(cx).unsaved_asked() {
            editor.update(cx, |e, cx| e.restore_unsaved(&text, cx));
        }
        if let Some((line, column, top)) = stand_in.read(cx).view_asked() {
            editor.update(cx, |e, cx| match top {
                Some(top) => e.restore_view(line, column, top, cx),
                None => e.set_caret_point((line, column), cx),
            });
        }
        let focused = stand_in.focus_handle(cx).is_focused(window);
        let subscriptions = self.tab_subscriptions(&editor, window, cx);
        let tab = &mut self.tabs[ix];
        tab.editor = editor.clone();
        tab._subscriptions = subscriptions;
        for shown in &mut self.shown {
            if shown.as_ref() == Some(&stand_in) {
                *shown = Some(editor.clone());
            }
        }
        let (was, now) = (stand_in.entity_id(), editor.entity_id());
        for used in &mut self.used {
            if *used == was {
                *used = now;
            }
        }
        if focused {
            window.focus(&editor.focus_handle(cx));
        }
        self.refresh_title(window, cx);
        cx.notify();
    }

    /// The tab showing `editor` kept: no longer passing.
    pub(super) fn keep_tab(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| &t.editor == editor && t.passing) {
            tab.passing = false;
            cx.notify();
        }
    }

    /// A Markdown file's preview on the other side, kept up to date as you write in this one.
    pub(super) fn open_preview_to_the_side(
        &mut self,
        _: &OpenPreviewToTheSide,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.active_editor().cloned() else { return };
        if !source.read(cx).is_markdown() {
            return self.show_notice("The preview is for Markdown files.".into(), cx);
        }
        self.open_on_other_side(window, cx);
        if let Some(twin) = self.twins_of(&source, cx).first() {
            twin.update(cx, |twin, cx| {
                twin.reading = true;
                cx.notify();
            });
        }
        // Writing goes on in the source.
        if let Some(at) = self.tabs.iter().position(|t| t.editor == source) {
            self.activate(at, window, cx);
        }
    }

    /// A web page in the browser, as it is and as it'll be after each save: its project
    /// folder served on this computer only, the page loading again when what it loaded
    /// changes.
    pub(super) fn preview_in_browser(&mut self, _: &PreviewInBrowser, _: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_path(cx) else {
            return self.show_notice("Save the page first: the browser shows a file.".into(), cx);
        };
        if !crate::editor::is_web_page(&path) {
            return self.show_notice("Preview in Browser is for web pages (.html).".into(), cx);
        }
        // Its project's folder, so its links up a level (../css) work; else its own.
        let root = if self.roots.contains(&path) {
            self.roots.root_for(&path).to_path_buf()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_default()
        };
        if self.live_preview.as_ref().is_none_or(|live| live.root != root) {
            match crate::live_preview::LivePreview::start(root) {
                Ok(live) => self.live_preview = Some(live),
                Err(e) => {
                    return self.show_notice(
                        crate::i18n::t_with("Couldn't start the preview: {e}", &[("e", &e.to_string())]),
                        cx,
                    );
                }
            }
        }
        if let Some(url) = self.live_preview.as_ref().and_then(|live| live.url_of(&path)) {
            cx.open_url(&url);
            self.show_notice("In your browser: it loads again each time the page or its files change.".into(), cx);
        }
        cx.notify();
    }

    pub(super) fn stop_live_preview(&mut self, _: &StopLivePreview, _: &mut Window, cx: &mut Context<Self>) {
        if self.live_preview.take().is_some() {
            self.show_notice("The browser preview stopped.".into(), cx);
        }
        cx.notify();
    }

    /// A Markdown preview beside its source follows it: the block at the source's top
    /// is at the preview's. Scrolled by hand, the preview leads: the source follows it.
    fn sync_preview(&mut self, source: &Entity<Editor>, cx: &mut Context<Self>) {
        // (A Markdown file's lines are its preview's; a notebook's JSON lines aren't.)
        if !source.read(cx).is_markdown() {
            return;
        }
        if source.read(cx).reading {
            let preview = source;
            let Some(line) = preview.update(cx, |p, _| p.take_preview_scroll()) else { return };
            for twin in self.twins_of(preview, cx) {
                if !twin.read(cx).reading {
                    twin.update(cx, |source, cx| source.show_line_at_top(line, cx));
                }
            }
            return;
        }
        let line = source.read(cx).top_line();
        for twin in self.twins_of(source, cx) {
            if twin.read(cx).reading {
                twin.update(cx, |preview, cx| preview.follow_source_line(line, cx));
            }
        }
    }

    /// The other copies of a file open on both sides.
    fn twins_of(&self, editor: &Entity<Editor>, cx: &App) -> Vec<Entity<Editor>> {
        let Some(path) = editor.read(cx).path() else { return Vec::new() };
        self.tabs
            .iter()
            .filter(|t| &t.editor != editor && t.editor.read(cx).path() == Some(path))
            .map(|t| t.editor.clone())
            .collect()
    }

    /// ⌃⌥⌘→: the current file on the other side too, both copies kept the same as you type.
    pub(super) fn open_on_other_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let source = self.tabs[ix].editor.clone();
        if source.read(cx).path().is_none() {
            return self.show_notice("Save the file first to open it on both sides.".into(), cx);
        }
        let other = 1 - self.tabs[ix].side.min(1);
        // A new split (⌃⌥⌘→): side by side, however the last one was.
        if !self.is_split() {
            self.stacked = false;
        }
        if let Some(twin) = self.twins_of(&source, cx).first()
            && let Some(at) = self.tabs.iter().position(|t| &t.editor == twin)
        {
            return self.activate(at, window, cx);
        }
        self.add_twin(&source, other, window, cx);
    }

    /// Open to the Side (⌥-click in the files): the file in the other half of the window,
    /// split if it isn't; already open on this side, a second copy there.
    pub(super) fn open_to_the_side(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let other = if self.is_split() { 1 - self.focused_side().min(1) } else { 1 };
        if !self.is_split() {
            self.stacked = false;
        }
        let open_here = self.tabs.iter().find(|t| t.side != other && t.editor.read(cx).path() == Some(path.as_path()));
        let open_there = self.tabs.iter().any(|t| t.side == other && t.editor.read(cx).path() == Some(path.as_path()));
        match open_here.map(|t| t.editor.clone()) {
            Some(source) if !open_there => self.add_twin(&source, other, window, cx),
            _ => self.open_file_on(path, Some(other), window, cx),
        }
    }

    pub(super) fn add_twin(
        &mut self,
        source: &Entity<Editor>,
        side: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // (Its file still being read: nothing to share yet.)
        if source.read(cx).is_opening() {
            return self.show_notice("It's still opening.".into(), cx);
        }
        let lsp = self.lsp.clone();
        // An image has no text to share: the other side shows the file too.
        if source.read(cx).preview.is_some()
            && let Some(path) = source.read(cx).path().map(Path::to_path_buf)
        {
            let copy = cx.new(|cx| Editor::open(path, None, cx));
            return self.add_tab_on(copy, Some(side), window, cx);
        }
        let Some(from) = source.read(cx).twin_source() else { return };
        let twin = cx.new(|cx| Editor::twin(from, Some(lsp), cx));
        self.twin_seen.insert(source.entity_id(), source.read(cx).buffer.revision());
        self.twin_seen.insert(twin.entity_id(), twin.read(cx).buffer.revision());
        self.add_tab_on(twin, Some(side), window, cx);
    }

    /// Passes an edit in one copy of a file to its other copy.
    fn sync_twins(&mut self, source: &Entity<Editor>, cx: &mut Context<Self>) {
        let twins = self.twins_of(source, cx);
        if twins.is_empty() {
            return;
        }
        let (edits, text, revision, saved) = {
            let buffer = &source.read(cx).buffer;
            let since = self.twin_seen.get(&source.entity_id()).copied();
            let edits = since.and_then(|s| buffer.edits_since(s).map(|e| e.cloned().collect::<Vec<_>>()));
            (edits, buffer.rope().clone(), buffer.revision(), !buffer.is_dirty())
        };
        for twin in twins {
            twin.update(cx, |twin, cx| twin.apply_twin_edits(edits.clone(), &text, saved, cx));
            // What it just took from here isn't passed back.
            self.twin_seen.insert(twin.entity_id(), twin.read(cx).buffer.revision());
        }
        self.twin_seen.insert(source.entity_id(), revision);
    }

    pub(super) fn is_split(&self) -> bool {
        self.tabs.iter().any(|t| t.side == 1)
    }

    /// The side being worked in.
    pub(super) fn focused_side(&self) -> usize {
        self.active.and_then(|i| self.tabs.get(i)).map_or(0, |t| t.side)
    }

    /// The editor a side shows, if it shows one.
    pub(super) fn shown_editor(&self, side: usize) -> Option<&Entity<Editor>> {
        self.shown[side].as_ref().filter(|e| self.tabs.iter().any(|t| &t.editor == *e && t.side == side))
    }

    /// Tabs on `side`, by index.
    /// How the tests of the files shown did, as dots in their gutters (see
    /// `Editor::test_marks`); handed over only when changed.
    pub(super) fn show_test_marks(&mut self, cx: &mut Context<Self>) {
        let shown: Vec<Entity<Editor>> = self.shown.iter().flatten().cloned().collect();
        for editor in shown {
            let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else { continue };
            let marks: Vec<(usize, u8)> = self
                .tests_panel
                .found
                .iter()
                .flat_map(|files| files.iter())
                .filter(|file| file.path == path)
                .flat_map(|file| &file.tests)
                .filter_map(|test| {
                    let status = match self.tests_panel.status.get(&(path.clone(), test.id.clone()))? {
                        TestStatus::Running => 0,
                        TestStatus::Passed => 1,
                        TestStatus::Failed => 2,
                    };
                    Some((test.line, status))
                })
                .collect();
            if editor.read(cx).test_marks != marks {
                editor.update(cx, |editor, cx| {
                    editor.test_marks = marks;
                    cx.notify();
                });
            }
        }
    }

    /// ⌘1…⌘9 (see `GoToTab`).
    pub(super) fn go_to_tab(&mut self, &GoToTab(n): &GoToTab, window: &mut Window, cx: &mut Context<Self>) {
        let side = self.active.map_or(0, |a| self.tabs[a].side);
        let tabs = self.side_tabs(side);
        let at = if n >= 9 { tabs.last() } else { tabs.get(n.saturating_sub(1)) };
        if let Some(&ix) = at {
            self.show_tab(ix, true, window, cx);
        }
    }

    pub(super) fn side_tabs(&self, side: usize) -> Vec<usize> {
        (0..self.tabs.len()).filter(|&i| self.tabs[i].side == side).collect()
    }

    pub(super) fn add_tab(&mut self, editor: Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        self.add_tab_on(editor, None, window, cx);
    }

    fn add_tab_on(&mut self, editor: Entity<Editor>, side: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let side = side.unwrap_or_else(|| self.focused_side());
        let subscriptions = self.tab_subscriptions(&editor, window, cx);
        // Next to the current tab when it's on the same side, else at the end of that side.
        let ix = match self.active {
            Some(a) if self.tabs.get(a).is_some_and(|t| t.side == side) => a + 1,
            _ => self.side_tabs(side).last().map_or(self.tabs.len(), |&i| i + 1),
        };
        if let Some(a) = self.active.filter(|&a| a >= ix) {
            self.active = Some(a + 1);
        }
        self.tabs.insert(
            ix,
            Tab { editor: editor.clone(), side, pinned: false, passing: false, _subscriptions: subscriptions },
        );
        // Among pinned tabs, it goes after them: shown wherever it ended up.
        self.keep_pinned_first();
        let ix = self.tabs.iter().position(|t| t.editor == editor).unwrap_or(ix);
        self.activate(ix, window, cx);
    }

    /// What the workspace hears from a tab's editor.
    fn tab_subscriptions(
        &mut self,
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 2] {
        let editor = editor.clone();
        self.give_notes(&editor, cx);
        [
            cx.observe(&editor, |this, editor, cx| {
                this.sync_preview(&editor, cx);
                cx.notify();
            }),
            cx.subscribe_in(&editor, window, |this, editor, event, window, cx| match event {
                EditorEvent::Edited => {
                    if editor.read(cx).in_review() {
                        this.review_moved(editor, cx);
                    }
                    // Edited: worth keeping, and its copy on the other side too.
                    this.keep_tab(editor, cx);
                    for twin in this.twins_of(editor, cx) {
                        this.keep_tab(&twin, cx);
                    }
                    if let Some(path) = editor.read(cx).path() {
                        let place = Place { path: path.to_path_buf(), point: editor.read(cx).caret_point() };
                        this.places.last_edit = Some(place);
                    }
                    this.schedule_backup(cx);
                    if cx.global::<Settings>().auto_save == AutoSave::AfterPause {
                        this.save_after_pause(editor, cx);
                    }
                    this.sync_twins(editor, cx);
                    this.share_unsaved(editor, cx);
                    if cx.global::<Settings>().fade_bars_while_typing {
                        this.chrome.set(false, FADE_IN, FADE_OUT);
                    }
                    this.refresh_title(window, cx);
                    cx.notify();
                }
                // Hand edits to the settings file take effect when saved.
                EditorEvent::ReadFromDisk => {
                    // Its other copy has what's on disk too (reloaded itself, or given it now):
                    // the read isn't replayed on it as an edit (that doubled its end).
                    this.share_unsaved(editor, cx);
                    let (text, saved, on_disk, notebook) = {
                        let e = editor.read(cx);
                        (e.buffer.rope().clone(), !e.buffer.is_dirty(), e.on_disk, e.notebook.clone())
                    };
                    for twin in this.twins_of(editor, cx) {
                        if *twin.read(cx).buffer.rope() != text {
                            twin.update(cx, |t, cx| t.apply_twin_edits(None, &text, saved, cx));
                        }
                        // What's on disk, as this copy has it: no change on disk left to ask about.
                        if saved {
                            twin.update(cx, |t, _| {
                                t.on_disk = on_disk;
                                t.notebook = notebook.clone();
                                t.disk_changed = false;
                            });
                        }
                        this.twin_seen.insert(twin.entity_id(), twin.read(cx).buffer.revision());
                    }
                    this.twin_seen.insert(editor.entity_id(), editor.read(cx).buffer.revision());
                }
                EditorEvent::Saved => {
                    if let (Some(live), Some(path)) = (&this.live_preview, editor.read(cx).path()) {
                        live.saved(path);
                    }
                    if let Some(path) = editor.read(cx).path().map(Path::to_path_buf) {
                        let text = editor.read(cx).buffer.to_string();
                        this.tests_saved(path, text, cx);
                    }
                    // Saved while an AI task works: that file's change is yours too.
                    // (Not the saves that start it: those are in the copy it's compared with.)
                    if let Some(run) = this.ai_task.as_mut().filter(|r| matches!(r.state, TaskState::Running))
                        && let Some(path) = editor.read(cx).path()
                    {
                        run.yours.insert(path.to_path_buf());
                    }
                    this.schedule_backup(cx);
                    this.refresh_git_status(cx);
                    // Saving (and tidying) one copy saves the other: same text, same file.
                    this.sync_twins(editor, cx);
                    let (text, on_disk, notebook) = {
                        let e = editor.read(cx);
                        (e.buffer.rope().clone(), e.on_disk, e.notebook.clone())
                    };
                    for twin in this.twins_of(editor, cx) {
                        twin.update(cx, |twin, cx| {
                            // Saved only if it reads the same: what's on disk now is this.
                            if *twin.buffer.rope() == text {
                                twin.buffer.mark_saved();
                                twin.on_disk = on_disk;
                                twin.notebook = notebook.clone();
                                twin.disk_changed = false;
                            }
                            cx.notify();
                        });
                    }
                    this.share_unsaved(editor, cx);
                    this.refresh_title(window, cx);
                    // A theme of yours, saved: shown as it is now, if it's the one in use.
                    let own = crate::theme::own::folder();
                    let theme_file = editor
                        .read(cx)
                        .path()
                        .filter(|p| p.parent() == own.as_deref())
                        .map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                    if let Some(name) = theme_file {
                        this.theme_saved(&name, cx);
                    }
                    let root = this.tree.read(cx).root().to_path_buf();
                    let path = editor.read(cx).path();
                    if path == Some(crate::settings::project_file(&root).as_path())
                        || path == Some(crate::settings::vscode_file(&root).as_path())
                    {
                        settings::use_project(&root, cx);
                        if settings::project_unreadable() {
                            this.show_notice(
                                ".null/settings.json can't be read: it's left as it is until it's put right".into(),
                                cx,
                            );
                        }
                    }
                    if editor.read(cx).path().is_some_and(|p| Some(p) == Settings::path().as_deref()) {
                        settings::reload(cx);
                        // Not readable as written: said, and nothing saved over it meanwhile.
                        if let Some(why) = Settings::unreadable() {
                            this.show_notice(
                                format!("settings.json can't be read ({why}): nothing changes until it's put right"),
                                cx,
                            );
                        }
                        // A shortcut of yours that couldn't be understood: say which.
                        if let Some(problem) =
                            cx.try_global::<crate::user_keys::KeyProblems>().and_then(|p| p.0.first().cloned())
                        {
                            this.show_notice(
                                crate::i18n::t_with("Shortcut {problem}.", &[("problem", &problem.to_string())]),
                                cx,
                            );
                        }
                    }
                    cx.notify();
                }
                EditorEvent::Reread { encoding, became_text } => {
                    let (encoding, became_text) = (*encoding, *became_text);
                    if became_text {
                        let lsp = this.lsp.clone();
                        editor.update(cx, |e, cx| e.connect_lsp(lsp, cx));
                    }
                    // Its other copy reads it the same; neither passes the change back.
                    for twin in this.twins_of(editor, cx) {
                        twin.update(cx, |t, cx| t.reread_as(encoding, cx)).ok();
                        this.twin_seen.insert(twin.entity_id(), twin.read(cx).buffer.revision());
                    }
                    this.twin_seen.insert(editor.entity_id(), editor.read(cx).buffer.revision());
                }
                EditorEvent::EncodingChanged(encoding) => {
                    for twin in this.twins_of(editor, cx) {
                        twin.update(cx, |t, _| t.encoding = *encoding);
                    }
                }
                EditorEvent::NeedsPath => this.ask_where_to_save(editor.clone(), window, cx),
                EditorEvent::VimCommandLine => this.open_palette(PaletteKind::Ex, window, cx),
                EditorEvent::TextMenu(position, at) => {
                    let items = this.text_menu_items(editor, cx);
                    this.text_menu = Some(TextMenu {
                        keys: editor.focus_handle(cx),
                        position: *position,
                        items,
                        clicked: Some((editor.clone(), *at)),
                    });
                    cx.notify();
                }
                EditorEvent::ContinueInDrawer { question, answer } => {
                    let (question, answer) = (question.clone(), answer.clone());
                    this.ai_drawer.update(cx, |d, cx| d.continue_with(question, answer, cx));
                    let drawer = this.ai_drawer.clone();
                    drawer.update(cx, |d, cx| {
                        d.open = true;
                        d.focus_input(window, cx)
                    });
                    cx.notify();
                }
                EditorEvent::SavedToClose => {
                    this.confirm_unsaved(CloseAction::CloseTabs(vec![editor.clone()]), window, cx);
                }
                EditorEvent::RunCommand(command) => this.run_in_terminal(command.clone(), None, window, cx),
                EditorEvent::ShowCommit(id) => {
                    // (Shown as the history's are: in the repository the Git view shows, else
                    // in the file's own, a submodule's or another folder's of the window.)
                    let folder = editor.read(cx).path().and_then(Path::parent).map(Path::to_path_buf);
                    let commit = crate::git::log_commit(&this.repo.root, id)
                        .or_else(|| folder.and_then(|folder| crate::git::log_commit(&folder, id)));
                    match commit {
                        Some(commit) => this.show_commit(commit, window, cx),
                        None => this.show_notice("That commit isn't in this repository's history.".into(), cx),
                    }
                }
                EditorEvent::Reviewed => {
                    let shown = this.active_editor() == Some(editor);
                    this.file_reviewed(editor, cx);
                    // On to the next file the task changed, as git's review goes.
                    if shown {
                        this.review_next_file(window, cx);
                    }
                }
                EditorEvent::ReviewMoved => this.review_moved(editor, cx),
                // (Only a pull request's page shows threads: it hears this itself.)
                EditorEvent::ReplyAsked(_) => {}
                EditorEvent::FilesDropped { paths, at } => this.link_dropped(editor.clone(), paths, *at, cx),
                EditorEvent::SaveFailed(message) => this.show_notice(message.clone(), cx),
                EditorEvent::ChangedOnDisk => {
                    let name = editor.read(cx).file_name();
                    this.show_notice(
                        crate::i18n::t_with(
                            "{name} changed on disk. Your unsaved edits were kept.",
                            &[("name", &name.to_string())],
                        ),
                        cx,
                    );
                }
                EditorEvent::SaveConflict => this.resolve_save_conflict(editor.clone(), window, cx),
                EditorEvent::Rename { position, new_name } => {
                    let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else { return };
                    let request = this.lsp.read(cx).rename(&path, *position, new_name.clone());
                    let (editor, asked_at) = (editor.clone(), editor.read(cx).revision());
                    cx.spawn_in(window, async move |this, cx| {
                        let result = request.await;
                        this.update_in(cx, |this, _, cx| match result {
                            // (Typed into meanwhile: its places have moved.)
                            Ok(_) if editor.read(cx).revision() != asked_at => {
                                this.show_notice("The file changed while renaming. Rename again.".into(), cx)
                            }
                            Ok(edit) => this.apply_workspace_edit(edit, cx),
                            Err(message) => this.show_notice(message, cx),
                        })
                        .ok();
                    })
                    .detach();
                }
                EditorEvent::CodeAction(fix) => {
                    let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else { return };
                    this.run_fix(path, (**fix).clone(), cx);
                }
                EditorEvent::FindReferences { position, name } => {
                    let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else { return };
                    let request = this.lsp.read(cx).references(&path, *position);
                    let name = name.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let found = request.await;
                        this.update_in(cx, |this, window, cx| {
                            let locations = this.location_rows(found, cx);
                            if locations.len() <= 1 {
                                return this.show_notice(
                                    crate::i18n::t_with(
                                        "{name} isn't used anywhere else.",
                                        &[("name", &name.to_string())],
                                    ),
                                    cx,
                                );
                            }
                            let title = crate::i18n::t_with(
                                "{0} uses of {name}",
                                &[("0", &(locations.len()).to_string()), ("name", &name.to_string())],
                            );
                            this.open_locations(title, locations, window, cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                EditorEvent::ShowLocations { title, locations } => {
                    let rows = this.location_rows(locations.clone(), cx);
                    this.open_locations(title.clone(), rows, window, cx);
                }
                EditorEvent::BreakpointsChanged => {
                    let editor = editor.read(cx);
                    if let Some(path) = editor.path().map(Path::to_path_buf) {
                        let lines = editor.breakpoint_list();
                        this.debugger.update(cx, |debugger, _| debugger.set_breakpoints(&path, &lines));
                    }
                    this.schedule_session_save(cx);
                }
                EditorEvent::NotesChanged => this.keep_notes(editor, cx),
                EditorEvent::BookmarksChanged => {
                    // The other copy of the file, on the other side, has the same bookmarks.
                    let (path, lines) = {
                        let editor = editor.read(cx);
                        (editor.path().map(Path::to_path_buf), editor.bookmarks.clone())
                    };
                    for tab in &this.tabs {
                        if tab.editor != *editor && path.is_some() && tab.editor.read(cx).path() == path.as_deref() {
                            tab.editor.update(cx, |twin, cx| twin.set_bookmarks(lines.clone(), cx));
                        }
                    }
                    this.schedule_session_save(cx);
                }
                EditorEvent::Open(path) => {
                    if let Some(place) = editor
                        .read(cx)
                        .path()
                        .map(|p| Place { path: p.to_path_buf(), point: editor.read(cx).caret_point() })
                    {
                        this.remember_place(Some(place));
                    }
                    this.open_file(path.clone(), window, cx);
                }
                EditorEvent::GoTo { path, range } => {
                    let range = *range;
                    this.go_to(path.clone(), range, window, cx);
                }
                EditorEvent::Jumped { from } => {
                    if let Some(path) = editor.read(cx).path() {
                        let place = Place { path: path.to_path_buf(), point: *from };
                        this.remember_place(Some(place));
                    }
                }
            }),
        ]
    }

    pub(super) fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tab(ix, true, window, cx);
    }

    /// Makes tab `ix` the current one; `focus` also moves the keyboard to it.
    pub(super) fn show_tab(&mut self, ix: usize, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        // A commit (or pull request) looked at gives way to the file.
        self.drop_pages(cx);
        let tab = &self.tabs[ix];
        // Leaving a file: Back comes back here, and it saves if files save when left.
        if let Some(leaving) = self.active_editor().filter(|e| **e != tab.editor).cloned() {
            let here = self.here(cx);
            self.remember_place(here);
            if cx.global::<Settings>().auto_save == AutoSave::WhenLeaving {
                Self::save_if_named(&leaving, cx);
            }
        }
        let Some(tab) = self.tabs.get(ix) else { return };
        self.active = Some(ix);
        self.shown[tab.side] = Some(tab.editor.clone());
        // Used now (unless only passed on the way, ⌃ held after ⌃Tab).
        if self.switching.is_none() {
            let id = tab.editor.entity_id();
            self.used.retain(|u| *u != id);
            self.used.insert(0, id);
        }
        let side = tab.side;
        let position = self.side_tabs(side).iter().position(|&i| i == ix).unwrap_or(0);
        let tab = &self.tabs[ix];
        let editor = tab.editor.read(cx);
        let path = editor.path().map(Path::to_path_buf);
        if let Some(path) = &path {
            self.recent_files.retain(|p| p != path);
            self.recent_files.insert(0, path.clone());
            self.recent_files.truncate(50);
        }
        if focus {
            window.focus(&editor.focus_handle(cx));
        }
        self.refresh_title(window, cx);
        // (The row's first child is its sliding highlight: the tabs come after it.)
        self.tab_scroll[side].scroll_to_item(position + 1);
        self.share_open_files(cx);
        self.schedule_session_save(cx);
        self.tree.update(cx, |tree, cx| tree.set_active(path, cx));
        self.follow_git_root(cx);
        cx.notify();
    }

    pub(super) fn remove_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        // (Mid-⌃Tab: the walk ends here, where it was.)
        self.switching = None;
        // A new file being named, closed: no name asked for any more.
        if self.naming_editor() == Some(&self.tabs[ix].editor) {
            self.file_naming = None;
        }
        // The file `null --wait` was for, closed (its last copy): done, the one waiting goes
        // on, once the rest is asked about as quitting does.
        let path = self.tabs[ix].editor.read(cx).path().map(Path::to_path_buf);
        let copies = self.tabs.iter().filter(|t| t.editor.read(cx).path().map(Path::to_path_buf) == path).count();
        if self.waiting_for.is_some() && self.waiting_for == path && copies == 1 {
            cx.defer_in(window, |this, window, cx| this.quit(&Quit, window, cx));
        }
        self.schedule_session_save(cx);
        let tab = self.tabs.remove(ix);
        // A menu open on it (or on any text): gone with it.
        self.text_menu = None;
        self.tab_menu = None;
        if let Some(path) = tab.editor.read(cx).path().map(Path::to_path_buf)
            && cx.has_global::<crate::project_search::UnsavedFiles>()
        {
            cx.global_mut::<crate::project_search::UnsavedFiles>().0.remove(&path);
        }
        // Focus follows to the next tab only if it was in the tab being closed (deleting a
        // file from the tree keeps the keyboard in the tree).
        let had_focus = tab.editor.read(cx).has_keys(window, cx);
        if let Some(path) = tab.editor.read(cx).path() {
            self.recently_closed.push(path.to_path_buf());
        }
        tab.editor.update(cx, |editor, cx| editor.release_lsp(cx));
        self.twin_seen.remove(&tab.editor.entity_id());
        // Its other copy, if any, talks to the language server now.
        if let Some(twin) = self.twins_of(&tab.editor, cx).first() {
            twin.update(cx, |twin, cx| twin.lead_lsp(cx));
        }
        // It shrinks away where it was (with Smooth motion), its neighbours closing up.
        if cx.global::<Settings>().smooth_motion {
            let id = tab.editor.entity_id();
            let side = tab.side.min(1);
            let mut all = self.tab_motion.borrow_mut();
            let m = &mut all[side];
            if let Some(&(_, _, width)) = m.places.iter().find(|(e, ..)| *e == id) {
                let before = m.places.iter().take_while(|(e, ..)| *e != id).last().map(|(e, ..)| *e);
                let name: SharedString = tab.editor.read(cx).file_name().into();
                m.closing.push((before, width, name, Instant::now()));
            }
        }
        let was_active = self.active == Some(ix);
        if let Some(a) = self.active.filter(|&a| a > ix) {
            self.active = Some(a - 1);
        }
        // The side it was on shows the tab used there before it (back where you were, as
        // after closing a page you opened from it), else its neighbour.
        let same_side = self.side_tabs(tab.side);
        let used_before =
            self.used.iter().find_map(|id| same_side.iter().copied().find(|&i| self.tabs[i].editor.entity_id() == *id));
        let neighbour = used_before.or_else(|| same_side.iter().find(|&&i| i >= ix).or(same_side.last()).copied());
        if self.shown[tab.side].as_ref() == Some(&tab.editor) {
            self.shown[tab.side] = neighbour.map(|i| self.tabs[i].editor.clone());
        }
        // Nothing left on the left: the right side becomes the only one.
        if self.side_tabs(0).is_empty() && self.is_split() {
            for t in &mut self.tabs {
                t.side = 0;
            }
            self.shown = [self.shown[1].take(), None];
        }
        if self.tabs.is_empty() {
            self.active = None;
            self.shown = [None, None];
            self.refresh_title(window, cx);
            if had_focus {
                window.focus(&self.focus_handle);
            }
            self.tree.update(cx, |tree, cx| tree.set_active(None, cx));
            cx.notify();
        } else if was_active {
            let other =
                self.shown_editor(1 - tab.side.min(1)).and_then(|e| self.tabs.iter().position(|t| &t.editor == e));
            let next = neighbour.or(other).unwrap_or(0);
            self.show_tab(next.min(self.tabs.len() - 1), had_focus, window, cx);
        } else {
            self.refresh_title(window, cx);
            cx.notify();
        }
    }

    /// Moves the current tab to the other side (⌃⌘→ / ⌃⌘←, or below and above), opening the
    /// split when needed. `stacked`, going to the second side: whether it goes below the
    /// first, or right of it (already there, the sides turn).
    pub(super) fn move_tab_to(
        &mut self,
        to: usize,
        stacked: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.active else { return };
        let from = self.tabs[ix].side;
        if from == to {
            if let Some(stacked) = stacked.filter(|s| to == 1 && *s != self.stacked) {
                self.stacked = stacked;
                self.schedule_session_save(cx);
                cx.notify();
            }
            return;
        }
        if self.tabs.len() < 2 {
            return self.show_notice("Open another file to see two side by side.".into(), cx);
        }
        if let Some(stacked) = stacked.filter(|_| to == 1) {
            self.stacked = stacked;
        }
        self.tabs[ix].side = to;
        // Moved on purpose: kept.
        self.tabs[ix].passing = false;
        let left_behind = self.side_tabs(from);
        let neighbour = left_behind.iter().find(|&&i| i >= ix).or(left_behind.last());
        self.shown[from] = neighbour.map(|&i| self.tabs[i].editor.clone());
        if self.side_tabs(0).is_empty() {
            for t in &mut self.tabs {
                t.side = 0;
            }
            self.shown = [None, None];
        }
        let moved = self.tabs[ix].editor.clone();
        self.keep_pinned_first();
        let ix = self.tabs.iter().position(|t| t.editor == moved).unwrap_or(ix);
        self.show_tab(ix, true, window, cx);
    }

    /// Join Sides: the second side's tabs after the first's, one side again (a file open on
    /// both keeps one tab, its copy sharing the same text closing).
    pub(super) fn join_sides(&mut self, _: &JoinSides, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_split() {
            return;
        }
        let active = self.active.map(|i| self.tabs[i].editor.clone());
        let doubles: Vec<Entity<Editor>> = self
            .tabs
            .iter()
            .filter(|t| t.side == 1)
            .filter(|t| {
                self.twins_of(&t.editor, cx)
                    .iter()
                    .any(|twin| self.tabs.iter().any(|o| o.side == 0 && &o.editor == twin))
            })
            .map(|t| t.editor.clone())
            .collect();
        // (Copies, not closed files: ⇧⌘T has nothing to bring back.)
        let closed_before = self.recently_closed.len();
        for double in &doubles {
            if let Some(ix) = self.tabs.iter().position(|t| &t.editor == double) {
                self.remove_tab(ix, window, cx);
            }
        }
        self.recently_closed.truncate(closed_before);
        // (One passing tab at most: the one already on this side stays so.)
        let passing_here = self.tabs.iter().any(|t| t.side == 0 && t.passing);
        for tab in &mut self.tabs {
            tab.passing &= tab.side == 0 || !passing_here;
            tab.side = 0;
        }
        self.shown = [None, None];
        self.keep_pinned_first();
        // The tab worked in stays the one shown (its twin, if it was the copy that closed).
        let target = active
            .clone()
            .filter(|a| !doubles.contains(a))
            .or_else(|| active.as_ref().and_then(|a| self.twins_of(a, cx).into_iter().next()));
        let ix = target.and_then(|t| self.tabs.iter().position(|tab| tab.editor == t)).unwrap_or(0);
        if ix < self.tabs.len() {
            self.show_tab(ix, true, window, cx);
        }
        self.schedule_session_save(cx);
        cx.notify();
    }

    /// A tab dropped on `side`: before tab `before`, or at the end of that side.
    pub(super) fn drop_tab(
        &mut self,
        editor: &Entity<Editor>,
        before: Option<usize>,
        side: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.tabs.iter().position(|t| &t.editor == editor) else { return };
        let old_side = self.tabs[from].side;
        if side == 1 && old_side == 0 && self.side_tabs(0).len() == 1 && !self.is_split() {
            return self.show_notice("Open another file to see two side by side.".into(), cx);
        }
        let active = self.active.map(|i| self.tabs[i].editor.clone());
        let target = before.map(|i| self.tabs[i].editor.clone());
        let mut tab = self.tabs.remove(from);
        tab.side = side;
        let at = match target.and_then(|t| self.tabs.iter().position(|x| x.editor == t)) {
            Some(i) => i,
            None => self.side_tabs(side).last().map_or(self.tabs.len(), |&i| i + 1),
        };
        self.tabs.insert(at, tab);
        self.active = active.and_then(|a| self.tabs.iter().position(|t| t.editor == a));
        // The side it left shows another of its tabs.
        if old_side != side && self.shown[old_side].as_ref() == Some(editor) {
            let left = self.side_tabs(old_side);
            self.shown[old_side] = left.first().map(|&i| self.tabs[i].editor.clone());
        }
        if self.side_tabs(0).is_empty() {
            for t in &mut self.tabs {
                t.side = 0;
            }
            self.shown = [None, None];
        }
        // Dropped among the pinned ones: it goes after them (they stay first).
        self.keep_pinned_first();
        let at = self.tabs.iter().position(|t| &t.editor == editor).unwrap_or(at);
        self.show_tab(at, true, window, cx);
    }

    /// Clicking into a side makes its tab the current one.
    pub(super) fn focus_side(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.shown_editor(side).and_then(|e| self.tabs.iter().position(|t| &t.editor == e)) else {
            return;
        };
        if self.active != Some(ix) {
            self.show_tab(ix, false, window, cx);
        }
    }

    /// "file — project" in the title bar, and the close button's unsaved dot.
    pub(super) fn refresh_title(&self, window: &mut Window, cx: &App) {
        // (Several folders: all their names, `api + web`.)
        // (No folder open, Null's own empty one: no name.)
        let names: Vec<String> =
            self.roots.all().iter().filter(|r| !crate::session::is_scratch(r)).map(|r| self.roots.label(r)).collect();
        let project = (!names.is_empty()).then(|| names.join(" + "));
        let editor = self.active_editor().map(|e| e.read(cx));
        let title = match (editor.map(|e| e.file_name()), project) {
            (Some(file), Some(project)) => format!("{file} — {project}"),
            (Some(file), None) => file,
            (None, Some(project)) => project,
            (None, None) => "Null".into(),
        };
        window.set_window_title(&title);
        window.set_window_edited(self.tabs.iter().any(|t| t.editor.read(cx).buffer.is_dirty()));
    }

    pub(super) fn close_tab_at(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        // The index can be out of date (a click on a tab already gone).
        let Some(editor) = self.tabs.get(ix).map(|t| t.editor.clone()) else { return };
        self.confirm_unsaved(CloseAction::CloseTabs(vec![editor]), window, cx);
    }

    /// Asks before discarding unsaved changes. Returns true when `action` can go ahead
    /// right away; otherwise it runs after the person answers.
    pub(super) fn confirm_unsaved(&mut self, action: CloseAction, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A command still running in a terminal (a build, a server) stops with the window:
        // asked about first.
        // (Another project in the window too: its terminals go with this one.)
        if matches!(action, CloseAction::Quit | CloseAction::CloseWindow | CloseAction::SwitchProject(_))
            && !std::mem::take(&mut self.stopping_commands)
            && let Some(message) = self.commands_running(cx)
        {
            let (leave, detail) = match action {
                CloseAction::Quit => ("Quit", "Quitting stops it."),
                CloseAction::SwitchProject(_) => ("Open", "Opening the other project stops it."),
                _ => ("Close", "Closing stops it."),
            };
            let answer =
                crate::modal::ask(window, PromptLevel::Warning, &message, Some(detail), &[leave, "Cancel"], cx);
            cx.spawn_in(window, async move |this, cx| {
                let Ok(choice) = answer.await else { return };
                this.update_in(cx, |this, window, cx| {
                    if choice != 0 {
                        if matches!(action, CloseAction::Quit) {
                            cx.defer(crate::quit_cancelled);
                        }
                        return;
                    }
                    this.stopping_commands = true;
                    this.confirm_unsaved(action, window, cx);
                })
                .ok();
            })
            .detach();
            return false;
        }
        let scope: Vec<Entity<Editor>> = match &action {
            CloseAction::CloseTabs(editors) => editors.clone(),
            _ => self.tabs.iter().map(|tab| tab.editor.clone()).collect(),
        };
        // A copy of a file still open on the other side doesn't lose its changes by closing.
        let dirty: Vec<Entity<Editor>> = scope
            .iter()
            .filter(|e| e.read(cx).buffer.is_dirty())
            .filter(|e| !self.twins_of(e, cx).iter().any(|t| !scope.contains(t)))
            .cloned()
            .collect();
        if dirty.is_empty() {
            self.finish_close(action, window, cx);
            return true;
        }
        // Quitting, closing the window, opening another project: unsaved work is kept for
        // next time rather than asked about (closing a tab still asks).
        if cx.global::<Settings>().keep_unsaved
            && !matches!(action, CloseAction::CloseTabs(_))
            && self.waiting_for.is_none()
        {
            let root = self.roots.primary().to_path_buf();
            let turn = crate::session::backup_turn();
            crate::session::save_backups_in_turn(&root, &Self::backups_of(self.unsaved_files(cx)), turn);
            self.keeping_unsaved = true;
            self.finish_close(action, window, cx);
            return true;
        }
        let message = match dirty.as_slice() {
            [one] => crate::i18n::t_with("Save changes to {0}?", &[("0", &(one.read(cx).file_name()).to_string())]),
            many => crate::i18n::t_with("Save changes to {0} files?", &[("0", &(many.len()).to_string())]),
        };
        let answer = crate::modal::ask(
            window,
            PromptLevel::Warning,
            &message,
            Some("Your changes will be lost if you don't save them."),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            this.update_in(cx, |this, window, cx| {
                if choice == 2 {
                    // Quitting called off: the windows that were done asking ask again next time.
                    if matches!(action, CloseAction::Quit) {
                        cx.defer(crate::quit_cancelled);
                    }
                    return;
                }
                if choice == 1 {
                    return this.finish_close(action, window, cx);
                }
                // Save: files with a name right away, then ask where to put each untitled one.
                let (named, untitled): (Vec<_>, Vec<_>) = dirty.into_iter().partition(|e| e.read(cx).path().is_some());
                if named.iter().all(|editor| editor.update(cx, |editor, cx| editor.save_to_disk(cx))) {
                    this.save_untitled_then(untitled, action, window, cx);
                }
            })
            .ok();
        })
        .detach();
        false
    }

    /// Asks where to save each untitled file in turn, then goes on with `action`.
    /// Cancelling any of them stops there, so nothing unsaved is lost.
    fn save_untitled_then(
        &mut self,
        mut pending: Vec<Entity<Editor>>,
        action: CloseAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = pending.first().cloned() else { return self.finish_close(action, window, cx) };
        // Show which file the dialog is about.
        if let Some(ix) = self.tabs.iter().position(|t| t.editor == editor) {
            self.activate(ix, window, cx);
        }
        let root = self.roots.primary().to_path_buf();
        let name = editor.read(cx).suggested_name();
        let answer = cx.prompt_for_new_path(&root, Some(&name));
        let lsp = self.lsp.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = answer.await else {
                if matches!(action, CloseAction::Quit) {
                    cx.update(|_, cx| cx.defer(crate::quit_cancelled)).ok();
                }
                return;
            };
            this.update_in(cx, |this, window, cx| {
                let saved = editor.update(cx, |editor, cx| {
                    editor.saving_as(&path);
                    editor.set_path(path, Some(lsp), cx);
                    editor.save_to_disk(cx)
                });
                if saved {
                    pending.remove(0);
                    this.save_untitled_then(pending, action, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn finish_close(&mut self, action: CloseAction, window: &mut Window, cx: &mut Context<Self>) {
        // Every unsaved change was saved or let go: no backup to bring back (unless they
        // were kept for next time).
        if !matches!(action, CloseAction::CloseTabs(_)) {
            self.backup_task = None;
            if !std::mem::take(&mut self.keeping_unsaved) {
                let turn = crate::session::backup_turn();
                crate::session::save_backups_in_turn(self.roots.primary(), &[], turn);
            }
        }
        match action {
            // The other windows ask about theirs too, then Null quits.
            CloseAction::Quit => {
                self.quitting = true;
                cx.defer(crate::quit_next);
            }
            CloseAction::SwitchProject(path) => {
                while !self.tabs.is_empty() {
                    self.remove_tab(self.tabs.len() - 1, window, cx);
                }
                self.switch_project(path, window, cx);
            }
            CloseAction::CloseWindow => {
                // (Its session as it is now, not as the last save 800 ms ago had it; its
                // language servers told to stop, not left running.)
                self.save_session(cx);
                self.lsp.update(cx, |lsp, _| lsp.shutdown());
                window.remove_window();
            }
            CloseAction::CloseTabs(editors) => {
                for editor in editors {
                    if let Some(ix) = self.tabs.iter().position(|t| t.editor == editor) {
                        self.remove_tab(ix, window, cx);
                    }
                }
                self.schedule_backup(cx);
            }
        }
    }

    pub(super) fn close_all_tabs(&mut self, _: &CloseAllTabs, window: &mut Window, cx: &mut Context<Self>) {
        let editors = self.unpinned().collect();
        self.confirm_unsaved(CloseAction::CloseTabs(editors), window, cx);
    }

    pub(super) fn close_other_tabs(&mut self, _: &CloseOtherTabs, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active_editor().cloned();
        let editors = self.unpinned().filter(|e| Some(e) != active.as_ref()).collect();
        self.confirm_unsaved(CloseAction::CloseTabs(editors), window, cx);
    }

    /// The tabs with nothing unsaved (and not pinned): closing them asks nothing. One whose
    /// file was deleted on disk holds the only copy of its text: it stays.
    pub(super) fn close_saved_tabs(&mut self, _: &CloseSavedTabs, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.unpinned().filter(|e| !e.read(cx).buffer.is_dirty() && !e.read(cx).missing).collect();
        self.confirm_unsaved(CloseAction::CloseTabs(saved), window, cx);
    }

    /// The tabs that aren't pinned: what closing "all" or "the others" means.
    pub(super) fn unpinned(&self) -> impl Iterator<Item = Entity<Editor>> + '_ {
        self.tabs.iter().filter(|t| !t.pinned).map(|t| t.editor.clone())
    }

    /// Pins a tab (to the front of its side, after the other pinned ones) or unpins it
    /// (just after them).
    pub(super) fn set_pinned(&mut self, editor: &Entity<Editor>, pinned: bool, cx: &mut Context<Self>) {
        let Some(ix) = self.tabs.iter().position(|t| &t.editor == editor) else { return };
        if self.tabs[ix].pinned == pinned {
            return;
        }
        let active = self.active.map(|a| self.tabs[a].editor.clone());
        let mut tab = self.tabs.remove(ix);
        tab.pinned = pinned;
        // Pinned: kept, surely.
        tab.passing &= !pinned;
        let side = tab.side;
        // After the last pinned tab of that side (or where the side starts).
        let at = self
            .tabs
            .iter()
            .rposition(|t| t.side == side && t.pinned)
            .map(|i| i + 1)
            .or_else(|| self.tabs.iter().position(|t| t.side == side))
            .unwrap_or(self.tabs.len());
        self.tabs.insert(at, tab);
        self.active = active.and_then(|a| self.tabs.iter().position(|t| t.editor == a));
        self.schedule_session_save(cx);
        cx.notify();
    }

    /// Pinned tabs first on each side, the order otherwise kept (after a tab is added,
    /// moved or dropped among them). Each side keeps its own places in the list.
    pub(super) fn keep_pinned_first(&mut self) {
        let active = self.active.map(|a| self.tabs[a].editor.clone());
        let mut slots: Vec<Option<Tab>> = std::mem::take(&mut self.tabs).into_iter().map(Some).collect();
        for side in 0..2 {
            let places: Vec<usize> =
                (0..slots.len()).filter(|&i| slots[i].as_ref().is_some_and(|t| t.side == side)).collect();
            let mut tabs: Vec<Tab> = places.iter().filter_map(|&i| slots[i].take()).collect();
            tabs.sort_by_key(|t| !t.pinned);
            for (place, tab) in places.into_iter().zip(tabs) {
                slots[place] = Some(tab);
            }
        }
        self.tabs = slots.into_iter().flatten().collect();
        self.active = active.and_then(|a| self.tabs.iter().position(|t| t.editor == a));
    }

    pub(super) fn reopen_closed_tab(&mut self, _: &ReopenClosedTab, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(path) = self.recently_closed.pop() {
            if path.exists() {
                return self.open_file(path, window, cx);
            }
        }
    }

    pub(super) fn close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        // ⌘W over a commit (or pull request): that's what closes.
        if self.git_page.is_some() || self.github_page.is_some() {
            self.drop_pages(cx);
            return self.focus_main(window, cx);
        }
        if let Some(ix) = self.active {
            self.close_tab_at(ix, window, cx);
        }
    }

    /// The next tab on the same side, round to the first.
    pub(super) fn next_tab(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(1, window, cx);
    }

    pub(super) fn previous_tab(&mut self, _: &PreviousTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(-1, window, cx);
    }

    /// ⌃Tab: the tab used before this one; again with ⌃ still held, the one before that,
    /// and so on (⌃⇧Tab back). Letting go of ⌃ stays there.
    pub(crate) fn switch_tab(&mut self, back: bool, held: bool, window: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<gpui::EntityId> = self.tabs.iter().map(|t| t.editor.entity_id()).collect();
        self.used.retain(|id| open.contains(id));
        // Tabs never shown yet (opened with others, from the last session) come last.
        for id in open {
            if !self.used.contains(&id) {
                self.used.push(id);
            }
        }
        if self.used.len() < 2 {
            return;
        }
        // Still switching, but another tab was shown meanwhile (a click): start from it.
        let active = self.active_editor().map(|e| e.entity_id());
        if self.switching.is_some() && self.used.first().copied() != active {
            self.switching = None;
            if let Some(id) = active {
                self.used.retain(|u| *u != id);
                self.used.insert(0, id);
            }
        }
        let at = self.switching.unwrap_or(0) as isize;
        let next = (at + if back { -1 } else { 1 }).rem_euclid(self.used.len() as isize) as usize;
        self.switching = Some(next);
        // ⌃ held: only the card's mark moves, the file shown changing once, when ⌃ is let go
        // (no file after file drawn on the way). Without (from a menu, or a key of your
        // own): that's the one.
        if !held {
            self.settle_switch_to(window, cx);
        }
        cx.notify();
    }

    /// ⌃ let go after ⌃Tab: the tab reached is shown, and now the last used.
    pub(super) fn settle_switch_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.settle_switch() {
            self.activate(ix, window, cx);
        }
    }

    /// The walk ends: the tab reached becomes the last used; its place among the tabs.
    fn settle_switch(&mut self) -> Option<usize> {
        let at = self.switching.take().filter(|&at| at < self.used.len())?;
        let id = self.used.remove(at);
        self.used.insert(0, id);
        self.tabs.iter().position(|t| t.editor.entity_id() == id)
    }

    fn step_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let side = self.side_tabs(self.tabs[ix].side);
        let at = side.iter().position(|&i| i == ix).unwrap_or(0) as isize;
        let next = side[(at + step).rem_euclid(side.len() as isize) as usize];
        self.activate(next, window, cx);
    }

    /// The current tab one place along its side (pinned ones stay first).
    fn move_tab_by(&mut self, later: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.active else { return };
        let side = self.tabs[ix].side;
        let row = self.side_tabs(side);
        let Some(at) = row.iter().position(|&i| i == ix) else { return };
        let before = if later {
            match row.get(at + 2) {
                Some(&i) => Some(i),
                None if at + 1 < row.len() => None,
                None => return,
            }
        } else if at == 0 {
            return;
        } else {
            Some(row[at - 1])
        };
        let editor = self.tabs[ix].editor.clone();
        self.drop_tab(&editor, before, side, window, cx);
    }

    pub(super) fn move_tab_earlier(&mut self, _: &MoveTabEarlier, window: &mut Window, cx: &mut Context<Self>) {
        self.move_tab_by(false, window, cx);
    }

    pub(super) fn move_tab_later(&mut self, _: &MoveTabLater, window: &mut Window, cx: &mut Context<Self>) {
        self.move_tab_by(true, window, cx);
    }

    pub(super) fn show_open_tabs(&mut self, _: &ShowOpenTabs, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteKind::Tabs, window, cx);
    }

    /// The current tab's menu, under it, from the keys.
    pub(super) fn show_tab_menu(&mut self, _: &ShowTabMenu, _: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let side = self.focused_side().min(1);
        let id = editor.entity_id();
        let row = self.tab_scroll[side].bounds();
        let left = self.tab_motion.borrow()[side].places.iter().find(|(e, ..)| *e == id).map_or(0., |(_, l, _)| *l);
        let position = gpui::point(row.left() + self.tab_scroll[side].offset().x + gpui::px(left), row.bottom());
        self.tab_menu = Some(TabMenu { editor, position });
        self.menu_selected = Some(0);
        cx.notify();
    }

    /// How many items the open menu has.
    fn popup_len(&self, cx: &App) -> usize {
        if let Some(menu) = &self.text_menu {
            menu.items.len()
        } else if let Some(menu) = &self.tab_menu {
            self.tab_menu_items(&menu.editor, cx).len()
        } else {
            0
        }
    }

    fn popup_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.popup_len(cx) as isize;
        if n > 0 {
            let at = self.menu_selected.map_or(if by > 0 { -1 } else { 0 }, |s| s as isize);
            self.menu_selected = Some((at + by).rem_euclid(n) as usize);
            cx.notify();
        }
    }

    pub(super) fn popup_next(&mut self, _: &PopupNext, _: &mut Window, cx: &mut Context<Self>) {
        self.popup_step(1, cx);
    }

    pub(super) fn popup_previous(&mut self, _: &PopupPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.popup_step(-1, cx);
    }

    pub(super) fn popup_confirm(&mut self, _: &PopupConfirm, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.menu_selected else { return };
        if self.text_menu.is_some() {
            self.run_text_menu_item(at, window, cx);
        } else if let Some(menu) = &self.tab_menu
            && let Some(item) = self.tab_menu_items(&menu.editor, cx).get(at).copied()
        {
            self.run_tab_menu_item(item, window, cx);
        }
        self.menu_selected = None;
    }

    pub(super) fn popup_close(&mut self, _: &PopupClose, window: &mut Window, cx: &mut Context<Self>) {
        self.text_menu = None;
        self.tab_menu = None;
        self.menu_selected = None;
        if let Some(back) = self.menu_keys_from.take() {
            window.focus(&back);
        }
        cx.notify();
    }

    /// A menu just shown takes the keys (its arrows, Return, Esc); one gone gives them back.
    pub(super) fn keys_for_menus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.text_menu.is_some() || self.tab_menu.is_some();
        let has_keys = self.menu_focus.is_focused(window);
        if open && !has_keys && self.menu_keys_from.is_none() {
            self.menu_keys_from = window.focused(cx);
            window.focus(&self.menu_focus);
        } else if !open && self.menu_keys_from.is_some() {
            let back = self.menu_keys_from.take();
            self.menu_selected = None;
            if has_keys {
                match back {
                    Some(back) => window.focus(&back),
                    None => self.focus_main(window, cx),
                }
            }
        }
    }
}
