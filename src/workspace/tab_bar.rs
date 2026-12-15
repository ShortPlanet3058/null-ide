//! The tab bar drawn, its menus, the text menu, the preview chips and the tab switcher.

use super::*;

impl Workspace {
    /// Each tab's name, with its folder added where two tabs share a name (mod.rs · a).
    fn tab_labels(&self, cx: &App) -> Vec<(String, Option<String>)> {
        let names: Vec<(String, Option<PathBuf>)> = self
            .tabs
            .iter()
            .map(|t| {
                let editor = t.editor.read(cx);
                (editor.file_name(), editor.path().map(Path::to_path_buf))
            })
            .collect();
        names
            .iter()
            .map(|(name, path)| {
                let shared = names.iter().filter(|(other, _)| other == name).count() > 1;
                let folder = path
                    .as_ref()
                    .filter(|_| shared)
                    .and_then(|p| p.parent()?.file_name())
                    .map(|f| f.to_string_lossy().into_owned());
                (name.clone(), folder)
            })
            .collect()
    }

    /// One side's tabs. The one it shows stands out; most of all on the side being worked in.
    pub(super) fn render_tabs(&self, side: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let labels = self.tab_labels(cx);
        let split = self.is_split();
        let motion_on = cx.global::<Settings>().smooth_motion;
        // The highlight: on the tab shown, sliding there from where it was.
        let shown_id = self.shown_editor(side).map(|e| e.entity_id());
        let highlight = {
            let mut all = self.tab_motion.borrow_mut();
            let m = &mut all[side];
            let target = shown_id.and_then(|id| m.places.iter().find(|(e, ..)| *e == id).map(|(_, l, w)| (*l, *w)));
            if m.target != shown_id {
                m.slide = m.drawn.filter(|_| motion_on && target.is_some()).map(|(l, w)| (l, w, Instant::now()));
                m.target = shown_id;
            }
            let rect = target.map(|(l, w)| match m.slide {
                Some((from_l, from_w, since)) => {
                    let t = since.elapsed().as_secs_f32() / TAB_SLIDE.as_secs_f32();
                    if t >= 1. {
                        m.slide = None;
                    } else {
                        window.request_animation_frame();
                    }
                    let k = ease(t);
                    (from_l + (l - from_l) * k, from_w + (w - from_w) * k)
                }
                None => (l, w),
            });
            m.drawn = rect;
            // Closed tabs gone by now go.
            m.closing.retain(|(.., since)| since.elapsed() < TAB_SLIDE);
            if !m.closing.is_empty() {
                window.request_animation_frame();
            }
            rect
        };
        let resting_side = split && self.active.is_some_and(|a| self.tabs.get(a).is_some_and(|t| t.side != side));
        let closing = self.tab_motion.borrow()[side].closing.clone();
        let ghost = |width: f32, name: SharedString, since: Instant| {
            let t = ease(since.elapsed().as_secs_f32() / TAB_SLIDE.as_secs_f32());
            div()
                .flex_none()
                .h(px(28.))
                .w(gpui::px(width * (1. - t)))
                .overflow_hidden()
                .opacity(1. - t)
                .flex()
                .items_center()
                .pl(px(12.))
                .whitespace_nowrap()
                .text_size(px(ui::T_MD))
                .text_color(theme.muted)
                .child(name)
                .into_any_element()
        };
        let tabs: Vec<(gpui::EntityId, AnyElement)> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.side == side)
            .map(|(ix, tab)| {
                let element = {
                    let editor = tab.editor.read(cx);
                    let shown = self.shown[side].as_ref() == Some(&tab.editor);
                    // (Its own background only while the sliding highlight has no place for it yet.)
                    let lit_by_highlight = shown && highlight.is_some();
                    // With two sides, the one not being worked in shows its tab a little quieter.
                    let active = shown && (!split || self.active == Some(ix));
                    let resting = shown && !active;
                    let dirty = editor.buffer.is_dirty();
                    let missing = editor.missing;
                    let read_only = editor.read_only;
                    let group = format!("tab-{ix}");
                    let pinned = tab.pinned;
                    let passing = tab.passing && cx.global::<Settings>().preview_tabs;
                    let pin_editor = tab.editor.clone();
                    // Unsaved: a small dot, which turns into the close button under the pointer.
                    // Pinned: a pin in its place, which unpins.
                    let close = div()
                        .id(("close", ix))
                        .map(|d| {
                            if pinned {
                                d.tooltip(ui::tip("Unpin", None))
                            } else {
                                d.tooltip(ui::tip("Close", Some(Box::new(CloseTab))))
                            }
                        })
                        .relative()
                        .size(px(16.))
                        .flex_none()
                        .rounded(px(ui::R_KEY))
                        .hover(|s| s.bg(ui::hover(&theme)))
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(!dirty, |d| d.invisible())
                                .group_hover(group.clone(), |s| s.invisible())
                                .child(div().size(px(7.)).rounded_full().bg(theme.muted)),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(dirty || (!active && !pinned), |d| d.invisible())
                                .group_hover(group.clone(), |s| s.visible())
                                .child(
                                    svg()
                                        .path(if pinned { "icons/pin.svg" } else { "icons/x.svg" })
                                        .size(px(if pinned { 11. } else { 10. }))
                                        .text_color(theme.muted),
                                ),
                        )
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            if pinned {
                                this.set_pinned(&pin_editor, false, cx);
                            } else {
                                this.close_tab_at(ix, window, cx);
                            }
                        }));
                    let (name, folder) = labels[ix].clone();
                    // Its language's logo, as the files have it: quieter than its name.
                    let logo = editor.path().and_then(crate::file_icons::for_path).map(|logo| {
                        svg().path(logo).size(px(11.)).flex_none().text_color(if active || resting {
                            theme.muted
                        } else {
                            theme.faint
                        })
                    });
                    let dragged = DraggedTab { editor: tab.editor.clone(), label: name.clone().into() };
                    // Its whole path under the pointer (two "mod.rs" told apart without opening).
                    let path_tip = editor.path().map(|p| {
                        let root = self.roots.root_for(p);
                        p.strip_prefix(root).unwrap_or(p).display().to_string()
                    });
                    let tab_id = tab.editor.entity_id().as_u64();
                    let motion = cx.global::<Settings>().smooth_motion;
                    // A new file being named: the field in place of its name.
                    let naming = (self.naming_editor() == Some(&tab.editor))
                        .then(|| self.render_file_naming(&theme, cx))
                        .flatten();
                    div()
                        .id(("tab", ix))
                        // (Not over its name being typed: the path it had may be going.)
                        .when_some(path_tip.filter(|_| naming.is_none()), |t, tip| t.tooltip(ui::tip(tip, None)))
                        .debug_selector(|| format!("tab {name}"))
                        .group(group)
                        // (In the title bar, where a press elsewhere moves the window: this one is the tab's.)
                        .when(!cfg!(target_os = "macos"), |t| {
                            t.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                                // (Its menu, not also the system's for the title bar.)
                                .on_mouse_up(MouseButton::Right, |_, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                })
                        })
                        .on_drag(dragged, |tab, _, _, cx| cx.new(|_| TabGhost { label: tab.label.clone() }))
                        .drag_over::<DraggedTab>({
                            let line = theme.caret;
                            move |style, _, _, _| style.border_l_2().border_color(line)
                        })
                        .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                            cx.stop_propagation();
                            this.drop_tab(&dragged.editor, Some(ix), side, window, cx);
                        }))
                        .h(px(28.))
                        .max_w(px(if naming.is_some() { 480. } else { 220. }))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.))
                        .pl(px(12.))
                        .pr(px(6.))
                        .rounded(px(ui::R_CONTROL))
                        .text_size(px(ui::T_MD))
                        .text_color(if active || resting { theme.foreground } else { theme.muted })
                        .when(active && !lit_by_highlight, |tab| tab.bg(theme.hairline))
                        .when(resting && !lit_by_highlight, |tab| tab.bg(theme.hairline.opacity(0.45)))
                        .when(!shown, |tab| tab.hover(|s| s.bg(ui::hover(&theme))))
                        .map(|tab| match naming {
                            Some(field) => tab.child(field),
                            None => tab.child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .children(logo)
                                    // Deleted on disk: struck through, until saved back.
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .when(missing, |d| d.line_through().text_color(theme.muted))
                                            // Passing: slanted, until kept.
                                            .when(passing, |d| d.italic())
                                            .child(name),
                                    )
                                    // Can't be written (its permissions): a lock, faintly.
                                    .when(read_only, |d| {
                                        d.child(
                                            svg()
                                                .path("icons/lock.svg")
                                                .size(px(11.))
                                                .flex_none()
                                                .text_color(theme.faint),
                                        )
                                    })
                                    .children(folder.map(|f| div().flex_none().text_color(theme.faint).child(f))),
                            ),
                        })
                        .child(close)
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            // (A click in the field being typed in stays there.)
                            if this.naming_editor().is_some_and(|e| this.tabs.get(ix).is_some_and(|t| &t.editor == e)) {
                                return;
                            }
                            let passing = this.tabs.get(ix).is_some_and(|t| t.passing);
                            this.activate(ix, window, cx);
                            // A double-click keeps a passing tab; on a kept one, its name is
                            // asked for: renamed in place.
                            if event.click_count() >= 2
                                && let Some(editor) = this.tabs.get(ix).map(|t| t.editor.clone())
                            {
                                if passing {
                                    this.keep_tab(&editor, cx);
                                } else {
                                    this.rename_in_tab(&editor, window, cx);
                                }
                            }
                        }))
                        // Right-click: what can be done with the tab.
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                if let Some(tab) = this.tabs.get(ix) {
                                    this.tab_menu =
                                        Some(TabMenu { editor: tab.editor.clone(), position: event.position });
                                    // The keyboard stays with the editor, not the window behind it.
                                    window.prevent_default();
                                    cx.notify();
                                }
                            }),
                        )
                        // Middle-click closes, as in browsers.
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| this.close_tab_at(ix, window, cx)),
                        )
                        // A new tab comes in with a fade (once: keyed by its file's editor).
                        .with_animation(
                            SharedString::from(format!("tab-in-{tab_id}")),
                            gpui::Animation::new(Duration::from_millis(180)).with_easing(gpui::ease_out_quint()),
                            move |tab, t| if motion { tab.opacity(t) } else { tab },
                        )
                };
                (tab.editor.entity_id(), element.into_any_element())
            })
            .collect();
        // The row: the highlight behind, then the tabs, closing ones where they were.
        let mut kinds: Vec<Option<gpui::EntityId>> = vec![None];
        let mut children: Vec<AnyElement> = vec![
            div()
                .absolute()
                .top_0()
                .left(gpui::px(highlight.map_or(0., |h| h.0)))
                .w(gpui::px(highlight.map_or(0., |h| h.1)))
                .h(px(28.))
                .rounded(px(ui::R_CONTROL))
                .bg(if resting_side { theme.hairline.opacity(0.45) } else { theme.hairline })
                .when(highlight.is_none(), |d| d.invisible())
                .into_any_element(),
        ];
        let place_ghosts = |after: Option<gpui::EntityId>, kinds: &mut Vec<_>, children: &mut Vec<AnyElement>| {
            for (_, width, name, since) in closing.iter().filter(|(a, ..)| *a == after) {
                kinds.push(None);
                children.push(ghost(*width, name.clone(), *since));
            }
        };
        place_ghosts(None, &mut kinds, &mut children);
        for (id, element) in tabs {
            kinds.push(Some(id));
            children.push(element);
            place_ghosts(Some(id), &mut kinds, &mut children);
        }
        self.tab_motion.borrow_mut()[side].kinds = kinds;
        let motion = self.tab_motion.clone();
        let scroll = self.tab_scroll[side].clone();
        let overflowing = scroll.max_offset().width > gpui::px(1.);
        let (at_start, at_end) =
            (scroll.offset().x >= gpui::px(-1.), scroll.offset().x <= -scroll.max_offset().width + gpui::px(1.));
        let row = div()
            // Where each tab was drawn, for the highlight to go to (the next frame).
            .on_children_prepainted(move |bounds, _, _| {
                let mut all = motion.borrow_mut();
                let m = &mut all[side];
                // (The row's start: its first child in the flow, the highlight aside.)
                let Some(origin) = bounds.get(1).map(|b| b.left()) else {
                    m.places.clear();
                    return;
                };
                let places = m
                    .kinds
                    .iter()
                    .zip(bounds.iter())
                    .filter_map(|(kind, b)| kind.map(|id| (id, f32::from(b.left() - origin), f32::from(b.size.width))))
                    .collect();
                m.places = places;
            })
            .id(("tabs", side))
            .relative()
            .flex()
            .gap(px(2.))
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll[side])
            // A mouse's wheel (up and down only) goes along the tabs too.
            .on_scroll_wheel(cx.listener(move |this, event: &gpui::ScrollWheelEvent, _, cx| {
                let delta = event.delta.pixel_delta(gpui::px(20.));
                if delta.y.abs() > delta.x.abs() {
                    let handle = &this.tab_scroll[side];
                    let most = handle.max_offset().width;
                    let mut offset = handle.offset();
                    offset.x = (offset.x + delta.y).clamp(-most, gpui::px(0.));
                    handle.set_offset(offset);
                    cx.notify();
                }
            }))
            // Dropped past the last tab: at the end of this side.
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(&dragged.editor, None, side, window, cx)
            }))
            .children(children);
        // Too many to show: faded ends say there's more, and a button lists them all.
        let fade = |left: bool| {
            let (from, to) = (theme.surface, theme.surface.opacity(0.));
            // (Opaque at the edge, so no half letter shows there.)
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(px(40.))
                .when(left, |d| {
                    d.left_0().bg(gpui::linear_gradient(
                        90.,
                        gpui::linear_color_stop(from, 0.35),
                        gpui::linear_color_stop(to, 1.),
                    ))
                })
                .when(!left, |d| {
                    d.right_0().bg(gpui::linear_gradient(
                        270.,
                        gpui::linear_color_stop(from, 0.35),
                        gpui::linear_color_stop(to, 1.),
                    ))
                })
        };
        div()
            .relative()
            .min_w_0()
            .flex()
            .items_center()
            .child(
                div()
                    .relative()
                    .flex()
                    .min_w_0()
                    .child(row)
                    .when(overflowing && !at_start, |d| d.child(fade(true)))
                    .when(overflowing && !at_end, |d| d.child(fade(false))),
            )
            .when(overflowing, |d| {
                d.child(
                    div()
                        .id(("all-tabs", side))
                        .flex_none()
                        .ml(px(2.))
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(ui::R_KEY))
                        .cursor_pointer()
                        .hover(|s| s.bg(ui::hover(&theme)))
                        .tooltip(ui::tip("All open tabs", Some(Box::new(ShowOpenTabs))))
                        .child(
                            svg()
                                .path("icons/chevron-right.svg")
                                .size(px(11.))
                                .text_color(theme.muted)
                                .with_transformation(gpui::Transformation::rotate(gpui::radians(
                                    std::f32::consts::FRAC_PI_2,
                                ))),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.show_open_tabs(&ShowOpenTabs, window, cx)
                        })),
                )
            })
            .into_any_element()
    }

    /// The items a tab's menu shows: closing, its path, the other side.
    pub(super) fn tab_menu_items(&self, editor: &Entity<Editor>, cx: &App) -> Vec<TabMenuItem> {
        use TabMenuItem::*;
        let Some(ix) = self.tabs.iter().position(|t| &t.editor == editor) else { return Vec::new() };
        let mut items = vec![if self.tabs[ix].pinned { Unpin } else { Pin }, Close];
        if self.tabs.len() > 1 {
            items.push(CloseOthers);
        }
        let side = self.side_tabs(self.tabs[ix].side);
        if side.last() != Some(&ix) {
            items.push(CloseToTheRight);
        }
        // (Only when some are saved and some aren't: otherwise it's "Close All".)
        let dirty = |t: &Tab| t.editor.read(cx).buffer.is_dirty() || t.editor.read(cx).missing;
        if self.tabs.iter().any(|t| !t.pinned && !dirty(t)) && self.tabs.iter().any(dirty) {
            items.push(CloseSaved);
        }
        // To a side of its own: right of the others, or below them; or back.
        if self.tabs.len() > 1 {
            if self.tabs[ix].side == 0 {
                items.extend([MoveRight, MoveDown]);
            } else {
                items.push(MoveBack);
            }
        }
        if editor.read(cx).path().is_some() {
            items.extend([Rename, CopyPath, CopyRelativePath, Reveal, OpenInTerminal, OtherSide]);
            if self.repo.branch.is_some() {
                items.extend([History, CopyLink]);
            }
        }
        items.push(Duplicate);
        items
    }

    pub(super) fn run_tab_menu_item(&mut self, item: TabMenuItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.tab_menu.take() else { return };
        let editor = menu.editor;
        let Some(ix) = self.tabs.iter().position(|t| t.editor == editor) else { return };
        let path = editor.read(cx).path().map(Path::to_path_buf);
        match item {
            TabMenuItem::Pin | TabMenuItem::Unpin => self.set_pinned(&editor, item == TabMenuItem::Pin, cx),
            TabMenuItem::Close => self.close_tab_at(ix, window, cx),
            TabMenuItem::Duplicate => self.duplicate_tab(&editor, window, cx),
            TabMenuItem::Rename => self.rename_in_tab(&editor, window, cx),
            TabMenuItem::CloseOthers => {
                let others = self.unpinned().filter(|e| *e != editor).collect();
                self.confirm_unsaved(CloseAction::CloseTabs(others), window, cx);
            }
            TabMenuItem::CloseToTheRight => {
                let side = self.side_tabs(self.tabs[ix].side);
                let after = side.iter().skip_while(|&&i| i != ix).skip(1);
                let editors = after.filter(|&&i| !self.tabs[i].pinned).map(|&i| self.tabs[i].editor.clone()).collect();
                self.confirm_unsaved(CloseAction::CloseTabs(editors), window, cx);
            }
            TabMenuItem::CloseSaved => self.close_saved_tabs(&CloseSavedTabs, window, cx),
            TabMenuItem::CopyPath => self.copy_path(path.as_deref(), false, cx),
            TabMenuItem::CopyRelativePath => self.copy_path(path.as_deref(), true, cx),
            TabMenuItem::Reveal => {
                if let Some(path) = path {
                    cx.reveal_path(&path);
                }
            }
            // A terminal in the file's folder.
            TabMenuItem::OpenInTerminal => {
                if let Some(dir) = path.as_deref().and_then(Path::parent) {
                    self.open_terminal_in(dir.to_path_buf(), window, cx);
                }
            }
            TabMenuItem::History => {
                self.activate(ix, window, cx);
                self.file_history(&FileHistory, window, cx);
            }
            TabMenuItem::CopyLink => {
                self.activate(ix, window, cx);
                self.copy_line_link(cx);
            }
            TabMenuItem::OtherSide => {
                self.activate(ix, window, cx);
                self.open_on_other_side(window, cx);
            }
            TabMenuItem::MoveRight | TabMenuItem::MoveDown | TabMenuItem::MoveBack => {
                self.activate(ix, window, cx);
                match item {
                    TabMenuItem::MoveRight => self.move_tab_to(1, Some(false), window, cx),
                    TabMenuItem::MoveDown => self.move_tab_to(1, Some(true), window, cx),
                    _ => self.move_tab_to(0, None, window, cx),
                }
            }
        }
        cx.notify();
    }

    /// Files dropped on a Markdown file: a link to each where they landed. One from outside
    /// the project is copied next to the Markdown file first, so the link keeps working.
    pub(super) fn link_dropped(
        &mut self,
        editor: Entity<Editor>,
        paths: &[PathBuf],
        at: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = editor.read(cx).path().and_then(Path::parent).map(Path::to_path_buf) else { return };
        let mut links = Vec::new();
        for path in paths {
            // (In one of the window's folders: linked where it is; elsewhere, copied in.)
            let target = if self.roots.contains(path) {
                path.clone()
            } else {
                match crate::fs_ops::copy_into(path, &dir) {
                    Ok(copy) => copy,
                    Err(problem) => {
                        self.show_notice(problem, cx);
                        continue;
                    }
                }
            };
            links.push(crate::markdown::view::link_to(&dir, &target));
        }
        if !links.is_empty() {
            editor.update(cx, |editor, cx| {
                let ending = editor.style.line_ending.text();
                editor.insert_at(at, &links.join(ending), cx)
            });
        }
    }

    /// A file's path on the clipboard: in full, or from the project's folder.
    pub(super) fn copy_path(&self, path: Option<&Path>, relative: bool, cx: &mut Context<Self>) {
        let Some(path) = path else { return };
        let root = self.roots.root_for(path).to_path_buf();
        let shown = if relative { path.strip_prefix(&root).unwrap_or(path) } else { path };
        crate::system_clipboard::write(cx, gpui::ClipboardItem::new_string(shown.display().to_string()));
    }

    /// Rename File… and Move File to Trash… from ⌘K: the open file chosen in the files,
    /// which then asks for its new name, or whether to trash it, as it does from there.
    pub(super) fn open_file_in_tree(&mut self, rename: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_path(cx) else { return };
        if !self.roots.contains(&path) {
            return self.show_notice("Only files in the project can be renamed or trashed here.".into(), cx);
        }
        self.show_files(&ShowFiles, window, cx);
        self.tree.update(cx, |tree, cx| {
            tree.set_active(Some(path), cx);
            if rename {
                tree.rename(&crate::file_tree::Rename, window, cx);
            } else {
                tree.trash(&crate::file_tree::Trash, window, cx);
            }
        });
    }

    /// New File / New Folder in Project from ⌘K (the keys elsewhere than in the files, which
    /// handle their own): the files shown, the field beside the open file, else at the top.
    pub(super) fn new_in_project(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.active_path(cx).filter(|p| self.roots.contains(p));
        self.show_files(&ShowFiles, window, cx);
        self.tree.update(cx, |tree, cx| {
            if let Some(path) = at {
                tree.set_active(Some(path), cx);
            }
            if folder {
                tree.new_folder(&crate::file_tree::NewFolder, window, cx);
            } else {
                tree.new_file(&crate::file_tree::NewFile, window, cx);
            }
        });
    }

    /// The open file's path, for the commands about it.
    pub(super) fn active_path(&self, cx: &App) -> Option<PathBuf> {
        self.active_editor()?.read(cx).path().map(Path::to_path_buf)
    }

    /// What the text's menu offers: the clipboard; with a language server, what it knows of
    /// the name there; with AI, asking it to change the code; formatting.
    pub(super) fn text_menu_items(&self, editor: &Entity<Editor>, cx: &App) -> Vec<TextMenuItem> {
        use crate::editor::{
            Copy, Cut, FindReferences, FormatDocument, GoToDefinition, InlineAssist, Paste, RenameSymbol,
        };
        let item = |label, action: Box<dyn Action>, group| TextMenuItem { label, action, group, at_click: false };
        let at_click = |label, action: Box<dyn Action>, group| TextMenuItem { label, action, group, at_click: true };
        let editor = editor.read(cx);
        let mut items = vec![
            item("Cut", Box::new(Cut), false),
            item("Copy", Box::new(Copy), false),
            item("Paste", Box::new(Paste), false),
        ];
        if editor.has_language_server(cx) {
            items.push(at_click("Go to Definition", Box::new(GoToDefinition), true));
            items.push(at_click("Find References", Box::new(FindReferences), false));
            items.push(at_click("Rename…", Box::new(RenameSymbol), false));
        }
        if cx.global::<Settings>().ai.active() != ProviderId::Off {
            items.push(item("Edit with AI…", Box::new(InlineAssist), true));
        }
        items.push(item("Format Document", Box::new(FormatDocument), !items.last().is_some_and(|i| i.group)));
        items
    }

    /// An item picked: the keys back in the text, and what it does done there.
    pub(super) fn run_text_menu_item(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.text_menu.take() else { return };
        let Some(item) = menu.items.into_iter().nth(ix) else { return };
        if item.at_click
            && let Some((editor, at)) = menu.clicked
        {
            editor.update(cx, |editor, cx| editor.caret_to(at, cx));
        }
        window.focus(&menu.keys);
        window.dispatch_action(item.action, cx);
        cx.notify();
    }

    /// A file with a reading view says so where it shows, top right: Preview (Edit, in it),
    /// beside it for Markdown, In Browser for a web page. Gone while typing, as the bars are.
    pub(super) fn render_preview_chips(
        &self,
        editor: Entity<Editor>,
        shown: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let e = editor.read(cx);
        let web = e.path().is_some_and(crate::editor::is_web_page);
        if !(e.has_preview() || web) || e.preview.is_some() || shown <= 0.01 {
            return None;
        }
        let (reading, markdown) = (e.reading, e.is_markdown());
        let theme = cx.global::<Theme>().clone();
        let keys = crate::palette::shortcut(&crate::editor::ToggleMarkdownPreview, cx);
        let chip = |id: &'static str, label: &'static str, keys: Option<String>| {
            div()
                .id(id)
                .debug_selector(move || format!("chip {label}"))
                .h(px(22.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(ui::R_CONTROL))
                .border_1()
                .border_color(theme.hairline)
                .bg(theme.background)
                .text_size(px(ui::T_SM))
                .text_color(theme.muted)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.foreground).bg(ui::hover(&theme)))
                .active(|s| s.opacity(0.7))
                .child(crate::i18n::t(label))
                .children(keys.map(|k| div().text_color(theme.faint).child(k)))
        };
        let main = if web {
            let editor = editor.clone();
            chip("chip-browser", "Preview in Browser", keys).on_click(cx.listener(
                move |_, _: &ClickEvent, window, cx| {
                    window.focus(&editor.focus_handle(cx));
                    window.dispatch_action(Box::new(PreviewInBrowser), cx);
                },
            ))
        } else {
            let editor = editor.clone();
            chip("chip-preview", if reading { "Edit" } else { "Preview" }, keys).on_click(cx.listener(
                move |_, _: &ClickEvent, window, cx| {
                    editor.update(cx, |e, cx| {
                        e.toggle_markdown_preview(&crate::editor::ToggleMarkdownPreview, window, cx)
                    });
                },
            ))
        };
        let side = (markdown && !reading).then(|| {
            let editor = editor.clone();
            chip("chip-side", "To the Side", crate::palette::shortcut(&OpenPreviewToTheSide, cx)).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    window.focus(&editor.focus_handle(cx));
                    this.open_preview_to_the_side(&OpenPreviewToTheSide, window, cx);
                },
            ))
        });
        Some(
            div()
                .absolute()
                .top(px(6.))
                .right(px(18.))
                .flex()
                .gap(px(6.))
                .opacity(shown)
                .children(side)
                .child(main)
                .into_any_element(),
        )
    }

    /// While ⌃ is held after ⌃Tab: the tabs used lately, the one it has reached marked, so
    /// it isn't a blind walk past a few.
    pub(super) fn render_tab_switcher(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.switching?;
        let theme = cx.global::<Theme>().clone();
        let labels = self.tab_labels(cx);
        const SHOWN: usize = 9;
        // A window of them, around the one reached.
        let first = at.saturating_sub(SHOWN - 1);
        let rows = self.used.iter().enumerate().skip(first).take(SHOWN).filter_map(|(i, id)| {
            let ix = self.tabs.iter().position(|t| t.editor.entity_id() == *id)?;
            let (name, folder) = labels.get(ix).cloned()?;
            let logo = self.tabs[ix].editor.read(cx).path().and_then(crate::file_icons::for_path).map(|logo| {
                svg().path(logo).size(px(11.)).flex_none().text_color(if i == at { theme.caret } else { theme.faint })
            });
            Some(
                div()
                    .id(("tab-switcher", i))
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(ui::R_ROW))
                    .cursor_pointer()
                    .text_color(if i == at { theme.foreground } else { theme.muted })
                    .when(i == at, |row| row.bg(theme.accent_soft))
                    .when(i != at, |row| row.hover(|s| s.bg(ui::hover_on_raised(&theme))))
                    // A click picks it, as letting go of ⌃ there would.
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.switching = Some(i);
                        this.settle_switch_to(window, cx);
                    }))
                    .children(logo)
                    .child(div().truncate().child(name))
                    .children(folder.map(|f| div().flex_none().text_color(theme.faint).child(f))),
            )
        });
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(120.))
                .child(
                    div()
                        .w(px(320.))
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .rounded(px(ui::R_MODAL))
                        .border_1()
                        .border_color(theme.hairline)
                        .bg(theme.raised)
                        .shadow_lg()
                        .text_size(px(ui::T_MD))
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_text_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.text_menu.as_ref()?;
        let theme = cx.global::<Theme>();
        let items = menu.items.iter().enumerate().map(|(i, item)| {
            let keys = crate::palette::shortcut(item.action.as_ref(), cx);
            let label = item.label;
            div()
                .when(item.group && i > 0, |d| d.mt(px(4.)).pt(px(4.)).border_t_1().border_color(theme.hairline))
                .child(
                    div()
                        .id(("text-menu", i))
                        .debug_selector(move || format!("text-menu {label}"))
                        .h(px(26.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(24.))
                        .rounded(px(ui::R_ROW))
                        .cursor_pointer()
                        .text_color(theme.foreground)
                        .when(self.menu_selected == Some(i), |d| d.bg(theme.accent_soft))
                        .hover(|s| s.bg(ui::hover_on_raised(theme)))
                        .child(crate::i18n::t(label))
                        .children(keys.map(|k| div().text_color(theme.faint).child(k)))
                        .active(|s| s.opacity(0.7))
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| this.run_text_menu_item(i, window, cx)),
                        ),
                )
        });
        Some(
            gpui::deferred(
                gpui::anchored().position(menu.position).snap_to_window_with_margin(gpui::px(8.)).child(
                    div()
                        .occlude()
                        .min_w(px(220.))
                        .p(px(4.))
                        .rounded(px(ui::R_POPOVER))
                        .bg(theme.raised)
                        .border_1()
                        .border_color(theme.hairline)
                        .shadow_lg()
                        .text_size(px(ui::T_MD))
                        .key_context("PopupMenu")
                        .track_focus(&self.menu_focus)
                        .on_action(cx.listener(Self::popup_next))
                        .on_action(cx.listener(Self::popup_previous))
                        .on_action(cx.listener(Self::popup_confirm))
                        .on_action(cx.listener(Self::popup_close))
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.text_menu = None;
                            cx.notify();
                        }))
                        .children(items),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(super) fn render_tab_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.tab_menu.as_ref()?;
        let theme = cx.global::<Theme>();
        let items = self.tab_menu_items(&menu.editor, cx).into_iter().enumerate().map(|(i, item)| {
            div()
                .when(item.starts_group() && i > 0, |d| {
                    d.mt(px(4.)).pt(px(4.)).border_t_1().border_color(theme.hairline)
                })
                .child(
                    div()
                        .id(("tab-menu", i))
                        .debug_selector(|| format!("tab-menu {}", item.label()))
                        .h(px(26.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(ui::R_ROW))
                        .cursor_pointer()
                        .text_color(theme.foreground)
                        .when(self.menu_selected == Some(i), |d| d.bg(theme.accent_soft))
                        .hover(|s| s.bg(ui::hover_on_raised(theme)))
                        .child(crate::i18n::t(item.label()))
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.run_tab_menu_item(item, window, cx)
                        })),
                )
        });
        Some(
            gpui::deferred(
                gpui::anchored().position(menu.position).snap_to_window_with_margin(gpui::px(8.)).child(
                    div()
                        .occlude()
                        .min_w(px(220.))
                        .p(px(4.))
                        .rounded(px(ui::R_POPOVER))
                        .bg(theme.raised)
                        .border_1()
                        .border_color(theme.hairline)
                        .shadow_lg()
                        .text_size(px(ui::T_MD))
                        .key_context("PopupMenu")
                        .track_focus(&self.menu_focus)
                        .on_action(cx.listener(Self::popup_next))
                        .on_action(cx.listener(Self::popup_previous))
                        .on_action(cx.listener(Self::popup_confirm))
                        .on_action(cx.listener(Self::popup_close))
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.tab_menu = None;
                            cx.notify();
                        }))
                        .children(items),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
