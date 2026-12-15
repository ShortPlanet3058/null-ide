//! The settings drawn: their sections, the one shown, and search.

use super::*;

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (The catalog, asked for the first time Extensions shows.)
        if self.section == Section::Extensions {
            self.load_catalog(cx);
        }
        // The provider can change elsewhere (the palette); keep the fields in step.
        let ai = &cx.global::<Settings>().ai;
        if ai.provider != self.fields_for || ai.suggestion_provider() != self.suggestions_for {
            self.fill_provider_fields(cx);
        }
        let theme = cx.global::<Theme>().clone();
        let query = self.search.read(cx).text().trim().to_lowercase();
        let words: Vec<String> = query.split_whitespace().map(str::to_string).collect();
        let searching = !words.is_empty();
        let content = if searching {
            self.search_results(words, window, cx)
        } else {
            self.section_rows(self.section, window, cx)
        };
        let current = (!searching).then_some(self.section);
        let sidebar = div()
            .w(px(190.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(12.))
            .border_r_1()
            .border_color(theme.hairline)
            .child(
                div()
                    .px(px(10.))
                    .pt(px(6.))
                    .pb(px(14.))
                    .text_size(px(ui::T_XL))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(crate::i18n::t("Settings")),
            )
            // Typing as soon as Settings opens searches it.
            .child(ui::field(&theme).mx(px(2.)).mb(px(10.)).child(self.search.clone()))
            .children(Section::ALL.into_iter().map(|section| {
                let active = Some(section) == current;
                by_keys(div().id(section.label()), &theme)
                    .on_action(cx.listener(move |this, _: &Activate, _, cx| {
                        this.section = section;
                        this.stop_recording(cx);
                        this.search.update(cx, |search, cx| search.set_text("", cx));
                        cx.notify();
                    }))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(ui::R_CONTROL))
                    .text_size(px(ui::T_LG))
                    .cursor_pointer()
                    .when(active, |d| d.bg(ui::picked_on_raised(&theme)).text_color(theme.foreground))
                    .when(!active, |d| {
                        d.text_color(theme.muted)
                            .hover(|d| d.bg(ui::hover_on_raised(&theme)).text_color(theme.foreground))
                    })
                    .child(crate::i18n::t(section.label()))
                    .active(|s| s.opacity(0.7))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.section = section;
                        this.stop_recording(cx);
                        this.search.update(cx, |search, cx| search.set_text("", cx));
                        cx.notify();
                    }))
            }))
            .child(div().flex_1())
            .child({
                // Settings of the project's own, over these: how many, and where to change them.
                let set_here = crate::settings::project_keys().len();
                let label = match set_here {
                    0 => crate::i18n::t("For this project…").to_string(),
                    1 => "1 project setting…".to_string(),
                    n => crate::i18n::t_with("{n} project settings…", &[("n", &n.to_string())]),
                };
                div()
                    .id("project-json")
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(ui::R_CONTROL))
                    .text_size(px(ui::T_SM))
                    .text_color(theme.muted)
                    .cursor_pointer()
                    .hover(|d| d.text_color(theme.foreground))
                    .child(label)
                    .active(|s| s.opacity(0.7))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.emit(SettingsPanelEvent::Run(Box::new(crate::workspace::OpenProjectSettings)))
                    }))
            })
            .child(
                div()
                    .id("edit-json")
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(ui::R_CONTROL))
                    .text_size(px(ui::T_SM))
                    .text_color(theme.muted)
                    .cursor_pointer()
                    .hover(|d| d.text_color(theme.foreground))
                    .child(crate::i18n::t("Edit as JSON…"))
                    .active(|s| s.opacity(0.7))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.emit(SettingsPanelEvent::Run(Box::new(crate::workspace::OpenSettingsFile)))
                    })),
            );
        div()
            .key_context("SettingsPanel")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::close))
            .on_action(|_: &NextControl, window, _| window.focus_next())
            .on_action(|_: &PreviousControl, window, _| window.focus_prev())
            // Clicks inside shouldn't reach the backdrop, which closes it.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(780.))
            .h(px(560.))
            // Short windows: it shrinks and scrolls rather than losing its bottom.
            .max_h(gpui::relative(0.86))
            .max_w_full()
            .flex()
            .overflow_hidden()
            .rounded(px(ui::R_MODAL))
            .border_1()
            .border_color(theme.hairline)
            .bg(theme.raised)
            .shadow_lg()
            .child(sidebar)
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .px(px(28.))
                    .pb(px(24.))
                    .flex()
                    .flex_col()
                    .children(content),
            )
    }
}
