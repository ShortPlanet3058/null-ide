//! The project's files watched: ignore rules, the file index, changes made outside Null.

use super::*;

/// The project's files watched: the watcher, the index of files and its updates, and the ignore rules.
pub(super) struct Watching {
    /// Watches the project folder so the tree and open files follow changes made elsewhere.
    pub(super) _watcher: Option<Box<dyn notify::Watcher + Send>>,
    /// The watcher being made, off the window's thread (see `watch_here`).
    pub(super) _watcher_made: Option<Task<()>>,
    pub(super) task: Option<Task<()>>,
    pub(super) index_task: Option<Task<()>>,
    pub(super) reindex_task: Option<Task<()>>,
    /// Changed source files waiting to be read again.
    pub(super) reindex_pending: HashSet<PathBuf>,
    /// What the project's .gitignore leaves out of the index.
    /// Each folder's `.gitignore`: what changes there needn't be indexed or reported.
    pub(super) ignore_rules: Vec<(PathBuf, ignore::gitignore::Gitignore)>,
}

impl Workspace {
    /// Each folder's `.gitignore`, read again.
    pub(super) fn read_ignore_rules(&mut self) {
        self.watching.ignore_rules =
            self.roots.all().iter().map(|r| (r.clone(), crate::project_index::ignore_rules(r))).collect();
    }

    /// Whether git ignores `path` (in the folder it's in; outside them all, not).
    pub(super) fn ignored(&self, path: &Path) -> bool {
        let Some(root) = self.roots.root_of(path) else { return false };
        self.watching
            .ignore_rules
            .iter()
            .find(|(r, _)| r == root)
            .is_some_and(|(r, rules)| crate::project_index::is_ignored(rules, r, path))
    }

    /// Finds what the project defines, for suggestions, without slowing anything down.
    pub(super) fn build_index(&mut self, cx: &mut Context<Self>) {
        let root = self.roots.primary().to_path_buf();
        let roots = self.roots.all().to_vec();
        cx.set_global(crate::project_index::ProjectContext { root, ..Default::default() });
        self.watching.index_task = Some(cx.spawn(async move |this, cx| {
            // (Every folder of the window's, one after the other.)
            let definitions = cx
                .background_executor()
                .spawn(async move { roots.iter().flat_map(|r| crate::project_index::index(r)).collect::<Vec<_>>() })
                .await;
            this.update(cx, |this, cx| {
                cx.global_mut::<crate::project_index::ProjectContext>().definitions = std::sync::Arc::new(definitions);
                // Done: "still reading" no longer applies.
                this.watching.index_task = None;
            })
            .ok();
        }));
    }

    /// Re-reads the definitions of source files that changed, leaving out ignored ones
    /// (a build writing into `target/`, an install filling `node_modules`). Changes that
    /// arrive while a batch is being read wait for it, so none are lost.
    fn reindex(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if !cx.has_global::<crate::project_index::ProjectContext>() {
            return;
        }
        if paths.iter().any(|p| p.file_name().is_some_and(|n| n == ".gitignore" || n == "exclude")) {
            self.read_ignore_rules();
        }
        let wanted: Vec<PathBuf> =
            paths.iter().filter(|p| crate::project_index::is_source(p) && !self.ignored(p)).cloned().collect();
        self.watching.reindex_pending.extend(wanted);
        if self.watching.reindex_pending.is_empty() || self.watching.reindex_task.is_some() {
            return;
        }
        self.watching.reindex_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some((changed, current))) = this.update(cx, |this, cx| {
                    if this.watching.reindex_pending.is_empty() {
                        this.watching.reindex_task = None;
                        return None;
                    }
                    let changed = std::mem::take(&mut this.watching.reindex_pending);
                    Some((changed, cx.global::<crate::project_index::ProjectContext>().definitions.clone()))
                }) else {
                    return;
                };
                let updated = cx
                    .background_executor()
                    .spawn(async move {
                        let mut definitions: Vec<_> =
                            current.iter().filter(|d| !changed.contains(&d.path)).cloned().collect();
                        for path in &changed {
                            if let Ok((text, _)) = crate::encoding::read(path) {
                                definitions.extend(crate::project_index::definitions_in(path, &text));
                            }
                        }
                        definitions
                    })
                    .await;
                cx.update(|cx| {
                    cx.global_mut::<crate::project_index::ProjectContext>().definitions = std::sync::Arc::new(updated)
                })
                .ok();
            }
        }));
    }

    /// Tells suggestions which other files are open, most recently used first.
    pub(super) fn share_open_files(&mut self, cx: &mut Context<Self>) {
        const OPEN_FILES: usize = 3;
        const OPEN_FILE_CHARS: usize = 3_000;
        let active = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        let open: Vec<(PathBuf, String)> = self
            .recent_files
            .iter()
            .filter(|p| Some(*p) != active.as_ref())
            .filter_map(|p| {
                let tab = self.tabs.iter().find(|t| t.editor.read(cx).path() == Some(p.as_path()))?;
                // Its beginning, read from the rope (not a copy of the whole file first).
                let text: String = tab.editor.read(cx).buffer.rope().chars().take(OPEN_FILE_CHARS).collect();
                Some((p.clone(), text))
            })
            .take(OPEN_FILES)
            .collect();
        if cx.has_global::<crate::project_index::ProjectContext>() {
            cx.global_mut::<crate::project_index::ProjectContext>().open_files = open;
        }
    }

    /// Watches every folder of the window again (one added or removed).
    pub(super) fn watch_roots(&mut self, cx: &mut Context<Self>) {
        self.watch(self.roots.primary().to_path_buf(), cx);
    }

    /// Watches the project folder (and the window's others); changes made elsewhere
    /// (terminal, git, other apps) show up in the tree and in open files.
    pub(super) fn watch(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Vec<PathBuf>>();
        if let Some(server) = crate::remote::of(&root) {
            self.watching._watcher = None;
            self.watch_server(server.host, tx);
        } else {
            self.watch_here(root, tx, cx);
        }
        self.watching.task = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(first) = rx.next().await {
                // Changes come in bursts (a build, a checkout): wait for it to settle.
                cx.background_executor().timer(Duration::from_millis(150)).await;
                let mut paths = first;
                while let Ok(more) = rx.try_recv() {
                    paths.extend(more);
                }
                paths.sort();
                paths.dedup();
                if this.update(cx, |this, cx| this.files_changed(paths, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// The window's folders on a server: what changed there looked for every few seconds,
    /// on a thread of its own (until the watch is replaced: nobody listening).
    fn watch_server(&mut self, host: String, tx: futures::channel::mpsc::UnboundedSender<Vec<PathBuf>>) {
        let folders: Vec<String> = self
            .roots
            .all()
            .iter()
            .filter_map(|r| crate::remote::of(r))
            .filter(|r| r.host == host)
            .map(|r| r.path)
            .collect();
        let stamp = format!(
            "/tmp/null-watch-{:x}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
        );
        std::thread::Builder::new()
            .name("ssh-watch".into())
            .spawn(move || {
                while !tx.is_closed() {
                    if let Ok(changed) = crate::remote::changed_since(&host, &folders, &stamp)
                        && !changed.is_empty()
                    {
                        let paths: Vec<PathBuf> = changed.iter().map(|p| crate::remote::path(&host, p)).collect();
                        for path in &paths {
                            crate::project_fs::forget(path);
                        }
                        if tx.unbounded_send(paths).is_err() {
                            break;
                        }
                    }
                    std::thread::sleep(Duration::from_secs(3));
                }
            })
            .ok();
    }

    /// The window's folders on this computer: the system tells of changes.
    /// The window's folders here, watched. Made on a thread of its own: watching a folder
    /// goes through all of it first on Linux (a home folder, a link to `/`: minutes), and
    /// the window was waiting on it before its first frame. Given to the window once made,
    /// unless the window watches something else by then.
    pub(super) fn watch_here(
        &mut self,
        root: PathBuf,
        tx: futures::channel::mpsc::UnboundedSender<Vec<PathBuf>>,
        cx: &mut Context<Self>,
    ) {
        self.watching._watcher = None;
        // (The window's other folders, on the same watcher; a server's aren't its to watch.)
        let others: Vec<PathBuf> =
            self.roots.all().iter().filter(|r| **r != root && !crate::remote::is_remote(r)).cloned().collect();
        let (made, watcher) = futures::channel::oneshot::channel();
        std::thread::Builder::new()
            .name("watching".into())
            .spawn(move || {
                if let Some(watcher) = Self::watcher(&root, &others, tx) {
                    made.send(watcher).ok();
                }
            })
            .ok();
        self.watching._watcher_made = Some(cx.spawn(async move |this, cx| {
            if let Ok(watcher) = watcher.await {
                this.update(cx, |this, _| this.watching._watcher = Some(watcher)).ok();
            }
        }));
    }

    pub(super) fn watcher(
        root: &Path,
        others: &[PathBuf],
        tx: futures::channel::mpsc::UnboundedSender<Vec<PathBuf>>,
    ) -> Option<Box<dyn notify::Watcher + Send>> {
        let handler = move |result: notify::Result<notify::Event>| {
            if let Ok(event) = result
                && !matches!(event.kind, notify::EventKind::Access(_))
            {
                tx.unbounded_send(event.paths).ok();
            }
        };
        // A folder inside WSL: Windows isn't told of changes there, so they're looked for
        // every couple of seconds instead.
        let watcher: notify::Result<Box<dyn notify::Watcher + Send>> = if crate::wsl::is_wsl(root) {
            let config = notify::Config::default().with_poll_interval(Duration::from_secs(2));
            notify::PollWatcher::new(handler, config).map(|w| Box::new(w) as Box<dyn notify::Watcher + Send>)
        } else {
            notify::recommended_watcher(handler).map(|w| Box::new(w) as Box<dyn notify::Watcher + Send>)
        };
        let mut watcher = watcher.ok()?;
        watcher.watch(root, notify::RecursiveMode::Recursive).ok()?;
        for other in others {
            watcher.watch(other, notify::RecursiveMode::Recursive).ok();
        }
        Some(watcher)
    }

    pub(super) fn files_changed(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let git_changed = paths.iter().any(|p| git::is_state_change(p));
        let visible: Vec<PathBuf> =
            paths.into_iter().filter(|p| !p.components().any(|c| c.as_os_str() == ".git")).collect();
        self.tree.update(cx, |tree, cx| tree.refresh(&visible, cx));
        self.reindex(&visible, cx);
        // The project's settings, changed (by hand, by another app): in use as they are now.
        let root = self.roots.primary().to_path_buf();
        // (Only when they're the ones in use: another window's in front, they wait for this one.)
        // An environment made or removed (`python -m venv .venv`): known from now.
        // (Or Poetry's, kept outside: known again when the project's Poetry files change.)
        if visible.iter().any(|p| crate::python_env::may_change(self.roots.root_for(p), p)) {
            self.python_env_changed(cx);
        }
        let settings_changed = visible.contains(&crate::settings::project_file(&root))
            || visible.contains(&crate::settings::vscode_file(&root));
        if settings_changed && crate::settings::project_in_use(&root) {
            crate::settings::use_project(&root, cx);
        }
        let changed: HashSet<&PathBuf> = visible.iter().collect();
        // A task at work: what it changed so far, shown in the files open (not one you're
        // editing: yours stays as you have it).
        let before = match &self.ai_task {
            Some(AiTaskRun { state: TaskState::Running, before: Some(before), .. }) => Some(before.clone()),
            _ => None,
        };
        for tab in &self.tabs {
            let Some(path) = tab.editor.read(cx).path().map(Path::to_path_buf) else { continue };
            if changed.contains(&path) {
                tab.editor.update(cx, |editor, cx| {
                    editor.reload_from_disk(cx);
                    if let Some(was) = before.as_ref().and_then(|b| b.before(&path))
                        && !editor.buffer.is_dirty()
                    {
                        editor.show_live_changes(was.to_string(), cx);
                    }
                });
            } else if visible.iter().any(|v| path.starts_with(v)) {
                // Its folder changed (deleted, renamed): only whether the file is still there.
                tab.editor.update(cx, |editor, cx| editor.check_missing(cx));
            }
        }
        // What git counts: ignored files (a build's output, node_modules) change nothing it
        // says, unless git has them all the same (added by force: one it lists, or one open).
        let open: HashSet<PathBuf> =
            self.tabs.iter().filter_map(|t| t.editor.read(cx).path().map(Path::to_path_buf)).collect();
        let counted: Vec<PathBuf> = visible
            .iter()
            .filter(|p| {
                !self.ignored(p) || open.contains(*p) || self.repo.status.iter().any(|(listed, _)| listed == *p)
            })
            .cloned()
            .collect();
        // Moves among ignored files too: a tab open on one follows it.
        self.follow_moves(&visible, cx);
        cx.notify();
        if git_changed {
            self.refresh_git(cx);
        } else if !counted.is_empty() {
            self.refresh_git_status_for_changes(cx);
        }
    }
}
