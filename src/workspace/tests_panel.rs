//! The Tests sidebar: finding, running and showing tests.

use super::*;

/// The Tests sidebar: the tests found, how each last ran, and the one the keys are on.
pub(super) struct TestsPanel {
    /// The tests found (None: not looked for yet), and the search for them.
    pub(super) found: Option<std::rc::Rc<Vec<crate::test_at::FileTests>>>,
    pub(super) finding: Option<Task<()>>,
    /// Whether the project looks like one with tests (before they're looked for).
    pub(super) testable: bool,
    /// How each test (file, name) did when last run.
    pub(super) status: std::collections::HashMap<(PathBuf, String), TestStatus>,
    /// The output of the last run where a test failed, for explaining it.
    pub(super) failed_run: Option<String>,
    /// A run's output that came before the project's tests were known (see `find_tests`).
    pub(super) results_waiting: Vec<crate::terminal::Ran>,
    /// The tests run from the list, and the command running them.
    pub(super) running: Option<(String, Vec<(PathBuf, String)>)>,
    pub(super) scroll: UniformListScrollHandle,
    /// The Tests list's row the arrows are on.
    pub(super) cursor: usize,
    /// The Tests panel's, for its rows by keys.
    pub(super) focus: FocusHandle,
}

impl Workspace {
    /// The project's tests in the sidebar, looked for again (they may have changed).
    pub(super) fn show_tests(&mut self, _: &ShowTests, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_tests = true;
        self.sidebar_git = false;
        self.sidebar_search.set(false, SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        settings::update(cx, |s| s.sidebar_visible = true);
        self.leave_hidden_focus(window, cx);
        self.find_tests(cx);
        // The keys to the panel: Tab goes through its rows (Return goes to a test; its ▶
        // runs it), Esc back to the code.
        window.focus(&self.tests_panel.focus);
        cx.notify();
    }

    /// Looks through the project for tests, off the main thread.
    pub(super) fn find_tests(&mut self, cx: &mut Context<Self>) {
        let roots = self.roots.all().to_vec();
        let several = self.roots.several();
        self.tests_panel.finding = Some(cx.spawn(async move |this, cx| {
            // (Every folder's tests, one folder after the other, each run in its own.)
            let found = cx
                .background_executor()
                .spawn(async move {
                    roots
                        .iter()
                        .flat_map(|r| {
                            let mut found = crate::test_at::discover(r);
                            if several {
                                found.iter_mut().for_each(|f| run_in_root(f, r));
                            }
                            found
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                this.tests_panel.found = Some(std::rc::Rc::new(found));
                for ran in std::mem::take(&mut this.tests_panel.results_waiting) {
                    this.read_test_results(&ran);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// A file saved while the tests show: its own tests read again.
    pub(super) fn tests_saved(&mut self, path: PathBuf, text: String, cx: &mut Context<Self>) {
        let root = self.roots.root_for(&path).to_path_buf();
        if self.tests_panel.found.is_none() || !self.roots.contains(&path) {
            return;
        }
        let several = self.roots.several();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn({
                    let path = path.clone();
                    async move {
                        let mut found = crate::test_at::tests_in_file(&root, &path, &text);
                        if several && let Some(found) = &mut found {
                            run_in_root(found, &root);
                        }
                        found
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                let Some(tests) = &mut this.tests_panel.found else { return };
                let tests = std::rc::Rc::make_mut(tests);
                tests.retain(|f| f.path != path);
                if let Some(found) = found {
                    let at = tests.partition_point(|f| f.path < found.path);
                    tests.insert(at, found);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs `command` in the terminal for `which` tests: they show as running until what it
    /// prints says how they did.
    fn run_tests(
        &mut self,
        command: String,
        which: Vec<(PathBuf, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for tab in &self.tabs {
            if tab.editor.read(cx).buffer.is_dirty() && tab.editor.read(cx).path().is_some() {
                tab.editor.update(cx, |e, cx| e.save_to_disk(cx));
            }
        }
        // pytest says which passed only when asked to (-v).
        let command = command
            .split("; ")
            .map(|part| match part.split_once(" -m pytest") {
                Some((python, rest)) if !rest.starts_with(" -v") => format!("{python} -m pytest -v{rest}"),
                _ => part.to_string(),
            })
            .collect::<Vec<_>>()
            .join("; ");
        // One run at a time is followed: what an earlier one ran and didn't report is unknown.
        if let Some((_, earlier)) = self.tests_panel.running.take() {
            for test in earlier {
                if self.tests_panel.status.get(&test) == Some(&TestStatus::Running) {
                    self.tests_panel.status.remove(&test);
                }
            }
        }
        for test in &which {
            self.tests_panel.status.insert(test.clone(), TestStatus::Running);
        }
        self.tests_panel.running = Some((command.clone(), which));
        self.run_in_terminal(command, None, window, cx);
        cx.notify();
    }

    /// An environment may have been made or removed: looked for again.
    pub(super) fn python_env_changed(&mut self, cx: &mut Context<Self>) {
        self.python_env_here = None;
        let root = self.roots.primary().to_path_buf();
        let now = crate::python_env::find(&root);
        // Another environment: Python's language server reads imports from it.
        if now != self.python_env {
            self.python_env = now;
            self.lsp.update(cx, |lsp, cx| lsp.restart_python(cx));
        } else {
            // A package's own (a monorepo's): its files go to a server of their own, or back.
            self.lsp.update(cx, |lsp, cx| lsp.python_folders_changed(cx));
        }
    }

    /// How the tests did, from what a run printed (one run from the list, or typed).
    pub(super) fn read_test_results(&mut self, ran: &crate::terminal::Ran) {
        let results = crate::test_at::results(&ran.output);
        // The terminal reports the command from its first program on (`(cd web && npx jest x)`
        // comes back as `npx jest x`): ours if it ends ours.
        let ours = self.tests_panel.running.as_ref().is_some_and(|(command, _)| {
            *command == ran.command
                || (ran.command.len() >= 8 && command.ends_with(ran.command.as_str()))
                // (A prompt Null doesn't know the end of, `➜  app git:(main) ✗`, still before it.)
                || (command.len() >= 8 && ran.command.ends_with(command.as_str()))
        });
        let running = if ours { self.tests_panel.running.take().map(|(_, which)| which) } else { None };
        if results.is_empty() && running.is_none() {
            return;
        }
        let known: Vec<(PathBuf, String)> = self
            .tests_panel
            .found
            .iter()
            .flat_map(|files| files.iter())
            .flat_map(|f| f.tests.iter().map(|t| (f.path.clone(), t.id.clone())))
            .collect();
        // A test reported more than once (each case of a parametrized one): failed if any did.
        let mut outcomes: Vec<(String, bool)> = Vec::new();
        for (id, passed) in results {
            match outcomes.iter_mut().find(|(known, _)| *known == id) {
                Some((_, ok)) => *ok &= passed,
                None => outcomes.push((id, passed)),
            }
        }
        if outcomes.iter().any(|(_, passed)| !passed) {
            self.tests_panel.failed_run = Some(ran.output.clone());
        }
        for (id, passed) in outcomes {
            let status = if passed { TestStatus::Passed } else { TestStatus::Failed };
            // The ones run, when it was from the list; any of that name, when typed.
            let targets: Vec<&(PathBuf, String)> = match &running {
                Some(which) => which.iter().filter(|(_, n)| crate::test_at::same_test(n, &id)).collect(),
                None => known.iter().filter(|(_, n)| crate::test_at::same_test(n, &id)).collect(),
            };
            for target in targets {
                self.tests_panel.status.insert(target.clone(), status);
            }
        }
        // Run, and not said how they did (it didn't build, say): not known.
        for test in running.into_iter().flatten() {
            if self.tests_panel.status.get(&test) == Some(&TestStatus::Running) {
                self.tests_panel.status.remove(&test);
            }
        }
    }

    /// What Run All (or Run Failed) runs: its command and the tests, when there are any.
    fn tests_to_run(&self, failed_only: bool) -> Option<(String, Vec<(PathBuf, String)>)> {
        let files = self.tests_panel.found.as_ref()?;
        let all: Vec<(PathBuf, String)> =
            files.iter().flat_map(|f| f.tests.iter().map(|t| (f.path.clone(), t.id.clone()))).collect();
        if !failed_only {
            return crate::test_at::run_everything(files).map(|command| (command, all));
        }
        let failed: Vec<(PathBuf, String)> =
            all.into_iter().filter(|k| self.tests_panel.status.get(k) == Some(&TestStatus::Failed)).collect();
        let commands: Vec<String> = files
            .iter()
            .flat_map(|f| {
                f.tests.iter().filter(|t| failed.contains(&(f.path.clone(), t.id.clone()))).map(|t| t.command.clone())
            })
            .collect();
        (!commands.is_empty()).then(|| (commands.join("; "), failed))
    }

    pub(super) fn run_tests_by_keys(&mut self, failed_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.tests_to_run(failed_only) {
            Some((command, which)) => self.run_tests(command, which, window, cx),
            None if failed_only => self.show_notice("No test failed the last time it ran.".into(), cx),
            None => self.show_notice("No tests found to run (open Tests in the sidebar to look).".into(), cx),
        }
    }

    /// The Tests list's rows: each file, then each of its tests.
    fn test_rows(&self) -> Vec<(usize, Option<usize>)> {
        self.tests_panel
            .found
            .iter()
            .flat_map(|files| files.iter())
            .enumerate()
            .flat_map(|(f, file)| std::iter::once((f, None)).chain((0..file.tests.len()).map(move |t| (f, Some(t)))))
            .collect()
    }

    fn tests_down(&mut self, _: &TestsDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_tests_cursor(1, cx);
    }

    fn tests_up(&mut self, _: &TestsUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_tests_cursor(-1, cx);
    }

    fn move_tests_cursor(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.test_rows().len();
        if count == 0 {
            return;
        }
        self.tests_panel.cursor = self.tests_panel.cursor.min(count - 1).saturating_add_signed(by).min(count - 1);
        self.tests_panel.scroll.scroll_to_item(self.tests_panel.cursor, ScrollStrategy::Top);
        cx.notify();
    }

    /// Return on a row: the file opened, or the test gone to.
    fn tests_open(&mut self, _: &TestsOpen, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&(f, t)) = self.test_rows().get(self.tests_panel.cursor) else { return };
        let Some(file) = self.tests_panel.found.as_ref().and_then(|files| files.get(f)).cloned() else { return };
        match t.and_then(|t| file.tests.get(t)) {
            None => self.open_file(file.path.clone(), window, cx),
            Some(test) => {
                let at = lsp_types::Position::new(test.line as u32, 0);
                self.go_to(file.path.clone(), lsp_types::Range::new(at, at), window, cx)
            }
        }
    }

    /// Space on a row: the file's tests run, or the test.
    fn tests_run(&mut self, _: &TestsRun, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&(f, t)) = self.test_rows().get(self.tests_panel.cursor) else { return };
        let Some(file) = self.tests_panel.found.as_ref().and_then(|files| files.get(f)).cloned() else { return };
        let (command, which) = match t.and_then(|t| file.tests.get(t)) {
            None => (file.command.clone(), file.tests.iter().map(|t| (file.path.clone(), t.id.clone())).collect()),
            Some(test) => (Some(test.command.clone()), vec![(file.path.clone(), test.id.clone())]),
        };
        if let Some(command) = command {
            self.run_tests(command, which, window, cx);
        }
    }

    pub(super) fn render_tests(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let quiet = |text: &'static str| ui::empty_state(text, &theme).into_any_element();
        let Some(files) = self.tests_panel.found.clone() else { return quiet("Looking for tests…") };
        if files.is_empty() {
            return quiet("No tests in this project (Rust, Go, Python, JavaScript, TypeScript)");
        }
        // Above the list: how many, how many failed, and running them all (or the failed).
        let all: Vec<(PathBuf, String)> =
            files.iter().flat_map(|f| f.tests.iter().map(|t| (f.path.clone(), t.id.clone()))).collect();
        let failed: Vec<(PathBuf, String)> =
            all.iter().filter(|k| self.tests_panel.status.get(*k) == Some(&TestStatus::Failed)).cloned().collect();
        let failed_set: std::collections::HashSet<&(PathBuf, String)> = failed.iter().collect();
        let everything = crate::test_at::run_everything(&files);
        let failed_command: Vec<String> = files
            .iter()
            .flat_map(|f| {
                let failed_set = &failed_set;
                f.tests
                    .iter()
                    .filter(move |t| failed_set.contains(&(f.path.clone(), t.id.clone())))
                    .map(|t| t.command.clone())
            })
            .collect();
        let count = if all.len() == 1 {
            "1 test".to_string()
        } else {
            crate::i18n::t_with("{0} tests", &[("0", &(all.len()).to_string())])
        };
        let summary = if failed.is_empty() { count } else { format!("{count} · {} failed", failed.len()) };
        let header = div()
            .flex_none()
            .h(px(ui::ROW))
            .mx(px(6.))
            .pl(px(12.))
            .pr(px(10.))
            .mt(px(6.))
            .flex()
            .items_center()
            .gap(px(12.))
            .text_size(px(ui::T_SM))
            .child(div().flex_1().min_w_0().truncate().text_color(theme.muted).child(summary))
            .when(!failed.is_empty(), |d| {
                let (command, which) = (failed_command.join("; "), failed.clone());
                d.child(ui::link("tests-run-failed", "Run Failed", &theme).on_press(
                    &theme,
                    cx.listener(move |this, _: &(), window, cx| {
                        this.run_tests(command.clone(), which.clone(), window, cx)
                    }),
                ))
            })
            .when_some(everything, |d, command| {
                let which = all.clone();
                d.child(ui::link("tests-run-all", "Run All", &theme).on_press(
                    &theme,
                    cx.listener(move |this, _: &(), window, cx| {
                        this.run_tests(command.clone(), which.clone(), window, cx)
                    }),
                ))
            });
        // A row for each file, then one for each of its tests; the arrows' row lit while
        // the list itself has the keys.
        let rows = self.test_rows();
        let keys_here = self.tests_panel.focus.is_focused(window);
        let cursor = keys_here.then_some(self.tests_panel.cursor.min(rows.len().saturating_sub(1)));
        let roots = self.roots.clone();
        let status = self.tests_panel.status.clone();
        let list = uniform_list(
            "tests",
            rows.len(),
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                let theme = cx.global::<Theme>().clone();
                range
                    .map(|ix| {
                        let (f, t) = rows[ix];
                        let file = &files[f];
                        let path = file.path.clone();
                        let group: SharedString = format!("test-row-{ix}").into();
                        let run = |command: Option<String>, which: Vec<(PathBuf, String)>| {
                            div()
                                .id(("test-run", ix))
                                .flex_none()
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(ui::R_KEY))
                                .cursor_pointer()
                                .invisible()
                                .group_hover(group.clone(), |s| s.visible())
                                .hover(|s| s.bg(ui::hover(&theme)))
                                .child(svg().path("icons/play.svg").size(px(10.)).text_color(theme.muted))
                                .when_some(command, |d, command| {
                                    // (Reached by Tab too: shown while it has the keys.)
                                    let lit = theme.accent_soft;
                                    d.on_press(
                                        &theme,
                                        cx.listener(move |this, _: &(), window, cx| {
                                            cx.stop_propagation();
                                            this.run_tests(command.clone(), which.clone(), window, cx)
                                        }),
                                    )
                                    .focus(move |s| s.visible().bg(lit))
                                })
                        };
                        let line = match t {
                            None => {
                                let shown = roots.display(&path);
                                let which: Vec<(PathBuf, String)> =
                                    file.tests.iter().map(|t| (path.clone(), t.id.clone())).collect();
                                div()
                                    .id(("test-file", ix))
                                    .group(group.clone())
                                    .h(px(ui::ROW))
                                    .pl(px(12.))
                                    .pr(px(6.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .rounded(px(ui::R_ROW))
                                    .cursor_pointer()
                                    .text_size(px(ui::T_SM))
                                    .text_color(theme.faint)
                                    .hover(|s| s.bg(ui::hover(&theme)))
                                    .child(div().flex_1().min_w_0().truncate().child(shown))
                                    .child(run(file.command.clone(), which))
                                    .on_press(
                                        &theme,
                                        cx.listener(move |this, _: &(), window, cx| {
                                            this.open_file(path.clone(), window, cx)
                                        }),
                                    )
                            }
                            Some(t) => {
                                let test = &file.tests[t];
                                let key = (path.clone(), test.id.clone());
                                let dot = match status.get(&key) {
                                    Some(TestStatus::Passed) => theme.git_added,
                                    Some(TestStatus::Failed) => theme.error,
                                    Some(TestStatus::Running) => theme.caret,
                                    None => theme.line_strong,
                                };
                                let at = lsp_types::Position::new(test.line as u32, 0);
                                div()
                                    .id(("test", ix))
                                    .group(group.clone())
                                    .h(px(ui::ROW))
                                    .pl(px(22.))
                                    .pr(px(6.))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .rounded(px(ui::R_ROW))
                                    .cursor_pointer()
                                    .text_size(px(ui::T_MD))
                                    .text_color(theme.muted)
                                    .hover(|s| s.bg(ui::hover(&theme)).text_color(theme.foreground))
                                    .child(div().flex_none().size(px(7.)).rounded(px(4.)).bg(dot))
                                    // Its own name first; the class it's in (pytest's TestCart::), faint after.
                                    .child({
                                        let (class, own) = test.name.rsplit_once("::").unwrap_or(("", &test.name));
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_baseline()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .max_w_full()
                                                    .truncate()
                                                    .code_font(cx)
                                                    .child(own.to_string()),
                                            )
                                            .when(!class.is_empty(), |d| {
                                                d.child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(ui::T_SM))
                                                        .text_color(theme.faint)
                                                        .child(class.replace("::", " › ")),
                                                )
                                            })
                                    })
                                    .child(run(Some(test.command.clone()), vec![key]))
                                    .on_press(
                                        &theme,
                                        cx.listener(move |this, _: &(), window, cx| {
                                            this.go_to(path.clone(), lsp_types::Range::new(at, at), window, cx)
                                        }),
                                    )
                            }
                        };
                        let line = line.when(cursor == Some(ix), |d| d.bg(theme.accent_soft));
                        div().w_full().px(px(6.)).child(line).into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(self.tests_panel.scroll.clone())
        .flex_1()
        .min_h_0()
        .pt(px(2.));
        ui::controls(div())
            .track_focus(&self.tests_panel.focus)
            .when(keys_here, |d| d.key_context("TestsList"))
            .on_action(cx.listener(Self::tests_down))
            .on_action(cx.listener(Self::tests_up))
            .on_action(cx.listener(Self::tests_open))
            .on_action(cx.listener(Self::tests_run))
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(list)
            .into_any_element()
    }

    /// Whether the project has tests, or looks like one that may (they're looked for only
    /// when the Tests view is shown): its manifest, or a folder of tests.
    pub(super) fn may_have_tests(&self, _: &App) -> bool {
        self.tests_panel.testable || self.tests_panel.found.as_ref().is_some_and(|found| !found.is_empty())
    }

    /// Whether a project looks like one with tests (see `may_have_tests`), read once: a
    /// manifest or a folder of tests, at its top or one folder down (as in a monorepo), or
    /// test files at its top.
    pub(super) fn looks_testable(root: &Path) -> bool {
        const SIGNS: [&str; 14] = [
            "Cargo.toml",
            "package.json",
            "pyproject.toml",
            "pytest.ini",
            "setup.py",
            "setup.cfg",
            "tox.ini",
            "requirements.txt",
            "go.mod",
            "go.work",
            "tests",
            "test",
            "spec",
            "__tests__",
        ];
        let signs = |dir: &Path| SIGNS.iter().any(|name| crate::project_fs::exists(&dir.join(name)));
        let test_file = |name: &str| {
            name.starts_with("test_") && name.ends_with(".py")
                || name.ends_with("_test.py")
                || name.ends_with("_test.go")
                || name.contains(".test.")
                || name.contains(".spec.")
        };
        if signs(root) {
            return true;
        }
        let Ok(entries) = crate::project_fs::read_dir(root) else { return false };
        entries.into_iter().take(500).any(|(path, meta)| {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name.starts_with('.') || name == "node_modules" || name == "target" {
                return false;
            }
            if meta.is_dir() { signs(&path) } else { test_file(&name) }
        })
    }
}
