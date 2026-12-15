//! A small floating field for pasting an API key. The key goes to the system keychain.

use crate::ai::{self, ProviderId};
use crate::text_input::TextInput;
use crate::theme::Theme;
use crate::ui;
use crate::ui::px;
use gpui::{App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, Window, actions, div, prelude::*};

actions!(key_prompt, [SaveKey, CancelKey]);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("KeyPrompt");
    cx.bind_keys([KeyBinding::new("enter", SaveKey, ctx), KeyBinding::new("escape", CancelKey, ctx)]);
}

pub enum KeyPromptEvent {
    /// Done; carries a message to show (saved, removed, or what went wrong).
    Finished(String),
    Cancelled,
}

pub struct KeyPrompt {
    provider: ProviderId,
    input: Entity<TextInput>,
}

impl EventEmitter<KeyPromptEvent> for KeyPrompt {}

impl KeyPrompt {
    pub fn new(provider: ProviderId, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Paste the API key", cx);
            input.masked = true;
            input
        });
        Self { provider, input }
    }

    fn save(&mut self, _: &SaveKey, _: &mut Window, cx: &mut Context<Self>) {
        let key = self.input.read(cx).text().to_string();
        let provider = self.provider;
        // Off the window's thread: the key store can ask something first (on Linux with no
        // keyring yet, the password of the one it makes), and Null keeps answering meanwhile.
        cx.spawn(async move |this, cx| {
            let saving = key.clone();
            let result = cx.background_executor().spawn(async move { ai::store_api_key(provider, &saving) }).await;
            let label = provider.label();
            let message = match result {
                Ok(()) if key.trim().is_empty() => {
                    crate::i18n::t_with("Removed the {label} key.", &[("label", &label.to_string())])
                }
                Ok(()) => crate::i18n::t_with(
                    "Kept the {label} key in {0}.",
                    &[("label", &label.to_string()), ("0", &crate::ai::KEY_STORE.to_string())],
                ),
                Err(err) => crate::i18n::t_with("Couldn't save the key: {err}", &[("err", &err.to_string())]),
            };
            this.update(cx, |_, cx| cx.emit(KeyPromptEvent::Finished(message))).ok();
        })
        .detach();
    }

    fn cancel(&mut self, _: &CancelKey, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(KeyPromptEvent::Cancelled);
    }
}

impl Focusable for KeyPrompt {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for KeyPrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        let store = crate::ai::KEY_STORE;
        div()
            .key_context("KeyPrompt")
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(480.))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(ui::R_MODAL))
            .border_1()
            .border_color(theme.hairline)
            .bg(theme.raised)
            .shadow_lg()
            .text_size(px(ui::T_MD))
            .child(
                div()
                    .text_size(px(ui::T_LG))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(format!("{} API key", self.provider.label())),
            )
            .child(
                div()
                    .h(px(ui::FIELD))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(ui::R_CONTROL))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.hairline)
                    .line_height(px(20.))
                    .child(self.input.clone()),
            )
            .children(self.provider.key_url().map(|url| {
                div()
                    .text_size(px(ui::T_SM))
                    .text_color(theme.muted)
                    .child(crate::i18n::t_with("Get one at {url}", &[("url", &url.to_string())]))
            }))
            .child(div().text_size(px(ui::T_SM)).text_color(theme.muted).child(ui::key_words(&crate::i18n::t_with(
                "Kept in {store}, never in the settings file. Leave it empty and press ↵ to remove the saved key.",
                &[("store", &store.to_string())],
            ))))
    }
}
