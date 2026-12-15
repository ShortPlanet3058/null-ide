use super::*;
use gpui::TestAppContext;

/// Tab goes through the sections (and the controls after), Return picks one.
#[gpui::test]
fn sections_and_controls_by_keys(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        bind_keys(cx);
        crate::text_input::bind_keys(cx);
    });
    let (panel, cx) = cx.add_window_view(|_, cx| {
        let lsp = cx.new(|_| crate::lsp::store::LspStore::new(std::path::PathBuf::from("/tmp")));
        SettingsPanel::new(Vec::new(), lsp, cx)
    });
    panel.update_in(cx, |panel, window, cx| window.focus(&panel.search.focus_handle(cx)));
    cx.run_until_parked();
    // First the sections: the second is Editor.
    cx.simulate_keystrokes("tab tab enter");
    cx.run_until_parked();
    assert!(panel.read_with(cx, |p, _| p.section == Section::Editor));
}

/// Every section draws, with and without an AI provider. (Only reads settings: nothing is saved.)
#[gpui::test]
fn searching_gathers_matching_rows_from_every_section(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
    });
    let (panel, cx) = cx.add_window_view(|_, cx| {
        let lsp = cx.new(|_| crate::lsp::store::LspStore::new(std::path::PathBuf::from("/tmp")));
        SettingsPanel::new(Vec::new(), lsp, cx)
    });
    let count = |words: &[&str], cx: &mut gpui::VisualTestContext| {
        panel.update_in(cx, |panel, window, cx| {
            panel.search_results(words.iter().map(|w| w.to_string()).collect(), window, cx).len()
        })
    };
    // "wrap": three rows (code, Markdown and text, at the guide), under the Editor heading.
    assert_eq!(count(&["wrap"], cx), 4);
    // Words found across sections: a heading for each.
    assert!(count(&["theme"], cx) >= 2);
    // A theme by its name finds the picker.
    assert_eq!(count(&["paper"], cx), 2);
    // Nothing: one line saying so.
    assert_eq!(count(&["zzz"], cx), 1);
    // Every word must match.
    assert_eq!(count(&["wrap", "zzz"], cx), 1);
    // Escape clears the search first, and Settings stays open.
    panel.update_in(cx, |panel, window, cx| {
        panel.search.update(cx, |s, cx| s.set_text("wrap", cx));
        panel.close(&CloseSettings, window, cx);
        assert!(panel.search.read(cx).text().is_empty());
    });
}

/// A click on a command's keys, then new ones: written as yours, the old ones let go;
/// a key that types is refused; ⌫ takes them away.
#[gpui::test]
fn keys_are_recorded(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Settings::default());
        cx.set_global(Theme::oled());
        cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        crate::keymap::register(Keymap::Null, cx);
    });
    let shortcuts = vec![
        Shortcut {
            category: Category::Edit,
            label: "Select All Occurrences".into(),
            action: Box::new(crate::editor::SelectAllOccurrences),
        },
        Shortcut { category: Category::File, label: "Save".into(), action: Box::new(crate::editor::Save) },
    ];
    let (panel, cx) = cx.add_window_view(|_, cx| {
        let lsp = cx.new(|_| crate::lsp::store::LspStore::new(std::path::PathBuf::from("/tmp")));
        SettingsPanel::new(shortcuts, lsp, cx)
    });
    let before = panel.read_with(cx, |p, cx| p.keys_now(0, cx));
    assert!(!before.is_empty(), "Select All Occurrences has a key in the preset");
    panel.update_in(cx, |p, window, cx| p.record_keys(0, window, cx));
    let new = if cfg!(target_os = "macos") { "ctrl-cmd-l" } else { "ctrl-alt-l" };
    cx.simulate_keystrokes(new);
    let keys = cx.update(|_, cx| cx.global::<Settings>().keys.clone());
    assert_eq!(keys.get(new), Some(&Some("editor::SelectAllOccurrences".to_string())));
    let from_it = Some("-editor::SelectAllOccurrences".to_string());
    assert!(before.iter().all(|k| keys.get(k) == Some(&from_it)), "the old keys let go: {keys:?}");
    assert_eq!(panel.read_with(cx, |p, cx| p.keys_now(0, cx)), [new]);
    // Save's ⌘S, taken: it says whose it was.
    panel.update_in(cx, |p, window, cx| p.record_keys(0, window, cx));
    cx.simulate_keystrokes("secondary-s");
    let note = panel.read_with(cx, |p, _| p.key_note.clone().unwrap().1);
    assert!(note.contains("no longer Save"), "{note}");
    // A plain letter types: refused, nothing written.
    panel.update_in(cx, |p, window, cx| p.record_keys(0, window, cx));
    cx.simulate_keystrokes("x");
    assert!(!cx.update(|_, cx| cx.global::<Settings>().keys.contains_key("x")));
    // So does ↵ alone (it would stop starting new lines).
    panel.update_in(cx, |p, window, cx| p.record_keys(0, window, cx));
    cx.simulate_keystrokes("enter");
    assert!(!cx.update(|_, cx| cx.global::<Settings>().keys.contains_key("enter")));
    // Waiting, then the keyboard went elsewhere (the search): the key isn't taken.
    panel.update_in(cx, |p, window, cx| {
        p.record_keys(0, window, cx);
        p.search.update(cx, |search, cx| window.focus(&search.focus_handle(cx)));
    });
    cx.simulate_keystrokes("secondary-alt-9");
    assert!(!cx.update(|_, cx| cx.global::<Settings>().keys.contains_key("cmd-alt-9")));
    assert!(panel.read_with(cx, |p, _| p.recording.is_none()), "no longer waiting");
    // ⌫: no keys at all.
    panel.update_in(cx, |p, window, cx| p.record_keys(0, window, cx));
    cx.simulate_keystrokes("backspace");
    assert!(panel.read_with(cx, |p, cx| p.keys_now(0, cx)).is_empty());
    assert!(panel.read_with(cx, |p, _| p.recording.is_none()));
}

#[gpui::test]
fn every_section_renders(cx: &mut TestAppContext) {
    for provider in [ProviderId::Off, ProviderId::Ollama, ProviderId::ClaudeCode] {
        for section in Section::ALL {
            cx.update(|cx| {
                let mut settings = Settings::default();
                settings.ai.provider = provider;
                cx.set_global(settings);
                cx.set_global(Theme::oled());
            });
            let shortcuts = vec![Shortcut {
                category: Category::File,
                label: "Save".into(),
                action: Box::new(crate::editor::Save),
            }];
            let (panel, cx) = cx.add_window_view(|_, cx| {
                let lsp = cx.new(|_| crate::lsp::store::LspStore::new(std::path::PathBuf::from("/tmp")));
                SettingsPanel::new(shortcuts, lsp, cx)
            });
            panel.update(cx, |panel, cx| {
                panel.section = section;
                cx.notify();
            });
            cx.run_until_parked();
            panel.read_with(cx, |panel, _| assert!(panel.section == section));
        }
    }
}
