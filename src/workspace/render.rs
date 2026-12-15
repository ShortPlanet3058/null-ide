//! The window drawn.

use super::*;

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keys_for_menus(window, cx);
        static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
        let _first = FIRST
            .swap(false, std::sync::atomic::Ordering::Relaxed)
            .then(|| crate::trace::step(|| "window first laid out".into()))
            .flatten();
        ui::apply_zoom(window, cx);
        // While the welcome shows, the keys are its own: a file the session reopened behind
        // it took them once, and typing went to a project out of sight.
        if let Some((welcome, _)) = &self.welcome {
            let handle = welcome.focus_handle(cx);
            if !handle.contains_focused(window, cx) {
                window.focus(&handle);
            }
        }
        // The menu bar's toggles say what they'll do in the window in front.
        if window.is_window_active() {
            let settings = cx.global::<Settings>();
            let wrapping = self.active_editor().map(|e| {
                let e = e.read(cx);
                if e.is_prose() { settings.wrap_prose } else { settings.word_wrap_for(e.language_name()) }
            });
            // (Focus mode hides the terminal: the menu would show it.)
            let terminal_open = self.terminal_panel.open.on && !self.focus_mode;
            let shown = menus::InFront { wrapping, terminal_open: Some(terminal_open) };
            menus::in_front(shown, cx);
        }
        self.show_test_marks(cx);
        // The files open in tabs, for a search of those only.
        let open: Vec<PathBuf> =
            self.tabs.iter().filter_map(|t| t.editor.read(cx).path().map(Path::to_path_buf)).collect();
        if self.project_search.read(cx).open_files != open {
            self.project_search.update(cx, |search, _| search.open_files = open);
        }
        let (chrome, fading) = self.chrome.value(FADE_IN, FADE_OUT);
        let (sidebar, sliding) = self.sidebar.value(SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        let (searching, switching) = self.sidebar_search.value(SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        let (terminal_shown, terminal_sliding) = self.terminal_panel.open.value(TERMINAL_SLIDE, TERMINAL_SLIDE);
        if fading || sliding || switching || terminal_sliding {
            window.request_animation_frame();
        }
        let opacity = DIMMED + (1. - DIMMED) * chrome;
        // (In real pixels at the zoom: worked out beside the window's width.)
        let base = self.sidebar_base;
        let full_width = ui::zoomed(base + (SEARCH_SIDEBAR_WIDTH.max(base) - base) * searching, cx);
        // Focus mode hides the sidebar without changing the setting.
        let sidebar_width = if self.focus_mode { 0. } else { full_width * sidebar };
        let switch = self.render_sidebar_switch(cx);
        let sidebar_content = if self.sidebar_search.on && !self.project_search.read(cx).has_query(cx) {
            // Nothing typed yet (or cleared with Esc): the field, the files still under it.
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(div().flex_none().pt(px(6.)).pb(px(2.)).child(self.project_search.clone()))
                .child(div().flex_1().min_h_0().child(self.tree.clone()))
        } else if self.sidebar_search.on {
            div().flex_1().min_h_0().pt(px(6.)).child(self.project_search.clone())
        } else if self.sidebar_git && sidebar_width > 0.5 {
            div().flex_1().min_h_0().child(self.git_view.clone())
        } else if self.sidebar_tests && sidebar_width > 0.5 {
            div().flex_1().min_h_0().child(self.render_tests(window, cx))
        } else {
            // The files, a field above them to search in them (it becomes the search).
            if sidebar_width > 0.5 {
                self.sync_tree_outline(cx);
            }
            let theme = cx.global::<Theme>();
            let keys = crate::palette::shortcut(&SearchProject, cx);
            let field = ui::field(theme)
                .id("search-in-files")
                .flex_none()
                .mx(px(12.))
                .mt(px(10.))
                .mb(px(2.))
                .gap(px(8.))
                .cursor_text()
                .text_color(theme.faint)
                .child(div().flex_1().child(crate::i18n::t("Search in files")))
                .children(keys.map(|k| div().flex_none().text_size(px(ui::T_SM)).child(k)))
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.search_project(&SearchProject, window, cx)),
                );
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(field)
                .child(div().flex_1().min_h_0().child(self.tree.clone()))
        };

        let root = self.roots.primary().to_path_buf();
        let lsp_status = self.language_status(cx);
        let conflicts = self.active_editor().map_or(0, |e| e.read(cx).conflicts_shown().len());
        // Where the caret is in the code, after the file's name: `Shop › checkout`, each
        // with its row (a click goes there).
        let trail: Vec<(String, usize)> = self
            .active_editor()
            .cloned()
            .and_then(|editor| {
                let (row, plain) = {
                    let e = editor.read(cx);
                    (e.caret_point().0, e.preview.is_none() && !e.reading && e.extra.is_empty())
                };
                if !plain {
                    return None;
                }
                let items = self.outline_items(&editor, 300_000, cx)?;
                Some(crate::outline::trail_items(&items, row).into_iter().map(|i| (i.name.clone(), i.row)).collect())
            })
            .unwrap_or_default();
        let (status_items, problems): (Vec<String>, (usize, usize)) = match self.active_editor().map(|e| e.read(cx)) {
            Some(editor) => {
                let (line, col) = editor.buffer.point(editor.shown_caret(cx));
                let path = editor.path().map(|p| self.roots.display(p));
                let problems = editor.problems(cx);
                let count = |s| problems.iter().filter(|p| p.severity == s).count();
                let mut path = path
                    .map(|p| shorten_path(&p, STATUS_PATH_CHARS))
                    .unwrap_or_else(|| crate::i18n::t("Untitled").to_string());
                if editor.missing {
                    path = crate::i18n::t_with("{path} · deleted on disk", &[("path", &path)]);
                }
                if let Some(preview) = &editor.preview {
                    (vec![path, preview.summary()], (0, 0))
                } else {
                    (
                        vec![
                            path,
                            match editor.extra.len() {
                                _ if editor.reading => crate::i18n::t("Preview").to_string(),
                                // A character that can't be seen, at the caret: named.
                                // Vim's keys: the mode first ("Normal · Ln 4, Col 9"); a character
                                // that can't be seen, at the caret: named after.
                                0 => {
                                    let mut label = match editor.vim_mode(cx) {
                                        Some(mode) => match editor.vim_recording() {
                                            Some(name) => format!(
                                                "{} · {} · {}",
                                                mode.label(),
                                                crate::i18n::t_with(
                                                    "Recording @{name}",
                                                    &[("name", &name.to_string())]
                                                ),
                                                position_label(editor, line, col)
                                            ),
                                            None => format!("{} · {}", mode.label(), position_label(editor, line, col)),
                                        },
                                        None => position_label(editor, line, col),
                                    };
                                    if let Some(invisible) = editor.invisible_at_caret() {
                                        label = format!("{label} · {invisible}");
                                    }
                                    label
                                }
                                // Vim's block: its cursors are the block's lines.
                                n if editor.vim_mode(cx) == Some(crate::editor::vim::Mode::VisualBlock) => match editor
                                    .vim_recording()
                                {
                                    Some(name) => crate::i18n::t_with(
                                        "Visual Block · Recording @{name} · {0} lines",
                                        &[("name", &name.to_string()), ("0", &(n + 1).to_string())],
                                    ),
                                    None => {
                                        crate::i18n::t_with("Visual Block · {0} lines", &[("0", &(n + 1).to_string())])
                                    }
                                },
                                n => crate::i18n::t_with("{0} cursors · Esc for one", &[("0", &(n + 1).to_string())]),
                            },
                        ],
                        (count(lsp_types::DiagnosticSeverity::ERROR), count(lsp_types::DiagnosticSeverity::WARNING)),
                    )
                }
            }
            // (No folder open: Null's own scratch folder isn't one to show.)
            None if crate::session::is_scratch(&root) => (Vec::new(), (0, 0)),
            None => {
                let home = crate::tools::home_dir();
                let shown = match home.as_ref().and_then(|h| root.strip_prefix(h).ok()) {
                    Some(rest) => Path::new("~").join(rest).display().to_string(),
                    // (A server's folder as people write it: `me@box:/home/me/app`.)
                    None => crate::remote::shown(&root),
                };
                (vec![shorten_path(&shown, STATUS_PATH_CHARS)], (0, 0))
            }
        };
        // Python with the project's own environment: which one ("Python (.venv)").
        let editor = self.active_editor().map(|e| e.read(cx)).filter(|e| e.preview.is_none());
        let python = editor.filter(|e| e.language_name() == "Python").and_then(|e| e.path().map(Path::to_path_buf));
        let env = python.map(|path| {
            // (Looked for once per file, not every frame.)
            if self.python_env_here.as_ref().is_none_or(|(of, _)| *of != path) {
                let env = crate::python_env::find_for(self.roots.root_for(&path), &path);
                self.python_env_here = Some((path, env));
            }
            self.python_env_here.as_ref().and_then(|(_, env)| env.clone())
        });
        let language = self.active_editor().map(|e| e.read(cx)).filter(|e| e.preview.is_none()).map(|e| {
            let name = e.language_name();
            match (name, env.flatten()) {
                ("Python", Some(env)) => {
                    format!("{name} ({})", crate::python_env::label(&env, self.roots.root_for(&env)))
                }
                _ => name.to_string(),
            }
        });
        let split = self.is_split();
        let stacked = split && self.stacked;
        let tabs_left = self.render_tabs(0, window, cx);
        // The second side's tabs: in the title bar beside the first's, or over it when below.
        let tabs_right = (split && !stacked).then(|| self.render_tabs(1, window, cx));
        let tabs_below = stacked.then(|| self.render_tabs(1, window, cx));
        // While debugging (and after, until closed), the Debug panel takes the terminal's place.
        let debug_panel = (!self.focus_mode).then(|| self.render_debug_panel(cx)).flatten();
        let terminal_panel = match debug_panel {
            Some(panel) => Some(panel),
            None => {
                // As dragged, or maximized: all the room but a little of the code's.
                // (The bars above and below grow with the interface.)
                let room = f32::from(window.viewport_size().height) - ui::zoomed(170., cx);
                let full =
                    if self.terminal_panel.maximized { room } else { self.terminal_panel.height.min(room) }.max(80.);
                (!self.focus_mode).then(|| self.render_terminal_panel(full * terminal_shown, full, cx)).flatten()
            }
        };
        // One editor, or two side by side, each side making its tab current when clicked into.
        let pane = |this: &Self, side: usize, cx: &mut Context<Self>| -> AnyElement {
            // Another file shown: it comes in with a quick fade, not a cut (with Smooth motion).
            let shown_id = this.shown_editor(side).map_or(0, |e| e.entity_id().as_u64());
            let motion = cx.global::<Settings>().smooth_motion;
            let content = match this.shown_editor(side) {
                Some(editor) => editor.clone().into_any_element(),
                None => this.render_empty(cx),
            };
            let content = div().size_full().child(content).with_animation(
                SharedString::from(format!("pane-{side}-{shown_id}")),
                gpui::Animation::new(Duration::from_millis(140)).with_easing(gpui::ease_out_quint()),
                move |pane, t| if motion { pane.opacity(0.55 + 0.45 * t) } else { pane },
            );
            let preview_chips =
                this.shown_editor(side).cloned().and_then(|editor| this.render_preview_chips(editor, chrome, cx));
            let theme = cx.global::<Theme>().clone();
            div()
                .id(("pane", side))
                .relative()
                .min_w_0()
                .h_full()
                .capture_any_mouse_down(
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| this.focus_side(side, window, cx)),
                )
                .child(content)
                .children(preview_chips)
                // A tab dropped on a side moves there.
                .drag_over::<DraggedTab>(move |style, _, _, _| style.bg(theme.accent_soft.opacity(0.5)))
                .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                    this.drop_tab(&dragged.editor, None, side, window, cx)
                }))
                .into_any_element()
        };
        let theme_now = cx.global::<Theme>().clone();
        let body = if self.focus_mode {
            // Only the side being worked in, its text in a column down the middle.
            let side = self.focused_side();
            let font_size = cx.global::<Settings>().font_size;
            let column = font_size * 0.62 * FOCUS_COLUMNS + 90.;
            div()
                .size_full()
                .flex()
                .justify_center()
                .child(div().h_full().w_full().max_w(gpui::px(column)).pt(px(24.)).child(pane(self, side, cx)))
        } else if let Some(tabs_below) = tabs_below {
            // One above the other: the lower side's tabs in a row over it.
            let top = div().h(relative(self.split_ratio)).w_full().flex_none().child(pane(self, 0, cx));
            let tab_row = div()
                .h(px(34.))
                .flex_none()
                .flex()
                .items_center()
                .px(px(8.))
                .bg(theme_now.surface)
                .border_b_1()
                .border_color(theme_now.hairline)
                .child(tabs_below);
            let bottom = div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .child(tab_row)
                .child(div().flex_1().min_h_0().child(pane(self, 1, cx)));
            let divider = div()
                .id("divider")
                .h(px(7.))
                .my(px(-3.))
                .w_full()
                .flex_none()
                .flex()
                .flex_col()
                .justify_center()
                .cursor_row_resize()
                .group("divider")
                .on_drag(DraggedDivider, |_, _, _, cx| cx.new(|_| gpui::EmptyView))
                .child(
                    div()
                        .h(px(1.))
                        .w_full()
                        .bg(theme_now.hairline)
                        .group_hover("divider", |s| s.bg(theme_now.line_strong)),
                );
            div()
                .size_full()
                .flex()
                .flex_col()
                .on_drag_move::<DraggedDivider>(cx.listener(|this, event: &DragMoveEvent<DraggedDivider>, _, cx| {
                    let y = f32::from(event.event.position.y - event.bounds.top());
                    this.split_ratio = (y / f32::from(event.bounds.size.height)).clamp(0.2, 0.8);
                    this.schedule_session_save(cx);
                    cx.notify();
                }))
                .child(top)
                .child(divider)
                .child(bottom)
        } else if split {
            let left = div().w(relative(self.split_ratio)).h_full().flex_none().child(pane(self, 0, cx));
            let right = div().flex_1().min_w_0().h_full().child(pane(self, 1, cx));
            // The line between the sides: drag it to resize them.
            let divider = div()
                .id("divider")
                .w(px(7.))
                .mx(px(-3.))
                .h_full()
                .flex_none()
                .flex()
                .justify_center()
                .cursor_col_resize()
                .group("divider")
                .on_drag(DraggedDivider, |_, _, _, cx| cx.new(|_| gpui::EmptyView))
                .child(
                    div()
                        .w(px(1.))
                        .h_full()
                        .bg(theme_now.hairline)
                        .group_hover("divider", |s| s.bg(theme_now.line_strong)),
                );
            div()
                .size_full()
                .flex()
                .on_drag_move::<DraggedDivider>(cx.listener(|this, event: &DragMoveEvent<DraggedDivider>, _, cx| {
                    let x = f32::from(event.event.position.x - event.bounds.left());
                    this.split_ratio = (x / f32::from(event.bounds.size.width)).clamp(0.2, 0.8);
                    this.schedule_session_save(cx);
                    cx.notify();
                }))
                .child(left)
                .child(divider)
                .child(right)
        } else {
            // While a tab is dragged, the right half offers to open it there, and the bottom
            // below: each shows itself with the tab over it (files dragged from the tree, or
            // the Finder, pass through unseen).
            let dragging_tab = cx.has_active_drag() && self.tabs.len() > 1;
            div().relative().size_full().child(div().size_full().child(pane(self, 0, cx))).when(dragging_tab, |body| {
                body.child(
                    div()
                        .id("drop-below")
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .h(relative(0.35))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(ui::T_MD))
                        .text_color(gpui::transparent_black())
                        .border_t_1()
                        .border_color(gpui::transparent_black())
                        .drag_over::<DraggedTab>({
                            let (tint, text, line) = (theme_now.accent_soft, theme_now.muted, theme_now.hairline);
                            move |style, _, _, _| style.bg(tint).text_color(text).border_color(line)
                        })
                        .child(crate::i18n::t("Open below"))
                        .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                            this.stacked = true;
                            this.drop_tab(&dragged.editor, None, 1, window, cx)
                        })),
                )
                .child(
                    div()
                        .id("drop-right")
                        .absolute()
                        .top_0()
                        .right_0()
                        .w(relative(0.5))
                        .h(relative(0.65))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(ui::T_MD))
                        .text_color(gpui::transparent_black())
                        .border_l_1()
                        .border_color(gpui::transparent_black())
                        .drag_over::<DraggedTab>({
                            let (tint, text, line) = (theme_now.accent_soft, theme_now.muted, theme_now.hairline);
                            move |style, _, _, _| style.bg(tint).text_color(text).border_color(line)
                        })
                        .child(crate::i18n::t("Open on the right"))
                        .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                            this.stacked = false;
                            this.drop_tab(&dragged.editor, None, 1, window, cx)
                        })),
                )
            })
        };
        // A commit looked at takes the code's place.
        let body = match (&self.git_page, &self.github_page) {
            (Some((page, _)), _) => div().size_full().child(page.clone()),
            (_, Some((page, _))) => div().size_full().child(page.clone()),
            _ => body,
        };
        // One floating layer at a time: the palette, an AI answer, or the key prompt.
        // The welcome covers the whole window; the rest float over the work.
        let welcome = self.welcome.as_ref().map(|(w, _)| w.clone());
        let tab_menu = self.render_tab_menu(cx);
        let text_menu = self.render_text_menu(cx);
        let tab_switcher = self.render_tab_switcher(cx);
        let overlay: Option<AnyElement> = if let Some((prompt, ..)) = &self.ssh_prompt {
            // (What ssh asks waits on nothing else: a connection hangs on it.)
            Some(prompt.clone().into_any_element())
        } else if let Some((prompt, _)) = &self.trash_prompt {
            Some(prompt.clone().into_any_element())
        } else if let Some((palette, _)) = &self.palette {
            Some(palette.clone().into_any_element())
        } else if let Some((panel, _)) = &self.settings_panel {
            Some(panel.clone().into_any_element())
        } else {
            self.key_prompt.as_ref().map(|(prompt, _)| prompt.clone().into_any_element())
        };
        let ai_provider = cx.global::<Settings>().ai.active();
        let ai_dot = ai_provider != ProviderId::Off && (crate::ai::working() || crate::ai::failed_lately());
        let update = crate::updates::state();
        if ai_dot && self.ai_dot_watch.is_none() {
            self.ai_dot_watch = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                this.update(cx, |this, cx| {
                    this.ai_dot_watch = None;
                    // (A model that didn't answer, and the one that did instead.)
                    if let Some(note) = crate::ai::take_model_note() {
                        this.show_notice(note, cx);
                    }
                    cx.notify();
                })
                .ok();
            }));
        }
        // How the file is written, when it's not the usual: its indentation, Windows line endings.
        let default_indent = cx
            .global::<Settings>()
            .indent_for(self.active_editor().map_or("Plain Text", |e| e.read(cx).language_name()));
        let encoding =
            self.active_editor().map(|e| e.read(cx).encoding).filter(|e| *e != crate::encoding::Encoding::Utf8);
        let (indent_label, crlf) = match self.active_editor().map(|e| e.read(cx).style.clone()) {
            Some(style) => (
                (style.indent != default_indent).then(|| style.indent.label()),
                style.line_ending == crate::file_style::LineEnding::Crlf,
            ),
            None => (None, false),
        };
        let joining = self.render_joining(cx);
        let theme = cx.global::<Theme>();

        // Off the Mac (Windows; Linux drawing its own frame): the window's buttons at the
        // right, beside the bar rather than in it, where pressing moves the window.
        let controls = self.window_controls(window, cx);
        let titlebar = div()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            // (The window's own buttons: the system's size, not the interface's.)
            .pl(gpui::px(TITLEBAR_INSET))
            .pr(px(12.))
            .window_control_area(WindowControlArea::Drag)
            .map(|bar| self.moves_window(bar, cx))
            // No menu bar off the Mac: its place, every command, behind one button.
            .when(!cfg!(target_os = "macos"), |bar| {
                bar.child(
                    ui::icon_button_for(
                        "app-menu",
                        "icons/menu.svg",
                        "All commands",
                        Some(Box::new(ShowAllCommands)),
                        theme,
                    )
                    .mr(px(6.))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_mouse_up(MouseButton::Right, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(|_: &ClickEvent, window, cx| window.dispatch_action(Box::new(ShowAllCommands), cx)),
                )
            })
            .map(|bar| match tabs_right {
                // Each side's tabs over it: the left ones end where the right side begins.
                Some(right) => {
                    let main = f32::from(window.viewport_size().width) - sidebar_width;
                    // (Less the commands button, off the Mac: the right tabs start at the split.)
                    let button = if cfg!(target_os = "macos") { 0. } else { 26. };
                    let left_width = (sidebar_width + main * self.split_ratio - TITLEBAR_INSET - button).max(80.);
                    bar.child(div().flex_none().w(gpui::px(left_width)).pr(px(8.)).child(tabs_left))
                        .child(div().flex_1().min_w_0().pl(px(8.)).child(right))
                }
                None => bar.child(tabs_left),
            });
        let titlebar = div()
            .h(px(40.))
            .flex_none()
            .flex()
            .map(crate::window_frame::frame_bar)
            .border_b_1()
            .border_color(theme.hairline)
            .bg(theme.surface)
            .opacity(opacity)
            .child(titlebar)
            .children(controls);

        let sidebar_panel = div()
            .flex_none()
            .w(gpui::px(sidebar_width))
            .h_full()
            .overflow_hidden()
            .bg(theme.surface)
            .when(sidebar_width > 0.5, |panel| panel.border_r_1().border_color(theme.hairline))
            .opacity(opacity)
            .relative()
            .child(div().w(gpui::px(full_width)).h_full().flex().flex_col().child(switch).child(sidebar_content))
            // Its right edge: drag it to make it wider or narrower; a double-click, back.
            .when(sidebar_width > 0.5 && !sliding, |panel| {
                panel.child(
                    div()
                        .id("sidebar-edge")
                        .absolute()
                        .top_0()
                        .right_0()
                        .w(gpui::px(5.))
                        .h_full()
                        .cursor_col_resize()
                        .on_drag(DraggedSidebarEdge, |_, _, _, cx| cx.new(|_| gpui::EmptyView))
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            if event.click_count() == 2 {
                                this.sidebar_base = SIDEBAR_WIDTH;
                                this.schedule_session_save(cx);
                                cx.notify();
                            }
                        })),
                )
            });

        let mut items = status_items.into_iter().map(|item| spaced(&item));
        // (Text, with lines to go to: not a picture, not a preview.)
        let can_go_to_line =
            self.active_editor().map(|e| e.read(cx)).is_some_and(|e| e.preview.is_none() && !e.reading);
        let status =
            div()
                .h(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(16.))
                .px(px(16.))
                .border_t_1()
                .border_color(theme.hairline)
                .bg(theme.surface)
                .text_size(px(ui::T_SM))
                .text_color(theme.muted)
                .opacity(opacity)
                .children(self.repo.branch.clone().map(|branch| {
                    // The branch (a click switches it), and how many files changed (a click lists them).
                    // (With the sidebar out, its Git tab says how many already: said once.)
                    // (With conflicts the tab counts only those: the total stays here.)
                    let conflicts = self.repo.status.iter().any(|(_, s)| *s == git::FileStatus::Conflicted);
                    let changed = if self.sidebar.on && !conflicts { 0 } else { self.repo.status.len() };
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .id("branch")
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme.foreground))
                                .tooltip(ui::tip("Switch branch", Some(Box::new(SwitchBranch))))
                                .child(svg().path("icons/branch.svg").size(px(13.)).text_color(theme.muted))
                                .child(branch)
                                .active(|s| s.opacity(0.7))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.switch_branch(&SwitchBranch, window, cx)
                                })),
                        )
                        // Commits to push and to pull, when there are: a click does it.
                        .children(self.repo.sync.filter(|&(ahead, _)| ahead > 0).map(|(ahead, _)| {
                            div()
                                .id("to-push")
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme.foreground))
                                .tooltip(ui::tip(
                                    if ahead == 1 {
                                        "1 commit to push".to_string()
                                    } else {
                                        crate::i18n::t_with("{ahead} commits to push", &[("ahead", &ahead.to_string())])
                                    },
                                    Some(Box::new(PushBranch)),
                                ))
                                .child(format!("↑{ahead}"))
                                .active(|s| s.opacity(0.7))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.push_branch(&PushBranch, window, cx)
                                }))
                        }))
                        .children(self.repo.sync.filter(|&(_, behind)| behind > 0).map(|(_, behind)| {
                            div()
                                .id("to-pull")
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme.foreground))
                                .tooltip(ui::tip(
                                    if behind == 1 {
                                        "1 commit to pull".to_string()
                                    } else {
                                        crate::i18n::t_with(
                                            "{behind} commits to pull",
                                            &[("behind", &behind.to_string())],
                                        )
                                    },
                                    Some(Box::new(PullBranch)),
                                ))
                                .child(format!("↓{behind}"))
                                .active(|s| s.opacity(0.7))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.pull_branch(&PullBranch, window, cx)
                                }))
                        }))
                        .when(changed > 0, |d| {
                            d.child(
                                div()
                                    .id("changes")
                                    .cursor_pointer()
                                    .text_color(theme.git_modified)
                                    .hover(|s| s.text_color(theme.foreground))
                                    .tooltip(ui::tip("Show changes", Some(Box::new(ReviewChanges))))
                                    .child(format!("· {changed}"))
                                    .active(|s| s.opacity(0.7))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.review_changes(&ReviewChanges, window, cx)
                                    })),
                            )
                        })
                }))
                // The file (a click shows it in the files), then where the caret is in it (a
                // click on a name goes there).
                .child({
                    let file_path = self.active_path(cx);
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .children(items.next().map(|place| {
                            div()
                                .id("status-place")
                                .debug_selector(|| "status-place".into())
                                // The file first: it keeps its room (it's cut short already).
                                .flex_none()
                                .truncate()
                                .when(file_path.is_some(), |d| {
                                    d.cursor_pointer().hover(|s| s.text_color(theme.foreground))
                                })
                                .child(place)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    if let Some(path) = &file_path {
                                        this.show_files(&ShowFiles, window, cx);
                                        this.tree.update(cx, |tree, cx| tree.show_path(path, cx));
                                    }
                                }))
                        }))
                        .children(trail.iter().enumerate().map(|(i, (name, row))| {
                            let row = *row;
                            // Names give way when there's no room (the deepest last to).
                            div()
                                .flex_shrink()
                                .min_w_0()
                                .flex()
                                .child(div().flex_none().px(px(5.)).text_color(theme.faint).child("›"))
                                .child(
                                    div()
                                        .id(("status-trail", i))
                                        .min_w_0()
                                        .truncate()
                                        .debug_selector(move || format!("status-trail {i}"))
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(theme.foreground))
                                        .child(name.clone())
                                        .active(|s| s.opacity(0.7))
                                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                            this.go_to_outline_row(row, window, cx)
                                        })),
                                )
                        }))
                })
                .children(lsp_status)
                .children(indent_label.map(|label| {
                    div()
                        .id("status-indent")
                        .flex_none()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme.foreground))
                        .child(crate::i18n::t(label))
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.show_commands_for("indent with", window, cx)
                        }))
                }))
                // Not UTF-8: which encoding it's kept in; a click offers UTF-8.
                .children(encoding.map(|encoding| {
                    div()
                        .id("status-encoding")
                        .flex_none()
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme.foreground))
                        .child(encoding.label())
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.show_commands_for("encoding", window, cx)
                        }))
                }))
                .when(crlf, |bar| {
                    bar.child(
                        div()
                            .id("status-crlf")
                            .flex_none()
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme.foreground))
                            .child("CRLF")
                            .active(|s| s.opacity(0.7))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.show_commands_for("line endings", window, cx)
                            })),
                    )
                })
                // The terminal hidden while something runs in it: what, and a click shows it.
                .children(self.terminal_busy(cx).map(|(ix, name)| {
                    div()
                        .id("terminal-busy")
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme.foreground))
                        .child(div().size(px(5.)).rounded_full().bg(theme.caret.opacity(0.7)))
                        .child(crate::i18n::t_with("{name} running", &[("name", &name.to_string())]))
                        .tooltip(ui::tip("Show the terminal", Some(Box::new(ToggleTerminal))))
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.terminal_panel.active = ix;
                            this.toggle_terminal(&ToggleTerminal, window, cx);
                        }))
                }))
                // (A task says what it's at in AI's bubble, not here too.)
                // AI's only mark: a dot, while it answers (or just after it failed). Its name shows
                // on hover; a click opens its settings.
                // A newer Null out: Update gets it, then Restart to Update.
                .when(update != crate::updates::State::Nothing, |bar| {
                    use crate::updates::State;
                    let (label, tip) = match &update {
                        State::Out(version) if crate::updates::how().is_some() => (
                            crate::i18n::t_with("Null {version} is out · Update", &[("version", &version.to_string())]),
                            "Download it, check it's the release and install it",
                        ),
                        State::Out(version) => (
                            crate::i18n::t_with("Null {version} is out", &[("version", &version.to_string())]),
                            "Get it at null-ide.com",
                        ),
                        State::Getting(version, percent) => (
                            crate::i18n::t_with(
                                "Getting Null {version} · {percent}%",
                                &[("version", &version.to_string()), ("percent", &percent.to_string())],
                            ),
                            "",
                        ),
                        _ => (
                            "Restart to Update".to_string(),
                            "Null quits, the new version is put in place, and it starts again",
                        ),
                    };
                    let getting = matches!(update, State::Getting(..));
                    bar.child(
                        div().id("update").flex_none().whitespace_nowrap().text_color(theme.muted).child(label).when(
                            !getting,
                            |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(theme.foreground))
                                    .tooltip(ui::tip(tip.to_string(), None))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.update_null(&UpdateNull, window, cx)
                                    }))
                            },
                        ),
                    )
                })
                // A page served for the browser: said, and a click stops it.
                .when_some(self.live_preview.as_ref().map(|live| live.port()), |bar, port| {
                    bar.child(
                        div()
                            .id("live-preview")
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .text_color(theme.muted)
                            .hover(|s| s.text_color(theme.foreground))
                            .child(div().size(px(5.)).rounded_full().bg(theme.caret.opacity(0.7)))
                            .child(crate::i18n::t("Browser preview"))
                            .tooltip(ui::tip(
                                crate::i18n::t_with(
                                    "Served at 127.0.0.1:{port}, for this computer only. Click to stop.",
                                    &[("port", &port.to_string())],
                                ),
                                None,
                            ))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.stop_live_preview(&StopLivePreview, window, cx)
                            })),
                    )
                })
                .when(ai_dot, |bar| {
                    let failed = !crate::ai::working();
                    let dot = if failed { theme.error.opacity(0.8) } else { theme.caret.opacity(0.6) };
                    let lit = if failed { theme.error } else { theme.caret };
                    bar.child(
                        div()
                            .id("ai-status")
                            .flex_none()
                            .size(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .group("ai-status")
                            .child(
                                div().size(px(6.)).rounded_full().bg(dot).group_hover("ai-status", move |s| s.bg(lit)),
                            )
                            .tooltip(ui::tip(format!("AI · {}", ai_provider.label()), None))
                            .active(|s| s.opacity(0.7))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_settings_at(Some(Section::Ai), window, cx)
                            })),
                    )
                })
                // Merge conflicts left in the file: a click goes to the next.
                .when(conflicts > 0, |bar| {
                    bar.child(
                        div()
                            .id("conflicts")
                            .flex_none()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .text_color(theme.error)
                            .child(if conflicts == 1 {
                                "1 conflict".to_string()
                            } else {
                                crate::i18n::t_with("{conflicts} conflicts", &[("conflicts", &conflicts.to_string())])
                            })
                            .active(|s| s.opacity(0.7))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                if let Some(editor) = this.active_editor().cloned() {
                                    editor.update(cx, |e, cx| e.go_to_conflict(true, cx));
                                    window.focus(&editor.focus_handle(cx));
                                }
                            })),
                    )
                })
                .when(problems != (0, 0), |bar| {
                    let (errors, warnings) = problems;
                    let plural =
                        |n: usize, word: &str| if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") };
                    bar.child(
                        div()
                            .id("problems")
                            .flex()
                            .flex_none()
                            .whitespace_nowrap()
                            .gap(px(10.))
                            .cursor_pointer()
                            .active(|s| s.opacity(0.7))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.show_problems(&ShowProblems, window, cx)
                            }))
                            .when(errors > 0, |d| d.child(div().text_color(theme.error).child(plural(errors, "error"))))
                            .when(warnings > 0, |d| {
                                d.child(div().text_color(theme.warning).child(plural(warnings, "warning")))
                            }),
                    )
                })
                // Where the caret is: a click goes to another line (as ⌃G).
                .children(items.map(|item| {
                    div()
                        .id("status-position")
                        .flex_none()
                        .whitespace_nowrap()
                        .when(can_go_to_line, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.text_color(theme.foreground))
                                .tooltip(ui::tip("Go to line", Some(Box::new(GoToLine))))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.go_to_line(&GoToLine, window, cx)
                                }))
                        })
                        .child(item)
                }))
                // The file's language: a click puts it in another.
                .children(language.map(|name| {
                    div()
                        .id("status-language")
                        .flex_none()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme.foreground))
                        .child(name)
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.show_commands_for("language: ", window, cx)
                        }))
                }));

        div()
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_modifiers_changed(cx.listener(|this, event: &gpui::ModifiersChangedEvent, window, cx| {
                if !event.modifiers.control && this.switching.is_some() {
                    this.settle_switch_to(window, cx);
                    // (The tabs' card goes now, not at the next redraw.)
                    cx.notify();
                }
            }))
            // Files dropped from the Finder open, as with Open With (a folder becomes the project).
            .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, window, cx| {
                this.open_paths(dropped.paths().to_vec(), window, cx)
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .font_family(cx.global::<Fonts>().ui.clone())
            .relative()
            .on_action(cx.listener(Self::toggle_palette))
            .on_action(cx.listener(Self::open_settings_file))
            .on_action(cx.listener(Self::open_project_settings))
            .on_action(cx.listener(Self::show_commands))
            .on_action(cx.listener(Self::toggle_ai))
            .on_action(cx.listener(Self::show_problems))
            .on_action(cx.listener(Self::replace_in_project))
            .on_action(cx.listener(Self::new_ai_task))
            .on_action(cx.listener(Self::review_changes))
            .on_action(cx.listener(Self::commit_all))
            .on_action(cx.listener(Self::push_branch))
            .on_action(cx.listener(Self::pull_branch))
            .on_action(cx.listener(Self::file_history))
            .on_action(cx.listener(|this, _: &CompareWithSaved, window, cx| this.compare_with_saved(window, cx)))
            .on_action(cx.listener(|this, _: &CopyLineLink, _, cx| this.copy_line_link(cx)))
            .on_action(cx.listener(|this, _: &OpenLineOnWeb, _, cx| this.line_link(true, cx)))
            .on_action(cx.listener(Self::fetch_branch))
            .on_action(cx.listener(|this, _: &CopyAsCodeBlock, _, cx| this.copy_as_code_block(cx)))
            .on_action(cx.listener(|this, _: &CopyAsRichText, _, cx| this.copy_as_rich_text(cx)))
            .on_action(cx.listener(|this, _: &OrganizeImports, _, cx| this.organize_imports(cx)))
            .on_action(cx.listener(|this, _: &RevertToSaved, _, cx| this.revert_to_saved(cx)))
            .on_action(
                cx.listener(|this, _: &CopyFilePath, _, cx| this.copy_path(this.active_path(cx).as_deref(), false, cx)),
            )
            .on_action(cx.listener(|this, _: &CopyRelativeFilePath, _, cx| {
                this.copy_path(this.active_path(cx).as_deref(), true, cx)
            }))
            .on_action(cx.listener(|this, _: &RenameFile, window, cx| this.open_file_in_tree(true, window, cx)))
            .on_action(cx.listener(|this, _: &TrashFile, window, cx| this.open_file_in_tree(false, window, cx)))
            .on_action(cx.listener(|this, _: &RevealFile, _, cx| {
                if let Some(path) = this.active_path(cx) {
                    cx.reveal_path(&path);
                }
            }))
            .on_action(
                cx.listener(|this, _: &CompareWithClipboard, window, cx| this.compare_with_clipboard(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CompareWithFile, window, cx| this.pick_file_to_compare(window, cx)))
            .on_action(cx.listener(Self::switch_branch))
            .on_action(cx.listener(Self::go_back))
            .on_action(cx.listener(Self::go_to_last_edit))
            .on_action(cx.listener(Self::go_forward))
            // The mouse's back and forward buttons.
            .on_mouse_down(
                MouseButton::Navigate(gpui::NavigationDirection::Back),
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.navigate(true, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(gpui::NavigationDirection::Forward),
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.navigate(false, window, cx)),
            )
            .on_action(cx.listener(Self::revert_all_changes))
            .on_action(cx.listener(Self::undo_last_commit))
            .on_action(cx.listener(Self::set_changes_aside))
            .on_action(cx.listener(Self::find_todos))
            .on_action(cx.listener(Self::show_bookmarks))
            .on_action(cx.listener(Self::edit_snippets))
            .on_action(cx.listener(Self::run_selection_in_terminal))
            .on_action(cx.listener(Self::paste_from_history))
            .on_action(cx.listener(Self::export_html))
            .on_action(cx.listener(|this, _: &OpenInBrowser, _, cx| {
                // Saved first: the browser reads the file.
                if let Some(editor) = this.active_editor().cloned()
                    && let Some(path) = editor.read(cx).path().map(Path::to_path_buf)
                    && crate::file_tree::opens_in_browser(&path)
                {
                    Self::save_if_named(&editor, cx);
                    crate::file_tree::open_in_browser(&path, cx);
                }
            }))
            .on_action(cx.listener(Self::bring_back_changes))
            .on_action(cx.listener(|this, _: &ShowWelcome, window, cx| this.show_welcome(window, cx)))
            .on_action(cx.listener(Self::install_shell_command))
            .on_action(cx.listener(Self::uninstall))
            .on_action(cx.listener(Self::review_ai_task))
            .on_action(cx.listener(Self::stop_ai_task))
            .on_action(cx.listener(Self::keep_all_task_changes))
            .on_action(cx.listener(Self::undo_all_task_changes))
            .on_action(cx.listener(|this, _: &MoveTabRight, window, cx| this.move_tab_to(1, Some(false), window, cx)))
            .on_action(cx.listener(|this, _: &MoveTabDown, window, cx| this.move_tab_to(1, Some(true), window, cx)))
            .on_action(cx.listener(|this, _: &MoveTabUp, window, cx| this.move_tab_to(0, None, window, cx)))
            .on_action(cx.listener(|this, _: &TogglePinTab, _, cx| {
                if let Some(tab) = this.active.and_then(|a| this.tabs.get(a)) {
                    let (editor, pinned) = (tab.editor.clone(), tab.pinned);
                    this.set_pinned(&editor, !pinned, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &MoveTabLeft, window, cx| this.move_tab_to(0, None, window, cx)))
            .on_action(cx.listener(|this, _: &OpenOnOtherSide, window, cx| this.open_on_other_side(window, cx)))
            .on_action(cx.listener(Self::go_to_symbol))
            .on_action(cx.listener(Self::go_to_symbol_in_project))
            .on_action(cx.listener(|this, _: &ToggleFormatOnSave, _, cx| {
                let language = this.active_language(cx);
                settings::update(cx, |s| s.flip(settings::PerLanguage::FormatOnSave, language))
            }))
            .on_action(cx.listener(|this, _: &ToggleOrganizeImportsOnSave, _, cx| {
                let language = this.active_language(cx);
                settings::update(cx, |s| s.flip(settings::PerLanguage::OrganizeImportsOnSave, language))
            }))
            .on_action(cx.listener(|this, _: &AutoSaveOff, _, cx| {
                this.auto_saves.clear();
                settings::update(cx, |s| s.auto_save = AutoSave::Off)
            }))
            .on_action(
                cx.listener(|_, _: &ToggleLineBlame, _, cx| settings::update(cx, |s| s.line_blame = !s.line_blame)),
            )
            .on_action(
                cx.listener(|_, _: &ToggleSpellCheck, _, cx| settings::update(cx, |s| s.spell_check = !s.spell_check)),
            )
            .on_action(
                cx.listener(|_, _: &ToggleInlayHints, _, cx| settings::update(cx, |s| s.inlay_hints = !s.inlay_hints)),
            )
            .on_action(cx.listener(|_, _: &ToggleCodeLens, _, cx| settings::update(cx, |s| s.code_lens = !s.code_lens)))
            .on_action(cx.listener(|_, _: &ToggleBracketColours, _, cx| {
                settings::update(cx, |s| s.bracket_colours = !s.bracket_colours)
            }))
            .on_action(cx.listener(|_, _: &ToggleProblemsAtLineEnds, _, cx| {
                settings::update(cx, |s| s.problems_at_line_ends = !s.problems_at_line_ends)
            }))
            .on_action(cx.listener(Self::toggle_focus_mode))
            .on_action(cx.listener(Self::run_task))
            .on_action(cx.listener(|this, _: &RunTestAtCursor, window, cx| this.run_test(true, window, cx)))
            .on_action(cx.listener(Self::debug_test))
            .on_action(cx.listener(Self::import_vs_code_settings))
            .on_action(cx.listener(Self::show_changes))
            .on_action(cx.listener(Self::leave_search))
            .on_action(cx.listener(|this, _: &DebugAgain, window, cx| match this.debug_panel.test.clone() {
                Some(test) => this.debug_rust_test(test, cx),
                None => this.start_debugging(&StartDebugging, window, cx),
            }))
            .on_action(cx.listener(Self::open_preview_to_the_side))
            .on_action(cx.listener(Self::preview_in_browser))
            .on_action(cx.listener(Self::stop_live_preview))
            .on_action(cx.listener(|this, _: &RunTestsInFile, window, cx| this.run_test(false, window, cx)))
            .on_action(cx.listener(Self::open_recent))
            .on_action(cx.listener(Self::new_window))
            .on_action(cx.listener(Self::start_debugging))
            .on_action(cx.listener(Self::show_server_log))
            .on_action(cx.listener(|this, _: &InstallLanguageServer, _, cx| this.install_language_server(cx)))
            .on_action(cx.listener(|this, _: &ToggleStopOnErrors, _, cx| {
                // Where the program fails (a Rust panic, a thrown exception): stopped at.
                let on = !this.debugger.read(cx).stop_on_errors;
                this.debugger.update(cx, |d, cx| d.set_stop_on_errors(on, cx));
                let notice =
                    if on { "Debugging stops where the program fails" } else { "Debugging no longer stops on errors" };
                this.show_notice(notice.into(), cx);
            }))
            .on_action(cx.listener(|this, _: &StopDebugging, _, cx| {
                this.debugger.update(cx, |d, cx| d.stop(cx));
            }))
            .on_action(cx.listener(|this, _: &PauseDebugging, _, cx| this.debugger.update(cx, |d, _| d.pause())))
            .on_action(cx.listener(|this, _: &StepOver, _, cx| this.debugger.update(cx, |d, cx| d.resume("next", cx))))
            .on_action(
                cx.listener(|this, _: &StepInto, _, cx| this.debugger.update(cx, |d, cx| d.resume("stepIn", cx))),
            )
            .on_action(
                cx.listener(|this, _: &StepOut, _, cx| this.debugger.update(cx, |d, cx| d.resume("stepOut", cx))),
            )
            .on_action(cx.listener(|this, _: &AddWatch, _, cx| {
                let expression = this.debug_panel.watch.read(cx).text().to_string();
                this.debugger.update(cx, |d, cx| d.add_watch(&expression, cx));
                this.debug_panel.watch.update(cx, |input, cx| input.set_text("", cx));
            }))
            .on_action(cx.listener(|this, _: &EvaluateInDebugger, _, cx| {
                let expression = this.debug_panel.console.read(cx).text().to_string();
                this.debugger.update(cx, |d, cx| d.evaluate(&expression, cx));
                this.debug_panel.console.update(cx, |input, cx| input.set_text("", cx));
            }))
            .on_action(cx.listener(Self::new_terminal))
            .on_action(cx.listener(Self::next_terminal))
            .on_action(cx.listener(Self::split_terminal))
            .on_action(cx.listener(Self::rename_terminal))
            .on_action(cx.listener(Self::confirm_terminal_name))
            .on_action(cx.listener(Self::cancel_terminal_name))
            .on_action(cx.listener(Self::confirm_file_name))
            .on_action(cx.listener(Self::cancel_file_name))
            .on_action(cx.listener(|this, _: &DuplicateFile, window, cx| {
                if let Some(editor) = this.active_editor().cloned() {
                    this.duplicate_tab(&editor, window, cx);
                }
            }))
            .on_action(cx.listener(Self::next_problem))
            .on_action(
                cx.listener(|_, _: &ToggleSymbolMarks, _, cx| {
                    settings::update(cx, |s| s.symbol_marks = !s.symbol_marks)
                }),
            )
            .on_action(
                cx.listener(|_, _: &ToggleAutoClose, _, cx| settings::update(cx, |s| s.auto_close = !s.auto_close)),
            )
            .on_action(cx.listener(|_, _: &ToggleStickyScroll, _, cx| {
                settings::update(cx, |s| s.sticky_scroll = !s.sticky_scroll)
            }))
            .on_action(cx.listener(|_, _: &ToggleIndentGuides, _, cx| {
                settings::update(cx, |s| s.indent_guides = !s.indent_guides)
            }))
            .on_action(
                cx.listener(|_, _: &ToggleLineGuide, _, cx| settings::update(cx, |s| s.line_guide = !s.line_guide)),
            )
            .on_action(cx.listener(Self::previous_problem))
            .on_action(cx.listener(|_, _: &AutoSaveAfterPause, _, cx| {
                settings::update(cx, |s| s.auto_save = AutoSave::AfterPause)
            }))
            .on_action(cx.listener(|_, _: &AutoSaveWhenLeaving, _, cx| {
                settings::update(cx, |s| s.auto_save = AutoSave::WhenLeaving)
            }))
            .on_action(cx.listener(Self::ask_ai))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::close_tab))
            .on_action(cx.listener(Self::next_tab))
            .on_action(cx.listener(Self::go_to_tab))
            .on_action(cx.listener(Self::toggle_maximize_terminal))
            .on_action(cx.listener(Self::about))
            .on_action(cx.listener(Self::recent_notices))
            .on_action(cx.listener(Self::join_sides))
            .on_action(cx.listener(Self::previous_tab))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_fade_while_typing))
            .on_action(cx.listener(Self::toggle_smooth_motion))
            .on_action(cx.listener(Self::toggle_word_wrap))
            .on_action(cx.listener(Self::toggle_autocomplete))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::go_to_line))
            .on_action(cx.listener(Self::new_untitled))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::save_active))
            .on_action(cx.listener(Self::save_all))
            .on_action(cx.listener(Self::save_without_formatting))
            .on_action(cx.listener(Self::reopen_closed_tab))
            .on_action(cx.listener(Self::close_all_tabs))
            .on_action(cx.listener(Self::close_other_tabs))
            .on_action(cx.listener(Self::close_saved_tabs))
            .on_action(cx.listener(Self::use_nvidia))
            .on_action(cx.listener(Self::use_ollama))
            .on_action(cx.listener(Self::use_openai_compatible))
            .on_action(cx.listener(Self::use_claude_api))
            .on_action(cx.listener(Self::use_claude_code))
            .on_action(cx.listener(Self::use_codex))
            .on_action(cx.listener(Self::use_mistral))
            .on_action(cx.listener(Self::use_groq))
            .on_action(cx.listener(Self::use_gemini))
            .on_action(cx.listener(Self::use_open_router))
            .on_action(cx.listener(Self::turn_off_ai))
            .on_action(cx.listener(Self::turn_on_ai))
            .on_action(cx.listener(Self::open_folder))
            .on_action(cx.listener(Self::add_folder_to_window))
            .on_action(cx.listener(Self::close_folder))
            .on_action(cx.listener(Self::show_all_commands))
            .on_action(cx.listener(Self::focus_code))
            .on_action(cx.listener(Self::move_tab_earlier))
            .on_action(cx.listener(Self::move_tab_later))
            .on_action(cx.listener(Self::show_open_tabs))
            .on_action(cx.listener(Self::show_tab_menu))
            .on_action(cx.listener(Self::use_antigravity))
            .on_action(cx.listener(Self::toggle_ai_drawer))
            .on_action(cx.listener(|this, _: &RunAllTests, window, cx| this.run_tests_by_keys(false, window, cx)))
            .on_action(cx.listener(|this, _: &RunFailedTests, window, cx| this.run_tests_by_keys(true, window, cx)))
            .on_action(cx.listener(|this, _: &StopJoining, window, cx| {
                if this.repo.joining.is_some() {
                    this.stop_joining(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &FinishJoining, window, cx| {
                if this.repo.joining.is_some() {
                    this.finish_joining(window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &FocusDebugPanel, window, cx| {
                window.focus(&this.debug_panel.focus);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseDebugPanel, window, cx| {
                this.debugger.update(cx, |d, cx| d.stop(cx));
                this.debug_panel.open = false;
                this.focus_main(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DraftCommitMessage, window, cx| {
                this.show_git(window, cx);
                this.git_view.update(cx, |view, cx| view.draft(cx));
            }))
            .on_action(cx.listener(|this, _: &ReviewBeforeCommit, window, cx| {
                this.show_git(window, cx);
                this.git_view.update(cx, |view, cx| view.review(cx));
            }))
            .on_action(cx.listener(Self::focus_other_side))
            .on_action(cx.listener(Self::previous_terminal))
            .on_action(cx.listener(Self::close_terminal))
            .on_action(cx.listener(Self::show_features))
            .on_action(cx.listener(|this, _: &ShowExtensions, window, cx| {
                this.open_settings_at(Some(Section::Extensions), window, cx)
            }))
            .on_action(cx.listener(Self::set_api_key))
            .on_action(cx.listener(Self::set_suggestions_key))
            .on_action(cx.listener(Self::show_ai_usage))
            .on_action(cx.listener(Self::show_notes))
            .on_action(cx.listener(Self::explain_test_failure))
            .on_action(cx.listener(Self::explain_terminal_error))
            .on_action(cx.listener(Self::trust_folder))
            .on_action(cx.listener(Self::stop_trusting_folder))
            .on_action(cx.listener(Self::check_for_updates))
            .on_action(
                cx.listener(|this, _: &crate::file_tree::NewFile, window, cx| this.new_in_project(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::file_tree::NewFolder, window, cx| this.new_in_project(true, window, cx)),
            )
            .on_action(cx.listener(Self::whats_new))
            .on_action(cx.listener(Self::copy_problem_report))
            .on_action(cx.listener(Self::update_null))
            .on_action(cx.listener(Self::open_wsl_folder))
            .on_action(cx.listener(Self::open_ssh_folder))
            .on_action(cx.listener(Self::increase_font_size))
            .on_action(cx.listener(Self::decrease_font_size))
            .on_action(cx.listener(Self::reset_font_size))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_by(1., cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_by(-1., cx)))
            .on_action(cx.listener(|this, _: &ResetZoom, _, cx| this.zoom_by(0., cx)))
            .on_action(
                cx.listener(|_, _: &UseNullTheme, _, cx| settings::update(cx, |s| s.pick_theme(ThemeName::Null))),
            )
            .on_action(cx.listener(|_, _: &CompactLineSpacing, _, cx| {
                settings::update(cx, |s| s.line_spacing = crate::settings::LineSpacing::Compact)
            }))
            .on_action(cx.listener(|_, _: &NormalLineSpacing, _, cx| {
                settings::update(cx, |s| s.line_spacing = crate::settings::LineSpacing::Normal)
            }))
            .on_action(cx.listener(|_, _: &RelaxedLineSpacing, _, cx| {
                settings::update(cx, |s| s.line_spacing = crate::settings::LineSpacing::Relaxed)
            }))
            .on_action(cx.listener(|_, _: &UseAshTheme, _, cx| settings::update(cx, |s| s.pick_theme(ThemeName::Ash))))
            .on_action(
                cx.listener(|_, _: &UseMidnightTheme, _, cx| {
                    settings::update(cx, |s| s.pick_theme(ThemeName::Midnight))
                }),
            )
            .on_action(
                cx.listener(|_, _: &UseMossTheme, _, cx| settings::update(cx, |s| s.pick_theme(ThemeName::Moss))),
            )
            .on_action(
                cx.listener(|_, _: &UseContrastTheme, _, cx| {
                    settings::update(cx, |s| s.pick_theme(ThemeName::Contrast))
                }),
            )
            .on_action(
                cx.listener(|_, _: &UsePaperTheme, _, cx| settings::update(cx, |s| s.pick_theme(ThemeName::Paper))),
            )
            .on_action(
                cx.listener(|_, _: &UseDuneTheme, _, cx| settings::update(cx, |s| s.pick_theme(ThemeName::Dune))),
            )
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(|this, _: &ShowKeyboardShortcuts, window, cx| {
                this.open_settings_at(Some(Section::Keyboard), window, cx)
            }))
            .on_action(cx.listener(Self::search_project))
            .on_action(cx.listener(Self::show_files))
            .on_action(cx.listener(Self::new_own_theme))
            .on_action(cx.listener(|this, action: &UseOwnTheme, _, cx| this.use_own_theme(&action.name, cx)))
            .on_action(cx.listener(|this, _: &SwitchTab, window, cx| {
                let held = window.modifiers().control;
                this.switch_tab(false, held, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchTabBack, window, cx| {
                let held = window.modifiers().control;
                this.switch_tab(true, held, window, cx)
            }))
            .on_action(cx.listener(Self::show_outline))
            .on_action(cx.listener(Self::show_tests))
            .on_action(cx.listener(Self::quit))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            // In Focus mode, only a strip to drag the window by.
            .map(|root| {
                if self.focus_mode {
                    root.child(
                        div()
                            .h(px(40.))
                            .flex_none()
                            .flex()
                            .map(crate::window_frame::frame_bar)
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .window_control_area(WindowControlArea::Drag)
                                    .map(|bar| self.moves_window(bar, cx)),
                            )
                            .children(self.window_controls(window, cx)),
                    )
                } else {
                    root.child(titlebar)
                }
            })
            .children(joining)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .on_drag_move::<DraggedSidebarEdge>(cx.listener(
                        |this, event: &DragMoveEvent<DraggedSidebarEdge>, _, cx| {
                            let width = f32::from(event.event.position.x - event.bounds.left());
                            this.sidebar_base = (width / ui::zoomed(1., cx)).clamp(SIDEBAR_MIN, SIDEBAR_MAX);
                            this.schedule_session_save(cx);
                            cx.notify();
                        },
                    ))
                    .child(sidebar_panel)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .on_drag_move::<DraggedTerminalEdge>(cx.listener(
                                |this, event: &DragMoveEvent<DraggedTerminalEdge>, _, cx| {
                                    let height = f32::from(event.bounds.bottom() - event.event.position.y);
                                    // (As the drawing has it: some of the code always shows.)
                                    let most = f32::from(event.bounds.size.height) - 100.;
                                    this.terminal_panel.height = height.clamp(80., most.max(80.));
                                    this.terminal_panel.maximized = false;
                                    this.schedule_session_save(cx);
                                    cx.notify();
                                },
                            ))
                            .child(div().flex_1().min_h_0().child(body))
                            .children(terminal_panel),
                    ),
            )
            .when(!self.focus_mode, |root| root.child(status))
            // AI's bubble, over the bottom right corner (a pill, its card, or nothing).
            .when(ai_provider != ProviderId::Off && !self.focus_mode, |root| {
                root.child(div().absolute().right(px(16.)).bottom(px(40.)).child(self.ai_drawer.clone()))
            })
            // Linux drawing the frame: edges to resize by (the root's positioned for them).
            .relative()
            .children(crate::window_frame::resize_edges(window))
            .children(tab_menu)
            .children(text_menu)
            .children(tab_switcher)
            .when_some(overlay, |root, layer| {
                root.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .flex()
                        .justify_center()
                        .items_start()
                        .px(px(16.))
                        .pt(px(88.))
                        .bg(theme.scrim)
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                // The welcome is closed by its own button, not by clicking around it.
                                if this.welcome.is_some() {
                                    return;
                                }
                                this.key_prompt = None;
                                // (ssh's question, clicked away: not answered.)
                                if this.ssh_prompt.is_some() {
                                    return this.answer_ssh(None, window, cx);
                                }
                                // (Nor the Trash's: nothing moved.)
                                if this.trash_prompt.is_some() {
                                    return this.answer_trash(false, false, window, cx);
                                }
                                this.close_palette(window, cx);
                            }),
                        )
                        .child(layer),
                )
            })
            .children(welcome.map(|welcome| {
                div().absolute().top_0().left_0().size_full().occlude().child(welcome).into_any_element()
            }))
            .children(self.notices.shown.as_ref().map(|(message, _)| {
                let click = self.notices.click.as_ref().map(|a| a.boxed_clone());
                div().absolute().bottom(px(44.)).left_0().w_full().flex().justify_center().child(
                    div()
                        .id("notice")
                        .when_some(click, |d, action| {
                            d.cursor_pointer()
                                .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
                        })
                        .max_w(px(560.))
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(ui::R_POPOVER))
                        .bg(theme.raised)
                        .border_1()
                        .border_color(theme.hairline)
                        .shadow_lg()
                        .text_size(px(ui::T_MD))
                        .text_color(theme.foreground)
                        .child(message.clone()),
                )
            }))
    }
}
