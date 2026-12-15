//! Appearance: themes, fonts, sizes, the interface's language, and the folders trusted.

use super::*;

impl SettingsPanel {
    /// A small preview of a theme: its background with a few lines of colored "code".
    fn theme_card(&self, name: ThemeName, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let s = cx.global::<Settings>();
        // Following the Mac's light and dark: its pick for each is chosen.
        // One of yours in Null's place: none of these is the one.
        let chosen = (name == s.theme && s.own_theme.is_none()) || s.match_appearance && name == s.light_theme;
        by_keys(ui::theme_preview(name, chosen, &theme).id(name.label()), &theme)
            .cursor_pointer()
            .active(|s| s.opacity(0.7))
            .on_action(cx.listener(move |_, _: &Activate, _, cx| settings::update(cx, |s| s.pick_theme(name))))
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| settings::update(cx, |s| s.pick_theme(name))))
            .into_any_element()
    }

    pub(super) fn appearance(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        let theme = cx.global::<Theme>().clone();
        let cards: Vec<AnyElement> = ThemeName::ALL.into_iter().map(|name| self.theme_card(name, cx)).collect();
        let size = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                Self::button("smaller", "−", &theme)
                    .active(|s| s.opacity(0.7))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| settings::update(cx, |s| s.font_size -= 1.))),
            )
            .child(
                div()
                    .w(px(44.))
                    .text_center()
                    .text_size(px(ui::T_MD))
                    .text_color(theme.foreground)
                    .child(format!("{}", s.font_size)),
            )
            .child(
                Self::button("bigger", "+", &theme)
                    .active(|s| s.opacity(0.7))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| settings::update(cx, |s| s.font_size += 1.))),
            )
            .when(s.font_size != DEFAULT_FONT_SIZE, |d| {
                d.child(Self::button("actual-size", "Reset", &theme).active(|s| s.opacity(0.7)).on_click(
                    cx.listener(|_, _: &ClickEvent, _, cx| settings::update(cx, |s| s.font_size = DEFAULT_FONT_SIZE)),
                ))
            });
        // The interface's size (menus, tabs, panels), as its keys change it.
        let zoom = crate::ui::zoom(cx);
        let interface_size = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                Self::button("interface-smaller", "−", &theme)
                    .active(|s| s.opacity(0.7))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::workspace::ZoomOut), cx)),
            )
            .child(
                div()
                    .w(px(44.))
                    .text_center()
                    .text_size(px(ui::T_MD))
                    .text_color(theme.foreground)
                    .child(format!("{:.0}%", zoom * 100.)),
            )
            .child(
                Self::button("interface-bigger", "+", &theme)
                    .active(|s| s.opacity(0.7))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::workspace::ZoomIn), cx)),
            )
            .when((zoom - 1.).abs() > 0.001, |d| {
                d.child(
                    Self::button("interface-actual", "Reset", &theme)
                        .active(|s| s.opacity(0.7))
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::workspace::ResetZoom), cx)),
                )
            });
        let installed = |name: &str| name == ".SystemUIFont" || self.installed_fonts.iter().any(|f| f == name);
        let mut code_fonts: Vec<(String, String)> = crate::fonts::CODE_FONTS
            .iter()
            .filter(|(f, _)| installed(f))
            .map(|(f, l)| (f.to_string(), l.to_string()))
            .collect();
        if !code_fonts.iter().any(|(f, _)| *f == s.code_font) {
            code_fonts.push((s.code_font.clone(), s.code_font.clone()));
        }
        let mut ui_fonts: Vec<(String, String)> =
            UI_FONTS.iter().filter(|(f, _)| installed(f)).map(|(f, l)| (f.to_string(), l.to_string())).collect();
        if !ui_fonts.iter().any(|(f, _)| *f == s.ui_font) {
            ui_fonts.push((s.ui_font.clone(), s.ui_font.clone()));
        }
        let code_index = code_fonts.iter().position(|(f, _)| *f == s.code_font).unwrap_or(0);
        let ui_index = ui_fonts.iter().position(|(f, _)| *f == s.ui_font).unwrap_or(0);
        let code_options = code_fonts.iter().enumerate().map(|(i, (_, l))| (i, l.clone())).collect();
        let ui_options = ui_fonts.iter().enumerate().map(|(i, (_, l))| (i, l.clone())).collect();
        vec![
            Self::heading("Theme", &theme),
            shown_row("Theme", Some(&ThemeName::ALL.map(|t| t.label()).join(" ")), || {
                div().grid().grid_cols(3).gap(px(16.)).py(px(12.)).children(cards).into_any_element()
            }),
            Self::row(
                if cfg!(target_os = "macos") {
                    "Match the Mac's light and dark"
                } else {
                    "Match the system's light and dark"
                },
                Some(&if s.match_appearance {
                    crate::i18n::t_with(
                        "Dark: {dark} · Light: {light}. Pick one of each above",
                        &[("dark", s.theme.label()), ("light", s.light_theme.label())],
                    )
                } else if cfg!(target_os = "macos") {
                    crate::i18n::t("A dark theme in dark mode, a light one in light mode, switching as the Mac does")
                        .to_string()
                } else {
                    crate::i18n::t("A dark theme in dark mode, a light one in light mode, switching as the system does")
                        .to_string()
                }),
                Self::toggle("match-appearance", s.match_appearance, &theme, cx, |s| {
                    s.match_appearance = !s.match_appearance;
                    // The theme picked so far stays for its own mode.
                    if s.match_appearance && s.theme.is_light() {
                        s.light_theme = s.theme;
                        s.theme = ThemeName::Null;
                    }
                }),
                &theme,
            ),
            Self::heading("Text", &theme),
            Self::row(
                "Text size",
                Some(&keys_line(
                    "Also",
                    &[&crate::workspace::IncreaseFontSize, &crate::workspace::DecreaseFontSize],
                    cx,
                )),
                size,
                &theme,
            ),
            Self::row(
                "Interface size",
                Some(&crate::i18n::t_with("Menus, tabs and panels, not the code{0}", &[("0", &(keys_line("; also", &[&crate::workspace::ZoomIn, &crate::workspace::ZoomOut], cx)).to_string())])),
                interface_size,
                &theme,
            ),
            Self::row(
                "Interface language",
                Some("Menus, Settings and panels; more come as language packs, in Extensions"),
                {
                    // English, then each language a pack in use brings.
                    let packs: Vec<(String, String)> =
                        crate::extensions::translations().into_iter().map(|(code, name, _)| (code, name)).collect();
                    let current = s
                        .interface_language
                        .as_ref()
                        .and_then(|code| packs.iter().position(|(c, _)| c == code))
                        .map_or(0, |i| i + 1);
                    let mut options = vec![(0, "English".to_string())];
                    options.extend(packs.iter().enumerate().map(|(i, (_, name))| (i + 1, name.clone())));
                    let codes: std::rc::Rc<Vec<String>> = std::rc::Rc::new(packs.into_iter().map(|(c, _)| c).collect());
                    Self::choices("interface-language", options, current, &theme, cx, move |_, picked, cx| {
                        let code = picked.checked_sub(1).and_then(|i| codes.get(i).cloned());
                        settings::update(cx, move |s| s.interface_language = code.clone());
                    })
                },
                &theme,
            ),
            Self::row(
                "Line spacing",
                Some("Room between lines of code"),
                {
                    use crate::settings::LineSpacing;
                    Self::choices(
                        "line-spacing",
                        vec![
                            (LineSpacing::Compact, "Compact".into()),
                            (LineSpacing::Normal, "Normal".into()),
                            (LineSpacing::Relaxed, "Relaxed".into()),
                        ],
                        s.line_spacing,
                        &theme,
                        cx,
                        |_, spacing, cx| settings::update(cx, |s| s.line_spacing = spacing),
                    )
                },
                &theme,
            ),
            Self::row(
                "Line numbers",
                Some("“In code only” hides them in Markdown and text"),
                {
                    use crate::settings::LineNumbers;
                    Self::choices(
                        "line-numbers",
                        vec![
                            (LineNumbers::Shown, "Shown".into()),
                            (LineNumbers::InCode, "In code only".into()),
                            (LineNumbers::Hidden, "Hidden".into()),
                        ],
                        s.line_numbers,
                        &theme,
                        cx,
                        |_, numbers, cx| settings::update(cx, |s| s.line_numbers = numbers),
                    )
                },
                &theme,
            ),
            Self::row(
                "Relative line numbers",
                Some("Counted from the cursor's line, as a count before a move goes (Vim's 5j)"),
                Self::toggle("relative-numbers", s.relative_line_numbers, &theme, cx, |s| {
                    s.relative_line_numbers = !s.relative_line_numbers
                }),
                &theme,
            ),
            Self::row(
                "Spaces and tabs",
                Some("Shown as faint dots and dashes; at line ends, where they're left by mistake"),
                {
                    use crate::settings::ShowWhitespace;
                    Self::choices(
                        "whitespace",
                        vec![
                            (ShowWhitespace::Selection, "In the selection".into()),
                            (ShowWhitespace::Trailing, "At line ends".into()),
                            (ShowWhitespace::All, "Always".into()),
                        ],
                        s.whitespace,
                        &theme,
                        cx,
                        |_, shown, cx| settings::update(cx, |s| s.whitespace = shown),
                    )
                },
                &theme,
            ),
            Self::stacked_row(
                "Code font",
                Some("Five come with Null; fonts you install show up here too"),
                Self::choices("code-font", code_options, code_index, &theme, cx, move |_, i, cx| {
                    let font = code_fonts[i].0.clone();
                    settings::update(cx, |s| s.code_font = font);
                }),
                &theme,
            ),
            Self::row(
                "Interface font",
                None,
                Self::choices("ui-font", ui_options, ui_index, &theme, cx, move |_, i, cx| {
                    let font = ui_fonts[i].0.clone();
                    settings::update(cx, |s| s.ui_font = font);
                }),
                &theme,
            ),
            Self::row(
                "Ligatures",
                Some(
                    "Draws -> and != as single symbols in code, with fonts that have them (JetBrains Mono, Fira Code, Cascadia Code)",
                ),
                Self::toggle("ligatures", s.ligatures, &theme, cx, |s| s.ligatures = !s.ligatures),
                &theme,
            ),
            Self::heading("Window", &theme),
            Self::row(
                "Preview tabs",
                Some("A file opened with one click replaces the last one, until you edit or double-click it"),
                Self::toggle("preview-tabs", s.preview_tabs, &theme, cx, |s| s.preview_tabs = !s.preview_tabs),
                &theme,
            ),
            Self::row(
                "Ask before moving to the Trash",
                Some("Off once “Don't ask again” is ticked in the question; the Trash still keeps them"),
                Self::toggle("confirm-trash", s.confirm_trash, &theme, cx, |s| s.confirm_trash = !s.confirm_trash),
                &theme,
            ),
            Self::row(
                "Show the sidebar",
                Some(&keys_line("Shown and hidden with", &[&crate::workspace::ToggleSidebar], cx)),
                Self::toggle("sidebar", s.sidebar_visible, &theme, cx, |s| s.sidebar_visible = !s.sidebar_visible),
                &theme,
            ),
            Self::row(
                "Fade bars while typing",
                Some("Dims the title bar, sidebar and status bar so only the code stands out"),
                Self::toggle("fade", s.fade_bars_while_typing, &theme, cx, |s| {
                    s.fade_bars_while_typing = !s.fade_bars_while_typing
                }),
                &theme,
            ),
            Self::row(
                "Tell me when a new version is out",
                Some(
                    "Once a day Null asks GitHub for its latest version; nothing about you is sent, and nothing is installed until you click Update",
                ),
                Self::toggle("updates", s.check_for_updates, &theme, cx, |s| {
                    s.check_for_updates = !s.check_for_updates
                }),
                &theme,
            ),
        ]
        .into_iter()
        .chain(self.trusted_folders(&theme, cx))
        .collect()
    }

    /// The folders trusted to run their own code, each to stop trusting.
    fn trusted_folders(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![
            Self::heading("Folders you trust", theme),
            div()
                .pt(px(6.))
                .text_size(px(ui::T_SM))
                .text_color(theme.muted)
                .child(crate::i18n::t("Their language servers, Python environments and project settings run. A folder opened for the first time opens in Safe mode until you trust it from the status bar."))
                .into_any_element(),
        ];
        let folders = crate::trust::folders();
        // (Found searching for "trust" or "safe mode" too, not only by their names.)
        let words = "folders you trust, safe mode";
        if folders.is_empty() {
            rows.push(shown_row("No folder trusted yet", Some(words), || {
                Self::row_now("No folder trusted yet", None, div(), theme)
            }));
        }
        // (Kept with links followed: the home folder too, to find it at their start.)
        let homes: Vec<PathBuf> = crate::tools::home_dir()
            .into_iter()
            .flat_map(|h| [dunce::canonicalize(&h).ok(), Some(h)])
            .flatten()
            .collect();
        for (i, folder) in folders.into_iter().enumerate() {
            let name =
                folder.file_name().map_or_else(|| folder.display().to_string(), |n| n.to_string_lossy().into_owned());
            let shown = match homes.iter().find_map(|home| folder.strip_prefix(home).ok()) {
                Some(rest) => Path::new("~").join(rest).display().to_string(),
                None => folder.display().to_string(),
            };
            let control = Self::button(("distrust", i), "Stop Trusting", theme).active(|s| s.opacity(0.7)).on_click(
                cx.listener(move |_, _: &ClickEvent, _, cx| {
                    crate::trust::distrust(&folder);
                    crate::trust::changed(cx);
                    cx.notify();
                }),
            );
            rows.push(shown_row(&name, Some(&format!("{shown} {words}")), || {
                Self::row_now(&name, Some(&shown), control, theme)
            }));
        }
        rows
    }
}
