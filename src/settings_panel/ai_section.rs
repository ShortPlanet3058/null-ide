//! AI: whether it's used, its provider, its models, its keys and what it costs.

use super::*;

impl SettingsPanel {
    /// Shows the current provider's model and address in the fields.
    pub(super) fn fill_provider_fields(&mut self, cx: &mut Context<Self>) {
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

    fn set_provider(&mut self, provider: ProviderId, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.ai.provider = provider);
        self.fill_provider_fields(cx);
        cx.notify();
    }

    // ---------- controls ----------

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

    pub(super) fn ai(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
}
