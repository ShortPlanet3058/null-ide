//! Problems and fixes: going from one to the next, quick fixes, edits across files, symbols.

use super::*;

impl Workspace {
    /// F8: to the next error or warning, in this file then the next ones (round to the
    /// first), with its message shown.
    pub(super) fn next_problem(&mut self, _: &NextProblem, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_problem(true, window, cx);
    }

    pub(super) fn previous_problem(&mut self, _: &PreviousProblem, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_problem(false, window, cx);
    }

    fn go_to_problem(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        use lsp_types::DiagnosticSeverity as S;
        let mut places = self.problem_places(cx);
        places.retain(|(_, d)| matches!(d.severity.unwrap_or(S::ERROR), S::ERROR | S::WARNING));
        let key = |path: &Path, p: lsp_types::Position| (path.to_path_buf(), p.line, p.character);
        let mut places: Vec<_> = places.into_iter().map(|(path, d)| (key(&path, d.range.start), d.range)).collect();
        places.sort_by(|a, b| a.0.cmp(&b.0));
        places.dedup_by(|a, b| a.0 == b.0);
        if places.is_empty() {
            return self.show_notice("No problems found.".into(), cx);
        }
        let here = self.active_editor().and_then(|e| {
            let e = e.read(cx);
            let (line, col) = e.caret_point();
            let character = e.buffer.column_to_utf16(line, col) as u32;
            Some((e.path()?.to_path_buf(), line as u32, character))
        });
        let next = match &here {
            Some(here) if forward => places.iter().find(|(k, _)| k > here).or(places.first()),
            Some(here) => places.iter().rev().find(|(k, _)| k < here).or(places.last()),
            None => places.first(),
        };
        let Some(((path, _, _), range)) = next.cloned() else { return };
        let start = lsp_types::Range { start: range.start, end: range.start };
        self.go_to(path, start, window, cx);
        if let Some(editor) = self.active_editor() {
            editor.update(cx, |editor, cx| editor.show_info_now(cx));
        }
    }

    /// Every problem the servers report, where it is now: open files say where their
    /// problems moved to while editing.
    /// What a command in the terminal printed: its errors and warnings in the project's
    /// files join the Problems list and F8, and a line says how many. They stay until the
    /// same command runs again, or another reports problems of its own.
    pub(super) fn read_reported(&mut self, ran: &crate::terminal::Ran, cx: &mut Context<Self>) {
        use lsp_types::{Diagnostic, DiagnosticSeverity, Position, Range};
        // What searches and shows files prints `file:line: text` too: not problems.
        const NOT_BUILDS: [&str; 16] = [
            "grep", "egrep", "rg", "ag", "ack", "git", "cat", "bat", "less", "more", "head", "tail", "sed", "awk",
            "find", "fd",
        ];
        let program = |name: &str| name.rsplit('/').next().unwrap_or(name).to_string();
        // (Run in a folder of its own, `(cd web && grep …)`: what's run is after it.)
        let command = match ran.command.strip_prefix("(cd ").and_then(|c| c.split_once(" && ")) {
            Some((_, rest)) => rest,
            None => ran.command.split_once("try { ").map_or(ran.command.as_str(), |(_, rest)| rest),
        };
        let first_word = command.split_whitespace().next().map(program).unwrap_or_default();
        if NOT_BUILDS.contains(&program(&ran.name).as_str()) || NOT_BUILDS.contains(&first_word.as_str()) {
            return;
        }
        let name = ran.name.as_str();
        // The window's folders, as written and as they really are.
        let roots: Vec<(PathBuf, PathBuf)> =
            self.roots.all().iter().map(|r| (r.clone(), dunce::canonicalize(r).unwrap_or(r.clone()))).collect();
        // Where it is, as one path (`build/../src/a.c` is `src/a.c`) written from its folder as
        // tabs have it, if it's a file of one of the window's folders.
        let resolve = |file: &str| {
            let path = Path::new(file);
            let candidates = [path.to_path_buf(), ran.folder.join(path)]
                .into_iter()
                .chain(roots.iter().map(|(root, _)| root.join(path)));
            let real =
                candidates.filter(|p| p.is_absolute() && p.is_file()).find_map(|p| dunce::canonicalize(p).ok())?;
            roots.iter().find_map(|(root, real_root)| Some(root.join(real.strip_prefix(real_root).ok()?)))
        };
        let reported: Vec<(PathBuf, Diagnostic)> = crate::problem_matcher::problems(&ran.output)
            .into_iter()
            .filter_map(|p| {
                let path = resolve(&p.file)?;
                let at = Position::new(p.line.saturating_sub(1), p.column.saturating_sub(1));
                let severity = if p.error { DiagnosticSeverity::ERROR } else { DiagnosticSeverity::WARNING };
                let diagnostic = Diagnostic {
                    range: Range::new(at, at),
                    severity: Some(severity),
                    source: Some(name.to_string()),
                    message: p.message,
                    ..Default::default()
                };
                Some((path, diagnostic))
            })
            .collect();
        // Something else run since (`git status`, an editor) leaves the build's problems be.
        if reported.is_empty() && ran.command != self.reported_by {
            return;
        }
        let had = !self.reported.is_empty();
        self.reported = reported;
        self.reported_by = ran.command.clone();
        if self.reported.is_empty() {
            if had {
                cx.notify();
            }
            return;
        }
        let errors = self.reported.iter().filter(|(_, d)| d.severity == Some(DiagnosticSeverity::ERROR)).count();
        let warnings = self.reported.len() - errors;
        let plural = |n: usize, word: &str| if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") };
        let counted = match (errors, warnings) {
            (e, 0) => plural(e, "error"),
            (0, w) => plural(w, "warning"),
            (e, w) => format!("{}, {}", plural(e, "error"), plural(w, "warning")),
        };
        let keys = crate::palette::shortcut(&ShowProblems, cx).unwrap_or_default();
        self.show_notice(format!("{name}: {counted} · {keys} lists them"), cx);
    }

    pub(super) fn problem_places(&self, cx: &App) -> Vec<(PathBuf, lsp_types::Diagnostic)> {
        let mut open: Vec<(PathBuf, Vec<lsp_types::Diagnostic>)> = Vec::new();
        for tab in &self.tabs {
            let editor = tab.editor.read(cx);
            // A file open on both sides counts once.
            if let Some(path) = editor.path().filter(|p| !open.iter().any(|(o, _)| o == p))
                && let Some(list) = editor.current_diagnostics(cx)
            {
                open.push((path.to_path_buf(), list));
            }
        }
        let mut found: Vec<(PathBuf, lsp_types::Diagnostic)> = self
            .lsp
            .read(cx)
            .all_diagnostics()
            .filter(|(p, _)| !open.iter().any(|(o, _)| o == *p))
            .map(|(p, d)| (p.clone(), d.clone()))
            .collect();
        for (path, list) in open {
            found.extend(list.into_iter().map(|d| (path.clone(), d)));
        }
        // What the last command in the terminal reported, unless a server says it too.
        for (path, reported) in &self.reported {
            let known = found.iter().any(|(p, d)| {
                p == path
                    && d.range.start.line == reported.range.start.line
                    && d.message.eq_ignore_ascii_case(&reported.message)
            });
            if !known {
                found.push((path.clone(), reported.clone()));
            }
        }
        found
    }

    /// A line of a file: from its open tab if there is one (it may not be saved), else from disk.
    pub(super) fn line_text(&self, path: &Path, line: usize, cx: &App) -> String {
        if let Some(tab) = self.tabs.iter().find(|t| t.editor.read(cx).path() == Some(path)) {
            return tab.editor.read(cx).buffer.line_text(line);
        }
        crate::encoding::read(path).ok().and_then(|(t, _)| t.lines().nth(line).map(str::to_string)).unwrap_or_default()
    }

    /// Applies a rename (or any multi-file change) from a language server: open files as
    /// one undo step each, others written on disk.
    /// A quick fix: its edits (worked out now if the server left them for later), then
    /// its command, which may send more edits.
    pub(super) fn run_fix(&mut self, path: PathBuf, fix: lsp_types::CodeActionOrCommand, cx: &mut Context<Self>) {
        let lsp = self.lsp.clone();
        let editor = self.tabs.iter().map(|t| t.editor.clone()).find(|e| e.read(cx).path() == Some(path.as_path()));
        let asked_at = editor.as_ref().map(|e| e.read(cx).revision());
        cx.spawn(async move |this, cx| {
            let (edit, command) = match fix {
                lsp_types::CodeActionOrCommand::Command(command) => (None, Some(command)),
                lsp_types::CodeActionOrCommand::CodeAction(action) => {
                    let action = if action.edit.is_none() && action.data.is_some() {
                        let Ok(request) = this.update(cx, |_, cx| lsp.read(cx).resolve_code_action(&path, action))
                        else {
                            return;
                        };
                        match request.await {
                            Ok(action) => action,
                            Err(error) => {
                                this.update(cx, |this, cx| {
                                    this.show_notice(
                                        crate::i18n::t_with(
                                            "Couldn't fix it: {error}",
                                            &[("error", &error.to_string())],
                                        ),
                                        cx,
                                    )
                                })
                                .ok();
                                return;
                            }
                        }
                    } else {
                        action
                    };
                    (action.edit, action.command)
                }
            };
            let Ok(request) = this.update(cx, |this, cx| {
                // (Typed into while the fix was worked out: its places have moved.)
                if editor.as_ref().map(|e| e.read(cx).revision()) != asked_at {
                    this.show_notice("The file changed meanwhile. Try the fix again.".into(), cx);
                    return None;
                }
                if let Some(edit) = edit {
                    this.apply_fix_edit(edit, cx);
                }
                command.map(|command| lsp.read(cx).execute_command(&path, command))
            }) else {
                return;
            };
            if let Some(request) = request {
                // Commands only some editors have (opening a view, say) just fail: say nothing.
                request.await.ok();
            }
        })
        .detach();
    }

    /// A fix's edits: quiet when they stay in the open file.
    pub(super) fn apply_fix_edit(&mut self, edit: lsp_types::WorkspaceEdit, cx: &mut Context<Self>) {
        if let Some(message) = self.stale_edit(&edit, cx) {
            return self.show_notice(message, cx);
        }
        let (_, files, failed) = self.apply_edit_to_files(edit, cx);
        if !failed.is_empty() {
            self.show_notice(
                crate::i18n::t_with("Couldn't write {0}.", &[("0", &(failed.join(", ")).to_string())]),
                cx,
            );
        } else if files > 1 {
            self.show_notice(crate::i18n::t_with("Changed {files} files.", &[("files", &files.to_string())]), cx);
        }
    }

    /// An edit a server made for an older version of an open file (it was typed into
    /// meanwhile): not applied, its places have moved. Said why.
    fn stale_edit(&self, edit: &lsp_types::WorkspaceEdit, cx: &App) -> Option<String> {
        let stale: Vec<String> = crate::lsp::edit_versions(edit)
            .into_iter()
            .filter_map(|(path, version)| {
                // (A file open twice: the tab the server hears from is the one that counts.)
                let open: Vec<_> =
                    self.tabs.iter().map(|t| t.editor.read(cx)).filter(|e| e.path() == Some(path.as_path())).collect();
                let current = open.is_empty() || open.iter().any(|e| e.lsp_version() == version);
                (!current).then(|| open[0].file_name())
            })
            .collect();
        (!stale.is_empty()).then(|| {
            crate::i18n::t_with(
                "{0} changed meanwhile: nothing was changed. Try again.",
                &[("0", &(stale.join(", ")).to_string())],
            )
        })
    }

    pub(super) fn apply_workspace_edit(&mut self, edit: lsp_types::WorkspaceEdit, cx: &mut Context<Self>) {
        if let Some(message) = self.stale_edit(&edit, cx) {
            return self.show_notice(message, cx);
        }
        let (places, files, failed) = self.apply_edit_to_files(edit, cx);
        let message = match (places, failed.is_empty()) {
            (0, _) => "Nothing to rename.".to_string(),
            (_, true) if files == 1 => {
                crate::i18n::t_with("Renamed in {places} places.", &[("places", &places.to_string())])
            }
            (_, true) => crate::i18n::t_with(
                "Renamed in {places} places across {files} files.",
                &[("places", &places.to_string()), ("files", &files.to_string())],
            ),
            (_, false) => {
                crate::i18n::t_with("Renamed, but couldn't write {0}.", &[("0", &(failed.join(", ")).to_string())])
            }
        };
        self.show_notice(message, cx);
    }

    /// Applies edits to every file they touch: open ones in their tab (to undo), others
    /// on disk. Returns how many places and files changed, and the files it couldn't write.
    fn apply_edit_to_files(
        &mut self,
        edit: lsp_types::WorkspaceEdit,
        cx: &mut Context<Self>,
    ) -> (usize, usize, Vec<String>) {
        self.apply_edit_after_move(edit, None, cx)
    }

    /// `apply_edit_to_files`, for an edit made for a move (`from`, `to`) that has happened
    /// since: what it says of a file under `from` goes to it where it is now.
    pub(super) fn apply_edit_after_move(
        &mut self,
        edit: lsp_types::WorkspaceEdit,
        moved: Option<(&Path, &Path)>,
        cx: &mut Context<Self>,
    ) -> (usize, usize, Vec<String>) {
        let mut by_file: Vec<(PathBuf, Vec<lsp_types::TextEdit>)> = Vec::new();
        for (path, edits) in crate::lsp::edits_by_file(edit) {
            let path = match moved {
                Some((from, to)) => moved_path(&path, from, to).unwrap_or(path),
                None => path,
            };
            match by_file.iter_mut().find(|(p, _)| *p == path) {
                Some((_, list)) => list.extend(edits),
                None => by_file.push((path, edits)),
            }
        }
        let places: usize = by_file.iter().map(|(_, e)| e.len()).sum();
        let files = by_file.len();
        let mut failed = Vec::new();
        for (path, edits) in by_file {
            if let Some(tab) = self.tabs.iter().find(|t| t.editor.read(cx).path() == Some(path.as_path())) {
                tab.editor.update(cx, |editor, cx| editor.apply_lsp_edits(&edits, cx));
            } else {
                let written = crate::encoding::read_whole(&path).and_then(|(text, encoding)| {
                    let mut buffer = crate::buffer::Buffer::from_text(&text);
                    crate::editor::apply_edits(&mut buffer, &edits);
                    let bytes = crate::encoding::encode(&buffer.to_string(), encoding)
                        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
                    crate::fs_ops::write_file(&path, &bytes)
                });
                if written.is_err() {
                    failed.push(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                }
            }
        }
        (places, files, failed)
    }

    /// Every error and warning the language servers found, errors first.
    /// The functions, types and constants of a list of definitions, as places to go.
    fn symbol_locations(
        &self,
        definitions: &[crate::project_index::Definition],
        cx: &App,
    ) -> Vec<crate::palette::Location> {
        definitions
            .iter()
            .map(|d| {
                // The caret lands on the name itself, in the columns servers count.
                let line = self.line_text(&d.path, d.row, cx);
                let column = line.find(&d.name).map_or(0, |b| line[..b].encode_utf16().count());
                crate::palette::Location {
                    path: d.path.clone(),
                    position: lsp_types::Position { line: d.row as u32, character: column as u32 },
                    text: d.name.clone(),
                    kind: crate::palette::LocationKind::Symbol(d.kind),
                }
            })
            .collect()
    }

    /// ⌘⇧O: the definitions in the open file, unsaved edits included. Moving through
    /// them shows each in the editor; Esc goes back to where you were.
    pub(super) fn go_to_symbol(&mut self, _: &GoToSymbol, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor().cloned() else {
            return self.show_notice("Open a file to go to one of its functions or types.".into(), cx);
        };
        let (path, text, name) = {
            let e = editor.read(cx);
            (e.path().map(Path::to_path_buf), e.buffer.to_string(), e.file_name())
        };
        let path = path.unwrap_or_else(|| PathBuf::from(&name));
        let definitions = crate::project_index::definitions_in(&path, &text);
        if definitions.is_empty() {
            return self.show_notice(
                crate::i18n::t_with("No functions or types found in {name}", &[("name", &name.to_string())]),
                cx,
            );
        }
        // Read from the editor (not the disk) for the columns, since it may be unsaved.
        let locations: Vec<_> = definitions
            .iter()
            .map(|d| {
                let line = editor.read(cx).buffer.line_text(d.row);
                let column = line.find(&d.name).map_or(0, |b| line[..b].encode_utf16().count());
                crate::palette::Location {
                    path: path.clone(),
                    position: lsp_types::Position { line: d.row as u32, character: column as u32 },
                    text: d.name.clone(),
                    kind: crate::palette::LocationKind::Symbol(d.kind),
                }
            })
            .collect();
        let view = editor.read(cx).view_state();
        self.open_locations(
            crate::i18n::t_with("Go to a symbol in {name}", &[("name", &name.to_string())]),
            locations,
            window,
            cx,
        );
        self.view_before_preview = Some((editor, view));
    }

    /// ⌘T: every definition in the project, by name.
    pub(super) fn go_to_symbol_in_project(
        &mut self,
        _: &GoToSymbolInProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(definitions) = cx.try_global::<crate::project_index::ProjectContext>().map(|c| c.definitions.clone())
        else {
            return;
        };
        if definitions.is_empty() {
            let message = if self.watching.index_task.is_some() {
                "Still reading the project…"
            } else {
                "No functions or types found in this project"
            };
            return self.show_notice(message.into(), cx);
        }
        let locations = self.symbol_locations(&definitions, cx);
        self.open_locations("Go to a symbol in the project".into(), locations, window, cx);
    }

    pub(super) fn show_problems(&mut self, _: &ShowProblems, window: &mut Window, cx: &mut Context<Self>) {
        use crate::palette::{Location, LocationKind};
        use lsp_types::DiagnosticSeverity as S;
        let found = self.problem_places(cx);
        let mut locations: Vec<Location> = found
            .into_iter()
            .filter_map(|(path, d)| {
                let kind = match d.severity.unwrap_or(S::ERROR) {
                    S::ERROR => LocationKind::Error,
                    S::WARNING => LocationKind::Warning,
                    _ => return None,
                };
                let text = d.message.lines().next().unwrap_or("").to_string();
                Some(Location { path, position: d.range.start, text, kind })
            })
            .collect();
        locations
            .sort_by_key(|l| (l.kind != LocationKind::Error, l.path.clone(), l.position.line, l.position.character));
        let errors = locations.iter().filter(|l| l.kind == LocationKind::Error).count();
        let warnings = locations.len() - errors;
        let plural = |n: usize, word: &str| if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") };
        let title = match (errors, warnings) {
            (0, 0) => "Problems".to_string(),
            (e, 0) => plural(e, "error"),
            (0, w) => plural(w, "warning"),
            (e, w) => crate::i18n::t_with(
                "{0} and {1}",
                &[("0", &(plural(e, "error")).to_string()), ("1", &(plural(w, "warning")).to_string())],
            ),
        };
        if locations.is_empty() {
            return self.show_notice("No problems found.".into(), cx);
        }
        self.open_locations(title, locations, window, cx);
    }
}
