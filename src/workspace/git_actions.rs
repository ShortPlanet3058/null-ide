//! Git: status, commits, branches, changes set aside, fetch/pull/push, merges and rebases.

use super::*;

/// The repository the files are in: its folder, each file's status, the branch and how far it is from its remote, and a merge or rebase under way.
pub(super) struct Repo {
    /// The folder whose repository git acts on: the Git panel, the branch in the status
    /// bar, commit, push… With several folders, the one of the file at hand (or picked).
    pub(super) root: PathBuf,
    /// What git says changed since the last commit, and the task reading it.
    pub(super) status: Vec<(PathBuf, git::FileStatus)>,
    pub(super) status_task: Option<Task<()>>,
    /// When git's status was last asked (see `refresh_git_status`).
    pub(super) status_at: Instant,
    /// The list of changes is open: opening a file from it shows its changes.
    pub(super) listing: bool,
    /// The current git branch of the project, if it's a repository.
    pub(super) branch: Option<String>,
    /// Commits to push and to pull, against the branch's upstream as last fetched.
    pub(super) sync: Option<(usize, usize)>,
    pub(super) branch_task: Option<Task<()>>,
    /// A merge (rebase, cherry-pick, revert) git is waiting in, and the files in it with
    /// conflicts left.
    pub(super) joining: Option<git::JoiningState>,
    pub(super) to_settle: Vec<PathBuf>,
}

impl Workspace {
    /// Re-reads the branch and every open file's committed version.
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let root = self.repo.root.clone();
        self.repo.branch_task = Some(cx.spawn(async move |this, cx| {
            let branch = cx.background_executor().spawn(async move { git::current_branch(&root) }).await;
            this.update(cx, |this, cx| {
                this.repo.branch = branch;
                cx.notify();
            })
            .ok();
        }));
        for tab in &self.tabs {
            tab.editor.update(cx, |editor, cx| editor.reload_git_base(cx));
        }
        self.refresh_git_status(cx);
    }

    /// Asks git what changed (off the main thread), for the tree and the status bar.
    pub(super) fn refresh_git_status(&mut self, cx: &mut Context<Self>) {
        self.refresh_git_status_after(Duration::from_millis(120), cx);
    }

    /// Files changed on disk: git's status again, but no more than about once a second
    /// while they keep changing (a build): each is a few git processes. (After Null's own
    /// git actions it's at once: what's shown next depends on it.)
    pub(super) fn refresh_git_status_for_changes(&mut self, cx: &mut Context<Self>) {
        let since = self.repo.status_at.elapsed();
        let wait = Duration::from_millis(120).max(Duration::from_secs(1).saturating_sub(since));
        self.refresh_git_status_after(wait, cx);
    }

    fn refresh_git_status_after(&mut self, wait: Duration, cx: &mut Context<Self>) {
        let root = self.repo.root.clone();
        // (Every folder's changes, for the files' marks and the count; the rest, the
        // repository git acts on.)
        let others: Vec<PathBuf> = self.roots.all().iter().filter(|r| **r != root).cloned().collect();
        self.repo.status_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, _| this.repo.status_at = Instant::now()).ok();
            let (changed, sync, joining, to_settle) = cx
                .background_executor()
                .spawn(async move {
                    let mut changed = git::status(&root);
                    // (Each folder's own: `git status -- .` keeps them apart.)
                    for other in &others {
                        changed.extend(git::status(other));
                    }
                    let joining = git::joining(&root);
                    // (Conflicted in git's index, and markers still in the file.)
                    let mut to_settle: Vec<PathBuf> = changed
                        .iter()
                        .filter(|(path, status)| *status == git::FileStatus::Conflicted && git::still_marked(path))
                        .map(|(path, _)| path.clone())
                        .collect();
                    // (And those with no markers, still to be decided.)
                    if joining.is_some() {
                        for (path, _) in git::undecided(&root) {
                            if !to_settle.contains(&path) {
                                to_settle.push(path);
                            }
                        }
                    }
                    (changed, git::ahead_behind(&root), joining, to_settle)
                })
                .await;
            this.update(cx, |this, cx| {
                this.repo.joining = joining;
                this.repo.to_settle = to_settle;
                this.tree.update(cx, |tree, cx| tree.set_git_status(changed.clone(), cx));
                this.repo.status = changed;
                this.repo.sync = sync;
                // (Read again only while it shows: each file's changes are compared.)
                if this.sidebar_git {
                    this.git_view.update(cx, |view, cx| view.refresh(cx));
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// What changed in the folder git acts on (with several folders, the others' changes
    /// are theirs: not committed, discarded or set aside from here).
    fn repo_changes(&self) -> Vec<(PathBuf, git::FileStatus)> {
        if !self.roots.several() {
            return self.repo.status.clone();
        }
        self.repo.status.iter().filter(|(p, _)| self.roots.root_for(p) == self.repo.root).cloned().collect()
    }

    /// Git acts on `root`'s repository from now on (the Git panel shows it).
    pub(super) fn set_git_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.repo.root == root {
            return;
        }
        self.repo.root = root.clone();
        self.drop_pages(cx);
        self.git_view.update(cx, |view, cx| view.set_root(root, cx));
        self.refresh_git(cx);
    }

    /// With several folders: git follows the file at hand to its folder's repository.
    pub(super) fn follow_git_root(&mut self, cx: &mut Context<Self>) {
        if !self.roots.several() {
            return;
        }
        let path = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        if let Some(root) = path.and_then(|p| self.roots.root_of(&p).map(Path::to_path_buf)) {
            self.set_git_root(root, cx);
        }
    }

    /// ⌃⇧G: the Git view, with the files changed since the last commit (each opens with
    /// its changes, to keep or discard).
    pub(super) fn review_changes(&mut self, _: &ReviewChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.show_changes(&ShowChanges, window, cx);
    }

    /// The Git sidebar tab clicked: the Git view as it was left (its tab kept).
    pub(super) fn show_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_git = true;
        self.sidebar_tests = false;
        self.sidebar_search.set(false, SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        settings::update(cx, |s| s.sidebar_visible = true);
        self.leave_hidden_focus(window, cx);
        self.git_view.update(cx, |view, cx| view.refresh(cx));
        cx.notify();
    }

    /// From the changes list: the file opens with its changes since the last commit, to
    /// keep or revert one by one. A deleted file is restored.
    pub(super) fn review_git_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(&(_, status)) = self.repo.status.iter().find(|(p, _)| p == path) else { return false };
        if status == git::FileStatus::Deleted {
            let root = self.roots.root_for(path).to_path_buf();
            let message = match git::revert(&root, path, status) {
                Ok(()) => crate::i18n::t_with(
                    "Restored {0}.",
                    &[("0", (path.file_name().unwrap_or_default().to_string_lossy()).as_ref())],
                ),
                Err(error) => crate::i18n::t_with("Couldn't restore it: {error}", &[("error", &error.to_string())]),
            };
            self.show_notice(message, cx);
            self.refresh_git_status(cx);
            return true;
        }
        let encoding = crate::encoding::read(path).map(|(_, e)| e).unwrap_or_default();
        let before = git::committed_text(path, encoding).unwrap_or_default();
        self.open_file(path.to_path_buf(), window, cx);
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |editor, cx| editor.start_review(before, cx));
        }
        true
    }

    /// The Git view's changes with the keyboard in their message (once it shows: with
    /// nothing changed there's no message to write).
    pub(super) fn commit_all(&mut self, _: &CommitAll, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.branch.is_none() {
            return self.show_notice(format!("{}.", git::not_a_repository()), cx);
        }
        self.show_changes(&ShowChanges, window, cx);
        if self.repo_changes().is_empty() {
            return self.show_notice("Nothing to commit.".into(), cx);
        }
        self.git_view.update(cx, |view, cx| view.focus_message_when_shown(cx));
    }

    /// Takes the last commit back (not one already pushed): its changes stay, and its
    /// message waits in Commit's field, to commit them again with more or reworded.
    pub(super) fn undo_last_commit(&mut self, _: &UndoLastCommit, _: &mut Window, cx: &mut Context<Self>) {
        if self.repo.branch.is_none() {
            return self.show_notice(format!("{}.", git::not_a_repository()), cx);
        }
        let root = self.repo.root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { git::undo_last_commit(&root) }).await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(message) => {
                        let subject = message.lines().next().unwrap_or_default().to_string();
                        this.git_view.update(cx, |view, cx| view.set_message(&message, cx));
                        this.show_notice(
                            crate::i18n::t_with(
                                "Undid “{subject}”: its changes are back, ready for the next commit.",
                                &[("subject", &subject.to_string())],
                            ),
                            cx,
                        );
                    }
                    Err(error) => this.show_notice(error, cx),
                }
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Sets the changes since the last commit aside (open files saved first): the files go
    /// back to the last commit, to work on something else, until Bring Back Changes.
    pub(super) fn set_changes_aside(&mut self, _: &SetChangesAside, _: &mut Window, cx: &mut Context<Self>) {
        if self.repo.branch.is_none() {
            return self.show_notice(format!("{}.", git::not_a_repository()), cx);
        }
        self.save_named_tabs(cx);
        let root = self.repo.root.clone();
        let files = match self.repo_changes().len() {
            1 => "1 file's changes".to_string(),
            n => crate::i18n::t_with("{n} files' changes", &[("n", &n.to_string())]),
        };
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { git::set_aside(&root) }).await;
            this.update(cx, |this, cx| {
                let notice = match result {
                    Ok(()) => crate::i18n::t_with(
                        "Set {files} aside: Bring Back Changes returns them.",
                        &[("files", &files.to_string())],
                    ),
                    Err(error) => error,
                };
                this.show_notice(notice, cx);
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Returns the changes set aside last. Conflicts open at the first, where ⌘. resolves each.
    pub(super) fn bring_back_changes(&mut self, _: &BringBackChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.bring_back_at(0, None, window, cx);
    }

    /// Returns the changes set aside at `index` (0: the latest), if they're still commit `id`.
    fn bring_back_at(&mut self, index: usize, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.branch.is_none() {
            return self.show_notice(format!("{}.", git::not_a_repository()), cx);
        }
        self.save_named_tabs(cx);
        let root = self.repo.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result =
                cx.background_executor().spawn(async move { git::bring_back_at(&root, index, id.as_deref()) }).await;
            this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(conflicts) if conflicts.is_empty() => this.show_notice("Brought the changes back.".into(), cx),
                    Ok(conflicts) => {
                        let n = conflicts.len();
                        let files = if n == 1 {
                            "1 file".to_string()
                        } else {
                            crate::i18n::t_with("{n} files", &[("n", &n.to_string())])
                        };
                        this.show_notice(
                            crate::i18n::t_with(
                                "Brought back, with conflicts in {files}: {0}.",
                                &[("files", &files.to_string()), ("0", &(ui::resolve_each(cx)).to_string())],
                            ),
                            cx,
                        );
                        this.open_first_conflict(conflicts, window, cx);
                    }
                    Err(error) => this.show_notice(error, cx),
                }
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The branches, to switch to one or start one.
    pub(super) fn switch_branch(&mut self, _: &SwitchBranch, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.branch.is_none() {
            return self.show_notice(format!("{}.", git::not_a_repository()), cx);
        }
        let root = self.repo.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let branches = cx.background_executor().spawn(async move { git::branches(&root) }).await;
            this.update_in(cx, |this, window, cx| {
                this.pending_branches = branches;
                this.open_palette_with(PaletteKind::Branch, None, Vec::new(), window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Switches to a branch (Ok) or starts one with that name (Err). Open files are saved
    /// first, so git sees every change; it refuses if any would be lost.
    pub(super) fn change_branch(
        &mut self,
        target: Result<git::Branch, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_named_tabs(cx);
        let root = self.repo.root.clone();
        let (switch_to, root_now) = (target.clone().ok(), root.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match &target {
                        Ok(branch) => git::switch_branch(&root, branch),
                        Err(name) => git::create_branch(&root, name),
                    }
                    .map(|()| git::current_branch(&root).unwrap_or_default())
                })
                .await;
            // Changes here that branch would overwrite: they can come along instead.
            if let (Err(error), Some(branch)) = (&result, switch_to)
                && error == git::WOULD_LOSE_CHANGES
            {
                this.update_in(cx, |this, window, cx| this.offer_to_carry_changes(branch, root_now, window, cx)).ok();
                return;
            }
            this.update(cx, |this, cx| {
                let notice = match result {
                    Ok(branch) => crate::i18n::t_with("On {branch}", &[("branch", &branch.to_string())]),
                    Err(error) => error,
                };
                this.show_notice(notice, cx);
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Asks to bring the changes not committed along to `branch`; if so, they're set
    /// aside, the branch switched, and they're put back (conflicts open to resolve).
    fn offer_to_carry_changes(
        &mut self,
        branch: git::Branch,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = crate::modal::ask(
            window,
            PromptLevel::Info,
            &crate::i18n::t_with("Bring your changes along to {0}?", &[("0", &branch.name.to_string())]),
            Some("Switching as they are would overwrite them. Null sets them aside, switches, and puts them back."),
            &["Bring Them Along", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let name = branch.name.clone();
            let result =
                cx.background_executor().spawn(async move { git::switch_carrying_changes(&root, &branch) }).await;
            this.update_in(cx, |this, window, cx| {
                let notice = match &result {
                    Ok(conflicts) if conflicts.is_empty() => {
                        crate::i18n::t_with("On {name}, with your changes.", &[("name", &name.to_string())])
                    }
                    Ok(conflicts) => {
                        let files = if conflicts.len() == 1 {
                            "1 file".to_string()
                        } else {
                            crate::i18n::t_with("{0} files", &[("0", &(conflicts.len()).to_string())])
                        };
                        crate::i18n::t_with(
                            "On {name}; your changes conflict in {files}: {0}.",
                            &[
                                ("name", &name.to_string()),
                                ("files", &files.to_string()),
                                ("0", &(ui::resolve_each(cx)).to_string()),
                            ],
                        )
                    }
                    Err(error) => error.clone(),
                };
                this.show_notice(notice, cx);
                this.refresh_git(cx);
                if let Ok(conflicts) = result
                    && let Some(first) = conflicts.into_iter().next()
                {
                    this.open_file(first, window, cx);
                    if let Some(editor) = this.active_editor().cloned() {
                        editor.update(cx, |e, cx| {
                            e.reload_from_disk(cx);
                            e.go_to_conflict(true, cx);
                        });
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The file's past, newest first: the commits that changed it, and the versions Null
    /// wrote over (its local history, git or not). Picking one shows the file against that
    /// version, each change since kept or taken back one by one.
    pub(super) fn file_history(&mut self, _: &FileHistory, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf)) else {
            return self.show_notice("Save the file first: it has no history yet.".into(), cx);
        };
        let file = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let past = cx
                .background_executor()
                .spawn(async move {
                    let commits = git::file_history(&file, 300).into_iter().map(Past::Commit);
                    let mut past: Vec<Past> =
                        commits.chain(crate::local_history::versions(&file).into_iter().map(Past::Saved)).collect();
                    past.sort_by_key(|p| std::cmp::Reverse(p.time()));
                    past
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if past.is_empty() {
                    return this.show_notice(
                        crate::i18n::t_with("{name} has no history yet.", &[("name", &name.to_string())]),
                        cx,
                    );
                }
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs() as i64);
                let locations = past
                    .iter()
                    .enumerate()
                    .map(|(i, p)| crate::palette::Location {
                        path: path.clone(),
                        // The row's place is its index in the history.
                        position: lsp_types::Position { line: i as u32, character: 0 },
                        text: match p {
                            Past::Commit(c) => {
                                format!("{}\t{} · {} · {}", c.subject, c.author, git::ago(c.time, now), c.short)
                            }
                            Past::Saved(_) => {
                                crate::i18n::t_with("Saved\t{0}", &[("0", &(git::ago(p.time(), now)).to_string())])
                            }
                        },
                        kind: crate::palette::LocationKind::Commit,
                    })
                    .collect();
                this.open_locations(
                    crate::i18n::t_with("History of {name}", &[("name", &name.to_string())]),
                    locations,
                    window,
                    cx,
                );
                this.history = Some((path, past));
            })
            .ok();
        })
        .detach();
    }

    /// A link to the selected lines (or the caret's) on the repository's site, at the commit
    /// checked out, copied: GitHub, GitLab or Bitbucket.
    /// ✦ Draft in the Git view: AI's commit message for `files`' changes, written into its
    /// message as it comes (one draft at a time, Commit waiting for it).
    fn write_commit_message_into(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let git_view = self.git_view.downgrade();
        let generation = Some(self.git_view.update(cx, |v, cx| {
            v.draft_generation += 1;
            v.drafting = true;
            cx.notify();
            v.draft_generation
        }));
        let finished = {
            let git_view = git_view.clone();
            move |cx: &mut App| {
                git_view
                    .update(cx, |v, cx| {
                        if Some(v.draft_generation) == generation {
                            v.drafting = false;
                            cx.notify();
                        }
                    })
                    .ok();
            }
        };
        // (Another draft asked for since: this one stops.)
        let put = move |message: &str, cx: &mut App| -> bool {
            git_view
                .update(cx, |v, cx| {
                    let current = Some(v.draft_generation) == generation;
                    if current {
                        v.set_message(message, cx);
                    }
                    current
                })
                .unwrap_or(false)
        };
        let settings = cx.global::<Settings>().ai.clone();
        let root = self.repo.root.clone();
        // Nothing in the field meanwhile: ↵ there must never commit a placeholder.
        const WRITING: &str = "Writing the commit message…";
        self.show_notice(WRITING.into(), cx);
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            let diff = cx
                .background_executor()
                .spawn(async move {
                    // (A file that holds secrets isn't sent: `.env`, a key.)
                    let changes: Vec<(String, Option<String>, Option<String>)> = files
                        .iter()
                        .filter(|path| !crate::ai::context::holds_secrets(path))
                        .map(|path| {
                            let encoding = crate::encoding::read(path).map(|(_, e)| e).unwrap_or_default();
                            let name = path.strip_prefix(&root).unwrap_or(path).display().to_string();
                            let before = git::committed_text(path, encoding);
                            let after = crate::encoding::read(path).ok().map(|(text, _)| text);
                            (name, before, after)
                        })
                        .collect();
                    changes_as_diff(&changes, COMMIT_DIFF_CHARS)
                })
                .await;
            let prompt = crate::ai::Prompt {
                system: "You write git commit messages. From the changes given, write one: a first line of at most 72 \
                         characters saying what the change does, in the imperative (\"Add…\", \"Fix…\"); then, only if it \
                         helps, a blank line and a few short lines on why. Reply with the message only: no quotes, no \
                         markdown, nothing before or after."
                    .into(),
                user: diff,
                max_tokens: Some(300),
                ..Default::default()
            };
            let mut events = crate::ai::stream(settings, prompt);
            let mut message = String::new();
            while let Some(event) = events.next().await {
                let done = match event {
                    crate::ai::AiEvent::Text(chunk) => {
                        message.push_str(&chunk);
                        false
                    }
                    crate::ai::AiEvent::Step(_) | crate::ai::AiEvent::Ran(_) | crate::ai::AiEvent::Wanted(_) => false,
                    crate::ai::AiEvent::Done => true,
                    crate::ai::AiEvent::Failed(error) => {
                        this.update(cx, |this, cx| {
                            // (The message keeps what was in it.)
                            finished(cx);
                            this.show_notice(crate::i18n::t_with("Couldn't write the message: {error}", &[("error", &error.to_string())]), cx);
                        })
                        .ok();
                        return;
                    }
                };
                let shown = message.trim().to_string();
                if !cx.update(|cx| put(&shown, cx)).unwrap_or(false) || done {
                    // Written (or no longer wanted): not still said to be on its way.
                    this.update(cx, |this, cx| {
                        finished(cx);
                        if this.notices.shown.as_ref().is_some_and(|(n, _)| n == WRITING) {
                            this.notices.shown = None;
                            cx.notify();
                        }
                    })
                    .ok();
                    return;
                }
            }
            // (Ended without a word: not still drafting.)
            cx.update(|cx| finished(cx)).ok();
        })
        .detach();
    }

    /// Pulls the branch (open files saved first). Conflicts open at the first one, where
    /// ⌘. resolves each.
    /// Asks the remotes what's new: the counts beside the branch catch up, and say so.
    pub(super) fn fetch_branch(&mut self, _: &FetchBranch, _: &mut Window, cx: &mut Context<Self>) {
        if self.repo.branch.is_none() {
            return self.show_notice(format!("{}.", git::not_a_repository()), cx);
        }
        let root = self.repo.root.clone();
        self.show_notice("Fetching…".into(), cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { git::fetch(&root).map(|()| git::ahead_behind(&root)) })
                .await;
            this.update(cx, |this, cx| {
                let commits = |n: usize| {
                    if n == 1 {
                        "1 commit".to_string()
                    } else {
                        crate::i18n::t_with("{n} commits", &[("n", &n.to_string())])
                    }
                };
                let notice = match result {
                    Ok(Some((0, 0))) => "Up to date.".to_string(),
                    Ok(Some((ahead, 0))) => {
                        crate::i18n::t_with("{0} to push.", &[("0", &(commits(ahead)).to_string())])
                    }
                    Ok(Some((0, behind))) => {
                        crate::i18n::t_with("{0} to pull.", &[("0", &(commits(behind)).to_string())])
                    }
                    Ok(Some((ahead, behind))) => crate::i18n::t_with(
                        "{0} to pull, {1} to push.",
                        &[("0", &(commits(behind)).to_string()), ("1", &(commits(ahead)).to_string())],
                    ),
                    Ok(None) => "Fetched. This branch isn't on the remote yet.".to_string(),
                    Err(error) => crate::i18n::t_with("Couldn't fetch: {error}", &[("error", &error.to_string())]),
                };
                this.show_notice(notice, cx);
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn pull_branch(&mut self, _: &PullBranch, window: &mut Window, cx: &mut Context<Self>) {
        if self.repo.branch.is_none() {
            return self.show_notice(format!("{}.", git::not_a_repository()), cx);
        }
        self.save_named_tabs(cx);
        let root = self.repo.root.clone();
        self.show_notice("Pulling…".into(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_executor().spawn(async move { git::pull(&root) }).await;
            this.update_in(cx, |this, window, cx| {
                let files = |n: usize| {
                    if n == 1 {
                        "1 file".to_string()
                    } else {
                        crate::i18n::t_with("{n} files", &[("n", &n.to_string())])
                    }
                };
                let notice = match &result {
                    Ok(git::Pulled::UpToDate) => "Already up to date.".to_string(),
                    Ok(git::Pulled::Commits(1)) => "Pulled 1 commit.".to_string(),
                    Ok(git::Pulled::Commits(n)) => crate::i18n::t_with("Pulled {n} commits.", &[("n", &n.to_string())]),
                    Ok(git::Pulled::Conflicts(paths)) => crate::i18n::t_with(
                        "Pulled, with conflicts in {0}: {1}.",
                        &[("0", &(files(paths.len())).to_string()), ("1", &(ui::resolve_each(cx)).to_string())],
                    ),
                    Err(error) => crate::i18n::t_with("Couldn't pull: {error}", &[("error", &error.to_string())]),
                };
                this.show_notice(notice, cx);
                this.refresh_git(cx);
                if let Ok(git::Pulled::Conflicts(paths)) = result
                    && let Some(first) = paths.into_iter().next()
                {
                    this.open_file(first, window, cx);
                    if let Some(editor) = this.active_editor().cloned() {
                        // An open copy may not have seen the pull yet.
                        editor.update(cx, |e, cx| {
                            e.reload_from_disk(cx);
                            e.go_to_conflict(true, cx);
                        });
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn push_branch(&mut self, _: &PushBranch, _: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo.root.clone();
        self.show_notice("Pushing…".into(), cx);
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { git::push(&root) }).await;
            this.update(cx, |this, cx| {
                let notice = match result {
                    Ok(branch) => crate::i18n::t_with("Pushed {branch}.", &[("branch", &branch.to_string())]),
                    Err(error) => crate::i18n::t_with("Couldn't push: {error}", &[("error", &error.to_string())]),
                };
                this.show_notice(notice, cx);
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Every change back to the last commit, after asking (new files go to the Trash).
    /// One file back to its last commit, after asking (a new one goes to the Trash).
    pub(super) fn discard_changes(
        &mut self,
        path: PathBuf,
        status: git::FileStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let detail = if status == git::FileStatus::Added {
            crate::i18n::t_with(
                "It's new since the last commit: it goes to the {0}.",
                &[("0", crate::i18n::t(crate::fs_ops::TRASH).as_ref())],
            )
        } else {
            "It goes back to how it was at the last commit.".to_string()
        };
        let answer = crate::modal::ask(
            window,
            PromptLevel::Warning,
            &crate::i18n::t_with("Discard the changes to {name}?", &[("name", &name.to_string())]),
            Some(&detail),
            &["Discard", "Cancel"],
            cx,
        );
        let root = self.roots.root_for(&path).to_path_buf();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let reverting = path.clone();
            let result = cx.background_executor().spawn(async move { git::revert(&root, &reverting, status) }).await;
            this.update(cx, |this, cx| {
                match &result {
                    Ok(()) => this.show_notice(
                        crate::i18n::t_with("Discarded the changes to {name}.", &[("name", &name.to_string())]),
                        cx,
                    ),
                    Err(error) => this.show_notice(
                        crate::i18n::t_with("Couldn't discard them: {error}", &[("error", &error.to_string())]),
                        cx,
                    ),
                }
                for tab in &this.tabs {
                    if result.is_ok() && tab.editor.read(cx).path().is_some_and(|p| same_file(p, &path)) {
                        tab.editor.update(cx, |editor, cx| {
                            editor.end_review(cx);
                            editor.revert_to_disk(cx);
                        });
                    }
                }
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn revert_all_changes(&mut self, _: &RevertAllChanges, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.repo_changes().len();
        if count == 0 {
            return;
        }
        let files = if count == 1 {
            "1 file".to_string()
        } else {
            crate::i18n::t_with("{count} files", &[("count", &count.to_string())])
        };
        let answer = crate::modal::ask(
            window,
            PromptLevel::Warning,
            &crate::i18n::t_with("Discard every change in {files}?", &[("files", &files.to_string())]),
            Some(&crate::i18n::t_with(
                "They go back to the last commit. New files go to the {0}.",
                &[("0", crate::i18n::t(crate::fs_ops::TRASH).as_ref())],
            )),
            &["Discard", "Cancel"],
            cx,
        );
        let changed = self.repo_changes();
        let root = self.repo.root.clone();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let (reverted, failed) = cx
                .background_executor()
                .spawn(async move {
                    let (mut reverted, mut failed) = (Vec::new(), Vec::new());
                    for (path, status) in &changed {
                        match git::revert(&root, path, *status) {
                            Ok(()) => reverted.push(path.clone()),
                            Err(e) => failed.push(format!("{}: {e}", path.display())),
                        }
                    }
                    (reverted, failed)
                })
                .await;
            this.update(cx, |this, cx| {
                let notice = if failed.is_empty() { "Discarded every change.".to_string() } else { failed.join("; ") };
                this.show_notice(notice, cx);
                // Only the files that went back: edits not yet saved in any other stay.
                for tab in &this.tabs {
                    let was_reverted =
                        tab.editor.read(cx).path().is_some_and(|p| reverted.iter().any(|r| same_file(p, r)));
                    if was_reverted {
                        tab.editor.update(cx, |editor, cx| {
                            editor.end_review(cx);
                            editor.revert_to_disk(cx);
                        });
                    }
                }
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The Changes tab: what changed since the last commit, to commit; the branch.
    /// The changes, with the keys (arrows, Space, Return; Tab to the message).
    pub(super) fn show_changes(&mut self, _: &ShowChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.show_git(window, cx);
        self.git_view.update(cx, |view, cx| {
            view.show_tab(crate::git::view::Tab::Changes, cx);
            view.focus_list(window, cx);
        });
    }

    /// A commit from the history, in the place of the code.
    pub(super) fn show_commit(&mut self, commit: git::LogCommit, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo.root.clone();
        let page = cx.new(|cx| crate::git::commit_page::CommitPage::new(root, commit, cx));
        self.github_page = None;
        let subscription = cx.subscribe_in(&page, window, |this, _, event, window, cx| {
            use crate::git::commit_page::CommitPageEvent;
            match event {
                CommitPageEvent::Close => this.close_commit(window, cx),
                CommitPageEvent::Said(said) => this.show_notice(said.clone(), cx),
                CommitPageEvent::WillChange => this.save_named_tabs(cx),
                CommitPageEvent::Conflicts(conflicts) => this.open_first_conflict(conflicts.clone(), window, cx),
                CommitPageEvent::Changed => {
                    this.refresh_git(cx);
                    this.git_view.update(cx, |view, cx| view.refresh(cx));
                }
            }
        });
        window.focus(&page.focus_handle(cx));
        self.git_page = Some((page, subscription));
        cx.notify();
    }

    /// A pull request (or issue) from the GitHub tab, in the place of the code.
    fn show_github(&mut self, number: u64, issue: bool, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.repo.root.clone();
        let page = cx.new(|cx| crate::git::github_page::GitHubPage::new(root, number, issue, cx));
        let subscription = cx.subscribe_in(&page, window, |this, _, event, window, cx| {
            use crate::git::github_page::GitHubPageEvent;
            match event {
                GitHubPageEvent::Close => {
                    if this.github_page.is_some() {
                        this.drop_pages(cx);
                        this.focus_main(window, cx);
                    }
                }
                GitHubPageEvent::Said(said) => this.show_notice(said.clone(), cx),
                GitHubPageEvent::Changed => {
                    this.reload_open_files(cx);
                    this.refresh_git(cx);
                }
            }
        });
        window.focus(&page.focus_handle(cx));
        self.git_page = None;
        self.github_page = Some((page, subscription));
        cx.notify();
    }

    fn close_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git_page.is_some() {
            self.drop_pages(cx);
            self.focus_main(window, cx);
        }
    }

    pub(super) fn git_view_event(
        &mut self,
        _: &Entity<crate::git::view::GitView>,
        event: &crate::git::view::GitViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::git::view::GitViewEvent;
        match event {
            GitViewEvent::Open(path) => {
                if !self.review_git_file(path, window, cx) {
                    self.open_file(path.clone(), window, cx);
                }
            }
            GitViewEvent::CommitAsked => {
                // What's committed is what's on disk: the open files saved first.
                self.save_named_tabs(cx);
                self.git_view.update(cx, |view, cx| view.commit(cx));
            }
            GitViewEvent::Committed(result, whole) => {
                let notice = match result {
                    Ok(id) => crate::i18n::t_with("Committed {id}.", &[("id", &id.to_string())]),
                    Err(error) => crate::i18n::t_with("Couldn't commit: {error}", &[("error", &error.to_string())]),
                };
                if result.is_ok() {
                    self.end_reviews_of(whole, cx);
                }
                self.show_notice(notice, cx);
                self.refresh_git(cx);
            }
            GitViewEvent::Draft(files) => self.write_commit_message_into(files.clone(), cx),
            GitViewEvent::Review(files) => self.review_with_ai(files.clone(), cx),
            GitViewEvent::ShowCommit(commit) => self.show_commit(commit.clone(), window, cx),
            GitViewEvent::ShowPull(number) => self.show_github(*number, false, window, cx),
            GitViewEvent::ShowIssue(number) => self.show_github(*number, true, window, cx),
            GitViewEvent::Push => self.push_branch(&PushBranch, window, cx),
            GitViewEvent::Pull => self.pull_branch(&PullBranch, window, cx),
            GitViewEvent::SwitchTo(branch) => self.change_branch(Ok(branch.clone()), window, cx),
            GitViewEvent::NewBranch(name) => self.change_branch(Err(name.clone()), window, cx),
            GitViewEvent::Join { branch, rebase } => self.join_branch(branch.clone(), *rebase, window, cx),
            GitViewEvent::BringBack(set) => self.bring_back_at(set.index, Some(set.id.clone()), window, cx),
            GitViewEvent::SetAside => self.set_changes_aside(&SetChangesAside, window, cx),
            GitViewEvent::Said(said) => self.show_notice(said.clone(), cx),
            GitViewEvent::Changed => self.refresh_git(cx),
            GitViewEvent::PickRepo(root) => self.set_git_root(root.clone(), cx),
        }
    }

    /// Merges `branch` into the one checked out, or rebases this one onto it (asked
    /// first: its commits are made again). Conflicts open at the first; the banner over
    /// the work finishes or stops it.
    fn join_branch(&mut self, branch: String, rebase: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(here) = self.repo.branch.clone() else {
            return self.show_notice(format!("{}.", git::not_a_repository()), cx);
        };
        let asked = rebase.then(|| {
            crate::modal::ask(window,
                PromptLevel::Info,
                &crate::i18n::t_with("Rebase {here} onto {branch}?", &[("here", &here.to_string()), ("branch", &branch.to_string())]),
                Some(&crate::i18n::t_with("Its commits are redone one by one on top of {branch}. They become new commits, so any already pushed would need a force push.", &[("branch", &branch.to_string())])),
                &["Rebase", "Cancel"],
                cx,
            )
        });
        let root = self.repo.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(asked) = asked
                && asked.await != Ok(0)
            {
                return;
            }
            // Saved once it's sure to go ahead, so git sees every change.
            this.update(cx, |this, cx| this.save_named_tabs(cx)).ok();
            let b = branch.clone();
            let result = cx
                .background_executor()
                .spawn(async move { if rebase { git::rebase_onto(&root, &b) } else { git::merge_in(&root, &b) } })
                .await;
            this.update_in(cx, |this, window, cx| {
                let files = |n: usize| {
                    if n == 1 {
                        "1 file".to_string()
                    } else {
                        crate::i18n::t_with("{n} files", &[("n", &n.to_string())])
                    }
                };
                let notice = match &result {
                    Ok(conflicts) if conflicts.is_empty() && rebase => {
                        crate::i18n::t_with("Rebased onto {branch}.", &[("branch", &branch.to_string())])
                    }
                    Ok(conflicts) if conflicts.is_empty() => {
                        crate::i18n::t_with("Merged {branch} in.", &[("branch", &branch.to_string())])
                    }
                    Ok(conflicts) => crate::i18n::t_with(
                        "Conflicts in {0}: {1}.",
                        &[("0", &(files(conflicts.len())).to_string()), ("1", &(ui::resolve_each(cx)).to_string())],
                    ),
                    Err(error) if rebase => {
                        crate::i18n::t_with("Couldn't rebase: {error}", &[("error", &error.to_string())])
                    }
                    Err(error) => crate::i18n::t_with("Couldn't merge: {error}", &[("error", &error.to_string())]),
                };
                this.show_notice(notice, cx);
                this.refresh_git(cx);
                if let Ok(conflicts) = result {
                    this.open_first_conflict(conflicts, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The first of `conflicts` opened (read again from disk), at its first conflict.
    fn open_first_conflict(&mut self, conflicts: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = conflicts.into_iter().next() else { return };
        self.drop_pages(cx);
        self.open_file(first, window, cx);
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, |e, cx| {
                e.reload_from_disk(cx);
                e.go_to_conflict(true, cx);
            });
        }
    }

    /// The banner's Stop: the merge (rebase, …) undone, after asking.
    pub(super) fn stop_joining(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.repo.joining.clone() else { return };
        let answer = crate::modal::ask(
            window,
            PromptLevel::Warning,
            &crate::i18n::t_with("Stop {0}?", &[("0", (joining_name(state.kind)))]),
            Some("Everything goes back to how it was before, including conflicts already resolved."),
            &["Stop", "Cancel"],
            cx,
        );
        let root = self.repo.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let result = cx.background_executor().spawn(async move { git::stop_joining(&root, state.kind) }).await;
            this.update(cx, |this, cx| {
                let notice = match result {
                    Ok(()) => crate::i18n::t_with("Stopped {0}: back as before.", &[("0", (joining_name(state.kind)))]),
                    Err(error) => error,
                };
                this.show_notice(notice, cx);
                this.reload_open_files(cx);
                this.refresh_git(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The banner's Commit (Continue): the open files saved, then the merge's commit made
    /// once no file has conflicts left.
    pub(super) fn finish_joining(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.repo.joining.clone() else { return };
        self.save_named_tabs(cx);
        let root = self.repo.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            // A conflict with no markers to settle (a side deleted the file, or it isn't
            // text) is decided first: committing would keep whatever's there, unasked.
            let r = root.clone();
            let undecided = cx.background_executor().spawn(async move { git::undecided(&r) }).await;
            if let Some((path, kind)) = undecided.into_iter().next() {
                let name =
                    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                let other = state.other.clone();
                let (title, buttons, decisions) = match kind {
                    git::Undecided::DeletedThere => (
                        crate::i18n::t_with(
                            "{name} was changed here and deleted in {other}.",
                            &[("name", &name.to_string()), ("other", &other.to_string())],
                        ),
                        ["Keep It", "Delete It", "Cancel"],
                        [git::Decision::Keep, git::Decision::Delete],
                    ),
                    git::Undecided::DeletedHere => (
                        crate::i18n::t_with(
                            "{name} was deleted here and changed in {other}.",
                            &[("name", &name.to_string()), ("other", &other.to_string())],
                        ),
                        ["Keep It", "Delete It", "Cancel"],
                        [git::Decision::Keep, git::Decision::Delete],
                    ),
                    git::Undecided::Bytes => (
                        crate::i18n::t_with(
                            "{name} changed on both sides, and isn't text.",
                            &[("name", &name.to_string())],
                        ),
                        ["Keep Yours", "Take Theirs", "Cancel"],
                        [git::Decision::Keep, git::Decision::Theirs],
                    ),
                };
                let Ok(answer) = this.update_in(cx, |_, window, cx| {
                    crate::modal::ask(window, PromptLevel::Info, &title, None, &buttons, cx)
                }) else {
                    return;
                };
                let decision = match answer.await {
                    Ok(0) => decisions[0],
                    Ok(1) => decisions[1],
                    _ => return,
                };
                let decided = cx.background_executor().spawn(async move { git::decide(&root, &path, decision) }).await;
                this.update_in(cx, |this, window, cx| match decided {
                    // The next one, or the commit.
                    Ok(()) => this.finish_joining(window, cx),
                    Err(error) => this.show_notice(error, cx),
                })
                .ok();
                return;
            }
            let result = cx.background_executor().spawn(async move { git::finish_joining(&root, state.kind) }).await;
            this.update_in(cx, |this, window, cx| {
                let notice = match &result {
                    Ok(next) if next.is_empty() => match state.kind {
                        git::Joining::Merge => {
                            crate::i18n::t_with("Merged {0} in.", &[("0", &state.other.to_string())])
                        }
                        git::Joining::Rebase => {
                            crate::i18n::t_with("Rebased onto {0}.", &[("0", &state.other.to_string())])
                        }
                        git::Joining::CherryPick => {
                            crate::i18n::t_with("Cherry-picked {0}.", &[("0", &state.other.to_string())])
                        }
                        git::Joining::Revert => {
                            crate::i18n::t_with("Reverted {0}.", &[("0", &state.other.to_string())])
                        }
                    },
                    Ok(_) => crate::i18n::t_with(
                        "The next commit conflicts too: {0}.",
                        &[("0", &(ui::resolve_each(cx)).to_string())],
                    ),
                    Err(error) => error.clone(),
                };
                this.show_notice(notice, cx);
                this.reload_open_files(cx);
                this.refresh_git(cx);
                if let Ok(next) = result {
                    this.open_first_conflict(next, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Open files changed on disk by git (and not here): read again.
    fn reload_open_files(&mut self, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            tab.editor.update(cx, |e, cx| {
                if !e.buffer.is_dirty() && e.path().is_some() {
                    e.reload_from_disk(cx);
                }
            });
        }
    }

    /// The banner over the work while git waits in a merge (rebase, …).
    pub(super) fn render_joining(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let state = self.repo.joining.clone()?;
        let theme = cx.global::<Theme>().clone();
        let (title, stop, finish) = match state.kind {
            git::Joining::Merge => (
                crate::i18n::t_with(
                    "Merging {0} into {1}",
                    &[("0", &state.other.to_string()), ("1", &state.into.to_string())],
                ),
                "Stop",
                "Commit",
            ),
            git::Joining::Rebase => (
                crate::i18n::t_with(
                    "Rebasing {0} onto {1}",
                    &[("0", &state.into.to_string()), ("1", &state.other.to_string())],
                ),
                "Stop",
                "Continue",
            ),
            git::Joining::CherryPick => {
                (crate::i18n::t_with("Cherry-picking {0}", &[("0", &state.other.to_string())]), "Stop", "Commit")
            }
            git::Joining::Revert => {
                (crate::i18n::t_with("Reverting {0}", &[("0", &state.other.to_string())]), "Stop", "Commit")
            }
        };
        let left = self.repo.to_settle.len();
        let settled = left == 0;
        let settle = match left {
            0 => "Conflicts resolved".to_string(),
            1 => "1 file to resolve".to_string(),
            n => crate::i18n::t_with("{n} files to resolve", &[("n", &n.to_string())]),
        };
        Some(
            div()
                .h(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(18.))
                .bg(theme.caret.opacity(0.08))
                .border_b_1()
                .border_color(theme.caret.opacity(0.25))
                .text_size(px(ui::T_SM))
                .child(div().text_color(theme.foreground).child(title))
                .child(if settled {
                    div().text_color(theme.muted).child(settle).into_any_element()
                } else {
                    ui::link("joining-settle", settle, &theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            let next = this.repo.to_settle.clone();
                            this.open_first_conflict(next, window, cx);
                        }))
                        .into_any_element()
                })
                .child(div().flex_1())
                .child(
                    ui::button("joining-stop", stop, &theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.stop_joining(window, cx))),
                )
                .child(
                    // With files left, still there to click (quietly): it says which needs deciding.
                    if settled {
                        ui::primary_button("joining-finish", finish, true, &theme)
                    } else {
                        ui::button("joining-finish", finish, &theme)
                    }
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.finish_joining(window, cx))),
                )
                .into_any_element(),
        )
    }
}
