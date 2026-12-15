use super::*;
use gpui::TestAppContext;

/// A box clicked in the preview ticks its line; with the text reading differently from
/// what was drawn, nothing changes.
#[gpui::test]
fn ticking_a_task_in_the_preview(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let text = "# Shop\n\n- [ ] milk\n- [ ] eggs\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("todo.md")), cx));
    e.update(cx, |e, cx| {
        e.tick_task(1, 2, cx);
        assert_eq!(e.buffer.to_string(), "# Shop\n\n- [ ] milk\n- [x] eggs\n");
        e.tick_task(1, 2, cx);
        assert_eq!(e.buffer.to_string(), text);
        e.tick_task(0, 3, cx);
        assert_eq!(e.buffer.to_string(), text);
    });
    // A real click on the second box, in the preview.
    e.update_in(cx, |e, window, cx| {
        window.focus(&e.focus_handle);
        e.toggle_markdown_preview(&ToggleMarkdownPreview, window, cx);
    });
    cx.run_until_parked();
    let bounds = cx.debug_bounds("task 1").expect("the second box is drawn");
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    e.update(cx, |e, _| assert_eq!(e.buffer.to_string(), "# Shop\n\n- [ ] milk\n- [x] eggs\n"));
}

/// The preview's links by keys: Tab lights each in turn (round again after the last),
/// Shift+Tab goes back, and the text isn't touched.
#[gpui::test]
fn the_preview_s_links_by_keys(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let text = "See [the end](#end) or [the site](https://example.com).\n\n# End\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("a.md")), cx));
    e.update_in(cx, |e, window, cx| {
        window.focus(&e.focus_handle);
        e.toggle_markdown_preview(&ToggleMarkdownPreview, window, cx);
    });
    cx.run_until_parked();
    let lit = |cx: &mut gpui::VisualTestContext| e.read_with(cx, |e, _| e.views.preview_link);
    assert_eq!(e.read_with(cx, |e, _| e.views.preview_links.len()), 2);
    cx.simulate_keystrokes("tab");
    assert_eq!(lit(cx), Some(0));
    cx.simulate_keystrokes("tab tab");
    assert_eq!(lit(cx), Some(0));
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(lit(cx), Some(1));
    // Return on a heading's link stays in the preview, the text as it was.
    cx.simulate_keystrokes("shift-tab enter");
    e.read_with(cx, |e, _| {
        assert!(e.reading);
        assert_eq!(e.buffer.to_string(), text);
    });
}

/// ⇧⌘X ticks the caret's task, makes selected lines tasks (all one way), and ⌘-click on
/// a box in the text ticks it.
#[gpui::test]
fn ticking_tasks_in_the_text(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let text = "# Shop\n\n- [ ] milk\n- eggs\nTea\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("todo.md")), cx));
    e.update_in(cx, |e, window, _| {
        window.focus(&e.focus_handle);
        e.selection = Selection::caret(e.buffer.offset(2, 8));
    });
    cx.simulate_keystrokes("secondary-shift-x");
    let now = |cx: &mut gpui::VisualTestContext| e.read_with(cx, |e, _| e.buffer.to_string());
    assert_eq!(now(cx), "# Shop\n\n- [x] milk\n- eggs\nTea\n");
    e.update(cx, |e, _| assert_eq!(e.caret_point(), (2, 8), "the caret stays by its text"));
    // The three lines: the first was ticked, so it unticks and the others become tasks.
    e.update(cx, |e, _| e.selection = Selection { anchor: e.buffer.offset(2, 0), head: e.buffer.offset(5, 0) });
    cx.simulate_keystrokes("secondary-shift-x");
    assert_eq!(now(cx), "# Shop\n\n- [ ] milk\n- [ ] eggs\n- [ ] Tea\n");
    // ⌘-click on the second box.
    cx.run_until_parked();
    let at = e.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let r = layout.rows.iter().find(|r| r.row.line == 3).unwrap();
        let x = layout.text_origin.x + r.x + r.shaped.x_for_index(r.shown_byte(3)) + gpui::px(2.);
        gpui::point(x, layout.text_origin.y + layout.line_height * 3.5)
    });
    cx.simulate_click(at, gpui::Modifiers::secondary_key());
    assert_eq!(now(cx), "# Shop\n\n- [ ] milk\n- [x] eggs\n- [ ] Tea\n");
}

/// Insert Footnote: the next number's mark at the caret, its note at the end (with the
/// notes there), the caret there; one undo takes both back.
#[gpui::test]
fn footnotes_are_marked_here_and_written_at_the_end(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let text = "# Essay\n\nA claim. Another.\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("a.md")), cx));
    e.update_in(cx, |e, window, cx| {
        e.selection = Selection::caret(e.buffer.offset(2, 8));
        e.insert_footnote(&InsertFootnote, window, cx);
        assert_eq!(e.buffer.to_string(), "# Essay\n\nA claim.[^1] Another.\n\n[^1]: \n");
        assert_eq!(e.caret_point(), (4, 6), "ready to write the note");
        e.replace_text_in_range(None, "Source.", window, cx);
        e.selection = Selection::caret(e.buffer.offset(2, 21));
        e.insert_footnote(&InsertFootnote, window, cx);
        assert_eq!(
            e.buffer.to_string(),
            "# Essay\n\nA claim.[^1] Another.[^2]\n\n[^1]: Source.\n[^2]: \n",
            "the next number, with the notes"
        );
        e.step_history(true, cx);
        assert_eq!(e.buffer.to_string(), "# Essay\n\nA claim.[^1] Another.\n\n[^1]: Source.\n");
    });
    assert_eq!(crate::markdown::view::next_footnote("x[^note] y[^7] z[^2]"), 8);
    // At the very end of the text (where a footnote often goes), with or without a last
    // line break.
    for (text, expected) in
        [("Hello world\n", "Hello world[^1]\n\n[^1]: \n"), ("Hello world", "Hello world[^1]\n\n[^1]: ")]
    {
        let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("b.md")), cx));
        e.update_in(cx, |e, window, cx| {
            e.selection = Selection::caret(e.buffer.offset(0, 11));
            e.insert_footnote(&InsertFootnote, window, cx);
            assert_eq!(e.buffer.to_string(), expected);
            assert_eq!(e.caret_point(), (2, 6));
        });
    }
}

/// ⌥⇧F in Markdown (no server for it) lines the tables up, as one undo step.
#[gpui::test]
fn format_lines_markdown_tables_up(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let text = "|a|bb|\n|-|-|\n|ccc|d|\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("t.md")), cx));
    e.update_in(cx, |e, window, _| window.focus(&e.focus_handle));
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "alt-cmd-l" } else { "alt-shift-f" });
    e.update(cx, |e, _| assert_eq!(e.buffer.to_string(), "| a   | bb  |\n| --- | --- |\n| ccc | d   |\n"));
    cx.simulate_keystrokes("secondary-z");
    e.update(cx, |e, _| assert_eq!(e.buffer.to_string(), text));
}

/// ⇥ in a Markdown table goes cell to cell, lining it up, and makes a row at the end;
/// ⇧⇥ goes back.
#[gpui::test]
fn tab_moves_through_a_markdown_table(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let text = "|Item|Qty|\n|-|-|\n|milk|2|\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("t.md")), cx));
    e.update_in(cx, |e, window, _| {
        window.focus(&e.focus_handle);
        e.selection = Selection::caret(2);
    });
    let caret = |cx: &mut gpui::VisualTestContext| e.read_with(cx, |e, _| e.caret_point());
    cx.simulate_keystrokes("tab");
    e.update(cx, |e, _| assert_eq!(e.buffer.to_string(), "| Item | Qty |\n| ---- | --- |\n| milk | 2   |\n"));
    assert_eq!(caret(cx), (0, 9));
    cx.simulate_keystrokes("tab tab tab");
    assert_eq!(caret(cx), (3, 2));
    cx.simulate_input("eggs");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(caret(cx), (2, 9));
    e.update(cx, |e, _| assert_eq!(e.buffer.line_text(3), "| eggs |     |"));
}

/// ⌥⌘/ wraps the selection in /* */ and back; over lines, the lines; Python has none.
#[gpui::test]
fn block_comments_wrap_and_unwrap(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let text = "let a = b + c;\nlet d = 1;\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("x.rs")), cx));
    e.update_in(cx, |e, window, _| {
        window.focus(&e.focus_handle);
        e.selection = Selection { anchor: 8, head: 13 };
    });
    cx.simulate_keystrokes("alt-secondary-/");
    e.update(cx, |e, _| {
        assert_eq!(e.buffer.line_text(0), "let a = /* b + c */;");
        assert_eq!(e.buffer.slice(e.selection.range()), "/* b + c */");
    });
    cx.simulate_keystrokes("alt-secondary-/");
    e.update(cx, |e, _| assert_eq!(e.buffer.to_string(), text));
    // Two whole lines.
    e.update(cx, |e, _| e.selection = Selection { anchor: 0, head: 24 });
    cx.simulate_keystrokes("alt-secondary-/");
    e.update(cx, |e, _| assert_eq!(e.buffer.to_string(), "/* let a = b + c;\nlet d = 1; */\n"));
    // ⌘/ still uses line comments.
    cx.simulate_keystrokes("secondary-z secondary-/");
    e.update(cx, |e, _| assert!(e.buffer.to_string().starts_with("// let a")));
}

#[test]
fn bytes_are_shown_sixteen_to_a_row() {
    let bytes: Vec<u8> = (0..20).map(|i| if i == 1 { b'A' } else { i }).collect();
    let (offset, hex, chars) = hex_row(&bytes, 0, 8);
    assert_eq!(offset, "00000000");
    assert_eq!(hex.trim_end(), "00 41 02 03 04 05 06 07  08 09 0a 0b 0c 0d 0e 0f");
    assert_eq!(chars, ".A..............");
    let (offset, hex, chars) = hex_row(&bytes, 1, 8);
    assert_eq!((offset.as_str(), hex.trim_end(), chars.as_str()), ("00000010", "10 11 12 13", "...."));
    assert_eq!(hex.len(), hex_row(&bytes, 0, 8).1.len(), "as wide as a full row");
}

#[test]
fn words_are_counted_as_people_count_them() {
    assert_eq!(words_in("# A title\n\n- one two | three\n"), 5);
    assert_eq!(words_in("l'été, c'est ça."), 3);
    assert_eq!(words_in("   "), 0);
    // Across the rope's pieces, a word cut in two is one.
    let (n, carried) = count_words("hel", 0, false);
    assert_eq!(count_words("lo world", n, carried), (1, true));
}

/// In a big file (searched again once typing pauses), Replace pressed quickly replaces
/// matches as they are now, never text that was one before the last replace.
#[gpui::test]
fn replacing_quickly_in_a_big_file_replaces_only_matches(cx: &mut TestAppContext) {
    replacing_quickly(cx)
}

/// A big file opens at once, plain: its syntax is made in the background, then it's
/// coloured (an edit made meanwhile caught up with).
#[gpui::test]
fn a_big_file_is_coloured_in_the_background(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let item =
        "pub fn item(x: u32) -> u32 {\n    let y = x.wrapping_mul(7);\n    if y % 3 == 0 { y + 1 } else { y }\n}\n\n";
    let text = item.repeat((6 << 20) / item.len());
    // (Looked at as it's made: the test's executor may finish the parse right after.)
    let (e, cx) = cx.add_window_view(|_, cx| {
        let mut e = Editor::new(Buffer::from_text(&text), Some(PathBuf::from("big.rs")), cx);
        assert!(e.colouring.highlighter.as_ref().is_some_and(|h| h.parsing), "too big to make while opening");
        e.highlight_bytes(0..200);
        assert!(e.spans.is_empty(), "plain meanwhile");
        e.type_text_for_test(0, "// note\n", cx);
        e
    });
    // (As its first drawing does.)
    e.update(cx, |e, cx| e.parse_if_wanted(cx));
    for _ in 0..600 {
        cx.run_until_parked();
        if e.read_with(cx, |e, _| e.colouring.highlighter.as_ref().is_some_and(|h| !h.parsing)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.update(cx, |e, _| {
        e.highlight_bytes(0..200);
        assert!(!e.spans.is_empty(), "coloured once the tree came");
        // The comment typed meanwhile is one.
        let (comment, _) = e.spans.iter().find(|(range, _)| range.start == 0).expect("the first line coloured");
        assert!(comment.end >= "// note".len());
    });
}

/// A big HTML file: what's drawn every frame (the tag pair at the caret) waits for its
/// tree rather than parsing it all there.
#[gpui::test]
fn a_big_page_is_not_parsed_while_drawn(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let item = "<div class=\"row\"><p>Hello <b>there</b></p></div>\n";
    let text = item.repeat((2 << 20) / item.len());
    cx.add_window_view(|_, cx| {
        let mut e = Editor::new(Buffer::from_text(&text), Some(PathBuf::from("big.html")), cx);
        e.selection = Selection::caret(3);
        assert!(e.tag_pair_at_caret().is_none(), "none until the tree comes");
        assert!(e.colouring.highlighter.as_ref().is_some_and(|h| h.tree().is_none()), "not parsed here");
        e
    });
}

/// A big file opened: its longest line and its conflicts are found in the background
/// (none shown meanwhile), then known, and kept up to date as it's edited.
#[gpui::test]
fn a_big_file_measured_in_the_background(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let dir = crate::tools::test_dir("big-file-measured");
    std::fs::create_dir_all(&dir).unwrap();
    let line = "2026-10-11 INFO request served\n";
    let wide = "x".repeat(5000);
    let text =
        format!("{}{wide}\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> side\n", line.repeat((5 << 20) / line.len()));
    let path = dir.join("big.log");
    std::fs::write(&path, &text).unwrap();
    let (e, cx) = cx.add_window_view(|_, cx| {
        let e = Editor::open(path.clone(), None, cx);
        assert_eq!(e.longest_line(), 0, "the rows on screen meanwhile");
        assert!(e.conflicts_shown().is_empty(), "none shown meanwhile");
        e
    });
    for _ in 0..600 {
        cx.run_until_parked();
        if e.read_with(cx, |e, _| e.colouring.measuring_longest.is_none() && e.finding_conflicts.is_none()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    e.update(cx, |e, cx| {
        assert_eq!(e.longest_line(), 5000, "the wide line");
        assert_eq!(e.conflicts().len(), 1);
        // A wider line typed at the top: measured from what changed.
        e.type_text_for_test(0, &"y".repeat(6000), cx);
        assert!(e.longest_line() >= 6000);
    });
    std::fs::remove_dir_all(&dir).ok();
}

fn replacing_quickly(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let filler = "y".repeat(80) + "\n";
    let text = format!("foo a foo b foo\n{}", filler.repeat((1 << 20) / filler.len() + 1));
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(&text), Some(PathBuf::from("x.txt")), cx));
    e.update(cx, |e, cx| {
        e.selection = Selection::caret(0);
        e.set_search(SearchQuery { text: "foo".into(), ..SearchQuery::default() }, cx);
        for _ in 0..3 {
            e.replace_next_match("x", cx);
        }
        assert!(e.buffer.to_string().starts_with("x a x b x\n"), "{:?}", e.buffer.slice(0..20));
    });
}

/// ⌘E: the word at the caret is searched for; ⌘G goes to its next use.
#[cfg(target_os = "macos")]
#[gpui::test]
fn the_selection_becomes_the_search(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let text = "let total = price * qty;\nprint(total);\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("x.py")), cx));
    e.update_in(cx, |e, window, _| {
        window.focus(&e.focus_handle);
        e.selection = Selection::caret(6);
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-e cmd-g" } else { "ctrl-f3 f3" });
    e.update(cx, |e, _| {
        assert_eq!(e.buffer.slice(e.selection.range()), "total");
        assert_eq!(e.selection.range(), 31..36);
    });
}

/// A search made in one file is what ⌘G looks for in another.
#[cfg(target_os = "macos")]
#[gpui::test]
fn searches_carry_from_file_to_file(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let open = |cx: &mut TestAppContext, name: &str, text: &str| {
        let (name, text) = (PathBuf::from(name), text.to_string());
        let (e, vcx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(&text), Some(name), cx));
        e.update_in(vcx, |e, window, _| window.focus(&e.focus_handle));
        (e, vcx.window_handle())
    };
    let (first, first_window) = open(cx, "a.py", "total = 1\n");
    let (second, second_window) = open(cx, "b.py", "x = 2\nprint(total)\n");
    let mut first_cx = gpui::VisualTestContext::from_window(first_window, cx);
    first.update(&mut first_cx, |e, _| e.selection = Selection::caret(2));
    first_cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-e" } else { "ctrl-f3" });
    let mut second_cx = gpui::VisualTestContext::from_window(second_window, cx);
    second_cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-g" } else { "f3" });
    second.update(&mut second_cx, |e, _| assert_eq!(e.buffer.slice(e.selection.range()), "total"));
}

/// A click on a changed line's mark in the gutter opens the review of the file's
/// changes, at that one; Esc takes it back.
#[gpui::test]
fn clicking_a_change_mark_opens_it(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let base = "one\ntwo\nthree\nfour\n";
    let text = "one\ntwo\nTHREE\nfour\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("x.txt")), cx));
    e.update_in(cx, |e, window, cx| {
        window.focus(&e.focus_handle);
        e.git_marks.base = Some(base.into());
        e.refresh_git_hunks(std::time::Duration::ZERO, cx);
    });
    cx.run_until_parked();
    let mark = e.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        gpui::point(layout.text_bounds.left() - px(6.), layout.text_origin.y + layout.line_height * 2.5)
    });
    // Over the mark: a hand. On an unchanged line's place: nothing to open.
    let unchanged = gpui::point(mark.x, mark.y - e.read_with(cx, |e, _| e.line_height()) * 2.);
    e.read_with(cx, |e, _| assert_eq!(e.change_mark_at(unchanged), None));
    cx.simulate_click(mark, gpui::Modifiers::none());
    e.update(cx, |e, _| {
        assert!(e.in_review());
        assert_eq!(e.caret_point().0, 2);
    });
    cx.simulate_keystrokes("escape");
    e.update(cx, |e, _| assert_eq!(e.buffer.to_string(), base));
}

#[test]
fn an_address_pasted_over_words_links_them() {
    let url = "https://example.com/a";
    assert_eq!(markdown_link("the docs", url).as_deref(), Some("[the docs](https://example.com/a)"));
    assert_eq!(markdown_link(" the docs ", url).as_deref(), Some(" [the docs](https://example.com/a) "));
    assert_eq!(markdown_link("", url), None);
    assert_eq!(markdown_link("two\nlines", url), None);
    assert_eq!(markdown_link("http://old.example", url), None);
    assert_eq!(markdown_link("words", "not an address"), None);
    assert_eq!(markdown_link("words", "https://a.b c"), None);
}

#[gpui::test]
fn no_ligatures_in_prose(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    for (name, joined) in [("main.rs", true), ("notes.md", false), ("todo.txt", false)] {
        let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(""), Some(PathBuf::from(name)), cx));
        e.read_with(cx, |e, cx| assert_eq!(e.ligatures(cx), joined, "{name}"));
    }
}

#[test]
fn stamps_are_dates_and_times() {
    assert_eq!(utc_stamp(0), "1970-01-01-000000");
    assert_eq!(utc_stamp(951_782_400 + 3_723), "2000-02-29-010203");
    assert_eq!(utc_stamp(1_791_201_600), "2026-10-05-120000");
}

/// An image pasted in Markdown is saved next to the file and linked where it goes.
#[gpui::test]
fn an_image_pasted_in_markdown_is_saved_and_linked(cx: &mut TestAppContext) {
    let dir = crate::tools::test_dir("paste-image");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let path = dir.join("notes.md");
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text("See: \n"), Some(path), cx));
    e.update_in(cx, |e, window, _| {
        window.focus(&e.focus_handle);
        e.selection = Selection::caret(5);
    });
    let png = vec![0x89, b'P', b'N', b'G'];
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        png.clone(),
    )));
    cx.simulate_keystrokes("secondary-v");
    let text = e.read_with(cx, |e, _| e.buffer.to_string());
    let name = text.strip_prefix("See: ![").and_then(|rest| rest.split(']').next()).unwrap_or_default().to_string();
    assert!(name.starts_with("pasted-"), "{text}");
    assert_eq!(text, format!("See: ![{name}]({name}.png)\n"));
    assert_eq!(std::fs::read(dir.join(format!("{name}.png"))).unwrap(), png);
    std::fs::remove_dir_all(&dir).ok();
}

/// Enter in a Markdown list starts the next item; on an empty one, it ends the list.
#[gpui::test]
fn enter_carries_markdown_lists_on(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(""), Some(PathBuf::from("todo.md")), cx));
    e.update_in(cx, |e, window, _| window.focus(&e.focus_handle));
    cx.simulate_input("1. milk");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("eggs");
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("done");
    cx.run_until_parked();
    assert_eq!(e.read_with(cx, |e, _| e.buffer.to_string()), "1. milk\n2. eggs\ndone");
    // Tab in an item nests it, the caret where it was in the text; ⇧Tab brings it back.
    e.update(cx, |e, cx| e.set_caret_point((1, 5), cx));
    cx.simulate_keystrokes("tab");
    assert_eq!(e.read_with(cx, |e, _| (e.buffer.line_text(1), e.caret_point())), ("    2. eggs".into(), (1, 9)));
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(e.read_with(cx, |e, _| e.buffer.line_text(1)), "2. eggs");
    // Not in a code block.
    let (code, cx) =
        cx.add_window_view(|_, cx| Editor::new(Buffer::from_text("```\n- item"), Some(PathBuf::from("x.md")), cx));
    code.update_in(cx, |e, window, cx| {
        window.focus(&e.focus_handle);
        e.set_caret_point((1, 6), cx);
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(code.read_with(cx, |e, _| e.buffer.to_string()), "```\n- item\n");
}

/// A new file indents as its language is set to (when it doesn't show its own way).
#[gpui::test]
fn a_new_file_indents_as_its_language_is_set_to(cx: &mut TestAppContext) {
    let mut settings = Settings { indent_size: 4, ..Default::default() };
    settings
        .languages
        .insert("Python".into(), crate::settings::LanguageSettings { indent_size: Some(2), ..Default::default() });
    cx.update(|cx| {
        cx.set_global(settings);
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let (python, cx) =
        cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(""), Some(PathBuf::from("/tmp/new.py")), cx));
    let (rust, cx) =
        cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(""), Some(PathBuf::from("/tmp/new.rs")), cx));
    use crate::file_style::Indent;
    assert_eq!(python.read_with(cx, |e, _| e.style.indent), Indent::Spaces(2));
    assert_eq!(rust.read_with(cx, |e, _| e.style.indent), Indent::Spaces(4));
    // An untitled file put in Python: Python's; one already indented keeps its own.
    let (untitled, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(""), None, cx));
    untitled.update(cx, |e, cx| e.choose_language(language_pick::by_name("Python"), cx));
    assert_eq!(untitled.read_with(cx, |e, _| e.style.indent), Indent::Spaces(2));
    let (written, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text("if x:\n\ty\n"), None, cx));
    written.update(cx, |e, cx| e.choose_language(language_pick::by_name("Python"), cx));
    assert_eq!(written.read_with(cx, |e, _| e.style.indent), Indent::Tabs);
}

/// A file taken for another encoding is read again as the right one; one is saved in
/// another only when it can hold the text.
#[gpui::test]
fn a_file_is_read_again_in_another_encoding(cx: &mut TestAppContext) {
    use crate::encoding::Encoding;
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let dir = crate::tools::test_dir("encodings");
    std::fs::create_dir_all(&dir).unwrap();
    // UTF-16 without its mark: NULs between the letters, so not taken for text.
    let path = dir.join("names.txt");
    std::fs::write(&path, b"h\0i\0").unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(path.clone(), None, cx));
    editor.update(cx, |e, cx| {
        assert!(matches!(e.preview, Some(crate::preview::Preview::NotText { .. })));
        assert_eq!(e.views.binary.as_deref().map(Vec::as_slice), Some(b"h\0i\0".as_slice()), "shown in hex");
        e.reopen_with(Encoding::Utf16Le, cx);
        assert!(e.views.binary.is_none());
        assert_eq!((e.buffer.to_string(), e.encoding), ("hi".to_string(), Encoding::Utf16Le));
        assert!(e.preview.is_none(), "text after all");
        // Read, not edited: ⌘Z has nothing to take back (not the empty "isn't text").
        e.step_history(true, cx);
        assert_eq!(e.buffer.to_string(), "hi");
        assert!(!e.buffer.is_dirty(), "read, not changed");
        // Saved as Windows-1252 from now on, unless the text has what it can't hold.
        e.set_encoding(Encoding::Windows1252, cx);
        assert_eq!(e.encoding, Encoding::Windows1252);
        e.buffer.replace(0..2, "日");
        e.set_encoding(Encoding::Windows1252, cx);
        e.set_encoding(Encoding::Utf8, cx);
        e.set_encoding(Encoding::Windows1252, cx);
        assert_eq!(e.encoding, Encoding::Utf8, "1252 can't hold 日");
        // With unsaved changes, it isn't read again.
        e.reopen_with(Encoding::Utf16Le, cx);
        assert_eq!(e.buffer.to_string(), "日");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A file changed by another program, unseen (no watcher on it): saving asks first
/// instead of writing over it.
#[gpui::test]
fn an_unseen_change_on_disk_isn_t_written_over(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let dir = crate::tools::test_dir("unseen-change");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.txt");
    std::fs::write(&path, "mine\n").unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(path.clone(), None, cx));
    std::fs::write(&path, "theirs\n").unwrap();
    editor.update(cx, |e, cx| {
        e.type_text_for_test(0, "more ", cx);
        assert!(!e.save_to_disk(cx), "asked first");
        assert!(e.disk_changed);
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");
    // Its own save, then another: no question (what's on disk is what it wrote).
    std::fs::write(&path, "mine\n").unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(path.clone(), None, cx));
    editor.update(cx, |e, cx| {
        e.type_text_for_test(0, "a", cx);
        assert!(e.save_to_disk(cx));
        e.type_text_for_test(0, "b", cx);
        assert!(e.save_to_disk(cx));
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "bamine\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[gpui::test]
fn a_file_deleted_with_its_folder_is_noticed_and_saved_back(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let dir = crate::tools::test_dir("missing");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sub/a.rs");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "fn a() {}\n").unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(path.clone(), None, cx));
    editor.update(cx, |e, cx| {
        assert!(!e.check_missing(cx));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        // Reloading keeps the text, and notes the file is gone.
        e.reload_from_disk(cx);
        assert!(e.missing);
        assert_eq!(e.buffer.to_string(), "fn a() {}\n");
        assert!(e.save_to_disk(cx));
        assert!(!e.missing);
    });
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "fn a() {}\n");
    std::fs::remove_dir_all(&dir).ok();
}

/// The watcher reporting Null's own save after typing went on: not a change on disk,
/// so saving (and auto-saving) goes on without asking.
#[gpui::test]
fn its_own_save_isnt_a_change_on_disk(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let dir = crate::tools::test_dir("own-save");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.txt");
    std::fs::write(&path, "one\n").unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(path.clone(), None, cx));
    editor.update(cx, |e, cx| {
        e.restore_unsaved("two\n", cx);
        assert!(e.save_to_disk(cx));
        e.restore_unsaved("three\n", cx);
        e.reload_from_disk(cx);
        assert!(!e.disk_changed, "its own save");
        // Someone else's change still counts.
        std::fs::write(&path, "theirs\n").unwrap();
        e.reload_from_disk(cx);
        assert!(e.disk_changed);
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Insert Table of Contents: at the caret first, then brought up to date in place; its
/// links lead somewhere.
#[gpui::test]
fn a_table_of_contents_is_inserted_then_kept_up_to_date(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let dir = crate::tools::test_dir("toc");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("guide.md");
    std::fs::write(&path, "# Guide\n\n\n## Install\n## Use\n").unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(path.clone(), None, cx));
    editor.update_in(cx, |e, window, cx| {
        e.selection = Selection::caret(e.buffer.offset(2, 0));
        e.insert_table_of_contents(&InsertTableOfContents, window, cx);
        assert_eq!(
            e.buffer.to_string(),
            "# Guide\n\n<!-- toc -->\n- [Install](#install)\n- [Use](#use)\n<!-- /toc -->\n\n## Install\n## Use\n"
        );
        for line in 0..e.buffer.len_lines() {
            assert!(e.broken_links_on_line(line, &e.buffer.line_text(line)).is_empty(), "line {line}");
        }
        // A new heading, and again from the end: the same list, up to date.
        let end = e.buffer.len_chars();
        e.edit(end..end, "## Help\n", EditKind::Other, cx);
        e.selection = Selection::caret(e.buffer.len_chars());
        e.insert_table_of_contents(&InsertTableOfContents, window, cx);
        let text = e.buffer.to_string();
        assert_eq!(text.matches("<!-- toc -->").count(), 1);
        assert!(text.contains("- [Use](#use)\n- [Help](#help)\n<!-- /toc -->"), "{text}");
        // Another tool's start mark, with no end of Null's after it: left alone.
        let start = e.buffer.len_chars();
        e.edit(start..start, "<!-- toc -->\nkeep me\n", EditKind::Other, cx);
        e.insert_table_of_contents(&InsertTableOfContents, window, cx);
        assert!(e.buffer.to_string().ends_with("<!-- toc -->\nkeep me\n"));
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// Spreadsheet cells pasted in Markdown: a table on lines of its own. ⌥⇧⌘V, or a code
/// file, pastes them as they are.
#[gpui::test]
fn spreadsheet_cells_paste_as_a_table(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let cells = "Item\tQty\nTea\t2\n";
    let (editor, cx) =
        cx.add_window_view(|_, cx| Editor::new(Buffer::from_text("Prices:"), Some(PathBuf::from("notes.md")), cx));
    editor.update_in(cx, |e, window, cx| {
        window.focus(&e.focus_handle);
        e.selection = Selection::caret(7);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(cells.to_string()));
    });
    cx.simulate_keystrokes("secondary-v");
    editor.read_with(cx, |e, _| {
        assert_eq!(e.buffer.to_string(), "Prices:\n\n| Item | Qty |\n| ---- | --- |\n| Tea  | 2   |\n")
    });
    cx.simulate_keystrokes("alt-shift-secondary-v");
    editor.read_with(cx, |e, _| assert!(e.buffer.to_string().ends_with("| Tea  | 2   |\nItem\tQty\nTea\t2\n")));
}

/// Dimming the other paragraphs: the caret's paragraph is up to the blank lines around
/// it; only in prose, only when asked.
#[gpui::test]
fn the_paragraph_being_written(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings { dim_paragraphs: true, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let text = "one\ntwo\n\nthree\nfour\n\nfive\n";
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some("notes.md".into()), cx));
    e.update(cx, |e, cx| {
        e.set_caret_point((4, 1), cx);
        assert_eq!(e.focused_paragraph(cx), Some(3..5));
        e.set_caret_point((2, 0), cx);
        assert_eq!(e.focused_paragraph(cx), Some(2..3), "a blank line alone");
    });
    let (code, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some("a.rs".into()), cx));
    code.read_with(cx, |e, cx| assert_eq!(e.focused_paragraph(cx), None, "not in code"));
}

/// Typewriter scrolling: after moving by keyboard, the caret's line sits mid-window.
#[gpui::test]
fn typewriter_keeps_the_line_in_the_middle(cx: &mut TestAppContext) {
    cx.update(|cx| {
        // (Smooth motion off: the glide goes by the real clock, which a test outruns.)
        cx.set_global(Settings { typewriter: true, smooth_motion: false, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(&text), Some("notes.txt".into()), cx));
    cx.run_until_parked();
    e.update(cx, |e, cx| e.go_to_line(100, cx));
    // Drawn twice: the scroll set while drawing, then the caret where it lands.
    for _ in 0..2 {
        cx.run_until_parked();
        e.update(cx, |_, cx| cx.notify());
    }
    e.read_with(cx, |e, _| {
        let l = e.layout.as_ref().expect("drawn");
        let caret = e.caret_bounds(e.selection.head).expect("on screen").center().y;
        let middle = l.text_bounds.center().y;
        assert!((caret - middle).abs() < l.line_height, "caret {caret:?}, middle {middle:?}");
    });
}

/// Line numbers: in code only leaves them out of Markdown; hidden, out of code too.
#[gpui::test]
fn line_numbers_show_where_settings_say(cx: &mut TestAppContext) {
    use crate::settings::LineNumbers;
    cx.update(|cx| {
        cx.set_global(Settings { line_numbers: LineNumbers::InCode, ..Settings::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let text_left = |name: &str, cx: &mut TestAppContext| {
        let name = PathBuf::from(name);
        let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text("one\ntwo\n"), Some(name), cx));
        cx.run_until_parked();
        e.read_with(cx, |e, _| {
            let l = e.layout.as_ref().expect("drawn");
            l.text_bounds.left() - l.bounds.left()
        })
    };
    let (prose, code) = (text_left("notes.md", cx), text_left("a.rs", cx));
    assert!(prose < code, "no numbers in Markdown: {prose:?} vs {code:?}");
    cx.update(|cx| cx.set_global(Settings { line_numbers: LineNumbers::Hidden, ..Settings::default() }));
    assert_eq!(text_left("a.rs", cx), prose, "hidden in code too");
}

/// Code copied in its colours: the keyword in the theme's keyword colour, in a block on
/// the theme's background.
#[gpui::test]
fn code_copies_in_its_colours(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text("fn main() {}\n"), Some("a.rs".into()), cx));
    let html = e.update(cx, |e, cx| e.colored_html(0..12, cx));
    let hex = |color: gpui::Hsla| {
        let c: gpui::Rgba = color.into();
        let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
        format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
    };
    let theme = Theme::oled();
    assert!(
        html.contains(&format!(
            "<span style=\"color: {}\">fn</span>",
            hex(theme.syntax(crate::theme::Syntax::Keyword))
        )),
        "{html}"
    );
    assert!(html.contains(&format!("background: {}", hex(theme.background))));
    assert!(html.ends_with("{}</span></pre>"), "only the range asked for: {html}");
}

/// Wrapped at the line guide when asked: a line breaks at the project's line length, not
/// at the window's edge.
#[gpui::test]
fn lines_wrap_at_the_guide_when_asked(cx: &mut TestAppContext) {
    let rows = |at_guide: bool, cx: &mut TestAppContext| {
        cx.update(|cx| {
            cx.set_global(Settings { word_wrap: true, wrap_at_guide: at_guide, ..Settings::default() });
            cx.set_global(Theme::oled());
            cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        });
        let text = format!("{}\n", "word ".repeat(10));
        let (e, cx) = cx.add_window_view(|_, cx| {
            let mut e = Editor::new(Buffer::from_text(&text), Some("a.rs".into()), cx);
            e.style.ruler = Some(20);
            e
        });
        cx.run_until_parked();
        e.read_with(cx, |e, _| e.wrap.rows())
    };
    assert_eq!(rows(false, cx), 2, "the window is wide: one row, and the empty last line");
    assert_eq!(rows(true, cx), 4, "50 characters at 20 a row: three rows, and the last line");
}

/// Dragging the selection moves it where it's dropped; with ⌥, copies it. A click in it
/// without a drag just puts the caret there.
#[gpui::test]
fn the_selection_drags_elsewhere(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let (e, cx) =
        cx.add_window_view(|_, cx| Editor::new(Buffer::from_text("one two three\n"), Some("x.txt".into()), cx));
    e.update_in(cx, |e, window, cx| window.focus(&e.focus_handle(cx)));
    let drag = |cx: &mut gpui::VisualTestContext, from: usize, to: usize, alt: bool| {
        let at = |cx: &mut gpui::VisualTestContext, offset| {
            e.read_with(cx, |e, _| e.caret_bounds(offset).expect("drawn").center())
        };
        let modifiers = gpui::Modifiers { alt, ..Default::default() };
        let (from, to) = (at(cx, from), at(cx, to));
        cx.simulate_event(gpui::MouseDownEvent {
            position: from,
            button: gpui::MouseButton::Left,
            modifiers: Default::default(),
            click_count: 1,
            first_mouse: false,
        });
        if from != to {
            cx.simulate_event(gpui::MouseMoveEvent {
                position: to,
                pressed_button: Some(gpui::MouseButton::Left),
                modifiers,
            });
        }
        cx.simulate_event(gpui::MouseUpEvent {
            position: to,
            button: gpui::MouseButton::Left,
            modifiers,
            click_count: 1,
        });
        cx.run_until_parked();
    };
    let select = |cx: &mut gpui::VisualTestContext, range: Range<usize>| {
        e.update(cx, |e, cx| {
            e.selection = Selection { anchor: range.start, head: range.end };
            cx.notify();
        });
        cx.run_until_parked();
    };
    // "two" dragged to the end.
    select(cx, 4..7);
    drag(cx, 5, 13, false);
    e.read_with(cx, |e, _| {
        assert_eq!(e.buffer.to_string(), "one  threetwo\n");
        assert_eq!(e.selection.range(), 10..13);
    });
    // ⌥: "one" copied to the start of "three".
    select(cx, 0..3);
    drag(cx, 1, 5, true);
    e.read_with(cx, |e, _| assert_eq!(e.buffer.to_string(), "one  onethreetwo\n"));
    // Let go outside the text (over the gutter): nothing moves, the selection stays.
    select(cx, 0..3);
    let gutter = e.read_with(cx, |e, _| {
        let l = e.layout.as_ref().expect("drawn");
        gpui::point(l.bounds.left() + gpui::px(4.), l.text_origin.y + l.line_height / 2.)
    });
    let inside = e.read_with(cx, |e, _| e.caret_bounds(1).expect("drawn").center());
    cx.simulate_event(gpui::MouseDownEvent {
        position: inside,
        button: gpui::MouseButton::Left,
        modifiers: Default::default(),
        click_count: 1,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseMoveEvent {
        position: gutter,
        pressed_button: Some(gpui::MouseButton::Left),
        modifiers: Default::default(),
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: gutter,
        button: gpui::MouseButton::Left,
        modifiers: Default::default(),
        click_count: 1,
    });
    cx.run_until_parked();
    e.read_with(cx, |e, _| {
        assert_eq!(e.buffer.to_string(), "one  onethreetwo\n");
        assert_eq!(e.selection.range(), 0..3);
    });
    // A click inside without dragging: just the caret.
    select(cx, 0..3);
    drag(cx, 2, 2, false);
    e.read_with(cx, |e, _| {
        assert_eq!(e.buffer.to_string(), "one  onethreetwo\n");
        assert_eq!(e.selection.range(), 2..2);
    });
}

/// Markdown: * _ ~ over a selection wrap it, and it stays selected to wrap again
/// (**bold**). In code, a * over a selection replaces it as ever.
#[gpui::test]
fn markdown_marks_wrap_the_selection(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let dir = crate::tools::test_dir("markdown-marks");
    std::fs::create_dir_all(&dir).unwrap();
    let notes = dir.join("notes.md");
    std::fs::write(&notes, "a big word\n").unwrap();
    let code = dir.join("a.rs");
    std::fs::write(&code, "a * b\n").unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(notes.clone(), None, cx));
    editor.update_in(cx, |e, window, cx| {
        window.focus(&e.focus_handle);
        e.selection = Selection { anchor: 2, head: 5 };
        cx.notify();
    });
    cx.simulate_input("*");
    cx.simulate_input("*");
    editor.read_with(cx, |e, _| assert_eq!(e.buffer.to_string(), "a **big** word\n"));
    editor.update(cx, |e, cx| {
        e.selection = Selection { anchor: 10, head: 14 };
        cx.notify();
    });
    cx.simulate_input("_");
    editor.read_with(cx, |e, _| assert_eq!(e.buffer.to_string(), "a **big** _word_\n"));

    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(code.clone(), None, cx));
    editor.update_in(cx, |e, window, cx| {
        window.focus(&e.focus_handle);
        e.selection = Selection { anchor: 0, head: 1 };
        cx.notify();
    });
    cx.simulate_input("*");
    editor.read_with(cx, |e, _| assert_eq!(e.buffer.to_string(), "* * b\n"));
    std::fs::remove_dir_all(&dir).ok();
}

/// A change made under the cursors without moving them (a review's last hunk undone at
/// the end of the file) leaves none past the end: reading at the caret would panic.
#[gpui::test]
fn cursors_stay_inside_the_text(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text("abc\ndef\n"), None, cx));
    e.update_in(cx, |e, _, cx| {
        e.selection = Selection { anchor: 2, head: 8 };
        e.extra.push(cursors::Cursor::new(Selection::caret(7)));
        e.buffer.replace(4..8, "");
        e.text_changed(cx);
        assert_eq!((e.selection.anchor, e.selection.head), (2, 4));
        assert_eq!(e.extra[0].selection.head, 4);
    });
}

/// Misspelled words are marked in prose and comments, never in code; ⌘. on one offers
/// corrections and ↵ takes the first.
#[gpui::test]
fn misspelled_words_are_marked_and_corrected(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings { spell_check_comments: true, ..Default::default() });
        cx.set_global(Theme::oled());
        cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(crate::keymap::Keymap::Null, cx);
    });
    let dir = crate::tools::test_dir("spelling");
    std::fs::create_dir_all(&dir).unwrap();
    let notes = dir.join("notes.md");
    std::fs::write(&notes, "I saw teh cat `teh` there.\n```\nteh\n```\n").unwrap();
    let code = dir.join("a.rs");
    std::fs::write(&code, "// teh end\nfn teh() {}\n").unwrap();
    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(notes.clone(), None, cx));
    cx.run_until_parked();
    editor.update_in(cx, |e, window, cx| {
        let marked = |e: &Editor, line: usize, cx: &App| {
            let text = e.buffer.line_text(line);
            e.misspellings_on_line(line, &text, cx).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>()
        };
        assert_eq!(marked(e, 0, cx), ["teh"], "in prose, not in ticks");
        assert!(marked(e, 2, cx).is_empty(), "not in a fence");
        window.focus(&e.focus_handle);
        e.selection = Selection::caret(7);
    });
    cx.simulate_keystrokes("secondary-. enter");
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert!(e.buffer.to_string().starts_with("I saw the cat `teh`")));

    let (editor, cx) = cx.add_window_view(|_, cx| Editor::open(code.clone(), None, cx));
    cx.run_until_parked();
    editor.update(cx, |e, cx| {
        let marked = |line: usize| {
            let text = e.buffer.line_text(line);
            e.misspellings_on_line(line, &text, cx).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>()
        };
        assert_eq!(marked(0), ["teh"], "in a comment");
        assert!(marked(1).is_empty(), "not in code");
    });
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn formatted_paste_only_when_it_says_more() {
    let html = "<h2>Title</h2><p>A <a href=\"https://x.dev\">link</a></p>";
    assert_eq!(formatted_paste(html, "Title\nA link").as_deref(), Some("## Title\n\nA [link](https://x.dev)"));
    // Plain words only: the text as it is.
    assert_eq!(formatted_paste("<p>just words</p>", "just words"), None);
    // Formatting left from another copy: not these words.
    assert_eq!(formatted_paste(html, "something else"), None);
}
