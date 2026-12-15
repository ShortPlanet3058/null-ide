//! Debugging: starting a debugger, building first, and the debug panel.

use super::*;

/// The debug panel: open or not, the stop shown (its frame, variables, what changed), the watch and console fields, and the program and builds being debugged.
pub(super) struct DebugPanel {
    pub(super) open: bool,
    pub(super) output_scroll: gpui::ScrollHandle,
    /// While paused, the panel shows the variables and the calls; this shows the output instead.
    pub(super) show_output: bool,
    /// The paused call's variables the code shows, with values worth showing.
    pub(super) locals: Vec<crate::debugger::Variable>,
    /// The variables' values at the stop before (by name): one that's changed shows so.
    pub(super) before: std::collections::HashMap<String, String>,
    /// The variables where it stopped (the top call's), whichever call is looked at: what
    /// the next stop's are compared with.
    pub(super) top: std::collections::HashMap<String, String>,
    /// The call looked at while paused (0: where it stopped): only its variables are told
    /// changed.
    pub(super) frame: usize,
    /// Where an expression to watch is typed, under the variables while paused.
    pub(super) watch: Entity<crate::text_input::TextInput>,
    /// The Debug panel's console line (while paused).
    pub(super) console: Entity<crate::text_input::TextInput>,
    /// The program to debug, when the project doesn't say (no Cargo.toml): asked once.
    pub(super) program: Option<PathBuf>,
    /// The test debugged last (⌥⇧⌘T): what Debug Again runs, until F5 debugs the program.
    pub(super) test: Option<crate::test_at::RustTest>,
    /// Counts the builds started for debugging: only the latest one's program is run.
    pub(super) builds: u64,
    /// The Debug panel's, for its controls by keys.
    pub(super) focus: FocusHandle,
}

impl Workspace {
    /// F5: start debugging, or carry on from a stop.
    pub(super) fn start_debugging(&mut self, _: &StartDebugging, window: &mut Window, cx: &mut Context<Self>) {
        use crate::debugger::DebugState;
        match self.debugger.read(cx).state {
            DebugState::Stopped(_) => return self.debugger.update(cx, |d, cx| d.resume("continue", cx)),
            DebugState::Idle => {}
            _ => return,
        }
        self.save_named_tabs(cx);
        self.debug_panel.open = true;
        self.debug_panel.test = None;
        let root = self.active_root(cx);
        // The project's own way, in .vscode/launch.json (its first, when it has several).
        let file = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        let launches = crate::debugger::launch::read(&root, file.as_deref());
        // (One running the program over one running its tests, as F5 means.)
        if let Some(launch) = launches.into_iter().min_by_key(crate::debugger::launch::Launch::runs_tests) {
            return self.debug_launch(root, launch, cx);
        }
        if crate::project_fs::is_file(&root.join("Cargo.toml")) {
            return self.build_and_debug(root, vec!["build".into()], None, cx);
        }
        match self.debug_panel.program.clone().filter(|p| crate::project_fs::is_file(p)) {
            Some(program) => self.debug(program, cx),
            None => self.choose_program_to_debug(window, cx),
        }
    }

    /// Without a build Null knows: asks which program to run (once per project).
    fn choose_program_to_debug(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Debug".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = Self::chosen(paths.await, &this, PathFor::Program, cx) else { return };
            let Some(program) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| {
                this.debug_panel.program = Some(program.clone());
                this.debug(program, cx);
            })
            .ok();
        })
        .detach();
    }

    /// A launch.json configuration: built first by cargo (with its "cargo" args, or as a
    /// Rust project's program is, which its `preLaunchTask` would do), then its program.
    fn debug_launch(&mut self, root: PathBuf, launch: crate::debugger::launch::Launch, cx: &mut Context<Self>) {
        if let Some(cargo) = launch.cargo.clone() {
            return self.build_and_debug(root, cargo, Some(launch), cx);
        }
        // Its program cargo's (in a target folder) or not there yet: built as a Rust
        // project's is, first. One built some other way runs as it is.
        // (A server's files asked of it.)
        let is_file = |p: &Path| crate::project_fs::is_file(p);
        let cargo_s = launch.program.as_ref().is_none_or(|p| {
            !is_file(p)
                || p.strip_prefix(&root).is_ok_and(|inside| inside.components().any(|c| c.as_os_str() == "target"))
        });
        if is_file(&root.join("Cargo.toml")) && cargo_s {
            return self.build_and_debug(root, vec!["build".into()], Some(launch), cx);
        }
        let Some(program) = launch.program.clone().filter(|p| is_file(p)) else {
            let missing = launch.program.as_ref().map_or("its program".into(), |p| p.display().to_string());
            return self.debugger.update(cx, |d, cx| {
                d.set_building(None, cx);
                d.append_output(&format!("{}: {missing} isn't there (built yet?).\n", launch.name), cx);
                d.stop(cx);
            });
        };
        let run = crate::debugger::Run { program, cwd: launch.cwd, args: launch.args, env: launch.env };
        self.debug_in(run, Vec::new(), cx);
    }

    /// Starts a build for debugging: what's built after it (when Stop and Debug Again
    /// started another) won't run.
    fn next_debug_build(&mut self) -> u64 {
        self.debug_panel.builds += 1;
        self.debug_panel.builds
    }

    /// Whether build `build` is still the one the debugger waits for.
    fn awaited_build(&self, build: u64, cx: &App) -> bool {
        self.debug_panel.builds == build && self.debugger.read(cx).state == crate::debugger::DebugState::Building
    }

    /// A Rust project: `cargo <cargo_args>` (`build`), then its program under the debugger
    /// (as `launch` says to run it, if from launch.json).
    fn build_and_debug(
        &mut self,
        root: PathBuf,
        cargo_args: Vec<String>,
        launch: Option<crate::debugger::launch::Launch>,
        cx: &mut Context<Self>,
    ) {
        // launch.json's own program, else what cargo says it built (where it usually goes,
        // for a project's own `cargo build`).
        let named = launch.as_ref().and_then(|l| l.program.clone());
        let usual = if launch.is_none() { cargo_program(&root) } else { None };
        let tests = matches!(cargo_args.first().map(String::as_str), Some("test" | "bench"));
        let build = self.next_debug_build();
        let shown = format!("cargo {}\n", cargo_args.join(" "));
        self.debugger.update(cx, |d, cx| {
            d.set_building(named.clone().or(usual.clone()), cx);
            d.append_output(&shown, cx);
        });
        cx.spawn(async move |this, cx| {
            let cwd = root.clone();
            let built = cx
                .background_executor()
                .spawn(async move {
                    // (Its messages say where each program went: a target folder set
                    // elsewhere, a workspace's.)
                    let mut args: Vec<&str> = cargo_args.iter().map(String::as_str).collect();
                    args.push("--message-format=json-render-diagnostics");
                    let built = cargo_in(&cwd, &args);
                    // Rust's own formatters, so its strings and collections show their contents.
                    (built, crate::debugger::rust_formatters_for(&cwd))
                })
                .await;
            let (built, formatters) = built;
            let program = named.or_else(|| {
                let messages = String::from_utf8_lossy(&built.as_ref().ok()?.stdout).into_owned();
                if tests {
                    // `cargo test --no-run`: its one test program (a plain program is built
                    // beside it for the tests to run, but isn't what's debugged).
                    match &test_programs(&messages, false)[..] {
                        [only] => Some(printed_in(&root, only.clone())),
                        _ => None,
                    }
                } else {
                    built_program(&messages, usual.as_deref()).map(|p| printed_in(&root, p)).or(usual)
                }
            });
            this.update(cx, |this, cx| {
                if !this.awaited_build(build, cx) {
                    return;
                }
                let message = match (&built, &program) {
                    (Ok(output), _) if !output.status.success() => {
                        Some(String::from_utf8_lossy(&output.stderr).into_owned() + "\nThe build failed.\n")
                    }
                    (Err(error), _) => Some(format!("Couldn't run cargo: {error}\n")),
                    (_, None) if tests => Some("Couldn't tell which test program to debug: name one target.\n".into()),
                    (_, None) => Some("Couldn't tell which program this project builds.\n".into()),
                    (_, Some(p)) if !crate::project_fs::is_file(p) => {
                        Some(format!("{} wasn't built.\n", crate::remote::shown(p)))
                    }
                    _ => None,
                };
                match message {
                    Some(message) => this.debugger.update(cx, |d, cx| {
                        d.append_output(&message, cx);
                        d.stop(cx);
                    }),
                    None => {
                        let program = program.expect("checked above");
                        let run = match launch {
                            Some(l) => crate::debugger::Run { program, cwd: l.cwd, args: l.args, env: l.env },
                            None => crate::debugger::Run::new(program, root.clone()),
                        };
                        this.debug_in(run, formatters.into_iter().collect(), cx)
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// ⌥⇧⌘T: the Rust test at the caret, built and run alone under the debugger.
    pub(super) fn debug_test(&mut self, _: &DebugTestAtCursor, _: &mut Window, cx: &mut Context<Self>) {
        if self.debugger.read(cx).is_active() {
            let stop = ui::keys(&StopDebugging, "⇧F5", cx);
            return self.show_notice(
                crate::i18n::t_with("Already debugging: stop it first ({stop}).", &[("stop", &stop.to_string())]),
                cx,
            );
        }
        let Some(editor) = self.active_editor().cloned() else { return };
        let Some(test) = editor.update(cx, |e, _| e.rust_test_at_caret()) else {
            return self.show_notice("No Rust test at the cursor.".into(), cx);
        };
        self.debug_rust_test(test, cx);
    }

    pub(super) fn debug_rust_test(&mut self, test: crate::test_at::RustTest, cx: &mut Context<Self>) {
        if self.debugger.read(cx).is_active() {
            return;
        }
        self.debug_panel.test = Some(test.clone());
        self.save_named_tabs(cx);
        self.debug_panel.open = true;
        let build = self.next_debug_build();
        self.debugger.update(cx, |d, cx| {
            d.set_building(None, cx);
            d.append_output(&format!("cargo test --no-run {}\n", test.target.join(" ")), cx);
        });
        cx.spawn(async move |this, cx| {
            let krate = test.krate.clone();
            let id = test.id.clone();
            let target = test.target.clone();
            let found = cx
                .background_executor()
                .spawn(async move {
                    let mut args = vec!["test", "--no-run", "--message-format=json-render-diagnostics"];
                    args.extend(target.iter().map(String::as_str));
                    let built = cargo_in(&krate, &args);
                    let program = built.as_ref().ok().filter(|o| o.status.success()).and_then(|output| {
                        let messages = String::from_utf8_lossy(&output.stdout);
                        let programs: Vec<PathBuf> = test_programs(&messages, target.is_empty())
                            .into_iter()
                            .map(|p| printed_in(&krate, p))
                            .collect();
                        program_with_test(&programs, &id, &krate)
                    });
                    (built, program, crate::debugger::rust_formatters_for(&krate))
                })
                .await;
            let (built, program, formatters) = found;
            this.update(cx, |this, cx| {
                if !this.awaited_build(build, cx) {
                    return;
                }
                let message = match (&built, &program) {
                    (Ok(output), _) if !output.status.success() => {
                        Some(String::from_utf8_lossy(&output.stderr).into_owned() + "\nThe build failed.\n")
                    }
                    (Err(error), _) => Some(format!("Couldn't run cargo: {error}\n")),
                    (_, None) => Some(format!("No test program has {}.\n", test.id)),
                    _ => None,
                };
                if let Some(message) = message {
                    return this.debugger.update(cx, |d, cx| {
                        d.append_output(&message, cx);
                        d.stop(cx);
                    });
                }
                // Only it (an ignored one too: asked for by name), its output as it comes,
                // in the crate's folder (as cargo runs it).
                let args = ["--exact", "--include-ignored", "--nocapture", "--test-threads=1"];
                let args = std::iter::once(test.id.clone()).chain(args.map(String::from)).collect();
                let program = program.expect("checked above");
                let run = crate::debugger::Run { args, ..crate::debugger::Run::new(program, test.krate.clone()) };
                this.debug_in(run, formatters.into_iter().collect(), cx);
            })
            .ok();
        })
        .detach();
    }

    /// Runs `program` under the debugger, with every breakpoint set in the open files.
    pub(super) fn debug(&mut self, program: PathBuf, cx: &mut Context<Self>) {
        self.debug_with(program, Vec::new(), cx);
    }

    fn debug_with(&mut self, program: PathBuf, init_commands: Vec<String>, cx: &mut Context<Self>) {
        let root = self.active_root(cx);
        self.debug_in(crate::debugger::Run::new(program, root), init_commands, cx);
    }

    fn debug_in(&mut self, run: crate::debugger::Run, init_commands: Vec<String>, cx: &mut Context<Self>) {
        let mut breakpoints: Vec<(PathBuf, Vec<crate::editor::Breakpoint>)> = Vec::new();
        for tab in &self.tabs {
            let editor = tab.editor.read(cx);
            if let Some(path) = editor.path().filter(|_| !editor.breakpoints.is_empty())
                && !breakpoints.iter().any(|(p, _)| p == path)
            {
                breakpoints.push((path.to_path_buf(), editor.breakpoint_list()));
            }
        }
        self.debugger.update(cx, |d, cx| d.start(run, breakpoints, init_commands, cx));
    }

    pub(super) fn debugger_event(
        &mut self,
        event: &crate::debugger::DebuggerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::debugger::DebuggerEvent;
        for tab in &self.tabs {
            tab.editor.update(cx, |e, cx| {
                let had_values = !e.inline_values.is_empty();
                e.inline_values.clear();
                e.debug_locals.clear();
                if e.execution_line.take().is_some() || had_values {
                    cx.notify();
                }
            });
        }
        // What the variables were at the last stop, to show which changed since; none once
        // the run's over.
        self.debug_panel.before = match event {
            // (Going on from a stop: its values where it stopped, kept for the next. Not those
            // of another call looked at.)
            DebuggerEvent::Resumed if !self.debug_panel.top.is_empty() => std::mem::take(&mut self.debug_panel.top),
            DebuggerEvent::Resumed | DebuggerEvent::Stopped(_) => std::mem::take(&mut self.debug_panel.before),
            _ => std::collections::HashMap::new(),
        };
        // Unless the paused call's code is open, every variable with a value worth showing.
        self.debug_panel.locals = match event {
            DebuggerEvent::Stopped(stop) => crate::debugger::panel_variables(None, &stop.variables),
            _ => Vec::new(),
        };
        match event {
            DebuggerEvent::Stopped(stop) => {
                self.debug_panel.frame = stop.frame;
                if stop.frame == 0 {
                    self.debug_panel.top =
                        self.debug_panel.locals.iter().map(|v| (v.name.clone(), v.value.clone())).collect();
                }
            }
            DebuggerEvent::Ended => self.debug_panel.top.clear(),
            DebuggerEvent::Resumed => {}
        }
        if let DebuggerEvent::Stopped(stop) = event
            && let Some((path, line)) = stop.place.clone()
        {
            let mut shown = None;
            // Shown, not gone to: stepping isn't somewhere for Back to return to each time.
            self.places.navigating = true;
            self.open_file(path.clone(), window, cx);
            self.places.navigating = false;
            for tab in &self.tabs {
                if tab.editor.read(cx).path() == Some(path.as_path()) {
                    tab.editor.update(cx, |e, cx| {
                        e.execution_line = Some(line);
                        let indent = e.buffer.line_text(line).chars().take_while(|c| c.is_whitespace()).count();
                        e.set_caret_point((line, indent), cx);
                        // The lines of this call so far (from its start, at most 40 back).
                        const BACK: usize = 40;
                        let start = e.blocks_around(line).last().map_or(0, |b| b.start).max(line.saturating_sub(BACK));
                        let lines: Vec<(usize, String)> = (start..=line).map(|l| (l, e.buffer.line_text(l))).collect();
                        e.inline_values = crate::debugger::inline_values(&lines, &stop.locals);
                        e.debug_locals = stop
                            .locals
                            .iter()
                            .filter_map(|(n, v)| Some((n.clone(), crate::debugger::clean_value(v)?)))
                            .collect();
                        shown = Some(crate::debugger::panel_variables(Some(&lines), &stop.variables));
                    });
                }
            }
            if let Some(shown) = shown {
                self.debug_panel.locals = shown;
            }
        }
        cx.notify();
    }

    /// The Debug panel: where things stand, the controls, and what the program printed.
    pub(super) fn render_debug_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::debugger::DebugState;
        let debugger = self.debugger.read(cx);
        if !debugger.is_active() && !self.debug_panel.open {
            return None;
        }
        let theme = cx.global::<Theme>().clone();
        let root = self.roots.primary().to_path_buf();
        let status = match &debugger.state {
            DebugState::Idle => "Ended".to_string(),
            DebugState::Building => "Building…".to_string(),
            DebugState::Starting => "Starting…".to_string(),
            DebugState::Running => "Running".to_string(),
            DebugState::Stopped(stop) => {
                let place = stop.place.as_ref().map(|(p, l)| {
                    let file = self.roots.display(p);
                    format!(" at {file}:{}", l + 1)
                });
                let reason = match stop.reason.as_str() {
                    "breakpoint" => " (breakpoint)".to_string(),
                    "exception" => format!(" ({})", stop.description.clone().unwrap_or("exception".into())),
                    _ => String::new(),
                };
                crate::i18n::t_with(
                    "Paused{0}{reason}",
                    &[("0", &(place.unwrap_or_default()).to_string()), ("reason", &reason.to_string())],
                )
            }
        };
        let button = |id: &'static str, label: &'static str, tip: &'static str, action: Box<dyn Action>| {
            let run = action.boxed_clone();
            div()
                .id(id)
                .px(px(8.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(ui::R_KEY))
                .cursor_pointer()
                .text_color(theme.muted)
                .hover(|s| s.text_color(theme.foreground).bg(ui::hover(&theme)))
                .tooltip(ui::tip(tip, Some(action)))
                .child(crate::i18n::t(label))
                .active(|s| s.opacity(0.7))
                .on_press(&theme, move |_, window, cx| window.dispatch_action(run.boxed_clone(), cx))
        };
        let controls: Vec<gpui::Stateful<gpui::Div>> = match &debugger.state {
            DebugState::Stopped(_) => vec![
                button("dbg-continue", "Continue", "Continue", Box::new(StartDebugging)),
                button("dbg-over", "Over", "Step over", Box::new(StepOver)),
                button("dbg-into", "Into", "Step into", Box::new(StepInto)),
                button("dbg-out", "Out", "Step out", Box::new(StepOut)),
                button("dbg-stop", "Stop", "Stop debugging", Box::new(StopDebugging)),
            ],
            DebugState::Running => vec![
                button("dbg-pause", "Pause", "Pause", Box::new(PauseDebugging)),
                button("dbg-stop", "Stop", "Stop debugging", Box::new(StopDebugging)),
            ],
            DebugState::Idle => {
                let tip = if self.debug_panel.test.is_some() { "Debug the test again" } else { "Start debugging" };
                vec![button("dbg-again", "Debug Again", tip, Box::new(DebugAgain))]
            }
            _ => vec![button("dbg-stop", "Stop", "Stop debugging", Box::new(StopDebugging))],
        };
        let close = ui::icon_button("close-debug", "icons/x.svg", "Close", &theme).on_press(
            &theme,
            cx.listener(|this, _: &(), _, cx| {
                this.debugger.update(cx, |d, cx| d.stop(cx));
                this.debug_panel.open = false;
                cx.notify();
            }),
        );
        let stopped = match &debugger.state {
            DebugState::Stopped(stop) => Some(stop.clone()),
            _ => None,
        };
        let showing_output = stopped.is_none() || self.debug_panel.show_output;
        // While paused: variables and calls, or the output, a click apart.
        let view_switch = stopped.as_ref().map(|_| {
            div()
                .id("dbg-view")
                .px(px(8.))
                .h(px(22.))
                .flex()
                .items_center()
                .rounded(px(ui::R_KEY))
                .cursor_pointer()
                .text_color(theme.faint)
                .hover(|s| s.text_color(theme.foreground))
                .child(if showing_output { "Variables" } else { "Output" })
                .on_press(
                    &theme,
                    cx.listener(|this, _: &(), _, cx| {
                        this.debug_panel.show_output = !this.debug_panel.show_output;
                        cx.notify();
                    }),
                )
        });
        let header = div()
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(12.))
            .text_size(px(ui::T_SM))
            .child(div().text_color(theme.foreground).pr(px(6.)).child(crate::i18n::t("Debug")))
            .child(div().flex_1().min_w_0().truncate().text_color(theme.muted).child(status))
            .children(view_switch)
            .children(controls)
            .child(close);
        let body = match stopped.filter(|_| !showing_output) {
            // Paused: the call's variables, and the calls that led to it (a click looks at one).
            Some(stop) => {
                // Each, and inside the ones unfolded (a click on one with something inside).
                let rows =
                    crate::debugger::variable_rows(&self.debug_panel.locals, &debugger.fields, &debugger.unfolded);
                let variables = rows.into_iter().enumerate().map(|(i, row)| {
                    let reference = row.variable.reference;
                    let value = if row.depth == 0 {
                        row.variable.value.clone()
                    } else {
                        crate::debugger::clean_value(&row.variable.value).unwrap_or_default()
                    };
                    let turn = if row.unfolded { std::f32::consts::FRAC_PI_2 } else { 0. };
                    let marker = div().flex_none().size(px(12.)).flex().items_center().justify_center().when(
                        reference > 0,
                        |d| {
                            d.child(
                                svg()
                                    .path("icons/chevron-right.svg")
                                    .size(px(10.))
                                    .text_color(theme.faint)
                                    .with_transformation(gpui::Transformation::rotate(gpui::radians(turn))),
                            )
                        },
                    );
                    let path = row.path;
                    div()
                        .id(("dbg-var", i))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .pl(px(row.depth as f32 * 14.))
                        .whitespace_nowrap()
                        .child(marker)
                        .child(div().flex_none().text_color(theme.foreground).child(row.variable.name.clone()))
                        // (Changed since the last stop: in the caret's colour.)
                        .child({
                            let changed = row.depth == 0
                                && self.debug_panel.frame == 0
                                && self
                                    .debug_panel
                                    .before
                                    .get(&row.variable.name)
                                    .is_some_and(|was| *was != row.variable.value);
                            div()
                                .pl(px(4.))
                                .min_w_0()
                                .truncate()
                                .text_color(if changed { theme.caret } else { theme.muted })
                                .child(value)
                        })
                        .when(reference > 0, |d| {
                            d.cursor_pointer().on_press(
                                &theme,
                                cx.listener(move |this, _: &(), _, cx| {
                                    let path = path.clone();
                                    this.debugger.update(cx, |d, cx| d.toggle_unfolded(path, cx));
                                }),
                            )
                        })
                });
                let watches: Vec<AnyElement> = debugger
                    .watches
                    .iter()
                    .enumerate()
                    .map(|(ix, watch)| {
                        let (value, failed) = match &watch.value {
                            Some(Ok(value)) => (value.clone(), false),
                            Some(Err(why)) => (why.clone(), true),
                            None => ("…".to_string(), true),
                        };
                        let group: SharedString = format!("watch-{ix}").into();
                        div()
                            .id(("dbg-watch", ix))
                            .group(group.clone())
                            .flex()
                            .gap(px(10.))
                            .whitespace_nowrap()
                            .child(div().text_color(theme.foreground).child(watch.expression.clone()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(match (failed, watch.changed) {
                                        (true, _) => theme.faint,
                                        (false, true) => theme.caret,
                                        (false, false) => theme.muted,
                                    })
                                    .child(value),
                            )
                            .child(
                                ui::icon_button(("dbg-unwatch", ix), "icons/x.svg", "Stop watching", &theme)
                                    .size(px(16.))
                                    .invisible()
                                    .group_hover(group, |s| s.visible())
                                    .on_press(
                                        &theme,
                                        cx.listener(move |this, _: &(), _, cx| {
                                            this.debugger.update(cx, |d, cx| d.remove_watch(ix, cx));
                                        }),
                                    )
                                    // (Reached by Tab too: shown, lit, while it has the keys.)
                                    .focus({
                                        let lit = theme.accent_soft;
                                        move |s| s.visible().bg(lit)
                                    }),
                            )
                            .into_any_element()
                    })
                    .collect();
                // The project's own calls; the libraries' ones (the runtime, std) are only counted.
                let in_project =
                    |f: &crate::debugger::Frame| f.place.as_ref().is_some_and(|(p, _)| p.starts_with(&root));
                let hidden = stop.frames.iter().filter(|f| !in_project(f)).count();
                let calls = stop.frames.iter().enumerate().filter(|(_, f)| in_project(f)).map(|(i, frame)| {
                    let place = frame.place.as_ref().map(|(p, l)| {
                        let file = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        format!("{file}:{}", l + 1)
                    });
                    let looked_at = i == stop.frame;
                    let has_source = frame.place.is_some();
                    div()
                        .id(("dbg-frame", i))
                        .flex()
                        .gap(px(10.))
                        .whitespace_nowrap()
                        .when(has_source, |d| d.cursor_pointer().hover(|s| s.text_color(theme.foreground)))
                        .text_color(if looked_at {
                            theme.caret
                        } else if has_source {
                            theme.muted
                        } else {
                            theme.faint
                        })
                        .child(div().min_w_0().truncate().child(frame.name.clone()))
                        .children(place.map(|p| div().flex_none().text_color(theme.faint).child(p)))
                        .on_press(
                            &theme,
                            cx.listener(move |this, _: &(), _, cx| {
                                if has_source {
                                    this.debugger.update(cx, |d, cx| d.select_frame(i, cx));
                                }
                            }),
                        )
                });
                let column = |id: &'static str| {
                    div().id(id).flex_1().min_w_0().h_full().overflow_y_scroll().flex().flex_col().gap(px(3.))
                };
                div()
                    .id("debug-paused")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(24.))
                    .px(px(14.))
                    .pb(px(8.))
                    .code_font(cx)
                    .text_size(px(12.5))
                    .child(
                        column("dbg-variables")
                            .children(variables)
                            .when(self.debug_panel.locals.is_empty(), |d| {
                                d.child(div().text_color(theme.faint).child(crate::i18n::t("No local variables here")))
                            })
                            // Expressions watched: their values here, at every stop.
                            .children(watches)
                            .child(
                                div()
                                    .key_context("DebugWatch")
                                    .mt(px(4.))
                                    .text_color(theme.foreground)
                                    .child(self.debug_panel.watch.clone()),
                            ),
                    )
                    .child(column("dbg-calls").children(calls).when(hidden > 0, |d| {
                        let more = if hidden == 1 {
                            "1 more in libraries".to_string()
                        } else {
                            crate::i18n::t_with("{hidden} more in libraries", &[("hidden", &hidden.to_string())])
                        };
                        d.child(div().text_color(theme.faint).child(more))
                    }))
            }
            None => {
                let output = debugger.output.lines().map(|line| div().child(line.to_string()));
                // While paused, a line to work out an expression (or give lldb a command) at.
                let paused = matches!(debugger.state, DebugState::Stopped(_));
                div()
                    .id("debug-output")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.debug_panel.output_scroll)
                    .px(px(14.))
                    .pb(px(8.))
                    .code_font(cx)
                    .text_size(px(12.5))
                    .text_color(theme.muted)
                    .children(output)
                    .when(paused, |d| {
                        d.child(
                            div()
                                .key_context("DebugConsole")
                                .mt(px(4.))
                                .flex()
                                .gap(px(6.))
                                .text_color(theme.foreground)
                                .child(div().flex_none().text_color(theme.caret).child("›"))
                                .child(div().flex_1().min_w_0().child(self.debug_panel.console.clone())),
                        )
                    })
            }
        };
        Some(
            ui::controls(div())
                .track_focus(&self.debug_panel.focus)
                .flex_none()
                .h(gpui::px(TERMINAL_HEIGHT * 0.8))
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(theme.hairline)
                .bg(theme.background)
                .child(header)
                .child(body)
                .into_any_element(),
        )
    }
}
