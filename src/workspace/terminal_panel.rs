//! The terminal panel: terminals, running things in them, their names and tabs.

use super::*;

/// The terminal panel: its terminals, the one shown (and the one beside it), open or not, its height, and a terminal being named.
pub(super) struct TerminalPanel {
    /// The terminal, once opened. It keeps running while the panel is hidden.
    /// The shells open in the terminal panel, and the one shown.
    pub(super) terminals: Vec<(Entity<TerminalView>, Vec<Subscription>)>,
    pub(super) active: usize,
    /// Two terminals side by side (left, right), shown while one of them is the current.
    pub(super) pair: Option<(gpui::EntityId, gpui::EntityId)>,
    pub(super) open: Transition,
    /// The terminal's height, as dragged (`TERMINAL_HEIGHT` until then); and whether it
    /// takes all the room it can, over the code.
    pub(super) height: f32,
    pub(super) maximized: bool,
    /// The shown terminal's new name, being typed.
    pub(super) rename: Option<TerminalRename>,
    /// Commands run from ⌘⇧B, the last first, and the task each was (by name): a task
    /// naming the file comes back for the file at hand, not the one it ran on.
    pub(super) recent_runs: Vec<(String, Option<String>)>,
}

impl Workspace {
    /// ⌘⇧B: the project's tasks (the last run first), to run one in the terminal.
    pub(super) fn run_task(&mut self, _: &RunTask, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.active_root(cx);
        let file = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        let mut tasks = crate::tasks::find(&root, file.as_deref(), &cx.global::<Settings>().tasks);
        // (Several folders: each runs in its own, whichever the terminal is in.)
        if self.roots.several() {
            for task in &mut tasks {
                task.command =
                    crate::shell::in_folder(&root.display().to_string(), &task.command, crate::shell::kind());
            }
        }
        // Run lately: first, whether the project lists them or they were typed.
        for (command, name) in self.terminal_panel.recent_runs.iter().rev() {
            let same_task = name.as_ref().and_then(|name| tasks.iter().position(|t| &t.label == name));
            let task = match same_task.or_else(|| tasks.iter().position(|t| &t.command == command)) {
                Some(i) => tasks.remove(i),
                None => {
                    crate::tasks::ProjectTask { label: command.clone(), command: command.clone(), source: "run lately" }
                }
            };
            tasks.insert(0, task);
        }
        self.pending_tasks = tasks;
        self.open_palette_with(PaletteKind::Run, None, Vec::new(), window, cx);
    }

    /// ⌥⌘T: the test the caret is in (or every test in the file) runs in the terminal,
    /// open files saved first so it runs what's on screen.
    pub(super) fn run_test(&mut self, at_caret: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let root = editor
            .read(cx)
            .path()
            .map_or_else(|| self.roots.primary().to_path_buf(), |p| self.roots.root_for(p).to_path_buf());
        let Some(run) = editor.update(cx, |e, _| e.test_run(&root, at_caret)) else {
            let message = if at_caret { "No test at the cursor." } else { "No tests in this file." };
            return self.show_notice(message.into(), cx);
        };
        for tab in &self.tabs {
            if tab.editor.read(cx).buffer.is_dirty() && tab.editor.read(cx).path().is_some() {
                tab.editor.update(cx, |e, cx| e.save_to_disk(cx));
            }
        }
        self.show_notice(crate::i18n::t_with("Running {0}", &[("0", &run.name.to_string())]), cx);
        let command = if self.roots.several() {
            crate::shell::in_folder(&root.display().to_string(), &run.command, crate::shell::kind())
        } else {
            run.command
        };
        self.run_in_terminal(command, None, window, cx);
    }

    /// Types `command` into the terminal (opening it first if needed) and runs it.
    pub(super) fn run_in_terminal(
        &mut self,
        command: String,
        task: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminal_panel.recent_runs.retain(|(c, t)| c != &command && (task.is_none() || t != &task));
        self.terminal_panel.recent_runs.insert(0, (command.clone(), task));
        self.terminal_panel.recent_runs.truncate(10);
        if !self.terminal_panel.open.on {
            self.toggle_terminal(&ToggleTerminal, window, cx);
        }
        if let Some(terminal) = self.terminal().cloned() {
            terminal.update(cx, |terminal, cx| terminal.run_command(&command, cx));
            window.focus(&terminal.focus_handle(cx));
        }
    }

    /// The terminal shown in the panel.
    pub(super) fn terminal(&self) -> Option<&Entity<TerminalView>> {
        self.terminal_panel.terminals.get(self.terminal_panel.active).map(|(t, _)| t)
    }

    /// Starts a shell in the project folder, as the terminal shown.
    fn add_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let root = self.active_root(cx);
        self.add_terminal_in(root, window, cx)
    }

    /// The Markdown file as a page next to it (`notes.md` → `notes.html`), opened in the
    /// browser to read, print or send. A page of that name Null didn't make isn't written over.
    pub(super) fn export_html(&mut self, _: &ExportHtml, _: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let (path, source) = {
            let e = editor.read(cx);
            match e.path() {
                Some(path) if e.is_markdown() => (path.to_path_buf(), e.buffer.to_string()),
                _ => return self.show_notice("Export as HTML is for a saved Markdown file.".into(), cx),
            }
        };
        let out = path.with_extension("html");
        let name = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // A page that can't be read, or isn't text, isn't taken for one of Null's.
        let mark = crate::markdown::html::MARK.as_bytes();
        let ours = std::fs::read(&out).is_ok_and(|bytes| bytes.windows(mark.len()).any(|w| w == mark));
        if out.exists() && !ours {
            return self.show_notice(
                crate::i18n::t_with(
                    "{name} already exists and wasn't made by Null, so it's left alone.",
                    &[("name", &name.to_string())],
                ),
                cx,
            );
        }
        let title = crate::markdown::html::title(&source)
            .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        let html = crate::markdown::html::page(&source, &title);
        match crate::fs_ops::write_file(&out, html.as_bytes()) {
            Ok(()) => {
                self.show_notice(crate::i18n::t_with("Exported {name}.", &[("name", &name.to_string())]), cx);
                crate::file_tree::open_in_browser(&out, cx);
            }
            Err(error) => self
                .show_notice(crate::i18n::t_with("Couldn't export it: {error}", &[("error", &error.to_string())]), cx),
        }
    }

    /// The last things copied or cut in Null, newest first: ↵ pastes one (it's on the
    /// clipboard again too).
    pub(super) fn paste_from_history(&mut self, _: &PasteFromHistory, window: &mut Window, cx: &mut Context<Self>) {
        let entries = crate::clipboard_history::entries(cx);
        if entries.is_empty() {
            return self.show_notice("Nothing copied yet.".into(), cx);
        }
        let now = std::time::Instant::now();
        let locations = entries
            .iter()
            .enumerate()
            .map(|(i, (item, when))| {
                let (first, lines) = crate::clipboard_history::preview(&item.text().unwrap_or_default());
                let minutes = now.duration_since(*when).as_secs() / 60;
                let ago = match minutes {
                    0 => "just now".to_string(),
                    1 => "1 minute ago".to_string(),
                    m if m < 60 => crate::i18n::t_with("{m} minutes ago", &[("m", &m.to_string())]),
                    m if m < 120 => "1 hour ago".to_string(),
                    m => crate::i18n::t_with("{0} hours ago", &[("0", &(m / 60).to_string())]),
                };
                let lines = if lines == 1 {
                    String::new()
                } else {
                    crate::i18n::t_with("{lines} lines · ", &[("lines", &lines.to_string())])
                };
                crate::palette::Location {
                    path: PathBuf::new(),
                    position: lsp_types::Position { line: i as u32, character: 0 },
                    text: format!("{first}\t{lines}{ago}"),
                    kind: crate::palette::LocationKind::Commit,
                }
            })
            .collect();
        self.open_locations("Paste from History".into(), locations, window, cx);
        self.clipboard_list = Some(entries.into_iter().map(|(item, _)| item).collect());
    }

    /// The selected lines (or the caret's line) run in the terminal, opened if it isn't;
    /// the keyboard stays in the code. With no selection the caret goes on to the next line,
    /// to run lines one by one.
    pub(super) fn run_selection_in_terminal(
        &mut self,
        _: &RunSelectionInTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else { return };
        let text = editor.update(cx, |e, cx| {
            let selected = e.selected_text();
            if !selected.is_empty() {
                return selected;
            }
            let (line, _) = e.caret_point();
            let text = e.buffer.line_text(line);
            let next = (line + 1).min(e.buffer.len_lines().saturating_sub(1));
            e.set_caret_point((next, 0), cx);
            text
        });
        if text.trim().is_empty() {
            return;
        }
        if self.terminal_panel.terminals.is_empty() && !self.add_terminal(window, cx) {
            return;
        }
        self.terminal_panel.open.set(true, TERMINAL_SLIDE, TERMINAL_SLIDE);
        if let Some(terminal) = self.terminal().cloned() {
            terminal.update(cx, |t, cx| t.run_text(&text, cx));
        }
        cx.notify();
    }

    /// A terminal in folder `dir`, opened and focused (the tree's Open in Terminal).
    pub(super) fn open_terminal_in(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !self.add_terminal_in(dir, window, cx) {
            return;
        }
        self.terminal_panel.open.set(true, TERMINAL_SLIDE, TERMINAL_SLIDE);
        if let Some(terminal) = self.terminal() {
            window.focus(&terminal.focus_handle(cx));
        }
        cx.notify();
    }

    fn add_terminal_in(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // In a Python project with its own environment: made the shell's, as activating does.
        let root = self.roots.root_for(&dir).to_path_buf();
        let linux = crate::wsl::is_wsl(&dir) || crate::remote::is_remote(&dir);
        // (Not in a folder not trusted: its `activate` would run in your shell.)
        let activate = (self.roots.contains(&dir) && crate::trust::is_trusted(&dir))
            .then(|| crate::python_env::find_for(&root, &dir))
            .flatten()
            .and_then(|env| {
                // (Inside WSL or on a server: a POSIX shell there, whichever it is.)
                let shell = if linux {
                    "sh".to_string()
                } else if cfg!(windows) {
                    crate::shell::windows_program()
                } else {
                    std::env::var("SHELL")
                        .ok()
                        .filter(|s| !s.is_empty())
                        .or_else(crate::terminal::watch::account_shell)
                        .unwrap_or_default()
                };
                // (An environment without its activate script: nothing typed, rather than an error.)
                let folder = if cfg!(windows) && !linux { "Scripts" } else { "bin" };
                if !crate::project_fs::exists(&env.join(folder).join("activate")) {
                    return None;
                }
                // From where the shell starts: short when it's the project's folder.
                let env = env.strip_prefix(&dir).map(Path::to_path_buf).unwrap_or(env);
                crate::python_env::activate_command(&env, &shell, linux)
            });
        let shell = match Shell::start(dir) {
            Ok(shell) => shell,
            Err(err) => {
                self.show_notice(
                    crate::i18n::t_with("Couldn't start a terminal: {err}", &[("err", &err.to_string())]),
                    cx,
                );
                return false;
            }
        };
        let terminal = cx.new(|cx| {
            let mut view = TerminalView::new(shell, cx);
            if let Some(command) = &activate {
                view.prepare(command, cx);
            }
            view
        });
        let subscription = cx.subscribe_in(&terminal, window, |this, terminal, event, window, cx| match event {
            TerminalEvent::TitleChanged => cx.notify(),
            TerminalEvent::Notice(message) => this.show_notice(message.clone(), cx),
            TerminalEvent::Menu(position) => {
                let items = terminal_menu_items(terminal.read(cx).has_selection());
                this.text_menu =
                    Some(TextMenu { keys: terminal.focus_handle(cx), position: *position, items, clicked: None });
                cx.notify();
            }
            // The shell exited (e.g. `exit`): its tab goes; with none left, so does the panel.
            TerminalEvent::Exited => this.remove_terminal(terminal.entity_id(), window, cx),
            TerminalEvent::Finished(name, took) => {
                let message = crate::i18n::t_with(
                    "{name} finished in the terminal ({0})",
                    &[("name", &name.to_string()), ("0", &(crate::terminal::watch::took_words(*took)).to_string())],
                );
                // On screen: the terminal shown, or either of two side by side.
                let in_pair = this.shown_pair().is_some_and(|(a, b)| &a == terminal || &b == terminal);
                let shown = this.terminal_panel.open.on && (in_pair || this.terminal().is_some_and(|t| t == terminal));
                if !window.is_window_active() {
                    crate::terminal::watch::bounce_dock();
                    this.notices.on_return = Some(message);
                } else if !shown {
                    this.show_notice(message, cx);
                }
            }
            TerminalEvent::Ran(ran) => {
                // Tests run before the project's were looked for (from the text, or typed):
                // looked for now, and how they did read once they're known.
                if this.tests_panel.found.is_none() && !crate::test_at::results(&ran.output).is_empty() {
                    // (One search for them, however many runs wait.)
                    if this.tests_panel.results_waiting.is_empty() {
                        this.find_tests(cx);
                    }
                    this.tests_panel.results_waiting.push(ran.clone());
                } else {
                    this.read_test_results(ran);
                    // (How they did, shown now: nothing else may draw the window again soon.)
                    cx.notify();
                }
                this.read_reported(ran, cx);
                // `poetry install`, `poetry env use`: Poetry's environments are kept outside
                // the project, where no change is seen.
                if ran.command.split_whitespace().any(|word| word == "poetry") {
                    this.python_env_changed(cx);
                }
            }
            TerminalEvent::OpenFile(path, line, column) => {
                this.open_file(path.clone(), window, cx);
                if let Some(editor) = this.active_editor().cloned() {
                    let place =
                        (line.unwrap_or(1).saturating_sub(1) as usize, column.unwrap_or(1).saturating_sub(1) as usize);
                    editor.update(cx, |e, cx| e.set_caret_point(place, cx));
                    window.focus(&editor.focus_handle(cx));
                }
            }
        });
        // Into the terminal from a file: the file's left (auto save when leaving: saved, so
        // what's run there sees it as shown).
        let entered = cx.on_focus_in(&terminal.focus_handle(cx), window, |this, _, cx| this.went_to_the_terminal(cx));
        self.terminal_panel.terminals.push((terminal, vec![subscription, entered]));
        self.terminal_panel.active = self.terminal_panel.terminals.len() - 1;
        true
    }

    fn remove_terminal(&mut self, id: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.terminal_panel.terminals.iter().position(|(t, _)| t.entity_id() == id) else { return };
        self.text_menu = None;
        // Being named: the name goes with it.
        if self.terminal_panel.rename.as_ref().is_some_and(|r| r.terminal == id) {
            self.terminal_panel.rename = None;
        }
        // One of a pair: the other goes back to being alone, and is the one shown.
        if let Some((a, b)) = self.terminal_panel.pair.filter(|(a, b)| *a == id || *b == id) {
            self.terminal_panel.pair = None;
            let partner = if a == id { b } else { a };
            if let Some(at) = self.terminal_panel.terminals.iter().position(|(t, _)| t.entity_id() == partner) {
                self.terminal_panel.active = if at > ix { at - 1 } else { at };
                drop(self.terminal_panel.terminals.remove(ix));
                if let Some(next) = self.terminal().cloned().filter(|_| self.terminal_panel.open.on) {
                    window.focus(&next.focus_handle(cx));
                }
                return cx.notify();
            }
        }
        // Its subscription goes with it.
        drop(self.terminal_panel.terminals.remove(ix));
        if self.terminal_panel.active > ix || self.terminal_panel.active >= self.terminal_panel.terminals.len() {
            self.terminal_panel.active = self.terminal_panel.active.saturating_sub(1);
        }
        match self.terminal().cloned() {
            Some(next) if self.terminal_panel.open.on => window.focus(&next.focus_handle(cx)),
            Some(_) => {}
            None => {
                self.terminal_panel.open.set(false, TERMINAL_SLIDE, TERMINAL_SLIDE);
                self.focus_main(window, cx);
            }
        }
        cx.notify();
    }

    /// ⌃⇧`: another terminal, beside the ones open.
    pub(super) fn new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if !self.add_terminal(window, cx) {
            return;
        }
        self.terminal_panel.open.set(true, TERMINAL_SLIDE, TERMINAL_SLIDE);
        if let Some(terminal) = self.terminal() {
            window.focus(&terminal.focus_handle(cx));
        }
        cx.notify();
    }

    fn show_terminal(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.terminal_panel.terminals.len() {
            self.terminal_panel.active = ix;
            if let Some(terminal) = self.terminal() {
                window.focus(&terminal.focus_handle(cx));
            }
            cx.notify();
        }
    }

    /// ⌘D in the terminal: another one beside it, both shown.
    pub(super) fn split_terminal(&mut self, _: &SplitTerminal, window: &mut Window, cx: &mut Context<Self>) {
        let Some(left) = self.terminal().map(|t| t.entity_id()) else {
            return self.new_terminal(&NewTerminal, window, cx);
        };
        // Already two side by side: the new one pairs with the current instead.
        if !self.add_terminal(window, cx) {
            return;
        }
        let right = self.terminal().map(|t| t.entity_id()).unwrap_or(left);
        self.terminal_panel.pair = Some((left, right));
        self.terminal_panel.open.set(true, TERMINAL_SLIDE, TERMINAL_SLIDE);
        if let Some(terminal) = self.terminal() {
            window.focus(&terminal.focus_handle(cx));
        }
        cx.notify();
    }

    /// The two terminals shown side by side now, if the current one is of a pair.
    fn shown_pair(&self) -> Option<(Entity<TerminalView>, Entity<TerminalView>)> {
        let (left, right) = self.terminal_panel.pair?;
        let current = self.terminal()?.entity_id();
        if current != left && current != right {
            return None;
        }
        let find = |id| self.terminal_panel.terminals.iter().find(|(t, _)| t.entity_id() == id).map(|(t, _)| t.clone());
        Some((find(left)?, find(right)?))
    }

    pub(super) fn next_terminal(&mut self, _: &NextTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if !self.terminal_panel.terminals.is_empty() {
            self.show_terminal((self.terminal_panel.active + 1) % self.terminal_panel.terminals.len(), window, cx);
        }
    }

    pub(super) fn previous_terminal(&mut self, _: &PreviousTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if !self.terminal_panel.terminals.is_empty() {
            let n = self.terminal_panel.terminals.len();
            self.show_terminal((self.terminal_panel.active + n - 1) % n, window, cx);
        }
    }

    /// ⌘W in the terminal: it closes (its shell with it). Something still running there:
    /// asked first.
    pub(super) fn close_terminal(&mut self, _: &CloseTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.terminal().map(|t| t.entity_id()) {
            self.close_terminal_at(id, window, cx);
        }
    }

    fn close_terminal_at(&mut self, id: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let running = self
            .terminal_panel
            .terminals
            .iter()
            .find(|(t, _)| t.entity_id() == id)
            .and_then(|(t, _)| t.read(cx).running.clone());
        let Some(what) = running else {
            return self.remove_terminal(id, window, cx);
        };
        let answer = crate::modal::ask(
            window,
            PromptLevel::Warning,
            &crate::i18n::t_with("{what} is still running in this terminal.", &[("what", &what.to_string())]),
            Some("Closing the terminal stops it."),
            &["Close Terminal", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                this.update_in(cx, |this, window, cx| this.remove_terminal(id, window, cx)).ok();
            }
        })
        .detach();
    }

    /// The terminal as tall as it can be (over the code), or back to its height; shown first
    /// if it was hidden.
    pub(super) fn toggle_maximize_terminal(
        &mut self,
        _: &ToggleMaximizeTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.terminal_panel.open.on {
            self.toggle_terminal(&ToggleTerminal, window, cx);
            self.terminal_panel.maximized = true;
        } else {
            self.terminal_panel.maximized = !self.terminal_panel.maximized;
        }
        cx.notify();
    }

    pub(super) fn toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        // Open, but the keys elsewhere: they go to it (hidden at the next press).
        if self.terminal_panel.open.on
            && let Some(terminal) = self.terminal().cloned()
            && !terminal.focus_handle(cx).contains_focused(window, cx)
            && !self.debug_panel.open
        {
            window.focus(&terminal.focus_handle(cx));
            return cx.notify();
        }
        if self.terminal_panel.open.on {
            let had_focus = self.terminal().is_some_and(|t| t.focus_handle(cx).is_focused(window));
            self.terminal_panel.open.set(false, TERMINAL_SLIDE, TERMINAL_SLIDE);
            self.terminal_panel.maximized = false;
            if had_focus {
                self.focus_main(window, cx);
            }
            return cx.notify();
        }
        if self.terminal_panel.terminals.is_empty() && !self.add_terminal(window, cx) {
            return;
        }
        self.terminal_panel.open.set(true, TERMINAL_SLIDE, TERMINAL_SLIDE);
        if let Some(terminal) = self.terminal() {
            window.focus(&terminal.focus_handle(cx));
        }
        cx.notify();
    }

    /// While the terminal is hidden: the first terminal running something, and what.
    pub(super) fn terminal_busy(&self, cx: &App) -> Option<(usize, String)> {
        if self.terminal_panel.open.on {
            return None;
        }
        self.terminal_panel
            .terminals
            .iter()
            .enumerate()
            .find_map(|(ix, (t, _))| t.read(cx).running.clone().map(|name| (ix, name)))
    }

    /// Names the shown terminal: a field in place of its name.
    pub(super) fn rename_terminal(&mut self, _: &RenameTerminal, window: &mut Window, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminal().cloned() else { return };
        if !self.terminal_panel.open.on {
            self.terminal_panel.open.set(true, TERMINAL_SLIDE, TERMINAL_SLIDE);
        }
        let current = terminal.read(cx).name.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            let mut input = crate::text_input::TextInput::new("Name", cx);
            input.set_text(&current, cx);
            input
        });
        window.focus(&input.focus_handle(cx));
        // Clicking away keeps what was typed, as in the Finder.
        let blur = cx.on_blur(&input.focus_handle(cx), window, |this, window, cx| {
            this.confirm_terminal_name(&ConfirmTerminalName, window, cx)
        });
        self.terminal_panel.rename = Some(TerminalRename { terminal: terminal.entity_id(), input, _blur: blur });
        cx.notify();
    }

    /// The name typed: the terminal's from now on (none: its folder's again).
    pub(super) fn confirm_terminal_name(
        &mut self,
        _: &ConfirmTerminalName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rename) = self.terminal_panel.rename.take() else { return };
        let name = rename.input.read(cx).text().trim().to_string();
        // The terminal it was opened for, wherever it is now.
        let named = self
            .terminal_panel
            .terminals
            .iter()
            .find(|(t, _)| t.entity_id() == rename.terminal)
            .map(|(t, _)| t.clone());
        if let Some(terminal) = named {
            terminal.update(cx, |t, cx| {
                t.name = (!name.is_empty()).then_some(name);
                cx.notify();
            });
            if rename.input.focus_handle(cx).is_focused(window) {
                window.focus(&terminal.focus_handle(cx));
            }
        }
        cx.notify();
    }

    pub(super) fn cancel_terminal_name(&mut self, _: &CancelTerminalName, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_panel.rename = None;
        if let Some(terminal) = self.terminal() {
            window.focus(&terminal.focus_handle(cx));
        }
        cx.notify();
    }

    /// What a terminal's tab says: the name given to it, else its folder's.
    fn terminal_tab_label(terminal: &TerminalView, ix: usize) -> String {
        Self::named_terminal_label(terminal.name.as_deref(), &terminal.shown_title(), ix)
    }

    /// Labels told apart: a second "qa" is "qa 2" (two terminals in one folder).
    pub(super) fn distinct_labels(labels: Vec<String>) -> Vec<String> {
        let mut out: Vec<String> = Vec::with_capacity(labels.len());
        for label in &labels {
            // The next number no tab has, shown or named so ("qa 2" named by you).
            let (mut shown, mut n) = (label.clone(), 1);
            while out.contains(&shown) || (n > 1 && labels.contains(&shown)) {
                n += 1;
                shown = format!("{label} {n}");
            }
            out.push(shown);
        }
        out
    }

    pub(super) fn named_terminal_label(name: Option<&str>, title: &str, ix: usize) -> String {
        name.map_or_else(|| Self::terminal_label(title, ix), str::to_string)
    }

    /// A terminal's tab: its shell's folder, from the title it sets ("user@host:~/a/b" → "b").
    pub(super) fn terminal_label(title: &str, ix: usize) -> String {
        let name = Self::terminal_name(title);
        if name.is_empty() {
            crate::i18n::t_with("Terminal {0}", &[("0", &(ix + 1).to_string())])
        } else {
            name.to_string()
        }
    }

    /// What a shell's title comes down to: the folder it's in ("IDE" from
    /// "me@mac:~/code/IDE"), or the command it runs.
    pub(super) fn terminal_name(title: &str) -> &str {
        let path = title.rsplit(':').next().unwrap_or(title).trim();
        path.trim_end_matches('/').rsplit('/').next().unwrap_or("").trim()
    }

    pub(super) fn render_terminal_panel(&self, height: f32, full: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let terminal = self.terminal()?;
        if height < 0.5 {
            return None;
        }
        let theme = cx.global::<Theme>();
        let title = Self::terminal_name(&terminal.read(cx).shown_title()).to_string();
        let icon_button = |id: &'static str, icon: &'static str| {
            div()
                .id(id)
                .size(px(20.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(ui::R_KEY))
                .cursor_pointer()
                .group(id)
                .hover(|s| s.bg(ui::hover(theme)))
                .child(
                    svg()
                        .path(icon)
                        .size(px(12.))
                        .text_color(theme.muted)
                        .group_hover(id, |s| s.text_color(theme.foreground)),
                )
                .active(|s| s.opacity(0.7))
        };
        // Where a terminal's new name is typed, in place of its name.
        let name_field = |input: Entity<crate::text_input::TextInput>| {
            div()
                .key_context("TerminalName")
                .w(px(140.))
                .px(px(4.))
                .rounded(px(ui::R_KEY))
                .border_1()
                .border_color(theme.caret)
                .text_color(theme.foreground)
                .child(input)
        };
        // One terminal: its name and title. More: a tab each.
        let several = self.terminal_panel.terminals.len() > 1;
        let labels = Self::distinct_labels(
            self.terminal_panel
                .terminals
                .iter()
                .enumerate()
                .map(|(ix, (t, _))| Self::terminal_tab_label(t.read(cx), ix))
                .collect(),
        );
        let tabs = self.terminal_panel.terminals.iter().enumerate().map(|(ix, (t, _))| {
            let active = ix == self.terminal_panel.active;
            let label = labels[ix].clone();
            let renaming =
                self.terminal_panel.rename.as_ref().filter(|r| r.terminal == t.entity_id()).map(|r| r.input.clone());
            // Another terminal busy with something: a dot says so.
            let busy = !active && t.read(cx).running.is_some();
            let id = t.entity_id();
            let group: SharedString = format!("terminal-tab-{ix}").into();
            // Its ×, under the pointer (and a middle-click), closes it.
            let close = div()
                .id(("close-terminal-tab", ix))
                .size(px(14.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(ui::R_KEY))
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .hover(|s| s.bg(ui::hover(theme)))
                .child(svg().path("icons/x.svg").size(px(8.)).text_color(theme.muted))
                .tooltip(ui::tip("Close the terminal", Some(Box::new(CloseTerminal))))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.close_terminal_at(id, window, cx);
                }));
            div()
                .id(("terminal-tab", ix))
                .group(group)
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| this.close_terminal_at(id, window, cx)),
                )
                .h(px(22.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(ui::R_KEY))
                .cursor_pointer()
                .whitespace_nowrap()
                .text_color(if active { theme.foreground } else { theme.muted })
                .when(active, |d| d.bg(theme.hairline))
                .when(!active, |d| d.hover(|s| s.text_color(theme.foreground)))
                .gap(px(5.))
                .map(|d| match renaming {
                    Some(input) => d.child(name_field(input)),
                    None => d.child(label),
                })
                .when(busy, |d| d.child(div().size(px(5.)).rounded_full().bg(theme.caret.opacity(0.7))))
                .child(close)
                .active(|s| s.opacity(0.7))
                // A double-click names it.
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.show_terminal(ix, window, cx);
                    if event.click_count() == 2 {
                        this.rename_terminal(&RenameTerminal, window, cx);
                    }
                }))
        });
        let header = div()
            .group("terminal-header")
            .h(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .text_size(px(ui::T_SM))
            .text_color(theme.muted)
            .map(|bar| {
                if several {
                    bar.children(tabs).child(div().flex_1())
                } else {
                    let named = terminal.read(cx).name.clone();
                    bar.child(div().text_color(theme.foreground).child(crate::i18n::t("Terminal"))).child(
                        match self.terminal_panel.rename.as_ref().map(|r| r.input.clone()) {
                            Some(input) => div().flex_1().child(name_field(input)).into_any_element(),
                            None => div()
                                .id("terminal-title")
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(theme.muted)
                                .child(named.unwrap_or(title))
                                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                                    if event.click_count() == 2 {
                                        this.rename_terminal(&RenameTerminal, window, cx);
                                    }
                                }))
                                .into_any_element(),
                        },
                    )
                }
            })
            // Its buttons, always there (another terminal is a click away, not a secret).
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        icon_button("split-terminal", "icons/split.svg")
                            .tooltip(ui::tip("Split the terminal", Some(Box::new(SplitTerminal))))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.split_terminal(&SplitTerminal, window, cx)
                            })),
                    )
                    .child(
                        icon_button("new-terminal", "icons/plus.svg")
                            .tooltip(ui::tip("New terminal", Some(Box::new(NewTerminal))))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.new_terminal(&NewTerminal, window, cx)
                            })),
                    )
                    .child(
                        icon_button("close-terminal", "icons/x.svg")
                            .tooltip(ui::tip("Hide the terminal", Some(Box::new(ToggleTerminal))))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.toggle_terminal(&ToggleTerminal, window, cx)
                            })),
                    ),
            );
        Some(
            div()
                .flex_none()
                .h(gpui::px(height))
                .overflow_hidden()
                .border_t_1()
                .border_color(theme.hairline)
                .bg(theme.background)
                .relative()
                // Its top edge: drag it to make it taller or shorter; a double-click makes it
                // as tall as it can be, and back.
                .child(
                    div()
                        .id("terminal-edge")
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(4.))
                        .cursor_row_resize()
                        .on_drag(DraggedTerminalEdge, |_, _, _, cx| cx.new(|_| gpui::EmptyView))
                        .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                            if event.click_count() == 2 {
                                this.toggle_maximize_terminal(&ToggleMaximizeTerminal, window, cx);
                            }
                        })),
                )
                .child(div().h(gpui::px(full)).flex().flex_col().child(header).child(match self.shown_pair() {
                    // Two side by side, a click in one making it the current.
                    Some((left, right)) => {
                        let pane = |terminal: Entity<TerminalView>| {
                            let id = terminal.entity_id();
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    if let Some(ix) =
                                        this.terminal_panel.terminals.iter().position(|(t, _)| t.entity_id() == id)
                                    {
                                        this.terminal_panel.active = ix;
                                        cx.notify();
                                    }
                                }))
                                .child(terminal)
                        };
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(pane(left))
                            .child(div().w(px(1.)).h_full().flex_none().bg(theme.hairline))
                            .child(pane(right))
                            .into_any_element()
                    }
                    None => div().flex_1().min_h_0().child(terminal.clone()).into_any_element(),
                }))
                .into_any_element(),
        )
    }
}
