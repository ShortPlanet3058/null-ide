//! AI: tasks and their review, the drawer, providers, notes and reviews.

use super::*;

impl Workspace {
    /// ⌥⌘I: describe a bigger job for Claude Code or Codex.
    pub(super) fn new_ai_task(&mut self, _: &NewAiTask, window: &mut Window, cx: &mut Context<Self>) {
        let ai = cx.global::<Settings>().ai.clone();
        // (AI switched off, or no provider: nothing about it, not even a notice.)
        if !ai.ready() {
            return;
        }
        if !crate::ai::can_run_tasks(ai.active()) {
            return self.show_notice("AI tasks need Claude Code or Codex: choose one in Settings → AI.".into(), cx);
        }
        match self.ai_task.as_ref().map(|t| &t.state) {
            Some(TaskState::Starting | TaskState::Running) => {
                return self.show_notice("An AI task is already running.".into(), cx);
            }
            Some(TaskState::Review(_)) => {
                self.show_notice("First review what the last AI task changed.".into(), cx);
                return self.review_ai_task(&ReviewAiTask, window, cx);
            }
            None => {}
        }
        self.open_drawer(crate::ai::drawer::Mode::Task, window, cx);
    }

    fn open_drawer(&mut self, mode: crate::ai::drawer::Mode, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.global::<Settings>().ai.ready() {
            return;
        }
        self.ai_drawer.update(cx, |drawer, cx| {
            drawer.open = true;
            drawer.set_mode(mode, cx);
            drawer.focus_input(window, cx);
        });
        self.warm_up_ai(cx);
        cx.notify();
    }

    /// An agent answering questions (ACP's) started and its session opened ahead, as the
    /// bubble opens: the question then goes at once.
    fn warm_up_ai(&mut self, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().ai.clone();
        if !settings.ready() || !settings.active().is_acp() {
            return;
        }
        let root = self.active_root(cx);
        cx.background_executor()
            .spawn(async move {
                crate::ai::warm_up(&settings, &root).ok();
            })
            .detach();
    }

    fn fold_bubble(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ai_drawer.update(cx, |drawer, cx| {
            drawer.open = false;
            cx.notify();
        });
        self.focus_main(window, cx);
        cx.notify();
    }

    /// The bubble's list of changes to review, as things stand: each file's, worked out
    /// from what's decided so far (an open file's, from its review in the code).
    pub(super) fn refresh_bubble_review(&mut self, cx: &mut Context<Self>) {
        let rows: Vec<crate::ai::drawer::ReviewRow> = match &self.ai_task {
            Some(AiTaskRun { state: TaskState::Review(changes), .. }) => changes
                .iter()
                .map(|change| {
                    let open = self.tabs.iter().any(|t| {
                        t.editor.read(cx).path() == Some(change.path.as_path()) && t.editor.read(cx).in_review()
                    });
                    let now = crate::git::lines(&change.after);
                    let hunks = crate::editor::hunks(&change.before, &change.after)
                        .into_iter()
                        .map(|h| crate::ai::drawer::ShownHunk {
                            line: h.new.start + 1,
                            old: h.old_lines,
                            new: now[h.new].iter().map(|l| l.trim_end_matches(['\n', '\r']).to_string()).collect(),
                        })
                        .collect();
                    crate::ai::drawer::ReviewRow {
                        path: change.path.clone(),
                        shown: self.roots.display(&change.path),
                        kind: match change.kind {
                            crate::ai::task::ChangeKind::Added => "new file",
                            crate::ai::task::ChangeKind::Deleted => "deleted",
                            _ => "",
                        },
                        hunks,
                        open,
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        if self.ai_drawer.read(cx).review != rows {
            self.ai_drawer.update(cx, |d, cx| {
                d.review = rows;
                cx.notify();
            });
        }
    }

    /// A file under review in the code moved on (a change kept or undone there, or typed
    /// in): the task's record of it follows, and the bubble's list.
    pub(super) fn review_moved(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let editor = editor.read(cx);
        let (Some(path), Some(base)) = (editor.path(), editor.review_base()) else { return };
        let Some(AiTaskRun { state: TaskState::Review(changes), .. }) = &mut self.ai_task else { return };
        let Some(change) = changes.iter_mut().find(|c| c.path == path) else { return };
        change.before = base.to_string();
        change.after = editor.buffer.to_string();
        self.refresh_bubble_review(cx);
    }

    /// A change kept or undone from the bubble (`index` among the file's, or all of them):
    /// in the code when the file is open there under review, else on disk.
    pub(super) fn decide_change(&mut self, path: &Path, index: Option<usize>, keep: bool, cx: &mut Context<Self>) {
        let reviewing = self
            .tabs
            .iter()
            .map(|t| t.editor.clone())
            .find(|e| e.read(cx).path() == Some(path) && e.read(cx).in_review());
        if let Some(editor) = reviewing {
            let indexes: Vec<usize> = match index {
                Some(i) => vec![i],
                None => vec![0; editor.read(cx).review_left()],
            };
            for i in indexes {
                editor.update(cx, |e, cx| if keep { e.keep_hunk_at(i, cx) } else { e.undo_hunk_at(i, cx) });
            }
            return;
        }
        let Some(AiTaskRun { state: TaskState::Review(changes), .. }) = &mut self.ai_task else { return };
        let Some(at) = changes.iter().position(|c| c.path == path) else { return };
        let change = &mut changes[at];
        // Changed since (by you, elsewhere): not the task's to touch; opened to see.
        let on_disk = std::fs::read_to_string(path).unwrap_or_default();
        if on_disk != change.after {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            return self.show_notice(
                crate::i18n::t_with(
                    "{name} changed since the task: open it to review it there.",
                    &[("name", &name.to_string())],
                ),
                cx,
            );
        }
        let hunks = crate::editor::hunks(&change.before, &change.after);
        let (before, after) = match (index, keep) {
            (Some(i), _) if i >= hunks.len() => return,
            (Some(i), true) => (crate::editor::kept(&change.before, &change.after, &hunks[i]), change.after.clone()),
            (Some(i), false) => {
                (change.before.clone(), crate::editor::undone(&change.before, &change.after, &hunks[i]))
            }
            (None, true) => (change.after.clone(), change.after.clone()),
            (None, false) => (change.before.clone(), change.before.clone()),
        };
        if after != change.after {
            let written = if change.kind == crate::ai::task::ChangeKind::Added && after.is_empty() {
                // A file it added, every line undone: to the Trash, as Undo Everything sends it.
                crate::ai::task::undo(change)
            } else {
                path.parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| crate::fs_ops::write_file(path, after.as_bytes()))
                    .map_err(|e| e.to_string())
            };
            if let Err(error) = written {
                return self.show_notice(
                    crate::i18n::t_with(
                        "Couldn't change {0}: {error}",
                        &[("0", &(path.display()).to_string()), ("error", &error.to_string())],
                    ),
                    cx,
                );
            }
        }
        change.before = before;
        change.after = after;
        if change.before == change.after {
            changes.remove(at);
        }
        self.refresh_bubble_review(cx);
        self.end_task_if_reviewed(cx);
    }

    pub(super) fn toggle_ai_drawer(&mut self, _: &ToggleAiDrawer, window: &mut Window, cx: &mut Context<Self>) {
        if self.ai_drawer.read(cx).open {
            return self.fold_bubble(window, cx);
        }
        let mode = self.ai_drawer.read(cx).mode;
        self.open_drawer(mode, window, cx);
    }

    /// What goes with a question asked in the drawer: the file shown (its selection, or
    /// all of it when short, else around the caret) and the files named with @.
    fn drawer_context(&self, question: &str, cx: &App) -> String {
        const MOST: usize = 60_000;
        let mut context = String::new();
        if let Some(editor) = self.active_editor().map(|e| e.read(cx))
            && let Some(path) = editor.path()
            && !crate::ai::context::holds_secrets(path)
        {
            let name = self.roots.display(path);
            let selected = editor.selected_text();
            let text = if !selected.is_empty() {
                context.push_str(&format!("Selected in {name}:\n"));
                selected
            } else {
                let all = editor.buffer.to_string();
                if all.len() <= MOST {
                    context.push_str(&format!("The file shown, {name}:\n"));
                    all
                } else {
                    let line = editor.caret_point().0;
                    let from = line.saturating_sub(150);
                    let to = (line + 150).min(editor.buffer.len_lines());
                    context.push_str(&format!("The file shown, {name}, lines {}–{}:\n", from + 1, to));
                    (from..to).map(|l| editor.buffer.line_text(l) + "\n").collect()
                }
            };
            context.push_str(&format!("```\n{text}\n```\n\n"));
        }
        // @path: those files too (in the project, not secrets, not huge).
        for word in question.split_whitespace().filter_map(|w| w.strip_prefix('@')) {
            let word = word.trim_end_matches([',', '.', '?', '!', ':', ';', ')']);
            let found = self.roots.all().iter().map(|root| root.join(word)).find(|p| p.is_file());
            if let Some(path) = found.filter(|p| !crate::ai::context::holds_secrets(p))
                && let Ok(text) = std::fs::read_to_string(&path)
                && text.len() <= MOST
            {
                context.push_str(&format!("{}:\n```\n{text}\n```\n\n", self.roots.display(&path)));
            }
        }
        context
    }

    pub(super) fn drawer_event(
        &mut self,
        _: &Entity<crate::ai::drawer::AiDrawer>,
        event: &crate::ai::drawer::DrawerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ai::drawer::DrawerEvent;
        match event {
            DrawerEvent::Asked(question) => {
                let context = self.drawer_context(question, cx);
                let question = question.clone();
                let root = self.active_root(cx);
                self.ai_drawer.update(cx, |drawer, cx| drawer.answer(question, context, root, cx));
            }
            DrawerEvent::StartTask(text) => {
                let ai = cx.global::<Settings>().ai.clone();
                if !crate::ai::can_run_tasks(ai.active()) {
                    let why = "Tasks need a provider that can work on files: choose one in Settings → AI.".to_string();
                    return self.ai_drawer.update(cx, |d, cx| d.task_finished(Err(why), None, cx));
                }
                match self.ai_task.as_ref().map(|t| &t.state) {
                    Some(TaskState::Starting | TaskState::Running) => {
                        let why = "A task is already running.".to_string();
                        return self.ai_drawer.update(cx, |d, cx| d.task_finished(Err(why), None, cx));
                    }
                    Some(TaskState::Review(_)) => {
                        let why = "First review what the last task changed.".to_string();
                        return self.ai_drawer.update(cx, |d, cx| d.task_finished(Err(why), None, cx));
                    }
                    None => {}
                }
                self.start_task(text.clone(), window, cx);
            }
            DrawerEvent::StopTask => self.stop_ai_task(&StopAiTask, window, cx),
            DrawerEvent::ReviewFile(path) => {
                let path = path.clone();
                self.review_file(&path, window, cx);
            }
            DrawerEvent::Keep(path, index) => {
                let path = path.clone();
                self.decide_change(&path, *index, true, cx);
            }
            DrawerEvent::Undo(path, index) => {
                let path = path.clone();
                self.decide_change(&path, *index, false, cx);
            }
            DrawerEvent::WarmUp => self.warm_up_ai(cx),
            DrawerEvent::KeepRest => self.keep_all_task_changes(&KeepAllTaskChanges, window, cx),
            DrawerEvent::UndoRest => self.undo_all_task_changes(&UndoAllTaskChanges, window, cx),
            DrawerEvent::Apply { code, asked } => {
                let Some(editor) = self.active_editor().cloned() else {
                    return self.show_notice("Open the file to apply it to first.".into(), cx);
                };
                editor.update(cx, |editor, cx| editor.propose_code(code, asked.clone(), cx));
                window.focus(&editor.focus_handle(cx));
            }
            DrawerEvent::Permit(option) => {
                if let Some(answer) = self.ai_task.as_mut().and_then(|run| run.asking.take()) {
                    answer(option.clone());
                }
                self.ai_drawer.update(cx, |d, cx| d.task_asks(None, cx));
            }
            DrawerEvent::Close => self.fold_bubble(window, cx),
        }
    }

    pub(super) fn start_task(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        // (Several folders: the task works in the one of the file at hand.)
        let root = self.active_root(cx);
        // The task reads and writes files on disk: unsaved edits go there first.
        let mut saved = 0;
        for tab in &self.tabs {
            let dirty = tab.editor.read(cx).buffer.is_dirty() && tab.editor.read(cx).path().is_some();
            if dirty && tab.editor.update(cx, |editor, cx| editor.save_to_disk(cx)) {
                saved += 1;
            }
        }
        if saved > 0 {
            let files = if saved == 1 {
                "1 file".to_string()
            } else {
                crate::i18n::t_with("{saved} files", &[("saved", &saved.to_string())])
            };
            self.show_notice(
                crate::i18n::t_with("Saved {files} so the task sees them.", &[("files", &files.to_string())]),
                cx,
            );
        }
        let title: String = text.chars().take(40).collect();
        let child: Arc<std::sync::Mutex<Option<std::process::Child>>> = Arc::default();
        let stop: Arc<std::sync::atomic::AtomicBool> = Arc::default();
        let settings = cx.global::<Settings>().ai.clone();
        let running = child.clone();
        let stopping = stop.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let snapshot = {
                let root = root.clone();
                cx.background_executor().spawn(async move { crate::ai::task::Snapshot::take(&root) }).await
            };
            let snapshot = Arc::new(snapshot);
            this.update(cx, |this, cx| {
                if let Some(run) = &mut this.ai_task {
                    run.state = TaskState::Running;
                    run.before = Some(snapshot.clone());
                }
                cx.notify();
            })
            .ok();
            let (tx, mut rx) = futures::channel::mpsc::unbounded();
            let work = {
                let root = root.clone();
                cx.background_executor().spawn(async move {
                    crate::ai::run_task(&settings, &root, &text, &running, &stopping, &mut |event| {
                        tx.unbounded_send(event).ok();
                    })
                })
            };
            use futures::StreamExt;
            let mut step = 0;
            while let Some(event) = rx.next().await {
                this.update(cx, |this, cx| {
                    match event {
                        // In the drawer, each step said once it's done ("Wrote a.rs"): the
                        // drawer says it's still at work below them.
                        crate::ai::TaskEvent::Step(ref title) | crate::ai::TaskEvent::Ran(ref title) => {
                            step += 1;
                            let command = matches!(event, crate::ai::TaskEvent::Ran(_));
                            let shown = crate::ai::drawer::Step {
                                id: step.to_string(),
                                title: title.clone(),
                                status: "completed".into(),
                                command,
                            };
                            this.ai_drawer.update(cx, |d, cx| d.task_step(shown, cx));
                        }
                        // May it? Asked in the bubble, answered there.
                        crate::ai::TaskEvent::Asks(asking) => {
                            if let Some(run) = &mut this.ai_task {
                                run.asking = Some(asking.answer.clone());
                            }
                            let shown = crate::ai::drawer::Asking {
                                title: asking.title.clone(),
                                detail: asking.detail.clone(),
                                options: asking.options.clone(),
                            };
                            this.ai_drawer.update(cx, |d, cx| d.task_asks(Some(shown), cx));
                            // (Folded, its pill says so, in the caret's colour.)
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
            let result = work.await;
            // Whatever happened (done, failed, stopped), see what changed.
            let changes = cx.background_executor().spawn(async move { snapshot.changes(&root) }).await;
            this.update_in(cx, |this, window, cx| {
                this.task_finished(result, changes, cx);
                this.show_task_changes(window, cx);
            })
            .ok();
        });
        self.ai_task = Some(AiTaskRun {
            title,
            state: TaskState::Starting,
            child,
            stop,
            yours: HashSet::new(),
            before: None,
            asking: None,
            _task: Some(task),
        });
        cx.notify();
    }

    pub(super) fn task_finished(
        &mut self,
        result: Result<String, String>,
        changes: Vec<crate::ai::task::FileChange>,
        cx: &mut Context<Self>,
    ) {
        // Saved by you meanwhile: marked, so undoing all leaves them to you.
        let mut changes = changes;
        if let Some(run) = &self.ai_task {
            for change in &mut changes {
                change.yours_too = run.yours.contains(&change.path);
            }
        }
        let count = changes.len();
        let files = if count == 1 {
            "1 file".to_string()
        } else {
            crate::i18n::t_with("{count} files", &[("count", &count.to_string())])
        };
        let message = match (&result, count) {
            (Ok(summary), 0) => {
                crate::i18n::t_with("The task changed nothing. {summary}", &[("summary", &summary.to_string())])
            }
            (Ok(summary), _) => crate::i18n::t_with(
                "Changed {files}: review them from the status bar. {summary}",
                &[("files", &files.to_string()), ("summary", &summary.to_string())],
            ),
            (Err(error), 0) => error.clone(),
            (Err(error), _) => format!("{error} It changed {files} before stopping: review them from the status bar."),
        };
        // (Said by AI's bubble when it's there; a notice only for a task no one sees.)
        if cx.global::<Settings>().ai.active() == ProviderId::Off {
            self.show_notice(message.trim().to_string(), cx);
        }
        let said = result.as_ref().ok().cloned();
        let outcome = match &result {
            Err(error) if count == 0 => Err(error.clone()),
            _ => Ok(count),
        };
        self.ai_drawer.update(cx, |d, cx| d.task_finished(outcome, said, cx));
        if count == 0 {
            self.ai_task = None;
        } else if let Some(run) = &mut self.ai_task {
            run.state = TaskState::Review(changes);
            run.asking = None;
            run._task = None;
        }
        self.refresh_bubble_review(cx);
        cx.notify();
    }

    pub(super) fn stop_ai_task(&mut self, _: &StopAiTask, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(run) = &self.ai_task {
            run.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(mut child) = run.child.lock().unwrap_or_else(|e| e.into_inner()).take() {
                // (Waited for off the window's thread: a CLI can take a moment to end.)
                std::thread::spawn(move || crate::tools::kill_tree(&mut child));
            }
        }
        cx.notify();
    }

    /// The files the task changed, to open one by one; then keep or undo them all.
    pub(super) fn review_ai_task(&mut self, _: &ReviewAiTask, window: &mut Window, cx: &mut Context<Self>) {
        use crate::palette::{Category, Command, Location, LocationKind};
        let Some(AiTaskRun { state: TaskState::Review(changes), title, .. }) = &self.ai_task else { return };
        let locations = changes
            .iter()
            .map(|c| Location {
                path: c.path.clone(),
                position: lsp_types::Position::default(),
                text: self.roots.display(&c.path),
                kind: LocationKind::FileChange(c.kind, c.added, c.removed),
            })
            .collect();
        let title = format!("✦ {title}");
        self.pending_commands = vec![
            Command {
                category: Category::Ai,
                label: crate::i18n::t("Keep All Changes"),
                english: None,
                action: Box::new(KeepAllTaskChanges),
                keys: None,
            },
            Command {
                category: Category::Ai,
                label: crate::i18n::t("Undo All Changes"),
                english: None,
                action: Box::new(UndoAllTaskChanges),
                keys: None,
            },
        ];
        self.open_locations(title, locations, window, cx);
    }

    /// Opening a file from the review list: it opens with the task's changes to keep or
    /// undo. A deleted file is put back. False when the file isn't part of the task.
    pub(super) fn review_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(AiTaskRun { state: TaskState::Review(changes), .. }) = &mut self.ai_task else { return false };
        let Some(index) = changes.iter().position(|c| c.path == path) else { return false };
        let change = changes[index].clone();
        if change.kind == crate::ai::task::ChangeKind::Deleted {
            let message = match crate::ai::task::undo(&change) {
                Ok(()) => crate::i18n::t_with(
                    "Restored {0}.",
                    &[("0", (change.path.file_name().unwrap_or_default().to_string_lossy()).as_ref())],
                ),
                Err(error) => crate::i18n::t_with("Couldn't restore it: {error}", &[("error", &error.to_string())]),
            };
            changes.remove(index);
            self.show_notice(message, cx);
            self.end_task_if_reviewed(cx);
            return true;
        }
        self.open_file(path.to_path_buf(), window, cx);
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| {
                // The file as it is on disk now, whatever the tab had.
                editor.reload_from_disk(cx);
                editor.start_ai_review(change.before.clone(), cx);
            });
            if !editor.read(cx).in_review() {
                self.file_reviewed(&editor, cx);
            }
        }
        self.refresh_bubble_review(cx);
        true
    }

    /// A task's changes shown in the files themselves, as ⌘I's are: in every changed file
    /// already open (unless you've edited it since), and, the bubble open (you're
    /// watching it), the first one opened too.
    pub(super) fn show_task_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What was shown as it worked: the review takes over, or it ends (nothing left).
        let reviewed: Vec<PathBuf> = match &self.ai_task {
            Some(AiTaskRun { state: TaskState::Review(changes), .. }) => {
                changes.iter().map(|c| c.path.clone()).collect()
            }
            _ => Vec::new(),
        };
        for tab in &self.tabs {
            let editor = tab.editor.read(cx);
            if editor.live_review() && editor.path().is_none_or(|p| !reviewed.iter().any(|r| r == p)) {
                tab.editor.update(cx, |editor, cx| editor.end_review(cx));
            }
        }
        let Some(AiTaskRun { state: TaskState::Review(changes), .. }) = &self.ai_task else { return };
        let changes: Vec<_> =
            changes.iter().filter(|c| c.kind != crate::ai::task::ChangeKind::Deleted).cloned().collect();
        for change in &changes {
            let open: Vec<Entity<Editor>> = self
                .tabs
                .iter()
                .map(|t| t.editor.clone())
                .filter(|e| {
                    let e = e.read(cx);
                    e.path() == Some(change.path.as_path())
                        && (!e.in_review() || e.live_review())
                        && !e.buffer.is_dirty()
                })
                .collect();
            for editor in open {
                editor.update(cx, |editor, cx| {
                    editor.reload_from_disk(cx);
                    editor.start_ai_review(change.before.clone(), cx);
                });
            }
        }
        let shown = self.active_editor().is_some_and(|e| e.read(cx).in_review());
        if !shown
            && self.ai_drawer.read(cx).open
            && let Some(first) = changes.first()
        {
            let path = first.path.clone();
            self.review_file(&path, window, cx);
        }
        // The keys to the code under review, so ⇥ and Esc decide there at once.
        if let Some(editor) = self.active_editor().filter(|e| e.read(cx).in_review()) {
            window.focus(&editor.focus_handle(cx));
        }
        self.refresh_bubble_review(cx);
    }

    /// The next file the task changed, opened at its first change (none left: nothing).
    pub(super) fn review_next_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(AiTaskRun { state: TaskState::Review(changes), .. }) = &self.ai_task else { return };
        let next = changes.iter().find(|c| c.kind != crate::ai::task::ChangeKind::Deleted).map(|c| c.path.clone());
        if let Some(path) = next {
            self.review_file(&path, window, cx);
        }
    }

    /// Files committed whole: their changes were decided, so the changes shown in them
    /// (an AI task's, or the file's own) end, and they leave the task's list.
    pub(super) fn end_reviews_of(&mut self, committed: &[PathBuf], cx: &mut Context<Self>) {
        let editors: Vec<Entity<Editor>> = self
            .tabs
            .iter()
            .map(|tab| tab.editor.clone())
            .filter(|editor| {
                let editor = editor.read(cx);
                editor.in_review() && editor.path().is_some_and(|path| committed.iter().any(|c| c == path))
            })
            .collect();
        for editor in editors {
            editor.update(cx, |editor, cx| editor.end_review(cx));
            self.file_reviewed(&editor, cx);
        }
    }

    /// Every change in a file was kept or undone: it leaves the list.
    pub(super) fn file_reviewed(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else { return };
        if let Some(AiTaskRun { state: TaskState::Review(changes), .. }) = &mut self.ai_task {
            // What was decided goes to disk, as Undo All's does: the task's file is there as
            // it left it until then. A file it added, every line of it undone, goes to the
            // Trash, as Undo All sends it.
            if let Some(change) = changes.iter().find(|c| c.path == path) {
                let (text, dirty) = (editor.read(cx).buffer.to_string(), editor.read(cx).buffer.is_dirty());
                if change.kind == crate::ai::task::ChangeKind::Added && text.is_empty() {
                    if let Err(error) = crate::ai::task::undo(change) {
                        self.show_notice(
                            crate::i18n::t_with(
                                "Couldn't move {0} to the Trash: {error}",
                                &[("0", &(path.display()).to_string()), ("error", &error.to_string())],
                            ),
                            cx,
                        );
                    }
                } else if dirty && text != change.after {
                    editor.update(cx, |editor, cx| editor.save_to_disk(cx));
                }
            }
            if let Some(AiTaskRun { state: TaskState::Review(changes), .. }) = &mut self.ai_task {
                changes.retain(|c| c.path != path);
            }
        }
        self.end_task_if_reviewed(cx);
    }

    fn end_task_if_reviewed(&mut self, cx: &mut Context<Self>) {
        if matches!(&self.ai_task, Some(AiTaskRun { state: TaskState::Review(changes), .. }) if changes.is_empty()) {
            self.ai_task = None;
            self.show_notice("Every change reviewed.".into(), cx);
        }
        self.refresh_bubble_review(cx);
        cx.notify();
    }

    pub(super) fn keep_all_task_changes(&mut self, _: &KeepAllTaskChanges, _: &mut Window, cx: &mut Context<Self>) {
        self.ai_task = None;
        for tab in &self.tabs {
            tab.editor.update(cx, |editor, cx| editor.end_review(cx));
        }
        self.refresh_bubble_review(cx);
        self.show_notice("Kept every change.".into(), cx);
    }

    /// Every file back as it was before the task (an added file goes to the Trash).
    pub(super) fn undo_all_task_changes(&mut self, _: &UndoAllTaskChanges, _: &mut Window, cx: &mut Context<Self>) {
        let Some(AiTaskRun { state: TaskState::Review(changes), .. }) = self.ai_task.take() else { return };
        let mut failed = Vec::new();
        let mut left = Vec::new();
        for change in &changes {
            let open = self.tabs.iter().find(|t| t.editor.read(cx).path() == Some(change.path.as_path()));
            // Yours too (saved during the task), or changed since it ended: not the task's
            // to take back. Left for you to review.
            let now = match open {
                Some(tab) => Some(tab.editor.read(cx).buffer.to_string()),
                None => std::fs::read_to_string(&change.path).ok(),
            };
            let as_left = match change.kind {
                crate::ai::task::ChangeKind::Deleted => !change.path.exists(),
                _ => now.as_deref() == Some(change.after.as_str()),
            };
            if change.yours_too || !as_left {
                left.push(change.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()));
                continue;
            }
            match (open.map(|t| t.editor.clone()), change.kind) {
                // An open file goes back in its editor too (one undo step), then to disk.
                (Some(editor), crate::ai::task::ChangeKind::Changed) => {
                    editor.update(cx, |editor, cx| {
                        editor.end_review(cx);
                        let all = 0..editor.buffer.len_chars();
                        editor.apply_char_edits(vec![(all, change.before.clone())], cx);
                        editor.save_to_disk(cx);
                    });
                }
                _ => {
                    if let Err(error) = crate::ai::task::undo(change) {
                        failed.push(format!("{}: {error}", change.path.display()));
                    }
                }
            }
        }
        let message = match (failed.is_empty(), left.is_empty()) {
            (true, true) => "Every file is back as it was before the task.".to_string(),
            (true, false) => crate::i18n::t_with(
                "Undone, except {0}: you edited them too, so they're left as they are.",
                &[("0", &(left.join(", ")).to_string())],
            ),
            (false, _) => {
                crate::i18n::t_with("Couldn't undo everything: {0}", &[("0", &(failed.join("; ")).to_string())])
            }
        };
        self.refresh_bubble_review(cx);
        self.show_notice(message, cx);
        cx.notify();
    }

    fn use_ai(&mut self, provider: ProviderId, cx: &mut Context<Self>) {
        // (Choosing where answers come from is wanting AI.)
        settings::update(cx, |s| {
            s.ai.provider = provider;
            s.ai.enabled = true;
        });
        let hint = if provider.uses_api_key() && crate::ai::known_key(provider) == Some(false) {
            " Add a key with “AI: Set API Key”."
        } else {
            ""
        };
        let hint = match provider {
            // (Said each time it's chosen: it's the person's account at stake.)
            ProviderId::Antigravity => {
                " Google's FAQ says using Antigravity from other apps isn't supported on personal plans: see Settings → AI."
            }
            _ if provider.is_cli() && crate::ai::install_hint(provider).is_some() => {
                match provider.acp_agent(&cx.global::<Settings>().ai).and_then(|a| crate::ai::find_cli(&a.program)) {
                    None if provider.is_acp() => " It isn't installed yet: see Settings → AI.",
                    _ => hint,
                }
            }
            _ => hint,
        };
        self.show_notice(
            crate::i18n::t_with("AI answers now come from {0}.{hint}", &[("0", (provider.label())), ("hint", hint)]),
            cx,
        );
    }

    pub(super) fn use_antigravity(&mut self, _: &UseAntigravity, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::Antigravity, cx);
    }

    pub(super) fn use_nvidia(&mut self, _: &UseNvidia, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::Nvidia, cx);
    }

    pub(super) fn use_ollama(&mut self, _: &UseOllama, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::Ollama, cx);
    }

    pub(super) fn use_openai_compatible(&mut self, _: &UseOpenAiCompatible, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::OpenaiCompatible, cx);
    }

    pub(super) fn use_claude_api(&mut self, _: &UseClaudeApi, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::Claude, cx);
    }

    pub(super) fn use_claude_code(&mut self, _: &UseClaudeCode, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::ClaudeCode, cx);
    }

    pub(super) fn use_codex(&mut self, _: &UseCodex, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::Codex, cx);
    }

    pub(super) fn use_mistral(&mut self, _: &UseMistral, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::Mistral, cx);
    }

    pub(super) fn use_groq(&mut self, _: &UseGroq, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::Groq, cx);
    }

    pub(super) fn use_gemini(&mut self, _: &UseGemini, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::Gemini, cx);
    }

    pub(super) fn use_open_router(&mut self, _: &UseOpenRouter, _: &mut Window, cx: &mut Context<Self>) {
        self.use_ai(ProviderId::OpenRouter, cx);
    }

    pub(super) fn turn_off_ai(&mut self, _: &TurnOffAi, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.ai.provider = ProviderId::Off);
        self.show_notice("AI is off. Nothing AI-related will appear.".into(), cx);
    }

    pub(super) fn set_api_key(&mut self, _: &SetApiKey, window: &mut Window, cx: &mut Context<Self>) {
        let provider = cx.global::<Settings>().ai.provider;
        self.ask_for_key(provider, window, cx);
    }

    /// A file's notes, from the project's, on their lines as the file is now.
    pub(super) fn give_notes(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else { return };
        let Some(root) = self.roots.root_of(&path).map(Path::to_path_buf) else { return };
        let Some(relative) = crate::code_notes::relative(&root, &path) else { return };
        let notes = crate::code_notes::load(&root);
        if !notes.iter().any(|n| n.path == relative) {
            return;
        }
        let text = editor.read(cx).buffer.to_string();
        let lines: Vec<&str> = text.lines().collect();
        let on_lines: Vec<crate::editor::LineNote> = notes
            .iter()
            .filter(|n| n.path == relative)
            .map(|n| crate::editor::LineNote {
                id: n.id,
                line: crate::code_notes::find_line(n, &lines),
                text: n.text.clone(),
                by_ai: n.by_ai,
            })
            .collect();
        editor.update(cx, |editor, cx| editor.set_line_notes(on_lines, cx));
    }

    /// A file's notes as its editor has them now, kept with the project's (each with its
    /// line's text, to find it again), and its other copy given them too.
    pub(super) fn keep_notes(&mut self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let (path, on_lines, text) = {
            let e = editor.read(cx);
            let Some(path) = e.path().map(Path::to_path_buf) else { return };
            (path, e.line_notes().to_vec(), e.buffer.to_string())
        };
        let Some(root) = self.roots.root_of(&path).map(Path::to_path_buf) else { return };
        let Some(relative) = crate::code_notes::relative(&root, &path) else { return };
        let mut notes = crate::code_notes::load(&root);
        let created: std::collections::HashMap<u64, (u64, bool)> =
            notes.iter().filter(|n| n.path == relative).map(|n| (n.id, (n.created, n.review))).collect();
        notes.retain(|n| n.path != relative);
        let lines: Vec<&str> = text.lines().collect();
        notes.extend(on_lines.iter().map(|n| crate::code_notes::CodeNote {
            id: n.id,
            path: relative.clone(),
            line: n.line,
            anchor: lines.get(n.line).map_or(String::new(), |l| l.trim().to_string()),
            text: n.text.clone(),
            by_ai: n.by_ai,
            review: created.get(&n.id).is_some_and(|(_, review)| *review),
            created: created.get(&n.id).map_or_else(crate::code_notes::now, |(when, _)| *when),
        }));
        crate::code_notes::save(&root, &notes);
        for tab in &self.tabs {
            if tab.editor != *editor && tab.editor.read(cx).path() == Some(path.as_path()) {
                let twin_notes = on_lines.clone();
                tab.editor.update(cx, |twin, cx| twin.set_line_notes(twin_notes, cx));
            }
        }
    }

    /// Review: the changes about to be committed, read by AI, which leaves a note on each
    /// line it has doubts about (bugs, missed cases), never a change. A new review of a file
    /// replaces its notes from the last one.
    pub(super) fn review_with_ai(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return self.show_notice("Nothing to review: no changes are selected.".into(), cx);
        }
        let settings = cx.global::<Settings>().ai.clone();
        let root = self.repo.root.clone();
        let Some(project) = self.roots.root_of(&root).map(Path::to_path_buf).or_else(|| Some(root.clone())) else {
            return;
        };
        const REVIEWING: &str = "Reviewing the changes…";
        self.show_notice(REVIEWING.into(), cx);
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            let diff_root = root.clone();
            let review_files = files.clone();
            let diff = cx
                .background_executor()
                .spawn(async move {
                    // (A file that holds secrets isn't sent: `.env`, a key.)
                    let changes: Vec<(String, Option<String>, Option<String>)> = review_files
                        .iter()
                        .filter(|path| !crate::ai::context::holds_secrets(path))
                        .map(|path| {
                            let encoding = crate::encoding::read(path).map(|(_, e)| e).unwrap_or_default();
                            let name = path.strip_prefix(&diff_root).unwrap_or(path).display().to_string();
                            let before = git::committed_text(path, encoding);
                            let after = crate::encoding::read(path).ok().map(|(text, _)| text);
                            (name, before, after)
                        })
                        .collect();
                    changes_as_diff(&changes, REVIEW_DIFF_CHARS)
                })
                .await;
            let prompt = crate::ai::Prompt {
                system:
                    "You review a change to code before it's committed, as a careful colleague would. Look only for \
                         real problems in the lines added or changed: bugs, cases not handled, wrong behaviour, data \
                         loss, security issues, a mismatch with code around it. Not style, naming or taste. For each \
                         problem, reply with one line of JSON: {\"file\": \"the path after b/\", \"line\": the line \
                         number in the new file, \"code\": \"that line exactly as written\", \"note\": \"one or two \
                         short plain sentences: what's wrong and why\"}. At most 8 lines, the most important first. No \
                         emoji, no markdown, nothing else. If there's nothing worth pointing out, reply with nothing."
                        .into(),
                user: diff,
                max_tokens: Some(2000),
                ..Default::default()
            };
            let mut events = crate::ai::stream(settings, prompt);
            let mut answer = String::new();
            while let Some(event) = events.next().await {
                match event {
                    crate::ai::AiEvent::Text(chunk) => answer.push_str(&chunk),
                    crate::ai::AiEvent::Step(_) | crate::ai::AiEvent::Ran(_) | crate::ai::AiEvent::Wanted(_) => {}
                    crate::ai::AiEvent::Done => break,
                    crate::ai::AiEvent::Failed(error) => {
                        this.update(cx, |this, cx| {
                            this.show_notice(
                                crate::i18n::t_with("Couldn't review: {error}", &[("error", &error.to_string())]),
                                cx,
                            )
                        })
                        .ok();
                        return;
                    }
                }
            }
            this.update(cx, |this, cx| {
                let found = review_findings(&answer);
                let mut notes = crate::code_notes::load(&project);
                // The last review of these files gives way to this one.
                let reviewed: Vec<String> =
                    files.iter().filter_map(|f| crate::code_notes::relative(&project, f)).collect();
                notes.retain(|n| !(n.review && reviewed.contains(&n.path)));
                let mut left = 0;
                for (file, line, code, note) in found {
                    let path = root.join(&file);
                    let Some(relative) = crate::code_notes::relative(&project, &path) else { continue };
                    if !reviewed.contains(&relative) {
                        continue;
                    }
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    let lines: Vec<&str> = text.lines().collect();
                    let mut placed = crate::code_notes::CodeNote {
                        id: crate::code_notes::new_id() + left as u64,
                        path: relative,
                        line: line.saturating_sub(1),
                        anchor: code.trim().to_string(),
                        text: note,
                        by_ai: true,
                        review: true,
                        created: crate::code_notes::now(),
                    };
                    placed.line = crate::code_notes::find_line(&placed, &lines);
                    placed.anchor = lines.get(placed.line).map_or(String::new(), |l| l.trim().to_string());
                    notes.push(placed);
                    left += 1;
                }
                crate::code_notes::save(&project, &notes);
                // The open files show them now.
                let editors: Vec<Entity<Editor>> = this.tabs.iter().map(|t| t.editor.clone()).collect();
                for editor in &editors {
                    this.give_notes(editor, cx);
                }
                let message = match left {
                    0 => "Reviewed: nothing worth pointing out in these changes.".to_string(),
                    1 => "Reviewed: 1 note on the changes (Notes… lists it).".to_string(),
                    n => crate::i18n::t_with(
                        "Reviewed: {n} notes on the changes (Notes… lists them).",
                        &[("n", &n.to_string())],
                    ),
                };
                this.show_notice(message, cx);
            })
            .ok();
        })
        .detach();
    }

    /// The terminal's last command that went wrong, explained by AI in a card over it.
    pub(super) fn explain_terminal_error(
        &mut self,
        _: &ExplainTerminalError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = self.terminal().cloned() else { return };
        if !self.terminal_panel.open.on {
            self.terminal_panel.open.set(true, TERMINAL_SLIDE, TERMINAL_SLIDE);
        }
        window.focus(&terminal.focus_handle(cx));
        terminal.update(cx, |terminal, cx| terminal.explain(cx));
        cx.notify();
    }

    pub(super) fn explain_test_failure(&mut self, _: &ExplainTestFailure, window: &mut Window, cx: &mut Context<Self>) {
        let failed: Vec<(PathBuf, String, usize)> = self
            .tests_panel
            .found
            .iter()
            .flat_map(|files| files.iter())
            .flat_map(|f| f.tests.iter().map(move |t| (f.path.clone(), t.id.clone(), t.line)))
            .filter(|(path, id, _)| {
                self.tests_panel.status.get(&(path.clone(), id.clone())) == Some(&TestStatus::Failed)
            })
            .collect();
        let here = self.active_editor().and_then(|e| {
            let e = e.read(cx);
            Some((e.path()?.to_path_buf(), e.caret_point().0))
        });
        // The one at the cursor: the failed test that starts last before it, in this file.
        let at_cursor = here.as_ref().and_then(|(path, line)| {
            failed.iter().filter(|(p, _, l)| p == path && l <= line).max_by_key(|(_, _, l)| *l)
        });
        let Some((path, id, line)) = at_cursor.or(failed.first()).cloned() else {
            return self.show_notice("No test failed in the last run.".into(), cx);
        };
        let output = failure_output(self.tests_panel.failed_run.as_deref().unwrap_or_default(), &id);
        self.open_file(path.clone(), window, cx);
        if let Some(editor) = self.active_editor().filter(|e| e.read(cx).path() == Some(path.as_path())).cloned() {
            editor.update(cx, |editor, cx| editor.explain_failure(line, output, window, cx));
        }
    }

    /// Notes…: every note on the project's code, to go to.
    pub(super) fn show_notes(&mut self, _: &ShowNotes, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows: Vec<crate::palette::Location> = Vec::new();
        for root in self.roots.all().to_vec() {
            for note in crate::code_notes::load(&root) {
                let path = note.path.split('/').fold(root.clone(), |p, part| p.join(part));
                let by = if note.by_ai { "AI: " } else { "" };
                let first = note.text.lines().next().unwrap_or_default();
                rows.push(crate::palette::Location {
                    path,
                    position: lsp_types::Position::new(note.line as u32, 0),
                    text: format!("{by}{first}"),
                    kind: crate::palette::LocationKind::Reference,
                });
            }
        }
        if rows.is_empty() {
            let keys = ui::keys(&crate::editor::AddNote, "⌥⌘N", cx);
            return self.show_notice(
                crate::i18n::t_with(
                    "No notes yet: {keys} writes one on the cursor's line.",
                    &[("keys", &keys.to_string())],
                ),
                cx,
            );
        }
        rows.sort_by(|a, b| (&a.path, a.position.line).cmp(&(&b.path, b.position.line)));
        self.open_locations("Notes".into(), rows, window, cx);
    }

    pub(super) fn show_ai_usage(&mut self, _: &ShowAiUsage, _: &mut Window, cx: &mut Context<Self>) {
        use crate::ai::usage::short;
        let month = crate::ai::usage::this_months();
        let last = crate::ai::usage::last().map_or(String::new(), |u| {
            let cached = if u.cached > 0 { format!(" ({} from cache)", short(u.cached)) } else { String::new() };
            format!(" Last request: {} read{cached}, {} written.", short(u.input), short(u.output))
        });
        let limit =
            cx.global::<Settings>().ai.monthly_token_limit.map_or(String::new(), |l| format!(" Limit: {}.", short(l)));
        self.show_notice(
            crate::i18n::t_with(
                "This month: {0} tokens in {1} requests ({2} from cache).{last}{limit}",
                &[
                    ("0", &(short(month.usage.total())).to_string()),
                    ("1", &month.requests.to_string()),
                    ("2", &(short(month.usage.cached)).to_string()),
                    ("last", &last.to_string()),
                    ("limit", &limit.to_string()),
                ],
            ),
            cx,
        );
    }

    pub(super) fn set_suggestions_key(&mut self, _: &SetSuggestionsKey, window: &mut Window, cx: &mut Context<Self>) {
        let provider = cx.global::<Settings>().ai.suggestion_provider();
        self.ask_for_key(provider, window, cx);
    }

    /// Suggestions wanted, answers from a command line tool (seconds to start, too slow
    /// for them), and nothing said yet about where suggestions come from: Settings, there,
    /// once a session.
    pub(super) fn ask_where_suggestions_come_from(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ai = &cx.global::<Settings>().ai;
        if self.asked_suggestions || self.welcome.is_some() || !ai.suggestions_unchosen() {
            return;
        }
        self.asked_suggestions = true;
        let tool = ai.provider.label();
        // Names only until something else is picked: what it was, and asked only this once.
        settings::update(cx, |s| s.ai.suggestions = Some(ProviderId::Off));
        // Settings, showing just that choice.
        self.open_settings_at(Some(Section::Ai), window, cx);
        if let Some((panel, _)) = &self.settings_panel {
            panel.update(cx, |panel, cx| panel.search_for("suggestions", cx));
        }
        self.show_notice(
            crate::i18n::t_with(
                "{tool} is too slow for suggestions as you type: choose where they come from.",
                &[("tool", tool)],
            ),
            cx,
        );
    }
}
