//! Extensions: what people add to Null without it being rebuilt. An extension is a folder
//! with an `extension.json` saying what it brings:
//!
//! - themes (the format of a theme of your own, `themes/<name>.json`),
//! - snippets (VS Code's format: `<language>.json`, or `*.code-snippets`),
//! - languages Null has no grammar for (their comments, strings and keywords, coloured as
//!   Null's own such languages are),
//! - language servers (a program, the files it serves, and how to get it: downloaded and
//!   checked against its checksum, from npm, from Go, or installed by you),
//! - keys (as `"keys"` in settings: yours still win),
//! - the interface in another language (`"translations"`, see `i18n`),
//! - commands, as WebAssembly: given the selection or the file, they give text back, with
//!   nothing else of the computer in reach (see `code`).
//!
//! Installed into Null's own folder (`extensions/<id>`), from a folder, an archive or a
//! GitHub repository; each turned off or on in Settings → Extensions.

mod catalog;
pub mod code;
mod install;
mod manifest;
mod registry;
#[cfg(test)]
mod tests;

pub use catalog::*;
pub use install::*;
pub use manifest::*;
pub use registry::*;

use crate::basic_syntax::Basic;
use crate::lsp::servers::Server;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};

/// An extension installed, as read from its folder.
pub struct Extension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: Option<String>,
    pub repository: Option<String>,
    /// Off in Settings: installed, nothing of it used.
    pub enabled: bool,
    /// Each theme's name and file.
    pub themes: Vec<(String, PathBuf)>,
    pub snippets: Vec<PathBuf>,
    pub languages: Vec<&'static Basic>,
    pub servers: Vec<&'static Server>,
    /// The id servers use for a language, by file extension (`zig` → `zig`).
    pub language_ids: Vec<&'static (String, String)>,
    pub keys: BTreeMap<String, Option<String>>,
    /// Interface languages: each one's code (`fr`), name ("Français") and file.
    pub translations: Vec<(String, String, PathBuf)>,
    /// Its commands, and the code they run (none without commands).
    pub commands: Vec<Command>,
    pub code: Option<crate::extensions::code::Code>,
    /// What in it couldn't be used, said for people.
    pub problems: Vec<String>,
}

/// A command an extension's code runs, listed in ⌘K.
#[derive(Deserialize, Clone, Debug)]
pub struct Command {
    /// As its code knows it (`align-table`).
    pub id: String,
    /// As ⌘K lists it ("Align Table").
    pub title: String,
    #[serde(default)]
    pub takes: Takes,
    /// The files it's for, by extension (`md`): every file when none.
    #[serde(default)]
    pub files: Vec<String>,
}

/// What a command is given.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Takes {
    /// The selection, or the whole file when nothing's selected.
    #[default]
    Selection,
    /// Always the whole file.
    File,
}

impl Command {
    /// Whether it's for a file called `name`.
    pub fn for_file(&self, name: &str) -> bool {
        let extension = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase());
        self.files.is_empty() || extension.is_some_and(|e| self.files.iter().any(|f| f.eq_ignore_ascii_case(&e)))
    }
}

impl Extension {
    /// What it brings, in a few words ("2 themes, a language server").
    pub fn brings(&self) -> String {
        // (In the interface's language: each part a whole phrase, "a theme", "{n} themes".)
        let count = |n: usize, one: &str, many: &str| match n {
            0 => None,
            1 => Some(crate::i18n::t(one.to_string()).to_string()),
            n => Some(crate::i18n::t_with(many, &[("n", &n.to_string())])),
        };
        let parts: Vec<String> = [
            count(self.themes.len(), "a theme", "{n} themes"),
            count(self.languages.len(), "a language", "{n} languages"),
            count(self.servers.len(), "a language server", "{n} language servers"),
            count(self.snippets.len(), "a snippet file", "{n} snippet files"),
            count(self.translations.len(), "an interface language", "{n} interface languages"),
            count(self.commands.len(), "a command", "{n} commands"),
            (!self.keys.is_empty()).then(|| crate::i18n::t("shortcuts").to_string()),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() { crate::i18n::t("nothing Null can use").to_string() } else { parts.join(", ") }
    }
}
