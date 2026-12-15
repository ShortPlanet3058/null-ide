//! The settings' controls: rows, switches, choices, buttons and headings.

use super::*;

impl SettingsPanel {
    /// A setting: its name and a line of explanation on the left, the control on the right.
    pub(super) fn row(title: &str, detail: Option<&str>, control: impl IntoElement, theme: &Theme) -> AnyElement {
        shown_row(title, detail, || Self::row_now(title, detail, control, theme))
    }

    pub(super) fn row_now(title: &str, detail: Option<&str>, control: impl IntoElement, theme: &Theme) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(24.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme.hairline)
            .child(
                // The words keep a readable width whatever the control beside them.
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .flex_1()
                    .min_w(px(200.))
                    .child(
                        div()
                            .text_size(px(ui::T_LG))
                            .text_color(theme.foreground)
                            .child(crate::i18n::t(title.to_string())),
                    )
                    .children(detail.map(|d| {
                        div().text_size(px(ui::T_SM)).text_color(theme.muted).child(crate::i18n::t(d.to_string()))
                    })),
            )
            .child(div().flex_shrink_0().max_w(gpui::relative(0.6)).child(control))
            .into_any_element()
    }

    /// A row whose control needs the width (a model field and its suggestions): the
    /// words above, the control under them, full width.
    pub(super) fn stacked_row(
        title: &str,
        detail: Option<&str>,
        control: impl IntoElement,
        theme: &Theme,
    ) -> AnyElement {
        shown_row(title, detail, || Self::stacked_row_now(title, detail, control, theme))
    }

    fn stacked_row_now(title: &str, detail: Option<&str>, control: impl IntoElement, theme: &Theme) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme.hairline)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(ui::T_LG))
                            .text_color(theme.foreground)
                            .child(crate::i18n::t(title.to_string())),
                    )
                    .children(detail.map(|d| {
                        div().text_size(px(ui::T_SM)).text_color(theme.muted).child(crate::i18n::t(d.to_string()))
                    })),
            )
            .child(control)
            .into_any_element()
    }

    /// A text field as wide as its row.
    pub(super) fn wide_field(input: &Entity<TextInput>, theme: &Theme) -> AnyElement {
        ui::field(theme).w_full().child(div().w_full().overflow_hidden().child(input.clone())).into_any_element()
    }

    pub(super) fn toggle(
        id: &'static str,
        on: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Settings) + 'static,
    ) -> AnyElement {
        let change = std::rc::Rc::new(change);
        let by_key = change.clone();
        by_keys(div().id(id), theme)
            .debug_selector(|| format!("toggle {id}"))
            .cursor_pointer()
            .p(px(1.))
            .child(ui::switch(on, theme))
            .active(|s| s.opacity(0.7))
            .on_action(cx.listener(move |_, _: &Activate, _, cx| settings::update(cx, &*by_key)))
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| settings::update(cx, &*change)))
            .into_any_element()
    }

    /// A row of choices, the current one lit.
    pub(super) fn choices<T: Copy + PartialEq + 'static>(
        id: &'static str,
        options: Vec<(T, String)>,
        current: T,
        theme: &Theme,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, T, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        // With the keys: ← → (or Space) pick the one before or after.
        let values: Vec<T> = options.iter().map(|(v, _)| *v).collect();
        let at = values.iter().position(|v| *v == current).unwrap_or(0);
        let step = {
            let pick = pick.clone();
            move |this: &mut Self, by: isize, cx: &mut Context<Self>| {
                let n = values.len() as isize;
                if n > 0 {
                    pick(this, values[(at as isize + by).rem_euclid(n) as usize], cx);
                }
            }
        };
        let (back, on) = (step.clone(), step.clone());
        by_keys(ui::segmented(theme).id((id, usize::MAX)), theme)
            .on_action(cx.listener(move |this, _: &PickPrevious, _, cx| back(this, -1, cx)))
            .on_action(cx.listener(move |this, _: &PickNext, _, cx| on(this, 1, cx)))
            .on_action(cx.listener(move |this, _: &Activate, _, cx| step(this, 1, cx)))
            .flex_wrap()
            .children(options.into_iter().enumerate().map(|(i, (value, label))| {
                let active = value == current;
                let pick = pick.clone();
                ui::segment(active, theme)
                    .id((id, i))
                    .cursor_pointer()
                    .when(!active, |d| d.hover(|d| d.text_color(theme.foreground)))
                    .child(crate::i18n::t(label))
                    .active(|s| s.opacity(0.7))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| pick(this, value, cx)))
            }))
            .into_any_element()
    }

    pub(super) fn button(id: impl Into<gpui::ElementId>, label: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        ui::button(id, label.to_string(), theme)
    }

    pub(super) fn heading(text: &str, theme: &Theme) -> AnyElement {
        ui::section_heading(text, theme).pt(px(20.)).pb(px(4.)).into_any_element()
    }

    // ---------- sections ----------
}
