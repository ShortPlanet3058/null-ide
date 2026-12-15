//! The palette drawn: its field, then its rows.

use super::*;

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = (self.opened_at.elapsed().as_secs_f32() / APPEAR.as_secs_f32()).min(1.);
        if t < 1. {
            window.request_animation_frame();
        }
        let eased = 1. - (1. - t).powi(3);
        let list = match self.kind {
            PaletteKind::Ex => Some(self.render_message(
                "w save · q close · wq · wa · qa · 42 line · s/a/b/ this line · %s/a/b/g every line".into(),
                false,
                cx,
            )),
            PaletteKind::Line => {
                let text = match (self.line_target(), self.line_count) {
                    (Some(n), Some(total)) if n > total => crate::i18n::t_with(
                        "Line {n} (the file has {total})",
                        &[("n", &n.to_string()), ("total", &total.to_string())],
                    ),
                    (Some(n), _) => crate::i18n::t_with("Line {n}", &[("n", &n.to_string())]),
                    (None, Some(total)) => {
                        crate::i18n::t_with("A line number, 1 to {total}", &[("total", &total.to_string())])
                    }
                    (None, None) => "A line number".to_string(),
                };
                Some(self.render_message(text, self.line_target().is_some(), cx))
            }
            PaletteKind::Task => {
                let text = match &self.title {
                    Some(who) => crate::i18n::t_with(
                        "{who} changes the files; you review every change before it stays",
                        &[("who", &who.to_string())],
                    ),
                    None => "You review every change before it stays".into(),
                };
                Some(self.render_message(text, false, cx))
            }
            _ if self.rows.is_empty() => {
                let text = match self.kind {
                    PaletteKind::Files if !self.files_loaded => "Looking for files…".to_string(),
                    PaletteKind::Files if self.query.is_empty() => "No files in this folder".to_string(),
                    PaletteKind::Files => crate::i18n::t_with("No file named “{0}”", &[("0", &self.query.to_string())]),
                    PaletteKind::Locations if self.locations.is_empty() => crate::i18n::t_with(
                        "Nothing in {0}",
                        &[("0", &(self.title.as_deref().unwrap_or("this list").to_lowercase()).to_string())],
                    ),
                    PaletteKind::Locations if self.query.is_empty() => crate::i18n::t_with(
                        "Type a name: {0} functions, types and constants",
                        &[("0", &(self.locations.len()).to_string())],
                    ),
                    _ => crate::i18n::t_with("Nothing called “{0}”", &[("0", &self.query.to_string())]),
                };
                Some(self.render_message(text, false, cx))
            }
            _ => {
                let rows: Vec<AnyElement> = (0..self.rows.len()).map(|i| self.render_row(i, window, cx)).collect();
                // As tall as the window leaves room for (⌘K's parts all in sight), within bounds.
                let room = f32::from(window.viewport_size().height) / ui::zoomed(1., cx) - 200.;
                let height = room.clamp(LIST_HEIGHT.min(room.max(160.)), 640.);
                Some(
                    div()
                        .id("palette-results")
                        .max_h(px(height))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .children(rows)
                        .into_any_element(),
                )
            }
        };
        let hint = ui::key_words(&crate::i18n::t(self.hint()));
        let mut context = KeyContext::new_with_defaults();
        context.add("Palette");
        if matches!(self.selected_item(), Some(Item::Quick(q)) if q.is_choice()) {
            context.add("adjusting");
        }
        if self.kind == PaletteKind::Projects {
            context.add("projects");
        }
        let theme = cx.global::<Theme>();
        div()
            .key_context(context)
            // Clicks inside the palette shouldn't reach the backdrop, which closes it.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::confirm_aside))
            .on_action(cx.listener(Self::forget_project))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::adjust_left))
            .on_action(cx.listener(Self::adjust_right))
            .w(px(600.))
            .max_w_full()
            .mt(px(-8. * (1. - eased)))
            .opacity(eased)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(ui::R_MODAL))
            .border_1()
            .border_color(theme.hairline)
            .bg(theme.raised)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    // (A task's lines: the hint stays by the first.)
                    .when(self.kind == PaletteKind::Task, |d| d.items_start())
                    .when(self.kind != PaletteKind::Task, |d| d.items_center())
                    .gap(px(12.))
                    .px(px(20.))
                    .py(px(14.))
                    .text_size(px(ui::T_XL))
                    .line_height(px(24.))
                    .child(div().flex_1().min_w_0().child(self.input.clone()))
                    .child(div().flex_none().text_size(px(ui::T_SM)).text_color(theme.muted).child(hint)),
            )
            .children(list.map(|l| div().border_t_1().border_color(theme.hairline).child(l)))
    }
}
