use super::*;

/// The program cargo built, where it says it put it (a target folder set elsewhere).
#[test]
fn the_built_program_is_where_cargo_says() {
    let artifact = |kind: &str, exe: Option<&str>| {
        serde_json::json!({ "reason": "compiler-artifact", "target": { "kind": [kind] }, "executable": exe })
            .to_string()
    };
    let messages = [
        artifact("lib", None),
        "{\"reason\":\"build-finished\",\"success\":true}".to_string(),
        artifact("bin", Some("/elsewhere/debug/helper")),
        artifact("bin", Some("/elsewhere/debug/app")),
        "not json".to_string(),
    ]
    .join("\n");
    let expected = PathBuf::from("/p/target/debug/app");
    assert_eq!(built_program(&messages, Some(&expected)), Some(PathBuf::from("/elsewhere/debug/app")));
    assert_eq!(built_program(&messages, None), None, "several, none expected: not guessed");
    assert_eq!(built_program(&artifact("bin", Some("/t/debug/one")), None), Some(PathBuf::from("/t/debug/one")));
    assert_eq!(built_program(&artifact("lib", None), None), None, "no program");
}

/// The test programs cargo built (`cargo test --no-run`), and the one with a test.
#[test]
fn test_programs_are_found_in_cargo_s_messages() {
    let artifact = |test: bool, exe: Option<&str>| {
        serde_json::json!({ "reason": "compiler-artifact", "profile": { "test": test }, "executable": exe }).to_string()
    };
    let messages =
        [artifact(false, None), artifact(true, Some("/t/deps/app-1")), artifact(false, Some("/t/app"))].join("\n");
    assert_eq!(test_programs(&messages, false), [PathBuf::from("/t/deps/app-1")]);
    // A test in src/: not in tests/'s programs (which may not list their tests).
    let in_tests = serde_json::json!({
        "reason": "compiler-artifact", "profile": { "test": true },
        "target": { "kind": ["test"] }, "executable": "/t/deps/api-2",
    });
    let messages = format!("{messages}\n{in_tests}");
    assert_eq!(test_programs(&messages, false).len(), 2);
    assert_eq!(test_programs(&messages, true), [PathBuf::from("/t/deps/app-1")]);
    // One: it, without asking it.
    let one = [PathBuf::from("/nowhere/app-1")];
    assert_eq!(program_with_test(&one, "a::b", Path::new("/")), Some(one[0].clone()));
    assert_eq!(program_with_test(&[], "a::b", Path::new("/")), None);
}

/// A test of a crate with two test programs: built, the right program found, run alone
/// under the debugger, stopped in it. `cargo test debugs_a_rust_test -- --ignored`
#[gpui::test]
#[ignore]
fn debugs_a_rust_test(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("debug-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    // As Null opens a project: by its real path (the one cargo builds with).
    let dir = dunce::canonicalize(&dir).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"twice\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
        .unwrap();
    let lib = "pub fn twice(n: i32) -> i32 {\n    n * 2\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn doubles() {\n        let got = super::twice(21);\n        assert_eq!(got, 42);\n    }\n}\n";
    std::fs::write(dir.join("src/lib.rs"), lib).unwrap();
    std::fs::write(dir.join("tests/api.rs"), "#[test]\nfn other() {}\n").unwrap();
    let built = crate::tools::command("cargo")
        .args(["test", "--no-run", "--offline", "--message-format=json-render-diagnostics"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let programs = test_programs(&String::from_utf8_lossy(&built.stdout), false);
    assert_eq!(programs.len(), 2, "{programs:?}");
    assert!(lists_test(&programs[0], "tests::doubles", &dir) != lists_test(&programs[1], "tests::doubles", &dir));
    let program = program_with_test(&programs, "tests::doubles", &dir).expect("one has it");
    assert!(program.file_name().unwrap().to_string_lossy().starts_with("twice-"), "{program:?}");
    let debugger = cx.new(|_| crate::debugger::Debugger::default());
    // At `assert_eq!(got, 42);` (line 10, from 0: 9).
    let at = crate::editor::Breakpoint { line: 9, condition: None };
    let args = vec!["tests::doubles".into(), "--exact".into(), "--nocapture".into(), "--test-threads=1".into()];
    debugger.update(cx, |d, cx| {
        let run = crate::debugger::Run { args, ..crate::debugger::Run::new(program, dir.clone()) };
        d.start(run, vec![(dir.join("src/lib.rs"), vec![at])], Vec::new(), cx)
    });
    let mut stopped = None;
    for _ in 0..600 {
        cx.run_until_parked();
        stopped = debugger.read_with(cx, |d, _| match &d.state {
            crate::debugger::DebugState::Stopped(stop) => Some(stop.clone()),
            _ => None,
        });
        if stopped.is_some() && stopped.as_ref().is_some_and(|s| !s.locals.is_empty()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let output = debugger.read_with(cx, |d, _| format!("{:?}\n{}", d.state, d.output));
    let stop = stopped.unwrap_or_else(|| panic!("never stopped in the test: {output}"));
    assert_eq!(stop.place.as_ref().map(|(_, line)| *line), Some(9));
    assert!(stop.locals.iter().any(|(n, v)| n == "got" && v == "42"), "{:?}", stop.locals);
    debugger.update(cx, |d, cx| d.stop(cx));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_moved_file_is_found_by_its_text() {
    let dir = crate::tools::test_dir("moves");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("new")).unwrap();
    let print = crate::editor::fingerprint("fn a() {}\n");
    std::fs::write(dir.join("b.rs"), "fn a() {}\n").unwrap();
    std::fs::write(dir.join("other.rs"), "fn other() {}\n").unwrap();
    // a.rs renamed to b.rs, in the same burst as another file.
    let changed = [dir.join("a.rs"), dir.join("b.rs"), dir.join("other.rs")];
    assert_eq!(moved_to(&dir.join("a.rs"), print, &changed, &[]), Some((dir.join("a.rs"), dir.join("b.rs"))));
    // Already open elsewhere: not a move.
    assert_eq!(moved_to(&dir.join("a.rs"), print, &changed, &[dir.join("b.rs")]), None);
    // Two files with the same text: can't tell which, so neither.
    std::fs::write(dir.join("c.rs"), "fn a() {}\n").unwrap();
    assert_eq!(moved_to(&dir.join("a.rs"), print, &[changed.to_vec(), vec![dir.join("c.rs")]].concat(), &[]), None);
    // Its folder moved: the folder is what moved, so the others in it follow too.
    std::fs::write(dir.join("new/a.rs"), "fn a() {}\n").unwrap();
    let changed = [dir.join("old"), dir.join("new"), dir.join("new/a.rs")];
    assert_eq!(moved_to(&dir.join("old/a.rs"), print, &changed, &[]), Some((dir.join("old"), dir.join("new"))));
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn replacing_across_files_keeps_each_file_s_encoding(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("replace-enc");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("latin.txt"), b"caf\xe9 noir\n").unwrap();
    std::fs::write(dir.join("utf8.txt"), "café noir\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update(cx, |w, cx| {
        let query = crate::search::SearchQuery { text: "noir".into(), ..Default::default() };
        let targets = [(dir.join("latin.txt"), None), (dir.join("utf8.txt"), None)];
        w.replace_in_files(&query, "crème", &targets, cx);
        // Something Windows-1252 can't hold: that file is left as it was.
        let query = crate::search::SearchQuery { text: "crème".into(), ..Default::default() };
        w.replace_in_files(&query, "crème 😀", &targets[..1], cx);
    });
    assert_eq!(std::fs::read(dir.join("latin.txt")).unwrap(), b"caf\xe9 cr\xe8me\n");
    assert_eq!(std::fs::read_to_string(dir.join("utf8.txt")).unwrap(), "café crème\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// The git lists, as a person goes through them: Review Changes and ↵ opens a file's
/// changes, a file's history and ↵ on a commit compares with it, Commit with a file
/// left out (⇥) commits the rest.
#[gpui::test]
#[cfg(unix)]
fn git_lists_do_what_their_rows_say(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("git-lists");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        crate::tools::command("git").arg("-C").arg(&dir).args(args).output().map(|o| o.status.success())
    };
    if !git(&["init", "-q"]).unwrap_or(false) {
        return; // No git here.
    }
    git(&["config", "user.name", "t"]).unwrap();
    git(&["config", "user.email", "t@t"]).unwrap();
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    git(&["add", "-A"]).unwrap();
    git(&["commit", "-qm", "first"]).unwrap();
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    git(&["commit", "-qam", "second"]).unwrap();
    // Now changed: a.txt (a line added), b.txt.
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b2\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    };
    settle(cx);
    assert_eq!(workspace.read_with(cx, |w, _| w.repo.status.len()), 2);

    // Review Changes (from the History tab, left showing): the Git view at its changes,
    // read again; a file's row opens it with its changes to review.
    let view = workspace.read_with(cx, |w, _| w.git_view.clone());
    view.update(cx, |v, cx| v.show_tab(crate::git::view::Tab::History, cx));
    settle(cx);
    workspace.update_in(cx, |w, window, cx| w.review_changes(&ReviewChanges, window, cx));
    assert!(view.read_with(cx, |v, _| v.tab == crate::git::view::Tab::Changes));
    for _ in 0..100 {
        settle(cx);
        if view.read_with(cx, |v, _| v.files.len() == 2) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(workspace.read_with(cx, |w, _| w.sidebar_git), "the Git view shown");
    // By keys: the list has them; Space takes the first file out of the commit, and
    // back in. Tab to the message: Space types there; Esc, back to the list.
    let kept = |cx: &mut gpui::VisualTestContext| {
        view.read_with(cx, |v, _| v.files.iter().map(|f| f.kept).collect::<Vec<_>>())
    };
    let before = kept(cx);
    cx.simulate_keystrokes("space");
    settle(cx);
    assert_ne!(kept(cx), before, "Space in the list");
    cx.simulate_keystrokes("space");
    settle(cx);
    assert_eq!(kept(cx), before);
    cx.simulate_keystrokes("tab");
    settle(cx);
    cx.simulate_input("a b");
    cx.simulate_keystrokes("space");
    assert_eq!(view.read_with(cx, |v, cx| v.summary.read(cx).text().to_string()), "a b ", "typed, not toggled");
    assert_eq!(kept(cx), before);
    cx.simulate_keystrokes("escape");
    view.update(cx, |v, cx| v.summary.update(cx, |i, cx| i.set_text("", cx)));
    settle(cx);
    let a = dunce::canonicalize(dir.join("a.txt")).unwrap();
    workspace.update_in(cx, |w, window, cx| {
        let view = w.git_view.clone();
        w.git_view_event(&view, &crate::git::view::GitViewEvent::Open(a.clone()), window, cx)
    });
    settle(cx);
    workspace.update(cx, |w, cx| {
        let editor = w.active_editor().unwrap().read(cx);
        assert_eq!(editor.file_name(), "a.txt");
        assert!(editor.in_review(), "the file opened without its changes");
    });

    // a.txt's history, ↵ on the older commit: compared with "one".
    workspace.update_in(cx, |w, window, cx| w.file_history(&FileHistory, window, cx));
    settle(cx);
    cx.simulate_keystrokes("down enter");
    settle(cx);
    workspace.update(cx, |w, cx| {
        let editor = w.active_editor().unwrap().read(cx);
        assert!(editor.in_review());
        assert_eq!(editor.review_base(), Some("one\n"));
    });

    // Commit… with a.txt left out: only b.txt is committed.
    workspace.update_in(cx, |w, window, cx| w.commit_all(&CommitAll, window, cx));
    settle(cx);
    view.update(cx, |v, cx| {
        let ix = v.files.iter().position(|f| f.path.ends_with("a.txt")).unwrap();
        v.toggle_file_for_test(ix, cx);
    });
    cx.simulate_input("only b");
    cx.simulate_keystrokes("secondary-enter");
    for _ in 0..100 {
        settle(cx);
        if view.read_with(cx, |v, _| !v.committing) && view.read_with(cx, |v, cx| v.summary.read(cx).text().is_empty())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let committed = crate::tools::command("git")
        .arg("-C")
        .arg(&dir)
        .args(["show", "--name-only", "--format=%s", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&committed.stdout).split_whitespace().collect::<Vec<_>>(),
        ["only", "b", "b.txt"]
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// Revert to Saved: the saved text back, the file clean; ⌘Z brings the changes back.
/// The welcome keeps the keys while it shows, even when a file opened behind it takes them.
#[gpui::test]
fn the_welcome_keeps_the_keys(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("welcome-keys");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.show_welcome(window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |w, _| w.active_editor().cloned().unwrap());
    editor.update_in(cx, |e, window, cx| window.focus(&e.focus_handle(cx)));
    workspace.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let welcome = workspace.read_with(cx, |w, _| w.welcome.as_ref().map(|(w, _)| w.clone()).unwrap());
    cx.update(|window, cx| {
        assert!(welcome.focus_handle(cx).contains_focused(window, cx), "the file behind took the keys")
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Going to a line from a list that had the keys (the Git panel's branches): the keys
/// go to the code, where the caret went.
#[gpui::test]
fn going_to_a_line_gives_the_code_the_keys(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("go-to-line-focus");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.run_until_parked();
    let elsewhere = cx.update(|_, cx| cx.focus_handle());
    cx.update(|window, _| window.focus(&elsewhere));
    workspace.update_in(cx, |w, window, cx| w.go_to_line(&GoToLine, window, cx));
    cx.run_until_parked();
    let palette = workspace.read_with(cx, |w, _| w.palette.as_ref().map(|(p, _)| p.clone()).unwrap());
    palette.update(cx, |_, cx| cx.emit(PaletteEvent::GoToLine(3)));
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |w, _| w.active_editor().cloned().unwrap());
    cx.update(|window, cx| assert!(editor.focus_handle(cx).is_focused(window), "the keys stayed in the list"));
    std::fs::remove_dir_all(&dir).ok();
}

/// New File in Project from ⌘K, the keys in the code: the name asked in the files, the
/// file made beside the open one.
#[gpui::test]
fn new_file_in_project_from_the_commands(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("new-in-project");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/a.txt"), "a\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("sub/a.txt"), window, cx));
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |w, _| w.active_editor().cloned().unwrap());
    editor.update_in(cx, |e, window, cx| {
        window.focus(&e.focus_handle(cx));
        window.dispatch_action(Box::new(crate::file_tree::NewFile), cx);
    });
    cx.run_until_parked();
    cx.simulate_input("b.txt");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(dir.join("sub/b.txt").is_file());
    std::fs::remove_dir_all(&dir).ok();
}

/// Another project opened in the window (Open Recent): its own settings at once, not
/// the last one's until the window's next activated.
#[gpui::test]
fn switching_project_takes_its_settings(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("switch-settings");
    let _ = std::fs::remove_dir_all(&dir);
    let (ours, other) = (dir.join("ours"), dir.join("other"));
    std::fs::create_dir_all(&other).unwrap();
    let file = crate::settings::project_file(&ours);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ \"indent_size\": 3 }\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings { indent_size: 4, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = other.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    assert_eq!(cx.update(|_, cx| cx.global::<Settings>().indent_size), 4);
    workspace.update_in(cx, |w, window, cx| w.switch_project(ours.clone(), window, cx));
    assert_eq!(cx.update(|_, cx| cx.global::<Settings>().indent_size), 3);
    std::fs::remove_dir_all(&dir).ok();
}

/// A named pipe isn't opened (reading it would wait for a writer: the window hung).
#[gpui::test]
#[cfg(unix)]
fn a_pipe_is_not_opened(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("pipe-open");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pipe = dir.join("pipe");
    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(pipe.clone(), window, cx);
        assert!(w.tabs.iter().all(|t| t.editor.read(cx).path() != Some(pipe.as_path())));
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A backup of a file changed on disk under its edits keeps no fingerprint: brought back
/// after a crash, the file still reads as changed (the disk as it is then isn't the
/// version the edits started from).
#[test]
fn a_backup_remembers_a_file_changed_on_disk() {
    let dir = crate::tools::test_dir("backup-changed");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, "theirs\n").unwrap();
    let backups = Workspace::backups_of(vec![
        (Some(file.clone()), "mine\n".into(), true),
        (Some(file.clone()), "mine\n".into(), false),
    ]);
    assert_eq!(backups[0].disk, None);
    assert_eq!(backups[1].disk, crate::session::disk_fingerprint(&file));
}

/// An AI task's change undone hunk by hunk: once the file's reviewed, the disk has
/// what was decided, not what the task wrote (Undo All writes it, so must this).
#[gpui::test]
fn a_task_s_change_undone_in_review_is_undone_on_disk(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("task-review-undo");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, "one\nTWO\nthree\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.ai_task = Some(AiTaskRun {
            title: "shout".into(),
            state: TaskState::Review(vec![crate::ai::task::FileChange {
                path: file.clone(),
                kind: crate::ai::task::ChangeKind::Changed,
                added: 1,
                removed: 1,
                before: "one\ntwo\nthree\n".into(),
                after: "one\nTWO\nthree\n".into(),
                yours_too: false,
            }]),
            child: Default::default(),
            stop: Default::default(),
            yours: HashSet::new(),
            before: None,
            asking: None,
            _task: None,
        });
        w.open_file(file.clone(), window, cx);
    });
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |w, _| w.active_editor().cloned().unwrap());
    editor.update_in(cx, |e, window, cx| {
        e.start_review("one\ntwo\nthree\n".into(), cx);
        e.set_caret_point((1, 0), cx);
        window.focus(&e.focus_handle(cx));
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\ntwo\nthree\n");
    assert!(workspace.read_with(cx, |w, _| w.ai_task.is_none()), "every change reviewed");
    std::fs::remove_dir_all(&dir).ok();
}

/// A task's changes decided one by one from AI's bubble, the file not open: each
/// shown line by line, kept or undone on disk; then the task's done.
#[gpui::test]
fn a_task_s_changes_decided_in_the_bubble(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("task-bubble-review");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.txt");
    let (before, after) = ("one\ntwo\nthree\nfour\nfive\n", "ONE\ntwo\nthree\nfour\nFIVE\nsix\n");
    std::fs::write(&file, after).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update(cx, |w, cx| {
        w.ai_task = Some(AiTaskRun {
            title: "shout".into(),
            state: TaskState::Review(vec![crate::ai::task::FileChange {
                path: file.clone(),
                kind: crate::ai::task::ChangeKind::Changed,
                added: 3,
                removed: 2,
                before: before.into(),
                after: after.into(),
                yours_too: false,
            }]),
            child: Default::default(),
            stop: Default::default(),
            yours: HashSet::new(),
            before: None,
            asking: None,
            _task: None,
        });
        w.refresh_bubble_review(cx);
        let rows = w.ai_drawer.read(cx).review.clone();
        assert_eq!(rows.len(), 1);
        let hunks: Vec<_> = rows[0].hunks.iter().map(|h| (h.line, h.old.clone(), h.new.clone())).collect();
        assert_eq!(
            hunks,
            [
                (1, vec!["one".to_string()], vec!["ONE".to_string()]),
                (5, vec!["five".to_string()], vec!["FIVE".to_string(), "six".to_string()]),
            ]
        );
        // The first kept, then the one left undone.
        w.decide_change(&file, Some(0), true, cx);
        assert_eq!(w.ai_drawer.read(cx).review[0].left(), 1);
        w.decide_change(&file, Some(0), false, cx);
    });
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "ONE\ntwo\nthree\nfour\nfive\n");
    workspace.read_with(cx, |w, cx| {
        assert!(w.ai_task.is_none(), "every change decided");
        assert!(w.ai_drawer.read(cx).review.is_empty());
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A task at work: a file open shows what it changed as it changes it, only to watch
/// (the caret where it was, ⇥ the code's); when it's done, the review takes over.
#[gpui::test]
fn a_task_s_changes_show_in_open_files_as_it_works(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("task-live-changes");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.ai_task = Some(AiTaskRun {
            title: "shout".into(),
            state: TaskState::Running,
            child: Default::default(),
            stop: Default::default(),
            yours: HashSet::new(),
            before: Some(Arc::new(crate::ai::task::Snapshot::take(&dir))),
            asking: None,
            _task: None,
        });
        w.open_file(file.clone(), window, cx);
    });
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |w, _| w.active_editor().cloned().unwrap());
    editor.update(cx, |e, cx| e.set_caret_point((2, 1), cx));
    // The task writes; the watcher says so.
    std::fs::write(&file, "one\nTWO\nthree\n").unwrap();
    workspace.update(cx, |w, cx| w.files_changed(vec![file.clone()], cx));
    editor.read_with(cx, |e, _| {
        assert_eq!(e.buffer.to_string(), "one\nTWO\nthree\n");
        assert!(e.live_review() && e.review_left() == 1, "shown as it works");
        assert_eq!(e.caret_point(), (2, 1), "the caret stays");
    });
    // ⇥ types, as in any file: nothing's decided while it works.
    editor.update_in(cx, |e, window, cx| window.focus(&e.focus_handle(cx)));
    cx.simulate_keystrokes("tab");
    editor.update(cx, |e, cx| {
        assert_ne!(e.buffer.to_string(), "one\nTWO\nthree\n", "⇥ the code's while it works");
        assert!(e.live_review());
        assert!(e.revert_to_disk(cx));
    });
    // Done: the review takes over, to decide.
    workspace.update_in(cx, |w, window, cx| {
        let changes = w.ai_task.as_ref().and_then(|r| r.before.clone()).unwrap().changes(&dir);
        w.task_finished(Ok("Shouted.".into()), changes, cx);
        w.show_task_changes(window, cx);
    });
    editor.read_with(cx, |e, _| assert!(e.in_review() && !e.live_review(), "to decide now"));
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn revert_to_saved_takes_the_file_back(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("revert-saved");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "saved\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let file = dir.join("a.txt");
    workspace.update_in(cx, |w, window, cx| w.open_file(file, window, cx));
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |w, _| w.active_editor().cloned().unwrap());
    editor.update(cx, |e, cx| {
        e.restore_unsaved("saved\nchanged\n", cx);
        assert!(e.buffer.is_dirty());
    });
    workspace.update(cx, |w, cx| w.revert_to_saved(cx));
    editor.read_with(cx, |e, _| {
        assert_eq!(e.buffer.to_string(), "saved\n");
        assert!(!e.buffer.is_dirty());
    });
    editor.update_in(cx, |e, window, cx| window.focus(&e.focus_handle(cx)));
    cx.simulate_keystrokes("secondary-z");
    editor.read_with(cx, |e, _| assert_eq!(e.buffer.to_string(), "saved\nchanged\n", "⌘Z brings the changes back"));
    // The saved file unreadable now (Unix's permissions): the changes stay, still unsaved.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("a.txt"), std::fs::Permissions::from_mode(0o000)).unwrap();
        workspace.update(cx, |w, cx| w.revert_to_saved(cx));
        editor.read_with(cx, |e, _| {
            assert_eq!(e.buffer.to_string(), "saved\nchanged\n");
            assert!(e.buffer.is_dirty(), "not marked saved");
        });
        std::fs::set_permissions(dir.join("a.txt"), std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A terminal's menu: Copy only with something selected.
/// Hidden by name: a name's pattern characters matched as they are.
#[test]
fn hidden_names_are_matched_as_written() {
    assert_eq!(gitignore_literal("a[1].txt"), "a\\[1\\].txt");
    assert_eq!(gitignore_literal("*"), "\\*");
    assert_eq!(gitignore_literal("x "), "x\\ ");
    let root = std::path::Path::new("/p");
    let rules = crate::project_index::hidden_rules(root, &[format!("/{}", gitignore_literal("a[1].txt"))]);
    assert!(rules.matched(root.join("a[1].txt"), false).is_ignore());
    assert!(!rules.matched(root.join("a1.txt"), false).is_ignore());
}

#[test]
fn quitting_says_what_still_runs() {
    assert_eq!(still_running(&[]), None);
    assert_eq!(still_running(&["cargo".into()]).as_deref(), Some("cargo is still running in the terminal"));
    assert_eq!(
        still_running(&["cargo".into(), "npm".into()]).as_deref(),
        Some("2 commands are still running in the terminals")
    );
}

#[test]
fn a_terminal_s_menu() {
    let labels = |selected| terminal_menu_items(selected).iter().map(|i| i.label).collect::<Vec<_>>();
    assert_eq!(labels(false), ["Paste", "Clear", "Split Terminal", "New Terminal"]);
    assert_eq!(labels(true)[0], "Copy");
}

/// A right-click in the text: its menu, with what can be done there; an item does it and
/// closes it, as a key does.
#[gpui::test]
fn the_text_s_menu_does_what_it_says(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("text-menu");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one two\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let file = dir.join("a.txt");
    workspace.update_in(cx, |w, window, cx| w.open_file(file, window, cx));
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |w, _| w.active_editor().cloned().unwrap());
    let labels = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| {
            let _ = cx;
            w.text_menu.as_ref().map(|m| m.items.iter().map(|i| i.label).collect::<Vec<_>>())
        })
    };
    let open = |cx: &mut gpui::VisualTestContext| {
        editor.update_in(cx, |e, window, cx| {
            window.focus(&e.focus_handle(cx));
            e.selection = crate::editor::Selection { anchor: 0, head: 3 };
            cx.emit(EditorEvent::TextMenu(Default::default(), 0));
        });
        cx.run_until_parked();
    };
    open(cx);
    // No language server for it, AI off: the clipboard and formatting.
    assert_eq!(labels(cx), Some(vec!["Cut", "Copy", "Paste", "Format Document"]));
    // Copy: done, on what's selected, and the menu goes.
    workspace.update_in(cx, |w, window, cx| w.run_text_menu_item(1, window, cx));
    cx.run_until_parked();
    assert_eq!(labels(cx), None);
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("one"));
    // A key closes it, and does nothing else: the selection stays, nothing is typed.
    open(cx);
    cx.simulate_keystrokes("right");
    assert_eq!(labels(cx), None, "a key closes it");
    open(cx);
    cx.simulate_keystrokes("x");
    assert_eq!(labels(cx), None);
    editor.read_with(cx, |e, _| {
        assert_eq!(e.selection, crate::editor::Selection { anchor: 0, head: 3 }, "still selected");
        assert_eq!(e.buffer.to_string(), "one two\n", "nothing typed");
    });
    // Then keys work again.
    cx.simulate_keystrokes("right");
    editor.read_with(cx, |e, _| assert!(e.selection.range().is_empty()));
    // Go to Definition and the like: done on the word clicked, even inside a selection.
    let keys = editor.read_with(cx, |e, cx| e.focus_handle(cx));
    workspace.update_in(cx, |w, window, cx| {
        let item = TextMenuItem { label: "Here", action: Box::new(gpui::NoAction), group: false, at_click: true };
        w.text_menu = Some(TextMenu {
            keys,
            position: Default::default(),
            items: vec![item],
            clicked: Some((editor.clone(), 5)),
        });
        w.run_text_menu_item(0, window, cx);
    });
    editor.read_with(cx, |e, _| assert_eq!(e.selection, crate::editor::Selection { anchor: 5, head: 5 }));
    std::fs::remove_dir_all(&dir).ok();
}

/// Vim's :wq and :x save the file and close its tab; :q! closes it without saving.
#[gpui::test]
fn vim_write_and_quit_save_then_close(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("vim-wq");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), "saved\n").unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    for (name, command, kept) in [("a.txt", "wq", "changed\n"), ("b.txt", "q!", "saved\n"), ("c.txt", "x", "saved\n")] {
        let file = dir.join(name);
        workspace.update_in(cx, |w, window, cx| w.open_file(file, window, cx));
        cx.run_until_parked();
        let editor = workspace.read_with(cx, |w, _| w.active_editor().cloned().unwrap());
        // (:x on a file as it was saved: closed, nothing written.)
        if command != "x" {
            editor.update(cx, |e, cx| e.restore_unsaved("changed\n", cx));
        }
        workspace.update_in(cx, |w, window, cx| w.run_ex(command, window, cx));
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), kept, ":{command}");
        assert!(workspace.read_with(cx, |w, _| w.tabs.is_empty()), ":{command} closes the tab");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Copy as Rich Text: the selection's Markdown on the clipboard (the formatted copy goes
/// to the Mac's own clipboard, which tests leave alone), and in the history.
#[gpui::test]
fn copy_as_rich_text_copies_the_markdown(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("rich-text");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("notes.md"), "# Notes\n\nSome **bold** text.\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let file = dir.join("notes.md");
    workspace.update_in(cx, |w, window, cx| w.open_file(file, window, cx));
    cx.run_until_parked();
    workspace.update(cx, |w, cx| {
        w.active_editor().unwrap().update(cx, |e, _| e.selection = crate::editor::Selection { anchor: 9, head: 27 });
        w.copy_as_rich_text(cx);
    });
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|i| i.text()));
    assert_eq!(copied.as_deref(), Some("Some **bold** text"));
    std::fs::remove_dir_all(&dir).ok();
}

/// Edit Snippets… opens the snippets file for the file's language, made with a how-to.
#[gpui::test]
fn edit_snippets_opens_the_languages_file(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("edit-snippets");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.go"), "package main\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let file = dir.join("main.go");
    workspace.update_in(cx, |w, window, cx| w.open_file(file, window, cx));
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| w.edit_snippets(&EditSnippets, window, cx));
    cx.run_until_parked();
    let (name, text) = workspace.read_with(cx, |w, cx| {
        let e = w.active_editor().unwrap().read(cx);
        (e.file_name(), e.buffer.to_string())
    });
    assert_eq!(name, "go.json");
    assert!(text.starts_with("// Your snippets for Go files."), "{text}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Bookmarks by keystroke: ⌘F2 in two files, then Bookmarks… lists both and goes to
/// one; the session keeps them, and a reopened project has them back.
#[gpui::test]
fn bookmarks_are_listed_and_kept(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("bookmarks");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(dir.join("b.txt"), "alpha\nbeta\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    };
    let mark = |cx: &mut gpui::VisualTestContext, file: &str, line: usize| {
        let path = dir.join(file);
        workspace.update_in(cx, |w, window, cx| w.open_file_on(path, Some(0), window, cx));
        settle(cx);
        workspace.update_in(cx, |w, window, cx| {
            let editor = w.active_editor().unwrap();
            editor.update(cx, |e, cx| e.go_to_line(line + 1, cx));
            window.focus(&editor.focus_handle(cx));
        });
        cx.simulate_keystrokes("secondary-f2");
    };
    mark(cx, "a.txt", 2);
    mark(cx, "b.txt", 1);
    let place = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| {
            let e = w.active_editor().unwrap().read(cx);
            (e.file_name(), e.caret_point().0)
        })
    };
    // Bookmarks…: a.txt's first, as the files sort; Enter goes there.
    workspace.update_in(cx, |w, window, cx| w.show_bookmarks(&ShowBookmarks, window, cx));
    settle(cx);
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(place(cx), ("a.txt".into(), 2));
    // Kept with the session, and back in a reopened project.
    let session = workspace.read_with(cx, |w, cx| w.session(cx));
    let kept: Vec<Vec<usize>> = session.tabs.iter().map(|t| t.bookmarks.clone()).collect();
    assert_eq!(kept, vec![vec![2], vec![1]]);
    let root = dir.clone();
    let reopened = cx.new_window_entity(|window, cx| Workspace::new(root, window, cx));
    reopened.update_in(cx, |w, window, cx| w.restore_session(session, window, cx));
    settle(cx);
    let marks =
        reopened.read_with(cx, |w, cx| w.tabs.iter().map(|t| t.editor.read(cx).bookmarks.clone()).collect::<Vec<_>>());
    assert_eq!(marks, vec![vec![2], vec![1]]);
    std::fs::remove_dir_all(&dir).ok();
}

/// The palettes, by keystroke: ⌘P with a place, ⌘P ":line", ⌃G, ⌘⇧O and a name, ⌘K and
/// a command. Each row does what it says.
#[gpui::test]
fn palette_rows_go_where_they_say(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("palette-flows");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "fn alpha() {}\n\nfn beta() {\n    alpha();\n}\n").unwrap();
    std::fs::write(dir.join("notes.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    };
    // As when Null starts: the window's keys go to the workspace.
    workspace.update_in(cx, |w, window, cx| window.focus(&w.focus_handle(cx)));
    settle(cx);
    let place = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| {
            let e = w.active_editor().map(|e| e.read(cx));
            e.map(|e| (e.file_name(), e.caret_point()))
        })
    };
    // ⌘P "notes.txt:3:2": that file, line 3, column 2.
    cx.simulate_keystrokes("secondary-p");
    settle(cx);
    cx.simulate_input("notes.txt:3:2");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(place(cx), Some(("notes.txt".into(), (2, 1))));
    // ⌘P ":2", and ⌃G "4": lines in the open file.
    cx.simulate_keystrokes("secondary-p");
    settle(cx);
    cx.simulate_input(":2");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(place(cx), Some(("notes.txt".into(), (1, 0))));
    cx.simulate_keystrokes("ctrl-g");
    settle(cx);
    cx.simulate_input("4");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(place(cx).map(|(_, (line, _))| line), Some(3));
    // ⌘⇧O in lib.rs, "beta": its definition.
    cx.simulate_keystrokes("secondary-p");
    settle(cx);
    cx.simulate_input("lib.rs");
    cx.simulate_keystrokes("enter");
    settle(cx);
    cx.simulate_keystrokes("secondary-shift-o");
    settle(cx);
    cx.simulate_input("beta");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(place(cx), Some(("lib.rs".into(), (2, 3))));
    // ⌘K "toggle sidebar": the sidebar goes.
    let visible = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.global::<Settings>().sidebar_visible);
    let before = visible(cx);
    cx.simulate_keystrokes("secondary-k");
    settle(cx);
    cx.simulate_input("toggle sidebar");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_ne!(visible(cx), before);
    // A quick setting stays open to see its effect; Escape closes it.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(workspace.read_with(cx, |w, _| w.palette.is_none()));
    std::fs::remove_dir_all(&dir).ok();
}

/// Finding by keystroke: ⌘F and ↵ step through a file's matches, ⌘⇧F and ↵ opens a
/// project search's result, ⌘W and ⌘⇧T close and bring back a tab.
#[gpui::test]
fn find_search_and_tabs_by_keystroke(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("find-flows");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.rs"), "let alpha = 1;\nlet beta = alpha + alpha;\n").unwrap();
    std::fs::write(dir.join("src/b.rs"), "fn other() {}\n\n// gamma lives here\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(300));
            cx.run_until_parked();
        }
    };
    workspace.update_in(cx, |w, window, cx| window.focus(&w.focus_handle(cx)));
    settle(cx);
    let place = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| w.active_editor().map(|e| (e.read(cx).file_name(), e.read(cx).caret_point())))
    };
    cx.simulate_keystrokes("secondary-p");
    settle(cx);
    cx.simulate_input("a.rs");
    cx.simulate_keystrokes("enter");
    settle(cx);
    // ⌘F "alpha": the first one; ↵ the next, and the next.
    cx.simulate_keystrokes("secondary-f");
    settle(cx);
    cx.simulate_input("alpha");
    settle(cx);
    let lines: Vec<(usize, usize)> = (0..2)
        .map(|_| {
            cx.simulate_keystrokes("enter");
            settle(cx);
            place(cx).unwrap().1
        })
        .collect();
    assert_eq!(lines, [(1, 16), (1, 24)], "↵ goes from match to match");
    cx.simulate_keystrokes("escape");
    settle(cx);
    // ⌘⇧F "gamma", ↵: b.rs opens on that line.
    cx.simulate_keystrokes("secondary-shift-f");
    settle(cx);
    cx.simulate_input("gamma");
    settle(cx);
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(place(cx).map(|(name, (line, _))| (name, line)), Some(("b.rs".into(), 2)));
    // ⌘W closes it; ⌘⇧T brings it back.
    workspace.update_in(cx, |w, window, cx| {
        let editor = w.active_editor().unwrap().focus_handle(cx);
        window.focus(&editor);
    });
    cx.simulate_keystrokes("secondary-w");
    settle(cx);
    assert_eq!(place(cx).map(|(name, _)| name), Some("a.rs".into()));
    cx.simulate_keystrokes("secondary-shift-t");
    settle(cx);
    assert_eq!(place(cx).map(|(name, _)| name), Some("b.rs".into()));
    std::fs::remove_dir_all(&dir).ok();
}

/// Dragging a file onto a folder in the tree, with the real mouse events: it moves
/// there, and its tab follows.
#[gpui::test]
fn dragging_a_file_onto_a_folder_moves_it(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("tree-drag");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("notes.txt"), "hello\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(600));
            cx.run_until_parked();
        }
    };
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("notes.txt"), window, cx));
    settle(cx);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let file = format!("tree-row {}", dir.join("notes.txt").display());
    let folder = format!("tree-row {}", dir.join("src").display());
    let (file, folder): (&'static str, &'static str) = (file.leak(), folder.leak());
    let from = cx.debug_bounds(file).expect("the file's row is drawn").center();
    let to = cx.debug_bounds(folder).expect("the folder's row is drawn").center();
    let none = gpui::Modifiers::default();
    cx.simulate_mouse_down(from, gpui::MouseButton::Left, none);
    for step in 1..=6 {
        let t = step as f32 / 6.;
        let p = gpui::point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        cx.simulate_mouse_move(p, gpui::MouseButton::Left, none);
    }
    cx.simulate_mouse_up(to, gpui::MouseButton::Left, none);
    settle(cx);
    assert!(dir.join("src/notes.txt").is_file() && !dir.join("notes.txt").exists());
    workspace.update(cx, |w, cx| {
        assert_eq!(w.active_editor().unwrap().read(cx).path(), Some(dir.join("src/notes.txt").as_path()));
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Clicks inside the palette and Settings leave the keyboard there: after clicking a
/// quick setting, typing goes on in the palette; after clicking a switch in Settings,
/// Escape still closes it.
#[gpui::test]
fn clicks_in_the_palette_and_settings_keep_the_keyboard(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("overlay-clicks");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| window.focus(&w.focus_handle(cx)));
    cx.run_until_parked();
    // ⌘K, a click on its first quick setting (it stays open), then typing: the query.
    cx.simulate_keystrokes("secondary-k");
    cx.run_until_parked();
    let row = cx.debug_bounds("palette-row 0").expect("a row is drawn").center();
    cx.simulate_click(row, Default::default());
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.palette.is_some()), "a quick setting keeps the palette open");
    cx.simulate_input("wrap");
    cx.run_until_parked();
    let query = workspace.read_with(cx, |w, cx| w.palette.as_ref().map(|(p, _)| p.read(cx).query().to_string()));
    assert_eq!(query.as_deref(), Some("wrap"), "typing after the click goes to the palette");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    // ⌘F in a file, a click on "Match case", then more typing: still the find field's.
    std::fs::write(dir.join("a.txt"), "Alpha alpha\n").unwrap();
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-f");
    cx.run_until_parked();
    cx.simulate_input("al");
    cx.run_until_parked();
    let case = cx.debug_bounds("find case").expect("the button is drawn").center();
    cx.simulate_click(case, Default::default());
    cx.run_until_parked();
    cx.simulate_input("pha");
    cx.run_until_parked();
    let (find, text) = workspace.read_with(cx, |w, cx| {
        let e = w.active_editor().unwrap().read(cx);
        (e.find_query(cx), e.buffer.to_string())
    });
    assert_eq!(text, "Alpha alpha\n", "nothing typed into the file");
    let find = find.expect("the find bar is open");
    assert!(find.case_sensitive && find.text == "alpha", "{find:?}");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    // Settings, a click on a switch, then Escape: closed.
    cx.simulate_keystrokes("secondary-,");
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.settings_panel.is_some()), "⌘, opens Settings");
    workspace.update_in(cx, |w, _, cx| {
        if let Some((panel, _)) = &w.settings_panel {
            panel.update(cx, |p, cx| {
                p.show_section(crate::settings_panel::Section::Editor);
                cx.notify();
            });
        }
    });
    cx.run_until_parked();
    let wrap = cx.debug_bounds("toggle wrap").expect("the switch is drawn").center();
    let before = cx.update(|_, cx| cx.global::<Settings>().word_wrap);
    cx.simulate_click(wrap, Default::default());
    cx.run_until_parked();
    assert_ne!(cx.update(|_, cx| cx.global::<Settings>().word_wrap), before, "the switch switched");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.settings_panel.is_none()), "Escape closes Settings after a click");
    std::fs::remove_dir_all(&dir).ok();
}

/// Compare with Saved shows what was typed since saving, to keep or take back;
/// Compare with Clipboard, how the file differs from the clipboard.
#[gpui::test]
fn comparing_with_saved_and_with_the_clipboard(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("compare");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.run_until_parked();
    cx.simulate_input("zero\n");
    let text = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| w.active_editor().unwrap().read(cx).buffer.to_string())
    };
    assert_eq!(text(cx), "zero\none\ntwo\n");
    workspace.update_in(cx, |w, window, cx| w.compare_with_saved(window, cx));
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, cx| w.active_editor().unwrap().read(cx).in_review()));
    // Esc takes the change back: as saved.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(text(cx), "one\ntwo\n");
    // The clipboard has another version: its difference shows, and is taken.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\nTWO\n".into()));
    workspace.update_in(cx, |w, window, cx| w.compare_with_clipboard(window, cx));
    cx.run_until_parked();
    let base = workspace.read_with(cx, |w, cx| w.active_editor().unwrap().read(cx).review_base().map(str::to_string));
    assert_eq!(base.as_deref(), Some("one\nTWO\n"));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(text(cx), "one\nTWO\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// Markdown wraps while code doesn't; ⌃⌥Z in each switches its own kind.
#[gpui::test]
fn prose_wraps_on_its_own_setting(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("prose-wrap");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let long = "word ".repeat(200);
    std::fs::write(dir.join("notes.md"), format!("{long}\n")).unwrap();
    std::fs::write(dir.join("main.rs"), format!("// {long}\n")).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let wraps = |cx: &mut gpui::VisualTestContext, name: &str| {
        let path = dir.join(name);
        workspace.update_in(cx, |w, window, cx| w.open_file(path, window, cx));
        cx.run_until_parked();
        workspace.read_with(cx, |w, cx| w.active_editor().unwrap().read(cx).wrap.is_on())
    };
    assert!(wraps(cx, "notes.md"), "Markdown wraps by default");
    assert!(!wraps(cx, "main.rs"), "code doesn't");
    // ⌃⌥Z in the Markdown file: prose stops wrapping, code is left as it was.
    wraps(cx, "notes.md");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "ctrl-alt-z" } else { "alt-z" });
    cx.run_until_parked();
    let (prose, code) = cx.update(|_, cx| (cx.global::<Settings>().wrap_prose, cx.global::<Settings>().word_wrap));
    assert_eq!((prose, code), (false, false));
    assert!(!wraps(cx, "notes.md"));
    // ⌥Z in the code: code wraps, prose stays off.
    wraps(cx, "main.rs");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "ctrl-alt-z" } else { "alt-z" });
    cx.run_until_parked();
    let (prose, code) = cx.update(|_, cx| (cx.global::<Settings>().wrap_prose, cx.global::<Settings>().word_wrap));
    assert_eq!((prose, code), (false, true));
    std::fs::remove_dir_all(&dir).ok();
}

/// Tests run side by side: two with the same scratch folder overwrite each other's
/// files (it happened). Every folder name in the tests is its own.
#[test]
fn tests_use_folders_of_their_own() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let pattern = regex::Regex::new(r#"test_dir\(&?(?:format!\()?"([A-Za-z0-9{}-]+)""#).unwrap();
    let mut names: Vec<String> = Vec::new();
    for entry in
        ignore::Walk::new(&src).filter_map(Result::ok).filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
    {
        let text = std::fs::read_to_string(entry.path()).unwrap();
        names.extend(pattern.captures_iter(&text).map(|c| c[1].to_string()));
    }
    let mut seen = std::collections::HashSet::new();
    let shared: Vec<&String> = names.iter().filter(|n| !seen.insert(*n)).collect();
    assert!(names.len() > 20, "found {} folder names: the pattern no longer matches", names.len());
    assert!(shared.is_empty(), "tests share scratch folders: {shared:?}");
}

/// A right-click on a tab, then a pick from its menu: the keyboard is still the
/// editor's, so typing goes on where it was.
#[gpui::test]
fn after_a_tab_s_menu_typing_goes_on_in_the_editor(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("tab-menu-typing");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.run_until_parked();
    let tab = cx.debug_bounds("tab a.txt").expect("the tab is drawn").center();
    cx.simulate_event(gpui::MouseDownEvent {
        position: tab,
        button: gpui::MouseButton::Right,
        modifiers: Default::default(),
        click_count: 1,
        first_mouse: false,
    });
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.tab_menu.is_some()), "the menu opened");
    let copy = cx.debug_bounds("tab-menu Copy Path").expect("the menu is drawn").center();
    cx.simulate_click(copy, Default::default());
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.tab_menu.is_none()), "picking an item closes the menu");
    cx.simulate_input("x");
    cx.run_until_parked();
    workspace.read_with(cx, |w, cx| {
        assert_eq!(w.active_editor().unwrap().read(cx).buffer.to_string(), "xa\n");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// The tab's menu and the text's by keys: arrows, Return, Esc; the keys back in the
/// file after.
#[gpui::test]
fn menus_by_keys(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("menus-by-keys");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| w.show_tab_menu(&ShowTabMenu, window, cx));
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.tab_menu.is_some() && w.menu_selected == Some(0)));
    cx.simulate_keystrokes("down");
    assert_eq!(workspace.read_with(cx, |w, _| w.menu_selected), Some(1));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.tab_menu.is_none()));
    cx.simulate_input("x");
    cx.run_until_parked();
    workspace.read_with(cx, |w, cx| assert_eq!(w.active_editor().unwrap().read(cx).buffer.to_string(), "xa\n"));
    // Shift+F10 in the text: its menu; down down, Return runs Copy (Cut, Copy, Paste…),
    // and the keys are back in the text.
    cx.simulate_keystrokes("shift-f10");
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.text_menu.is_some()));
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.text_menu.is_none()));
    cx.simulate_input("y");
    cx.run_until_parked();
    workspace.read_with(cx, |w, cx| assert_eq!(w.active_editor().unwrap().read(cx).buffer.to_string(), "xya\n"));
    std::fs::remove_dir_all(&dir).ok();
}

/// Discard Changes… on a file: asked first, then back to its last commit, the open tab too.
#[gpui::test]
#[cfg(unix)]
fn a_files_changes_are_discarded(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("discard-file");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| crate::tools::command("git").arg("-C").arg(&dir).args(args).output();
    if git(&["init", "-q", "-b", "main"]).is_err() {
        return; // No git here.
    }
    git(&["config", "user.name", "t"]).unwrap();
    git(&["config", "user.email", "t@t"]).unwrap();
    std::fs::write(dir.join("f.txt"), "one\n").unwrap();
    git(&["add", "-A"]).unwrap();
    git(&["commit", "-qm", "first"]).unwrap();
    std::fs::write(dir.join("f.txt"), "ONE\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let file = dir.join("f.txt");
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(file.clone(), window, cx);
        w.discard_changes(file.clone(), git::FileStatus::Modified, window, cx);
    });
    // Cancel first: nothing changes.
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "ONE\n");
    workspace.update_in(cx, |w, window, cx| w.discard_changes(file.clone(), git::FileStatus::Modified, window, cx));
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n");
    workspace.read_with(cx, |w, cx| assert_eq!(w.active_editor().unwrap().read(cx).buffer.to_string(), "one\n"));
    std::fs::remove_dir_all(&dir).ok();
}

/// Several folders: added to the window, kept in its session and back with it when its
/// folder opens again; removed, gone; one inside another, or the same twice, isn't added.
#[gpui::test]
fn a_window_keeps_its_folders(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("window-folders");
    let _ = std::fs::remove_dir_all(&dir);
    for folder in ["api/src", "web"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    let dir = dunce::canonicalize(&dir).unwrap();
    let (api, web) = (dir.join("api"), dir.join("web"));
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = api.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.add_roots(vec![web.clone(), api.join("src"), web.clone()], window, cx);
        assert_eq!(w.roots().all(), [api.clone(), web.clone()]);
        assert_eq!(w.session(cx).roots, std::slice::from_ref(&web));
        assert_eq!(w.roots().display(&web.join("page.tsx")), Path::new("web").join("page.tsx").display().to_string());
    });
    // Its folder opened again (as from Recent): the other comes back.
    let session = workspace.read_with(cx, |w, cx| w.session(cx));
    let root = api.clone();
    let (again, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    again.update_in(cx, |w, window, cx| {
        w.restore_session(session, window, cx);
        assert_eq!(w.roots().all(), [api.clone(), web.clone()]);
        w.remove_root(web.clone(), window, cx);
        assert_eq!(w.roots().all(), std::slice::from_ref(&api));
        assert!(w.session(cx).roots.is_empty());
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Undo Last Commit, then Commit: the message is back in the field, ↵ commits again.
#[gpui::test]
#[cfg(unix)]
fn an_undone_commit_s_message_waits_in_commit(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("undo-commit-flow");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = crate::tools::command("git").arg("-C").arg(&dir).args(args).output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if git(&["init", "-q"]).is_err() {
        return; // No git here.
    }
    git(&["config", "user.name", "t"]).unwrap();
    git(&["config", "user.email", "t@t"]).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    git(&["add", "-A"]).unwrap();
    git(&["commit", "-qm", "first"]).unwrap();
    std::fs::write(dir.join("a.txt"), "ab\n").unwrap();
    git(&["commit", "-qam", "Add b"]).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    };
    settle(cx);
    workspace.update_in(cx, |w, window, cx| w.undo_last_commit(&UndoLastCommit, window, cx));
    settle(cx);
    assert_eq!(git(&["log", "-1", "--format=%s"]).unwrap(), "first");
    // Commit…: the Git view, its message the undone commit's, the keys in it.
    workspace.update_in(cx, |w, window, cx| w.commit_all(&CommitAll, window, cx));
    settle(cx);
    let view = workspace.read_with(cx, |w, _| w.git_view.clone());
    assert_eq!(view.read_with(cx, |v, cx| v.summary.read(cx).text().to_string()), "Add b");
    for _ in 0..100 {
        settle(cx);
        if view.read_with(cx, |v, _| !v.files.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    cx.simulate_keystrokes("secondary-enter");
    for _ in 0..100 {
        settle(cx);
        if git(&["log", "-1", "--format=%s"]).unwrap() == "Add b" {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(git(&["log", "-1", "--format=%s"]).unwrap(), "Add b");
    // Nothing left: Commit… says so, and the keyboard stays out of the hidden message.
    for _ in 0..100 {
        settle(cx);
        if workspace.read_with(cx, |w, _| w.repo.status.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    workspace.update_in(cx, |w, window, cx| {
        window.focus(&w.focus_handle);
        w.commit_all(&CommitAll, window, cx);
    });
    settle(cx);
    workspace.read_with(cx, |w, _| {
        assert_eq!(w.notices.shown.as_ref().map(|(n, _)| n.as_str()), Some("Nothing to commit."));
    });
    cx.update(|window, cx| {
        let summary = view.read(cx).summary.focus_handle(cx);
        assert!(!summary.is_focused(window), "focus went to a message that isn't shown");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// No git: a file's history is what Null wrote over. ↵ on it compares, change by change.
#[gpui::test]
fn history_without_git_keeps_what_saves_replaced(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("history-no-git");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("notes.txt");
    std::fs::write(&file, "one\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    };
    workspace.update_in(cx, |w, window, cx| w.open_file(file.clone(), window, cx));
    let editor = workspace.read_with(cx, |w, _| w.active_editor().unwrap().clone());
    editor.update(cx, |e, cx| {
        e.restore_unsaved("one\ntwo\n", cx);
        assert!(e.save_to_disk(cx));
    });
    workspace.update_in(cx, |w, window, cx| w.file_history(&FileHistory, window, cx));
    settle(cx);
    cx.simulate_keystrokes("enter");
    settle(cx);
    editor.read_with(cx, |e, _| {
        assert!(e.in_review(), "compared with the version saved over");
        assert_eq!(e.review_base(), Some("one\n"));
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Copy two things, then Paste from History and ↵ on the older: pasted, as it was copied.
#[gpui::test]
fn an_older_copy_pastes_from_the_history(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("clipboard-history");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, "alpha\nbeta\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(file.clone(), window, cx));
    let editor = workspace.read_with(cx, |w, _| w.active_editor().unwrap().clone());
    // Copy "alpha", then "beta" (each its whole line), then go to the end.
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c down cmd-c cmd-down"
    } else {
        "ctrl-c down ctrl-c ctrl-end"
    });
    workspace.update_in(cx, |w, window, cx| w.paste_from_history(&PasteFromHistory, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert_eq!(e.buffer.to_string(), "alpha\nbeta\nalpha\n"));
    std::fs::remove_dir_all(&dir).ok();
}

/// A file changed on disk under unsaved edits: saving asks before writing over it,
/// auto-save leaves it be, and Cancel writes nothing.
#[gpui::test]
fn saving_over_a_file_changed_on_disk_asks(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("save-conflict");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("f.txt");
    std::fs::write(&file, "one\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(file.clone(), window, cx));
    let editor = workspace.read_with(cx, |w, _| w.active_editor().unwrap().clone());
    editor.update(cx, |e, cx| e.restore_unsaved("mine\n", cx));
    std::fs::write(&file, "theirs\n").unwrap();
    editor.update(cx, |e, cx| e.reload_from_disk(cx));
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| e.disk_changed));
    // Auto-save doesn't write over it.
    cx.update(|_, cx| Workspace::save_if_named(&editor, cx));
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n");
    // A save asks; Cancel keeps theirs on disk and mine in the editor.
    editor.update(cx, |e, cx| e.save_to_disk(cx));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "asked before writing over it");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n");
    assert_eq!(editor.read_with(cx, |e, _| e.buffer.to_string()), "mine\n");
    // Save Mine writes it.
    editor.update(cx, |e, cx| e.save_to_disk(cx));
    cx.run_until_parked();
    cx.simulate_prompt_answer("Save Mine");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
    assert!(!editor.read_with(cx, |e, _| e.disk_changed));
    std::fs::remove_dir_all(&dir).ok();
}

/// A project's `.null/settings.json` is used over yours in its window; another
/// project's window in front, yours come back. Changed in Settings meanwhile, its own
/// value is changed in its file.
#[gpui::test]
fn a_project_has_its_own_settings(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("project-settings");
    let _ = std::fs::remove_dir_all(&dir);
    let (ours, other) = (dir.join("ours"), dir.join("other"));
    std::fs::create_dir_all(&other).unwrap();
    let file = crate::settings::project_file(&ours);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ \"indent_size\": 3 }\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings { indent_size: 4, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = ours.clone();
    let (_workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    assert_eq!(cx.update(|_, cx| cx.global::<Settings>().indent_size), 3);
    // Changed in Settings: the project's own value, in its file.
    cx.update(|_, cx| settings::update(cx, |s| s.indent_size = 5));
    assert!(std::fs::read_to_string(&file).unwrap().contains("\"indent_size\": 5"));
    // Another project in front: yours again.
    cx.update(|_, cx| crate::settings::use_project(&other, cx));
    assert_eq!(cx.update(|_, cx| cx.global::<Settings>().indent_size), 4);
    // Back, and changed by hand meanwhile: as it is now.
    std::fs::write(&file, "{ \"indent_size\": 2 }\n").unwrap();
    cx.update(|_, cx| crate::settings::use_project(&ours, cx));
    assert_eq!(cx.update(|_, cx| cx.global::<Settings>().indent_size), 2);
    std::fs::remove_dir_all(&dir).ok();
}

/// A project's .vscode/settings.json is used too; changed in Settings, the change goes
/// to .null/settings.json (made for it), never into VS Code's file.
#[gpui::test]
fn a_project_s_vscode_settings_are_used(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("project-vscode");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".vscode")).unwrap();
    let vscode = "{ \"editor.tabSize\": 2, \"editor.formatOnSave\": true }\n";
    std::fs::write(crate::settings::vscode_file(&dir), vscode).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings { indent_size: 4, format_on_save: false, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (_workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let now = cx.update(|_, cx| (cx.global::<Settings>().indent_size, cx.global::<Settings>().format_on_save));
    assert_eq!(now, (2, true));
    cx.update(|_, cx| settings::update(cx, |s| s.format_on_save = false));
    assert_eq!(std::fs::read_to_string(crate::settings::vscode_file(&dir)).unwrap(), vscode, "VS Code's, untouched");
    let own = std::fs::read_to_string(crate::settings::project_file(&dir)).unwrap();
    assert!(own.contains("\"format_on_save\": false") && !own.contains("indent_size"), "{own}");
    // Read again (the watcher saw it): the same.
    cx.update(|_, cx| crate::settings::use_project(&dir, cx));
    let now = cx.update(|_, cx| (cx.global::<Settings>().indent_size, cx.global::<Settings>().format_on_save));
    assert_eq!(now, (2, false));
    std::fs::remove_dir_all(&dir).ok();
}

/// The status bar's place: a click on a name in it goes there; on the file, shows it in
/// the files.
#[gpui::test]
fn the_status_bar_s_place_is_clicked(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("status-trail");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let file = dir.join("src/shop.py");
    std::fs::write(&file, "class Shop:\n    def checkout(self):\n        pay()\n        ship()\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings { sidebar_visible: false, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(file.clone(), window, cx));
    let editor = workspace.read_with(cx, |w, _| w.active_editor().unwrap().clone());
    editor.update(cx, |e, cx| e.set_caret_point((3, 8), cx));
    cx.run_until_parked();
    // "Shop": to its line.
    let shop = cx.debug_bounds("status-trail 0").expect("the trail is drawn").center();
    cx.simulate_click(shop, Default::default());
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.caret_point().0), 0);
    // The file: shown in the files.
    let place = cx.debug_bounds("status-place").expect("the file is drawn").center();
    cx.simulate_click(place, Default::default());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| cx.global::<Settings>().sidebar_visible));
    std::fs::remove_dir_all(&dir).ok();
}

/// Changed on disk with no word of it (another app, a watcher that missed it): saving
/// asks, once; Save Mine then writes.
#[gpui::test]
fn saving_over_an_unseen_change_asks_once(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("save-unseen");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("f.txt");
    std::fs::write(&file, "one\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(file.clone(), window, cx));
    let editor = workspace.read_with(cx, |w, _| w.active_editor().unwrap().clone());
    editor.update(cx, |e, cx| e.restore_unsaved("mine\n", cx));
    std::fs::write(&file, "theirs, unseen\n").unwrap();
    editor.update(cx, |e, cx| e.save_to_disk(cx));
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "asked before writing over it");
    cx.simulate_prompt_answer("Save Mine");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "not asked again");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// Switching where changes here would be overwritten: asked, they come along.
#[gpui::test]
#[cfg(unix)]
fn switching_offers_to_bring_changes_along(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("carry-changes");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = crate::tools::command("git").arg("-C").arg(&dir).args(args).output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if git(&["init", "-q", "-b", "main"]).is_err() {
        return; // No git here.
    }
    git(&["config", "user.name", "t"]).unwrap();
    git(&["config", "user.email", "t@t"]).unwrap();
    std::fs::write(dir.join("f.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    git(&["add", "-A"]).unwrap();
    git(&["commit", "-qm", "first"]).unwrap();
    git(&["switch", "-q", "-c", "other"]).unwrap();
    std::fs::write(dir.join("f.txt"), "ONE\ntwo\nthree\nfour\n").unwrap();
    git(&["commit", "-qam", "other's"]).unwrap();
    git(&["switch", "-q", "main"]).unwrap();
    std::fs::write(dir.join("f.txt"), "one\ntwo\nthree\nFOUR\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    };
    settle(cx);
    workspace.update_in(cx, |w, window, cx| w.switch_branch(&SwitchBranch, window, cx));
    settle(cx);
    cx.simulate_input("other");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert!(cx.has_pending_prompt(), "asked whether to bring the changes along");
    cx.simulate_prompt_answer("Bring Them Along");
    settle(cx);
    assert_eq!(git(&["branch", "--show-current"]).unwrap(), "other");
    assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "ONE\ntwo\nthree\nFOUR\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// Switch Branch: typing part of a name and ↵ switches to it; a new name and ↵ starts
/// that branch.
#[gpui::test]
#[cfg(unix)]
fn branches_switch_and_start_from_the_list(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("branch-list");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = crate::tools::command("git").arg("-C").arg(&dir).args(args).output();
        out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if git(&["init", "-q", "-b", "main"]).is_err() {
        return; // No git here.
    }
    git(&["config", "user.name", "t"]).unwrap();
    git(&["config", "user.email", "t@t"]).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    git(&["add", "-A"]).unwrap();
    git(&["commit", "-qm", "first"]).unwrap();
    git(&["branch", "feature/login"]).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let settle = |cx: &mut gpui::VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(500));
        cx.run_until_parked();
    };
    settle(cx);
    workspace.update_in(cx, |w, window, cx| w.switch_branch(&SwitchBranch, window, cx));
    settle(cx);
    cx.simulate_input("login");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(git(&["branch", "--show-current"]).unwrap(), "feature/login");
    workspace.update_in(cx, |w, window, cx| w.switch_branch(&SwitchBranch, window, cx));
    settle(cx);
    cx.simulate_input("fix-typo");
    cx.simulate_keystrokes("enter");
    settle(cx);
    assert_eq!(git(&["branch", "--show-current"]).unwrap(), "fix-typo");
    std::fs::remove_dir_all(&dir).ok();
}

/// The Outline view: the open file's functions and types, read again only when it
/// changes; one picked takes the caret there.
#[gpui::test]
fn the_outline_follows_the_file(cx: &mut gpui::TestAppContext) {
    use gpui::EntityInputHandler as _;
    let dir = crate::tools::test_dir("outline");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("shop.py"), "class Shop:\n    def open(self):\n        pass\n\ndef main():\n    pass\n")
        .unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("shop.py"), window, cx);
        w.show_outline(&ShowOutline, window, cx);
    });
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| {
        let names: Vec<(String, usize)> =
            w.outline.as_ref().unwrap().2.iter().map(|i| (i.name.clone(), i.depth)).collect();
        assert_eq!(names, [("Shop".into(), 0), ("open".into(), 1), ("main".into(), 0)]);
        w.go_to_outline_row(4, window, cx);
        assert_eq!(w.active_editor().unwrap().read(cx).caret_point(), (4, 0));
        // Typed into: read again.
        w.active_editor().unwrap().update(cx, |e, cx| {
            e.set_caret_point((5, 0), cx);
            e.replace_text_in_range(None, "\ndef stop():\n    pass\n", window, cx);
        });
    });
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| {
        assert_eq!(w.outline.as_ref().unwrap().2.len(), 4);
        // (Shown in the files, under the open file: still there with them.)
        w.show_files(&ShowFiles, window, cx);
        assert!(w.tree.read(cx).outline_open());
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Files clicked once in the files take the passing tab's place; one edited, opened on
/// purpose or double-clicked stays.
#[gpui::test]
fn files_looked_at_in_passing_share_a_tab(cx: &mut gpui::TestAppContext) {
    use gpui::EntityInputHandler as _;
    let dir = crate::tools::test_dir("passing-tabs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let names =
        |w: &Workspace, cx: &App| -> Vec<String> { w.tabs.iter().map(|t| t.editor.read(cx).file_name()).collect() };
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.txt"), window, cx);
        // Looked at: b, then c in its place.
        w.open_file_passing(dir.join("b.txt"), window, cx);
        w.open_file_passing(dir.join("c.txt"), window, cx);
        assert_eq!(names(w, cx), ["a.txt", "c.txt"]);
        assert!(w.tabs[1].passing);
        assert!(w.recently_closed.last().is_none_or(|p| !p.ends_with("b.txt")));
        // Typed into: kept, so the next one looked at gets its own tab.
        w.active_editor().unwrap().update(cx, |e, cx| e.replace_text_in_range(None, "!", window, cx));
    });
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| {
        assert!(!w.tabs[1].passing);
        w.open_file_passing(dir.join("d.txt"), window, cx);
        assert_eq!(names(w, cx), ["a.txt", "c.txt", "d.txt"]);
        // Opened on purpose while passing (a double-click in the files): kept.
        w.open_file(dir.join("d.txt"), window, cx);
        assert!(!w.tabs[2].passing);
        w.open_file_passing(dir.join("e.txt"), window, cx);
        assert_eq!(names(w, cx), ["a.txt", "c.txt", "d.txt", "e.txt"]);
    });
    // Turned off: every file its own tab.
    cx.update(|_, cx| cx.global_mut::<Settings>().preview_tabs = false);
    workspace.update_in(cx, |w, window, cx| {
        w.open_file_passing(dir.join("b.txt"), window, cx);
        assert_eq!(names(w, cx).len(), 5);
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Undoing all of an AI task's changes takes back only its own: a file you saved while
/// it ran, or edited since it ended, is left as it is.
#[gpui::test]
fn undoing_a_task_leaves_your_own_edits(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("task-undo");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), "before\n").unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let snapshot = crate::ai::task::Snapshot::take(&dir);
    // The task changes a and c; you save b meanwhile.
    std::fs::write(dir.join("a.txt"), "by the task\n").unwrap();
    std::fs::write(dir.join("c.txt"), "by the task\n").unwrap();
    std::fs::write(dir.join("b.txt"), "by you\n").unwrap();
    workspace.update_in(cx, |w, window, cx| {
        w.ai_task = Some(AiTaskRun {
            title: "t".into(),
            state: TaskState::Running,
            child: Arc::default(),
            stop: Arc::default(),
            yours: HashSet::from([dir.join("b.txt")]),
            before: None,
            asking: None,
            _task: None,
        });
        w.task_finished(Ok(String::new()), snapshot.changes(&dir), cx);
        // You edit c after it ended.
        std::fs::write(dir.join("c.txt"), "by the task, then you\n").unwrap();
        w.undo_all_task_changes(&UndoAllTaskChanges, window, cx);
    });
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(read("a.txt"), "before\n", "the task's own: undone");
    assert_eq!(read("b.txt"), "by you\n", "saved by you meanwhile: left");
    assert_eq!(read("c.txt"), "by the task, then you\n", "edited since: left");
    std::fs::remove_dir_all(&dir).ok();
}

/// A theme of your own: made from the one shown, in use at once, its saved changes shown;
/// one of Null's picked again puts it aside.
#[gpui::test]
fn a_theme_of_your_own(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("own-theme");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let folder = crate::theme::own::folder().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    workspace.update_in(cx, |w, window, cx| {
        w.new_own_theme(&NewOwnTheme, window, cx);
        assert_eq!(cx.global::<Settings>().own_theme.as_deref(), Some("My Theme"));
        assert!(folder.join("My Theme.json").is_file());
        assert_eq!(w.active_editor().unwrap().read(cx).file_name(), "My Theme.json");
        // Its caret changed in the file, and saved: shown.
        let text = std::fs::read_to_string(folder.join("My Theme.json")).unwrap();
        let changed = text.replacen("\"caret\": \"#f2b35b\"", "\"caret\": \"#00ff00\"", 1);
        assert_ne!(text, changed, "the caret is written out");
        std::fs::write(folder.join("My Theme.json"), changed).unwrap();
        w.theme_saved("My Theme", cx);
        assert_eq!(cx.global::<Theme>().caret, crate::theme::own::colour("#00ff00").unwrap());
        // Listed in ⌘K, and one of Null's picked again puts it aside.
        assert!(w.commands(window, cx).iter().any(|c| c.label.starts_with("My Theme Theme")));
        settings::update(cx, |s| s.pick_theme(ThemeName::Moss));
        assert_eq!(cx.global::<Settings>().own_theme, None);
    });
    std::fs::remove_dir_all(&folder).ok();
    std::fs::remove_dir_all(&dir).ok();
}

/// ⌃Tab goes by when tabs were used: the one before, and on while ⌃ is held; letting go
/// stays there, so the next ⌃Tab comes back.
#[gpui::test]
fn ctrl_tab_goes_by_last_used(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("switch-tab");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        let shown = |w: &Workspace, cx: &App| w.active_editor().unwrap().read(cx).file_name();
        for name in ["a.txt", "b.txt", "c.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
        // Used a, b, c, then a again: by last use, a, c, b.
        w.activate(0, window, cx);
        // ⌃ held: the card's mark on c (used before a), then b; the file shown stays a
        // until ⌃ is let go.
        w.switch_tab(false, true, window, cx);
        assert_eq!(shown(w, cx), "a.txt");
        w.switch_tab(false, true, window, cx);
        assert_eq!(shown(w, cx), "a.txt");
        // While held, the tabs show, by last use.
        assert!(w.render_tab_switcher(cx).is_some());
        // Let go: b shown, the last used, so ⌃Tab alone goes back to a.
        w.settle_switch_to(window, cx);
        assert_eq!(shown(w, cx), "b.txt");
        assert!(w.render_tab_switcher(cx).is_none(), "gone with ⌃");
        w.switch_tab(false, false, window, cx);
        assert_eq!(shown(w, cx), "a.txt");
        w.switch_tab(false, false, window, cx);
        assert_eq!(shown(w, cx), "b.txt");
        // ⌃⇧Tab goes the other way round: the one used longest ago.
        w.switch_tab(true, false, window, cx);
        assert_eq!(shown(w, cx), "c.txt");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A tab closed: the one used before it comes back, not whichever was beside it.
#[gpui::test]
fn closing_a_tab_goes_back_to_the_one_used_before(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("close-goes-back");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        let shown = |w: &Workspace, cx: &App| w.active_editor().unwrap().read(cx).file_name();
        for name in ["a.txt", "b.txt", "c.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
        // a, then c: closing c goes back to a (its neighbour is b).
        w.activate(0, window, cx);
        w.activate(2, window, cx);
        w.remove_tab(2, window, cx);
        assert_eq!(shown(w, cx), "a.txt");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Keys alone: ⌘⇧E to the files (and back), Esc back to the code, ⌘\\ to the other side.
#[gpui::test]
fn files_and_sides_by_keys(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("files-sides-keys");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        for name in ["a.txt", "b.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
        w.show_files(&ShowFiles, window, cx);
        assert!(w.tree.focus_handle(cx).is_focused(window), "the files have the keys");
        // Again: back to the code.
        w.show_files(&ShowFiles, window, cx);
        assert!(w.active_editor().unwrap().focus_handle(cx).is_focused(window));
        w.show_files(&ShowFiles, window, cx);
        w.focus_code(&FocusCode, window, cx);
        assert!(w.active_editor().unwrap().focus_handle(cx).is_focused(window));
        // Two sides: ⌘\\ goes across, and back.
        w.move_tab_to(1, Some(false), window, cx);
        assert!(w.is_split());
        let before = w.focused_side();
        w.focus_other_side(&FocusOtherSide, window, cx);
        assert_ne!(w.focused_side(), before);
        w.focus_other_side(&FocusOtherSide, window, cx);
        assert_eq!(w.focused_side(), before);
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A tab moved below: the sides one above the other, kept so; sent right, they turn.
#[gpui::test]
fn sides_stack_one_above_the_other(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("split-down");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        for name in ["a.txt", "b.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
        let b = w.active_editor().unwrap().clone();
        assert!(w.tab_menu_items(&b, cx).contains(&TabMenuItem::MoveDown));
        w.move_tab_to(1, Some(true), window, cx);
        assert!(w.is_split() && w.stacked);
        assert!(w.session(cx).stacked, "kept with the session");
        assert!(w.tab_menu_items(&b, cx).contains(&TabMenuItem::MoveBack));
        // Already below, sent right: side by side, the same tabs.
        w.move_tab_to(1, Some(true), window, cx);
        w.move_tab_to(1, Some(false), window, cx);
        assert!(w.is_split() && !w.stacked);
        // Back up: one side again.
        w.move_tab_to(0, None, window, cx);
        assert!(!w.is_split());
        assert!(!w.session(cx).stacked);
    });
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn two_sides_open_move_and_close_back_to_one(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("split");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let names = |w: &Workspace, cx: &App, side: usize| -> Vec<String> {
        w.side_tabs(side).iter().map(|&i| w.tabs[i].editor.read(cx).file_name()).collect()
    };
    workspace.update_in(cx, |w, window, cx| {
        for name in ["a.txt", "b.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
        // b moves right: a stays on the left.
        w.move_tab_to(1, Some(false), window, cx);
        assert!(w.is_split());
        assert_eq!((names(w, cx, 0), names(w, cx, 1)), (vec!["a.txt".into()], vec!["b.txt".into()]));
        // Files open on the side being worked in.
        w.open_file(dir.join("c.txt"), window, cx);
        assert_eq!(names(w, cx, 1), vec!["b.txt".to_string(), "c.txt".to_string()]);
        assert_eq!(w.shown_editor(1).map(|e| e.read(cx).file_name()), Some("c.txt".into()));
        // Next tab stays on its side.
        w.next_tab(&NextTab, window, cx);
        assert_eq!(w.active_editor().map(|e| e.read(cx).file_name()), Some("b.txt".into()));
        // Dragging c before b reorders the right side; dropping b on the left moves it there.
        let (b, c) = (w.side_tabs(1)[0], w.side_tabs(1)[1]);
        let c_editor = w.tabs[c].editor.clone();
        w.drop_tab(&c_editor, Some(b), 1, window, cx);
        assert_eq!(names(w, cx, 1), vec!["c.txt".to_string(), "b.txt".to_string()]);
        let b_editor = w.tabs[w.side_tabs(1)[1]].editor.clone();
        w.drop_tab(&b_editor, None, 0, window, cx);
        assert_eq!(names(w, cx, 0), vec!["a.txt".to_string(), "b.txt".to_string()]);
        assert_eq!(names(w, cx, 1), vec!["c.txt".to_string()]);
        assert_eq!(w.shown_editor(1).map(|e| e.read(cx).file_name()), Some("c.txt".into()));
        // Back to b on the right for what follows.
        w.drop_tab(&b_editor, None, 1, window, cx);
        let c_editor = w.tabs[w.side_tabs(1)[0]].editor.clone();
        w.drop_tab(&c_editor, None, 1, window, cx);
        w.activate(w.side_tabs(1)[0], window, cx);
        // Closing the left's only tab: the right becomes the only side.
        let a = w.side_tabs(0)[0];
        w.remove_tab(a, window, cx);
        assert!(!w.is_split());
        assert_eq!(names(w, cx, 0), vec!["b.txt".to_string(), "c.txt".to_string()]);
        assert!(w.shown_editor(0).is_some());
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Windows' null.cmd: CRLF lines, each path made whole (%~f1), Null started on its own
/// unless waiting.
#[test]
fn the_windows_command_starts_null_with_whole_paths() {
    let script = cmd_script(Path::new(r"C:\Program Files\Null\null.exe"));
    assert_eq!(script.matches("\r\n").count(), script.matches('\n').count(), "every line ends in CRLF");
    let lines: Vec<&str> = script.lines().collect();
    assert_eq!(lines[0], "@echo off");
    assert!(lines.contains(&r#"if defined wait ("C:\Program Files\Null\null.exe" --wait "%~f1") else (start "" "C:\Program Files\Null\null.exe" "%~f1")"#));
    assert!(lines.contains(&r#"if "%~1"=="" (start "" "C:\Program Files\Null\null.exe" "%CD%\." & exit /b)"#));
    // Git Bash's: valid sh, Null run by its forward-slashed path.
    let sh = git_bash_script(Path::new(r"C:\Program Files\Null\null.exe"));
    assert!(sh.contains(r#"exe="C:/Program Files/Null/null.exe""#) && sh.contains(r#""$exe" "$w" &"#), "{sh}");
    // From a WSL shell: Null's own path as Linux has it, the paths given in Windows' form.
    assert!(sh.contains("wslpath -u") && sh.contains("wslpath -aw"), "{sh}");
    #[cfg(unix)]
    {
        let file = crate::tools::test_dir("git-bash-null").join("null");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &sh).unwrap();
        assert!(crate::tools::command("sh").arg("-n").arg(&file).status().unwrap().success(), "{sh}");
        // Run, with a stand-in for null.exe that writes down how it was started: several
        // folders go to one Null; a folder and a file, one each.
        let dir = file.parent().unwrap().to_path_buf();
        let calls = dir.join("calls.txt");
        let exe = dir.join("fake-null");
        // (Written by another process: a file this one had open for writing can't be
        // run while a test elsewhere starts a program and holds it too, "text file busy".)
        let source = dir.join("fake-null.txt");
        std::fs::write(&source, format!("#!/bin/sh\necho \"$#:$*\" >> '{}'\n", calls.display())).unwrap();
        crate::tools::command("cp").arg(&source).arg(&exe).status().unwrap();
        crate::tools::command("chmod").arg("+x").arg(&exe).status().unwrap();
        let script = dir.join("null-run");
        std::fs::write(&script, git_bash_script(&exe)).unwrap();
        std::fs::create_dir_all(dir.join("api")).unwrap();
        std::fs::create_dir_all(dir.join("web")).unwrap();
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let run_once = |args: &[&str]| {
            std::fs::remove_file(&calls).ok();
            crate::tools::command("sh").arg(&script).args(args).current_dir(&dir).status().unwrap();
            // (Started in the background: a moment to write it down; up to 15 s on a busy
            // machine, where 5 s wasn't always enough. Done as soon as it's there.)
            for _ in 0..750 {
                let n = std::fs::read_to_string(&calls).map(|c| c.lines().count()).unwrap_or(0);
                if n >= if args.len() > 1 && args.iter().all(|a| dir.join(a).is_dir()) { 1 } else { args.len() } {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
            std::fs::read_to_string(&calls).unwrap_or_default()
        };
        // (A machine at its limit of processes can refuse the script's `&` without a
        // word: tried again, a few times, before it counts.)
        let run = |args: &[&str]| {
            let mut got = run_once(args);
            for _ in 0..2 {
                if !got.is_empty() {
                    break;
                }
                got = run_once(args);
            }
            got
        };
        let together = run(&["api", "web"]);
        assert_eq!(together.lines().count(), 1, "{together}");
        assert!(together.starts_with("2:"), "{together}");
        let apart = run(&["api", "notes.txt"]);
        assert_eq!(apart.lines().count(), 2, "{apart}");
    }
    assert_eq!(lines.last(), Some(&"goto next"));
}

#[test]
#[cfg(unix)] // (The Unix `null` script, run by sh; Windows' null.cmd is tested above.)
fn the_shell_command_is_valid_and_hands_over_absolute_paths() {
    let dir = crate::tools::test_dir("cmd");
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log");
    // A stand-in for Null that says what it was given (not `echo`: GNU's answers
    // `--version` with its own).
    let fake = dir.join("fake-null");
    std::fs::write(&fake, "#!/bin/sh\nprintf '%s\\n' \"$*\"\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let script = shell_script(
        &fake.display().to_string(),
        &format!("echo \"$p\" >> \"{}\"", log.display()),
        &format!("echo \"wait $p\" >> \"{}\"", log.display()),
        &format!("echo \"all $*\" >> \"{}\"", log.display()),
    );
    let command = dir.join("null");
    std::fs::write(&command, script).unwrap();
    // `--version` goes to Null itself (here `echo`), opening nothing.
    let version = crate::tools::command("sh").arg(&command).arg("--version").current_dir(&dir).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&version.stdout).trim(), "--version");
    assert!(!log.exists());
    let run = crate::tools::command("sh").arg(&command).args(["new.txt", "."]).current_dir(&dir).status();
    assert!(run.unwrap().success());
    let given = std::fs::read_to_string(&log).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap_or(dir);
    assert!(given.lines().next().unwrap().ends_with("/new.txt"), "{given}");
    assert!(dir.join("new.txt").exists());
    assert_eq!(given.lines().count(), 2);
    // A place after the name: handed over, but no file named with it.
    let run = crate::tools::command("sh").arg(&command).args(["new.txt:4:2"]).current_dir(&dir).status();
    assert!(run.unwrap().success());
    assert!(!dir.join("new.txt:4:2").exists());
    assert!(std::fs::read_to_string(&log).unwrap().lines().last().unwrap().ends_with("/new.txt:4:2"));
    // A folder with a `:2` in its name isn't cut: only a place at the end is.
    std::fs::create_dir_all(dir.join("notes:2026")).unwrap();
    let run = crate::tools::command("sh").arg(&command).args(["notes:2026/todo.md"]).current_dir(&dir).status();
    assert!(run.unwrap().success());
    assert!(dir.join("notes:2026/todo.md").exists() && !dir.join("notes").exists());
    // --wait: the other way of handing it over.
    let run = crate::tools::command("sh").arg(&command).args(["--wait", "MSG"]).current_dir(&dir).status();
    assert!(run.unwrap().success());
    let last = std::fs::read_to_string(&log).unwrap().lines().last().unwrap().to_string();
    assert!(last.starts_with("wait ") && last.ends_with("/MSG"), "{last}");
    // Several folders: handed over together, made whole.
    std::fs::create_dir_all(dir.join("web")).unwrap();
    let run = crate::tools::command("sh").arg(&command).args(["notes:2026", "web"]).current_dir(&dir).status();
    assert!(run.unwrap().success());
    let last = std::fs::read_to_string(&log).unwrap().lines().last().unwrap().to_string();
    assert!(last.starts_with("all /") && last.contains("/notes:2026 /") && last.ends_with("/web"), "{last}");
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn back_and_forward_retrace_the_jumps(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("back");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let lines: String = (1..=40).map(|i| format!("line {i}\n")).collect();
    std::fs::write(dir.join("a.txt"), &lines).unwrap();
    std::fs::write(dir.join("b.txt"), &lines).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let at = |w: &Workspace, cx: &App| {
        let e = w.active_editor().unwrap().read(cx);
        (e.file_name(), e.caret_point().0)
    };
    let line = |n: u32| lsp_types::Range { start: lsp_types::Position::new(n, 0), end: lsp_types::Position::new(n, 0) };
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.txt"), window, cx);
        w.go_to(dir.join("a.txt"), line(5), window, cx);
        // A definition in another file, then a line further down there.
        w.go_to(dir.join("b.txt"), line(20), window, cx);
        w.go_to(dir.join("b.txt"), line(30), window, cx);
        w.go_back(&GoBack, window, cx);
        assert_eq!(at(w, cx), ("b.txt".into(), 20));
        w.go_back(&GoBack, window, cx);
        assert_eq!(at(w, cx), ("a.txt".into(), 5));
        w.go_back(&GoBack, window, cx);
        assert_eq!(at(w, cx), ("a.txt".into(), 0));
        w.go_forward(&GoForward, window, cx);
        w.go_forward(&GoForward, window, cx);
        assert_eq!(at(w, cx), ("b.txt".into(), 20));
        // Going somewhere new ends the way forward.
        w.go_to(dir.join("a.txt"), line(10), window, cx);
        w.go_forward(&GoForward, window, cx);
        assert_eq!(at(w, cx), ("a.txt".into(), 10));
    });
    // The keys: ⌃- and ⌃⇧- on macOS, Alt+← and Alt+→ elsewhere.
    let (back, forward) =
        if cfg!(target_os = "macos") { ("ctrl--", "ctrl-shift--") } else { ("alt-left", "alt-right") };
    cx.simulate_keystrokes(back);
    workspace.update(cx, |w, cx| assert_eq!(at(w, cx), ("b.txt".into(), 20)));
    cx.simulate_keystrokes(forward);
    workspace.update(cx, |w, cx| assert_eq!(at(w, cx), ("a.txt".into(), 10)));
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn files_save_by_themselves_when_asked(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("autosave");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings { auto_save: AutoSave::AfterPause, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let disk = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let a = workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.txt"), window, cx);
        w.active_editor().unwrap().clone()
    });
    // After a pause: saved a moment after typing stops, not before.
    a.update(cx, |e, cx| e.type_text_for_test(0, "1", cx));
    cx.run_until_parked();
    assert_eq!(disk("a.txt"), "a\n");
    cx.executor().advance_clock(AutoSave::PAUSE * 2);
    cx.run_until_parked();
    assert_eq!(disk("a.txt"), "1a\n");
    // When leaving: saved on switching to another file.
    cx.update(|_, cx| crate::settings::update(cx, |s| s.auto_save = AutoSave::WhenLeaving));
    a.update(cx, |e, cx| e.type_text_for_test(0, "2", cx));
    cx.executor().advance_clock(AutoSave::PAUSE * 2);
    cx.run_until_parked();
    assert_eq!(disk("a.txt"), "1a\n");
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("b.txt"), window, cx));
    cx.run_until_parked();
    assert_eq!(disk("a.txt"), "21a\n");
    // Into the terminal counts as leaving: what's run there sees the file as shown.
    let b = workspace.update(cx, |w, _| w.active_editor().unwrap().clone());
    b.update(cx, |e, cx| e.type_text_for_test(0, "3", cx));
    workspace.update(cx, |w, cx| w.went_to_the_terminal(cx));
    cx.run_until_parked();
    assert_eq!(disk("b.txt"), "3b\n");
    // A new file named (⌘N) follows it too once typed in; an empty one isn't written.
    let named = dir.join("new.txt");
    workspace.update_in(cx, |w, window, cx| w.open_new_file(named.clone(), window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.run_until_parked();
    assert!(!named.exists(), "nothing in it: not written");
    workspace.update_in(cx, |w, window, cx| w.open_file(named.clone(), window, cx));
    let new = workspace.update(cx, |w, _| w.active_editor().unwrap().clone());
    new.update(cx, |e, cx| e.type_text_for_test(0, "hi", cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.run_until_parked();
    assert_eq!(disk("new.txt"), "hi");
    // Off: never saved by itself.
    cx.update(|_, cx| crate::settings::update(cx, |s| s.auto_save = AutoSave::Off));
    let a = workspace.update(cx, |w, _| w.active_editor().unwrap().clone());
    a.update(cx, |e, cx| e.type_text_for_test(0, "4", cx));
    workspace.update(cx, |w, cx| w.went_to_the_terminal(cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("b.txt"), window, cx));
    cx.run_until_parked();
    assert_eq!(disk("a.txt"), "21a\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn focus_mode_comes_and_goes_with_its_key(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("focus");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    let keys = if cfg!(target_os = "macos") { "alt-cmd-enter" } else { "ctrl-alt-enter" };
    cx.simulate_keystrokes(keys);
    workspace.update(cx, |w, cx| {
        assert!(w.focus_mode);
        // The sidebar setting stays as it was, for when Focus mode ends.
        assert!(cx.global::<Settings>().sidebar_visible);
    });
    cx.simulate_keystrokes(keys);
    workspace.update(cx, |w, _| assert!(!w.focus_mode));
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn f8_walks_the_problems_then_the_next_file(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("f8");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let lines: String = (1..=10).map(|i| format!("line {i}\n")).collect();
    std::fs::write(dir.join("a.txt"), &lines).unwrap();
    std::fs::write(dir.join("b.txt"), &lines).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let problem = |line: u32, severity| lsp_types::Diagnostic {
        range: lsp_types::Range { start: lsp_types::Position::new(line, 0), end: lsp_types::Position::new(line, 4) },
        severity: Some(severity),
        message: format!("problem on {line}"),
        ..Default::default()
    };
    use lsp_types::DiagnosticSeverity as S;
    let at = |w: &Workspace, cx: &App| {
        let e = w.active_editor().unwrap().read(cx);
        (e.file_name(), e.caret_point().0)
    };
    workspace.update_in(cx, |w, window, cx| {
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        w.lsp.update(cx, |lsp, _| {
            // A hint isn't a stop: only errors and warnings.
            lsp.set_diagnostics(a.clone(), vec![problem(5, S::WARNING), problem(2, S::ERROR), problem(7, S::HINT)]);
            lsp.set_diagnostics(b.clone(), vec![problem(1, S::ERROR)]);
        });
        w.open_file(a, window, cx);
    });
    let mut stops = Vec::new();
    for _ in 0..4 {
        cx.simulate_keystrokes("f8");
        stops.push(workspace.update(cx, |w, cx| at(w, cx)));
    }
    assert_eq!(stops, [("a.txt".into(), 2), ("a.txt".into(), 5), ("b.txt".into(), 1), ("a.txt".into(), 2)]);
    cx.simulate_keystrokes("shift-f8");
    workspace.update(cx, |w, cx| assert_eq!(at(w, cx), ("b.txt".into(), 1)));
    std::fs::remove_dir_all(&dir).ok();
}

/// Files dropped on a Markdown file: links where they land; one from outside the
/// project copied next to it first.
#[gpui::test]
fn files_dropped_on_markdown_become_links(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("md-drop");
    let _ = std::fs::remove_dir_all(&dir);
    let (project, outside) = (dir.join("project"), dir.join("outside"));
    std::fs::create_dir_all(project.join("docs")).unwrap();
    std::fs::create_dir_all(project.join("assets")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(project.join("docs/notes.md"), "# Notes\n\n").unwrap();
    std::fs::write(project.join("assets/logo.png"), "png").unwrap();
    std::fs::write(outside.join("shot.png"), "png").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = project.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(project.join("docs/notes.md"), window, cx);
        let editor = w.active_editor().unwrap().clone();
        let paths = [project.join("assets/logo.png"), outside.join("shot.png")];
        w.link_dropped(editor.clone(), &paths, 9, cx);
        assert_eq!(editor.read(cx).buffer.to_string(), "# Notes\n\n![logo](../assets/logo.png)\n![shot](shot.png)");
    });
    assert!(project.join("docs/shot.png").is_file());
    std::fs::remove_dir_all(&dir).ok();
}

/// Organize Imports on Save with real servers: pyright (no action for it: its own
/// command, its edit coming as workspace/applyEdit) and typescript-language-server (an
/// action with its edit), each file saved organized. Needs them on the PATH (tests don't
/// look in Null's own folder):
/// `PATH="$HOME/Library/Application Support/Null/servers/node_modules/.bin:$PATH"
/// cargo test imports_are_organized_on_save -- --ignored`
#[gpui::test]
#[ignore]
fn imports_are_organized_on_save(cx: &mut gpui::TestAppContext) {
    let root = crate::tools::test_dir("organize-on-save");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = dunce::canonicalize(&root).unwrap();
    // (TypeScript wants a project.)
    std::fs::write(root.join("tsconfig.json"), "{}").unwrap();
    std::fs::write(root.join("m.ts"), "export const a = 1;\nexport const b = 2;\n").unwrap();
    let cases = [
        ("x.py", "import sys\nimport os\n\nprint(os.name, sys.argv)\n", "import os\nimport sys\n"),
        ("y.ts", "import { b, a } from \"./m\";\nconsole.log(a, b);\n", "import { a, b } from \"./m\";"),
    ];
    for (file, text, _) in cases {
        std::fs::write(root.join(file), text).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings { organize_imports_on_save: true, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let dir = root.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(dir, window, cx));
    for (file, _, organized) in cases {
        let path = root.join(file);
        workspace.update_in(cx, |w, window, cx| w.open_file(path.clone(), window, cx));
        let ready = |cx: &mut gpui::VisualTestContext| {
            workspace.read_with(cx, |w, cx| {
                matches!(w.lsp.read(cx).readiness(&path), Some(crate::lsp::store::Readiness::Ready { .. }))
            })
        };
        for _ in 0..600 {
            cx.run_until_parked();
            if ready(cx) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let state = workspace.read_with(cx, |w, cx| format!("{:?}", w.lsp.read(cx).readiness(&path)));
        assert!(ready(cx), "{file}: the server never got ready: {state}");
        // (A moment for it to read the file.)
        std::thread::sleep(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        let editor = workspace.read_with(cx, |w, _| w.active_editor().unwrap().clone());
        editor.update(cx, |e, cx| e.save_from_keyboard(cx));
        let mut saved = String::new();
        for _ in 0..200 {
            cx.run_until_parked();
            saved = std::fs::read_to_string(&path).unwrap();
            if saved.starts_with(organized) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(saved.starts_with(organized), "{file}: saved as {saved:?}");
        assert!(editor.read_with(cx, |e, _| !e.buffer.is_dirty()), "{file}: saved");
    }
    workspace.update(cx, |w, cx| w.lsp.update(cx, |s, _| s.shutdown()));
    std::fs::remove_dir_all(&root).ok();
}

/// Replacing in a notebook that isn't open: in its cells, as it's searched; written back
/// into its JSON (a quote replaced in stays a notebook), what it printed kept.
#[gpui::test]
fn notebooks_are_replaced_in_as_their_cells(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("replace-notebook");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let notebook = r#"{"cells":[{"cell_type":"code","execution_count":1,"metadata":{},"outputs":[{"name":"stdout","output_type":"stream","text":["hi\n"]}],"source":["print('hi')"]}],"metadata":{},"nbformat":4,"nbformat_minor":4}"#;
    let path = dir.join("a.ipynb");
    std::fs::write(&path, notebook).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let query = crate::search::SearchQuery { text: "'hi'".into(), ..Default::default() };
    // Searched as its cells: the match on the cell's line (line 1, after `# %%`).
    let text = crate::notebook::cells_of_file(&path, notebook.to_string());
    assert_eq!(text.lines().nth(1), Some("print('hi')"));
    workspace.update(cx, |w, cx| w.replace_in_files(&query, "\"bye\"", &[(path.clone(), Some(vec![1]))], cx));
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).expect("a notebook");
    assert_eq!(saved["cells"][0]["source"][0], "print(\"bye\")");
    assert_eq!(saved["cells"][0]["outputs"][0]["text"][0], "hi\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// The Changes tab: a repository's changes, file by file and part by part; one part
/// left out of the commit stays a change, the rest committed with the message.
#[gpui::test]
fn changes_are_committed_in_part(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("changes-tab");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let git = |args: &[&str]| crate::tools::command("git").arg("-C").arg(&dir).args(args).output().unwrap();
    if !git(&["init", "-q"]).status.success() {
        return;
    }
    git(&["config", "user.name", "t"]);
    git(&["config", "user.email", "t@t"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\nfour\nfive\nsix\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("a.txt"), "ONE\ntwo\nthree\nfour\nfive\nSIX\n").unwrap();
    std::fs::write(dir.join("new.txt"), "hello\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.show_changes(&ShowChanges, window, cx));
    let view = workspace.read_with(cx, |w, _| w.git_view.clone());
    for _ in 0..200 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.files.len() == 2) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    view.update(cx, |v, cx| {
        assert_eq!(v.files.len(), 2, "{:?}", v.files);
        let a = v.files.iter().position(|f| f.path.ends_with("a.txt")).unwrap();
        assert_eq!(v.files[a].parts.len(), 2);
        assert_eq!((v.files[a].added, v.files[a].removed), (2, 2));
        // The second change (SIX) left for later.
        v.toggle_part(a, 1, cx);
        v.summary.update(cx, |input, cx| input.set_text("Capitals at the start", cx));
    });
    workspace.update_in(cx, |w, window, cx| {
        let view = w.git_view.clone();
        w.git_view_event(&view, &crate::git::view::GitViewEvent::CommitAsked, window, cx)
    });
    for _ in 0..200 {
        cx.run_until_parked();
        if String::from_utf8_lossy(&git(&["log", "--format=%s"]).stdout).contains("Capitals") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let committed = String::from_utf8_lossy(&git(&["show", "HEAD:a.txt"]).stdout).into_owned();
    assert_eq!(committed, "ONE\ntwo\nthree\nfour\nfive\nsix\n", "only the first change");
    assert_eq!(String::from_utf8_lossy(&git(&["show", "HEAD:new.txt"]).stdout), "hello\n");
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "ONE\ntwo\nthree\nfour\nfive\nSIX\n");
    assert!(view.read_with(cx, |v, cx| v.summary.read(cx).text().is_empty()), "the message cleared");

    // A change made after the parts were listed: the choices would land on others, so
    // nothing's committed until they're looked at again.
    std::fs::write(dir.join("a.txt"), "ONE\nTWO\nthree\nfour\nfive\nSIX\n").unwrap();
    view.update(cx, |v, cx| v.refresh(cx));
    for _ in 0..200 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.files.iter().any(|f| f.path.ends_with("a.txt") && f.parts.len() == 2)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    view.read_with(cx, |v, _| {
        let a = v.files.iter().find(|f| f.path.ends_with("a.txt")).unwrap();
        // SIX, left out before and moved since: still left out; TWO in.
        assert_eq!(a.parts.iter().map(|p| p.kept).collect::<Vec<_>>(), [true, false]);
        assert!(a.kept);
    });
    // (Saved from the editor just before committing: a third change, above the others' places.)
    std::fs::write(dir.join("a.txt"), "ONE\nTWO\nthree\nFOUR\nfive\nSIX\n").unwrap();
    let commits = || String::from_utf8_lossy(&git(&["rev-list", "--count", "HEAD"]).stdout).trim().to_string();
    let before = commits();
    view.update(cx, |v, cx| v.summary.update(cx, |input, cx| input.set_text("More", cx)));
    workspace.update_in(cx, |w, window, cx| {
        let view = w.git_view.clone();
        w.git_view_event(&view, &crate::git::view::GitViewEvent::CommitAsked, window, cx)
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| !v.committing) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(commits(), before, "nothing committed");
    std::fs::remove_dir_all(&dir).ok();
}

/// The history: a commit clicked opens in the code's place, its first file's changes
/// shown; Esc, or a file opened, gives the place back.
#[gpui::test]
fn a_commit_from_the_history(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("history-tab");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let git = |args: &[&str]| crate::tools::command("git").arg("-C").arg(&dir).args(args).output().unwrap();
    if !git(&["init", "-q"]).status.success() {
        return;
    }
    git(&["config", "user.name", "t"]);
    git(&["config", "user.email", "t@t"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    git(&["commit", "-q", "-am", "second"]);
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.show_changes(&ShowChanges, window, cx);
        w.git_view.update(cx, |v, cx| v.show_tab(crate::git::view::Tab::History, cx));
    });
    let view = workspace.read_with(cx, |w, _| w.git_view.clone());
    for _ in 0..200 {
        cx.run_until_parked();
        if view.read_with(cx, |v, _| v.history.len() == 2) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let second = view.read_with(cx, |v, _| v.history[0].clone());
    assert_eq!(second.subject, "second");
    workspace.update_in(cx, |w, window, cx| {
        let view = w.git_view.clone();
        w.git_view_event(&view, &crate::git::view::GitViewEvent::ShowCommit(second), window, cx)
    });
    let page = workspace.read_with(cx, |w, _| w.git_page.as_ref().map(|(p, _)| p.clone())).expect("shown");
    for _ in 0..200 {
        cx.run_until_parked();
        if page.read_with(cx, |p, _| p.shown.is_some()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    page.read_with(cx, |p, cx| {
        assert_eq!(p.files.len(), 1);
        assert_eq!(p.files[0].added, 1);
        let editor = p.shown.as_ref().expect("the file's changes").read(cx);
        assert_eq!(editor.buffer.rope().to_string(), "one\ntwo\n");
    });
    // Esc in its changes (a review's undo elsewhere): the page closes, the text as it was.
    let editor = page.read_with(cx, |p, _| p.shown.clone().unwrap());
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx)));
    cx.simulate_keystrokes("tab escape");
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.buffer.rope().to_string()), "one\ntwo\n");
    assert!(workspace.read_with(cx, |w, _| w.git_page.is_none()), "Esc closes it");
    // Shown again, ⌘W closes the page, not a file under it.
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("b.txt"), window, cx);
        let view = w.git_view.clone();
        let second = view.read(cx).history[0].clone();
        w.git_view_event(&view, &crate::git::view::GitViewEvent::ShowCommit(second), window, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-w");
    cx.run_until_parked();
    workspace.read_with(cx, |w, _| {
        assert!(w.git_page.is_none());
        assert_eq!(w.tabs.len(), 1, "the file stays open");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A branch merged in from the Branches tab: conflicting, the banner says so; settled
/// and saved, Commit the Merge makes the merge's commit.
#[gpui::test]
fn a_branch_merged_in(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("merge-banner");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dunce::canonicalize(&dir).unwrap();
    let git = |args: &[&str]| crate::tools::command("git").arg("-C").arg(&dir).args(args).output().unwrap();
    if !git(&["init", "-q", "-b", "main"]).status.success() {
        return;
    }
    git(&["config", "user.name", "t"]);
    git(&["config", "user.email", "t@t"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    git(&["switch", "-q", "-c", "side"]);
    std::fs::write(dir.join("a.txt"), "side\n").unwrap();
    git(&["commit", "-q", "-am", "side's"]);
    git(&["switch", "-q", "main"]);
    std::fs::write(dir.join("a.txt"), "main\n").unwrap();
    git(&["commit", "-q", "-am", "main's"]);
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let wait_for = |cx: &mut gpui::VisualTestContext, done: &dyn Fn(&Workspace) -> bool| {
        for _ in 0..300 {
            // (git's status is read again after a pause: test timers wait to be moved on.)
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
            if workspace.read_with(cx, |w, _| done(w)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    wait_for(cx, &|w| w.repo.branch.is_some());
    workspace.update_in(cx, |w, window, cx| {
        let view = w.git_view.clone();
        let join = crate::git::view::GitViewEvent::Join { branch: "side".into(), rebase: false };
        w.git_view_event(&view, &join, window, cx)
    });
    wait_for(cx, &|w| w.repo.joining.is_some() && !w.repo.to_settle.is_empty());
    workspace.read_with(cx, |w, cx| {
        let state = w.repo.joining.as_ref().expect("merging");
        assert_eq!((state.kind, state.other.as_str()), (git::Joining::Merge, "side"));
        assert_eq!(w.repo.to_settle, [dir.join("a.txt")]);
        let editor = w.active_editor().expect("the conflict, open").read(cx);
        assert_eq!(editor.conflicts().len(), 1);
    });
    // Settled, as ⌘. would, then committed.
    workspace.update_in(cx, |w, window, cx| {
        let editor = w.active_editor().unwrap().clone();
        editor.update(cx, |e, cx| e.set_text_for_test("both\n", cx));
        w.finish_joining(window, cx);
    });
    wait_for(cx, &|w| w.repo.joining.is_none());
    let log = String::from_utf8_lossy(&git(&["log", "-1", "--format=%P"]).stdout).into_owned();
    assert_eq!(log.split_whitespace().count(), 2, "a merge commit");
    assert_eq!(String::from_utf8_lossy(&git(&["show", "HEAD:a.txt"]).stdout), "both\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// The GitHub tab, through a stand-in for gh: a pull request listed, opened in the
/// code's place, a file's changes with the review's thread under its line, and a reply
/// sent to that thread.
#[cfg(unix)]
#[gpui::test]
fn a_pull_request_reviewed(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("github-page");
    let _ = std::fs::remove_dir_all(&dir);
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let repo = dunce::canonicalize(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = crate::tools::command("git").arg("-C").arg(&repo).args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    if crate::tools::command("git").arg("-C").arg(&repo).args(["init", "-q", "-b", "main"]).status().is_err() {
        return;
    }
    git(&["config", "user.name", "t"]);
    git(&["config", "user.email", "t@t"]);
    std::fs::write(repo.join("a.rs"), "fn a() {}\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "first"]);
    let base = git(&["rev-parse", "HEAD"]);
    git(&["switch", "-q", "-c", "feature"]);
    std::fs::write(repo.join("a.rs"), "fn a() {}\nfn b() {}\n").unwrap();
    git(&["commit", "-q", "-am", "b"]);
    let head = git(&["rev-parse", "HEAD"]);
    git(&["switch", "-q", "main"]);

    // gh's answers, and what it was asked.
    let pull = format!(
        r#"{{"number":5,"title":"Add b","author":{{"login":"ada"}},"headRefName":"feature","baseRefName":"main",
           "isDraft":false,"state":"OPEN","comments":[],"reviewDecision":"","updatedAt":"2026-10-11T00:00:00Z",
           "url":"u","statusCheckRollup":[],"body":"Adds b.","files":[{{"path":"a.rs","additions":1,"deletions":0,
           "changeType":"MODIFIED"}}],"baseRefOid":"{base}","headRefOid":"{head}","mergeable":"MERGEABLE"}}"#
    )
    .replace('\n', " ");
    std::fs::write(dir.join("pulls.json"), format!("[{pull}]")).unwrap();
    std::fs::write(dir.join("pull.json"), &pull).unwrap();
    std::fs::write(dir.join("files.json"), r#"{"filename":"a.rs","status":"modified","additions":1,"deletions":0}"#)
        .unwrap();
    std::fs::write(
        dir.join("review.json"),
        r#"{"id":11,"user":{"login":"bo"},"body":"Why b?","created_at":"2026-10-11T00:00:00Z","path":"a.rs","line":2}"#,
    )
    .unwrap();
    let asked = dir.join("asked.log");
    let script = format!(
        r#"#!/bin/sh
echo "$@" >> '{log}'
case "$*" in
  "repo view"*) echo '{{"nameWithOwner":"o/r","url":"https://github.com/o/r"}}' ;;
  *" user --jq .login") echo ada ;;
  "pr list"*) cat '{d}/pulls.json' ;;
  "issue list"*) echo '[]' ;;
  "pr view 5"*) cat '{d}/pull.json' ;;
  "pr view"*) echo 'no pull requests found' >&2; exit 1 ;;
  *"pulls/5/files --paginate"*) cat '{d}/files.json' ;;
  *"pulls/5/comments --paginate"*) cat '{d}/review.json' ;;
  *) echo '{{}}' ;;
esac
"#,
        log = asked.display(),
        d = dir.display()
    );
    let fake = dir.join("gh");
    std::fs::write(&fake, script).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    *crate::git::github::FAKE.lock().unwrap() = Some(fake);

    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = repo.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    fn wait(cx: &mut gpui::VisualTestContext, done: &mut dyn FnMut(&mut gpui::VisualTestContext) -> bool) {
        for _ in 0..300 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    workspace.update_in(cx, |w, window, cx| {
        w.show_changes(&ShowChanges, window, cx);
        w.git_view.update(cx, |v, cx| v.show_tab(crate::git::view::Tab::GitHub, cx));
    });
    let view = workspace.read_with(cx, |w, _| w.git_view.clone());
    wait(cx, &mut |cx| view.read_with(cx, |v, _| v.github.pulls.len() == 1));
    view.read_with(cx, |v, _| {
        assert_eq!(v.github.account, Some(crate::git::github::Account::SignedIn("ada".into())));
        assert_eq!(v.github.pulls[0].title, "Add b");
        assert!(v.github.mine.is_none(), "main has no pull request");
    });
    workspace.update_in(cx, |w, window, cx| {
        let view = w.git_view.clone();
        w.git_view_event(&view, &crate::git::view::GitViewEvent::ShowPull(5), window, cx)
    });
    let page = workspace.read_with(cx, |w, _| w.github_page.as_ref().map(|(p, _)| p.clone())).expect("shown");
    wait(cx, &mut |cx| page.read_with(cx, |p, _| p.detail.is_some()));
    page.update(cx, |p, cx| p.show_file(0, cx));
    wait(cx, &mut |cx| page.read_with(cx, |p, _| p.shown.is_some()));
    page.read_with(cx, |p, cx| {
        let editor = p.shown.as_ref().unwrap().read(cx);
        assert_eq!(editor.buffer.rope().to_string(), "fn a() {}\nfn b() {}\n");
        assert!(editor.in_review(), "its changes shown");
        let threads = editor.threads();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].line, 1, "under the line it's on");
        assert_eq!(threads[0].comments[0].1, "Why b?");
    });
    // Reply, from the thread's Reply…
    let editor = page.read_with(cx, |p, _| p.shown.clone().unwrap());
    editor.update(cx, |_, cx| cx.emit(crate::editor::EditorEvent::ReplyAsked(11)));
    cx.run_until_parked();
    assert_eq!(page.read_with(cx, |p, _| p.replying), Some(11));
    page.update_in(cx, |p, window, cx| {
        p.composer_for_test().update(cx, |input, cx| input.set_text("Because.", cx));
        p.send_for_test(window, cx);
    });
    wait(cx, &mut |cx| page.read_with(cx, |p, _| p.replying.is_none()));
    let asked_for = std::fs::read_to_string(&asked).unwrap();
    assert!(
        asked_for.contains("api --hostname github.com repos/o/r/pulls/5/comments/11/replies -X POST -f body=Because."),
        "{asked_for}"
    );
    cx.dispatch_action(crate::git::github_page::CloseGitHubPage);
    cx.run_until_parked();
    assert!(workspace.read_with(cx, |w, _| w.github_page.is_none()));
    *crate::git::github::FAKE.lock().unwrap() = None;
    std::fs::remove_dir_all(&dir).ok();
}

/// A very big file: its tab at once with a stand-in (which saves nothing over it), the
/// file read in the background, then its editor there, where it was asked to show.
#[gpui::test]
fn a_very_big_file_opens_in_the_background(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("read-in-background");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let line = "2026-10-12 INFO request served\n";
    let text = line.repeat((2 << 20) / line.len());
    let path = dir.join("big.log");
    std::fs::write(&path, &text).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(path.clone(), window, cx);
        let stand_in = w.active_editor().unwrap().clone();
        stand_in.update(cx, |e, cx| {
            assert!(e.is_opening());
            // Asked to show a line meanwhile, and saved: kept for later, nothing written.
            e.set_caret_point((1000, 4), cx);
            assert!(e.save_to_disk(cx));
        });
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap().len(), text.len(), "never written over");
    for _ in 0..300 {
        cx.run_until_parked();
        if workspace.read_with(cx, |w, cx| w.active_editor().is_some_and(|e| !e.read(cx).is_opening())) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    workspace.read_with(cx, |w, cx| {
        assert_eq!(w.tabs.len(), 1, "in the stand-in's place");
        let editor = w.active_editor().unwrap().read(cx);
        assert!(!editor.is_opening());
        assert_eq!(editor.buffer.len_chars(), text.len());
        assert_eq!(editor.caret_point(), (1000, 4), "where it was asked to show");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Unsaved text kept from last time, brought back into a very big file (or a server's)
/// while its stand-in is there: on the file once it's read, not gone with the stand-in.
#[gpui::test]
fn unsaved_text_brought_back_outlives_the_stand_in(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("unsaved-into-stand-in");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let line = "2026-10-12 INFO request served\n";
    let path = dir.join("big.log");
    std::fs::write(&path, line.repeat((2 << 20) / line.len())).unwrap();
    let unsaved = format!("{}an edit not saved\n", line.repeat(10));
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(path.clone(), window, cx);
        let stand_in = w.active_editor().unwrap().clone();
        stand_in.update(cx, |e, cx| {
            assert!(e.is_opening());
            e.restore_unsaved(&unsaved, cx);
        });
    });
    for _ in 0..300 {
        cx.run_until_parked();
        if workspace.read_with(cx, |w, cx| w.active_editor().is_some_and(|e| !e.read(cx).is_opening())) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    workspace.read_with(cx, |w, cx| {
        let editor = w.active_editor().unwrap().read(cx);
        assert!(!editor.is_opening());
        assert_eq!(editor.buffer.to_string(), unsaved, "the unsaved text, not the file's");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// ⌥⌘+ / ⌥⌘− / ⌥⌘0: the interface bigger, smaller, back to 100%, within its bounds;
/// the text being written keeps its size.
#[gpui::test]
fn the_interface_zooms(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("zoom");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.txt"), window, cx);
        window.focus(&w.focus_handle(cx));
    });
    cx.run_until_parked();
    let state = |cx: &mut gpui::VisualTestContext| {
        let rem = cx.update(|window, _| window.rem_size());
        let line = workspace.read_with(cx, |w, cx| w.active_editor().unwrap().read(cx).line_height());
        (rem, line)
    };
    let (rem, line) = state(cx);
    assert_eq!(rem, gpui::px(16.));
    cx.simulate_keystrokes("alt-secondary-= alt-secondary-=");
    cx.run_until_parked();
    assert_eq!(state(cx), (gpui::px(16. * 1.2), line), "the interface, not the text");
    cx.simulate_keystrokes("alt-secondary-0");
    cx.run_until_parked();
    assert_eq!(state(cx).0, gpui::px(16.));
    for _ in 0..10 {
        cx.simulate_keystrokes("alt-secondary--");
    }
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| cx.global::<Settings>().ui_zoom), crate::settings::MIN_ZOOM);
    std::fs::remove_dir_all(&dir).ok();
}

/// Line spacing from the settings reaches the open files.
#[gpui::test]
fn line_spacing_applies_to_open_files(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("line-spacing");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    let height = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| w.active_editor().unwrap().read(cx).line_height())
    };
    assert_eq!(height(cx), gpui::px(24.));
    cx.update(|_, cx| settings::update(cx, |s| s.line_spacing = crate::settings::LineSpacing::Relaxed));
    cx.run_until_parked();
    assert_eq!(height(cx), gpui::px(28.));
    // From ⌘K: "spacing", then → for the next one (round to Compact after Relaxed).
    cx.update(|_, cx| crate::keymap::register(crate::keymap::Keymap::Null, cx));
    workspace.update_in(cx, |w, window, cx| window.focus(&w.focus_handle(cx)));
    cx.simulate_keystrokes("secondary-k");
    cx.run_until_parked();
    cx.simulate_input("spacing");
    cx.executor().advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    let spacing = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| cx.global::<Settings>().line_spacing);
    assert_eq!(spacing(cx), crate::settings::LineSpacing::Compact);
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    assert_eq!(spacing(cx), crate::settings::LineSpacing::Normal);
    assert_eq!(height(cx), gpui::px(24.));
    std::fs::remove_dir_all(&dir).ok();
}

/// ⌘⇧F with nothing selected starts from the latest search made in a file.
#[gpui::test]
fn project_search_starts_from_the_latest_search(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("search-shared");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "alpha beta\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("a.txt"), window, cx));
    cx.update(|_, cx| crate::find_bar::remember_search("beta", cx));
    workspace.update_in(cx, |w, window, cx| w.search_project(&SearchProject, window, cx));
    cx.run_until_parked();
    workspace.read_with(cx, |w, cx| assert!(w.project_search.read(cx).has_query(cx)));
    assert_eq!(workspace.read_with(cx, |w, cx| w.project_search_text(cx)), None, "the field already has it");
    std::fs::remove_dir_all(&dir).ok();
}

/// Go to Last Edit opens the file last edited, at the edit; Back comes back.
#[gpui::test]
fn go_to_last_edit_goes_back_to_the_typing(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("last-edit");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(dir.join("b.txt"), "three\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.txt"), window, cx);
        let editor = w.active_editor().unwrap().clone();
        window.focus(&editor.focus_handle(cx));
        editor.update(cx, |e, cx| e.set_caret_point((1, 3), cx));
    });
    cx.simulate_input("!");
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("b.txt"), window, cx);
        window.focus(&w.focus_handle(cx));
    });
    let place = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| {
            let e = w.active_editor().unwrap().read(cx);
            (e.file_name(), e.caret_point())
        })
    };
    cx.dispatch_action(GoToLastEdit);
    assert_eq!(place(cx), ("a.txt".into(), (1, 4)));
    cx.dispatch_action(GoBack);
    assert_eq!(place(cx).0, "b.txt");
    std::fs::remove_dir_all(&dir).ok();
}

/// Compare with File…: the files' list, a file picked, the open one against it.
#[gpui::test]
fn a_file_is_compared_with_another(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("compare-file");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("new.txt"), "one\nTWO\nthree\n").unwrap();
    std::fs::write(dir.join("old.txt"), "one\ntwo\nthree\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("new.txt"), window, cx);
        w.pick_file_to_compare(window, cx);
    });
    cx.executor().advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    cx.simulate_input("old");
    cx.executor().advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    workspace.update(cx, |w, cx| {
        let editor = w.active_editor().unwrap().read(cx);
        assert_eq!(editor.file_name(), "new.txt", "still the same file");
        assert!(editor.in_review(), "its difference with old.txt shows");
        assert!(w.compare_from.is_none());
    });
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn the_status_bar_counts_what_is_selected(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let (e, cx) = cx.add_window_view(|_, cx| {
        Editor::new(crate::buffer::Buffer::from_text("one two\nthree\nfour\n"), Some("x.rs".into()), cx)
    });
    let label = |cx: &mut gpui::VisualTestContext, anchor: usize, head: usize| {
        e.update(cx, |e, _| {
            e.selection = crate::editor::Selection { anchor, head };
            let (line, col) = e.caret_point();
            position_label(e, line, col)
        })
    };
    assert_eq!(label(cx, 4, 4), "Ln 1, Col 5");
    assert_eq!(label(cx, 4, 7), "Ln 1, Col 8 · 3 selected");
    assert_eq!(label(cx, 0, 14), "Ln 3, Col 1 · 2 lines selected");
    assert_eq!(label(cx, 16, 2), "Ln 1, Col 3 · 3 lines selected");
    // In prose, words: in the file, or in the selection.
    let (notes, cx) = cx.add_window_view(|_, cx| {
        Editor::new(crate::buffer::Buffer::from_text("# Plan\n\n- buy milk\n"), Some("notes.md".into()), cx)
    });
    let label = |cx: &mut gpui::VisualTestContext, anchor: usize, head: usize| {
        notes.update(cx, |e, _| {
            e.selection = crate::editor::Selection { anchor, head };
            position_label(e, 0, 0)
        })
    };
    assert_eq!(label(cx, 0, 0), "Ln 1, Col 1 · 3 words");
    assert_eq!(label(cx, 10, 18), "Ln 1, Col 1 · 2 words selected");
    // A long text says about how long it takes to read.
    assert_eq!(reading_time(100), None);
    assert_eq!(reading_time(115).as_deref(), Some("1 min read"));
    assert_eq!(reading_time(1000).as_deref(), Some("4 min read"));
    let long = "word ".repeat(700);
    let (essay, cx) =
        cx.add_window_view(|_, cx| Editor::new(crate::buffer::Buffer::from_text(&long), Some("essay.md".into()), cx));
    let text = essay.update(cx, |e, _| position_label(e, 0, 0));
    assert_eq!(text, "Ln 1, Col 1 · 700 words · 3 min read");
    assert_eq!(spaced(&text), "Ln 1, Col 1\u{2002}·\u{2002}700 words\u{2002}·\u{2002}3 min read");
    assert_eq!(thousands(1234567), "1,234,567");
    assert_eq!(thousands(999), "999");
}

#[test]
fn the_servers_organize_imports_is_the_one_run() {
    use lsp_types::{CodeAction, CodeActionKind, CodeActionOrCommand, Command};
    let action = |title: &str, kind: Option<CodeActionKind>| {
        CodeActionOrCommand::CodeAction(CodeAction { title: title.into(), kind, ..Default::default() })
    };
    let picked = |list: Vec<CodeActionOrCommand>| {
        organize_action(list).map(|a| match a {
            CodeActionOrCommand::CodeAction(a) => a.title,
            CodeActionOrCommand::Command(c) => c.title,
        })
    };
    let sort = action("Sort imports", Some(CodeActionKind::SOURCE));
    let organize = action("Organize Imports", Some(CodeActionKind::new("source.organizeImports.ts")));
    assert_eq!(picked(vec![sort.clone(), organize]).as_deref(), Some("Organize Imports"));
    // One answer with no kind (a command alone): that's it.
    let command = CodeActionOrCommand::Command(Command { title: "Organize".into(), ..Default::default() });
    assert_eq!(picked(vec![command]).as_deref(), Some("Organize"));
    assert_eq!(picked(vec![]), None);
    assert_eq!(picked(vec![sort.clone(), sort.clone()]), None, "nothing that organizes imports");
    assert_eq!(picked(vec![sort]), None, "a lone action of another kind");
    let disabled = CodeActionOrCommand::CodeAction(CodeAction {
        title: "Organize Imports".into(),
        kind: Some(CodeActionKind::SOURCE_ORGANIZE_IMPORTS),
        disabled: Some(lsp_types::CodeActionDisabled { reason: "Nothing to organize".into() }),
        ..Default::default()
    });
    assert_eq!(picked(vec![disabled]), None, "a disabled one");
}

#[test]
fn changes_are_read_as_a_diff() {
    let changes = vec![
        ("src/a.rs".to_string(), Some("one\ntwo\n".to_string()), Some("one\n2\n".to_string())),
        ("new.txt".to_string(), None, Some("hello\n".to_string())),
    ];
    let diff = changes_as_diff(&changes, 10_000);
    assert!(diff.contains("--- a/src/a.rs\n+++ b/src/a.rs\n"), "{diff}");
    assert!(diff.contains("-two\n+2\n") && diff.contains("+hello\n"), "{diff}");
    assert!(changes_as_diff(&changes, 20).ends_with("[… more changes left out]\n"));
}

#[test]
fn a_failure_is_read_from_its_own_part_of_the_output() {
    let cargo = "running 2 tests\ntest cart::tests::adds ... FAILED\n\nfailures:\n\n\
        ---- cart::tests::adds stdout ----\nthread panicked at src/cart.rs:9:5:\nleft: 2\nright: 3\n\n\
        ---- cart::tests::other stdout ----\nnot this\n\nfailures:\n    cart::tests::adds\n";
    let part = failure_output(cargo, "cart::tests::adds");
    assert!(part.starts_with("---- cart::tests::adds stdout ----") && part.contains("right: 3"), "{part}");
    assert!(!part.contains("not this"));
    let pytest = "____ test_total ____\n    assert total() == 3\nE   assert 2 == 3\n____ test_other ____\nno\n";
    let part = failure_output(pytest, "tests/test_cart.py::test_total");
    assert!(part.contains("E   assert 2 == 3") && !part.contains("no\n"), "{part}");
    // Not found by name: the end of the run.
    assert_eq!(failure_output("a\nb\n", "x"), "a\nb");
}

#[test]
fn a_review_is_read_line_by_line() {
    let answer = "Here is what I found:\n\
        {\"file\": \"b/src/cart.rs\", \"line\": 12, \"code\": \"return x;\", \"note\": \"x can be zero.\"},\n\
        {\"file\": \"src/order.rs\", \"line\": 3, \"note\": \"  Never saved.  \"}\n\
        {\"file\": \"src/x.rs\", \"note\": \"\"}\n\
        not json";
    assert_eq!(
        review_findings(answer),
        [
            ("src/cart.rs".to_string(), 12, "return x;".to_string(), "x can be zero.".to_string()),
            ("src/order.rs".to_string(), 3, String::new(), "Never saved.".to_string()),
        ]
    );
    assert!(review_findings("").is_empty());
}

#[test]
fn code_is_copied_as_a_markdown_block() {
    let lines = ["    if a {".to_string(), "        b();".into(), "    }".into()];
    assert_eq!(code_block("src/a.rs", "rs", 3, 5, &lines), "`src/a.rs` lines 3–5\n\n```rs\nif a {\n    b();\n}\n```\n");
    // A fence in the code: a longer one around it.
    let md = ["```".to_string(), "x".into(), "```".into()];
    assert!(code_block("notes.md", "md", 1, 3, &md).contains("\n````md\n```\nx\n```\n````\n"));
    assert!(code_block("a.py", "py", 7, 7, &["pass".into()]).starts_with("`a.py` line 7"));
}

#[test]
fn terminal_tabs_are_named_after_their_folder() {
    assert_eq!(Workspace::terminal_label("ada@mac:~/code/null", 0), "null");
    assert_eq!(Workspace::terminal_label("ada@mac:/tmp/", 1), "tmp");
    assert_eq!(Workspace::terminal_label("", 2), "Terminal 3");
    // No title from the shell: the folder it's in, as the system has it.
    assert_eq!(Workspace::terminal_label("/Users/ada/code/app", 0), "app");
    // A name given to it wins over its folder.
    assert_eq!(Workspace::named_terminal_label(Some("server"), "ada@mac:~/code/null", 0), "server");
    assert_eq!(Workspace::named_terminal_label(None, "ada@mac:~/code/null", 0), "null");
    assert_eq!(Workspace::terminal_name("ada@mac:~/code/null"), "null");
    assert_eq!(Workspace::terminal_name("cargo run"), "cargo run");
    let labels = Workspace::distinct_labels(vec!["qa".into(), "api".into(), "qa".into(), "qa".into()]);
    assert_eq!(labels, ["qa", "api", "qa 2", "qa 3"]);
    // One you named "qa 2" keeps it; another "qa" takes the next number free.
    let labels = Workspace::distinct_labels(vec!["qa".into(), "qa".into(), "qa 2".into()]);
    assert_eq!(labels, ["qa", "qa 3", "qa 2"]);
}

/// The Tests list by keys: arrows through its rows, Return to the test.
#[gpui::test]
fn the_tests_list_by_keys(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("tests-keys");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();
    let code = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n    #[test]\n    fn takes() {}\n}\n";
    std::fs::write(dir.join("src/cart.rs"), code).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.show_tests(&ShowTests, window, cx));
    cx.run_until_parked();
    // The file's row, then adds, then takes; up past the top stays there.
    cx.simulate_keystrokes("up down down down down");
    assert_eq!(workspace.read_with(cx, |w, _| w.tests_panel.cursor), 2);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let (name, line) = workspace.read_with(cx, |w, cx| {
        let editor = w.active_editor().unwrap().read(cx);
        (editor.file_name(), editor.caret_point().0)
    });
    assert_eq!((name.as_str(), line), ("cart.rs", 5));
    std::fs::remove_dir_all(&dir).ok();
}

/// The Tests view finds the project's tests; a run's output says how each did, those
/// run from the list and, typed by hand, any of that name.
#[gpui::test]
fn tests_are_listed_and_their_results_read(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("tests-view");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();
    let code = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n    #[test]\n    fn takes() {}\n}\n";
    std::fs::write(dir.join("src/cart.rs"), code).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.show_tests(&ShowTests, window, cx));
    cx.run_until_parked();
    let path = dir.join("src/cart.rs");
    let names = workspace.read_with(cx, |w, _| {
        w.tests_panel
            .found
            .clone()
            .unwrap()
            .iter()
            .flat_map(|f| f.tests.iter().map(|t| t.id.clone()))
            .collect::<Vec<_>>()
    });
    assert_eq!(names, ["cart::tests::adds", "cart::tests::takes"]);
    let ran = |command: &str, output: &str| crate::terminal::Ran {
        name: "cargo".into(),
        command: command.to_string(),
        folder: dir.clone(),
        output: output.to_string(),
    };
    workspace.update(cx, |w, _| {
        let command = "cargo test -- --exact cart::tests::adds".to_string();
        w.tests_panel.running = Some((command.clone(), vec![(path.clone(), "cart::tests::adds".into())]));
        w.tests_panel.status.insert((path.clone(), "cart::tests::adds".into()), TestStatus::Running);
        w.read_test_results(&ran(&command, "test cart::tests::adds ... FAILED\n"));
        assert_eq!(w.tests_panel.status.get(&(path.clone(), "cart::tests::adds".into())), Some(&TestStatus::Failed));
        // Typed by hand: every test it names.
        w.read_test_results(&ran("cargo test", "test cart::tests::adds ... ok\ntest cart::tests::takes ... ok\n"));
        assert_eq!(w.tests_panel.status.get(&(path.clone(), "cart::tests::adds".into())), Some(&TestStatus::Passed));
        assert_eq!(w.tests_panel.status.get(&(path.clone(), "cart::tests::takes".into())), Some(&TestStatus::Passed));
        // Run from the list but not said (it didn't build): not known.
        w.tests_panel.running = Some(("cargo test x".into(), vec![(path.clone(), "cart::tests::takes".into())]));
        w.tests_panel.status.insert((path.clone(), "cart::tests::takes".into()), TestStatus::Running);
        w.read_test_results(&ran("cargo test x", "error[E0425]: cannot find value\n"));
        assert_eq!(w.tests_panel.status.get(&(path.clone(), "cart::tests::takes".into())), None);
    });
    // A test added and saved: listed.
    workspace.update_in(cx, |w, window, cx| w.open_file(path.clone(), window, cx));
    let editor = workspace.read_with(cx, |w, _| w.active_editor().unwrap().clone());
    // How they did, in the file's gutter: adds passed (line 3); takes not known.
    workspace.update(cx, |w, cx| w.show_test_marks(cx));
    assert_eq!(editor.read_with(cx, |e, _| e.test_marks.clone()), [(3, 1)]);
    let more = code.replace("    fn takes() {}\n", "    fn takes() {}\n    #[test]\n    fn more() {}\n");
    editor.update(cx, |e, cx| {
        e.restore_unsaved(&more, cx);
        e.save_to_disk(cx);
    });
    cx.run_until_parked();
    let count = workspace.read_with(cx, |w, _| w.tests_panel.found.as_ref().unwrap()[0].tests.len());
    assert_eq!(count, 3);
    std::fs::remove_dir_all(&dir).ok();
}

/// A command's output in the terminal: its problems in files that exist join the list
/// F8 and ⌘⇧M go through; the next command's replace them.
#[gpui::test]
fn problems_printed_in_the_terminal_are_listed(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("terminal-problems");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.c"), "int main() { return x; }\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let ran = |command: &str, output: &str| crate::terminal::Ran {
        name: command.split(' ').next().unwrap().to_string(),
        command: command.to_string(),
        folder: dir.join("src"),
        output: output.to_string(),
    };
    workspace.update(cx, |w, cx| {
        // From where it ran, the way back up included; outside the project, not listed.
        let output = "../src/main.c:1:21: error: use of undeclared identifier 'x'\ngone.c:3:1: error: not here\n/etc/hosts:1:1: error: elsewhere\n";
        w.read_reported(&ran("make", output), cx);
        let places = w.problem_places(cx);
        assert_eq!(places.len(), 1, "only files that exist: {places:?}");
        let (path, d) = &places[0];
        assert_eq!(path, &dir.join("src/main.c"));
        assert_eq!((d.range.start.line, d.range.start.character), (0, 20));
        assert_eq!(d.source.as_deref(), Some("make"));
        // Another command, or a search, leaves them be.
        w.read_reported(&ran("ls -la", "main.c\n"), cx);
        w.read_reported(&ran("grep -rn x .", "./main.c:1:int main() { return x; }\n"), cx);
        assert_eq!(w.problem_places(cx).len(), 1);
        // The same command again, clean: they go.
        w.read_reported(&ran("make", "nothing to be done\n"), cx);
        assert!(w.problem_places(cx).is_empty());
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Hide from Files: the folder goes from the files, written into the project's settings.
#[gpui::test]
fn hiding_from_the_files(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("hide-from-files");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::write(dir.join("build/out.txt"), "x").unwrap();
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let names = |cx: &mut gpui::VisualTestContext| workspace.read_with(cx, |w, cx| w.tree.read(cx).shown_names());
    assert!(names(cx).contains(&"build".to_string()));
    cx.update(|_, cx| crate::settings::hide_in_project(&dir, "/build/", cx)).unwrap();
    cx.run_until_parked();
    // (The project's settings folder shows now, beside what's left.)
    assert_eq!(names(cx), [".null", "a.txt"]);
    let written = std::fs::read_to_string(crate::settings::project_file(&dir)).unwrap();
    assert!(written.contains("files_exclude") && written.contains("/build/"), "{written}");
    std::fs::remove_dir_all(&dir).ok();
}

/// ⌘2 shows the second tab, ⌘9 the last.
#[gpui::test]
fn number_keys_go_to_tabs(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("tab-numbers");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        for name in ["a.txt", "b.txt", "c.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
    });
    let shown = |cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| w.active_editor().map(|e| e.read(cx).file_name()).unwrap_or_default())
    };
    cx.simulate_keystrokes("secondary-2");
    assert_eq!(shown(cx), "b.txt");
    cx.simulate_keystrokes("secondary-9");
    assert_eq!(shown(cx), "c.txt");
    cx.simulate_keystrokes("secondary-1");
    assert_eq!(shown(cx), "a.txt");
    // Two sides joined: one again, a file open on both keeping one tab.
    workspace.update_in(cx, |w, window, cx| {
        w.open_on_other_side(window, cx);
        assert!(w.is_split());
        w.join_sides(&JoinSides, window, cx);
        assert!(!w.is_split());
        assert_eq!(w.tabs.len(), 3, "the copy closed");
        assert_eq!(w.active_editor().map(|e| e.read(cx).file_name()).as_deref(), Some("a.txt"));
    });
    // A file that can't be written says so (its tab shows a lock).
    let locked = dir.join("locked.txt");
    std::fs::write(&locked, "x").unwrap();
    let mut permissions = std::fs::metadata(&locked).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&locked, permissions.clone()).unwrap();
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(locked.clone(), window, cx);
        assert!(w.active_editor().unwrap().read(cx).read_only);
        assert!(!w.tabs[0].editor.read(cx).read_only);
    });
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&locked, permissions).ok();
    std::fs::remove_dir_all(&dir).ok();
}

/// `@` typed in ⌘P: the open file's symbols, what follows it kept as the search.
#[gpui::test]
fn at_in_the_files_lists_the_file_s_symbols(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("at-symbols");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.rs"), "fn main() {}\nfn helper() {}\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.rs"), window, cx);
        w.open_palette(PaletteKind::Files, window, cx);
        let (palette, _) = w.palette.as_ref().unwrap();
        palette.update(cx, |p, cx| p.set_query("@hel", cx));
    });
    cx.run_until_parked();
    workspace.update(cx, |w, cx| {
        let (palette, _) = w.palette.as_ref().expect("a list open");
        let palette = palette.read(cx);
        assert_eq!(palette.kind(), PaletteKind::Locations);
        assert_eq!(palette.query(), "hel");
    });
    // Notices shown lately, newest first.
    workspace.update_in(cx, |w, window, cx| {
        w.close_palette(window, cx);
        w.show_notice("first".into(), cx);
        w.show_notice("second".into(), cx);
        w.recent_notices(&RecentNotices, window, cx);
        let (palette, _) = w.palette.as_ref().expect("a list open");
        assert_eq!(palette.read(cx).location_texts(), ["second\tjust now", "first\tjust now"]);
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// "Close Saved Tabs" leaves the ones with unsaved changes (and pinned ones), asking
/// nothing; "Save Without Formatting" writes the text as it is, untidied.
#[gpui::test]
fn closing_saved_tabs_and_saving_as_is(cx: &mut gpui::TestAppContext) {
    use gpui::EntityInputHandler as _;
    let dir = crate::tools::test_dir("close-saved");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        std::fs::write(dir.join(name), "x  \n").unwrap();
    }
    std::fs::write(dir.join(".editorconfig"), "root = true\n[*]\ntrim_trailing_whitespace = true\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let names =
        |w: &Workspace, cx: &App| -> Vec<String> { w.tabs.iter().map(|t| t.editor.read(cx).file_name()).collect() };
    workspace.update_in(cx, |w, window, cx| {
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
        let a = w.tabs[0].editor.clone();
        w.set_pinned(&a, true, cx);
        // Nothing unsaved: the same as "Close All", so not offered.
        assert!(!w.tab_menu_items(&a, cx).contains(&TabMenuItem::CloseSaved));
        let c = w.tabs.iter().find(|t| t.editor.read(cx).file_name() == "c.txt").unwrap().editor.clone();
        c.update(cx, |e, cx| e.replace_text_in_range(None, "y", window, cx));
        assert!(w.tab_menu_items(&a, cx).contains(&TabMenuItem::CloseSaved));
        // Deleted on disk: its text is only here now, so it isn't "saved".
        let d = w.tabs.iter().find(|t| t.editor.read(cx).file_name() == "d.txt").unwrap().editor.clone();
        d.update(cx, |e, _| e.missing = true);
        w.close_saved_tabs(&CloseSavedTabs, window, cx);
    });
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "nothing asked");
    workspace.update_in(cx, |w, window, cx| {
        assert_eq!(names(w, cx), ["a.txt", "c.txt", "d.txt"], "the pinned one, the unsaved one, the deleted one");
        // As it is: the spaces .editorconfig would take away stay.
        w.show_tab(1, true, window, cx);
        w.save_without_formatting(&SaveWithoutFormatting, window, cx);
        assert_eq!(std::fs::read_to_string(dir.join("c.txt")).unwrap(), "yx  \n");
        assert!(!w.active_editor().unwrap().read(cx).buffer.is_dirty());
        // Saved as usual, tidied.
        w.active_editor().unwrap().update(cx, |e, cx| e.replace_text_in_range(None, "z", window, cx));
        w.save_active(&Save, window, cx);
        assert_eq!(std::fs::read_to_string(dir.join("c.txt")).unwrap(), "yzx\n");
        // Changed on disk meanwhile: asked about first, then written as it is still.
        w.active_editor().unwrap().update(cx, |e, cx| {
            e.replace_text_in_range(None, "  ", window, cx);
            e.disk_changed = true;
            assert!(!e.save_as_is(cx), "asked about first");
            assert!(e.overwrite_disk(cx), "Save Mine");
        });
        assert_eq!(std::fs::read_to_string(dir.join("c.txt")).unwrap(), "yz  x\n");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A pinned tab goes first, stays through "Close Others" and "Close All", and is kept
/// pinned with the session.
#[gpui::test]
fn pinned_tabs_stay(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("pinned-tabs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let names =
        |w: &Workspace, cx: &App| -> Vec<String> { w.tabs.iter().map(|t| t.editor.read(cx).file_name()).collect() };
    workspace.update_in(cx, |w, window, cx| {
        for name in ["a.txt", "b.txt", "c.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
        let c = w.tabs[2].editor.clone();
        assert!(w.tab_menu_items(&c, cx).contains(&TabMenuItem::Pin));
        w.tab_menu = Some(TabMenu { editor: c.clone(), position: Default::default() });
        w.run_tab_menu_item(TabMenuItem::Pin, window, cx);
        assert_eq!(names(w, cx), ["c.txt", "a.txt", "b.txt"], "first");
        assert!(w.tab_menu_items(&c, cx).contains(&TabMenuItem::Unpin));
        assert_eq!(w.active_editor(), Some(&c), "still the one shown");
        // A tab opened next to it goes after it.
        w.open_file(dir.join("d.txt"), window, cx);
        assert_eq!(names(w, cx), ["c.txt", "d.txt", "a.txt", "b.txt"]);
        let a = w.tabs[2].editor.clone();
        w.tab_menu = Some(TabMenu { editor: a, position: Default::default() });
        w.run_tab_menu_item(TabMenuItem::CloseOthers, window, cx);
        assert_eq!(names(w, cx), ["c.txt", "a.txt"], "the pinned one stays");
        let session = w.session(cx);
        assert_eq!(session.tabs.iter().map(|t| t.pinned).collect::<Vec<_>>(), [true, false]);
        w.close_all_tabs(&CloseAllTabs, window, cx);
        assert_eq!(names(w, cx), ["c.txt"]);
        // Two pinned, the first shown: a file opened goes after them, and is the one shown.
        w.open_file(dir.join("a.txt"), window, cx);
        let a = w.active_editor().unwrap().clone();
        w.set_pinned(&a, true, cx);
        let first = w.tabs[0].editor.clone();
        let ix = w.tabs.iter().position(|t| t.editor == first).unwrap();
        w.activate(ix, window, cx);
        w.open_file(dir.join("b.txt"), window, cx);
        assert_eq!(names(w, cx), ["c.txt", "a.txt", "b.txt"]);
        assert_eq!(w.active_editor().map(|e| e.read(cx).file_name()), Some("b.txt".to_string()));
    });
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn a_tab_s_menu_closes_to_the_right_and_copies_its_path(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("tab-menu");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    for name in ["a.txt", "b.txt", "src/c.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        for name in ["a.txt", "b.txt", "src/c.txt"] {
            w.open_file(dir.join(name), window, cx);
        }
        use TabMenuItem::*;
        let (first, last) = (w.tabs[0].editor.clone(), w.tabs[2].editor.clone());
        // The last tab has nothing to its right.
        assert!(!w.tab_menu_items(&last, cx).contains(&CloseToTheRight));
        assert_eq!(
            w.tab_menu_items(&first, cx),
            [
                Pin,
                Close,
                CloseOthers,
                CloseToTheRight,
                MoveRight,
                MoveDown,
                Rename,
                CopyPath,
                CopyRelativePath,
                Reveal,
                OpenInTerminal,
                OtherSide,
                Duplicate
            ]
        );
        w.tab_menu = Some(TabMenu { editor: last.clone(), position: Default::default() });
        w.run_tab_menu_item(CopyRelativePath, window, cx);
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()), Some("src/c.txt".into()));
        w.tab_menu = Some(TabMenu { editor: first.clone(), position: Default::default() });
        w.run_tab_menu_item(CloseToTheRight, window, cx);
        assert_eq!(w.tabs.len(), 1);
        assert!(w.tab_menu.is_none());
        window.focus(&w.focus_handle(cx));
    });
    // The same from ⌘K, for the open file.
    let clipboard = |cx: &mut gpui::VisualTestContext| cx.read_from_clipboard().and_then(|c| c.text());
    cx.dispatch_action(CopyRelativeFilePath);
    assert_eq!(clipboard(cx), Some("a.txt".into()));
    cx.dispatch_action(CopyFilePath);
    assert_eq!(clipboard(cx), Some(dir.join("a.txt").display().to_string()));
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn renaming_a_file_without_a_server_just_renames_it(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("rename");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("notes.txt"), "hello\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let (from, to) = (dir.join("notes.txt"), dir.join("ideas.txt"));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(from.clone(), window, cx);
        w.rename_file(from.clone(), to.clone(), cx);
    });
    cx.run_until_parked();
    assert!(!from.exists() && to.exists());
    workspace.update(cx, |w, cx| {
        assert_eq!(w.active_editor().unwrap().read(cx).path(), Some(to.as_path()));
    });
    // From ⌘K: the name is asked for in the files, as there.
    workspace.update_in(cx, |w, window, cx| window.focus(&w.focus_handle(cx)));
    cx.dispatch_action(RenameFile);
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("plans.txt");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let renamed = dir.join("plans.txt");
    assert!(!to.exists() && renamed.exists());
    workspace.update(cx, |w, cx| {
        assert_eq!(w.active_editor().unwrap().read(cx).path(), Some(renamed.as_path()));
    });
    // Move File to Trash… asks first (answered Cancel: the test leaves the real Trash alone).
    workspace.update_in(cx, |w, window, cx| window.focus(&w.focus_handle(cx)));
    cx.dispatch_action(TrashFile);
    cx.run_until_parked();
    workspace.update(cx, |w, _| assert!(w.trash_prompt.is_some(), "asked in the window"));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    workspace.update(cx, |w, _| assert!(w.trash_prompt.is_none()));
    assert!(renamed.exists());
    std::fs::remove_dir_all(&dir).ok();
}

/// A file committed whole: the changes shown in it end. Close Folder leaves the window on
/// Null's empty folder, with no tabs.
#[gpui::test]
fn committing_ends_the_review_and_a_folder_closes(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("close-folder");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "two\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.txt"), window, cx);
        let editor = w.active_editor().unwrap().clone();
        editor.update(cx, |e, cx| e.start_ai_review("one\n".into(), cx));
        assert!(editor.read(cx).in_review());
        w.end_reviews_of(&[dir.join("other.txt")], cx);
        assert!(editor.read(cx).in_review(), "another file's commit leaves it");
        w.end_reviews_of(&[dir.join("a.txt")], cx);
        assert!(!editor.read(cx).in_review());
        window.focus(&w.focus_handle(cx));
    });
    cx.dispatch_action(CloseFolder);
    cx.run_until_parked();
    workspace.read_with(cx, |w, cx| {
        assert_eq!(Some(w.root(cx).to_path_buf()), crate::session::scratch_folder());
        assert!(w.tabs.is_empty());
    });
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn unsaved_work_comes_back_after_a_crash(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("backup");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    // Typing in a file and in a new one, then the backup is written…
    let root = dir.clone();
    let (first, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    first.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.txt"), window, cx);
        w.active_editor().unwrap().update(cx, |e, cx| e.type_text_for_test(0, "zero ", cx));
        w.new_untitled(&NewUntitled, window, cx);
        w.active_editor().unwrap().update(cx, |e, cx| e.type_text_for_test(0, "a draft", cx));
        w.write_backups(cx);
    });
    cx.run_until_parked();
    assert_eq!(crate::session::load_backups(&dir).len(), 2);
    // …and Null goes away without asking (a crash). Opening the project again:
    let root = dir.clone();
    let second = cx.update(|window, cx| cx.new(|cx| Workspace::new(root, window, cx)));
    second.update_in(cx, |w, window, cx| {
        w.restore_session(crate::session::Session::default(), window, cx);
        let texts: Vec<(Option<String>, String, bool)> = w
            .tabs
            .iter()
            .map(|t| {
                let e = t.editor.read(cx);
                (
                    e.path().map(|_| e.file_name()).filter(|_| e.path().is_some()),
                    e.buffer.to_string(),
                    e.buffer.is_dirty(),
                )
            })
            .collect();
        assert!(texts.contains(&(Some("a.txt".into()), "zero one\n".into(), true)), "{texts:?}");
        assert!(texts.contains(&(None, "a draft".into(), true)), "{texts:?}");
        // The file itself wasn't touched.
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
        // Leaving the project properly (after the save question) lets the backup go.
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        w.finish_close(CloseAction::SwitchProject(elsewhere), window, cx);
    });
    cx.run_until_parked();
    assert!(crate::session::load_backups(&dir).is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

/// An error reported in a file: it and its folder stand out in the files; a warning
/// doesn't, and once fixed the mark goes.
#[gpui::test]
fn files_with_errors_stand_out(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("tree-errors");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.rs"), "fn a() {}\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let file = dir.join("src/a.rs");
    let report = |severity, cx: &mut gpui::VisualTestContext| {
        let file = file.clone();
        workspace.update(cx, |w, cx| {
            w.lsp.update(cx, |lsp, cx| {
                let diagnostic = lsp_types::Diagnostic { severity, message: "x".into(), ..Default::default() };
                lsp.set_diagnostics(file, severity.map(|_| diagnostic).into_iter().collect());
                cx.emit(crate::lsp::store::LspEvent::DiagnosticsChanged);
            })
        });
        cx.run_until_parked();
    };
    let marked = |path: &Path, cx: &mut gpui::VisualTestContext| {
        workspace.read_with(cx, |w, cx| w.tree.read(cx).marked_for_errors(path))
    };
    report(Some(lsp_types::DiagnosticSeverity::ERROR), cx);
    assert!(marked(&file, cx) && marked(&dir.join("src"), cx));
    report(Some(lsp_types::DiagnosticSeverity::WARNING), cx);
    assert!(!marked(&file, cx), "a warning isn't an error");
    report(None, cx);
    assert!(!marked(&dir.join("src"), cx));
    std::fs::remove_dir_all(&dir).ok();
}

/// VS Code's settings: what changes said, brought over only when asked to.
#[gpui::test]
fn vs_code_settings_are_brought_over_when_asked(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("vscode-import");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("settings.json");
    std::fs::write(&file, "{ // mine\n \"editor.fontSize\": 15, \"editor.cursorStyle\": \"underline\", }").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.vs_code_settings_file = Some(("VS Code", file.clone()));
        w.import_vs_code_settings(&ImportVsCodeSettings, window, cx);
    });
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(cx.global::<Settings>().font_size, Settings::default().font_size));
    workspace.update_in(cx, |w, window, cx| w.import_vs_code_settings(&ImportVsCodeSettings, window, cx));
    cx.simulate_prompt_answer("Bring Over");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = cx.global::<Settings>();
        assert_eq!((s.font_size, s.caret), (15., crate::settings::CaretShape::Underline));
    });
    // Again: nothing to ask about.
    workspace.update_in(cx, |w, window, cx| w.import_vs_code_settings(&ImportVsCodeSettings, window, cx));
    assert!(!cx.has_pending_prompt());
    std::fs::remove_dir_all(&dir).ok();
}

/// The outline under the open file, in the files: Show Outline opens it there (and closes
/// it), its symbols under the file's row, one clicked goes to its line; Esc in the
/// search in files: what's typed cleared, then back to the files.
#[gpui::test]
fn the_outline_unfolds_under_the_open_file(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("outline-in-files");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("shop.py"),
        "class Shop:\n    def open(self):\n        pass\n\n    def close(self):\n        pass\n",
    )
    .unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("shop.py"), window, cx);
        w.show_outline(&ShowOutline, window, cx);
    });
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| {
        let tree = w.tree.read(cx);
        assert!(tree.outline_open());
        assert_eq!(tree.shown_symbols(), ["Shop", "open", "close"]);
        // A symbol clicked: to its line.
        let path = dir.join("shop.py");
        w.tree.update(cx, |_, cx| cx.emit(crate::file_tree::FileTreeEvent::GoToLine(path, 4)));
        let _ = window;
    });
    cx.run_until_parked();
    workspace.update_in(cx, |w, window, cx| {
        assert_eq!(w.active_editor().unwrap().read(cx).caret_point().0, 4, "at close");
        // Show Outline again: closed.
        w.show_outline(&ShowOutline, window, cx);
        assert!(!w.tree.read(cx).outline_open());
        assert!(w.tree.read(cx).shown_symbols().is_empty());
        // Esc in the search: what's typed goes, then the search does.
        w.search_project(&SearchProject, window, cx);
        assert!(w.sidebar_search.on);
        w.project_search.update(cx, |search, cx| search.focus(Some("shop".into()), window, cx));
        w.leave_search(&LeaveSearch, window, cx);
        assert!(w.sidebar_search.on && !w.project_search.read(cx).has_query(cx));
        w.leave_search(&LeaveSearch, window, cx);
        assert!(!w.sidebar_search.on);
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A preview scrolled by hand: its source beside it follows, the block at the
/// preview's top at the source's; the source's own following doesn't move it back.
#[gpui::test]
fn the_source_follows_its_preview(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("preview-leads");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text: String = (0..120).map(|i| format!("## Part {i}\n\nWords about part {i}.\n\n")).collect();
    std::fs::write(dir.join("guide.md"), &text).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("guide.md"), window, cx);
        w.open_preview_to_the_side(&OpenPreviewToTheSide, window, cx);
    });
    cx.run_until_parked();
    let (source, preview) = workspace.read_with(cx, |w, cx| {
        let reading = |t: &&Tab| t.editor.read(cx).reading;
        let preview = w.tabs.iter().find(reading).expect("a preview").editor.clone();
        let source = w.tabs.iter().find(|t| !reading(t)).expect("the source").editor.clone();
        (source, preview)
    });
    assert_eq!(source.read_with(cx, |e, _| e.top_line()), 0);
    let at = cx.debug_bounds("markdown-preview").expect("the preview drawn").center();
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0., -10.)),
        ..Default::default()
    });
    cx.run_until_parked();
    let top = source.read_with(cx, |e, _| e.top_line());
    assert!(top > 0, "the source didn't follow");
    // In the block shown at the preview's top (as far down it as the preview is).
    let block = preview.read_with(cx, |p, _| {
        let (_, blocks) = p.markdown.as_ref().unwrap();
        let ix = p.reading_scroll.top_item();
        (blocks[ix].0, blocks.get(ix + 1).map_or(usize::MAX, |b| b.0))
    });
    assert!(block.0 <= top && top < block.1.max(block.0 + 1), "{top} not in {block:?}");
    let offset = preview.read_with(cx, |p, _| p.reading_scroll.offset().y);
    cx.run_until_parked();
    assert_eq!(preview.read_with(cx, |p, _| p.reading_scroll.offset().y), offset, "the preview stays put");
    std::fs::remove_dir_all(&dir).ok();
}

/// A file dragged from the files into a Markdown file: linked where it's dropped.
#[gpui::test]
fn a_file_dragged_from_the_files_is_linked(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("tree-drop-link");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("shot.png"), "x").unwrap();
    std::fs::write(dir.join("notes.md"), "See: \n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| w.open_file(dir.join("notes.md"), window, cx));
    cx.run_until_parked();
    let editor = workspace.read_with(cx, |w, _| w.active_editor().unwrap().clone());
    let selector = format!("tree-row {}", dir.join("shot.png").display());
    let row = cx.debug_bounds(Box::leak(selector.into_boxed_str())).expect("the row").center();
    let target = editor.read_with(cx, |e, _| e.caret_bounds(5).expect("drawn").center());
    cx.simulate_event(gpui::MouseDownEvent {
        position: row,
        button: gpui::MouseButton::Left,
        modifiers: Default::default(),
        click_count: 1,
        first_mouse: false,
    });
    for step in 1..=4 {
        let t = step as f32 / 4.;
        let position = gpui::point(row.x + (target.x - row.x) * t, row.y + (target.y - row.y) * t);
        cx.simulate_event(gpui::MouseMoveEvent {
            position,
            pressed_button: Some(gpui::MouseButton::Left),
            modifiers: Default::default(),
        });
    }
    cx.simulate_event(gpui::MouseUpEvent {
        position: target,
        button: gpui::MouseButton::Left,
        modifiers: Default::default(),
        click_count: 1,
    });
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert_eq!(e.buffer.to_string(), "See: ![shot](shot.png)\n"));
    std::fs::remove_dir_all(&dir).ok();
}

/// Renaming a folder of images, then moving a guide up a level: the Markdown links to
/// them, and the guide's own, still point where they should; the open README too.
#[gpui::test]
fn markdown_links_follow_renames(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("markdown-links");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("img")).unwrap();
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("img/a.png"), "x").unwrap();
    std::fs::write(dir.join("README.md"), "![a](img/a.png) and [guide](docs/guide.md#run)\n").unwrap();
    std::fs::write(dir.join("docs/guide.md"), "Back to [readme](../README.md), ![a](../img/a.png)\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("README.md"), window, cx);
        w.rename_file(dir.join("img"), dir.join("pics"), cx);
    });
    cx.run_until_parked();
    workspace.update_in(cx, |w, _, cx| w.rename_file(dir.join("docs/guide.md"), dir.join("guide.md"), cx));
    cx.run_until_parked();
    // The open README changed in its tab (saved with the rest).
    workspace.update(cx, |w, cx| {
        let readme = w.active_editor().unwrap().read(cx).buffer.to_string();
        assert_eq!(readme, "![a](pics/a.png) and [guide](guide.md#run)\n");
    });
    assert_eq!(
        std::fs::read_to_string(dir.join("guide.md")).unwrap(),
        "Back to [readme](README.md), ![a](pics/a.png)\n"
    );
    // Two pictures moved together (dropped at once), linked on one line of a closed file:
    // each move's changes worked out after the one before landed, so both links are right.
    std::fs::write(dir.join("b.png"), "x").unwrap();
    std::fs::write(dir.join("c.png"), "x").unwrap();
    std::fs::write(dir.join("gallery.md"), "![](b.png) ![](c.png)\n").unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    workspace.update(cx, |w, cx| {
        w.queue_rename(dir.join("b.png"), dir.join("assets/b.png"), cx);
        w.queue_rename(dir.join("c.png"), dir.join("assets/c.png"), cx);
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(dir.join("gallery.md")).unwrap(), "![](assets/b.png) ![](assets/c.png)\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn a_file_moved_to_a_folder_keeps_its_tab(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("move-tab");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("notes.md"), "hello\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let (from, to) = (dir.join("notes.md"), dir.join("docs/notes.md"));
    workspace.update_in(cx, |w, window, cx| {
        w.open_file(from.clone(), window, cx);
        // What dropping it on the folder asks for.
        w.rename_file(from.clone(), to.clone(), cx);
    });
    cx.run_until_parked();
    assert!(!from.exists() && to.is_file());
    workspace.update(cx, |w, cx| assert_eq!(w.active_editor().unwrap().read(cx).path(), Some(to.as_path())));
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn quitting_asks_every_window_with_unsaved_changes(cx: &mut gpui::TestAppContext) {
    let make = |name: &str| {
        let dir = crate::tools::test_dir(&format!("quit-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        dir
    };
    let (first, second) = (make("one"), make("two"));
    cx.update(|cx| {
        // Asking, rather than keeping the changes for next time.
        cx.set_global(Settings { keep_unsaved: false, ..Default::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let open = |cx: &mut gpui::TestAppContext, dir: &Path| {
        let root = dir.to_path_buf();
        let window = cx.add_window(|window, cx| Workspace::new(root, window, cx));
        let file = dir.join("a.txt");
        window
            .update(cx, |w, window, cx| {
                w.open_file(file, window, cx);
                w.active_editor().unwrap().update(cx, |e, cx| e.type_text_for_test(0, "edit ", cx));
            })
            .unwrap();
        window
    };
    let (one, two) = (open(cx, &first), open(cx, &second));
    // ⌘Q in the first window: it asks about its file…
    one.update(cx, |w, window, cx| w.quit(&Quit, window, cx)).unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    // …then the second window asks about its own, rather than Null quitting over it.
    assert!(one.update(cx, |w, _, _| w.quitting).unwrap());
    assert!(cx.has_pending_prompt());
    assert!(!two.update(cx, |w, _, _| w.quitting).unwrap());
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    std::fs::remove_dir_all(&first).ok();
    std::fs::remove_dir_all(&second).ok();
}

/// Quitting with unsaved changes, kept for next time: no question, and they come back.
#[gpui::test]
fn quitting_keeps_unsaved_changes_for_next_time(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("quit-keep");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let window = cx.add_window(|window, cx| Workspace::new(root, window, cx));
    window
        .update(cx, |w, window, cx| {
            w.open_file(dir.join("a.txt"), window, cx);
            w.active_editor().unwrap().update(cx, |e, cx| e.type_text_for_test(0, "kept ", cx));
            w.quit(&Quit, window, cx);
            assert!(w.quitting);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "no question");
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "a\n", "the file isn't saved");
    // Next time: the change is back, still unsaved.
    let root = dir.clone();
    let again = cx.add_window(|window, cx| Workspace::new(root, window, cx));
    again
        .update(cx, |w, window, cx| {
            w.restore_session(crate::session::Session::default(), window, cx);
            let e = w.active_editor().unwrap().read(cx);
            assert_eq!((e.buffer.to_string(), e.buffer.is_dirty()), ("kept a\n".to_string(), true));
        })
        .unwrap();
    crate::session::save_backups(&dir, &[]);
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn a_file_open_on_both_sides_stays_the_same_on_both(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("twins");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.clone();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let (left, right) = workspace.update_in(cx, |w, window, cx| {
        w.open_file(dir.join("a.txt"), window, cx);
        w.open_on_other_side(window, cx);
        assert!(w.is_split());
        (w.tabs[w.side_tabs(0)[0]].editor.clone(), w.tabs[w.side_tabs(1)[0]].editor.clone())
    });
    let text = |cx: &mut gpui::VisualTestContext, e: &Entity<Editor>| e.read_with(cx, |e, _| e.buffer.to_string());
    // Typing on the left shows on the right, and the other way round.
    left.update(cx, |e, cx| e.type_text_for_test(0, "zero\n", cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &right), "zero\none\ntwo\n");
    right.update(cx, |e, cx| e.type_text_for_test(e.buffer.len_chars(), "three\n", cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &left), "zero\none\ntwo\nthree\n");
    assert!(right.read_with(cx, |e, _| e.lsp_follower) && !left.read_with(cx, |e, _| e.lsp_follower));
    // Saving one saves both.
    left.update(cx, |e, cx| e.save_to_disk(cx));
    cx.run_until_parked();
    assert!(!right.read_with(cx, |e, _| e.buffer.is_dirty()));
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "zero\none\ntwo\nthree\n");
    // Made longer by another program (a pull): both read it, and typing on one isn't
    // replayed on the other with the read (that doubled its end).
    std::fs::write(dir.join("a.txt"), "zero\none\ntwo\nthree\nfour\nfive\n").unwrap();
    workspace.update(cx, |w, cx| w.files_changed(vec![dir.join("a.txt")], cx));
    cx.run_until_parked();
    left.update(cx, |e, cx| e.type_text_for_test(0, "!", cx));
    cx.run_until_parked();
    assert_eq!(text(cx, &right), "!zero\none\ntwo\nthree\nfour\nfive\n");
    assert_eq!(text(cx, &left), text(cx, &right));
    // Closing the first copy: the other one takes over the language server.
    workspace.update_in(cx, |w, window, cx| {
        let ix = w.side_tabs(0)[0];
        w.remove_tab(ix, window, cx);
    });
    assert!(!right.read_with(cx, |e, _| e.lsp_follower));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn long_paths_keep_their_end() {
    assert_eq!(shorten_path("src/main.rs", 60), "src/main.rs");
    assert_eq!(shorten_path("a/very/deep/tree/of/folders/editor/assist.rs", 24), "…/editor/assist.rs");
}

#[test]
fn renamed_paths_never_gain_a_trailing_slash() {
    let (from, to) = (Path::new("/p/old.py"), Path::new("/p/test.py"));
    assert_eq!(moved_path(from, from, to).unwrap(), PathBuf::from("/p/test.py"));
    assert!(!moved_path(from, from, to).unwrap().to_string_lossy().ends_with('/'));
    let (dir, new_dir) = (Path::new("/p/src"), Path::new("/p/lib"));
    assert_eq!(moved_path(Path::new("/p/src/a/b.rs"), dir, new_dir).unwrap(), PathBuf::from("/p/lib/a/b.rs"));
    assert_eq!(moved_path(Path::new("/p/other.rs"), dir, new_dir), None);
}

/// A window on `dir` for the ⌘N tests, with `src/main.rs` open.
fn naming_window<'a>(
    cx: &'a mut gpui::TestAppContext,
    dir: &Path,
) -> (Entity<Workspace>, &'a mut gpui::VisualTestContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let root = dir.to_path_buf();
    let (workspace, cx) = cx.add_window_view(|window, cx| Workspace::new(root, window, cx));
    let main = dir.join("src/main.rs");
    workspace.update_in(cx, |w, window, cx| w.open_file(main, window, cx));
    cx.run_until_parked();
    (workspace, cx)
}

/// ⌘N asks for the name in the new tab; the language follows what's typed; Return names
/// it beside the file being worked on, writing nothing until it's saved.
#[gpui::test]
fn a_new_file_is_named_first_and_written_when_saved(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("name-new-file");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    let (workspace, cx) = naming_window(cx, &dir);
    cx.simulate_keystrokes("secondary-n");
    cx.run_until_parked();
    let editor = workspace.update(cx, |w, _| {
        assert_eq!(w.file_naming.as_ref().map(|n| n.dir.clone()), Some(dir.join("src")), "beside main.rs");
        w.naming_editor().cloned().unwrap()
    });
    cx.simulate_input("helpers.py");
    cx.run_until_parked();
    editor.update(cx, |e, _| assert_eq!(e.language_name(), "Python", "as soon as it's typed"));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let path = dir.join("src/helpers.py");
    workspace.update(cx, |w, cx| {
        assert!(w.file_naming.is_none());
        assert_eq!(w.active_editor(), Some(&editor));
        let e = editor.read(cx);
        assert_eq!(e.path(), Some(path.as_path()));
        assert!(e.unborn && e.language_name() == "Python");
    });
    assert!(!path.exists(), "nothing written yet");
    // The keys are in the file now: typed into it, then saved where it was named.
    cx.simulate_input("x = 1\n");
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x = 1\n");
    editor.update(cx, |e, _| assert!(!e.unborn));
    std::fs::remove_dir_all(&dir).ok();
}

/// Esc takes the new file back: its tab gone, nothing written.
#[gpui::test]
fn esc_takes_a_new_file_back(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("name-new-file-esc");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    let (workspace, cx) = naming_window(cx, &dir);
    let tabs = workspace.update(cx, |w, _| w.tabs.len());
    cx.simulate_keystrokes("secondary-n");
    cx.run_until_parked();
    workspace.update(cx, |w, _| assert_eq!(w.tabs.len(), tabs + 1));
    cx.simulate_input("scratch.rs");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    workspace.update(cx, |w, cx| {
        assert!(w.file_naming.is_none());
        assert_eq!(w.tabs.len(), tabs, "the new tab is gone");
        assert_eq!(w.active_editor().unwrap().read(cx).path(), Some(dir.join("src/main.rs").as_path()));
    });
    assert!(!dir.join("src/scratch.rs").exists());
    std::fs::remove_dir_all(&dir).ok();
}

/// A name already taken there is said, and Return waits for another; a name with folders
/// in it makes them when saved; a file that comes to be there before the save is asked
/// about, not written over.
#[gpui::test]
fn a_new_file_s_name_is_checked_and_its_folders_made(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("name-new-file-check");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join("src/taken.rs"), "// mine\n").unwrap();
    let (workspace, cx) = naming_window(cx, &dir);
    cx.simulate_keystrokes("secondary-n");
    cx.run_until_parked();
    cx.simulate_input("taken.rs");
    cx.run_until_parked();
    workspace.update(cx, |w, _| {
        assert_eq!(
            w.file_naming.as_ref().and_then(|n| n.problem.clone()).as_deref(),
            Some("taken.rs is already there")
        );
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    workspace.update(cx, |w, _| assert!(w.file_naming.is_some(), "still asking"));
    assert_eq!(std::fs::read_to_string(dir.join("src/taken.rs")).unwrap(), "// mine\n");
    // Another name, in folders not there yet.
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("util/date.rs");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.simulate_input("pub fn today() {}\n");
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(dir.join("src/util/date.rs")).unwrap(), "pub fn today() {}\n");
    // Named, then a file of that name made elsewhere before the save: asked, not overwritten.
    cx.simulate_keystrokes("secondary-n");
    cx.run_until_parked();
    cx.simulate_input("late.rs");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    std::fs::write(dir.join("src/util/late.rs"), "// theirs\n").unwrap();
    cx.simulate_input("// ours\n");
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert!(cx.has_pending_prompt(), "asked before writing over it");
    cx.simulate_prompt_answer("Cancel");
    assert_eq!(std::fs::read_to_string(dir.join("src/util/late.rs")).unwrap(), "// theirs\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// Duplicate (a tab's menu, ⌘K): a copy of the text, unsaved edits too, in a new tab, its
/// name asked for ("main copy.rs"); written when saved.
#[gpui::test]
fn a_tab_is_duplicated_and_named(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("duplicate-tab");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    let (workspace, cx) = naming_window(cx, &dir);
    // An edit not saved: the copy has it.
    cx.simulate_input("// draft\n");
    cx.dispatch_action(DuplicateFile);
    cx.run_until_parked();
    let copy = workspace.update(cx, |w, cx| {
        let naming = w.file_naming.as_ref().expect("its name asked for");
        assert_eq!(naming.input.read(cx).text(), "main copy.rs");
        assert_eq!(naming.dir, dir.join("src"));
        naming.editor.clone()
    });
    cx.simulate_input("other");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let path = dir.join("src/other.rs");
    copy.update(cx, |e, _| {
        assert_eq!(e.path(), Some(path.as_path()));
        assert_eq!(e.buffer.to_string(), "// draft\nfn main() {}\n");
        assert!(e.buffer.is_dirty(), "not on disk: closing it asks");
    });
    cx.simulate_keystrokes("secondary-s");
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "// draft\nfn main() {}\n");
    assert_eq!(std::fs::read_to_string(dir.join("src/main.rs")).unwrap(), "fn main() {}\n", "left as saved");
    std::fs::remove_dir_all(&dir).ok();
}

/// ⌘P with a name no file has: "Create …" last; Return opens it named, in its language,
/// written when saved.
#[gpui::test]
fn a_file_is_created_from_the_file_finder(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("create-from-finder");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    let (workspace, cx) = naming_window(cx, &dir);
    cx.simulate_keystrokes("secondary-p");
    cx.run_until_parked();
    cx.simulate_input("src/new_thing.rs");
    cx.run_until_parked();
    workspace.update(cx, |w, cx| {
        let palette = w.palette.as_ref().expect("⌘P open").0.read(cx);
        assert!(palette.offers_to_create(), "Create src/new_thing.rs");
    });
    // (No file is anything like it: the only row.)
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let path = dir.join("src/new_thing.rs");
    workspace.update(cx, |w, cx| {
        let editor = w.active_editor().unwrap().read(cx);
        assert_eq!(editor.path(), Some(path.as_path()));
        assert!(editor.unborn && editor.language_name() == "Rust");
    });
    assert!(!path.exists(), "nothing written yet");
    // A file that's there isn't offered: it's found.
    cx.simulate_keystrokes("secondary-p");
    cx.run_until_parked();
    cx.simulate_input("src/main.rs");
    cx.run_until_parked();
    workspace.update(cx, |w, cx| assert!(!w.palette.as_ref().unwrap().0.read(cx).offers_to_create()));
    std::fs::remove_dir_all(&dir).ok();
}

/// A saved file renamed in its tab: moved on disk (into a new folder too), its tab
/// following; Esc leaves it as it was.
#[gpui::test]
fn a_file_is_renamed_in_its_tab(cx: &mut gpui::TestAppContext) {
    let dir = crate::tools::test_dir("rename-in-tab");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join("src/util.rs"), "pub fn f() {}\n").unwrap();
    let (workspace, cx) = naming_window(cx, &dir);
    let util = dir.join("src/util.rs");
    let editor = workspace.update_in(cx, |w, window, cx| {
        w.open_file(util.clone(), window, cx);
        let editor = w.active_editor().unwrap().clone();
        w.rename_in_tab(&editor, window, cx);
        editor
    });
    cx.run_until_parked();
    workspace.update(cx, |w, cx| {
        let naming = w.file_naming.as_ref().expect("its name asked for");
        assert_eq!(naming.input.read(cx).text(), "util.rs");
    });
    // Esc: nothing changes.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(util.exists());
    editor.update(cx, |e, _| assert_eq!(e.path(), Some(util.as_path())));
    // Typed over (the name before the extension is selected): renamed there.
    workspace.update_in(cx, |w, window, cx| w.rename_in_tab(&editor, window, cx));
    cx.run_until_parked();
    cx.simulate_input("helpers");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let helpers = dir.join("src/helpers.rs");
    assert!(!util.exists() && helpers.exists());
    editor.update(cx, |e, _| assert_eq!(e.path(), Some(helpers.as_path())));
    // With a folder in the name: moved into it, the folder made.
    workspace.update_in(cx, |w, window, cx| w.rename_in_tab(&editor, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("tools/helpers.rs");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let moved = dir.join("src/tools/helpers.rs");
    assert!(!helpers.exists() && moved.exists());
    editor.update(cx, |e, _| assert_eq!(e.path(), Some(moved.as_path())));
    // A name already taken there: said, and nothing moves.
    workspace.update_in(cx, |w, window, cx| w.rename_in_tab(&editor, window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("../main.rs");
    cx.run_until_parked();
    workspace.update(cx, |w, _| assert!(w.file_naming.as_ref().is_some_and(|n| n.problem.is_some())));
    cx.simulate_keystrokes("escape");
    assert!(moved.exists() && dir.join("src/main.rs").exists());
    std::fs::remove_dir_all(&dir).ok();
}
