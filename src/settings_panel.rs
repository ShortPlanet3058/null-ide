//! The Settings window (⌘,): every setting with a real control, in a few sections.
//! The JSON file stays one click away for anything not shown here.

use crate::ai::{self, ProviderId};
use crate::keymap::Keymap;
use crate::palette::Category;
use crate::settings::{self, DEFAULT_FONT_SIZE, Settings};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, ThemeName};
use crate::ui;
use crate::ui::px;
use gpui::{
    Action, AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyBinding,
    SharedString, Subscription, Window, actions, div, prelude::*,
};
use std::path::{Path, PathBuf};

actions!(settings_panel, [CloseSettings, NextControl, PreviousControl, Activate, PickPrevious, PickNext]);

/// A control reached with Tab (Space or Return does it, ← → change a choice), lit while
/// it has the keys.
fn by_keys(control: gpui::Stateful<gpui::Div>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let ring = theme.caret;
    control
        .tab_index(0)
        .key_context("SettingsControl")
        .focus(move |s| s.border_1().border_color(ring).rounded(px(ui::R_CONTROL)))
}

/// The fonts installed on this computer, listed once a session: listing them takes most
/// of a tenth of a second, too long to wait each time Settings opens.
struct InstalledFonts(Vec<String>);

impl gpui::Global for InstalledFonts {}

thread_local! {
    /// While a search runs: its words, and the setting rows that match, gathered as the
    /// sections are built (rows are made in many places; this keeps them unchanged).
    static SEARCH: std::cell::RefCell<Option<(Vec<String>, Vec<AnyElement>)>> = const { std::cell::RefCell::new(None) };
}

/// Whether a setting answers to every word searched for (in its name or explanation).
fn answers(words: &[String], title: &str, detail: Option<&str>) -> bool {
    let text = format!("{} {}", title, detail.unwrap_or("")).to_lowercase();
    words.iter().all(|w| text.contains(w.as_str()))
}

/// A row as built: shown as is, or during a search kept aside if it matches (and nothing
/// shown in its place).
fn shown_row(title: &str, detail: Option<&str>, build: impl FnOnce() -> AnyElement) -> AnyElement {
    // (In another language, its words in both: found by either.)
    let searching = SEARCH.with(|s| {
        s.borrow().as_ref().map(|(words, _)| {
            answers(words, title, detail) || {
                let detail = detail.map(|d| crate::i18n::t(d.to_string()));
                answers(words, &crate::i18n::t(title.to_string()), detail.as_ref().map(|d| d.as_ref()))
            }
        })
    });
    match searching {
        None => build(),
        Some(false) => div().into_any_element(),
        Some(true) => {
            let row = build();
            SEARCH.with(|s| s.borrow_mut().as_mut().map(|(_, rows)| rows.push(row)));
            div().into_any_element()
        }
    }
}

pub fn bind_keys(cx: &mut App) {
    let control = Some("SettingsControl");
    cx.bind_keys([
        KeyBinding::new("escape", CloseSettings, Some("SettingsPanel")),
        // Through the sections and the controls, as through a page's.
        KeyBinding::new("tab", NextControl, Some("SettingsPanel")),
        KeyBinding::new("shift-tab", PreviousControl, Some("SettingsPanel")),
        KeyBinding::new("space", Activate, control),
        KeyBinding::new("enter", Activate, control),
        KeyBinding::new("left", PickPrevious, control),
        KeyBinding::new("right", PickNext, control),
    ]);
}

const UI_FONTS: &[(&str, &str)] =
    &[("Instrument Sans", "Instrument Sans"), (".SystemUIFont", "System"), ("Inter", "Inter")];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Editor,
    Languages,
    Ai,
    Keyboard,
    Extensions,
}

impl Section {
    const ALL: [Section; 6] =
        [Section::Appearance, Section::Editor, Section::Languages, Section::Ai, Section::Keyboard, Section::Extensions];

    fn label(self) -> &'static str {
        match self {
            Section::Appearance => "Appearance",
            Section::Editor => "Editor",
            Section::Languages => "Language servers",
            Section::Ai => "AI",
            Section::Keyboard => "Keyboard",
            Section::Extensions => "Extensions",
        }
    }
}

/// An extension turned on, or off.
fn toggle_extension(id: &str, cx: &mut App) {
    let id = id.to_string();
    settings::update(cx, move |s| {
        if let Some(at) = s.disabled_extensions.iter().position(|d| *d == id) {
            s.disabled_extensions.remove(at);
        } else {
            s.disabled_extensions.push(id);
        }
    });
}

/// "Also ⌘+ and ⌘−": a phrase followed by the keys of some actions.
fn keys_line(lead: &str, actions: &[&dyn Action], cx: &App) -> String {
    let keys: Vec<String> = actions.iter().filter_map(|a| crate::palette::shortcut(*a, cx)).collect();
    let (lead, and) = (crate::i18n::t(lead.to_string()), crate::i18n::t(" and "));
    if keys.is_empty() { String::new() } else { format!("{lead} {}", keys.join(&and)) }
}

/// The key for an action, or nothing when it has none.
fn key(action: &dyn Action, cx: &App) -> String {
    crate::palette::shortcut(action, cx).unwrap_or_default()
}

/// A command to list in the Keyboard section, with whatever key the preset gives it.
pub struct Shortcut {
    pub category: Category,
    pub label: SharedString,
    pub action: Box<dyn Action>,
}

pub enum SettingsPanelEvent {
    Closed,
    /// Run a command after closing, like setting an API key or opening the JSON file.
    Run(Box<dyn Action>),
}

pub struct SettingsPanel {
    focus_handle: FocusHandle,
    lsp: Entity<crate::lsp::store::LspStore>,
    section: Section,
    shortcuts: Vec<Shortcut>,
    installed_fonts: Vec<String>,
    /// Typed at the top: the settings that answer to it, from every section.
    search: Entity<TextInput>,
    model: Entity<TextInput>,
    address: Entity<TextInput>,
    completion_model: Entity<TextInput>,
    /// The provider the two fields above were filled for.
    fields_for: ProviderId,
    /// Whether that provider's key is set. Checked once, since it reads the keychain.
    has_key: Option<bool>,
    /// Where suggestions come from: what the suggestions' model field was filled for.
    suggestions_for: ProviderId,
    /// Whether that one's key is set, when it isn't the provider above.
    suggestions_key: Option<bool>,
    /// The models installed in Ollama (asked when it's the provider or where suggestions
    /// come from): offered first under the model fields.
    ollama_models: Vec<String>,
    /// An agent's models (ACP's), as it says them: None while it's asked.
    agent_models: Option<Result<Vec<(String, String)>, String>>,
    _agent_task: Option<gpui::Task<()>>,
    /// Extensions: where to install one from (a GitHub link, an archive's address), what's
    /// being done, what came of it, and the catalog (None while it's asked).
    extension_from: Entity<TextInput>,
    extension_busy: Option<String>,
    extension_said: Option<Result<String, String>>,
    catalog: Option<Result<Vec<crate::extensions::Listed>, String>>,
    _extension_task: Option<gpui::Task<()>>,
    _catalog_task: Option<gpui::Task<()>>,
    _ollama_task: Option<gpui::Task<()>>,
    /// Waiting for new keys for shortcut `ix` (Keyboard): the next keystroke, caught before
    /// anything else sees it, becomes its shortcut.
    recording: Option<(usize, [Subscription; 2])>,
    /// What came of the keys last pressed, said under that command.
    key_note: Option<(usize, String)>,
    /// Which shortcuts can be given keys: commands known by their name alone.
    bindable: Vec<bool>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsPanelEvent> for SettingsPanel {}

impl SettingsPanel {
    /// Opens on another section than the first.
    pub fn show_section(&mut self, section: Section) {
        self.section = section;
    }

    /// Settings looking for `query` (as typed in ⌘K).
    pub fn search_for(&mut self, query: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |input, cx| input.set_text_caret_at_end(query, cx));
        cx.notify();
    }

    pub fn new(shortcuts: Vec<Shortcut>, lsp: Entity<crate::lsp::store::LspStore>, cx: &mut Context<Self>) -> Self {
        let model = cx.new(|cx| TextInput::new("Model", cx));
        let address = cx.new(|cx| TextInput::new("Address", cx));
        let completion_model = cx.new(|cx| TextInput::new("Same as above", cx));
        let mut subscriptions = vec![
            // Install progress shows as it happens.
            cx.observe(&lsp, |_, _, cx| cx.notify()),
            cx.subscribe(&model, |this, input, TextInputEvent::Changed, cx| {
                let text = input.read(cx).text().trim().to_string();
                let provider = this.fields_for;
                let value = (!text.is_empty()).then_some(text);
                settings::update(cx, |s| {
                    // Don't add an empty entry just for showing the field.
                    if value.is_some() || s.ai.providers.contains_key(provider.key()) {
                        s.ai.providers.entry(provider.key().into()).or_default().model = value;
                    }
                });
            }),
            cx.subscribe(&completion_model, |this, input, TextInputEvent::Changed, cx| {
                let text = input.read(cx).text().trim().to_string();
                let provider = this.suggestions_for;
                let value = (!text.is_empty()).then_some(text);
                settings::update(cx, |s| {
                    if value.is_some() || s.ai.providers.contains_key(provider.key()) {
                        s.ai.providers.entry(provider.key().into()).or_default().completion_model = value;
                    }
                });
            }),
            cx.subscribe(&address, |this, input, TextInputEvent::Changed, cx| {
                let text = input.read(cx).text().trim().to_string();
                let provider = this.fields_for;
                let value = (!text.is_empty()).then_some(text);
                settings::update(cx, |s| {
                    if value.is_some() || s.ai.providers.contains_key(provider.key()) {
                        s.ai.providers.entry(provider.key().into()).or_default().base_url = value;
                    }
                });
            }),
        ];
        if !cx.has_global::<InstalledFonts>() {
            let names = cx.text_system().all_font_names();
            cx.set_global(InstalledFonts(names));
        }
        let installed_fonts = cx.global::<InstalledFonts>().0.clone();
        let search = cx.new(|cx| TextInput::new("Search settings", cx));
        subscriptions.push(cx.subscribe(&search, |_, _, TextInputEvent::Changed, cx| cx.notify()));
        let bindable = shortcuts.iter().map(|s| cx.build_action(s.action.name(), None).is_ok()).collect();
        let mut panel = Self {
            focus_handle: cx.focus_handle(),
            lsp,
            section: Section::Appearance,
            recording: None,
            key_note: None,
            bindable,
            shortcuts,
            installed_fonts,
            model,
            address,
            completion_model,
            fields_for: ProviderId::Off,
            search,
            has_key: None,
            suggestions_for: ProviderId::Off,
            suggestions_key: None,
            ollama_models: Vec::new(),
            agent_models: None,
            _agent_task: None,
            extension_from: cx.new(|cx| TextInput::new("A GitHub link, or an archive's address (.zip)", cx)),
            extension_busy: None,
            extension_said: None,
            catalog: None,
            _extension_task: None,
            _catalog_task: None,
            _ollama_task: None,
            _subscriptions: subscriptions,
        };
        panel.fill_provider_fields(cx);
        panel
    }

    /// Shows the current provider's model and address in the fields.
    fn fill_provider_fields(&mut self, cx: &mut Context<Self>) {
        let ai = cx.global::<Settings>().ai.clone();
        // Ollama's own models, asked of it once more (one pulled since shows).
        if ai.provider == ProviderId::Ollama || ai.suggestion_provider() == ProviderId::Ollama {
            let base = ai.base_url(ProviderId::Ollama).unwrap_or_default();
            self._ollama_task = Some(cx.spawn(async move |this, cx| {
                let models = cx.background_executor().spawn(async move { crate::ai::ollama::installed(&base) }).await;
                this.update(cx, |this, cx| {
                    this.ollama_models = models;
                    cx.notify();
                })
                .ok();
            }));
        }
        // An agent's models: asked of it (it starts for a moment, in an empty folder).
        if ai.provider.is_acp() {
            let (id, settings) = (ai.provider, ai.clone());
            self.agent_models = crate::ai::agent_models(id, &settings).map(Ok);
            if self.agent_models.is_none() {
                self._agent_task = Some(cx.spawn(async move |this, cx| {
                    let models = cx
                        .background_executor()
                        .spawn(async move { crate::ai::load_agent_models(id, &settings) })
                        .await;
                    this.update(cx, |this, cx| {
                        this.agent_models = Some(models);
                        cx.notify();
                    })
                    .ok();
                }));
            }
        }
        let provider = ai.provider;
        self.fields_for = provider;
        let saved = ai.providers.get(provider.key()).cloned().unwrap_or_default();
        let model = saved.model.unwrap_or_default();
        let address = saved.base_url.unwrap_or_default();
        let model_hint = provider
            .default_model()
            .map_or("Model".to_string(), |m| crate::i18n::t_with("Model (default: {m})", &[("m", m)]));
        let address_hint = match provider {
            ProviderId::AcpAgent => "The agent's command: my-agent --acp".to_string(),
            _ => provider
                .default_base_url()
                .map_or("Address".to_string(), |u| crate::i18n::t_with("Address ({u})", &[("u", u)])),
        };
        // Filling the fields saves them straight back, unchanged: `fields_for` is already this provider.
        self.model.update(cx, |input, cx| {
            input.set_placeholder(model_hint);
            input.set_text(&model, cx);
        });
        self.address.update(cx, |input, cx| {
            input.set_placeholder(address_hint);
            input.set_text(&address, cx);
        });
        // Never read the keychain just to show this: it can make macOS ask for permission.
        self.has_key = provider.uses_api_key().then(|| ai::known_key(provider)).flatten();
        // Suggestions can come from elsewhere: their model is that one's.
        let source = ai.suggestion_provider();
        self.suggestions_for = source;
        let saved = ai.providers.get(source.key()).cloned().unwrap_or_default();
        let completion_hint = match ai.completion_model(source) {
            Some(default) if saved.completion_model.is_none() => {
                crate::i18n::t_with("Default: {default}", &[("default", &default.to_string())])
            }
            _ => "Same as the model above".to_string(),
        };
        let completion_model = saved.completion_model.clone().unwrap_or_default();
        self.completion_model.update(cx, |input, cx| {
            input.set_placeholder(completion_hint);
            input.set_text(&completion_model, cx);
        });
        self.suggestions_key = source.uses_api_key().then(|| ai::known_key(source)).flatten();
    }

    /// Escape: a search is cleared first; then Settings closes.
    fn close(&mut self, _: &CloseSettings, _: &mut Window, cx: &mut Context<Self>) {
        if !self.search.read(cx).text().is_empty() {
            self.search.update(cx, |search, cx| search.set_text("", cx));
            return cx.notify();
        }
        cx.emit(SettingsPanelEvent::Closed);
    }

    fn section_rows(&self, section: Section, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match section {
            Section::Appearance => self.appearance(cx),
            Section::Editor => self.editor(cx),
            Section::Languages => self.languages(cx),
            Section::Ai => self.ai(cx),
            Section::Keyboard => self.keyboard(window, cx),
            Section::Extensions => self.extensions(cx),
        }
    }

    /// Searching: the matching rows of every section, each under its section's name.
    fn search_results(&self, words: Vec<String>, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let mut results = Vec::new();
        for section in Section::ALL {
            SEARCH.with(|s| *s.borrow_mut() = Some((words.clone(), Vec::new())));
            drop(self.section_rows(section, window, cx));
            let rows = SEARCH.with(|s| s.borrow_mut().take()).map(|(_, rows)| rows).unwrap_or_default();
            if !rows.is_empty() {
                results.push(Self::heading(section.label(), &theme));
                results.extend(rows);
            }
        }
        if results.is_empty() {
            let query = self.search.read(cx).text().trim().to_string();
            results.push(
                div()
                    .pt(px(28.))
                    .text_size(px(ui::T_LG))
                    .text_color(theme.muted)
                    .child(crate::i18n::t_with("No setting for “{query}”", &[("query", &query)]))
                    .into_any_element(),
            );
        }
        results
    }

    fn set_provider(&mut self, provider: ProviderId, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.ai.provider = provider);
        self.fill_provider_fields(cx);
        cx.notify();
    }

    // ---------- controls ----------

    /// A setting: its name and a line of explanation on the left, the control on the right.
    fn row(title: &str, detail: Option<&str>, control: impl IntoElement, theme: &Theme) -> AnyElement {
        shown_row(title, detail, || Self::row_now(title, detail, control, theme))
    }

    fn row_now(title: &str, detail: Option<&str>, control: impl IntoElement, theme: &Theme) -> AnyElement {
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
    fn stacked_row(title: &str, detail: Option<&str>, control: impl IntoElement, theme: &Theme) -> AnyElement {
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
    fn wide_field(input: &Entity<TextInput>, theme: &Theme) -> AnyElement {
        ui::field(theme).w_full().child(div().w_full().overflow_hidden().child(input.clone())).into_any_element()
    }

    fn toggle(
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
    fn choices<T: Copy + PartialEq + 'static>(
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

    fn button(id: impl Into<gpui::ElementId>, label: &str, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        ui::button(id, label.to_string(), theme)
    }

    fn heading(text: &str, theme: &Theme) -> AnyElement {
        ui::section_heading(text, theme).pt(px(20.)).pb(px(4.)).into_any_element()
    }

    // ---------- sections ----------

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

    fn appearance(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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

    fn editor(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        let theme = cx.global::<Theme>().clone();
        let mut rows = vec![
            Self::heading("Text", &theme),
            Self::row(
                "Wrap long lines",
                Some(&crate::i18n::t_with(
                    "Fit lines to the window instead of scrolling sideways{0}",
                    &[("0", &(keys_line(";", &[&crate::menus::ToggleWordWrap], cx)).to_string())],
                )),
                Self::toggle("wrap", s.word_wrap, &theme, cx, |s| s.word_wrap = !s.word_wrap),
                &theme,
            ),
            Self::row(
                "Wrap Markdown and text",
                Some(if cfg!(target_os = "macos") {
                    "Paragraphs fit the window, whatever code does; ⌃⌥Z in one of these files switches this"
                } else {
                    "Paragraphs fit the window, whatever code does; Alt+Z in one of these files switches this"
                }),
                Self::toggle("wrap-prose", s.wrap_prose, &theme, cx, |s| s.wrap_prose = !s.wrap_prose),
                &theme,
            ),
            Self::row(
                "Wrap at the line guide",
                Some("Where the project sets a line length (.editorconfig, rustfmt…), wrapped lines break there"),
                Self::toggle("wrap-guide", s.wrap_at_guide, &theme, cx, |s| s.wrap_at_guide = !s.wrap_at_guide),
                &theme,
            ),
            Self::row(
                "Indentation",
                Some("For new files and files without indentation yet; .editorconfig wins"),
                {
                    use crate::file_style::Indent;
                    Self::choices(
                        "indent",
                        vec![
                            (Indent::Spaces(2), Indent::Spaces(2).label()),
                            (Indent::Spaces(4), Indent::Spaces(4).label()),
                            (Indent::Tabs, Indent::Tabs.label()),
                        ],
                        s.default_indent(),
                        &theme,
                        cx,
                        |_, indent, cx| {
                            settings::update(cx, |s| match indent {
                                Indent::Tabs => s.indent_with_tabs = true,
                                Indent::Spaces(n) => {
                                    s.indent_with_tabs = false;
                                    s.indent_size = n;
                                }
                            })
                        },
                    )
                },
                &theme,
            ),
            Self::row(
                "Close brackets and quotes",
                Some("Typing ( [ { or a quote types its partner too, and surrounds what's selected"),
                Self::toggle("auto-close", s.auto_close, &theme, cx, |s| s.auto_close = !s.auto_close),
                &theme,
            ),
            Self::row(
                "Format on paste",
                Some("Pasted code tidied by its language server, where it can do part of a file (clangd, TypeScript…)"),
                Self::toggle("format-on-paste", s.format_on_paste, &theme, cx, |s| {
                    s.format_on_paste = !s.format_on_paste
                }),
                &theme,
            ),
            Self::heading("Cursor", &theme),
            Self::row(
                "Smooth caret and scrolling",
                Some("The cursor glides to where it goes and the text eases when it scrolls; off, both jump"),
                Self::toggle("smooth-motion", s.smooth_motion, &theme, cx, |s| s.smooth_motion = !s.smooth_motion),
                &theme,
            ),
            Self::row(
                "Blinking cursor",
                Some("Blinks for a while after you stop typing, then stays lit"),
                Self::toggle("caret-blink", s.caret_blink, &theme, cx, |s| s.caret_blink = !s.caret_blink),
                &theme,
            ),
            Self::row(
                "Cursor",
                Some("A thin bar between characters, a block over one, or a line under it"),
                {
                    use crate::settings::CaretShape;
                    Self::choices(
                        "caret-shape",
                        vec![
                            (CaretShape::Bar, "Bar".into()),
                            (CaretShape::Block, "Block".into()),
                            (CaretShape::Underline, "Underline".into()),
                        ],
                        s.caret,
                        &theme,
                        cx,
                        |_, shape, cx| settings::update(cx, |s| s.caret = shape),
                    )
                },
                &theme,
            ),
            Self::row(
                "Typewriter scrolling",
                Some("Keeps the line you're writing in the middle of the window"),
                Self::toggle("typewriter", s.typewriter, &theme, cx, |s| s.typewriter = !s.typewriter),
                &theme,
            ),
            Self::heading("Writing", &theme),
            Self::row(
                "Dim other paragraphs",
                Some("In Markdown and text, the paragraph you're writing stands out"),
                Self::toggle("dim-paragraphs", s.dim_paragraphs, &theme, cx, |s| s.dim_paragraphs = !s.dim_paragraphs),
                &theme,
            ),
            Self::row(
                "Smart quotes and dashes",
                Some(if cfg!(target_os = "macos") {
                    "In Markdown and text, \"quotes\" curl as set on the Mac and -- becomes —; never in code"
                } else {
                    "In Markdown and text, \"quotes\" become curly “ ” and -- becomes —; never in code"
                }),
                Self::toggle("smart-punctuation", s.smart_punctuation, &theme, cx, |s| {
                    s.smart_punctuation = !s.smart_punctuation
                }),
                &theme,
            ),
        ];
        // (On Linux, only with dictionaries to read.)
        if crate::spell::available() {
            rows.extend([
                Self::row(
                    "Spelling",
                    Some(&crate::i18n::t_with(
                        "Marks misspelled words in Markdown and text; {0} on one offers corrections",
                        &[("0", &(ui::keys(&crate::editor::QuickFix, "⌘.", cx)).to_string())],
                    )),
                    Self::toggle("spell-check", s.spell_check, &theme, cx, |s| s.spell_check = !s.spell_check),
                    &theme,
                ),
                Self::row(
                    "Spelling in comments",
                    Some("Code's comments are checked too"),
                    Self::toggle("spell-check-comments", s.spell_check_comments, &theme, cx, |s| {
                        s.spell_check_comments = !s.spell_check_comments
                    }),
                    &theme,
                ),
            ]);
        }
        rows.extend([
            Self::heading("Guides", &theme),
            Self::row(
                "Indent guides",
                Some("Faint lines down the indentation, to see what's inside what"),
                Self::toggle("indent-guides", s.indent_guides, &theme, cx, |s| s.indent_guides = !s.indent_guides),
                &theme,
            ),
            Self::row(
                "Line-length guide",
                Some(
                    "A faint line at the length the project keeps to: .editorconfig, rustfmt, Prettier, Black or Ruff",
                ),
                Self::toggle("line-guide", s.line_guide, &theme, cx, |s| s.line_guide = !s.line_guide),
                &theme,
            ),
            Self::row(
                "Coloured bracket pairs",
                Some("Each bracket pair gets its own colour, by depth"),
                Self::toggle("bracket-colours", s.bracket_colours, &theme, cx, |s| {
                    s.bracket_colours = !s.bracket_colours
                }),
                &theme,
            ),
            Self::row(
                "Sticky scroll",
                Some("Inside a long function or block, its first line stays at the top"),
                Self::toggle("sticky-scroll", s.sticky_scroll, &theme, cx, |s| s.sticky_scroll = !s.sticky_scroll),
                &theme,
            ),
            Self::row(
                "Other uses of a name",
                Some(
                    "With the cursor on a name, its other uses in the file get a soft tint, and so does selected text",
                ),
                Self::toggle("symbol-marks", s.symbol_marks, &theme, cx, |s| s.symbol_marks = !s.symbol_marks),
                &theme,
            ),
            Self::heading("In the code", &theme),
            Self::row(
                "Problems at line ends",
                Some("Each line's error or warning written after it, faintly; when off, only on the cursor's line"),
                Self::toggle("problems-at-line-ends", s.problems_at_line_ends, &theme, cx, |s| {
                    s.problems_at_line_ends = !s.problems_at_line_ends
                }),
                &theme,
            ),
            Self::row(
                "Who changed the line",
                Some("At the end of the cursor's line, faintly: who last changed it, when, and why; from git"),
                Self::toggle("line-blame", s.line_blame, &theme, cx, |s| s.line_blame = !s.line_blame),
                &theme,
            ),
            Self::row(
                "Type hints",
                Some("Types and parameter names inside the code, faintly, from the language server"),
                Self::toggle("inlay-hints", s.inlay_hints, &theme, cx, |s| s.inlay_hints = !s.inlay_hints),
                &theme,
            ),
            Self::row(
                "References and run links",
                Some("At the end of the cursor's line: how often a name is used, ▶ to run a test"),
                Self::toggle("code-lens", s.code_lens, &theme, cx, |s| s.code_lens = !s.code_lens),
                &theme,
            ),
            Self::row(
                "Suggestions while typing",
                Some(&crate::i18n::t_with(
                    "From the language server; {0} asks for them either way",
                    &[("0", &(key(&crate::editor::ShowCompletions, cx)).to_string())],
                )),
                Self::toggle("autocomplete", s.autocomplete, &theme, cx, |s| s.autocomplete = !s.autocomplete),
                &theme,
            ),
            Self::heading("Saving", &theme),
            Self::row(
                "Save automatically",
                Some(&crate::i18n::t_with(
                    "Files with a name save by themselves (leaving one: another tab, the terminal, another app); {0} still formats first when that's on",
                    &[("0", &(ui::keys(&crate::editor::Save, "⌘S", cx)).to_string())],
                )),
                {
                    use crate::settings::AutoSave;
                    Self::choices(
                        "auto-save",
                        vec![
                            (AutoSave::Off, "Off".into()),
                            (AutoSave::AfterPause, "After a pause".into()),
                            (AutoSave::WhenLeaving, "When leaving the file".into()),
                        ],
                        s.auto_save,
                        &theme,
                        cx,
                        |_, mode, cx| settings::update(cx, |s| s.auto_save = mode),
                    )
                },
                &theme,
            ),
            Self::row(
                "Format on save",
                Some(&crate::i18n::t_with(
                    "Tidies the file with its language server when saving; {0} formats any time",
                    &[("0", &(key(&crate::editor::FormatDocument, cx)).to_string())],
                )),
                Self::toggle("format-on-save", s.format_on_save, &theme, cx, |s| s.format_on_save = !s.format_on_save),
                &theme,
            ),
            Self::row(
                "Organise imports on save",
                Some("Sorts the imports and takes out the unused ones, as the language server does, when saving"),
                Self::toggle("organize-on-save", s.organize_imports_on_save, &theme, cx, |s| {
                    s.organize_imports_on_save = !s.organize_imports_on_save
                }),
                &theme,
            ),
            Self::row(
                "Keep unsaved changes when quitting",
                Some("Quitting doesn't ask: what isn't saved comes back, still unsaved, next time"),
                Self::toggle("keep-unsaved", s.keep_unsaved, &theme, cx, |s| s.keep_unsaved = !s.keep_unsaved),
                &theme,
            ),
        ]);
        rows
    }

    /// Recommended models as chips under a model field; a click fills the field.
    /// The models to offer for `provider`: Ollama's installed ones first, then those
    /// recommended (not already there).
    fn chips_for(&self, provider: ProviderId, recommended: &'static [ai::Recommended]) -> Vec<(String, String)> {
        let installed: &[String] = if provider == ProviderId::Ollama { &self.ollama_models } else { &[] };
        let mut chips: Vec<(String, String)> = installed.iter().map(|m| (m.clone(), "installed".into())).collect();
        chips.extend(
            recommended
                .iter()
                .filter(|r| !installed.iter().any(|m| m == r.model))
                .map(|r| (r.model.to_string(), r.note.to_string())),
        );
        chips
    }

    fn model_chips(
        id: &'static str,
        chips: Vec<(String, String)>,
        current: Option<String>,
        input: &Entity<TextInput>,
        theme: &Theme,
    ) -> AnyElement {
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .children(chips.into_iter().enumerate().map(|(i, (model, note))| {
                let active = current.as_deref() == Some(model.as_str());
                let input = input.clone();
                div()
                    .id((id, i))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(ui::CONTROL))
                    .px(px(10.))
                    .rounded(px(ui::R_CONTROL))
                    .border_1()
                    .text_size(px(ui::T_SM))
                    .cursor_pointer()
                    .when(active, |d| d.border_color(theme.caret).bg(theme.accent_soft).text_color(theme.foreground))
                    .when(!active, |d| {
                        d.border_color(theme.line_strong)
                            .text_color(theme.muted)
                            .hover(|d| d.text_color(theme.foreground).bg(ui::hover_on_raised(theme)))
                    })
                    .child(model.clone())
                    .child(div().text_size(px(ui::T_XS)).text_color(theme.muted).child(note))
                    .active(|s| s.opacity(0.7))
                    .on_click(move |_, _, cx| input.update(cx, |input, cx| input.set_text(&model, cx)))
            }))
            .into_any_element()
    }

    /// Every language Null has a server for: installed or not, and one click to install.
    fn languages(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let mut rows = vec![
            Self::heading("Language servers", &theme),
            div()
                .pt(px(6.))
                .text_size(px(ui::T_SM))
                .text_color(theme.muted)
                .child(crate::i18n::t("Completions, errors, info on hover and go to definition. Null installs them in its own folder, never on the system."))
                .into_any_element(),
        ];
        for (i, server) in crate::lsp::servers::all().into_iter().enumerate() {
            let state = self.lsp.read(cx).install_state(server.name);
            let found = crate::lsp::servers::find(server);
            let (detail, control): (String, AnyElement) = match (state, &found) {
                (Some(Ok(())), _) => (
                    server.name.to_string(),
                    div()
                        .text_size(px(ui::T_MD))
                        .text_color(theme.foreground)
                        .child(crate::i18n::t("Installing…"))
                        .into_any_element(),
                ),
                (_, Some(path)) => {
                    // Where it is, briefly: "with Xcode", "~/.cargo/bin", "installed by Null".
                    let home = crate::tools::home_dir().map(|h| h.display().to_string()).unwrap_or_default();
                    let full = path.display().to_string();
                    let shown = if full.contains("/Xcode.app/") || full.starts_with("/Library/Developer/") {
                        "with Xcode".to_string()
                    } else if crate::tools::data_dir().is_some_and(|d| path.starts_with(d)) {
                        "installed by Null".to_string()
                    } else {
                        {
                            let folder = path.parent().map_or(full.clone(), |d| d.display().to_string());
                            // (No home known: the folder as it is, not "~" glued to its front.)
                            if home.is_empty() { folder } else { folder.replacen(&home, "~", 1) }
                        }
                    };
                    (
                        format!("{} · {shown}", server.name),
                        div()
                            .text_size(px(ui::T_MD))
                            .text_color(theme.muted)
                            .child(crate::i18n::t("Installed"))
                            .into_any_element(),
                    )
                }
                (failed, None) => {
                    let can = crate::lsp::servers::can_install(server);
                    let detail = match (failed, &can) {
                        (Some(Err(reason)), _) => reason.to_string(),
                        (_, Err(reason)) => reason.clone(),
                        _ => match crate::lsp::servers::install_note(server) {
                            Some(note) => format!("{} · not installed · {note}", server.name),
                            None => format!("{} · not installed", server.name),
                        },
                    };
                    let control = if can.is_ok() {
                        Self::button(("install", i), "Install", &theme)
                            .active(|s| s.opacity(0.7))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.lsp.update(cx, |lsp, cx| lsp.install_server(server, cx))
                            }))
                            .into_any_element()
                    } else {
                        div()
                            .text_size(px(ui::T_MD))
                            .text_color(theme.muted)
                            .child(crate::i18n::t("Not installed"))
                            .into_any_element()
                    };
                    (detail, control)
                }
            };
            rows.push(Self::row(server.label, Some(&detail), control, &theme));
        }
        rows
    }

    /// Extensions: those installed (on or off, removed), the catalog's, and from elsewhere.
    fn extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let mut rows = vec![
            Self::heading("Extensions", &theme),
            div()
                .pt(px(6.))
                .text_size(px(ui::T_SM))
                .text_color(theme.muted)
                .child(crate::i18n::t("Themes, languages, language servers, snippets, shortcuts and commands made by others. A command is given only the text it works on: no files, no network, no programs."))
                .into_any_element(),
        ];
        if let Some(busy) = &self.extension_busy {
            rows.push(
                div()
                    .pt(px(8.))
                    .text_size(px(ui::T_MD))
                    .text_color(theme.foreground)
                    .child(busy.clone())
                    .into_any_element(),
            );
        } else if let Some(said) = &self.extension_said {
            let (text, color) = match said {
                Ok(text) => (text.clone(), theme.git_added),
                Err(text) => (text.clone(), theme.error),
            };
            rows.push(div().pt(px(8.)).text_size(px(ui::T_MD)).text_color(color).child(text).into_any_element());
        }
        let installed = crate::extensions::installed();
        let disabled = cx.global::<Settings>().disabled_extensions.clone();
        if installed.is_empty() {
            rows.push(Self::row(
                "Installed",
                Some("None yet: from the catalog below, a GitHub link or a folder"),
                div(),
                &theme,
            ));
        }
        for (i, extension) in installed.iter().enumerate() {
            let on = !disabled.contains(&extension.id);
            let mut detail = crate::i18n::t_with(
                "{version} · brings {what}",
                &[("version", &extension.version), ("what", &extension.brings())],
            );
            if let Some(author) = &extension.author {
                detail = format!("{} · {detail}", crate::i18n::t_with("by {author}", &[("author", author)]));
            }
            if !extension.description.is_empty() {
                detail = format!("{} · {detail}", extension.description);
            }
            if !extension.problems.is_empty() {
                detail.push_str(&format!(" · {}", extension.problems.join("; ")));
            }
            let id = extension.id.clone();
            let remove_id = extension.id.clone();
            let page = extension.repository.clone().filter(|r| r.starts_with("https://"));
            let control =
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when_some(page, |d, page| {
                        d.child(
                            Self::button(("extension-page", i), "Page", &theme)
                                .active(|s| s.opacity(0.7))
                                .on_click(move |_, _, cx| cx.open_url(&page)),
                        )
                    })
                    .child(Self::button(("extension-remove", i), "Remove", &theme).active(|s| s.opacity(0.7)).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.remove_extension(&remove_id, cx)),
                    ))
                    .child(
                        by_keys(div().id(("extension-on", i)), &theme)
                            .cursor_pointer()
                            .p(px(1.))
                            .child(ui::switch(on, &theme))
                            .active(|s| s.opacity(0.7))
                            .on_action(cx.listener({
                                let id = id.clone();
                                move |_, _: &Activate, _, cx| toggle_extension(&id, cx)
                            }))
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| toggle_extension(&id, cx))),
                    );
            rows.push(Self::row(&extension.name, Some(&detail), control, &theme));
        }
        // From elsewhere: a link, or a folder (an extension being made).
        rows.push(Self::stacked_row(
            "Install from a link or a folder",
            Some("A GitHub repository (its latest release), a .zip's address, or a folder holding an extension.json"),
            div()
                .flex()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(Self::wide_field(&self.extension_from, &theme)))
                .child(Self::button("extension-install-link", "Install", &theme).active(|s| s.opacity(0.7)).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        let address = this.extension_from.read(cx).text().trim().to_string();
                        if !address.is_empty() {
                            this.install_extension(address, None, cx);
                        }
                    }),
                ))
                .child(
                    Self::button("extension-install-folder", "From a Folder…", &theme)
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.install_extension_folder(cx))),
                ),
            &theme,
        ));
        rows.push(Self::heading("Catalog", &theme));
        match &self.catalog {
            None => rows.push(
                div()
                    .pt(px(6.))
                    .text_size(px(ui::T_SM))
                    .text_color(theme.muted)
                    .child(crate::i18n::t("Looking it up…"))
                    .into_any_element(),
            ),
            Some(Err(why)) => rows.push(
                div().pt(px(6.)).text_size(px(ui::T_SM)).text_color(theme.muted).child(why.clone()).into_any_element(),
            ),
            Some(Ok(listed)) if listed.is_empty() => rows.push(
                div()
                    .pt(px(6.))
                    .text_size(px(ui::T_SM))
                    .text_color(theme.muted)
                    .child(crate::i18n::t("Nothing listed yet."))
                    .into_any_element(),
            ),
            Some(Ok(listed)) => {
                for (i, entry) in listed.iter().enumerate() {
                    let have = installed.iter().find(|e| e.id == entry.id).map(|e| e.version.clone());
                    let mut detail = entry.description.clone();
                    if let Some(author) = &entry.author {
                        detail = format!("{detail} · {}", crate::i18n::t_with("by {author}", &[("author", author)]));
                    }
                    if !entry.brings.is_empty() {
                        // (The catalog's words for what an extension brings, in the interface's
                        // language.)
                        let word = |b: &str| match b {
                            "interface language" => crate::i18n::t("interface language").to_string(),
                            "languages" => crate::i18n::t("languages").to_string(),
                            "themes" => crate::i18n::t("themes").to_string(),
                            "snippets" => crate::i18n::t("snippets").to_string(),
                            "servers" => crate::i18n::t("servers").to_string(),
                            "commands" => crate::i18n::t("commands").to_string(),
                            "shortcuts" => crate::i18n::t("shortcuts").to_string(),
                            other => other.to_string(),
                        };
                        let brings: Vec<String> = entry.brings.iter().map(|b| word(b)).collect();
                        detail = format!("{detail} · {}", brings.join(", "));
                    }
                    // (Installed already, at its version or a newer one: nothing to offer.)
                    let control: AnyElement = match have {
                        Some(version) if !crate::updates::newer(&version, &entry.version) => div()
                            .text_size(px(ui::T_MD))
                            .text_color(theme.muted)
                            .child(crate::i18n::t("Installed"))
                            .into_any_element(),
                        have => {
                            let label = if have.is_some() { "Update" } else { "Install" };
                            let (download, sha) = (entry.download.clone(), entry.sha256.clone());
                            Self::button(("extension-catalog", i), label, &theme)
                                .active(|s| s.opacity(0.7))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.install_extension(download.clone(), Some(sha.clone()), cx)
                                }))
                                .into_any_element()
                        }
                    };
                    rows.push(Self::row(&entry.name, Some(&detail), control, &theme));
                }
            }
        }
        rows
    }

    /// The catalog, asked for once Settings shows Extensions.
    fn load_catalog(&mut self, cx: &mut Context<Self>) {
        if self.catalog.is_some() || self._catalog_task.is_some() {
            return;
        }
        self._catalog_task = Some(cx.spawn(async move |this, cx| {
            let listed = cx.background_executor().spawn(async { crate::extensions::catalog() }).await;
            this.update(cx, |this, cx| {
                this.catalog = Some(listed);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Installs from a link (`sha256`: the catalog's, checked), or a folder's path typed.
    fn install_extension(&mut self, address: String, sha256: Option<String>, cx: &mut Context<Self>) {
        if self.extension_busy.is_some() {
            return;
        }
        self.extension_busy = Some("Installing…".into());
        self.extension_said = None;
        cx.notify();
        self._extension_task = Some(cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    let folder = std::path::Path::new(&address);
                    if folder.is_dir() {
                        crate::extensions::install_folder(folder)
                    } else {
                        crate::extensions::install_from(&address, sha256.as_deref())
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                let id = done.as_ref().ok().cloned();
                this.extension_done(done, cx);
                if let Some(id) = id {
                    // A language pack spoken first, so that it says it's there in its language.
                    this.speak_its_language(&id, cx);
                    let installed = crate::extensions::installed();
                    let name = installed.iter().find(|e| e.id == id).map_or(id.clone(), |e| e.name.clone());
                    if let Some(Ok(said)) = &mut this.extension_said {
                        *said = crate::i18n::t_with("Installed {name}.", &[("name", &name)]);
                    }
                }
            })
            .ok();
        }));
    }

    fn install_extension_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Install".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(folder) = paths.into_iter().next() else { return };
            this.update(cx, |this, cx| this.install_extension(folder.display().to_string(), None, cx)).ok();
        })
        .detach();
    }

    fn remove_extension(&mut self, id: &str, cx: &mut Context<Self>) {
        let done = crate::extensions::remove(id)
            .map(|()| crate::i18n::t_with("Removed {id} (it's in the Trash).", &[("id", id)]));
        self.extension_done(done, cx);
    }

    /// A language pack just installed, with the interface still in English: in its
    /// language right away (Settings → Appearance switches back).
    fn speak_its_language(&mut self, id: &str, cx: &mut Context<Self>) {
        if cx.global::<Settings>().interface_language.is_some() {
            return;
        }
        let code = crate::extensions::enabled()
            .into_iter()
            .find(|e| e.id == id)
            .and_then(|e| e.translations.first().map(|(code, _, _)| code.clone()));
        if let Some(code) = code {
            settings::update(cx, move |s| s.interface_language = Some(code.clone()));
        }
    }

    fn extension_done(&mut self, done: Result<String, String>, cx: &mut Context<Self>) {
        self.extension_busy = None;
        let failed = settings::extensions_changed(cx);
        self.extension_said = Some(match (done, failed.is_empty()) {
            (Ok(said), true) => Ok(said),
            (Ok(said), false) => Err(format!("{said} Some can't be read: {}", failed.join("; "))),
            (Err(why), _) => Err(why),
        });
        if self.extension_said.as_ref().is_some_and(Result::is_ok) {
            self.extension_from.update(cx, |input, cx| input.set_text("", cx));
        }
        cx.notify();
    }

    fn ai(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        let theme = cx.global::<Theme>().clone();
        let current = s.ai.provider;
        let switch = Self::row(
            "Use AI",
            Some("When off, AI shows up nowhere and nothing leaves your machine"),
            Self::toggle("ai-enabled", s.ai.enabled, &theme, cx, |s| s.ai.enabled = !s.ai.enabled),
            &theme,
        );
        if !s.ai.enabled {
            return vec![Self::heading("AI", &theme), switch];
        }
        let groups: [(&str, &[ProviderId]); 4] = [
            ("Your subscriptions", &[ProviderId::ClaudeCode, ProviderId::Codex]),
            ("Agents (ACP)", &[ProviderId::Antigravity, ProviderId::AcpAgent]),
            (
                "Free to start",
                &[
                    ProviderId::Mistral,
                    ProviderId::Groq,
                    ProviderId::Gemini,
                    ProviderId::OpenRouter,
                    ProviderId::Nvidia,
                    ProviderId::Ollama,
                ],
            ),
            ("Paid per use", &[ProviderId::Claude, ProviderId::OpenaiCompatible]),
        ];
        let mut rows = vec![Self::heading("AI", &theme), switch];
        if current == ProviderId::Off {
            rows.push(
                div()
                    .pt(px(10.))
                    .text_size(px(ui::T_SM))
                    .text_color(theme.muted)
                    .child(crate::i18n::t("Choose where answers come from."))
                    .into_any_element(),
            );
        }
        for (title, ids) in groups {
            rows.push(Self::heading(title, &theme));
            let names = crate::i18n::t_with(
                "AI provider {title} {0}",
                &[
                    ("title", title),
                    ("0", &(ids.iter().map(|id| id.label()).collect::<Vec<_>>().join(" ")).to_string()),
                ],
            );
            rows.push(shown_row(title, Some(&names), || {
                // Two columns, so the chosen provider's options stay close.
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .pt(px(4.))
                    .children(ids.iter().map(|&id| {
                        let active = id == current;
                        div()
                            .id(id.key())
                            .w(px(255.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(ui::R_ROW_LG))
                            .cursor_pointer()
                            .when(active, |d| d.bg(ui::picked_on_raised(&theme)))
                            .when(!active, |d| d.hover(|d| d.bg(ui::hover_on_raised(&theme))))
                            .child(
                                div()
                                    .size(px(14.))
                                    .flex_none()
                                    .rounded_full()
                                    .border_2()
                                    .border_color(if active { theme.caret } else { theme.faint })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(active, |d| d.child(div().size(px(6.)).rounded_full().bg(theme.caret))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(div().text_size(px(ui::T_LG)).text_color(theme.foreground).child(id.label()))
                                    .child(
                                        div()
                                            .text_size(px(ui::T_XS))
                                            .line_height(px(15.))
                                            .text_color(theme.muted)
                                            .child(id.description()),
                                    ),
                            )
                            .active(|s| s.opacity(0.7))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_provider(id, cx)))
                    }))
                    .into_any_element()
            }));
        }
        if current == ProviderId::Off {
            return rows;
        }
        rows.push(Self::heading(&crate::i18n::t_with("{0} options", &[("0", (current.label()))]), &theme));
        // Google's terms, said where Antigravity is chosen (see the FAQ it links).
        if current == ProviderId::Antigravity {
            rows.push(Self::row(
                "Google's terms",
                Some(
                    "Antigravity's docs invite any editor to run `agy acp`, but its FAQ says using it from other \
                     apps isn't supported on personal plans, and Google has suspended accounts for it. Your account, \
                     your call: a Gemini API key avoids the question.",
                ),
                div(),
                &theme,
            ));
        }
        if current.is_acp() && current != ProviderId::AcpAgent {
            let program = current.acp_agent(&s.ai).map(|a| a.program).unwrap_or_default();
            let (status, detail) = match ai::find_cli(&program) {
                Some(path) => ("Installed".to_string(), path.display().to_string()),
                None => ("Not installed".to_string(), ai::install_hint(current).unwrap_or_default().to_string()),
            };
            rows.push(Self::row(
                &crate::i18n::t_with("The {program} command", &[("program", &program.to_string())]),
                Some(&detail),
                div().text_size(px(ui::T_MD)).text_color(theme.muted).child(status),
                &theme,
            ));
        }
        if current == ProviderId::AcpAgent {
            rows.push(Self::stacked_row(
                "Command",
                Some("What starts the agent's ACP side, run in the project (`my-agent --acp`)"),
                Self::wide_field(&self.address, &theme),
                &theme,
            ));
        }
        if matches!(current, ProviderId::ClaudeCode | ProviderId::Codex) {
            let program = if current == ProviderId::ClaudeCode { "claude" } else { "codex" };
            let (status, detail) = match ai::find_cli(program) {
                Some(path) => ("Installed".to_string(), path.display().to_string()),
                None => ("Not installed".to_string(), ai::install_hint(current).unwrap_or_default().to_string()),
            };
            rows.push(Self::row(
                &crate::i18n::t_with("The {program} command", &[("program", program)]),
                Some(&detail),
                div().text_size(px(ui::T_MD)).text_color(theme.muted).child(status),
                &theme,
            ));
        }
        if current.uses_api_key() {
            let get = current.key_url().map(|u| format!(" · get one at {u}")).unwrap_or_default();
            let (status, label) = match self.has_key {
                Some(true) => (
                    crate::i18n::t_with(
                        "Kept in {0}{get}",
                        &[("0", (crate::ai::KEY_STORE)), ("get", &get.to_string())],
                    ),
                    "Change…",
                ),
                Some(false) => (crate::i18n::t_with("Not set yet{get}", &[("get", &get.to_string())]), "Set API Key…"),
                // Not read yet this session (reading it can ask for permission).
                None => (
                    crate::i18n::t_with(
                        "Kept in {0}{get}",
                        &[("0", (crate::ai::KEY_STORE)), ("get", &get.to_string())],
                    ),
                    "Set API Key…",
                ),
            };
            rows.push(Self::row(
                "API key",
                Some(&status),
                Self::button("api-key", label, &theme).active(|s| s.opacity(0.7)).on_click(cx.listener(
                    |_, _: &ClickEvent, _, cx| cx.emit(SettingsPanelEvent::Run(Box::new(crate::workspace::SetApiKey))),
                )),
                &theme,
            ));
        }
        let model = s.ai.model(current);
        // An agent's models, as it names them; its own default first.
        if current.is_acp() {
            let detail = match &self.agent_models {
                None => "Asking it which it has…".to_string(),
                Some(Err(why)) => why.clone(),
                Some(Ok(_)) => "For answers and tasks; edits in the code too".to_string(),
            };
            let mut chips = vec![(String::new(), "Its default".to_string())];
            if let Some(Ok(models)) = &self.agent_models {
                chips.extend(models.iter().cloned());
            }
            let chosen = model.clone().unwrap_or_default();
            let input = self.model.clone();
            rows.push(Self::stacked_row(
                "Model",
                Some(&detail),
                div().flex().flex_wrap().gap(px(6.)).children(chips.into_iter().enumerate().map(|(i, (id, name))| {
                    let active = chosen == id;
                    let input = input.clone();
                    div()
                        .id(("agent-model", i))
                        .flex()
                        .items_center()
                        .h(px(ui::CONTROL))
                        .px(px(10.))
                        .rounded(px(ui::R_CONTROL))
                        .border_1()
                        .text_size(px(ui::T_SM))
                        .cursor_pointer()
                        .when(active, |d| {
                            d.border_color(theme.caret).bg(theme.accent_soft).text_color(theme.foreground)
                        })
                        .when(!active, |d| {
                            d.border_color(theme.line_strong)
                                .text_color(theme.muted)
                                .hover(|d| d.text_color(theme.foreground).bg(ui::hover_on_raised(&theme)))
                        })
                        .child(name)
                        .active(|s| s.opacity(0.7))
                        .on_click(move |_, _, cx| input.update(cx, |input, cx| input.set_text(&id, cx)))
                })),
                &theme,
            ));
        }
        if !current.is_acp() {
            rows.push(Self::stacked_row(
                "Model",
                Some(if matches!(current, ProviderId::ClaudeCode | ProviderId::Codex) {
                    "For edits, answers and tasks; when empty, the one chosen in the tool"
                } else {
                    "For edits, answers and tasks; when empty, the first one below"
                }),
                div().flex().flex_col().gap(px(8.)).child(Self::wide_field(&self.model, &theme)).child(
                    Self::model_chips(
                        "model",
                        self.chips_for(current, current.recommended()),
                        model,
                        &self.model,
                        &theme,
                    ),
                ),
                &theme,
            ));
        }
        if !current.efforts().is_empty() {
            let effort = s.ai.effort(current);
            let options = current.efforts().iter().map(|e| (*e, e.label().to_string())).collect();
            let key = current.key();
            rows.push(Self::row(
                "Thinking",
                Some("More is slower, and better on hard questions; suggestions always use the least"),
                Self::choices("effort", options, effort, &theme, cx, move |_, effort, cx| {
                    settings::update(cx, |s| s.ai.providers.entry(key.into()).or_default().effort = Some(effort))
                }),
                &theme,
            ));
        }
        if matches!(current, ProviderId::Nvidia | ProviderId::Ollama | ProviderId::OpenaiCompatible) {
            rows.push(Self::stacked_row(
                "Address",
                Some("Where the service answers, if not the usual place"),
                Self::wide_field(&self.address, &theme),
                &theme,
            ));
        }
        rows.push(Self::heading("AI suggestions", &theme));
        rows.push(Self::row(
            "Suggest code as you type",
            Some(&crate::i18n::t_with("Names from the file at once, then the AI's guess when you pause; {0} takes it, {1} a word, {2} a line, {3} another", &[("0", &(key(&crate::editor::AcceptGhost, cx)).to_string()), ("1", &(key(&crate::editor::AcceptGhostWord, cx)).to_string()), ("2", &(key(&crate::editor::AcceptGhostLine, cx)).to_string()), ("3", &(key(&crate::editor::NextGhost, cx)).to_string())])),
            Self::toggle("ai-completions", s.ai.completions, &theme, cx, |s| s.ai.completions = !s.ai.completions),
            &theme,
        ));
        if s.ai.completions {
            // Where they come from: the command line tools are too slow for this.
            let mut options: Vec<(Option<ProviderId>, String)> = Vec::new();
            if !current.is_cli() {
                options.push((None, "Same as answers".into()));
            }
            options.extend(
                ProviderId::FOR_SUGGESTIONS
                    .iter()
                    .filter(|p| current.is_cli() || **p != current)
                    .map(|p| (Some(*p), p.label().to_string())),
            );
            options.push((Some(ProviderId::Off), "Names only".into()));
            let chosen = s.ai.suggestions.filter(|p| !p.is_cli() && (current.is_cli() || *p != current));
            let detail = if current.is_cli() {
                format!(
                    "{} takes seconds to answer, too slow between two keystrokes: a fast model suggests instead. \
                     Mistral's Codestral fills in code best, and its key is free",
                    current.label()
                )
            } else {
                "The provider of answers, or a faster one just for this".to_string()
            };
            rows.push(Self::stacked_row(
                "Suggestions come from",
                Some(&detail),
                Self::choices("suggestions-from", options, chosen, &theme, cx, |this, value, cx| {
                    settings::update(cx, |s| s.ai.suggestions = value);
                    this.fill_provider_fields(cx);
                    cx.notify();
                }),
                &theme,
            ));
            let source = s.ai.suggestion_provider();
            if source != ProviderId::Off && source != current {
                if source.uses_api_key() {
                    let get = source.key_url().map(|u| format!(" · get one at {u}")).unwrap_or_default();
                    let (status, label) = match self.suggestions_key {
                        Some(true) => (
                            crate::i18n::t_with(
                                "Kept in {0}{get}",
                                &[("0", (crate::ai::KEY_STORE)), ("get", &get.to_string())],
                            ),
                            "Change…",
                        ),
                        _ => (crate::i18n::t_with("Not set yet{get}", &[("get", &get.to_string())]), "Set API Key…"),
                    };
                    rows.push(Self::row(
                        &crate::i18n::t_with("{0} key for suggestions", &[("0", (source.label()))]),
                        Some(&status),
                        Self::button("suggestions-key", label, &theme).active(|s| s.opacity(0.7)).on_click(
                            cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(SettingsPanelEvent::Run(Box::new(crate::workspace::SetSuggestionsKey)))
                            }),
                        ),
                        &theme,
                    ));
                } else if source == ProviderId::Ollama {
                    rows.push(Self::row(
                        "Suggestions on this computer",
                        Some("Ollama runs the model here, nothing leaves the computer: install it from ollama.com, then run “ollama pull qwen2.5-coder:1.5b”"),
                        div(),
                        &theme,
                    ));
                }
            }
            if source != ProviderId::Off {
                rows.push(Self::stacked_row(
                    "Model for suggestions",
                    Some("A code model that fills in the middle is best: fast, and it continues your code"),
                    div().flex().flex_col().gap(px(8.)).child(Self::wide_field(&self.completion_model, &theme)).child(
                        Self::model_chips(
                            "suggestion-model",
                            self.chips_for(source, source.recommended_for_suggestions()),
                            s.ai.completion_model(source),
                            &self.completion_model,
                            &theme,
                        ),
                    ),
                    &theme,
                ));
            }
        }
        rows.push(Self::row(
            "Ask and edit",
            Some(&crate::i18n::t_with(
                "{0} edits or answers at the cursor; “Ask About This File” is in {1}",
                &[
                    ("0", &(key(&crate::editor::InlineAssist, cx)).to_string()),
                    ("1", &(key(&crate::workspace::ShowCommands, cx)).to_string()),
                ],
            )),
            div(),
            &theme,
        ));
        // Tokens: what was used, and a limit if wanted.
        rows.push(Self::heading("AI usage", &theme));
        let month = crate::ai::usage::this_months();
        let used = if month.requests == 0 {
            "Nothing yet this month".to_string()
        } else {
            crate::i18n::t_with(
                "{0} tokens in {1} requests, {2} of them read from the provider's cache (cheaper, sooner)",
                &[
                    ("0", &(crate::ai::usage::short(month.usage.total())).to_string()),
                    ("1", &month.requests.to_string()),
                    ("2", &(crate::ai::usage::short(month.usage.cached)).to_string()),
                ],
            )
        };
        rows.push(Self::row("This month", Some(&used), div(), &theme));
        let limits: Vec<(Option<u64>, String)> = [None, Some(1_000_000), Some(5_000_000), Some(20_000_000)]
            .into_iter()
            .map(|l| (l, l.map_or("None".to_string(), crate::ai::usage::short)))
            .collect();
        let limit = s.ai.monthly_token_limit.filter(|l| *l > 0);
        rows.push(Self::row(
            "Monthly limit",
            Some("Tokens read and written; reached, AI waits for next month (suggestions too)"),
            Self::choices("token-limit", limits, limit, &theme, cx, |_, value, cx| {
                settings::update(cx, |s| s.ai.monthly_token_limit = value)
            }),
            &theme,
        ));
        rows
    }

    /// The keys shortcut `ix` has now (as settings.json writes them: "cmd-shift-l").
    fn keys_now(&self, ix: usize, cx: &App) -> Vec<String> {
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
    fn record_keys(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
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

    fn keyboard(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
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

impl Focusable for SettingsPanel {
    /// The search field: typing right away searches.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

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

#[cfg(test)]
mod tests {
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
}
