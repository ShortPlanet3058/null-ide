/// How long ⌘P takes on a big project (NULL_BENCH_DIR): listing its files, then each
/// letter typed. `cargo test --release -- --ignored files_on_a_big_project --nocapture`.
#[test]
#[ignore]
fn files_on_a_big_project() {
    let Some(dir) = std::env::var_os("NULL_BENCH_DIR") else { return };
    let root = std::path::PathBuf::from(dir);
    let started = std::time::Instant::now();
    let files = super::list_files(&root, &[]);
    println!("listed {} files in {:.0} ms", files.len(), started.elapsed().as_secs_f64() * 1000.);
    for query in ["l", "li", "lib", "librs", "parser", "srcmodrs", "tokio"] {
        let started = std::time::Instant::now();
        let found = super::rank_files(&files, query, &Default::default()).len();
        println!("{query:>9}: {found:>6} found in {:.1} ms", started.elapsed().as_secs_f64() * 1000.);
    }
}

#[test]
fn reads_a_place_after_a_file_name() {
    use super::split_place;
    let place = |q: &str| {
        let (name, at) = split_place(q);
        (name, at)
    };
    let found = |name: &str, line: u32, column: u32| (name.to_string(), Some((line, column)));
    assert_eq!(place("conflicts.rs:283"), found("conflicts.rs", 283, 1));
    assert_eq!(place("src/a.rs:12:5"), found("src/a.rs", 12, 5));
    assert_eq!(place("main.rs"), ("main.rs".into(), None));
    assert_eq!(place("main.rs:"), ("main.rs:".into(), None));
    assert_eq!(place(":12"), (":12".into(), None));
    // Pasted from a terminal, as each tool prints it.
    assert_eq!(place("  ./src/a.rs:12  "), found("src/a.rs", 12, 1));
    assert_eq!(place("src/a.c:12:5: error: expected ';'"), found("src/a.c", 12, 5));
    assert_eq!(place("--> src/main.rs:42:9"), found("src/main.rs", 42, 9));
    assert_eq!(place(r#"  File "app/views.py", line 88, in index"#), found("app/views.py", 88, 1));
    assert_eq!(place("Program.cs(14,7): error CS1002"), found("Program.cs", 14, 7));
    assert_eq!(place("    at render (src/App.tsx:31:12)"), found("src/App.tsx", 31, 12));
    assert_eq!(place(r"C:\code\app\main.rs:3"), found(r"C:\code\app\main.rs", 3, 1));
    assert_eq!(place("/home/me/app/main.go:7:2"), found("/home/me/app/main.go", 7, 2));
}

use super::*;

/// The source file comes before what's built from it: `test_cart` finds test_cart.py
/// first, not __pycache__/test_cart.cpython-312.pyc.
#[test]
fn the_shorter_name_wins_a_tie() {
    let root = std::path::PathBuf::from("/p");
    let roots = crate::roots::ProjectRoots::new(root.clone());
    let files: Vec<FileEntry> = ["__pycache__/test_cart.cpython-312.pyc", "test_cart.py", "cart.py"]
        .iter()
        .map(|f| FileEntry::new(root.join(f), &roots))
        .collect();
    let mut found = rank_files(&files, "test_cart", &Default::default());
    found.sort_by_key(|(score, i, _)| sort_key(*score, &files[*i], *i));
    assert_eq!(files[found[0].1].relative, "test_cart.py");
}

/// A path typed with no file dialog: what's in the folder typed so far, listed.
#[test]
fn a_typed_path_lists_what_the_folder_holds() {
    let home = crate::tools::test_dir("typed-path");
    let _ = std::fs::remove_dir_all(&home);
    for d in ["code/app", "code/api", "code/.hidden", "notes"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    std::fs::write(home.join("code/readme.md"), "").unwrap();
    let names = |typed: &str, files: bool| -> Vec<String> {
        path_candidates(typed, &home, files)
            .iter()
            .map(|p| p.strip_prefix(&home).unwrap().display().to_string().replace('\\', "/"))
            .collect()
    };
    assert_eq!(names("", false), ["code", "notes"]);
    assert_eq!(names("~/code/", false), ["code/api", "code/app"]);
    assert_eq!(names("code/ap", false), ["code/api", "code/app"]);
    assert_eq!(names("code/pp", false), ["code/app"], "within a name too");
    assert_eq!(names("code", false), ["code"]);
    assert_eq!(names("code/", true), ["code/api", "code/app", "code/readme.md"]);
    assert_eq!(names("code/.", false), ["code/.hidden"]);
    assert!(names(&home.join("code/").display().to_string(), false).contains(&"code/app".to_string()));
    std::fs::remove_dir_all(&home).ok();
}
use gpui::TestAppContext;

actions!(test, [One, Two]);

fn palette(cx: &mut TestAppContext, kind: PaletteKind) -> Entity<Palette> {
    cx.update(|cx| cx.set_global(Settings::default()));
    let commands = vec![
        Command {
            category: Category::Lines,
            label: "Duplicate Line".into(),
            action: Box::new(One),
            english: None,
            keys: None,
        },
        Command { category: Category::File, label: "Save".into(), action: Box::new(Two), english: None, keys: None },
        Command {
            category: Category::View,
            label: "Wrap Lines".into(),
            action: Box::new(crate::menus::ToggleWordWrap),
            english: None,
            keys: None,
        },
        Command {
            category: Category::View,
            label: "Move Tab to the Right Side".into(),
            action: Box::new(crate::workspace::MoveTabRight),
            english: None,
            keys: None,
        },
        Command {
            category: Category::View,
            label: "Use Paper Theme".into(),
            action: Box::new(crate::workspace::UsePaperTheme),
            english: None,
            keys: None,
        },
        Command {
            category: Category::Go,
            label: "Go to Last Edit".into(),
            action: Box::new(crate::workspace::CheckForUpdates),
            english: None,
            keys: None,
        },
        Command {
            category: Category::Git,
            label: "Push".into(),
            action: Box::new(crate::workspace::WhatsNew),
            english: None,
            keys: None,
        },
    ];
    let options = PaletteOptions {
        kind,
        commands,
        roots: crate::roots::ProjectRoots::new(PathBuf::from("/nonexistent")),
        recent_files: Vec::new(),
        recent_commands: Vec::new(),
        line_count: Some(10),
        terminal_open: false,
        prose_here: false,
        language_here: "Plain Text",
        title: None,
        locations: Vec::new(),
        branches: Vec::new(),
        tasks: Vec::new(),
        projects: Vec::new(),
        for_this_file: None,
    };
    cx.new(|cx| Palette::new(options, cx))
}

fn type_query(cx: &mut TestAppContext, p: &Entity<Palette>, text: &str) {
    let input = p.read_with(cx, |p, _| p.input.clone());
    input.update(cx, |input, cx| input.set_text(text, cx));
}

fn items(cx: &mut TestAppContext, p: &Entity<Palette>) -> Vec<String> {
    p.read_with(cx, |p, _| {
        p.rows
            .iter()
            // (Always last in ⌘K: looked at on its own.)
            .filter(|r| r.item != Item::SearchSettings)
            .map(|r| match r.item {
                Item::Command(i) => p.commands[i].label.to_string(),
                Item::Quick(q) => format!("quick: {}", q.label()),
                Item::Line(n) => format!("line {n}"),
                Item::Branch(i) => p.branches[i].name.clone(),
                Item::NewBranch => format!("new {}", crate::git::branch_name(&p.query)),
                Item::RunTask(i) => p.tasks[i].command.clone(),
                Item::RunTyped => format!("typed {}", p.query),
                _ => "file".into(),
            })
            .collect()
    })
}

#[gpui::test]
fn quick_settings_first_then_commands_when_typing(cx: &mut TestAppContext) {
    let p = palette(cx, PaletteKind::Quick);
    // (AI off by default: its switch isn't listed.)
    assert_eq!(items(cx, &p).len(), Quick::ALL.len() - 1);
    assert!(!items(cx, &p).contains(&"quick: AI".to_string()));
    type_query(cx, &p, "dup");
    assert_eq!(items(cx, &p), ["Duplicate Line"]);
    // Last, whatever's typed: looked for in Settings.
    assert!(p.read_with(cx, |p, _| p.rows.last().is_some_and(|r| r.item == Item::SearchSettings)));
    // A command a quick setting covers isn't listed twice.
    type_query(cx, &p, "wrap");
    assert_eq!(items(cx, &p), ["quick: Wrap lines"]);
    type_query(cx, &p, "spacing");
    assert_eq!(items(cx, &p), ["quick: Line spacing"]);
    // The category with a space: "lines dup". One word strewn across both: nothing
    // ("split": the s of Lines, then Duplicate's p l i t).
    type_query(cx, &p, "lines dup");
    assert_eq!(items(cx, &p), ["Duplicate Line"]);
    type_query(cx, &p, "lines");
    assert!(items(cx, &p).contains(&"Duplicate Line".to_string()), "a category's name: what's in it");
    // A theme by its name: that theme, not the row that steps through them.
    type_query(cx, &p, "paper");
    assert_eq!(items(cx, &p), ["Use Paper Theme"]);
    type_query(cx, &p, "theme");
    assert_eq!(items(cx, &p), ["quick: Theme"]);
    // What a command is also called: splitting is moving a tab to a side.
    type_query(cx, &p, "split");
    assert_eq!(items(cx, &p), ["Move Tab to the Right Side"]);
    // A category's name: its commands before a name with the letters strewn across it.
    type_query(cx, &p, "git");
    assert_eq!(items(cx, &p)[0], "Push");
}

#[gpui::test]
fn colon_and_a_number_in_files_goes_to_a_line(cx: &mut TestAppContext) {
    let p = palette(cx, PaletteKind::Files);
    type_query(cx, &p, ":42");
    assert_eq!(items(cx, &p), ["line 42"]);
}

#[gpui::test]
fn a_list_of_places_filters_by_text_and_file(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Settings::default()));
    let place = |file: &str, text: &str| Location {
        path: PathBuf::from(format!("/p/{file}")),
        position: lsp_types::Position::new(3, 0),
        text: text.into(),
        kind: LocationKind::Reference,
    };
    let options = PaletteOptions {
        kind: PaletteKind::Locations,
        commands: Vec::new(),
        roots: crate::roots::ProjectRoots::new(PathBuf::from("/p")),
        recent_files: Vec::new(),
        recent_commands: Vec::new(),
        line_count: None,
        terminal_open: false,
        prose_here: false,
        language_here: "Plain Text",
        title: Some("2 uses of total".into()),
        locations: vec![place("a.rs", "let total = 1;"), place("b.rs", "print(total)")],
        branches: Vec::new(),
        tasks: Vec::new(),
        projects: Vec::new(),
        for_this_file: None,
    };
    let p = cx.new(|cx| Palette::new(options, cx));
    assert_eq!(p.read_with(cx, |p, _| p.rows.len()), 2);
    type_query(cx, &p, "b.rs");
    assert_eq!(p.read_with(cx, |p, _| p.rows.len()), 1);
}

#[gpui::test]
fn branches_filter_and_offer_a_new_one(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Settings::default()));
    let branch = |name: &str, current: bool, remote: bool| crate::git::Branch {
        name: name.into(),
        current,
        remote,
        when: "2 days ago".into(),
    };
    let options = PaletteOptions {
        kind: PaletteKind::Branch,
        commands: Vec::new(),
        roots: crate::roots::ProjectRoots::new(PathBuf::from("/p")),
        recent_files: Vec::new(),
        recent_commands: Vec::new(),
        line_count: None,
        terminal_open: false,
        prose_here: false,
        language_here: "Plain Text",
        title: None,
        locations: Vec::new(),
        branches: vec![
            branch("main", true, false),
            branch("feature/parser", false, false),
            branch("origin/fix-ci", false, true),
        ],
        tasks: Vec::new(),
        projects: Vec::new(),
        for_this_file: None,
    };
    let p = cx.new(|cx| Palette::new(options, cx));
    assert_eq!(items(cx, &p), ["main", "feature/parser", "origin/fix-ci"]);
    // ↵ switches: the selection starts past the current branch.
    assert_eq!(p.read_with(cx, |p, _| p.selected), 1);
    type_query(cx, &p, "pars");
    assert_eq!(items(cx, &p), ["feature/parser", "new pars"]);
    // An existing name isn't offered as new, even one only on a remote.
    type_query(cx, &p, "main");
    assert_eq!(items(cx, &p), ["main"]);
    type_query(cx, &p, "fix ci");
    assert_eq!(items(cx, &p), ["origin/fix-ci"]);
}

#[gpui::test]
fn tasks_filter_and_anything_typed_runs(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_global(Settings::default()));
    let task =
        |command: &str| crate::tasks::ProjectTask { label: command.into(), command: command.into(), source: "Cargo" };
    let options = PaletteOptions {
        kind: PaletteKind::Run,
        commands: Vec::new(),
        roots: crate::roots::ProjectRoots::new(PathBuf::from("/p")),
        recent_files: Vec::new(),
        recent_commands: Vec::new(),
        line_count: None,
        terminal_open: false,
        prose_here: false,
        language_here: "Plain Text",
        title: None,
        locations: Vec::new(),
        branches: Vec::new(),
        tasks: vec![task("cargo run"), task("cargo test"), task("cargo build")],
        projects: Vec::new(),
        for_this_file: None,
    };
    let p = cx.new(|cx| Palette::new(options, cx));
    assert_eq!(items(cx, &p), ["cargo run", "cargo test", "cargo build"]);
    type_query(cx, &p, "test");
    assert_eq!(items(cx, &p), ["cargo test", "typed test"]);
    // A task's exact command isn't offered twice.
    type_query(cx, &p, "cargo test");
    assert_eq!(items(cx, &p), ["cargo test"]);
}

#[test]
fn themes_cycle_both_ways() {
    assert_eq!(next_theme(ThemeName::Null, 1), ThemeName::Ash);
    assert_eq!(next_theme(ThemeName::Null, -1), ThemeName::Dune);
}
