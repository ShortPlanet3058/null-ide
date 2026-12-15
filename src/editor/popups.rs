//! The completion list and the hover card, drawn.

use super::*;

impl Editor {
    /// The list of suggestions from the language server, kept quiet: names line up
    /// under the word being typed, the typed letters stand out, a dot gives the kind, and
    /// only the selected row shows its details.
    pub(super) fn render_completions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const ROW: f32 = ui::ROW_SM;
        const ROWS: usize = 6;
        const PAD: f32 = 4.;
        const DOT_COLUMN: f32 = 18.;
        let menu = self.completion.as_ref()?;
        let bounds = self.caret_bounds(menu.word_start().min(self.selection.head))?;
        let theme = cx.global::<Theme>();
        let rows = (0..menu.shown.len()).map(|ix| {
            let suggestion = menu.suggestion(ix);
            let selected = ix == menu.selected;
            let typed = HighlightStyle { color: Some(theme.foreground), ..Default::default() };
            let label =
                StyledText::new(suggestion.label.clone()).with_highlights(menu.shown[ix].1.iter().filter_map(|&b| {
                    let len = suggestion.label.get(b..)?.chars().next()?.len_utf8();
                    Some((b..b + len, typed))
                }));
            div()
                .id(ix)
                .h(px(ROW))
                .flex()
                .items_center()
                .pr(px(10.))
                .rounded(px(ui::R_ROW))
                .cursor_pointer()
                .when(selected, |row| row.bg(theme.accent_soft))
                .when(!selected, |row| row.hover(|r| r.bg(ui::hover_on_raised(theme))))
                .child(
                    div()
                        .w(px(DOT_COLUMN))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .child(div().size(px(4.)).rounded_full().bg(kind_color(suggestion.kind, theme))),
                )
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(if selected { theme.foreground } else { theme.muted })
                        .child(label),
                )
                .when(selected, |row| {
                    row.children(suggestion.detail.clone().map(|detail| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(16.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_right()
                            .text_size(px(ui::T_SM))
                            .text_color(theme.muted)
                            .child(detail)
                    }))
                })
                .active(|s| s.opacity(0.7))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.accept_completion(ix, cx)))
        });
        let list = div()
            .id("completions")
            .occlude()
            .track_scroll(&menu.scroll)
            .overflow_y_scroll()
            .min_w(px(220.))
            .max_w(px(480.))
            .max_h(px(ROW * ROWS as f32 + PAD * 2.))
            .p(px(PAD))
            .rounded(px(ui::R_POPOVER))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.hairline)
            .shadow_md()
            .code_font(cx)
            .text_size(self.font_size * 0.93)
            .children(rows);
        // The names start exactly where the word being typed does.
        Some(
            deferred(
                anchored()
                    .position(point(bounds.left() - px(PAD + DOT_COLUMN), bounds.bottom() + px(3.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(list),
            )
            .into_any_element(),
        )
    }

    pub(super) fn render_hover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.hover.as_ref()?;
        let bounds = self.caret_bounds(card.range.start)?;
        let theme = cx.global::<Theme>();
        let diagnostics = card.diagnostics.iter().map(|(severity, message)| {
            let color = if *severity == lsp_types::DiagnosticSeverity::ERROR {
                theme.error
            } else if *severity == lsp_types::DiagnosticSeverity::WARNING {
                theme.warning
            } else {
                theme.muted
            };
            div().text_color(color).child(message.clone())
        });
        let blocks = card.blocks.iter().map(|block| {
            if block.code {
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(ui::R_ROW))
                    .bg(theme.sunken)
                    .code_font(cx)
                    .text_size(px(12.5))
                    .text_color(theme.foreground)
                    .child(block.text.clone())
            } else {
                div().text_color(theme.muted).child(block.text.clone())
            }
        });
        let card = div()
            .id("hover-card")
            .occlude()
            .on_hover(cx.listener(|this, inside: &bool, _, cx| this.set_mouse_in_card(*inside, cx)))
            .max_w(px(560.))
            .max_h(px(340.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .rounded(px(ui::R_POPOVER))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.hairline)
            .shadow_lg()
            .text_size(px(ui::T_MD))
            .line_height(px(19.))
            .children(diagnostics)
            .children(blocks)
            .children(card.image.clone().map(|(path, about)| {
                // The image, at most this big, then its name and size, faintly.
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        crate::svg_image::image(&path)
                            .max_w(px(320.))
                            .max_h(px(220.))
                            .object_fit(gpui::ObjectFit::ScaleDown)
                            .with_fallback(move || {
                                div()
                                    .child(crate::i18n::t_with("Couldn't show {name}", &[("name", &name.to_string())]))
                                    .into_any_element()
                            }),
                    )
                    .child(div().text_size(px(ui::T_SM)).text_color(theme.faint).child(about))
            }));
        Some(
            deferred(
                anchored()
                    .position(point(bounds.left(), bounds.bottom() + px(6.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(card),
            )
            .into_any_element(),
        )
    }

    // ---------- mouse ----------

    /// Char offset under a window position, using last frame's layout.
    /// Whether a language server knows this file (for what only it can do: definitions...).
    pub fn has_language_server(&self, cx: &App) -> bool {
        match (&self.lsp, &self.path) {
            (Some(lsp), Some(path)) => lsp.read(cx).has_server_for(path),
            _ => false,
        }
    }

    /// A right-click in the text: the caret there first, unless it's in what's selected (what
    /// the menu then acts on), then the workspace shows the menu.
    pub(super) fn show_text_menu(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if self.layout.as_ref().is_none_or(|l| !l.text_bounds.contains(&event.position)) {
            return;
        }
        let at = self.offset_at(event.position);
        // In a selection (any of them, with several cursors): kept, for Cut and Copy.
        let in_selection = self.all_selections().iter().any(|s| {
            let range = s.range();
            !range.is_empty() && (range.start..=range.end).contains(&at)
        });
        if !in_selection {
            self.caret_to(at, cx);
        }
        cx.emit(EditorEvent::TextMenu(event.position, at));
    }
}
