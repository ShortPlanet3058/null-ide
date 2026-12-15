//! The sidebar: files, outline and the switch between its views.

use super::*;

impl Workspace {
    /// ⌘⇧E: the files, with the keys, the open file picked among them (arrows, Enter, F2…
    /// from there; Esc back to the code). Pressed again there: back to the code.
    pub(super) fn show_files(&mut self, _: &ShowFiles, window: &mut Window, cx: &mut Context<Self>) {
        let files_shown = !self.sidebar_search.on && !self.sidebar_tests && !self.sidebar_git;
        if files_shown && self.tree.focus_handle(cx).contains_focused(window, cx) {
            return self.focus_main(window, cx);
        }
        self.sidebar_tests = false;
        self.sidebar_git = false;
        self.sidebar_search.set(false, SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        settings::update(cx, |s| s.sidebar_visible = true);
        if let Some(path) = self.active_path(cx) {
            self.tree.update(cx, |tree, cx| tree.show_path(&path, cx));
        }
        window.focus(&self.tree.focus_handle(cx));
        cx.notify();
    }

    pub(super) fn focus_code(&mut self, _: &FocusCode, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_main(window, cx);
    }

    /// With two sides: the keys to the other one's file.
    pub(super) fn focus_other_side(&mut self, _: &FocusOtherSide, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_split() {
            return self.show_notice("There's one side: Open on the Other Side makes a second.".into(), cx);
        }
        let other = 1 - self.focused_side();
        if let Some(ix) = self.shown_editor(other).and_then(|e| self.tabs.iter().position(|t| &t.editor == e)) {
            self.activate(ix, window, cx);
        }
    }

    /// Show Outline: the open file's functions and types, under it in the files (shown
    /// there already: hidden again).
    pub(super) fn show_outline(&mut self, _: &ShowOutline, window: &mut Window, cx: &mut Context<Self>) {
        let files_shown = !self.sidebar_search.on && !self.sidebar_tests && !self.sidebar_git;
        if files_shown && cx.global::<Settings>().sidebar_visible && self.tree.read(cx).outline_open() {
            return self.tree.update(cx, |tree, cx| tree.show_outline(false, cx));
        }
        self.open_outline(window, cx);
    }

    /// The files shown, with the open file's outline opened under it.
    fn open_outline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_files(&ShowFiles, window, cx);
        self.sync_tree_outline(cx);
        self.tree.update(cx, |tree, cx| tree.show_outline(true, cx));
    }

    /// The open file's outline, given to the files when it changed (its text, or the symbol
    /// the caret's in).
    pub(super) fn sync_tree_outline(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned().filter(|e| e.read(cx).path().is_some()) else {
            if self.tree_outline.take().is_some() {
                self.tree.update(cx, |tree, cx| tree.set_outline(None, Vec::new(), None, cx));
            }
            return;
        };
        let (id, revision, row, path) = {
            let e = editor.read(cx);
            (editor.entity_id(), e.buffer.revision(), e.caret_point().0, e.path().map(Path::to_path_buf))
        };
        let items = self.outline_items(&editor, 1_000_000, cx);
        let current = items.as_ref().and_then(|items| crate::outline::current(items, row));
        let key = Some((id, revision, current));
        if self.tree_outline == key {
            return;
        }
        self.tree_outline = key;
        let symbols: Vec<crate::file_tree::Symbol> = items
            .iter()
            .flat_map(|items| items.iter())
            .map(|item| crate::file_tree::Symbol {
                name: item.name.clone().into(),
                kind: item.kind,
                row: item.row,
                depth: item.depth,
            })
            .collect();
        self.tree.update(cx, |tree, cx| tree.set_outline(path, symbols, current, cx));
    }

    /// Esc in project search: what's typed cleared; nothing typed, back to the files.
    pub(super) fn leave_search(&mut self, _: &LeaveSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_search.read(cx).has_query(cx) {
            return self.project_search.update(cx, |search, cx| search.focus(Some(String::new()), window, cx));
        }
        self.show_files(&ShowFiles, window, cx);
        self.focus_main(window, cx);
    }

    /// Goes to line `row` of the open file from its outline, the text taking the keys.
    pub(super) fn go_to_outline_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let here = self.here(cx);
        self.remember_place(here);
        editor.update(cx, |e, cx| e.go_to_line(row + 1, cx));
        window.focus(&editor.focus_handle(cx));
    }

    /// The outline of `editor`'s file (see `crate::outline`), read again only when its text
    /// changes; None for one longer than `longest` characters.
    pub(super) fn outline_items(
        &mut self,
        editor: &Entity<Editor>,
        longest: usize,
        cx: &mut Context<Self>,
    ) -> Option<std::rc::Rc<Vec<crate::outline::Item>>> {
        const AGAIN_AFTER: Duration = Duration::from_millis(300);
        let e = editor.read(cx);
        let (id, revision) = (editor.entity_id(), e.buffer.revision());
        if let Some((i, r, items)) = &self.outline
            && *i == id
        {
            if *r == revision {
                return Some(items.clone());
            }
            // Typing in a big file: the outline of a moment ago, worked out again at most
            // every so often (and once typing pauses).
            if e.buffer.len_chars() > 50_000 && self.outline_at.elapsed() < AGAIN_AFTER {
                if self.outline_later.is_none() {
                    self.outline_later = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(AGAIN_AFTER).await;
                        this.update(cx, |this, cx| {
                            this.outline_later = None;
                            cx.notify();
                        })
                        .ok();
                    }));
                }
                return Some(items.clone());
            }
        }
        let e = editor.read(cx);
        if e.buffer.len_chars() > longest {
            return None;
        }
        let path = e.path().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(e.file_name()));
        let items = std::rc::Rc::new(crate::outline::outline(&path, &e.buffer.to_string()));
        self.outline = Some((id, revision, items.clone()));
        self.outline_at = Instant::now();
        Some(items)
    }

    pub(super) fn render_sidebar_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        let conflicts = self.repo.status.iter().filter(|(_, s)| *s == git::FileStatus::Conflicted).count();
        let badge = if conflicts > 0 { conflicts } else { self.repo.status.len() };
        let theme = cx.global::<Theme>();
        let searching = self.sidebar_search.on;
        let testing = !searching && self.sidebar_tests;
        let changes = !searching && self.sidebar_git;
        let tab = |id: &'static str, label: &'static str, on: bool| {
            ui::segment(on, theme)
                .id(id)
                .px(px(4.))
                .min_w_0()
                .flex_1()
                .flex()
                .justify_center()
                .cursor_pointer()
                .when(!on, |t| t.hover(|s| s.text_color(theme.foreground)))
                .child(crate::i18n::t(label))
        };
        div()
            .px(px(12.))
            .pt(px(10.))
            .child(
                ui::segmented(theme)
                    // (Search is the files' too: their field, above them.)
                    .child(tab("files", "Files", !testing && !changes).active(|s| s.opacity(0.7)).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.show_files(&ShowFiles, window, cx)),
                    ))
                    // (Only for a project that has tests, or may: none found, it goes.)
                    .when(testing || self.may_have_tests(cx), |strip| {
                        strip.child(tab("tests", "Tests", testing).active(|s| s.opacity(0.7)).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.show_tests(&ShowTests, window, cx)),
                        ))
                    })
                    .child(
                        tab("changes", "Git", changes)
                            .gap(px(3.))
                            // How many files changed (conflicts, when there are some, in red).
                            .when(badge > 0, |t| {
                                t.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(ui::T_XS))
                                        .text_color(if conflicts > 0 { theme.git_deleted } else { theme.muted })
                                        .child(badge.to_string()),
                                )
                            })
                            .active(|s| s.opacity(0.7))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.show_git(window, cx))),
                    ),
            )
            .into_any_element()
    }
}
