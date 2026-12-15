//! A row drawn (its mark, its words, what's at its end), a message instead of rows, and the hint at the end of the field.

use super::*;

impl Palette {
    /// The control at the right of a quick setting, showing its current value.
    fn quick_control(&self, quick: Quick, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // Its arrows (or − +) step it, as ← → do; a click there isn't a click on the row.
        let step = |label: &'static str, by: isize, cx: &mut Context<Self>| {
            let theme = cx.global::<Theme>();
            div()
                .id(SharedString::from(format!("quick-{}-{by}", quick.label())))
                .cursor_pointer()
                .child(ui::key_cap(label, theme))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.adjust_quick(quick, by, cx);
                }))
        };
        let (less, more) = match quick {
            Quick::TextSize => (Some(step("−", -1, cx)), Some(step("+", 1, cx))),
            Quick::Theme | Quick::LineSpacing => (Some(step("←", -1, cx)), Some(step("→", 1, cx))),
            _ => (None, None),
        };
        let theme = cx.global::<Theme>();
        let settings = cx.global::<Settings>();
        let keys = |action: &dyn Action| {
            window.highest_precedence_binding_for_action(action).map(|b| format_keys(&b)).map(|k| ui::key_cap(k, theme))
        };
        let switch = |on: bool| ui::switch(on, theme);
        let row = div().flex().items_center().gap(px(8.));
        match quick {
            // Six are too many to show at once: the current one, and ←→ for the others.
            Quick::Theme => row
                .text_size(px(ui::T_SM))
                .children(less)
                .child(div().min_w(px(64.)).text_center().text_color(theme.foreground).child(settings.theme.label()))
                .children(more)
                .into_any_element(),
            Quick::TextSize => row
                .text_size(px(ui::T_SM))
                .children(less)
                .child(
                    div()
                        .w(px(26.))
                        .text_center()
                        .text_color(theme.foreground)
                        .child(format!("{}", settings.font_size)),
                )
                .children(more)
                .into_any_element(),
            Quick::LineSpacing => row
                .text_size(px(ui::T_SM))
                .children(less)
                .child(
                    div()
                        .min_w(px(64.))
                        .text_center()
                        .text_color(theme.foreground)
                        .child(crate::i18n::t(settings.line_spacing.label())),
                )
                .children(more)
                .into_any_element(),
            Quick::AllSettings => row.children(keys(&crate::workspace::OpenSettings)).into_any_element(),
            _ => {
                let on = match quick {
                    Quick::Wrap if self.prose_here => settings.wrap_prose,
                    Quick::Wrap => settings.word_wrap_for(self.language_here),
                    Quick::Sidebar => settings.sidebar_visible,
                    Quick::Terminal => self.terminal_open,
                    Quick::Suggestions => settings.autocomplete_for(self.language_here),
                    Quick::Fade => settings.fade_bars_while_typing,
                    Quick::Ai => settings.ai.enabled,
                    _ => false,
                };
                row.children(keys(quick.action(settings).as_ref())).child(switch(on)).into_any_element()
            }
        }
    }

    pub(super) fn render_row(&self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>();
        let row = &self.rows[ix];
        let selected = ix == self.selected;
        let highlight =
            HighlightStyle { color: Some(theme.caret), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let highlights_in = |text: &str, offset: usize| -> Vec<(Range<usize>, HighlightStyle)> {
            row.highlights
                .iter()
                .filter_map(|&b| {
                    let b = b.checked_sub(offset)?;
                    let len = text.get(b..)?.chars().next()?.len_utf8();
                    Some((b..b + len, highlight))
                })
                .collect()
        };
        let dim = theme.muted;
        let accent = if selected { theme.caret } else { theme.faint };
        let file_marker = |path: &Path| crate::file_icons::marker(path, accent);
        let (marker, label, right): (AnyElement, AnyElement, Option<AnyElement>) = match row.item {
            Item::Command(i) => {
                let command = &self.commands[i];
                let label = command.label.to_string();
                let marked = highlights_in(&label, 0);
                let right = div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(row.show_category, |d| {
                        d.child(div().text_color(dim).child(crate::i18n::t(command.category.label())))
                    })
                    .children(command.keys.clone().map(|k| ui::key_cap(k, theme)));
                (
                    div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                    StyledText::new(label).with_highlights(marked).into_any_element(),
                    Some(right.into_any_element()),
                )
            }
            Item::Feature(i) => {
                let feature = &crate::features::ALL[i];
                let label = crate::i18n::t(feature.label);
                let marked = highlights_in(&label, 0);
                let keys = shortcut((feature.action)().as_ref(), cx);
                let right = div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().truncate().text_color(dim).child(if row.show_category {
                        format!("{} · {}", crate::i18n::t(feature.group), crate::i18n::t(feature.hint))
                    } else {
                        crate::i18n::t(feature.hint).to_string()
                    }))
                    .children(keys.map(|k| ui::key_cap(k, theme)));
                (
                    div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                    StyledText::new(label).with_highlights(marked).into_any_element(),
                    Some(right.into_any_element()),
                )
            }
            Item::Quick(quick) => {
                let label = crate::i18n::t(quick.label()).to_string();
                let marked = highlights_in(&label, 0);
                // Its control says what it is: no marker needed.
                (
                    div().into_any_element(),
                    StyledText::new(label).with_highlights(marked).into_any_element(),
                    Some(self.quick_control(quick, window, cx)),
                )
            }
            Item::File(_) | Item::RecentFile(_) => {
                let file = match row.item {
                    Item::File(i) => &self.files[i],
                    Item::RecentFile(i) => &self.recent_files[i],
                    _ => unreachable!(),
                };
                let name = file.relative[file.name_start..].to_string();
                let marked = highlights_in(&name, file.name_start);
                let folder = file.relative[..file.name_start].trim_end_matches(['/', '\\']).to_string();
                (
                    file_marker(&file.path),
                    StyledText::new(name).with_highlights(marked).into_any_element(),
                    (!folder.is_empty()).then(|| div().text_color(dim).child(folder).into_any_element()),
                )
            }
            Item::Line(line) => (
                div().text_size(px(ui::T_MD)).text_color(accent).child(":").into_any_element(),
                div()
                    .child(crate::i18n::t_with("Go to line {line}", &[("line", &line.to_string())]))
                    .into_any_element(),
                None,
            ),
            Item::Branch(i) => {
                let branch = &self.branches[i];
                let marked = highlights_in(&branch.name, 0);
                let note = if branch.current {
                    "current".to_string()
                } else if branch.remote {
                    format!("remote · {}", branch.when)
                } else {
                    branch.when.clone()
                };
                let dot = if branch.current { theme.caret } else { accent };
                (
                    div().size(px(5.)).rounded_full().bg(dot).into_any_element(),
                    div()
                        .when(branch.remote, |d| d.text_color(dim))
                        .child(StyledText::new(branch.name.clone()).with_highlights(marked))
                        .into_any_element(),
                    Some(div().text_color(dim).child(note).into_any_element()),
                )
            }
            Item::RunTask(i) => {
                let task = &self.tasks[i];
                (
                    div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                    div()
                        .code_font(cx)
                        .text_size(px(ui::T_MD))
                        .child(StyledText::new(task.label.clone()).with_highlights(highlights_in(&task.label, 0)))
                        .into_any_element(),
                    Some(div().text_color(dim).child(task.source).into_any_element()),
                )
            }
            Item::Project(i) => {
                let path = &self.projects[i];
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let marked = highlights_in(&name, 0);
                let home = crate::tools::home_dir();
                let place = match home.as_ref().and_then(|h| path.parent()?.strip_prefix(h).ok()) {
                    Some(rest) => Path::new("~").join(rest).display().to_string(),
                    None => path.parent().map(crate::remote::shown).unwrap_or_default(),
                };
                (
                    // (A folder: no language.)
                    file_marker(Path::new("")),
                    StyledText::new(name).with_highlights(marked).into_any_element(),
                    Some(div().text_color(dim).child(place).into_any_element()),
                )
            }
            Item::Server(i) => (
                div().text_size(px(ui::T_MD)).text_color(dim).child("›").into_any_element(),
                StyledText::new(self.servers[i].clone())
                    .with_highlights(highlights_in(&self.servers[i], 0))
                    .into_any_element(),
                None,
            ),
            Item::ServerTyped => (
                div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                div().child(crate::i18n::t_with("Connect to {0}", &[("0", (self.query.trim()))])).into_any_element(),
                Some(div().text_color(dim).child("with your SSH keys").into_any_element()),
            ),
            Item::RunTyped => (
                div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                div().code_font(cx).text_size(px(ui::T_MD)).child(self.query.clone()).into_any_element(),
                Some(div().text_color(dim).child("in the terminal").into_any_element()),
            ),
            Item::SearchSettings => (
                div().text_size(px(ui::T_MD)).text_color(dim).child("›").into_any_element(),
                div()
                    .text_color(dim)
                    .child(crate::i18n::t_with("Search Settings for “{0}”", &[("0", &self.query.to_string())]))
                    .into_any_element(),
                crate::palette::shortcut(&crate::workspace::OpenSettings, cx)
                    .map(|keys| div().text_color(dim).child(keys).into_any_element()),
            ),
            Item::NewFile => {
                let name = self.inside_project(&split_place(&self.query).0);
                let logo = crate::file_icons::for_path(Path::new(&name))
                    .map(|logo| gpui::svg().path(logo).size(px(12.)).text_color(dim).into_any_element());
                (
                    logo.unwrap_or_else(|| {
                        div().text_size(px(ui::T_MD)).text_color(accent).child("+").into_any_element()
                    }),
                    div().child(crate::i18n::t_with("Create {name}", &[("name", name.trim())])).into_any_element(),
                    Some(div().text_color(dim).child(crate::i18n::t("written when you save")).into_any_element()),
                )
            }
            Item::NewBranch => {
                let from = self.branches.iter().find(|b| b.current).map(|b| format!("from {}", b.name));
                (
                    div().text_size(px(ui::T_MD)).text_color(accent).child("+").into_any_element(),
                    div()
                        .child(crate::i18n::t_with(
                            "Create branch “{0}”",
                            &[("0", &(crate::git::branch_name(&self.query)).to_string())],
                        ))
                        .into_any_element(),
                    from.map(|f| div().text_color(dim).child(f).into_any_element()),
                )
            }
            Item::Location(i) => {
                let location = &self.locations[i];
                let color = match location.kind {
                    LocationKind::Error => theme.error,
                    LocationKind::Warning => theme.warning,
                    LocationKind::Reference
                    | LocationKind::Symbol(_)
                    | LocationKind::FileChange(..)
                    | LocationKind::Commit
                    | LocationKind::Notice => accent,
                };
                if let LocationKind::FileChange(kind, added, removed) = location.kind {
                    use crate::ai::task::ChangeKind;
                    let text = StyledText::new(location.text.clone()).with_highlights(highlights_in(&location.text, 0));
                    let (dot, place) = match kind {
                        // (A file that isn't text has no lines to count.)
                        ChangeKind::Added if added == NOT_TEXT => (theme.git_added, "new · not text".to_string()),
                        ChangeKind::Changed if added == NOT_TEXT => (theme.git_modified, "not text".to_string()),
                        ChangeKind::Added => (theme.git_added, format!("new · +{added}")),
                        ChangeKind::Changed => (theme.git_modified, format!("+{added} −{removed}")),
                        ChangeKind::Deleted => (theme.git_deleted, ui::key_words("deleted · ↵ restores it")),
                    };
                    (
                        div().size(px(5.)).rounded_full().bg(dot).into_any_element(),
                        div().child(text).into_any_element(),
                        Some(div().text_color(dim).child(place).into_any_element()),
                    )
                } else if matches!(location.kind, LocationKind::Commit | LocationKind::Notice) {
                    // The subject, then who and when, faint.
                    let (subject, detail) = location.text.split_once('\t').unwrap_or((&location.text, ""));
                    let marked: Vec<_> =
                        highlights_in(&location.text, 0).into_iter().filter(|(r, _)| r.end <= subject.len()).collect();
                    (
                        div().size(px(5.)).rounded_full().bg(color).into_any_element(),
                        div().child(StyledText::new(subject.to_string()).with_highlights(marked)).into_any_element(),
                        Some(div().text_color(dim).child(detail.to_string()).into_any_element()),
                    )
                } else if let LocationKind::Symbol(kind) = location.kind {
                    // The name in the code font, the word that defines it beside it, faint.
                    let text = StyledText::new(location.text.clone()).with_highlights(highlights_in(&location.text, 0));
                    let place = if self.in_file {
                        format!("{}", location.position.line + 1)
                    } else {
                        let file = self.roots.display(&location.path);
                        format!("{file}:{}", location.position.line + 1)
                    };
                    (
                        div().size(px(5.)).rounded_full().bg(color).into_any_element(),
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .child(div().code_font(cx).text_size(px(ui::T_MD)).child(text))
                            .child(div().text_size(px(ui::T_SM)).text_color(dim).child(kind))
                            .into_any_element(),
                        Some(div().text_color(dim).child(place).into_any_element()),
                    )
                } else {
                    let file = self.roots.display(&location.path);
                    let marked = highlights_in(&location.text, 0);
                    let text = StyledText::new(location.text.clone()).with_highlights(marked);
                    // Code shows in the code font; a problem's message in the interface one.
                    let label = if location.kind == LocationKind::Reference {
                        div().code_font(cx).text_size(px(ui::T_MD)).child(text)
                    } else {
                        div().child(text)
                    };
                    (
                        div().size(px(5.)).rounded_full().bg(color).into_any_element(),
                        label.into_any_element(),
                        Some(
                            div()
                                .text_color(dim)
                                .child(format!("{file}:{}", location.position.line + 1))
                                .into_any_element(),
                        ),
                    )
                }
            }
        };
        self.render_row_parts(ix, marker, label, right, cx)
    }

    /// A row's frame around its marker, label and what's on the right.
    fn render_row_parts(
        &self,
        ix: usize,
        marker: AnyElement,
        label: AnyElement,
        right: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>();
        let row = &self.rows[ix];
        let selected = ix == self.selected;
        let last_part = row.item == Item::Quick(Quick::AllSettings);
        // (All settings right under "Everything…" shares its line.)
        let after_everything = last_part && ix > 0 && self.rows[ix - 1].separated;
        let separated = (last_part && !after_everything) || row.separated;
        div()
            .id(ix)
            .debug_selector(|| format!("palette-row {ix}"))
            .flex_none()
            .when(separated, |d| d.mt(px(5.)).pt(px(5.)).border_t_1().border_color(theme.hairline))
            .children(row.heading.clone().map(|heading| {
                div()
                    .when(ix > 0, |d| d.mt(px(8.)))
                    .px(px(14.))
                    .pb(px(3.))
                    .text_size(px(ui::T_SM))
                    .text_color(theme.faint)
                    .child(heading)
            }))
            .child(
                div()
                    .h(px(ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(14.))
                    .rounded(px(ui::R_ROW_LG))
                    .text_size(px(ui::T_LG))
                    .cursor_pointer()
                    .text_color(if last_part || row.separated { theme.muted } else { theme.foreground })
                    .when(selected, |r| r.bg(theme.accent_soft))
                    .child(div().w(px(12.)).flex().justify_center().child(marker))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    // Paths and keys give way before the name does.
                    .children(right.map(|r| {
                        div().flex_shrink().min_w_0().max_w(relative(0.45)).truncate().text_size(px(ui::T_SM)).child(r)
                    })),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                // Only a real move takes over from the keyboard, not a pointer resting there
                // or a twitch of the trackpad.
                let anchor = *this.pointer_anchor.get_or_insert(event.position);
                let moved = (event.position.x - anchor.x).abs() + (event.position.y - anchor.y).abs();
                if moved > gpui::px(4.) && this.selected != ix {
                    this.selected = ix;
                    cx.notify();
                }
            }))
            .active(|s| s.opacity(0.7))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.confirm_at(ix, cx)))
            .into_any_element()
    }

    /// The one line shown when there's no list: going to a line, asking, or nothing found.
    pub(super) fn render_message(&self, text: String, active: bool, cx: &App) -> AnyElement {
        let theme = cx.global::<Theme>();
        div()
            .p(px(6.))
            .child(
                div()
                    .h(px(ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .rounded(px(ui::R_ROW_LG))
                    .when(active, |d| d.bg(theme.accent_soft))
                    .text_size(px(ui::T_LG))
                    .text_color(if active { theme.foreground } else { theme.muted })
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(text)),
            )
            .into_any_element()
    }

    /// What Enter does right now, shown at the end of the field.
    pub(super) fn hint(&self) -> &'static str {
        match self.kind {
            // Picking a file to compare with (its title says so).
            PaletteKind::Files if self.title.is_some() => "↵ compare",
            PaletteKind::Files if split_place(&self.query).1.is_some() => "↵ open there",
            PaletteKind::Files if self.selected_item() == Some(Item::NewFile) => "↵ create",
            PaletteKind::Files => "↵ open",
            PaletteKind::Tabs => "↵ show",
            // (Notices are copied, not gone to.)
            PaletteKind::Locations if self.locations.first().is_some_and(|l| l.kind == LocationKind::Notice) => {
                "↵ copy"
            }
            PaletteKind::Line | PaletteKind::Locations => "↵ go",
            PaletteKind::Task => "↵ start · ⇧↵ new line",
            PaletteKind::Path(_) => "↵ choose",
            PaletteKind::Server => "↵ connect",
            PaletteKind::Ex => "↵ run",
            PaletteKind::Run | PaletteKind::Features => "↵ run",
            PaletteKind::Projects if cfg!(target_os = "macos") => "↵ open · ⌘↵ new window · ⌘⌫ off the list",
            PaletteKind::Projects => "↵ open · Ctrl+↵ new window · Ctrl+⌫ off the list",
            PaletteKind::Branch => match self.selected_item() {
                Some(Item::NewBranch) => "↵ create",
                _ => "↵ switch",
            },
            PaletteKind::Quick | PaletteKind::Commands => match self.selected_item() {
                Some(Item::Quick(q)) if q.is_choice() => "←→ change",
                Some(Item::Quick(Quick::AllSettings)) | Some(Item::Command(_)) => "↵ run",
                Some(Item::Quick(_)) => "↵ switch",
                _ => "",
            },
        }
    }
}
