//! Language servers: each language's, installed or not.

use super::*;

impl SettingsPanel {
    /// Every language Null has a server for: installed or not, and one click to install.
    pub(super) fn languages(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
}
