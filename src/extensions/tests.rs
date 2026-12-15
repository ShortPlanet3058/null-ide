use super::*;

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

const ZIG: &str = r#"{
    // Comments allowed, as in settings.
    "id": "zig",
    "name": "Zig",
    "version": "0.1.0",
    "description": "Zig's colours and its language server",
    "themes": { "Zig Night": "themes/night.json" },
    "snippets": ["snippets/zig.code-snippets"],
    "languages": [{
        "name": "Zig",
        "extensions": ["zig", "zon"],
        "line_comment": ["//"],
        "keywords": ["const", "var", "fn", "pub", "return"]
    }],
    "servers": [{
        "name": "zls",
        "label": "Zig",
        "extensions": ["zig"],
        "program": "zls",
        "install": { "yours": "brew install zls" }
    }],
    "keys": { "cmd-k z": "toggle focus mode" },
    "panels": []
}"#;

#[test]
fn an_extension_is_read_with_what_it_brings() {
    let dir = crate::tools::test_dir("extension-read");
    let _ = std::fs::remove_dir_all(&dir);
    write(
        &dir,
        &[
            ("extension.json", ZIG),
            ("themes/night.json", r##"{ "based_on": "null", "colors": { "caret": "#f7a41d" } }"##),
            ("snippets/zig.code-snippets", r#"{ "Main": { "prefix": "main", "body": "pub fn main() void {}" } }"#),
        ],
    );
    let extension = read(&dir).unwrap();
    assert_eq!((extension.id.as_str(), extension.version.as_str()), ("zig", "0.1.0"));
    assert_eq!(extension.themes[0].0, "Zig Night");
    assert_eq!(extension.languages[0].name, "Zig");
    assert_eq!(extension.servers[0].program, "zls");
    assert_eq!(extension.language_ids, [&("zig".to_string(), "zig".to_string())]);
    assert_eq!(extension.brings(), "a theme, a language, a language server, a snippet file, shortcuts");
    assert_eq!(extension.problems, ["\"panels\" isn't something an extension can bring"]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn what_an_extension_names_stays_in_its_folder() {
    let dir = crate::tools::test_dir("extension-outside");
    let _ = std::fs::remove_dir_all(&dir);
    write(
        &dir,
        &[(
            "extension.json",
            r#"{ "id": "bad", "name": "Bad", "version": "1", "themes": { "Out": "../../settings.json" },
                 "servers": [{ "name": "../x", "extensions": ["x"], "program": "x", "install": { "yours": "" } }] }"#,
        )],
    );
    let extension = read(&dir).unwrap();
    assert!(extension.themes.is_empty() && extension.servers.is_empty());
    assert_eq!(extension.problems.len(), 2, "{:?}", extension.problems);
    assert!(!valid_id("../zig") && !valid_id("Zig") && valid_id("acme.zig-2"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_download_needs_its_checksum() {
    let spec = |sha: &str| -> ServerSpec {
        serde_json::from_value(serde_json::json!({
            "name": "zls", "extensions": ["zig"], "program": "zls",
            "install": { "download": { "version": "0.13.0", "program": "zls", "assets": [
                { "target": "mac-arm", "url": "https://example.com/zls.tar.gz", "sha256": sha, "packed": "tar.gz" }
            ] } }
        }))
        .unwrap()
    };
    assert!(server(spec("abc")).is_err());
    let (server, _) = server(spec(&"a".repeat(64))).unwrap();
    assert!(matches!(server.install, crate::lsp::servers::Install::Download(d) if d.assets.len() == 1));
}

#[test]
fn installed_from_a_folder_or_an_unpacked_archive() {
    let source = crate::tools::test_dir("extension-source");
    let _ = std::fs::remove_dir_all(&source);
    write(
        &source,
        &[
            ("zig-main/extension.json", ZIG),
            ("zig-main/themes/night.json", "{}"),
            ("zig-main/snippets/zig.code-snippets", "{}"),
        ],
    );
    let id = install_folder(&source).unwrap();
    assert_eq!(id, "zig");
    let dir = folder().unwrap().join("zig");
    assert!(dir.join("extension.json").is_file() && dir.join("themes/night.json").is_file());
    reload(&[]);
    assert!(installed().iter().any(|e| e.id == "zig" && e.enabled));
    // What it brings, where Null looks for each.
    assert!(crate::theme::own::names().contains(&"Zig Night".to_string()));
    assert!(crate::theme::own::load("Zig Night").is_ok());
    assert_eq!(crate::basic_syntax::for_path(Path::new("a.zon")).map(|b| b.name), Some("Zig"));
    assert_eq!(crate::lsp::servers::for_path(Path::new("a.zig")).map(|s| s.program), Some("zls"));
    assert_eq!(crate::lsp::servers::language_id(Path::new("a.zig")), "zig");
    assert_eq!(keys().get("cmd-k z"), Some(&Some("toggle focus mode".to_string())));
    reload(&["zig".to_string()]);
    assert!(installed().iter().any(|e| e.id == "zig" && !e.enabled));
    assert!(!enabled().iter().any(|e| e.id == "zig"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::remove_dir_all(&source).ok();
}

/// Null's Zig extension (extensions/zig), the guide's example of data only, reads whole.
#[test]
fn the_example_in_the_docs_is_one() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions/zig");
    let extension = read(&dir).unwrap();
    assert!(extension.problems.is_empty(), "{:?}", extension.problems);
    assert_eq!(extension.brings(), "a theme, a language, a language server, a snippet file");
    let snippets = crate::snippets::parse(&std::fs::read_to_string(&extension.snippets[0]).unwrap());
    assert_eq!(snippets.len(), 2);
}

/// Null's Encode extension (extensions/encode), the example with code: its commands run, sandboxed.
#[test]
fn the_example_with_code_runs() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions/encode");
    let extension = read(&dir).unwrap();
    assert!(extension.problems.is_empty(), "{:?}", extension.problems);
    assert_eq!(extension.brings(), "4 commands");
    let code = extension.code.as_ref().unwrap();
    let run = |command: &str, text: &str| {
        let request = crate::extensions::code::Request {
            command,
            text,
            selection: true,
            file: Some("a.txt"),
            language: "Plain Text",
        };
        code.run(&request).unwrap()
    };
    assert_eq!(run("base64-encode", "héllo").text.as_deref(), Some("aMOpbGxv"));
    assert_eq!(run("base64-decode", "aMOpbGxv").text.as_deref(), Some("héllo"));
    assert_eq!(run("url-encode", "a b&c").text.as_deref(), Some("a%20b%26c"));
    assert!(run("base64-decode", "not base64!").error.is_some());
}

/// Null's French pack reads whole, and every word in it is one Null still writes (a
/// sentence reworded in the code leaves its old translation unused: said here).
#[test]
fn the_french_pack_matches_the_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let extension = read(&root.join("extensions/french")).unwrap();
    assert!(extension.problems.is_empty(), "{:?}", extension.problems);
    assert_eq!(extension.brings(), "an interface language");
    let (code, _, file) = &extension.translations[0];
    assert_eq!(code, "fr");
    let (table, _) = crate::i18n::read(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert!(table.len() > 500, "{} words", table.len());
    fn sources(dir: &Path, into: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, into);
            } else if path.extension().is_some_and(|e| e == "rs") {
                into.push_str(&std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut code = String::new();
    sources(&root.join("src"), &mut code);
    let mut gone: Vec<&String> =
        table.keys().filter(|english| !code.contains(&format!("\"{}\"", english.replace('\t', "\\t")))).collect();
    gone.sort();
    assert!(gone.is_empty(), "no longer in the code: {gone:#?}");
    // A template's parts, all there in the translation, as written.
    let parts = |text: &str| {
        let mut found: Vec<String> =
            regex::Regex::new(r"\{[a-z_0-9]*\}").unwrap().find_iter(text).map(|m| m.as_str().to_string()).collect();
        found.sort();
        found
    };
    let mut wrong: Vec<(&String, &gpui::SharedString)> =
        table.iter().filter(|(english, french)| parts(english) != parts(french)).collect();
    wrong.sort();
    assert!(wrong.is_empty(), "parts missing or added: {wrong:#?}");
}

/// The guide's extension (docs/extension-guide.md, docs/extensions/my-first): its theme
/// reads, and its command makes a list and takes it back.
#[test]
fn the_guide_s_extension_works() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/extensions/my-first");
    let extension = read(&dir).unwrap();
    assert!(extension.problems.is_empty(), "{:?}", extension.problems);
    assert_eq!(extension.brings(), "a theme, a command");
    assert!(extension.commands[0].for_file("notes.md") && !extension.commands[0].for_file("main.rs"));
    let run = |text: &str| {
        let request = crate::extensions::code::Request {
            command: "bullets",
            text,
            selection: true,
            file: Some("notes.md"),
            language: "Markdown",
        };
        extension.code.as_ref().unwrap().run(&request).unwrap().text.unwrap()
    };
    assert_eq!(run("milk\neggs\n"), "- milk\n- eggs\n");
    assert_eq!(run("- milk\n- eggs\n"), "milk\neggs\n");
    // The guide shows the same code as the example's.
    let guide = std::fs::read_to_string(dir.join("../../extension-guide.md")).unwrap();
    let code = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap();
    assert!(guide.contains(code.trim()), "docs/extension-guide.md shows other code than my-first/src/lib.rs");
}

#[test]
fn commands_without_code_and_code_outside_are_said() {
    let dir = std::env::temp_dir().join(format!("null-ext-code-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |manifest: &str| {
        std::fs::write(dir.join("extension.json"), manifest).unwrap();
        read(&dir).unwrap()
    };
    let base = r#""id": "x", "name": "X", "version": "1""#;
    let e = write(&format!(r#"{{ {base}, "commands": [{{ "id": "go", "title": "Go" }}] }}"#));
    assert!(e.commands.is_empty() && e.problems[0].contains("no code"), "{:?}", e.problems);
    let e = write(&format!(r#"{{ {base}, "code": "../x.wasm", "commands": [{{ "id": "go", "title": "Go" }}] }}"#));
    assert!(e.commands.is_empty() && e.problems[0].contains("outside"), "{:?}", e.problems);
    std::fs::write(dir.join("bad.wasm"), b"\0asm nonsense").unwrap();
    let e = write(&format!(r#"{{ {base}, "code": "bad.wasm", "commands": [{{ "id": "go", "title": "Go" }}] }}"#));
    assert!(e.commands.is_empty() && e.problems[0].contains("isn't WebAssembly"), "{:?}", e.problems);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_command_knows_its_files() {
    let command = Command { id: "a".into(), title: "A".into(), takes: Takes::Selection, files: vec!["md".into()] };
    assert!(command.for_file("notes.MD"));
    assert!(!command.for_file("main.rs"));
    assert!(!command.for_file("Makefile"));
    assert!(Command { files: vec![], ..command }.for_file("Makefile"));
}

/// The catalog the site publishes (site/extensions/index.json) reads whole: every entry
/// Null's own, from null-ide.com, with its checksum. (A 0.3.0 found it empty: the file
/// was a bare list, read as `{ "extensions": … }`.)
#[test]
fn the_published_catalog_reads() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("site/extensions/index.json");
    let listed = read_catalog(&std::fs::read(path).unwrap()).unwrap();
    let ids: Vec<&str> = listed.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids, ["french", "zig", "encode"]);
    for entry in &listed {
        assert!(entry.download.starts_with("https://null-ide.com/extensions/"), "{}", entry.download);
        assert_eq!(entry.sha256.len(), 64, "{}", entry.id);
    }
    // Either shape reads.
    assert_eq!(
        read_catalog(br#"[{"id":"a","name":"A","version":"1","download":"https://x/a.zip","sha256":"0"}]"#)
            .unwrap()
            .len(),
        1
    );
    assert!(read_catalog(b"{}").unwrap().is_empty());
}

#[test]
fn github_addresses_are_known() {
    assert_eq!(github_repository("https://github.com/acme/null-zig"), Some(("acme".into(), "null-zig".into())));
    assert_eq!(github_repository("https://github.com/acme/null-zig.git"), Some(("acme".into(), "null-zig".into())));
    assert_eq!(github_repository("https://github.com/acme/null-zig/releases"), None);
}

/// "needs": an extension made for a newer Null isn't read (so not installed, nor used);
/// one for this Null or an older one is.
#[test]
fn an_extension_says_which_null_it_needs() {
    let dir = crate::tools::test_dir("ext-needs");
    let _ = std::fs::remove_dir_all(&dir);
    let manifest = |needs: &str| format!(r#"{{ "id": "x", "name": "X", "version": "1.0.0", "needs": "{needs}" }}"#);
    write(&dir, &[("extension.json", &manifest("99.0"))]);
    let refused = read(&dir).err().expect("made for a newer Null");
    assert!(refused.contains("99.0") && refused.contains(crate::updates::current()), "{refused}");
    write(&dir, &[("extension.json", &manifest("0.3"))]);
    let extension = read(&dir).unwrap();
    assert!(extension.problems.is_empty(), "{:?}", extension.problems);
    std::fs::remove_dir_all(&dir).ok();
}

/// Read again (a reload, one turned off and on), an extension's languages and servers are
/// the ones made the first time: reading doesn't keep taking memory.
#[test]
fn reading_again_makes_nothing_new() {
    let zig = Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions/zig");
    let (first, again) = (read(&zig).unwrap(), read(&zig).unwrap());
    assert!(!first.languages.is_empty() && !first.servers.is_empty());
    assert!(first.languages.iter().zip(&again.languages).all(|(a, b)| std::ptr::eq(*a, *b)));
    assert!(first.servers.iter().zip(&again.servers).all(|(a, b)| std::ptr::eq(*a, *b)));
    assert!(first.language_ids.iter().zip(&again.language_ids).all(|(a, b)| std::ptr::eq(*a, *b)));
}
