//! The Settings window (⌘,): every setting with a real control, in a few sections.
//! The JSON file stays one click away for anything not shown here.

mod ai_section;
mod appearance;
mod controls;
mod editing;
mod extension_list;
mod keyboard;
mod render;
mod servers;
#[cfg(test)]
mod tests;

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
}

impl Focusable for SettingsPanel {
    /// The search field: typing right away searches.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}
