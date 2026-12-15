//! AI on demand: where answers come from, and one blocking call that streams text back.
//!
//! API keys live in the system keychain (or an environment variable), never in settings.
//! Subscriptions are used through the official CLIs the person has installed and signed
//! into; Null never sees those logins.

pub mod acp;
pub mod agent;
pub mod context;
pub mod drawer;
pub mod ollama;
pub mod task;
pub mod usage;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::Stdio;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    #[default]
    Off,
    Nvidia,
    Ollama,
    OpenaiCompatible,
    Claude,
    ClaudeCode,
    Codex,
    /// Agents speaking ACP (see `acp`): the person's own program, signed in there.
    Antigravity,
    AcpAgent,
    Mistral,
    Groq,
    Gemini,
    #[serde(rename = "openrouter")]
    OpenRouter,
}

/// A model worth picking, with what it's good for.
pub struct Recommended {
    pub model: &'static str,
    pub note: &'static str,
}

impl ProviderId {
    pub fn label(self) -> &'static str {
        match self {
            ProviderId::Off => "Off",
            ProviderId::Nvidia => "NVIDIA",
            ProviderId::Ollama => "Ollama",
            ProviderId::OpenaiCompatible => "OpenAI",
            ProviderId::Claude => "Claude API",
            ProviderId::ClaudeCode => "Claude Code",
            ProviderId::Codex => "Codex",
            ProviderId::Antigravity => "Antigravity",
            ProviderId::AcpAgent => "ACP agent",
            ProviderId::Mistral => "Mistral",
            ProviderId::Groq => "Groq",
            ProviderId::Gemini => "Gemini",
            ProviderId::OpenRouter => "OpenRouter",
        }
    }

    /// One line on what it is and what it costs.
    pub fn description(self) -> &'static str {
        match self {
            ProviderId::Off => "No AI.",
            ProviderId::ClaudeCode => "Your Claude plan (Pro or Max), through the claude command line tool",
            ProviderId::Codex => "Your ChatGPT plan, through the codex command line tool",
            ProviderId::Antigravity => {
                "Your Google plan, through Antigravity's agy command (Google's terms: see Settings)"
            }
            ProviderId::AcpAgent => "Any agent that speaks the Agent Client Protocol, by its command",
            ProviderId::Claude => "The Anthropic API, paid per use, with an API key",
            ProviderId::OpenaiCompatible => "The OpenAI API, or any server that speaks it, with an API key",
            ProviderId::Mistral => "Free tier · Codestral makes the best suggestions while typing",
            ProviderId::Groq => "Free tier · very fast open models",
            ProviderId::Gemini => "Free tier on the Flash models",
            ProviderId::OpenRouter => "Free models (marked :free) and many paid ones, one key",
            ProviderId::Nvidia => "Free credits · NVIDIA's hosted open models",
            ProviderId::Ollama => "Models running on this computer. Free, private, no key",
        }
    }

    /// The key used in settings and the keychain.
    pub fn key(self) -> &'static str {
        match self {
            ProviderId::Off => "off",
            ProviderId::Nvidia => "nvidia",
            ProviderId::Ollama => "ollama",
            ProviderId::OpenaiCompatible => "openai_compatible",
            ProviderId::Claude => "claude",
            ProviderId::ClaudeCode => "claude_code",
            ProviderId::Codex => "codex",
            ProviderId::Antigravity => "antigravity",
            ProviderId::AcpAgent => "acp_agent",
            ProviderId::Mistral => "mistral",
            ProviderId::Groq => "groq",
            ProviderId::Gemini => "gemini",
            ProviderId::OpenRouter => "openrouter",
        }
    }

    /// The thinking levels this provider can be asked for (none: it can't be told).
    pub fn efforts(self) -> &'static [Effort] {
        use Effort::*;
        match self {
            ProviderId::Off | ProviderId::Ollama | ProviderId::Mistral => &[],
            // (Another agent's thinking, if it has any, is chosen in it.)
            ProviderId::AcpAgent => &[],
            ProviderId::Antigravity => &[Auto, Low, Medium, High],
            // Nemotron's thinking is on or off.
            ProviderId::Nvidia => &[Off, Medium],
            // Opus 5.5 always thinks a little; "low" is the least.
            ProviderId::Claude => &[Low, Medium, High],
            ProviderId::Groq => &[Low, Medium, High],
            ProviderId::Gemini => &[Off, Low, Medium, High],
            ProviderId::OpenRouter => &[Auto, Off, Low, Medium, High],
            ProviderId::OpenaiCompatible | ProviderId::ClaudeCode | ProviderId::Codex => &[Auto, Low, Medium, High],
        }
    }

    /// Quick enough for small edits and short answers; raise it in Settings for harder work.
    pub fn default_effort(self) -> Effort {
        match self {
            // NVIDIA's thinking can turn a one-second edit into a thirty-second one.
            ProviderId::Nvidia | ProviderId::Gemini => Effort::Off,
            ProviderId::OpenaiCompatible => Effort::Auto,
            ProviderId::Off | ProviderId::Ollama | ProviderId::Mistral => Effort::Auto,
            _ => Effort::Low,
        }
    }

    /// Every provider, Off first.
    pub const ALL: [ProviderId; 13] = [
        ProviderId::Off,
        ProviderId::Nvidia,
        ProviderId::Ollama,
        ProviderId::OpenaiCompatible,
        ProviderId::Claude,
        ProviderId::ClaudeCode,
        ProviderId::Codex,
        ProviderId::Antigravity,
        ProviderId::AcpAgent,
        ProviderId::Mistral,
        ProviderId::Groq,
        ProviderId::Gemini,
        ProviderId::OpenRouter,
    ];

    /// A command line tool on the computer (Claude Code, Codex): seconds to start each time.
    pub fn is_cli(self) -> bool {
        matches!(self, ProviderId::ClaudeCode | ProviderId::Codex) || self.is_acp()
    }

    /// An agent Null talks to over ACP (see `acp`).
    pub fn is_acp(self) -> bool {
        matches!(self, ProviderId::Antigravity | ProviderId::AcpAgent)
    }

    /// The agent to start, for one that speaks ACP (an ACP agent: its command, set in
    /// Settings, kept as its address).
    pub fn acp_agent(self, settings: &AiSettings) -> Option<crate::ai::acp::Agent> {
        match self {
            ProviderId::Antigravity => Some(crate::ai::acp::Agent::antigravity()),
            ProviderId::AcpAgent => settings.base_url(self).and_then(|c| crate::ai::acp::Agent::other(&c)),
            _ => None,
        }
    }

    /// Where suggestions while typing can come from: quick enough to answer between two
    /// keystrokes. (Not the command line tools.)
    pub const FOR_SUGGESTIONS: [ProviderId; 8] = [
        ProviderId::Mistral,
        ProviderId::Nvidia,
        ProviderId::Ollama,
        ProviderId::Groq,
        ProviderId::Gemini,
        ProviderId::OpenRouter,
        ProviderId::Claude,
        ProviderId::OpenaiCompatible,
    ];

    /// Whether this provider takes an API key (Ollama and the CLIs don't).
    pub fn uses_api_key(self) -> bool {
        !matches!(self, ProviderId::Off | ProviderId::Ollama | ProviderId::ClaudeCode | ProviderId::Codex)
            && !self.is_acp()
    }

    fn key_env(self) -> Option<&'static str> {
        match self {
            ProviderId::Nvidia => Some("NVIDIA_API_KEY"),
            ProviderId::OpenaiCompatible => Some("OPENAI_API_KEY"),
            ProviderId::Claude => Some("ANTHROPIC_API_KEY"),
            ProviderId::Mistral => Some("MISTRAL_API_KEY"),
            ProviderId::Groq => Some("GROQ_API_KEY"),
            ProviderId::Gemini => Some("GEMINI_API_KEY"),
            ProviderId::OpenRouter => Some("OPENROUTER_API_KEY"),
            _ => None,
        }
    }

    /// Where to get a key, for the key prompt.
    pub fn key_url(self) -> Option<&'static str> {
        match self {
            ProviderId::Nvidia => Some("build.nvidia.com"),
            ProviderId::OpenaiCompatible => Some("platform.openai.com/api-keys"),
            ProviderId::Claude => Some("console.anthropic.com"),
            ProviderId::Mistral => Some("console.mistral.ai"),
            ProviderId::Groq => Some("console.groq.com/keys"),
            ProviderId::Gemini => Some("aistudio.google.com/apikey"),
            ProviderId::OpenRouter => Some("openrouter.ai/keys"),
            _ => None,
        }
    }

    pub fn default_base_url(self) -> Option<&'static str> {
        match self {
            ProviderId::Nvidia => Some("https://integrate.api.nvidia.com/v1"),
            ProviderId::Ollama => Some("http://localhost:11434/v1"),
            ProviderId::OpenaiCompatible => Some("https://api.openai.com/v1"),
            ProviderId::Mistral => Some("https://api.mistral.ai/v1"),
            ProviderId::Groq => Some("https://api.groq.com/openai/v1"),
            ProviderId::Gemini => Some("https://generativelanguage.googleapis.com/v1beta/openai"),
            ProviderId::OpenRouter => Some("https://openrouter.ai/api/v1"),
            _ => None,
        }
    }

    pub fn default_model(self) -> Option<&'static str> {
        match self {
            // The command line tools use the model chosen in them, unless one is set here.
            ProviderId::ClaudeCode | ProviderId::Codex => None,
            p if p.is_acp() => None,
            _ => self.recommended().first().map(|r| r.model),
        }
    }

    /// Models worth picking for answers and edits, the default first.
    pub fn recommended(self) -> &'static [Recommended] {
        match self {
            ProviderId::Off | ProviderId::Antigravity | ProviderId::AcpAgent => &[],
            ProviderId::Claude => &[
                Recommended { model: "claude-opus-5-5", note: "strongest" },
                Recommended { model: "claude-sonnet-5-5", note: "balanced" },
                Recommended { model: "claude-haiku-4-5", note: "fastest" },
            ],
            ProviderId::ClaudeCode => &[
                Recommended { model: "sonnet", note: "balanced" },
                Recommended { model: "opus", note: "strongest" },
                Recommended { model: "haiku", note: "fastest" },
            ],
            ProviderId::Codex | ProviderId::OpenaiCompatible => &[
                Recommended { model: "gpt-6.1-sol", note: "balanced" },
                Recommended { model: "gpt-6-astra", note: "strongest" },
                Recommended { model: "gpt-6-luna", note: "fastest" },
            ],
            ProviderId::Mistral => &[
                Recommended { model: "mistral-medium-latest", note: "strongest" },
                Recommended { model: "mistral-small-latest", note: "fast" },
            ],
            ProviderId::Groq => &[
                Recommended { model: "openai/gpt-oss-120b", note: "strongest" },
                Recommended { model: "qwen/qwen3.8-27b", note: "balanced" },
                Recommended { model: "openai/gpt-oss-20b", note: "fastest" },
            ],
            // (The "-latest" names follow Google's newest of each kind: they don't go away.)
            ProviderId::Gemini => &[
                Recommended { model: "gemini-3.8-flash", note: "balanced, free" },
                Recommended { model: "gemini-flash-lite-latest", note: "fastest, free" },
                Recommended { model: "gemini-3.1-pro-preview", note: "strongest, paid" },
            ],
            // Free models come and go there; `openrouter/free` is whichever free one is up.
            ProviderId::OpenRouter => &[
                Recommended { model: "nvidia/nemotron-3.5-super-vl:free", note: "balanced, free" },
                Recommended { model: "nvidia/nemotron-3-ultra-550b-a55b:free", note: "strongest, free" },
                Recommended { model: "openrouter/free", note: "any free model that's up" },
            ],
            ProviderId::Nvidia => &[
                Recommended { model: "nvidia/nemotron-3.5-super-vl-120b-a12b", note: "balanced" },
                Recommended { model: "nvidia/nemotron-3-ultra-550b-a55b", note: "strongest" },
                Recommended { model: "nvidia/nemotron-3.5-lightning-30b-a3b", note: "fast" },
            ],
            ProviderId::Ollama => &[
                Recommended { model: "qwen2.5-coder:7b", note: "for code" },
                Recommended { model: "qwen2.5-coder:14b", note: "stronger, slower" },
            ],
        }
    }

    /// Models worth picking for suggestions while typing, the default first. Fill-in-the-middle
    /// code models where the provider has them: fast, and they continue the code.
    pub fn recommended_for_suggestions(self) -> &'static [Recommended] {
        match self {
            // (Its fill-in-the-middle models are gone from the free tier.)
            ProviderId::Nvidia => &[
                Recommended { model: "poolside/laguna-xs-2.1", note: "fastest, for code" },
                Recommended { model: "nvidia/nemotron-3.5-lightning-30b-a3b", note: "fast" },
            ],
            ProviderId::Ollama => &[
                Recommended { model: "qwen2.5-coder:1.5b", note: "fills in code" },
                Recommended { model: "qwen2.5-coder:7b", note: "better, slower" },
            ],
            ProviderId::Mistral => &[Recommended { model: "codestral-latest", note: "fills in code" }],
            ProviderId::Claude => &[Recommended { model: "claude-haiku-4-5", note: "fastest" }],
            ProviderId::Groq => &[
                Recommended { model: "qwen/qwen3.8-27b", note: "fastest" },
                Recommended { model: "openai/gpt-oss-20b", note: "fast" },
            ],
            ProviderId::Gemini => &[Recommended { model: "gemini-flash-lite-latest", note: "fastest" }],
            ProviderId::OpenRouter => {
                &[Recommended { model: "nvidia/nemotron-3.5-lightning:free", note: "fast, free" }]
            }
            ProviderId::OpenaiCompatible => &[Recommended { model: "gpt-6-luna", note: "fastest" }],
            ProviderId::Off | ProviderId::ClaudeCode | ProviderId::Codex => &[],
            ProviderId::Antigravity | ProviderId::AcpAgent => &[],
        }
    }
}

/// How much a model thinks before answering: more is slower and, for hard
/// questions, better. Not every provider has every level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    /// Send nothing: the model decides.
    Auto,
    Off,
    Low,
    Medium,
    High,
}

impl Effort {
    pub fn label(self) -> &'static str {
        match self {
            Effort::Auto => "Model's default",
            Effort::Off => "Off",
            Effort::Low => "Low",
            Effort::Medium => "Medium",
            Effort::High => "High",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Effort::Auto => "auto",
            Effort::Off => "off",
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
        }
    }
}

/// Models Null once suggested that no longer answer (NVIDIA's free tier, October 2026; the
/// free models of November 2026): a saved one gives way to the provider's default.
const RETIRED: &[&str] = &[
    "deepseek-ai/deepseek-v4.1-flash",
    "mistralai/codestral-22b-instruct-v0.1",
    "bigcode/starcoder2-15b",
    "google/codegemma-7b",
    "nvidia/nemotron-3-super-120b-a12b",
    "z-ai/glm-5.3",
    "llama-3.3-70b-versatile",
    "llama-3.1-8b-instant",
    "gemini-3.5-flash-lite",
    "qwen/qwen3.8-27b:free",
    "nvidia/nemotron-3-super-120b-a12b:free",
    "poolside/laguna-s-2.1:free",
    "cohere/north-mini-code:free",
];

/// Models found gone while Null runs, with the one of the same provider that answered
/// instead: asked straight away from then on.
static REPLACED: std::sync::Mutex<Vec<(ProviderId, String, String)>> = std::sync::Mutex::new(Vec::new());

/// `model` of `id`, or what answers in its place since it was found gone.
fn in_place_of(id: ProviderId, model: String) -> String {
    let replaced = REPLACED.lock().unwrap_or_else(|e| e.into_inner());
    replaced.iter().find(|(p, gone, _)| *p == id && *gone == model).map(|(.., now)| now.clone()).unwrap_or(model)
}

/// What to tell about models that didn't answer and the ones that did instead, for a
/// notice: taken once.
static MODEL_NOTES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn take_model_note() -> Option<String> {
    let mut notes = MODEL_NOTES.lock().unwrap_or_else(|e| e.into_inner());
    (!notes.is_empty()).then(|| notes.remove(0))
}

/// Per-provider overrides, e.g. `"nvidia": { "model": "qwen/qwen3-coder-480b-a35b-instruct" }`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// A faster model for suggestions while typing; the usual one when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_model: Option<String>,
    /// How much the model thinks first; the provider's default when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
    /// The older on/off switch for thinking, still read from existing settings files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "AiSettingsFile")]
pub struct AiSettings {
    /// The master switch: when off, no AI appears anywhere, whatever the provider. Off
    /// until it's turned on.
    pub enabled: bool,
    pub provider: ProviderId,
    /// Ghost completions: the AI's guess at what comes next, shown faintly at the caret.
    pub completions: bool,
    /// Where those guesses come from, when not from `provider`: the command line tools are
    /// too slow for them. `Off` is names from the file only; unset, the same as answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestions: Option<ProviderId>,
    /// Tokens a month, read and written together; reached, no more requests until the next.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monthly_token_limit: Option<u64>,
    #[serde(flatten)]
    pub providers: HashMap<String, ProviderSettings>,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: ProviderId::Off,
            completions: false,
            suggestions: None,
            monthly_token_limit: None,
            providers: HashMap::new(),
        }
    }
}

/// AI's settings as a file has them. Files only hold what differs from the defaults, and
/// AI used to be on by default: a file with a provider chosen but no `enabled` was someone
/// using AI, and it stays on for them.
#[derive(Deserialize)]
#[serde(default)]
struct AiSettingsFile {
    enabled: Option<bool>,
    provider: ProviderId,
    completions: bool,
    suggestions: Option<ProviderId>,
    monthly_token_limit: Option<u64>,
    #[serde(flatten)]
    providers: HashMap<String, ProviderSettings>,
}

impl Default for AiSettingsFile {
    fn default() -> Self {
        Self {
            enabled: None,
            provider: ProviderId::Off,
            completions: false,
            suggestions: None,
            monthly_token_limit: None,
            providers: HashMap::new(),
        }
    }
}

impl From<AiSettingsFile> for AiSettings {
    fn from(file: AiSettingsFile) -> Self {
        Self {
            enabled: file.enabled.unwrap_or(file.provider != ProviderId::Off),
            provider: file.provider,
            completions: file.completions,
            suggestions: file.suggestions,
            monthly_token_limit: file.monthly_token_limit,
            providers: file.providers,
        }
    }
}

impl AiSettings {
    /// The provider to use, or Off when AI is switched off.
    pub fn active(&self) -> ProviderId {
        if self.enabled { self.provider } else { ProviderId::Off }
    }

    /// Whether AI can be asked: on, with a provider chosen. What shows anything AI.
    pub fn ready(&self) -> bool {
        self.active() != ProviderId::Off
    }

    /// Where suggestions while typing would come from, switches aside: the one chosen for
    /// them, else the provider of answers; never a command line tool (Off then: names only).
    pub fn suggestion_provider(&self) -> ProviderId {
        let source = self.suggestions.unwrap_or(self.provider);
        if source.is_cli() { ProviderId::Off } else { source }
    }

    /// These settings as suggestions use them: their provider in `provider`, so everything
    /// that asks goes there. None when suggestions don't come from an AI.
    pub fn for_suggestions(&self) -> Option<AiSettings> {
        let source = self.suggestion_provider();
        (self.enabled && self.completions && source != ProviderId::Off)
            .then(|| AiSettings { provider: source, ..self.clone() })
    }

    /// Suggestions are wanted while answers come from a command line tool, and where they
    /// should come from hasn't been said: worth asking, once.
    pub fn suggestions_unchosen(&self) -> bool {
        self.enabled && self.completions && self.provider.is_cli() && self.suggestions.is_none()
    }

    pub fn model(&self, id: ProviderId) -> Option<String> {
        self.providers
            .get(id.key())
            .and_then(|p| p.model.clone())
            .filter(|m| !m.is_empty() && !RETIRED.contains(&m.as_str()))
            .or(id.default_model().map(str::to_owned))
            .map(|m| in_place_of(id, m))
    }

    /// The model for suggestions while typing: the one set for them, else a fast default.
    pub fn completion_model(&self, id: ProviderId) -> Option<String> {
        self.providers
            .get(id.key())
            .and_then(|p| p.completion_model.clone())
            .filter(|m| !m.is_empty() && !RETIRED.contains(&m.as_str()))
            .or_else(|| id.recommended_for_suggestions().first().map(|r| r.model.to_string()))
            .map(|m| in_place_of(id, m))
    }

    /// How much the model thinks: the level set for this provider (if it offers it),
    /// else its default.
    pub fn effort(&self, id: ProviderId) -> Effort {
        let saved = self.providers.get(id.key());
        saved
            .and_then(|p| p.effort.or(p.reasoning.map(|on| if on { Effort::Medium } else { Effort::Off })))
            .filter(|e| id.efforts().contains(e))
            .unwrap_or(id.default_effort())
    }

    pub(crate) fn base_url(&self, id: ProviderId) -> Option<String> {
        self.providers
            .get(id.key())
            .and_then(|p| p.base_url.clone())
            .filter(|u| !u.is_empty())
            .or(id.default_base_url().map(str::to_owned))
    }
}

const KEYCHAIN_SERVICE: &str = "Null IDE";

/// Keys read from the keychain this session, by provider. Reading the keychain can make
/// macOS ask for permission (always, for a freshly built unsigned binary), so it's read
/// at most once per launch, and only when a request needs the key.
static KEYS: std::sync::Mutex<Option<HashMap<&'static str, Option<String>>>> = std::sync::Mutex::new(None);

fn env_key(id: ProviderId) -> Option<String> {
    id.key_env().and_then(|v| std::env::var(v).ok()).filter(|k| !k.trim().is_empty())
}

/// The provider's key: its usual environment variable first, then the keychain.
pub fn api_key(id: ProviderId) -> Option<String> {
    if let Some(key) = env_key(id) {
        return Some(key);
    }
    // (A QA run never reads the person's keychain.)
    if crate::system_clipboard::kept_apart() {
        return None;
    }
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    keys.get_or_insert_with(HashMap::new)
        .entry(id.key())
        .or_insert_with(|| {
            keyring::Entry::new(KEYCHAIN_SERVICE, id.key())
                .ok()
                .and_then(|e| e.get_password().ok())
                .filter(|k| !k.trim().is_empty())
        })
        .clone()
}

/// Whether a key is known to be set, without touching the keychain: None when it
/// hasn't been read yet this session.
pub fn known_key(id: ProviderId) -> Option<bool> {
    if env_key(id).is_some() {
        return Some(true);
    }
    let keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    keys.as_ref().and_then(|k| k.get(id.key())).map(Option::is_some)
}

/// Deletes every API key Null saved in the system's keychain (when it's uninstalled):
/// how many there were.
pub fn forget_api_keys() -> usize {
    if cfg!(test) || crate::system_clipboard::kept_apart() {
        return 0;
    }
    ProviderId::ALL
        .into_iter()
        .filter(|id| id.uses_api_key())
        .filter(|id| keyring::Entry::new(KEYCHAIN_SERVICE, id.key()).is_ok_and(|e| e.delete_credential().is_ok()))
        .count()
}

pub fn store_api_key(id: ProviderId, key: &str) -> Result<(), String> {
    // (Nor changes it: a key typed in one is the person's to keep or not.)
    if crate::system_clipboard::kept_apart() {
        return Err("Keys aren't kept in a QA run.".into());
    }
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, id.key()).map_err(|e| e.to_string())?;
    let key = key.trim();
    let keep = |entry: &keyring::Entry| {
        if key.is_empty() { entry.delete_credential().or(Ok(())) } else { entry.set_password(key) }
    };
    match keep(&entry) {
        // Linux with no keyring yet (a first login over remote desktop, a bare window
        // manager): the usual one made (the desktop asks for its password), then again.
        #[cfg(all(unix, not(target_os = "macos")))]
        Err(keyring::Error::NoStorageAccess(_)) => {
            make_default_keyring()?;
            keep(&entry).map_err(|e| no_keyring(e.to_string()))?;
        }
        result => result.map_err(|e| no_keyring(e.to_string()))?,
    }
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    keys.get_or_insert_with(HashMap::new).insert(id.key(), (!key.is_empty()).then(|| key.to_string()));
    Ok(())
}

/// What went wrong keeping a key, and the way round it: the provider's environment
/// variable, read before the key store.
fn no_keyring(error: String) -> String {
    format!("{error}. The key can also come from its environment variable (as NVIDIA_API_KEY).")
}

/// The Secret Service's default keyring, made when there's none ("Login", as GNOME's is):
/// the desktop asks for the password that locks it.
#[cfg(all(unix, not(target_os = "macos")))]
fn make_default_keyring() -> Result<(), String> {
    use secret_service::{EncryptionType, blocking::SecretService};
    let failed = |e: secret_service::Error| no_keyring(format!("No keyring to keep it in ({e})"));
    let service = SecretService::connect(EncryptionType::Dh).map_err(failed)?;
    if service.get_default_collection().is_ok() {
        return Ok(());
    }
    service.create_collection("Login", "default").map(|_| ()).map_err(failed)
}

#[derive(Clone, Default)]
pub struct Prompt {
    pub system: String,
    /// What stays the same from one request to the next (the project's conventions, the
    /// file): sent first, so providers can take it from their cache, and marked for it
    /// where that's asked for (Anthropic's).
    pub context: String,
    pub user: String,
    /// A different model than the provider's usual one (a fast one for suggestions).
    pub model: Option<String>,
    /// Caps the answer's length, which also makes it come back sooner.
    pub max_tokens: Option<u32>,
    /// A different thinking level than the provider's (the least, for suggestions).
    pub effort: Option<Effort>,
    /// More varied answers (for another option); the usual when unset.
    pub temperature: Option<f32>,
    /// Where an agent works (the project): an ACP agent's session starts there.
    pub root: Option<std::path::PathBuf>,
    /// The conversation this carries on, for agents that remember one (ACP's): asked in
    /// the same session, `user` being then only the new question.
    pub thread: Option<u64>,
}

impl Prompt {
    /// The context and the request as one message, context first.
    pub fn user_text(&self) -> String {
        if self.context.is_empty() { self.user.clone() } else { format!("{}\n\n{}", self.context, self.user) }
    }
}

pub enum AiEvent {
    Text(String),
    /// An agent answering looked at something on the way ("Read src/a.rs").
    Step(String),
    /// An agent answering ran a command (in its sandbox), as typed.
    Ran(String),
    /// An agent answering wanted to change files or run something, and wasn't let (a
    /// question isn't a job): what it wanted.
    Wanted(String),
    Done,
    Failed(String),
}

/// Where API keys are kept, as this platform calls it ("in the keychain").
pub const KEY_STORE: &str = if cfg!(target_os = "macos") {
    "the keychain"
} else if cfg!(target_os = "windows") {
    "Windows Credential Manager"
} else {
    "the system keyring"
};

/// Requests asked for (⌘I, a question, a commit message) still on their way…
static WORKING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// …and when one last failed.
static FAILED_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Whether AI is answering something asked of it (not a suggestion while typing): what its
/// dot in the status bar shows.
pub fn working() -> bool {
    WORKING.load(std::sync::atomic::Ordering::Relaxed) > 0
}

/// Whether a request failed in the last few seconds.
pub fn failed_lately() -> bool {
    FAILED_AT.lock().ok().and_then(|at| *at).is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(8))
}

/// Counts a request as working while it lives, even if it panics on the way.
struct Working;

impl Working {
    fn start() -> Self {
        WORKING.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Working
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        WORKING.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Runs [`ask`] on its own thread and streams what happens, lighting AI's dot while it
/// runs. Dropping the receiver stops listening; the request itself finishes in the background.
pub fn stream(settings: AiSettings, prompt: Prompt) -> futures::channel::mpsc::UnboundedReceiver<AiEvent> {
    stream_with(settings, prompt, true)
}

/// [`stream`] for suggestions while typing: AI's dot stays out of it.
pub fn stream_quietly(settings: AiSettings, prompt: Prompt) -> futures::channel::mpsc::UnboundedReceiver<AiEvent> {
    stream_with(settings, prompt, false)
}

fn stream_with(
    settings: AiSettings,
    prompt: Prompt,
    shown: bool,
) -> futures::channel::mpsc::UnboundedReceiver<AiEvent> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    std::thread::Builder::new()
        .name("ai-request".into())
        .spawn(move || {
            let working = shown.then(Working::start);
            let (text_tx, other_tx) = (tx.clone(), tx.clone());
            let result = ask_with(
                &settings,
                &prompt,
                &mut |text| {
                    text_tx.unbounded_send(AiEvent::Text(text.to_string())).ok();
                },
                &mut |event| {
                    other_tx.unbounded_send(event).ok();
                },
            );
            drop(working);
            if shown
                && result.is_err()
                && let Ok(mut at) = FAILED_AT.lock()
            {
                *at = Some(std::time::Instant::now());
            }
            tx.unbounded_send(match result {
                Ok(()) => AiEvent::Done,
                Err(message) => AiEvent::Failed(message),
            })
            .ok();
        })
        .ok();
    rx
}

/// Models sometimes wrap code in a markdown fence despite being asked not to.
pub fn strip_code_fence(text: &str) -> String {
    let trimmed = text.trim_matches('\n');
    let mut lines: Vec<&str> = trimmed.lines().collect();
    if lines.first().is_some_and(|l| l.trim_start().starts_with("```")) {
        lines.remove(0);
        if lines.last().is_some_and(|l| l.trim() == "```") {
            lines.pop();
        }
    }
    lines.join("\n")
}

/// Asks the configured provider and calls `on_text` as the answer arrives.
/// Blocking: run it off the UI thread. Errors are written for people, not logs.
#[cfg(test)]
pub fn ask(settings: &AiSettings, prompt: &Prompt, on_text: &mut dyn FnMut(&str)) -> Result<(), String> {
    ask_with(settings, prompt, on_text, &mut |_| {})
}

/// [`ask`], an agent's steps on the way told to `on_other`.
fn ask_with(
    settings: &AiSettings,
    prompt: &Prompt,
    on_text: &mut dyn FnMut(&str),
    on_other: &mut dyn FnMut(AiEvent),
) -> Result<(), String> {
    // Text hidden in characters that show nothing isn't the person's to give the model.
    let prompt = &Prompt {
        system: crate::editor::invisible::without_hidden(&prompt.system).0,
        context: crate::editor::invisible::without_hidden(&prompt.context).0,
        user: crate::editor::invisible::without_hidden(&prompt.user).0,
        ..prompt.clone()
    };
    let started = std::time::Instant::now();
    let mut first = None;
    let result = ask_inner(
        settings,
        prompt,
        &mut |text| {
            first.get_or_insert_with(|| started.elapsed());
            on_text(text)
        },
        on_other,
    );
    let model = prompt.model.clone().or_else(|| settings.model(settings.active()));
    log_request(settings, "ask", model.as_deref(), started, first, &result);
    result
}

fn ask_inner(
    settings: &AiSettings,
    prompt: &Prompt,
    on_text: &mut dyn FnMut(&str),
    on_other: &mut dyn FnMut(AiEvent),
) -> Result<(), String> {
    let id = settings.active();
    within_limit(settings.monthly_token_limit)?;
    let effort = prompt.effort.filter(|e| id.efforts().contains(e)).unwrap_or(settings.effort(id));
    let model = prompt.model.clone().or_else(|| settings.model(id));
    match id {
        ProviderId::Off => Err(if cfg!(target_os = "macos") {
            "AI is off. Turn it on in Settings → AI (⌘,).".into()
        } else {
            "AI is off. Turn it on in Settings → AI (Ctrl+,).".into()
        }),
        ProviderId::Claude => {
            let key = api_key(id).ok_or_else(|| missing_key(id))?;
            claude_api(&model.unwrap_or_default(), &key, effort, prompt, on_text)
        }
        ProviderId::ClaudeCode => claude_code(model, effort, prompt, on_text),
        ProviderId::Codex => codex(model, effort, prompt, on_text),
        id if id.is_acp() => acp_ask(id, settings, prompt, on_text, on_other),
        _ => {
            let base = settings.base_url(id).unwrap_or_default();
            let model = model.ok_or_else(|| format!("Choose a model for {} in Settings → AI.", id.label()))?;
            let key = api_key(id);
            // A custom OpenAI-compatible server may not need a key; OpenAI's own does.
            let keyless =
                id == ProviderId::Ollama || (id == ProviderId::OpenaiCompatible && !base.contains("api.openai.com"));
            if key.is_none() && !keyless {
                return Err(missing_key(id));
            }
            let first = match chat(id, &base, &model, key.as_deref(), effort, prompt, on_text) {
                Err(Failure::Refused(status, body)) => (status, body),
                other => return other.map_err(Failure::into_message),
            };
            let Some(why) = unavailable(first.0, &first.1) else {
                return Err(error_message(first.0, &first.1));
            };
            // Another of the provider's models, among those it still offers.
            let offered = offered_models(&base, key.as_deref());
            let suggesting = prompt.model.is_some();
            let mut picks: Vec<&str> = if suggesting {
                id.recommended_for_suggestions().iter().chain(id.recommended()).map(|r| r.model).collect()
            } else {
                id.recommended().iter().chain(id.recommended_for_suggestions()).map(|r| r.model).collect()
            };
            let mut seen = std::collections::HashSet::new();
            picks.retain(|m| seen.insert(*m));
            let others = picks
                .into_iter()
                .filter(|m| *m != model && offered.as_ref().is_none_or(|o| o.iter().any(|x| x == m)))
                .take(2);
            for other in others {
                match chat(id, &base, other, key.as_deref(), effort, prompt, on_text) {
                    Ok(()) => {
                        let note = match why {
                            Unavailable::Gone => {
                                REPLACED.lock().unwrap_or_else(|e| e.into_inner()).push((
                                    id,
                                    model.clone(),
                                    other.to_string(),
                                ));
                                format!(
                                    "{model} is no longer offered by {}: {other} answered instead. Choose another in Settings → AI.",
                                    id.label()
                                )
                            }
                            Unavailable::Busy => format!("{model} was busy: {other} answered instead."),
                        };
                        MODEL_NOTES.lock().unwrap_or_else(|e| e.into_inner()).push(note);
                        return Ok(());
                    }
                    Err(Failure::Refused(status, body)) if unavailable(status, &body).is_some() => continue,
                    Err(failure) => return Err(failure.into_message()),
                }
            }
            Err(error_message(first.0, &first.1))
        }
    }
}

/// [`openai_compatible`], asked again without a thinking level when the model refuses the
/// one asked for (Gemini 3.8 Flash has no "minimal"): it then thinks as it does by default.
fn chat(
    id: ProviderId,
    base: &str,
    model: &str,
    key: Option<&str>,
    effort: Effort,
    prompt: &Prompt,
    on_text: &mut dyn FnMut(&str),
) -> Result<(), Failure> {
    match openai_compatible(id, base, model, key, effort, prompt, on_text) {
        Err(Failure::Refused(400, body)) if effort != Effort::Auto && about_thinking(&body) => {
            openai_compatible(id, base, model, key, Effort::Auto, prompt, on_text)
        }
        other => other,
    }
}

fn about_thinking(body: &str) -> bool {
    let body = body.to_lowercase();
    ["thinking", "reasoning"].iter().any(|w| body.contains(w))
}

/// How a request to an OpenAI-style service failed.
enum Failure {
    /// The service answered with an error status, and this body.
    Refused(u16, String),
    /// Anything else, said for people.
    Other(String),
}

impl Failure {
    fn into_message(self) -> String {
        match self {
            Failure::Refused(status, body) => error_message(status, &body),
            Failure::Other(message) => message,
        }
    }
}

/// Why a model didn't answer when another of the same provider might.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unavailable {
    /// No longer offered (or not to this key, as a free model gone paid).
    Gone,
    /// Too busy or rate-limited just now.
    Busy,
}

fn unavailable(status: u16, body: &str) -> Option<Unavailable> {
    let body = body.to_lowercase();
    match status {
        404 | 410 if body.contains("model") => Some(Unavailable::Gone),
        400 if body.contains("model")
            && ["not found", "does not exist", "no longer", "unavailable", "end of life", "invalid model"]
                .iter()
                .any(|w| body.contains(w)) =>
        {
            Some(Unavailable::Gone)
        }
        429 | 503 | 529 => Some(Unavailable::Busy),
        _ => None,
    }
}

/// The models an OpenAI-style service offers (its `/models`), asked once a while; None
/// when it doesn't say.
fn offered_models(base: &str, key: Option<&str>) -> Option<Vec<String>> {
    static ASKED: std::sync::Mutex<Vec<(String, std::time::Instant, Vec<String>)>> = std::sync::Mutex::new(Vec::new());
    let fresh = std::time::Duration::from_secs(600);
    if let Some((.., models)) =
        ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(b, at, _)| b == base && at.elapsed() < fresh)
    {
        return Some(models.clone());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(8)))
        .build()
        .into();
    let mut request = agent.get(&format!("{}/models", base.trim_end_matches('/')));
    if let Some(key) = key {
        request = request.header("Authorization", &format!("Bearer {key}"));
    }
    let mut response = request.call().ok()?;
    if response.status().as_u16() >= 400 {
        return None;
    }
    let list: Value = response.body_mut().read_json().ok()?;
    let models = model_ids(&list);
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    asked.retain(|(b, ..)| b != base);
    asked.push((base.to_string(), std::time::Instant::now(), models.clone()));
    Some(models)
}

/// The model names in a `/models` answer (Google's start `models/`).
fn model_ids(list: &Value) -> Vec<String> {
    list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str())
        .map(|id| id.strip_prefix("models/").unwrap_or(id).to_string())
        .collect()
}

/// The monthly limit, if one is set: reached, nothing more is sent until next month.
pub(crate) fn within_limit(limit: Option<u64>) -> Result<(), String> {
    let Some(limit) = limit.filter(|l| *l > 0) else { return Ok(()) };
    let used = crate::ai::usage::this_months().usage.total();
    if used < limit {
        return Ok(());
    }
    Err(format!(
        "This month's AI limit is reached: {} of {} tokens. Raise it in Settings → AI.",
        crate::ai::usage::short(used),
        crate::ai::usage::short(limit)
    ))
}

pub(crate) fn missing_key(id: ProviderId) -> String {
    let get = id.key_url().map(|u| format!(" (get one at {u})")).unwrap_or_default();
    format!("No API key for {}{get}. Add it in Settings → AI.", id.label())
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).build().into()
}

/// How long a hosted service may take to start a streamed answer. NVIDIA's free models can
/// hold a request in a queue for minutes, with nothing to show for it.
const START_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);

/// The agent for a streamed answer from `base`: it gives up on a hosted service that hasn't
/// started answering in time. A model on this computer may be loading first, so it gets as
/// long as it needs.
fn streaming_agent(base: &str) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_recv_response(start_limit(base)).build().into()
}

fn start_limit(base: &str) -> Option<std::time::Duration> {
    let local = ["localhost", "127.0.0.1", "[::1]"].iter().any(|host| base.contains(host));
    (!local).then_some(START_WITHIN)
}

/// Why a request to `service` got no answer.
fn unreached(service: &str, error: ureq::Error) -> String {
    match error {
        ureq::Error::Timeout(_) => format!(
            "{service} hasn't started answering in a minute: it may be busy. Try again, or choose another model in Settings → AI."
        ),
        error => format!("Couldn't reach {service}: {error}"),
    }
}

/// The message inside a provider's error response, or the raw body.
pub(crate) fn error_message(status: u16, body: &str) -> String {
    // (Google's come in a list.)
    let parsed: Option<Value> =
        serde_json::from_str(body).ok().map(|v: Value| if v.is_array() { v[0].clone() } else { v });
    let message = parsed
        .as_ref()
        .and_then(|v| {
            v["error"]["message"].as_str().or(v["error"].as_str()).or(v["detail"].as_str()).or(v["message"].as_str())
        })
        .map(str::to_owned)
        .unwrap_or_else(|| body.chars().take(300).collect());
    match status {
        401 | 403 => format!("The API key was refused ({status}): {message}"),
        404 => format!("Not found ({status}). Check the model name and address: {message}"),
        410 => format!("The model is no longer offered ({status}). Choose another in Settings → AI: {message}"),
        429 => format!("Too many requests just now ({status}). Try again in a moment, or choose another model."),
        503 | 529 => format!("The model is busy just now ({status}). Try again in a moment, or choose another model."),
        _ => format!("The provider answered {status}: {message}"),
    }
}

/// Reads a server-sent event stream, calling `on_data` with each `data:` payload.
fn read_sse(reader: impl Read, mut on_data: impl FnMut(&str) -> bool) -> Result<(), String> {
    for line in BufReader::new(reader).lines() {
        let line = line.map_err(|e| format!("The connection dropped: {e}"))?;
        if let Some(data) = line.strip_prefix("data:")
            && !on_data(data.trim())
        {
            break;
        }
    }
    Ok(())
}

/// The request for an OpenAI-style chat, with each service's own rules for length,
/// temperature and thinking.
fn chat_body(id: ProviderId, base: &str, model: &str, effort: Effort, prompt: &Prompt) -> Value {
    let mut body = json!({
        "model": model,
        "stream": true,
        "messages": [
            { "role": "system", "content": prompt.system },
            { "role": "user", "content": prompt.user_text() },
        ],
    });
    // The tokens used, in the last chunk, where the service documents asking for it.
    let openai_like = matches!(id, ProviderId::OpenRouter | ProviderId::Groq)
        || (id == ProviderId::OpenaiCompatible && base.contains("api.openai.com"));
    if openai_like {
        body["stream_options"] = json!({ "include_usage": true });
    }
    let max_tokens = prompt.max_tokens.unwrap_or(4096);
    // OpenAI's own reasoning models reject `temperature` and the old `max_tokens`.
    let openai = id == ProviderId::OpenaiCompatible && base.contains("api.openai.com");
    if openai {
        body["max_completion_tokens"] = json!(max_tokens);
    } else {
        body["max_tokens"] = json!(max_tokens);
        if !matches!(id, ProviderId::OpenRouter | ProviderId::OpenaiCompatible) {
            body["temperature"] = json!(prompt.temperature.unwrap_or(0.2));
        }
    }
    // Each service asks for thinking its own way; unknown fields can be refused, so
    // nothing is sent where it isn't documented.
    let level = |e: Effort, off: &'static str| if e == Effort::Off { off } else { e.key() };
    match (id, effort) {
        (_, Effort::Auto) => {}
        (ProviderId::Nvidia, e) => body["chat_template_kwargs"] = json!({ "enable_thinking": e != Effort::Off }),
        (ProviderId::OpenRouter, e) => body["reasoning"] = json!({ "effort": level(e, "none") }),
        (ProviderId::Gemini, e) => body["reasoning_effort"] = json!(level(e, "minimal")),
        // On Groq only the reasoning models take it, from "low".
        (ProviderId::Groq, e) if model.contains("gpt-oss") || model.contains("qwen3") => {
            body["reasoning_effort"] = json!(level(e, "low"))
        }
        (ProviderId::OpenaiCompatible, e) if e != Effort::Off => body["reasoning_effort"] = json!(e.key()),
        _ => {}
    }
    body
}

fn openai_compatible(
    id: ProviderId,
    base: &str,
    model: &str,
    key: Option<&str>,
    effort: Effort,
    prompt: &Prompt,
    on_text: &mut dyn FnMut(&str),
) -> Result<(), Failure> {
    if id == ProviderId::Ollama {
        crate::ai::ollama::ensure_running(base);
    }
    let url = format!("{}/chat/completions", base.trim_end_matches('/'));
    let mut request = streaming_agent(base).post(&url).header("Content-Type", "application/json");
    if let Some(key) = key {
        request = request.header("Authorization", &format!("Bearer {key}"));
    }
    let body = chat_body(id, base, model, effort, prompt);
    let response = request
        .send_json(&body)
        .map_err(|e| match e {
            e if id == ProviderId::Ollama && !matches!(e, ureq::Error::Timeout(_)) => {
                format!("Couldn't reach Ollama at {base}. Is it running? ({e})")
            }
            e => unreached(id.label(), e),
        })
        .map_err(Failure::Other)?;
    let status = response.status().as_u16();
    let mut body = response.into_body();
    if status >= 400 {
        return Err(Failure::Refused(status, body.read_to_string().unwrap_or_default()));
    }
    let mut usage = None;
    read_sse(body.into_reader(), |data| {
        if data == "[DONE]" {
            return false;
        }
        if let Ok(event) = serde_json::from_str::<Value>(data) {
            if let Some(text) = event["choices"][0]["delta"]["content"].as_str() {
                on_text(text);
            }
            usage = crate::ai::usage::Usage::from_openai(&event["usage"]).or(usage);
        }
        true
    })
    .map_err(Failure::Other)?;
    usage.into_iter().for_each(crate::ai::usage::record);
    Ok(())
}

/// Claude through the Messages API. Streams text; declined requests fall back to the
/// model Anthropic recommends for that case instead of failing.
/// The request for Claude's Messages API.
fn claude_body(model: &str, effort: Effort, prompt: &Prompt) -> Value {
    let mut body = json!({
        "model": model,
        "max_tokens": prompt.max_tokens.unwrap_or(16000),
        "stream": true,
        "fallbacks": "default",
        "system": prompt.system,
        "messages": [{ "role": "user", "content": prompt.user }],
    });
    // The context in a block of its own, cached: the next request about the same file
    // reads it from there (cheaper, sooner). Too small to cache, it's just sent.
    if !prompt.context.is_empty() {
        body["messages"][0]["content"] = json!([
            { "type": "text", "text": prompt.context, "cache_control": { "type": "ephemeral" } },
            { "type": "text", "text": prompt.user },
        ]);
    }
    // Opus and Sonnet take an effort level; Haiku 4.5 refuses the field (and thinks only
    // when given a token budget, which suggestions don't want).
    if !model.contains("haiku") && effort != Effort::Auto {
        let level = if effort == Effort::Off { "low" } else { effort.key() };
        body["output_config"] = json!({ "effort": level });
    }
    body
}

fn claude_api(
    model: &str,
    key: &str,
    effort: Effort,
    prompt: &Prompt,
    on_text: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let body = claude_body(model, effort, prompt);
    let response = streaming_agent("https://api.anthropic.com")
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", key)
        .header("anthropic-version", "2023-06-01")
        .header("anthropic-beta", "server-side-fallback-2026-07-01")
        .header("content-type", "application/json")
        .send_json(&body)
        .map_err(|e| unreached("the Claude API", e))?;
    let status = response.status().as_u16();
    let mut body = response.into_body();
    if status >= 400 {
        return Err(error_message(status, &body.read_to_string().unwrap_or_default()));
    }
    let mut refused = false;
    let mut failure = None;
    let mut usage = crate::ai::usage::Usage::default();
    read_sse(body.into_reader(), |data| {
        let Ok(event) = serde_json::from_str::<Value>(data) else { return true };
        match event["type"].as_str() {
            Some("message_start") => usage = crate::ai::usage::Usage::from_anthropic(&event["message"]["usage"]),
            Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                on_text(event["delta"]["text"].as_str().unwrap_or_default());
            }
            Some("message_delta") => {
                usage.output = event["usage"]["output_tokens"].as_u64().unwrap_or(usage.output);
                refused |= event["delta"]["stop_reason"] == "refusal";
            }
            Some("error") => failure = event["error"]["message"].as_str().map(str::to_owned),
            Some("message_stop") => return false,
            _ => {}
        }
        true
    })?;
    if usage.total() > 0 {
        crate::ai::usage::record(usage);
    }
    if let Some(message) = failure {
        return Err(format!("The Claude API reported an error: {message}"));
    }
    if refused {
        return Err("Claude declined this request.".into());
    }
    Ok(())
}

/// Where a command line tool is installed, if it is.
pub fn find_cli(name: &str) -> Option<std::path::PathBuf> {
    crate::tools::find(name)
}

/// How to get a subscription's command line tool, for when it's missing.
pub fn install_hint(id: ProviderId) -> Option<&'static str> {
    match id {
        ProviderId::ClaudeCode => Some(if cfg!(windows) {
            "Install Claude Code with “irm https://claude.ai/install.ps1 | iex” in PowerShell, then run “claude” once to sign in with your Claude plan."
        } else {
            "Install Claude Code with “curl -fsSL https://claude.ai/install.sh | bash”, then run “claude” once to sign in with your Claude plan."
        }),
        ProviderId::Codex => Some(
            "Install Codex with “npm install -g @openai/codex”, then run “codex” once to sign in with your ChatGPT plan.",
        ),
        ProviderId::Antigravity => Some(if cfg!(windows) {
            "Install Antigravity's CLI with “irm https://antigravity.google/cli/install.ps1 | iex” in PowerShell, then run “agy” once to sign in."
        } else {
            "Install Antigravity's CLI with “curl -fsSL https://antigravity.google/cli/install.sh | bash”, then run “agy” once to sign in."
        }),
        ProviderId::AcpAgent => Some("Set the command that starts the agent's ACP side in Settings → AI."),
        _ => None,
    }
}

/// Run from Null's own folder: from a project's, a CLI would take that project's settings
/// (its hooks, its environment) for a question that only needs an answer.
fn spawn_cli(program: &str, args: &[String], input: &str) -> Result<std::process::Child, String> {
    spawn_cli_in(program, args, input, crate::tools::data_dir().filter(|d| d.is_dir()).as_deref())
}

fn spawn_cli_in(
    program: &str,
    args: &[String],
    input: &str,
    dir: Option<&std::path::Path>,
) -> Result<std::process::Child, String> {
    let id = if program == "claude" { ProviderId::ClaudeCode } else { ProviderId::Codex };
    let path = find_cli(program)
        .ok_or_else(|| format!("“{program}” isn't installed. {}", install_hint(id).unwrap_or_default()))?;
    // Tools installed with npm start with `#!/usr/bin/env node`: give them a PATH that finds node.
    let search_path = crate::tools::search_path();
    let mut command = crate::tools::command(&path);
    command.env("PATH", search_path);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    // (A group of its own: stopped, what it started stops with it; see `tools::kill_tree`.)
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // Claude Code bills an ANTHROPIC_API_KEY over the person's plan when one is set: this
    // provider is about the plan.
    if id == ProviderId::ClaudeCode {
        command.env_remove("ANTHROPIC_API_KEY");
    }
    let mut child =
        command.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(
            |e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    format!("“{program}” isn't installed, or isn't on the PATH Null was started with.")
                } else {
                    format!("Couldn't start “{program}”: {e}")
                }
            },
        )?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_owned();
    // Write on another thread so a large prompt can't deadlock against a full stdout pipe.
    std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    Ok(child)
}

fn finish_cli(program: &str, mut child: std::process::Child) -> Result<(), String> {
    let mut stderr = String::new();
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut stderr);
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        return Ok(());
    }
    let detail: String =
        stderr.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    Err(format!("“{program}” stopped with an error. Is it signed in? {detail}").trim().to_string())
}

/// The person's own Claude Code, signed in with their Claude plan. All tools are
/// switched off: it only answers, and Null applies any change itself.
fn claude_code(
    model: Option<String>,
    effort: Effort,
    prompt: &Prompt,
    on_text: &mut dyn FnMut(&str),
) -> Result<(), String> {
    let mut args: Vec<String> = [
        "-p",
        // Don't add Null's requests to the person's own Claude Code history.
        "--no-session-persistence",
        "--tools",
        "",
        "--disallowedTools",
        "mcp__*",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--verbose",
        "--append-system-prompt",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    args.push(prompt.system.clone());
    if let Some(model) = model {
        args.extend(["--model".into(), model]);
    }
    if !matches!(effort, Effort::Auto | Effort::Off) {
        args.extend(["--effort".into(), effort.key().into()]);
    }
    let mut child = spawn_cli("claude", &args, &prompt.user_text())?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let mut streamed = false;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
        match event["type"].as_str() {
            Some("stream_event") if event["event"]["delta"]["type"] == "text_delta" => {
                streamed = true;
                on_text(event["event"]["delta"]["text"].as_str().unwrap_or_default());
            }
            Some("result") => {
                // Without partial messages, the full answer arrives once at the end.
                if !streamed {
                    on_text(event["result"].as_str().unwrap_or_default());
                }
                crate::ai::usage::record(crate::ai::usage::Usage::from_anthropic(&event["usage"]));
            }
            _ => {}
        }
    }
    finish_cli("claude", child)
}

/// The person's own Codex CLI, signed in with their ChatGPT plan, in a read-only
/// sandbox so it can't change files.
fn codex(model: Option<String>, effort: Effort, prompt: &Prompt, on_text: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut args: Vec<String> = ["exec", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(model) = model {
        args.extend(["--model".into(), model]);
    }
    if !matches!(effort, Effort::Auto | Effort::Off) {
        args.extend(["-c".into(), format!("model_reasoning_effort=\"{}\"", effort.key())]);
    }
    args.push("-".into());
    let input = format!("{}\n\n{}", prompt.system, prompt.user_text());
    let mut child = spawn_cli("codex", &args, &input)?;
    // Codex prints progress on stderr and only the final message on stdout.
    let mut answer = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut answer);
    }
    on_text(&answer);
    finish_cli("codex", child)
}

// ---------- tasks ----------

/// What a task reports while it works.
pub enum TaskEvent {
    /// What it did, in a few words ("Read src/a.rs", "Changed src/a.rs"): a step to show.
    Step(String),
    /// A command it ran (in its sandbox), as typed.
    Ran(String),
    /// It asks whether it may do something (go outside its sandbox, run this): answered
    /// through `answer`.
    Asks(Asking),
}

/// What a task asks before acting, and where the answer goes.
pub struct Asking {
    pub title: String,
    /// The command it would run, the changes it would make, when it says.
    pub detail: crate::ai::acp::Detail,
    pub options: Vec<crate::ai::acp::PermissionOption>,
    /// Takes the option picked (None: no).
    pub answer: std::sync::Arc<dyn Fn(Option<String>) + Send + Sync>,
}

/// Allow once or refuse: the options for a question Null asks itself (a built-in task's
/// command).
pub fn yes_or_no() -> Vec<crate::ai::acp::PermissionOption> {
    let option = |id: &str, name: &str, kind: &str| crate::ai::acp::PermissionOption {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
    };
    vec![option("allow", "Run It", "allow_once"), option("deny", "Don't", "reject_once")]
}

/// What an agent is started for: questions, or tasks. Each its own (a question asked
/// while a task works doesn't end the task's session).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Purpose {
    Ask,
    Task,
}

/// ACP agents started, by program, folder and purpose: kept between questions (starting
/// one takes seconds).
#[allow(clippy::type_complexity)]
static AGENTS: std::sync::Mutex<Vec<(String, std::path::PathBuf, Purpose, std::sync::Arc<crate::ai::acp::Session>)>> =
    std::sync::Mutex::new(Vec::new());

fn acp_session(
    agent: &crate::ai::acp::Agent,
    root: &std::path::Path,
    purpose: Purpose,
) -> Result<std::sync::Arc<crate::ai::acp::Session>, String> {
    let mut agents = AGENTS.lock().unwrap_or_else(|e| e.into_inner());
    agents.retain(|(.., s)| s.alive());
    if let Some((.., session)) = agents.iter().find(|(p, r, u, _)| *p == agent.program && r == root && *u == purpose) {
        return Ok(session.clone());
    }
    let session = crate::ai::acp::Session::launch(agent, root)?;
    agents.push((agent.program.clone(), root.to_path_buf(), purpose, session.clone()));
    Ok(session)
}

/// Settings agents gave, by program: their models, for Settings to offer.
static AGENT_OPTIONS: std::sync::Mutex<Vec<(String, Vec<crate::ai::acp::ConfigOption>)>> =
    std::sync::Mutex::new(Vec::new());

fn remember_options(agent: &crate::ai::acp::Agent, session: &crate::ai::acp::Session) {
    let options = session.options();
    if options.is_empty() {
        return;
    }
    let mut known = AGENT_OPTIONS.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|(p, _)| *p != agent.program);
    known.push((agent.program.clone(), options));
}

/// The models an ACP agent offers (each its id and name), as it said them last; None
/// when it hasn't been asked yet (see [`load_agent_models`]).
pub fn agent_models(id: ProviderId, settings: &AiSettings) -> Option<Vec<(String, String)>> {
    let agent = id.acp_agent(settings)?;
    let known = AGENT_OPTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let (_, options) = known.iter().find(|(p, _)| *p == agent.program)?;
    Some(options.iter().find(|o| o.id == "model").map(|o| o.values.clone()).unwrap_or_default())
}

/// A model as people know it: an agent's name for it ("Gemini 4 Carbon"), else its id
/// without the maker in front ("gpt-oss-120b").
pub fn model_name(id: ProviderId, settings: &AiSettings, model: &str) -> String {
    agent_models(id, settings)
        .and_then(|models| models.into_iter().find(|(m, _)| m == model).map(|(_, name)| name))
        .unwrap_or_else(|| model.rsplit('/').next().unwrap_or(model).to_string())
}

/// Asks the agent which models it offers: started on its own in an empty folder (nothing
/// of a project's read), then stopped. Blocking (seconds): off the window's thread.
pub fn load_agent_models(id: ProviderId, settings: &AiSettings) -> Result<Vec<(String, String)>, String> {
    if let Some(models) = agent_models(id, settings) {
        return Ok(models);
    }
    let agent = id.acp_agent(settings).ok_or_else(|| install_hint(id).unwrap_or("No agent set.").to_string())?;
    let empty = std::env::temp_dir().join(format!("null-agent-{}", std::process::id()));
    std::fs::create_dir_all(&empty).map_err(|e| e.to_string())?;
    let asked = crate::ai::acp::Session::launch(&agent, &empty).and_then(|session| {
        session.renew()?;
        remember_options(&agent, &session);
        Ok(())
    });
    std::fs::remove_dir(&empty).ok();
    asked?;
    agent_models(id, settings).ok_or_else(|| format!("{} offers no models to choose from.", agent.label))
}

/// An ACP agent's session for questions, opened ahead (starting the agent and opening a
/// session take a few seconds): the next question is asked at once. Blocking.
pub fn warm_up(settings: &AiSettings, root: &std::path::Path) -> Result<(), String> {
    let id = settings.active();
    let Some(agent) = id.acp_agent(settings) else { return Ok(()) };
    let session = acp_session(&agent, root, Purpose::Ask)?;
    if !session.unused() {
        session.renew()?;
    }
    remember_options(&agent, &session);
    acp_settings(&session, id, settings, Purpose::Ask);
    Ok(())
}

/// The model and thinking chosen in Settings, and the mode for `purpose`, set in the
/// agent's session (what it doesn't have is left as it is). Questions: its usual mode,
/// asking before it changes or runs anything (refused: a question changes nothing; its
/// plan mode writes a plan first, slower). Tasks: it works on its own in its sandbox,
/// asking before anything it can't take back.
fn acp_settings(session: &crate::ai::acp::Session, id: ProviderId, settings: &AiSettings, purpose: Purpose) {
    if let Some(model) = settings.model(id) {
        // (A model it no longer has: its own default instead.)
        session.set_option("model", &model).ok();
    }
    let level = match settings.effort(id) {
        Effort::Low => Some("low"),
        Effort::Medium => Some("medium"),
        Effort::High => Some("high"),
        Effort::Auto | Effort::Off => None,
    };
    if let Some(level) = level {
        session.set_option("thought_level", level).ok();
    }
    let modes: &[&str] = match purpose {
        Purpose::Ask => &["default", "ask"],
        Purpose::Task => &["auto", "accept-edits", "acceptEdits"],
    };
    let offered = session.options();
    if let Some(mode) = offered
        .iter()
        .find(|o| o.id == "mode")
        .and_then(|o| modes.iter().find(|m| o.values.iter().any(|(v, _)| v == *m)))
    {
        session.set_option("mode", mode).ok();
    }
}

/// What's sent to an agent, in one text (it has no separate system part).
fn acp_text(prompt: &Prompt) -> String {
    [prompt.system.as_str(), prompt.context.as_str(), prompt.user.as_str()]
        .into_iter()
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// A step's title, as said by the agent, made short: paths from the project's root, and
/// its "File …" saying what was done with the file (by the step's `kind`).
fn acp_title(title: &str, kind: &str, root: &std::path::Path) -> String {
    let real = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut title = title.to_string();
    // ("File ../../../var/…/notes.txt": a path it went up to from elsewhere.)
    if let Some(at) = title.find("../") {
        let path = &title[at..];
        let name = path.trim_start_matches("../");
        let name = std::path::Path::new(name);
        let shown = name
            .strip_prefix(real.strip_prefix("/").unwrap_or(&real))
            .or_else(|_| name.strip_prefix(root.strip_prefix("/").unwrap_or(root)))
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| name.file_name().unwrap_or_default().to_string_lossy().into_owned());
        title = format!("{}{shown}", &title[..at]);
    }
    // Paths written whole: from the root.
    for root in [real.as_path(), root] {
        let shown = format!("{}/", root.display());
        title = title.replace(&shown, "");
    }
    let done = match kind {
        "edit" => "Changed ",
        "delete" => "Deleted ",
        "move" => "Moved ",
        "" => "",
        _ => "Read ",
    };
    match title.strip_prefix("File ") {
        Some(path) => format!("{done}{path}"),
        None => title,
    }
}

/// A question to an ACP agent: its answer as it comes, its steps on the way. Anything it
/// asks to change or run is refused, and said (see [`AiEvent::Wanted`]).
fn acp_ask(
    id: ProviderId,
    settings: &AiSettings,
    prompt: &Prompt,
    on_text: &mut dyn FnMut(&str),
    on_other: &mut dyn FnMut(AiEvent),
) -> Result<(), String> {
    use crate::ai::acp::AcpEvent;
    let agent = id.acp_agent(settings).ok_or_else(|| install_hint(id).unwrap_or("No agent set.").to_string())?;
    let root = prompt.root.clone().or_else(|| std::env::current_dir().ok()).unwrap_or_default();
    let session = acp_session(&agent, &root, Purpose::Ask)?;
    // The conversation carried on in its session; else a new one (unless one waits,
    // opened ahead).
    let carry_on = match prompt.thread {
        Some(thread) => session.take_for(thread),
        None => false,
    };
    if !carry_on {
        session.renew()?;
        if let Some(thread) = prompt.thread {
            session.take_for(thread);
        }
    }
    remember_options(&agent, &session);
    acp_settings(&session, id, settings, Purpose::Ask);
    let (tx, rx) = futures::channel::mpsc::unbounded();
    session.listen(tx.clone());
    let (asking, text) = (session.clone(), acp_text(prompt));
    std::thread::spawn(move || {
        let end = match asking.prompt(&text) {
            Ok(reason) => AcpEvent::Done(reason),
            Err(e) => AcpEvent::Failed(e),
        };
        tx.unbounded_send(end).ok();
    });
    for event in futures::executor::block_on_stream(rx) {
        match event {
            AcpEvent::Text(text) => on_text(&text),
            AcpEvent::Step { title, command: Some(command), .. } if !title.is_empty() => {
                on_other(AiEvent::Ran(command))
            }
            AcpEvent::Step { title, kind, .. } => on_other(AiEvent::Step(acp_title(&title, &kind, &root))),
            AcpEvent::Permission { request, options, title, detail } => {
                let no = options.iter().find(|o| o.kind.starts_with("reject")).map(|o| o.id.clone());
                session.answer_permission(&request, no.as_deref());
                let wanted = match (&detail.command, detail.diffs.first()) {
                    (Some(command), _) => format!("run `{command}`"),
                    (None, Some((path, ..))) => {
                        format!("change {}", path.strip_prefix(&root).unwrap_or(path).display())
                    }
                    (None, None) => acp_title(&title, "", &root),
                };
                on_other(AiEvent::Wanted(wanted));
            }
            AcpEvent::Done(_) => return Ok(()),
            AcpEvent::Failed(why) => return Err(why),
            _ => {}
        }
    }
    Err(format!("{} stopped.", agent.label))
}

/// A task for an ACP agent: its steps and commands, what it asks (answered by the
/// person), its files.
fn acp_task(
    id: ProviderId,
    settings: &AiSettings,
    root: &std::path::Path,
    task: &str,
    stop: &std::sync::atomic::AtomicBool,
    on_event: &mut dyn FnMut(TaskEvent),
) -> Result<String, String> {
    use crate::ai::acp::AcpEvent;
    let agent = id.acp_agent(settings).ok_or_else(|| install_hint(id).unwrap_or("No agent set.").to_string())?;
    let session = acp_session(&agent, root, Purpose::Task)?;
    session.renew()?;
    remember_options(&agent, &session);
    acp_settings(&session, id, settings, Purpose::Task);
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    session.listen(tx.clone());
    let working = session.clone();
    let text = format!(
        "You are working on the person's project from inside their code editor, Null. Make the change they ask for \
         by editing the project's files. Every change is reviewed in the editor afterwards, line by line. When done, \
         say in one or two sentences what you changed.\n\n{task}"
    );
    std::thread::spawn(move || {
        let end = match working.prompt(&text) {
            Ok(reason) => AcpEvent::Done(reason),
            Err(e) => AcpEvent::Failed(e),
        };
        tx.unbounded_send(end).ok();
    });
    let relative = |path: &std::path::Path| path.strip_prefix(root).unwrap_or(path).display().to_string();
    let mut said = String::new();
    let mut cancelled = false;
    loop {
        if stop.load(std::sync::atomic::Ordering::Relaxed) && !cancelled {
            session.cancel();
            cancelled = true;
        }
        match rx.try_recv() {
            Ok(event) => match event {
                AcpEvent::Text(text) => said.push_str(&text),
                AcpEvent::Step { command: Some(command), .. } => on_event(TaskEvent::Ran(command)),
                AcpEvent::Step { title, kind, .. } => on_event(TaskEvent::Step(acp_title(&title, &kind, root))),
                AcpEvent::Wrote(path) => {
                    on_event(TaskEvent::Step(format!("Wrote {}", relative(&path))));
                }
                AcpEvent::Permission { request, title, options, detail } => {
                    let session = session.clone();
                    on_event(TaskEvent::Asks(Asking {
                        title: acp_title(&title, "", root),
                        detail,
                        options,
                        answer: std::sync::Arc::new(move |option| {
                            session.answer_permission(&request, option.as_deref())
                        }),
                    }))
                }
                AcpEvent::Done(reason) if reason == "cancelled" => return Err("Stopped.".into()),
                AcpEvent::Done(_) => return Ok(said),
                AcpEvent::Failed(why) => return Err(why),
                _ => {}
            },
            Err(futures::channel::mpsc::TryRecvError::Closed) => return Err(format!("{} stopped.", agent.label)),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(40)),
        }
    }
}

/// A command as Codex says it ran it, without the shell it wrapped it in
/// (`bash -lc 'cargo test'` → `cargo test`).
fn codex_command(command: &str) -> String {
    for shell in ["bash -lc ", "/bin/bash -lc ", "zsh -lc ", "/bin/zsh -lc ", "sh -c ", "/bin/sh -c "] {
        if let Some(rest) = command.strip_prefix(shell) {
            let rest = rest.trim();
            let unquoted = rest
                .strip_prefix('\'')
                .and_then(|r| r.strip_suffix('\''))
                .or_else(|| rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')));
            return unquoted.unwrap_or(rest).to_string();
        }
    }
    command.to_string()
}

/// Whether the provider can carry out a task: Claude Code and Codex by themselves, the
/// others through Null's own tools (see `ai_agent`).
pub fn can_run_tasks(id: ProviderId) -> bool {
    id != ProviderId::Off
}

/// Hands `task` to the person's Claude Code or Codex, working in `root`: they read and
/// change files there themselves (no shell commands for Claude Code; Codex stays in its
/// workspace sandbox). Blocks until done; returns what the tool said at the end.
/// `child` holds the running process, so it can be stopped from elsewhere.
pub fn run_task(
    settings: &AiSettings,
    root: &std::path::Path,
    task: &str,
    child: &std::sync::Mutex<Option<std::process::Child>>,
    stop: &std::sync::atomic::AtomicBool,
    on_event: &mut dyn FnMut(TaskEvent),
) -> Result<String, String> {
    let id = settings.active();
    if id.is_acp() {
        return acp_task(id, settings, root, task, stop, on_event);
    }
    if !matches!(id, ProviderId::ClaudeCode | ProviderId::Codex) {
        return crate::ai::agent::run(settings, root, task, stop, on_event);
    }
    let model = settings.model(id);
    let effort = settings.effort(id);
    let system = "You are working on the person's project from inside their code editor, Null. Make the change \
                  they ask for by editing the project's files directly. Keep changes focused on the task. Every \
                  change will be reviewed in the editor, line by line, before it's kept, so don't ask for \
                  confirmation. Commands run in a sandbox: inside the project, without the network. When done, \
                  say in one or two sentences what you changed.";
    let relative = |path: &str| -> String {
        let p = std::path::Path::new(path);
        p.strip_prefix(root).unwrap_or(p).display().to_string()
    };
    let (program, args, input) = match id {
        ProviderId::ClaudeCode => {
            // Commands in Claude Code's sandbox (macOS and Linux): run without asking while
            // they stay in it (the project, no network); anything else isn't run (nobody can
            // be asked here). Not allowed by name, so without a sandbox none run.
            let disallowed = if cfg!(windows) { "Bash,WebFetch,WebSearch,mcp__*" } else { "WebFetch,WebSearch,mcp__*" };
            let mut args: Vec<String> = [
                "-p",
                "--no-session-persistence",
                "--permission-mode",
                "acceptEdits",
                "--allowedTools",
                "Read,Edit,MultiEdit,Write,Glob,Grep,LS",
                "--disallowedTools",
                disallowed,
                "--output-format",
                "stream-json",
                "--verbose",
                "--append-system-prompt",
                system,
            ]
            .iter()
            .map(|s| s.to_string())
            .collect();
            if !cfg!(windows) {
                args.extend([
                    "--settings".into(),
                    r#"{"sandbox":{"enabled":true,"autoAllowBashIfSandboxed":true,"allowUnsandboxedCommands":false}}"#
                        .into(),
                ]);
            }
            if let Some(model) = model {
                args.extend(["--model".into(), model]);
            }
            if !matches!(effort, Effort::Auto | Effort::Off) {
                args.extend(["--effort".into(), effort.key().into()]);
            }
            // A folder not trusted (see `trust`): its `.claude` settings (hooks, environment)
            // aren't taken, only yours.
            if !crate::trust::is_trusted(root) {
                args.extend(["--setting-sources".into(), "user".into()]);
            }
            ("claude", args, task.to_string())
        }
        ProviderId::Codex => {
            let mut args: Vec<String> =
                ["exec", "--sandbox", "workspace-write", "--skip-git-repo-check", "--ephemeral", "--json"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
            if let Some(model) = model {
                args.extend(["--model".into(), model]);
            }
            if !matches!(effort, Effort::Auto | Effort::Off) {
                args.extend(["-c".into(), format!("model_reasoning_effort=\"{}\"", effort.key())]);
            }
            args.push("-".into());
            ("codex", args, format!("{system}\n\nTask: {task}"))
        }
        _ => unreachable!("API providers run through ai_agent"),
    };
    let mut process = spawn_cli_in(program, &args, &input, Some(root))?;
    let stdout = process.stdout.take().expect("stdout is piped");
    // Read on its own thread: a tool chatty on stderr would otherwise fill the pipe and stall.
    let stderr = process.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = err.read_to_string(&mut text);
            text
        })
    });
    *child.lock().unwrap_or_else(|e| e.into_inner()) = Some(process);
    let mut summary = String::new();
    let mut ran = std::collections::HashSet::new();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
        match program {
            // Claude Code: tool calls name the file; the result says what was done.
            "claude" => match event["type"].as_str() {
                Some("assistant") => {
                    for part in event["message"]["content"].as_array().into_iter().flatten() {
                        if part["type"] != "tool_use" {
                            continue;
                        }
                        if part["name"] == "Bash"
                            && let Some(command) = part["input"]["command"].as_str()
                        {
                            on_event(TaskEvent::Ran(command.to_string()));
                            continue;
                        }
                        let path = part["input"]["file_path"].as_str().or(part["input"]["path"].as_str());
                        let doing = match part["name"].as_str().unwrap_or_default() {
                            "Read" => "Read",
                            "Edit" | "MultiEdit" => "Changed",
                            "Write" => "Wrote",
                            "Grep" | "Glob" => "Searched",
                            "Bash" => "Ran",
                            other => other,
                        };
                        let what = path.map(relative).or_else(|| {
                            part["input"]["command"].as_str().or(part["input"]["pattern"].as_str()).map(str::to_string)
                        });
                        on_event(TaskEvent::Step(match what {
                            Some(what) => format!("{doing} {what}"),
                            None => doing.to_string(),
                        }));
                    }
                }
                Some("result") => summary = event["result"].as_str().unwrap_or_default().to_string(),
                _ => {}
            },
            // Codex: items for file changes and messages (read loosely: the format moves).
            _ => {
                let item = &event["item"];
                let kind = item["type"].as_str().unwrap_or_default();
                if kind.contains("command") {
                    // (Said when it starts, else when it ends: once.)
                    let id = item["id"].as_str().unwrap_or_default().to_string();
                    if let Some(command) = item["command"].as_str()
                        && ran.insert(id)
                    {
                        on_event(TaskEvent::Ran(codex_command(command)));
                    }
                } else if kind.contains("file") || kind.contains("patch") {
                    for change in item["changes"].as_array().into_iter().flatten() {
                        if let Some(path) = change["path"].as_str() {
                            on_event(TaskEvent::Step(format!("Changed {}", relative(path))));
                        }
                    }
                } else if kind.contains("message")
                    && let Some(text) = item["text"].as_str()
                {
                    summary = text.to_string();
                }
            }
        }
    }
    let process = child.lock().unwrap_or_else(|e| e.into_inner()).take();
    let Some(mut process) = process else { return Err("Stopped.".into()) };
    let errors = stderr.and_then(|t| t.join().ok()).unwrap_or_default();
    let status = process.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(summary.trim().to_string())
    } else {
        let detail: Vec<&str> = errors.lines().rev().take(3).collect();
        Err(format!(
            "“{program}” stopped with an error. Is it signed in? {}",
            detail.into_iter().rev().collect::<Vec<_>>().join(" ")
        )
        .trim()
        .to_string())
    }
}

// ---------- fill in the middle ----------

/// The code around the caret, for a model trained to write what goes between.
#[derive(Clone)]
pub struct Fim {
    pub prefix: String,
    pub suffix: String,
    pub max_tokens: u32,
    pub temperature: f32,
}

/// How a code model expects the text before and after the gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FimFormat {
    StarCoder,
    /// CodeGemma and Qwen2.5-Coder.
    Pipes,
    DeepSeek,
    CodeLlama,
    Codestral,
}

impl FimFormat {
    fn for_model(model: &str) -> Option<Self> {
        let m = model.to_lowercase();
        Some(if m.contains("starcoder") || m.contains("santacoder") {
            FimFormat::StarCoder
        } else if m.contains("codegemma") || (m.contains("qwen") && m.contains("coder")) {
            FimFormat::Pipes
        } else if m.contains("deepseek-coder") {
            FimFormat::DeepSeek
        } else if m.contains("codellama") {
            FimFormat::CodeLlama
        } else if m.contains("codestral") {
            FimFormat::Codestral
        } else {
            return None;
        })
    }

    fn prompt(self, prefix: &str, suffix: &str) -> String {
        match self {
            FimFormat::StarCoder => format!("<fim_prefix>{prefix}<fim_suffix>{suffix}<fim_middle>"),
            FimFormat::Pipes => format!("<|fim_prefix|>{prefix}<|fim_suffix|>{suffix}<|fim_middle|>"),
            FimFormat::DeepSeek => format!("<｜fim▁begin｜>{prefix}<｜fim▁hole｜>{suffix}<｜fim▁end｜>"),
            FimFormat::CodeLlama => format!("<PRE> {prefix} <SUF>{suffix} <MID>"),
            FimFormat::Codestral => format!("[SUFFIX]{suffix}[PREFIX]{prefix}"),
        }
    }
}

/// Markers code models end a fill with, or start the next file with.
const FIM_STOPS: [&str; 4] = ["<|endoftext|>", "<file_sep>", "<|file_separator|>", "<EOT>"];

/// Whether suggestions can use a fill-in-the-middle model with these settings.
pub fn fim_available(settings: &AiSettings) -> bool {
    let id = settings.active();
    match id {
        ProviderId::Ollama => true,
        ProviderId::Mistral => settings.completion_model(id).is_some_and(|m| m.contains("codestral")),
        ProviderId::Nvidia | ProviderId::OpenaiCompatible => {
            settings.completion_model(id).is_some_and(|m| FimFormat::for_model(&m).is_some())
        }
        _ => false,
    }
}

/// Like [`stream`], for a fill: the text that goes between `prefix` and `suffix`.
pub fn stream_fim(settings: AiSettings, fim: Fim) -> futures::channel::mpsc::UnboundedReceiver<AiEvent> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    std::thread::Builder::new()
        .name("ai-fill".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let text_tx = tx.clone();
            let mut first = None;
            // (Hidden text left out, as from any request.)
            let fim = Fim {
                prefix: crate::editor::invisible::without_hidden(&fim.prefix).0,
                suffix: crate::editor::invisible::without_hidden(&fim.suffix).0,
                ..fim
            };
            let result = fill(&settings, &fim, &mut |text| {
                first.get_or_insert_with(|| started.elapsed());
                text_tx.unbounded_send(AiEvent::Text(text.to_string())).ok();
            });
            log_request(&settings, "fill", None, started, first, &result);
            tx.unbounded_send(match result {
                Ok(()) => AiEvent::Done,
                Err(message) => AiEvent::Failed(message),
            })
            .ok();
        })
        .ok();
    rx
}

/// With `NULL_AI_LOG=<file>`, one line per request: how long until the first text, how long in all.
/// (`model`: the one asked, when it isn't the one for suggestions.)
pub fn log_request(
    settings: &AiSettings,
    kind: &str,
    model: Option<&str>,
    started: std::time::Instant,
    first: Option<std::time::Duration>,
    result: &Result<(), String>,
) {
    let Some(path) = std::env::var_os("NULL_AI_LOG") else { return };
    let id = settings.active();
    let model = model
        .map(str::to_owned)
        .or_else(|| settings.completion_model(id))
        .or_else(|| settings.model(id))
        .unwrap_or_default();
    let line = format!(
        "{kind} {} {model}: first text {}, total {:.0?}{}\n",
        id.key(),
        first.map_or("never".to_string(), |d| format!("{d:.0?}")),
        started.elapsed(),
        result.as_ref().err().map(|e| format!(", failed: {e}")).unwrap_or_default(),
    );
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        file.write_all(line.as_bytes()).ok();
    }
}

fn fill(settings: &AiSettings, fim: &Fim, on_text: &mut dyn FnMut(&str)) -> Result<(), String> {
    within_limit(settings.monthly_token_limit)?;
    let id = settings.active();
    let model = settings.completion_model(id).ok_or("No model for suggestions")?;
    let base = settings.base_url(id).unwrap_or_default();
    match id {
        // Ollama formats the fill itself, from the model's own template.
        ProviderId::Ollama => {
            crate::ai::ollama::ensure_running(&base);
            let host = base.trim_end_matches('/').trim_end_matches("/v1").to_string();
            let body = json!({
                "model": model,
                "prompt": fim.prefix,
                "suffix": fim.suffix,
                "stream": true,
                "options": { "num_predict": fim.max_tokens, "temperature": fim.temperature, "stop": FIM_STOPS },
            });
            let response = agent()
                .post(&format!("{host}/api/generate"))
                .send_json(&body)
                .map_err(|e| format!("Couldn't reach Ollama at {host}. Is it running? ({e})"))?;
            let status = response.status().as_u16();
            let mut body = response.into_body();
            if status >= 400 {
                return Err(error_message(status, &body.read_to_string().unwrap_or_default()));
            }
            for line in BufReader::new(body.into_reader()).lines() {
                let line = line.map_err(|e| format!("The connection dropped: {e}"))?;
                let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
                if let Some(text) = event["response"].as_str() {
                    on_text(text);
                }
                if event["done"].as_bool() == Some(true) {
                    let input = event["prompt_eval_count"].as_u64().unwrap_or(0);
                    let output = event["eval_count"].as_u64().unwrap_or(0);
                    crate::ai::usage::record(crate::ai::usage::Usage { input, cached: 0, output });
                    break;
                }
            }
            Ok(())
        }
        // Mistral has an endpoint just for this: the code before and after, as they are.
        ProviderId::Mistral => {
            let key = api_key(id).ok_or_else(|| missing_key(id))?;
            let body = json!({
                "model": model,
                "prompt": fim.prefix,
                "suffix": fim.suffix,
                "max_tokens": fim.max_tokens,
                "temperature": fim.temperature,
                "stream": true,
            });
            let response = agent()
                .post(&format!("{}/fim/completions", base.trim_end_matches('/')))
                .header("Content-Type", "application/json")
                .header("Authorization", &format!("Bearer {key}"))
                .send_json(&body)
                .map_err(|e| format!("Couldn't reach Mistral: {e}"))?;
            let status = response.status().as_u16();
            let mut body = response.into_body();
            if status >= 400 {
                return Err(error_message(status, &body.read_to_string().unwrap_or_default()));
            }
            let mut usage = None;
            read_sse(body.into_reader(), |data| {
                if data == "[DONE]" {
                    return false;
                }
                if let Ok(event) = serde_json::from_str::<Value>(data) {
                    let choice = &event["choices"][0];
                    if let Some(text) = choice["delta"]["content"].as_str().or(choice["text"].as_str()) {
                        on_text(text);
                    }
                    usage = crate::ai::usage::Usage::from_openai(&event["usage"]).or(usage);
                }
                true
            })?;
            usage.into_iter().for_each(crate::ai::usage::record);
            Ok(())
        }
        ProviderId::Nvidia | ProviderId::OpenaiCompatible => {
            let format = FimFormat::for_model(&model).ok_or("Not a fill-in-the-middle model")?;
            let key = api_key(id);
            if key.is_none() && id == ProviderId::Nvidia {
                return Err(missing_key(id));
            }
            let body = json!({
                "model": model,
                "prompt": format.prompt(&fim.prefix, &fim.suffix),
                "max_tokens": fim.max_tokens,
                "temperature": fim.temperature,
                "stream": true,
                "stop": FIM_STOPS,
            });
            let mut request = agent()
                .post(&format!("{}/completions", base.trim_end_matches('/')))
                .header("Content-Type", "application/json");
            if let Some(key) = &key {
                request = request.header("Authorization", &format!("Bearer {key}"));
            }
            let response = request.send_json(&body).map_err(|e| format!("Couldn't reach {}: {e}", id.label()))?;
            let status = response.status().as_u16();
            let mut body = response.into_body();
            if status >= 400 {
                return Err(error_message(status, &body.read_to_string().unwrap_or_default()));
            }
            let mut usage = None;
            read_sse(body.into_reader(), |data| {
                if data == "[DONE]" {
                    return false;
                }
                if let Ok(event) = serde_json::from_str::<Value>(data) {
                    if let Some(text) = event["choices"][0]["text"].as_str() {
                        on_text(text);
                    }
                    usage = crate::ai::usage::Usage::from_openai(&event["usage"]).or(usage);
                }
                true
            })?;
            usage.into_iter().for_each(crate::ai::usage::record);
            Ok(())
        }
        _ => Err("Not a fill-in-the-middle provider".into()),
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;

    fn prompt() -> Prompt {
        Prompt { system: "s".into(), user: "u".into(), ..Default::default() }
    }

    /// What each service's docs say about length, temperature and thinking.
    #[test]
    fn chat_requests_follow_each_service() {
        let openai =
            chat_body(ProviderId::OpenaiCompatible, "https://api.openai.com/v1", "gpt-6.1-sol", Effort::Low, &prompt());
        assert!(openai.get("temperature").is_none() && openai.get("max_tokens").is_none());
        assert_eq!(openai["max_completion_tokens"], 4096);
        assert_eq!(openai["reasoning_effort"], "low");

        let auto = chat_body(ProviderId::OpenaiCompatible, "http://localhost:8000/v1", "m", Effort::Auto, &prompt());
        assert!(auto.get("reasoning_effort").is_none());

        let nvidia = chat_body(ProviderId::Nvidia, "", "nvidia/nemotron-3-super-120b-a12b", Effort::Off, &prompt());
        assert_eq!(nvidia["chat_template_kwargs"]["enable_thinking"], false);

        // Groq's non-reasoning models don't take the field.
        let llama = chat_body(ProviderId::Groq, "", "llama-3.3-70b-versatile", Effort::Low, &prompt());
        assert!(llama.get("reasoning_effort").is_none());
        let oss = chat_body(ProviderId::Groq, "", "openai/gpt-oss-120b", Effort::Medium, &prompt());
        assert_eq!(oss["reasoning_effort"], "medium");

        assert_eq!(chat_body(ProviderId::Gemini, "", "g", Effort::Off, &prompt())["reasoning_effort"], "minimal");
        assert_eq!(chat_body(ProviderId::OpenRouter, "", "o", Effort::Off, &prompt())["reasoning"]["effort"], "none");
    }

    /// The part that stays the same comes first, cached where that's asked for, and the
    /// tokens used come back where the service needs asking.
    #[test]
    fn context_goes_first_to_be_cached() {
        let with_context = Prompt { context: "the file".into(), ..prompt() };
        let claude = claude_body("claude-sonnet-5-5", Effort::Low, &with_context);
        let blocks = &claude["messages"][0]["content"];
        assert_eq!(blocks[0]["text"], "the file");
        assert_eq!(blocks[0]["cache_control"]["type"], "ephemeral");
        assert_eq!(blocks[1]["text"], "u");
        // Nothing to cache: the request as it was.
        assert_eq!(claude_body("claude-sonnet-5-5", Effort::Low, &prompt())["messages"][0]["content"], "u");
        let chat = chat_body(ProviderId::Mistral, "", "m", Effort::Auto, &with_context);
        assert_eq!(chat["messages"][1]["content"], "the file\n\nu");
        assert!(chat.get("stream_options").is_none(), "not a field Mistral documents");
        let openai = chat_body(ProviderId::OpenaiCompatible, "https://api.openai.com/v1", "g", Effort::Auto, &prompt());
        assert_eq!(openai["stream_options"]["include_usage"], true);
    }

    #[test]
    fn claude_requests_follow_each_model() {
        assert_eq!(claude_body("claude-opus-5-5", Effort::High, &prompt())["output_config"]["effort"], "high");
        // Haiku 4.5 refuses an effort level.
        assert!(claude_body("claude-haiku-4-5", Effort::Low, &prompt()).get("output_config").is_none());
        // No sampling settings: Opus 5.5 refuses them.
        assert!(claude_body("claude-opus-5-5", Effort::Low, &prompt()).get("temperature").is_none());
    }

    #[test]
    fn every_provider_has_a_default_model_and_valid_thinking_default() {
        let keys: std::collections::HashSet<_> = ProviderId::ALL.iter().map(|id| id.key()).collect();
        assert_eq!(keys.len(), ProviderId::ALL.len(), "each provider once");
        for id in ProviderId::ALL.into_iter().filter(|id| *id != ProviderId::Off) {
            assert!(id.default_model().is_some() || id.is_cli(), "{id:?}");
            let efforts = id.efforts();
            assert!(efforts.is_empty() || efforts.contains(&id.default_effort()), "{id:?}");
        }
    }
}

#[cfg(test)]
mod tests {

    /// Antigravity's titles ("File ../../../var/…/notes.txt"), as shown.
    #[test]
    fn an_agents_step_titles_made_short() {
        let root = std::path::Path::new("/var/folders/x/T/proj");
        let title = "File ../../../../../../../../../var/folders/x/T/proj/src/notes.txt";
        assert_eq!(acp_title(title, "read", root), "Read src/notes.txt");
        assert_eq!(acp_title(title, "edit", root), "Changed src/notes.txt");
        assert_eq!(acp_title("File notes.txt", "", root), "notes.txt");
        assert_eq!(acp_title("Searched /var/folders/x/T/proj/src for fn", "search", root), "Searched src for fn");
        assert_eq!(codex_command("bash -lc 'cargo test'"), "cargo test");
    }
    use super::*;

    /// AI is off until turned on; a file from when it was on by default (a provider, no
    /// `enabled`) keeps it on; turned off stays off.
    #[test]
    fn a_retired_model_gives_way_to_the_default() {
        let settings: AiSettings = serde_json::from_str(
            r#"{ "provider": "nvidia", "nvidia": { "model": "deepseek-ai/deepseek-v4.1-flash", "completion_model": "bigcode/starcoder2-15b" } }"#,
        )
        .unwrap();
        assert_eq!(settings.model(ProviderId::Nvidia).as_deref(), ProviderId::Nvidia.default_model());
        assert_eq!(settings.completion_model(ProviderId::Nvidia).as_deref(), Some("poolside/laguna-xs-2.1"));
        // Suggestions then come from a chat model.
        assert!(!fim_available(&AiSettings { enabled: true, ..settings }));
    }

    #[test]
    fn hosted_services_must_start_answering_in_time() {
        assert_eq!(start_limit("https://integrate.api.nvidia.com/v1"), Some(START_WITHIN));
        assert_eq!(start_limit("https://api.anthropic.com"), Some(START_WITHIN));
        // A local model may be loading first.
        assert_eq!(start_limit("http://localhost:11434/v1"), None);
        assert_eq!(start_limit("http://127.0.0.1:8000/v1"), None);
    }

    #[test]
    fn ai_is_off_until_turned_on() {
        let read = |json: &str| serde_json::from_str::<AiSettings>(json).unwrap();
        assert!(!AiSettings::default().enabled);
        assert!(!read("{}").enabled);
        assert!(read(r#"{"provider": "claude_code"}"#).enabled, "someone already using AI");
        assert!(!read(r#"{"provider": "claude_code", "enabled": false}"#).enabled);
        assert!(read(r#"{"enabled": true}"#).enabled);
    }

    #[test]
    fn settings_fill_in_defaults_and_read_overrides() {
        let settings: AiSettings =
            serde_json::from_str(r#"{ "provider": "nvidia", "nvidia": { "model": "x/y" } }"#).unwrap();
        assert_eq!(settings.provider, ProviderId::Nvidia);
        assert_eq!(settings.model(ProviderId::Nvidia).as_deref(), Some("x/y"));
        assert_eq!(settings.base_url(ProviderId::Nvidia).as_deref(), Some("https://integrate.api.nvidia.com/v1"));
        assert_eq!(settings.model(ProviderId::Claude).as_deref(), Some("claude-opus-5-5"));
        assert_eq!(settings.model(ProviderId::ClaudeCode), None);
    }

    #[test]
    fn suggestions_never_come_from_a_command_line_tool() {
        let read = |json: &str| serde_json::from_str::<AiSettings>(json).unwrap();
        // From the provider of answers, when it's quick enough.
        let api = read(r#"{"provider": "mistral", "completions": true}"#);
        assert_eq!(api.for_suggestions().map(|s| s.active()), Some(ProviderId::Mistral));
        // Claude Code is too slow: none until a source is chosen, and that's worth asking.
        let cli = read(r#"{"provider": "claude_code", "completions": true}"#);
        assert_eq!(cli.suggestion_provider(), ProviderId::Off);
        assert!(cli.for_suggestions().is_none());
        assert!(cli.suggestions_unchosen());
        // Chosen: suggestions go there, answers stay with Claude Code.
        let chosen = read(r#"{"provider": "claude_code", "completions": true, "suggestions": "nvidia"}"#);
        let quick = chosen.for_suggestions().unwrap();
        assert_eq!((quick.active(), chosen.active()), (ProviderId::Nvidia, ProviderId::ClaudeCode));
        assert!(!chosen.suggestions_unchosen());
        // Names only is an answer too.
        let names = read(r#"{"provider": "codex", "completions": true, "suggestions": "off"}"#);
        assert!(names.for_suggestions().is_none() && !names.suggestions_unchosen());
        // A tool chosen for suggestions (by hand, in the file) counts as none.
        assert!(
            read(r#"{"provider": "nvidia", "completions": true, "suggestions": "codex"}"#).for_suggestions().is_none()
        );
        // Off is off.
        assert!(read(r#"{"provider": "mistral", "completions": false}"#).for_suggestions().is_none());
        assert!(read(r#"{"provider": "mistral", "enabled": false, "completions": true}"#).for_suggestions().is_none());
        // Kept in the file as it was chosen.
        let json = serde_json::to_value(&chosen).unwrap();
        assert_eq!(json["suggestions"], "nvidia");
        assert!(serde_json::to_value(&api).unwrap().get("suggestions").is_none());
    }

    #[test]
    fn reads_sse_payloads() {
        let stream = "event: x\ndata: {\"a\":1}\n\ndata: [DONE]\ndata: after\n";
        let mut seen = Vec::new();
        read_sse(stream.as_bytes(), |d| {
            seen.push(d.to_string());
            d != "[DONE]"
        })
        .unwrap();
        assert_eq!(seen, vec!["{\"a\":1}", "[DONE]"]);
    }

    #[test]
    fn strips_markdown_fences() {
        assert_eq!(strip_code_fence("```rust\nfn a() {}\n```\n"), "fn a() {}");
        assert_eq!(strip_code_fence("fn a() {}"), "fn a() {}");
    }

    #[test]
    fn explains_provider_errors() {
        let message = error_message(401, r#"{"error":{"message":"bad key"}}"#);
        assert!(message.contains("refused") && message.contains("bad key"));
        // Google's come in a list.
        let message = error_message(503, r#"[{"error":{"code":503,"message":"high demand"}}]"#);
        assert!(message.contains("busy"), "{message}");
    }

    #[test]
    fn tells_a_gone_model_from_a_busy_one() {
        let gone = [
            (
                404,
                r#"{"error":{"message":"The model `llama-3.3-70b-versatile` does not exist","code":"model_not_found"}}"#,
            ),
            (410, r#"{"title":"Gone","detail":"The model 'z-ai/glm-5.3' has reached its end of life"}"#),
            (404, r#"{"error":{"message":"This model is unavailable for free.","code":404}}"#),
        ];
        for (status, body) in gone {
            assert_eq!(unavailable(status, body), Some(Unavailable::Gone), "{body}");
        }
        assert_eq!(unavailable(503, "[{}]"), Some(Unavailable::Busy));
        assert_eq!(unavailable(429, "{}"), Some(Unavailable::Busy));
        assert_eq!(unavailable(401, r#"{"error":{"message":"model? bad key"}}"#), None);
        assert_eq!(unavailable(404, "Not Found"), None, "a wrong address, not a model");
    }

    #[test]
    fn a_refused_thinking_level_is_seen() {
        assert!(about_thinking(r#"[{"error":{"message":"Thinking level MINIMAL is not supported for this model."}}]"#));
        assert!(!about_thinking(r#"{"error":{"message":"Request contains an invalid argument."}}"#));
    }

    #[test]
    fn reads_the_models_offered() {
        let list = json!({ "data": [{ "id": "models/gemini-3.8-flash" }, { "id": "openai/gpt-oss-20b" }] });
        assert_eq!(model_ids(&list), vec!["gemini-3.8-flash", "openai/gpt-oss-20b"]);
    }

    #[test]
    fn a_gone_model_is_asked_no_more() {
        let settings = AiSettings {
            enabled: true,
            provider: ProviderId::Groq,
            providers: [(
                "groq".to_string(),
                ProviderSettings { model: Some("gone-for-test".into()), ..Default::default() },
            )]
            .into(),
            ..Default::default()
        };
        assert_eq!(settings.model(ProviderId::Groq).as_deref(), Some("gone-for-test"));
        REPLACED.lock().unwrap().push((ProviderId::Groq, "gone-for-test".into(), "openai/gpt-oss-20b".into()));
        assert_eq!(settings.model(ProviderId::Groq).as_deref(), Some("openai/gpt-oss-20b"));
    }
}

/// Runs only on request, with a real key: `NVIDIA_API_KEY=... cargo test nvidia -- --ignored`.
#[cfg(test)]
mod live_tests {
    use super::*;

    #[test]
    #[ignore]
    fn nvidia_streams_an_answer() {
        let settings = AiSettings { enabled: true, provider: ProviderId::Nvidia, ..Default::default() };
        let prompt = Prompt {
            system: "Answer with one word.".into(),
            user: "What color is the sky on a clear day?".into(),
            ..Default::default()
        };
        let mut text = String::new();
        let mut chunks = 0;
        ask(&settings, &prompt, &mut |t| {
            chunks += 1;
            text.push_str(t)
        })
        .unwrap();
        println!("{chunks} chunks: {text:?}");
        assert!(text.to_lowercase().contains("blue"), "{text}");
    }

    /// `NULL_LIVE_PROVIDER=groq NULL_LIVE_MODEL=gone-model GROQ_API_KEY=... cargo test
    /// answers_with_another_model -- --ignored --nocapture`: a model the provider doesn't
    /// offer gives way to one it does, and says so.
    #[test]
    #[ignore]
    fn answers_with_another_model() {
        let provider: ProviderId = serde_json::from_value(json!(std::env::var("NULL_LIVE_PROVIDER").unwrap())).unwrap();
        let model = std::env::var("NULL_LIVE_MODEL").unwrap();
        let settings = AiSettings {
            enabled: true,
            provider,
            providers: [(
                provider.key().to_string(),
                ProviderSettings { model: Some(model.clone()), ..Default::default() },
            )]
            .into(),
            ..Default::default()
        };
        let prompt =
            Prompt { system: "Answer with one word.".into(), user: "Sky colour?".into(), ..Default::default() };
        let mut text = String::new();
        let result = ask(&settings, &prompt, &mut |t| text.push_str(t));
        println!("{result:?} {text:?} note: {:?} now: {:?}", take_model_note(), settings.model(provider));
        result.unwrap();
        assert!(!text.is_empty());
    }
}
