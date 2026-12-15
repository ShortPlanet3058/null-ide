//! Extensions: those installed, installing more (a link, a folder, the catalog), and removing one.

use super::*;

impl SettingsPanel {
    /// Extensions: those installed (on or off, removed), the catalog's, and from elsewhere.
    pub(super) fn extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
    pub(super) fn load_catalog(&mut self, cx: &mut Context<Self>) {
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
}
