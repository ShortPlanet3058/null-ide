//! Projects and their folders: opening, switching, several folders in a window, WSL and SSH.

use super::*;

impl Workspace {
    /// Opens a folder as the project (its tabs replace these, after asking about unsaved
    /// changes), or a file in a tab.
    /// Opens what the Finder or the `null` command handed over: files in tabs, a folder
    /// as the project (unless it's this one already).
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            // (A folder of the window's already: nothing to open.)
            if self.roots.all().contains(&path) {
                continue;
            }
            self.open_path(path, window, cx);
        }
    }

    /// Installs `null`, to open files and folders from a terminal: `null .`, `null a.rs`.
    /// Into /usr/local/bin when it can write there, else ~/.local/bin; on Windows a
    /// `null.cmd` in Null's own folder.
    /// The Mac has no uninstaller: Null.app does it. The app goes to the Trash and the `null`
    /// command away, then Null quits; the settings, saved API keys, history and language
    /// servers go too if asked (else they stay, for coming back).
    pub(super) fn uninstall(&mut self, _: &UninstallNull, window: &mut Window, cx: &mut Context<Self>) {
        let Some(app) = app_bundle() else {
            self.show_notice("Only the app (Null.app) uninstalls itself.".into(), cx);
            return;
        };
        let answer = crate::modal::ask(
            window,
            PromptLevel::Warning,
            "Uninstall Null?",
            Some(
                "Null quits and goes to the Trash. Your settings, saved API keys, history and language servers can stay, for if you come back, or go too.",
            ),
            &["Uninstall", "Uninstall and Delete My Settings", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let everything = match answer.await {
                Ok(0) => false,
                Ok(1) => true,
                _ => return,
            };
            // (The system's Trash, as the Finder does it; Null runs on from there until it quits.)
            let mut removing = crate::fs_ops::move_to_trash(&app);
            if removing.is_ok() {
                remove_shell_command();
            }
            if removing.is_ok() && everything {
                crate::ai::forget_api_keys();
                let folders: Vec<PathBuf> = crate::settings::Settings::path()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
                    .into_iter()
                    .chain(crate::tools::data_dir())
                    .collect();
                // (After Null has quit: it writes its session on the way out.)
                removing = std::process::Command::new("/bin/sh")
                    .arg("-c")
                    .arg(REMOVE_AFTER_QUIT)
                    .arg("sh")
                    .arg(std::process::id().to_string())
                    .args(&folders)
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| e.to_string());
            }
            this.update_in(cx, |this, window, cx| match removing {
                Ok(()) => window.dispatch_action(Box::new(Quit), cx),
                Err(error) => this.show_notice(
                    crate::i18n::t_with("Couldn't uninstall: {error}", &[("error", &error.to_string())]),
                    cx,
                ),
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn install_shell_command(&mut self, _: &InstallShellCommand, _: &mut Window, cx: &mut Context<Self>) {
        let Some(exe) = crate::tools::own_program() else { return };
        let (dir, target, result) = if cfg!(windows) {
            let Some(dir) = crate::tools::data_dir().map(|d| d.join("bin")) else { return };
            let target = dir.join("null.cmd");
            // (And `null` beside it, a sh script, for Git Bash: git's editor among others.)
            let result = std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&target, cmd_script(&exe)))
                .and_then(|()| std::fs::write(dir.join("null"), git_bash_script(&exe)));
            (dir, target, result)
        } else {
            // From the app, `open -a` hands paths to the running Null; from a build, run it directly.
            let bundle = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf);
            // (`--wait`: until the file's tab closes, as git's editor. The app gets a Null of its
            // own for it; `open` can't hand a running one a line, so the app gets the file alone.)
            // (Several folders: handed over together, for one window with them all.)
            let (launch, waiting, all) = match &bundle {
                Some(app) => (
                    format!("open -a \"{}\" \"$f\"", app.display()),
                    format!("open -W -n -a \"{}\" --args --wait \"$p\"", app.display()),
                    format!("open -a \"{}\" \"$@\"", app.display()),
                ),
                None => (
                    format!("\"{}\" \"$p\" &", exe.display()),
                    format!("\"{}\" --wait \"$p\"", exe.display()),
                    format!("\"{}\" \"$@\" &", exe.display()),
                ),
            };
            let script = shell_script(&exe.display().to_string(), &launch, &waiting, &all);
            let home = crate::tools::home_dir().unwrap_or_default();
            let system = PathBuf::from("/usr/local/bin");
            let writable = |dir: &Path| {
                let probe = dir.join(".null-write-test");
                let ok = std::fs::write(&probe, "").is_ok();
                std::fs::remove_file(&probe).ok();
                ok
            };
            let dir = if writable(&system) { system } else { home.join(".local/bin") };
            let target = dir.join("null");
            let result = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&target, script));
            #[cfg(unix)]
            let result = result.and_then(|()| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
            });
            (dir, target, result)
        };
        let on_path = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d == dir));
        let message = match result {
            Ok(()) if on_path || dir.starts_with("/usr/local") => crate::i18n::t_with(
                "Installed {0}: try “null .” in a terminal.",
                &[("0", &(target.display()).to_string())],
            ),
            Ok(()) => crate::i18n::t_with(
                "Installed {0}. Add {1} to your PATH to use “null” from a terminal.",
                &[("0", &(target.display()).to_string()), ("1", &(dir.display()).to_string())],
            ),
            Err(error) => {
                crate::i18n::t_with("Couldn't install the command: {error}", &[("error", &error.to_string())])
            }
        };
        self.show_notice(message, cx);
    }

    /// The folder of the file at hand, else the primary one: where a new terminal starts,
    /// whose tasks and launch settings count.
    pub(super) fn active_root(&self, cx: &App) -> PathBuf {
        let path = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        path.map_or_else(|| self.roots.primary().to_path_buf(), |p| self.roots.root_for(&p).to_path_buf())
    }

    /// The window's primary folder.
    pub fn root(&self, _: &App) -> &Path {
        self.roots.primary()
    }

    /// The window's folders.
    pub fn roots(&self) -> &crate::roots::ProjectRoots {
        &self.roots
    }

    pub(super) fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = crate::remote::plain(path);
        // From a server's home folder (`null ssh://box/~/app`): there, once it's known.
        match crate::remote::in_home(&path) {
            Some(Some(there)) => return self.open_path(there, window, cx),
            Some(None) => {
                let host = crate::remote::of(&path).map(|s| s.host).unwrap_or_default();
                return self.connect_then(host, window, cx, move |this, window, cx| {
                    if let Some(Some(there)) = crate::remote::in_home(&path) {
                        this.open_path(there, window, cx);
                    }
                });
            }
            None => {}
        }
        // On a server not reached yet: reached first, off the window's thread (ssh may ask
        // for a password, asked in the window, which mustn't be waiting), then opened.
        if let Some(server) = crate::remote::of(&path).filter(|s| !crate::remote::is_connected(&s.host)) {
            return self
                .connect_then(server.host, window, cx, move |this, window, cx| this.open_path(path, window, cx));
        }
        let is_dir = crate::project_fs::is_dir(&path);
        // A folder another window has open: that window comes forward.
        if is_dir && let Some(other) = crate::window_on(&path, Some(window.window_handle()), cx) {
            cx.defer(move |cx| {
                other.update(cx, |_, window, _| window.activate_window()).ok();
            });
            return;
        }
        if is_dir {
            // The project being left keeps its session.
            self.save_session(cx);
            self.confirm_unsaved(CloseAction::SwitchProject(path), window, cx);
        } else {
            self.open_file(path, window, cx);
        }
    }

    pub(super) fn switch_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = crate::remote::plain(crate::wsl::plain(path));
        crate::shell::set_linux_project(crate::wsl::is_wsl(&path) || crate::remote::is_remote(&path));
        self.roots = crate::roots::ProjectRoots::new(path.clone());
        self.repo.root = path.clone();
        self.git_view.update(cx, |view, cx| view.set_repos(Vec::new(), cx));
        // (Its git, not the last project's: a commit shown would act there.)
        self.drop_pages(cx);
        crate::palette::list_files_soon(self.roots.clone(), cx);
        self.project_search.update(cx, |search, cx| search.set_root(path.clone(), cx));
        self.git_view.update(cx, |view, cx| view.set_root(path.clone(), cx));
        // Language servers work per project: restart them for the new folder.
        let root = path.clone();
        self.lsp.update(cx, |lsp, _| {
            lsp.shutdown();
            *lsp = LspStore::new(root);
        });
        self.recent_files.clear();
        self.recently_closed.clear();
        // Its settings (.null, .vscode), its terminals (a shell in the last project would
        // run this one's tasks there), and nothing of the last one's still running.
        crate::settings::use_project(&path, cx);
        self.terminal_panel.terminals.clear();
        self.terminal_panel.active = 0;
        self.terminal_panel.open = Transition::new(false);
        if let Some(run) = self.ai_task.take() {
            run.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(mut child) = run.child.lock().unwrap_or_else(|e| e.into_inner()).take() {
                std::thread::spawn(move || crate::tools::kill_tree(&mut child));
            }
        }
        // Another project's tests: looked for again, if they show.
        self.tests_panel.found = None;
        self.tests_panel.finding = None;
        self.tests_panel.testable = Self::looks_testable(&path);
        self.tests_panel.results_waiting.clear();
        // What was debugged there isn't Debug Again here, nor a build for it run here.
        self.debug_panel.test = None;
        self.debug_panel.program = None;
        self.debug_panel.builds += 1;
        if self.debugger.read(cx).state != crate::debugger::DebugState::Idle {
            self.debugger.update(cx, |d, cx| d.stop(cx));
        }
        self.tests_panel.status.clear();
        self.tests_panel.running = None;
        self.refresh_git(cx);
        self.watch(path.clone(), cx);
        self.tree.update(cx, |tree, cx| tree.set_root(path.clone(), cx));
        self.read_ignore_rules();
        self.watching.reindex_pending.clear();
        self.build_index(cx);
        if self.sidebar_tests {
            self.find_tests(cx);
        }
        self.python_env = crate::python_env::find(&path);
        self.python_env_here = None;
        let mut session = crate::session::Session::load(&path);
        session.window = self.window_state;
        self.restore_session(session, window, cx);
        self.schedule_session_save(cx);
        // (With no tab open, nothing else names the new project in the title.)
        self.refresh_title(window, cx);
    }

    /// A file, or on the Mac a folder too (elsewhere the system's dialog picks one kind:
    /// folders have Open Folder).
    pub(super) fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: cfg!(target_os = "macos"),
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = Self::chosen(paths.await, &this, PathFor::File, cx) else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| this.open_path(path, window, cx)).ok();
        })
        .detach();
    }

    /// The window's folders, set by a QA run (`roots api web`).
    #[cfg(debug_assertions)]
    pub fn qa_roots(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let mut paths = paths.into_iter();
        if let Some(first) = paths.next() {
            self.switch_project(first, window, cx);
            self.add_roots(paths.collect(), window, cx);
        }
    }

    /// Add Folder to Window…: one or more folders, beside those already here.
    pub(super) fn add_folder_to_window(&mut self, _: &AddFolderToWindow, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add to Window".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = Self::chosen(paths.await, &this, PathFor::AddFolder, cx) else { return };
            this.update_in(cx, |this, window, cx| this.add_roots(paths, window, cx)).ok();
        })
        .detach();
    }

    /// Folders added to the window: each a heading in the files, searched, watched, listed in
    /// ⌘P. One already in the window (or inside one) changes nothing.
    pub fn add_roots(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        // (A server not reached yet: reached first, as in `open_path`.)
        if let Some(host) =
            paths.iter().filter_map(|p| crate::remote::of(p)).map(|s| s.host).find(|h| !crate::remote::is_connected(h))
        {
            return self.connect_then(host, window, cx, move |this, window, cx| this.add_roots(paths, window, cx));
        }
        let mut added = Vec::new();
        for path in paths {
            let path = crate::remote::plain(crate::wsl::plain(crate::project_fs::canonicalize(&path).unwrap_or(path)));
            if crate::project_fs::is_dir(&path) && self.roots.add(path.clone()) {
                added.push(path);
            }
        }
        if added.is_empty() {
            return self.show_notice("Already in this window.".into(), cx);
        }
        self.roots_changed(window, cx);
        let names: Vec<String> = added.iter().map(|p| crate::roots::ProjectRoots::name(p)).collect();
        self.show_notice(
            crate::i18n::t_with("Added {0} to the window.", &[("0", &(names.join(", ")).to_string())]),
            cx,
        );
    }

    /// Remove Folder from Window: it goes from the files, search and the rest; nothing on
    /// disk changes, and its open files stay open.
    pub(super) fn remove_root(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots.remove(&root) {
            self.roots_changed(window, cx);
        }
    }

    /// The window's folders changed: everything that works across them told.
    pub(super) fn roots_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let roots = self.roots.all().to_vec();
        if !roots.contains(&self.repo.root) {
            self.set_git_root(self.roots.primary().to_path_buf(), cx);
        }
        let several = self.roots.several();
        self.git_view.update(cx, |view, cx| view.set_repos(if several { roots.clone() } else { Vec::new() }, cx));
        let for_servers = roots.clone();
        self.lsp.update(cx, |lsp, cx| lsp.set_roots(for_servers, cx));
        self.tree.update(cx, |tree, cx| tree.set_roots(roots.clone(), cx));
        self.watch_roots(cx);
        crate::palette::list_files_soon(self.roots.clone(), cx);
        let roots_now = self.roots.clone();
        self.project_search.update(cx, |search, cx| search.set_roots(roots_now, cx));
        self.read_ignore_rules();
        self.build_index(cx);
        self.tests_panel.testable = roots.iter().any(|r| Self::looks_testable(r));
        // (Looked for again in every folder: one still looking had the old ones.)
        self.tests_panel.found = None;
        self.tests_panel.finding = None;
        if self.sidebar_tests {
            self.find_tests(cx);
        }
        self.refresh_git(cx);
        self.schedule_session_save(cx);
        cx.notify();
        cx.defer_in(window, |this, window, cx| this.refresh_title(window, cx));
    }

    /// Folders dropped on the files from outside: added to the window, or copied in, as the
    /// person says.
    pub(super) fn folders_dropped(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folders: Vec<PathBuf> = paths.iter().filter(|p| p.is_dir()).cloned().collect();
        let names: Vec<String> = folders.iter().map(|p| crate::roots::ProjectRoots::name(p)).collect();
        let title = match names.as_slice() {
            [one] => crate::i18n::t_with(
                "Add “{one}” to this window, or copy it into “{0}”?",
                &[("one", &one.to_string()), ("0", &(crate::roots::ProjectRoots::name(&into)).to_string())],
            ),
            _ => crate::i18n::t_with(
                "Add these {0} folders to this window, or copy them in?",
                &[("0", &(names.len()).to_string())],
            ),
        };
        let answer = crate::modal::ask(
            window,
            PromptLevel::Info,
            &title,
            Some("Added, it shows beside the others, where it is. Copied, it goes into the folder."),
            &["Add to Window", "Copy Here", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(choice) = answer.await else { return };
            this.update_in(cx, |this, window, cx| match choice {
                0 => {
                    // (Files dropped along: copied in, as dropped alone.)
                    let files: Vec<PathBuf> = paths.iter().filter(|p| !p.is_dir()).cloned().collect();
                    if !files.is_empty() {
                        this.tree.update(cx, |tree, cx| tree.copy_in(&files, &into, cx));
                    }
                    this.add_roots(folders, window, cx)
                }
                1 => this.tree.update(cx, |tree, cx| tree.copy_in(&paths, &into, cx)),
                _ => {}
            })
            .ok();
        })
        .detach();
    }

    /// What a file dialog chose; when the system has none (its answer an error), the path
    /// typed instead, and nothing for now.
    pub(super) fn chosen<E, C>(
        answer: Result<Result<Option<Vec<PathBuf>>, E>, C>,
        this: &gpui::WeakEntity<Self>,
        purpose: PathFor,
        cx: &mut gpui::AsyncWindowContext,
    ) -> Option<Vec<PathBuf>> {
        match answer {
            Ok(Ok(paths)) => paths,
            _ => {
                this.update_in(cx, |this, window, cx| this.type_a_path(purpose, window, cx)).ok();
                None
            }
        }
    }

    /// Open WSL Folder…: a folder inside WSL, typed from the distribution's home (Windows'
    /// file dialog shows WSL's files too, but not as a place of its own).
    pub(super) fn open_wsl_folder(&mut self, _: &OpenWslFolder, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async {
                    crate::wsl::distros().into_iter().map(|d| (crate::wsl::home(&d), d)).collect::<Vec<_>>()
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                let Some((home, distro)) = found.first() else {
                    return this.show_notice(
                        "WSL isn't installed: “wsl --install” in PowerShell installs it, with Ubuntu.".into(),
                        cx,
                    );
                };
                let start = crate::wsl::windows_path(distro, home.as_deref().unwrap_or("/"));
                this.open_palette_with(
                    PaletteKind::Path(PathFor::Folder),
                    Some(crate::i18n::t_with("A folder in {distro}", &[("distro", &distro.to_string())])),
                    Vec::new(),
                    window,
                    cx,
                );
                if let Some((palette, _)) = &this.palette {
                    let typed = format!("{}\\", start.display());
                    palette.update(cx, |palette, cx| palette.set_query(&typed, cx));
                }
                if found.len() > 1 {
                    let others: Vec<String> =
                        found[1..].iter().map(|(_, d)| format!("\\\\wsl.localhost\\{d}")).collect();
                    this.show_notice(
                        crate::i18n::t_with("Other distributions: {0}", &[("0", &(others.join(", ")).to_string())]),
                        cx,
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    /// The server's folder Null last closed on, reopened once the server answers (meanwhile
    /// the window is Null's own empty folder); not when another folder was opened meanwhile.
    pub fn reopen_server_project(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(server) = crate::remote::of(&path) else { return };
        self.show_notice(crate::i18n::t_with("Connecting to {0}…", &[("0", &server.host.to_string())]), cx);
        cx.spawn_in(window, async move |this, cx| {
            let host = server.host.clone();
            let reached = cx.background_executor().spawn(async move { crate::remote::connect(&host) }).await;
            this.update_in(cx, |this, window, cx| match reached {
                Ok(_) if crate::session::is_scratch(this.roots.primary()) => {
                    this.notices.shown = None;
                    this.open_path(path, window, cx);
                }
                Ok(_) => {}
                Err(error) => this.show_notice(format!("{error} The folder is in Open Recent."), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Connects to `host` off the window's thread (what ssh asks is asked in the window
    /// meanwhile), then does `then`; or says why it couldn't.
    fn connect_then(
        &mut self,
        host: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.show_notice(crate::i18n::t_with("Connecting to {host}…", &[("host", &host.to_string())]), cx);
        cx.spawn_in(window, async move |this, cx| {
            let asked = host.clone();
            let reached = cx.background_executor().spawn(async move { crate::remote::connect(&asked) }).await;
            this.update_in(cx, |this, window, cx| match reached {
                Ok(_) => {
                    this.notices.shown = None;
                    then(this, window, cx);
                }
                Err(error) => this.show_notice(error.to_string(), cx),
            })
            .ok();
        })
        .detach();
    }

    /// Open SSH Folder…: a server first (as ssh takes it: `me@box`, a name from
    /// `~/.ssh/config`), then a folder on it, typed from its home folder.
    pub(super) fn open_ssh_folder(&mut self, _: &OpenSshFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_with(PaletteKind::Server, None, Vec::new(), window, cx);
    }

    /// Connects to `host` (off the main thread: it can take a moment), then asks for a
    /// folder there, from its home folder; or says why it couldn't.
    pub(super) fn connect_to_server(&mut self, host: String, window: &mut Window, cx: &mut Context<Self>) {
        self.show_notice(crate::i18n::t_with("Connecting to {host}…", &[("host", &host.to_string())]), cx);
        cx.spawn_in(window, async move |this, cx| {
            let asked = host.clone();
            let home = cx.background_executor().spawn(async move { crate::remote::connect(&asked) }).await;
            this.update_in(cx, |this, window, cx| match home {
                Err(error) => this.show_notice(error.to_string(), cx),
                Ok(home) => {
                    this.notices.shown = None;
                    this.open_palette_with(
                        PaletteKind::Path(PathFor::Folder),
                        Some(crate::i18n::t_with("A folder on {host}", &[("host", &host.to_string())])),
                        Vec::new(),
                        window,
                        cx,
                    );
                    let start = crate::remote::path(&host, &home).display().to_string();
                    let typed = if start.ends_with('/') { start } else { format!("{start}/") };
                    if let Some((palette, _)) = &this.palette {
                        palette.update(cx, |palette, cx| palette.set_query(&typed, cx));
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// No file dialog on this system (Linux without a desktop portal, as on a bare window
    /// manager): the path typed instead, with what's in the folders listed on the way.
    fn type_a_path(&mut self, purpose: PathFor, window: &mut Window, cx: &mut Context<Self>) {
        self.show_notice("This system has no file dialog (no desktop portal): type the path instead.".into(), cx);
        self.open_palette_with(PaletteKind::Path(purpose), None, Vec::new(), window, cx);
    }

    /// A folder as the project, in this window.
    pub(super) fn open_folder(&mut self, _: &OpenFolder, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = Self::chosen(paths.await, &this, PathFor::Folder, cx) else { return };
            let Some(path) = paths.into_iter().next() else { return };
            this.update_in(cx, |this, window, cx| this.open_path(path, window, cx)).ok();
        })
        .detach();
    }

    /// No folder open in the window: its tabs close (asked about unsaved work first) and
    /// it's left on an empty folder of Null's own, to open another from.
    pub(super) fn close_folder(&mut self, _: &CloseFolder, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scratch) = crate::session::scratch_folder() else { return };
        if self.root(cx) == scratch {
            return;
        }
        self.save_session(cx);
        self.confirm_unsaved(CloseAction::SwitchProject(scratch), window, cx);
    }
}
