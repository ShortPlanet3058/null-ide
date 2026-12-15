//! Keyboard: the keymap, and shortcuts recorded.

use super::*;

impl SettingsPanel {
    /// The keys shortcut `ix` has now (as settings.json writes them: "cmd-shift-l").
    pub(super) fn keys_now(&self, ix: usize, cx: &App) -> Vec<String> {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let mut keys: Vec<String> = keymap
            .bindings_for_action(self.shortcuts[ix].action.as_ref())
            .map(|b| b.keystrokes().iter().map(|k| k.unparse()).collect::<Vec<_>>().join(" "))
            .collect();
        keys.dedup();
        keys
    }

    /// Waits for the keys for shortcut `ix`: pressed here, the panel focused. Pressed
    /// anywhere else (a click went to the search, another window), they're not taken: the
    /// waiting ends and they do what they do.
    pub(super) fn record_keys(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle);
        let panel = cx.entity().downgrade();
        let caught = cx.intercept_keystrokes(move |event, window, cx| {
            let keys = event.keystroke.clone();
            let taken = panel.update(cx, |panel, cx| {
                if panel.focus_handle.is_focused(window) {
                    panel.keys_pressed(keys, cx);
                    true
                } else {
                    panel.stop_recording(cx);
                    false
                }
            });
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        let left = cx.on_blur(&self.focus_handle, window, |panel, _, cx| panel.stop_recording(cx));
        self.recording = Some((ix, [caught, left]));
        self.key_note = None;
        cx.notify();
    }

    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.take().is_some() {
            cx.notify();
        }
    }

    /// The keys pressed while waiting: the command's shortcut now (its old one let go), or
    /// none (⌫), or nothing changed (Esc). Written to settings.json's `"keys"`.
    fn keys_pressed(&mut self, pressed: gpui::Keystroke, cx: &mut Context<Self>) {
        let Some((ix, _)) = self.recording.take() else { return };
        cx.notify();
        let m = pressed.modifiers;
        let bare = !(m.platform || m.control || m.alt || m.function || m.shift);
        if bare && pressed.key == "escape" {
            return;
        }
        let name = self.shortcuts[ix].action.name().to_string();
        let now = self.keys_now(ix, cx);
        let mut keys = cx.global::<Settings>().keys.clone();
        // A key of yours for it goes; one of the preset's is taken from it alone ("-name"):
        // what else the key does (⌘F in the terminal) stays.
        let let_go = |keys: &mut std::collections::BTreeMap<String, Option<String>>, key: &str| {
            if keys.get(key) == Some(&Some(name.clone())) {
                keys.remove(key);
            } else {
                keys.insert(key.to_string(), Some(format!("-{name}")));
            }
        };
        if bare && pressed.key == "backspace" {
            for key in &now {
                let_go(&mut keys, key);
            }
            self.key_note = Some((ix, "No key now".into()));
            return settings::update(cx, |s| s.keys = keys);
        }
        let typed = pressed.unparse();
        // Alone (or with ⇧), a key types, or moves, or confirms (↵, ⇥, the arrows): as a
        // shortcut it would stop doing that everywhere. F1–F20 are free.
        let f_key = pressed.key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=20).contains(&n)));
        // (On a Mac ⌥ with a letter types too: ⌥Z an Â.)
        if crate::user_keys::types_something(&typed) {
            self.key_note =
                Some((ix, crate::i18n::t_with("That key types: {0}", &[("0", (crate::user_keys::ADD_TO_TYPING))])));
            return;
        }
        if !(m.platform || m.control || m.alt || f_key) {
            let add = if cfg!(target_os = "macos") { "add ⌘, ⌃ or ⌥" } else { "add Ctrl or Alt" };
            self.key_note = Some((ix, crate::i18n::t_with("That key has a use: {add}", &[("add", add)])));
            return;
        }
        let shown = gpui::KeyBinding::new(&typed, gpui::NoAction, None);
        let shown = crate::palette::format_keys(&shown);
        // Another command's key until now: it loses it (yours win).
        let before = (0..self.shortcuts.len())
            .filter(|&i| i != ix)
            .find(|&i| self.keys_now(i, cx).contains(&typed))
            .map(|i| self.shortcuts[i].label.clone());
        for key in now.iter().filter(|k| **k != typed) {
            let_go(&mut keys, key);
        }
        keys.insert(typed, Some(name));
        self.key_note = Some((
            ix,
            match before {
                Some(other) => crate::i18n::t_with(
                    "{shown} now, no longer {other}",
                    &[("shown", &shown.to_string()), ("other", other.as_ref())],
                ),
                None => crate::i18n::t_with("{shown} now", &[("shown", &shown.to_string())]),
            },
        ));
        settings::update(cx, |s| s.keys = keys);
    }

    pub(super) fn keyboard(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let current = cx.global::<Settings>().keymap;
        let presets = Keymap::ALL.into_iter().map(|k| (k, k.label().to_string())).collect();
        let mut rows = vec![
            Self::heading("Shortcuts", &theme),
            Self::stacked_row(
                "Keys from",
                Some(current.summary()),
                Self::choices("keymap", presets, current, &theme, cx, |_, keymap, cx| {
                    settings::update(cx, |s| s.keymap = keymap)
                }),
                &theme,
            ),
            // Your own keys, over the preset's: written in settings.json.
            Self::row(
                "Your own shortcuts",
                Some(if cfg!(target_os = "macos") {
                    "In settings.json: \"keys\": { \"ctrl-cmd-l\": \"select all occurrences\", \"cmd-d\": null }"
                } else {
                    "In settings.json: \"keys\": { \"ctrl-alt-l\": \"select all occurrences\", \"ctrl-d\": null }"
                }),
                Self::button("own-keys", "Edit…", &theme).on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(SettingsPanelEvent::Run(Box::new(crate::workspace::OpenSettingsFile)))
                })),
                &theme,
            ),
        ];
        // From the keymap, not the window: Settings has focus, and the window only knows the
        // keys of what's focused (editor shortcuts would be missing).
        let _ = window;
        let keys_of = |s: &Shortcut| crate::palette::shortcut(s.action.as_ref(), cx);
        rows.push(
            div()
                .pt(px(8.))
                .text_size(px(ui::T_SM))
                .text_color(theme.muted)
                .child(if cfg!(target_os = "macos") {
                    "Click a command's keys, then press new ones. Esc keeps them; ⌫ removes them."
                } else {
                    "Click a command's keys, then press new ones. Esc keeps them; Backspace removes them."
                })
                .into_any_element(),
        );
        for category in Category::ALL {
            // Those with keys, and those that can be given some.
            let members: Vec<(usize, Option<String>)> = (0..self.shortcuts.len())
                .filter(|&i| self.shortcuts[i].category == category)
                .filter_map(|i| {
                    let keys = keys_of(&self.shortcuts[i]);
                    (keys.is_some() || self.bindable[i]).then_some((i, keys))
                })
                .collect();
            if members.is_empty() {
                continue;
            }
            rows.push(Self::heading(category.label(), &theme));
            for (ix, keys) in members {
                let shortcut = &self.shortcuts[ix];
                let waiting = self.recording.as_ref().is_some_and(|(r, _)| *r == ix);
                let note = self.key_note.as_ref().filter(|(n, _)| *n == ix).map(|(_, note)| note.clone());
                let bindable = self.bindable[ix];
                // Searchable by its name and its keys ("save" finds ⌘S).
                let detail = format!("shortcut key {}", keys.clone().unwrap_or_default());
                rows.push(shown_row(&shortcut.label, Some(&detail), || {
                    let keys_shown = if waiting {
                        div()
                            .px(px(8.))
                            .h(px(22.))
                            .flex()
                            .items_center()
                            .rounded(px(ui::R_KEY))
                            .border_1()
                            .border_color(theme.caret)
                            .text_size(px(ui::T_SM))
                            .text_color(theme.foreground)
                            .child(crate::i18n::t("Press the keys…"))
                            .into_any_element()
                    } else {
                        match keys {
                            Some(keys) => ui::key_cap(keys, &theme).into_any_element(),
                            None => div()
                                .text_size(px(ui::T_SM))
                                .text_color(theme.muted)
                                .child(crate::i18n::t("Add keys"))
                                .into_any_element(),
                        }
                    };
                    div()
                        .py(px(7.))
                        .border_b_1()
                        .border_color(theme.hairline)
                        .text_size(px(ui::T_MD))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .child(div().text_color(theme.foreground).child(shortcut.label.clone()))
                                .child(
                                    div()
                                        .id(("keys", ix))
                                        .when(bindable, |d| {
                                            d.cursor_pointer()
                                                .rounded(px(ui::R_KEY))
                                                .hover(|s| s.opacity(0.75))
                                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                                    this.record_keys(ix, window, cx)
                                                }))
                                        })
                                        .child(keys_shown),
                                ),
                        )
                        .children(
                            note.map(|note| {
                                div().pt(px(3.)).text_size(px(ui::T_SM)).text_color(theme.muted).child(note)
                            }),
                        )
                        .into_any_element()
                }));
            }
        }
        rows
    }
}
