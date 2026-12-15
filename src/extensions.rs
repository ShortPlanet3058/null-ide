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
//!   nothing else of the computer in reach (see `extension_code`).
//!
//! Installed into Null's own folder (`extensions/<id>`), from a folder, an archive or a
//! GitHub repository; each turned off or on in Settings → Extensions.

use crate::basic_syntax::Basic;
use crate::servers::Server;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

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
    pub language_ids: Vec<(String, String)>,
    pub keys: BTreeMap<String, Option<String>>,
    /// Interface languages: each one's code (`fr`), name ("Français") and file.
    pub translations: Vec<(String, String, PathBuf)>,
    /// Its commands, and the code they run (none without commands).
    pub commands: Vec<Command>,
    pub code: Option<crate::extension_code::Code>,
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

// ---------- extension.json ----------

#[derive(Deserialize)]
struct Manifest {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    /// A theme's name and its file.
    #[serde(default)]
    themes: BTreeMap<String, String>,
    #[serde(default)]
    snippets: Vec<String>,
    #[serde(default)]
    languages: Vec<LanguageSpec>,
    #[serde(default)]
    servers: Vec<ServerSpec>,
    #[serde(default)]
    keys: BTreeMap<String, Option<String>>,
    #[serde(default)]
    translations: Vec<TranslationSpec>,
    /// Its WebAssembly module, and the commands it runs.
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    commands: Vec<Command>,
    /// Whatever else it says: told, not used.
    #[serde(flatten)]
    other: BTreeMap<String, Value>,
}

/// A language coloured without a grammar (see `basic_syntax`).
#[derive(Deserialize, Debug, Clone)]
pub struct LanguageSpec {
    pub name: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub file_names: Vec<String>,
    #[serde(default)]
    pub line_comment: Vec<String>,
    #[serde(default)]
    pub block_comment: Option<(String, String)>,
    /// The quotes that open a string ending on its line.
    #[serde(default = "quotes")]
    pub quotes: String,
    /// The marks of a string that can span lines (`"""`, `"""`).
    #[serde(default)]
    pub long_string: Option<(String, String)>,
    #[serde(default = "yes")]
    pub escapes: bool,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub any_case: bool,
    #[serde(default = "yes")]
    pub capital_types: bool,
}

fn quotes() -> String {
    "\"'".into()
}

fn yes() -> bool {
    true
}

/// An interface language: its code (`fr`), its name in itself ("Français"), its file.
#[derive(Deserialize)]
struct TranslationSpec {
    language: String,
    name: String,
    file: String,
}

#[derive(Deserialize)]
struct ServerSpec {
    name: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    file_names: Vec<String>,
    /// The id the server knows the language by (`zig`); the first extension's when unsaid.
    #[serde(default)]
    language_id: Option<String>,
    program: String,
    #[serde(default)]
    args: Vec<String>,
    install: InstallSpec,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum InstallSpec {
    /// npm packages (the first is the server).
    Npm(Vec<String>),
    /// A Go module.
    Go(String),
    /// A program of its own, for each system, with its checksum.
    Download { version: String, program: String, assets: Vec<AssetSpec> },
    /// Installed by the person themselves: how.
    Yours(String),
}

#[derive(Deserialize)]
struct AssetSpec {
    /// `mac-arm`, `mac-x64`, `linux-arm`, `linux-x64`, `windows-arm`, `windows-x64`.
    target: String,
    url: String,
    sha256: String,
    /// `plain`, `gz`, `tar.gz` or `zip`.
    #[serde(default = "plain")]
    packed: String,
}

fn plain() -> String {
    "plain".into()
}

/// What an id may be: lowercase letters, digits, `-` and `.`, a letter or digit first.
pub fn valid_id(id: &str) -> bool {
    id.len() <= 64
        && id.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        && !id.contains("..")
}

/// A file the manifest names, inside the extension's folder (never out of it).
fn inside(dir: &Path, file: &str) -> Option<PathBuf> {
    let relative = Path::new(file);
    if relative.is_absolute() || relative.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    Some(dir.join(relative))
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn leak_all(texts: Vec<String>) -> &'static [&'static str] {
    Box::leak(texts.into_iter().map(leak).collect::<Vec<_>>().into_boxed_slice())
}

/// An extension from its folder: what it says, and what of it can't be used.
pub fn read(dir: &Path) -> Result<Extension, String> {
    let text = std::fs::read_to_string(dir.join("extension.json"))
        .map_err(|_| format!("{} has no extension.json", dir.display()))?;
    let manifest: Manifest = serde_json::from_str(&crate::snippets::without_comments(&text))
        .map_err(|e| format!("its extension.json can't be read: {e}"))?;
    if !valid_id(&manifest.id) {
        return Err(format!("its id \"{}\" isn't one: lowercase letters, digits, - and . only", manifest.id));
    }
    let mut problems: Vec<String> =
        manifest.other.keys().map(|k| format!("\"{k}\" isn't something an extension can bring")).collect();
    let mut file = |what: &str, name: &str| -> Option<PathBuf> {
        match inside(dir, name) {
            Some(path) if path.is_file() => Some(path),
            Some(_) => {
                problems.push(format!("its {what} {name} isn't there"));
                None
            }
            None => {
                problems.push(format!("its {what} {name} is outside its folder"));
                None
            }
        }
    };
    let mut themes = Vec::new();
    for (name, path) in &manifest.themes {
        if let Some(path) = file("theme", path) {
            themes.push((name.clone(), path));
        }
    }
    let snippets: Vec<PathBuf> = manifest.snippets.iter().filter_map(|s| file("snippets", s)).collect();
    let mut translations = Vec::new();
    let mut bad_codes = Vec::new();
    for spec in &manifest.translations {
        let code = spec.language.trim().to_lowercase();
        if code.is_empty() || code == "en" || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            bad_codes.push(format!("\"{}\" isn't a language's code (like \"fr\" or \"pt-br\")", spec.language));
        } else if let Some(path) = file("translations", &spec.file) {
            translations.push((code, spec.name.trim().to_string(), path));
        }
    }
    problems.extend(bad_codes);
    // Translations that don't read are said now, not when chosen.
    for (code, _, path) in &translations {
        match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| crate::i18n::read(&t)) {
            Ok((_, read_problems)) => problems.extend(read_problems.into_iter().map(|p| format!("{code}: {p}"))),
            Err(e) => problems.push(format!("{code}: {e}")),
        }
    }
    // Themes that don't read are said now, not when chosen.
    for (name, path) in &themes {
        match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| crate::theme::own::read(&t)) {
            Ok((_, theme_problems)) => {
                problems.extend(theme_problems.into_iter().map(|p| format!("theme {name}: {p}")))
            }
            Err(e) => problems.push(format!("theme {name}: {e}")),
        }
    }
    let languages = manifest
        .languages
        .iter()
        .filter(|l| {
            let usable = !l.name.trim().is_empty() && !(l.extensions.is_empty() && l.file_names.is_empty());
            if !usable {
                problems.push(format!("language \"{}\" names no files it's for", l.name));
            }
            usable
        })
        .map(|l| crate::basic_syntax::made(l.clone()))
        .collect();
    let mut servers = Vec::new();
    let mut language_ids = Vec::new();
    for spec in manifest.servers {
        match server(spec) {
            Ok((server, ids)) => {
                servers.push(server);
                language_ids.extend(ids);
            }
            Err(e) => problems.push(e),
        }
    }
    let mut code = None;
    let mut commands = Vec::new();
    match (&manifest.code, manifest.commands.is_empty()) {
        (Some(_), true) => problems.push("its code has no commands listed".into()),
        (None, false) => problems.push("its commands have no code to run (\"code\")".into()),
        (Some(name), false) => {
            match inside(dir, name) {
                Some(path) if path.is_file() => {
                    let read = crate::extension_code::Code::read(&path);
                    match read.problem() {
                        Some(problem) => problems.push(problem.to_string()),
                        None => code = Some(read),
                    }
                }
                Some(_) => problems.push(format!("its code {name} isn't there")),
                None => problems.push(format!("its code {name} is outside its folder")),
            }
            for command in manifest.commands {
                if command.id.is_empty() || command.title.trim().is_empty() {
                    problems.push("a command needs an id and a title".into());
                } else if commands.iter().any(|c: &Command| c.id == command.id) {
                    problems.push(format!("two commands are called \"{}\"", command.id));
                } else {
                    commands.push(command);
                }
            }
            if code.is_none() {
                commands.clear();
            }
        }
        (None, true) => {}
    }
    Ok(Extension {
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        author: manifest.author,
        repository: manifest.repository,
        enabled: true,
        themes,
        snippets,
        languages,
        servers,
        language_ids,
        keys: manifest.keys,
        translations,
        commands,
        code,
        problems,
    })
}

/// A server made one of Null's, and the language ids it knows files by (extension, id).
type Made = (&'static Server, Vec<(String, String)>);

/// A language server as an extension describes it, made one of Null's.
fn server(spec: ServerSpec) -> Result<Made, String> {
    use crate::download::{Asset, Packed, Target};
    use crate::servers::{Download, Install};
    let named = |what: &str| format!("server {}: {what}", spec.name);
    if spec.name.is_empty() || spec.name.contains(['/', '\\']) || spec.name.starts_with('.') {
        return Err(named("its name can't be a folder's"));
    }
    if spec.extensions.is_empty() && spec.file_names.is_empty() {
        return Err(named("it names no files it serves"));
    }
    let install = match spec.install {
        InstallSpec::Npm(packages) if !packages.is_empty() => Install::Npm(leak_all(packages)),
        InstallSpec::Npm(_) => return Err(named("no npm package named")),
        InstallSpec::Go(module) => Install::Go(leak(module)),
        InstallSpec::Yours(how) => Install::Yours(leak(how)),
        InstallSpec::Download { version, program, assets } => {
            let mut made = Vec::new();
            for asset in assets {
                let target = match asset.target.as_str() {
                    "mac-arm" => Target::MacArm,
                    "mac-x64" => Target::MacX64,
                    "linux-arm" => Target::LinuxArm,
                    "linux-x64" => Target::LinuxX64,
                    "windows-arm" => Target::WindowsArm,
                    "windows-x64" => Target::WindowsX64,
                    other => return Err(named(&format!("no system called \"{other}\""))),
                };
                let packed = match asset.packed.as_str() {
                    "plain" => Packed::Plain,
                    "gz" => Packed::Gz,
                    "tar.gz" | "tgz" => Packed::TarGz,
                    "zip" => Packed::Zip,
                    other => return Err(named(&format!("\"{other}\" isn't a way files are packed"))),
                };
                let sha = asset.sha256.trim().to_lowercase();
                if sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Err(named("each download needs its SHA-256"));
                }
                if !asset.url.starts_with("https://") {
                    return Err(named("downloads come over https"));
                }
                made.push(Asset { target, url: leak(asset.url), sha256: leak(sha), packed });
            }
            if version.is_empty() || version.contains(['/', '\\']) || version.starts_with('.') {
                return Err(named("its version can't be a folder's"));
            }
            let download =
                Download { version: leak(version), assets: Box::leak(made.into_boxed_slice()), program: leak(program) };
            Install::Download(Box::leak(Box::new(download)))
        }
    };
    let id = spec.language_id.clone().or_else(|| spec.extensions.first().cloned()).unwrap_or_default();
    let ids = spec.extensions.iter().map(|e| (e.to_lowercase(), id.clone())).collect();
    let label = spec.label.unwrap_or_else(|| spec.name.clone());
    let server = Server {
        name: leak(spec.name),
        label: leak(label),
        extensions: leak_all(spec.extensions.into_iter().map(|e| e.to_lowercase()).collect()),
        file_names: leak_all(spec.file_names),
        program: leak(spec.program),
        args: leak_all(spec.args),
        install,
    };
    Ok((Box::leak(Box::new(server)), ids))
}

// ---------- installed ----------

/// Where extensions are installed: Null's own folder, never the project's.
pub fn folder() -> Option<PathBuf> {
    Some(crate::tools::data_dir()?.join("extensions"))
}

/// What was read last. (Kept for good: what an extension brings is handed out as
/// `'static`, as Null's own languages and servers are; a reload leaks the few bytes read.)
static LOADED: RwLock<&'static [Extension]> = RwLock::new(&[]);

/// Every extension installed (those turned off too), as last read.
pub fn installed() -> &'static [Extension] {
    *LOADED.read().unwrap_or_else(|e| e.into_inner())
}

/// Uses `extensions` as if read from Null's folder (tests).
#[cfg(test)]
pub fn use_for_test(extensions: Vec<Extension>) {
    *LOADED.write().unwrap_or_else(|e| e.into_inner()) = Box::leak(extensions.into_boxed_slice());
}

/// The extensions in use.
pub fn enabled() -> Vec<&'static Extension> {
    installed().iter().filter(|e| e.enabled).collect()
}

/// Reads the installed extensions again (after an install, a removal, one turned off).
/// Those that can't be read at all are left out, said in what's returned.
pub fn reload(disabled: &[String]) -> Vec<String> {
    let mut failed = Vec::new();
    let mut found = Vec::new();
    let dirs: Vec<PathBuf> = folder()
        .and_then(|f| std::fs::read_dir(f).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    for dir in dirs {
        match read(&dir) {
            Ok(mut extension) => {
                extension.enabled = !disabled.contains(&extension.id);
                found.push(extension);
            }
            Err(e) => failed.push(format!("{}: {e}", dir.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    found.sort_by_key(|e| e.name.to_lowercase());
    *LOADED.write().unwrap_or_else(|e| e.into_inner()) = Box::leak(found.into_boxed_slice());
    failed
}

/// The themes extensions bring: each one's name and file.
pub fn themes() -> Vec<(String, PathBuf)> {
    enabled().iter().flat_map(|e| e.themes.iter().cloned()).collect()
}

pub fn snippet_files() -> Vec<PathBuf> {
    enabled().iter().flat_map(|e| e.snippets.iter().cloned()).collect()
}

pub fn languages() -> Vec<&'static Basic> {
    enabled().iter().flat_map(|e| e.languages.iter().copied()).collect()
}

pub fn servers() -> Vec<&'static Server> {
    enabled().iter().flat_map(|e| e.servers.iter().copied()).collect()
}

/// The id a server knows a language by, for a file extension an extension's server serves.
pub fn language_id(extension: &str) -> Option<&'static str> {
    let extension = extension.to_lowercase();
    enabled().iter().flat_map(|e| e.language_ids.iter()).find(|(x, _)| *x == extension).map(|(_, id)| id.as_str())
}

/// The commands extensions bring, with their extension, for a file called `name` (every
/// command when `None`).
pub fn commands(name: Option<&str>) -> Vec<(&'static Extension, &'static Command)> {
    enabled()
        .into_iter()
        .flat_map(|e| e.commands.iter().map(move |c| (e, c)))
        .filter(|(_, c)| name.is_none_or(|n| c.for_file(n)))
        .collect()
}

/// The extension `id`, in use, and its command `command`.
pub fn command(id: &str, command: &str) -> Option<(&'static Extension, &'static Command)> {
    let extension = enabled().into_iter().find(|e| e.id == id)?;
    Some((extension, extension.commands.iter().find(|c| c.id == command)?))
}

/// The command a shortcut names: "Tables: Align Table" as ⌘K lists it, its title alone,
/// or `tables.align-table`. Its extension's id and its own.
pub fn command_named(name: &str) -> Option<(String, String)> {
    let plain =
        |t: &str| t.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect::<String>();
    let wanted = plain(name);
    commands(None)
        .into_iter()
        .find(|(e, c)| {
            [format!("{}{}", e.name, c.title), c.title.clone(), format!("{}{}", e.id, c.id)]
                .iter()
                .any(|n| plain(n) == wanted)
        })
        .map(|(e, c)| (e.id.clone(), c.id.clone()))
}

/// The interface languages extensions bring: each one's code, name and file.
pub fn translations() -> Vec<(String, String, PathBuf)> {
    enabled().iter().flat_map(|e| e.translations.iter().cloned()).collect()
}

/// Shortcuts extensions bring (yours over them, in settings).
pub fn keys() -> BTreeMap<String, Option<String>> {
    enabled().iter().flat_map(|e| e.keys.clone()).collect()
}

// ---------- installing ----------

/// Installs the extension in `source` (a folder holding `extension.json`, or holding one
/// folder that does, as an unpacked archive is), replacing the one with its id. Its id.
pub fn install_folder(source: &Path) -> Result<String, String> {
    let source = found_in(source).ok_or("There's no extension.json there.")?;
    let extension = read(&source)?;
    let into = folder().ok_or("There's no folder to install into.")?;
    std::fs::create_dir_all(&into).map_err(|e| {
        crate::i18n::t_with("Couldn't create {0}: {e}", &[("0", &into.display().to_string()), ("e", &e.to_string())])
    })?;
    // Copied beside, then put in place: a failure halfway leaves nothing half-made.
    let staging = into.join(format!(".{}-installing", extension.id));
    let _ = std::fs::remove_dir_all(&staging);
    copy_dir(&source, &staging).map_err(|e| {
        let _ = std::fs::remove_dir_all(&staging);
        crate::i18n::t_with("Couldn't copy it: {e}", &[("e", &e.to_string())])
    })?;
    let target = into.join(&extension.id);
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&staging, &target)
        .map_err(|e| crate::i18n::t_with("Couldn't put it in place: {e}", &[("e", &e.to_string())]))?;
    Ok(extension.id)
}

/// Installs from an archive's bytes (a `.zip`, or `.tar.gz`), checked against `sha256`
/// when one's given.
pub fn install_archive(bytes: &[u8], sha256: Option<&str>) -> Result<String, String> {
    if let Some(sha) = sha256 {
        crate::download::verify(bytes, sha)?;
    }
    let packed = if bytes.starts_with(b"PK") {
        crate::download::Packed::Zip
    } else if bytes.starts_with(&[0x1f, 0x8b]) {
        crate::download::Packed::TarGz
    } else {
        return Err("That isn't a .zip or .tar.gz archive.".into());
    };
    let into = folder().ok_or("There's no folder to install into.")?;
    let unpacking = into.join(format!(".unpacking-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&unpacking);
    std::fs::create_dir_all(&unpacking).map_err(|e| e.to_string())?;
    let installed =
        crate::download::unpack(bytes, packed, &unpacking, "extension").and_then(|()| install_folder(&unpacking));
    let _ = std::fs::remove_dir_all(&unpacking);
    installed
}

/// Installs from the web: an archive's address (checked against `sha256` when given), or
/// a GitHub repository's (its latest release's archive, else its main branch).
pub fn install_from(address: &str, sha256: Option<&str>) -> Result<String, String> {
    let address = address.trim().trim_end_matches('/');
    if !address.starts_with("https://") {
        return Err("Extensions come over https.".into());
    }
    let url = match github_repository(address) {
        Some((owner, repo)) => github_archive(&owner, &repo)?,
        None => address.to_string(),
    };
    let bytes = crate::download::fetch(&url)?;
    install_archive(&bytes, sha256)
}

/// `https://github.com/owner/repo` (and `.git`): owner and repository.
fn github_repository(address: &str) -> Option<(String, String)> {
    let rest = address.strip_prefix("https://github.com/")?;
    let mut parts = rest.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?.trim_end_matches(".git"));
    (parts.next().is_none() && !owner.is_empty() && !repo.is_empty()).then(|| (owner.into(), repo.into()))
}

/// A repository's archive to install: its latest release's `.zip` asset, else the
/// release's source, else its default branch.
fn github_archive(owner: &str, repo: &str) -> Result<String, String> {
    let api = format!("https://api.github.com/repos/{owner}/{repo}/releases/latest");
    if let Ok(bytes) = crate::download::fetch(&api)
        && let Ok(release) = serde_json::from_slice::<Value>(&bytes)
    {
        let asset = release["assets"].as_array().into_iter().flatten().find_map(|a| {
            let name = a["name"].as_str()?;
            name.ends_with(".zip").then(|| a["browser_download_url"].as_str().map(str::to_string)).flatten()
        });
        if let Some(url) = asset.or_else(|| release["zipball_url"].as_str().map(str::to_string)) {
            return Ok(url);
        }
    }
    Ok(format!("https://github.com/{owner}/{repo}/archive/HEAD.zip"))
}

/// Removes an installed extension (to the Trash).
pub fn remove(id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err(format!("\"{id}\" isn't an extension's id"));
    }
    let dir = folder().ok_or("There's no extensions folder.")?.join(id);
    if !dir.is_dir() {
        return Err(format!("{id} isn't installed"));
    }
    crate::fs_ops::move_to_trash(&dir)
}

/// The folder holding `extension.json`: `dir`, or its one folder (an unpacked archive's).
fn found_in(dir: &Path) -> Option<PathBuf> {
    if dir.join("extension.json").is_file() {
        return Some(dir.to_path_buf());
    }
    let inner: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    match inner.as_slice() {
        [one] if one.join("extension.json").is_file() => Some(one.clone()),
        _ => None,
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = entry.file_name();
        // (Not a repository's history or links pointing elsewhere.)
        if name == ".git" || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            copy_dir(&entry.path(), &to.join(&name))?;
        } else {
            std::fs::copy(entry.path(), to.join(&name))?;
        }
    }
    Ok(())
}

// ---------- the catalog ----------

/// Where the catalog of extensions is listed.
pub const CATALOG: &str = "https://null-ide.com/extensions/index.json";

/// One extension the catalog lists.
#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    /// Its archive, and the archive's SHA-256.
    pub download: String,
    pub sha256: String,
    /// What it brings, as the catalog says it ("themes", "languages", "servers"…).
    #[serde(default)]
    pub brings: Vec<String>,
}

/// The catalog, read from the web. Blocking: off the window's thread.
pub fn catalog() -> Result<Vec<Listed>, String> {
    let bytes = match crate::download::fetch(CATALOG) {
        Ok(bytes) => bytes,
        // (Not there yet: nothing listed, rather than a fault.)
        Err(e) if e.contains("404") => return Ok(Vec::new()),
        Err(_) => return Err("The catalog can't be reached right now.".into()),
    };
    read_catalog(&bytes)
}

/// The catalog's entries, from its file: `{ "extensions": [ … ] }` (a bare list too).
/// Entries that can't be read, or don't come over https, are left out.
fn read_catalog(bytes: &[u8]) -> Result<Vec<Listed>, String> {
    let list: Value = serde_json::from_slice(bytes).map_err(|_| "The catalog can't be read.".to_string())?;
    let entries = match list {
        Value::Array(entries) => entries,
        list => list["extensions"].as_array().cloned().unwrap_or_default(),
    };
    Ok(entries
        .into_iter()
        .filter_map(|e| serde_json::from_value::<Listed>(e).ok())
        .filter(|l| valid_id(&l.id) && l.download.starts_with("https://"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    const ZIG: &str = r#"{
        // Comments allowed, as in settings.
        "id": "zig",
        "name": "Zig",
        "version": "0.1.0",
        "description": "Zig's colours and its language server",
        "themes": { "Zig Night": "themes/night.json" },
        "snippets": ["snippets/zig.code-snippets"],
        "languages": [{
            "name": "Zig",
            "extensions": ["zig", "zon"],
            "line_comment": ["//"],
            "keywords": ["const", "var", "fn", "pub", "return"]
        }],
        "servers": [{
            "name": "zls",
            "label": "Zig",
            "extensions": ["zig"],
            "program": "zls",
            "install": { "yours": "brew install zls" }
        }],
        "keys": { "cmd-k z": "toggle focus mode" },
        "panels": []
    }"#;

    #[test]
    fn an_extension_is_read_with_what_it_brings() {
        let dir = crate::tools::test_dir("extension-read");
        let _ = std::fs::remove_dir_all(&dir);
        write(
            &dir,
            &[
                ("extension.json", ZIG),
                ("themes/night.json", r##"{ "based_on": "null", "colors": { "caret": "#f7a41d" } }"##),
                ("snippets/zig.code-snippets", r#"{ "Main": { "prefix": "main", "body": "pub fn main() void {}" } }"#),
            ],
        );
        let extension = read(&dir).unwrap();
        assert_eq!((extension.id.as_str(), extension.version.as_str()), ("zig", "0.1.0"));
        assert_eq!(extension.themes[0].0, "Zig Night");
        assert_eq!(extension.languages[0].name, "Zig");
        assert_eq!(extension.servers[0].program, "zls");
        assert_eq!(extension.language_ids, [("zig".to_string(), "zig".to_string())]);
        assert_eq!(extension.brings(), "a theme, a language, a language server, a snippet file, shortcuts");
        assert_eq!(extension.problems, ["\"panels\" isn't something an extension can bring"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn what_an_extension_names_stays_in_its_folder() {
        let dir = crate::tools::test_dir("extension-outside");
        let _ = std::fs::remove_dir_all(&dir);
        write(
            &dir,
            &[(
                "extension.json",
                r#"{ "id": "bad", "name": "Bad", "version": "1", "themes": { "Out": "../../settings.json" },
                     "servers": [{ "name": "../x", "extensions": ["x"], "program": "x", "install": { "yours": "" } }] }"#,
            )],
        );
        let extension = read(&dir).unwrap();
        assert!(extension.themes.is_empty() && extension.servers.is_empty());
        assert_eq!(extension.problems.len(), 2, "{:?}", extension.problems);
        assert!(!valid_id("../zig") && !valid_id("Zig") && valid_id("acme.zig-2"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_download_needs_its_checksum() {
        let spec = |sha: &str| -> ServerSpec {
            serde_json::from_value(serde_json::json!({
                "name": "zls", "extensions": ["zig"], "program": "zls",
                "install": { "download": { "version": "0.13.0", "program": "zls", "assets": [
                    { "target": "mac-arm", "url": "https://example.com/zls.tar.gz", "sha256": sha, "packed": "tar.gz" }
                ] } }
            }))
            .unwrap()
        };
        assert!(server(spec("abc")).is_err());
        let (server, _) = server(spec(&"a".repeat(64))).unwrap();
        assert!(matches!(server.install, crate::servers::Install::Download(d) if d.assets.len() == 1));
    }

    #[test]
    fn installed_from_a_folder_or_an_unpacked_archive() {
        let source = crate::tools::test_dir("extension-source");
        let _ = std::fs::remove_dir_all(&source);
        write(
            &source,
            &[
                ("zig-main/extension.json", ZIG),
                ("zig-main/themes/night.json", "{}"),
                ("zig-main/snippets/zig.code-snippets", "{}"),
            ],
        );
        let id = install_folder(&source).unwrap();
        assert_eq!(id, "zig");
        let dir = folder().unwrap().join("zig");
        assert!(dir.join("extension.json").is_file() && dir.join("themes/night.json").is_file());
        reload(&[]);
        assert!(installed().iter().any(|e| e.id == "zig" && e.enabled));
        // What it brings, where Null looks for each.
        assert!(crate::theme::own::names().contains(&"Zig Night".to_string()));
        assert!(crate::theme::own::load("Zig Night").is_ok());
        assert_eq!(crate::basic_syntax::for_path(Path::new("a.zon")).map(|b| b.name), Some("Zig"));
        assert_eq!(crate::servers::for_path(Path::new("a.zig")).map(|s| s.program), Some("zls"));
        assert_eq!(crate::servers::language_id(Path::new("a.zig")), "zig");
        assert_eq!(keys().get("cmd-k z"), Some(&Some("toggle focus mode".to_string())));
        reload(&["zig".to_string()]);
        assert!(installed().iter().any(|e| e.id == "zig" && !e.enabled));
        assert!(!enabled().iter().any(|e| e.id == "zig"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::remove_dir_all(&source).ok();
    }

    /// Null's Zig extension (extensions/zig), the guide's example of data only, reads whole.
    #[test]
    fn the_example_in_the_docs_is_one() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions/zig");
        let extension = read(&dir).unwrap();
        assert!(extension.problems.is_empty(), "{:?}", extension.problems);
        assert_eq!(extension.brings(), "a theme, a language, a language server, a snippet file");
        let snippets = crate::snippets::parse(&std::fs::read_to_string(&extension.snippets[0]).unwrap());
        assert_eq!(snippets.len(), 2);
    }

    /// Null's Encode extension (extensions/encode), the example with code: its commands run, sandboxed.
    #[test]
    fn the_example_with_code_runs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions/encode");
        let extension = read(&dir).unwrap();
        assert!(extension.problems.is_empty(), "{:?}", extension.problems);
        assert_eq!(extension.brings(), "4 commands");
        let code = extension.code.as_ref().unwrap();
        let run = |command: &str, text: &str| {
            let request = crate::extension_code::Request {
                command,
                text,
                selection: true,
                file: Some("a.txt"),
                language: "Plain Text",
            };
            code.run(&request).unwrap()
        };
        assert_eq!(run("base64-encode", "héllo").text.as_deref(), Some("aMOpbGxv"));
        assert_eq!(run("base64-decode", "aMOpbGxv").text.as_deref(), Some("héllo"));
        assert_eq!(run("url-encode", "a b&c").text.as_deref(), Some("a%20b%26c"));
        assert!(run("base64-decode", "not base64!").error.is_some());
    }

    /// Null's French pack reads whole, and every word in it is one Null still writes (a
    /// sentence reworded in the code leaves its old translation unused: said here).
    #[test]
    fn the_french_pack_matches_the_code() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let extension = read(&root.join("extensions/french")).unwrap();
        assert!(extension.problems.is_empty(), "{:?}", extension.problems);
        assert_eq!(extension.brings(), "an interface language");
        let (code, _, file) = &extension.translations[0];
        assert_eq!(code, "fr");
        let (table, _) = crate::i18n::read(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert!(table.len() > 500, "{} words", table.len());
        fn sources(dir: &Path, into: &mut String) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    sources(&path, into);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    into.push_str(&std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        let mut code = String::new();
        sources(&root.join("src"), &mut code);
        let mut gone: Vec<&String> =
            table.keys().filter(|english| !code.contains(&format!("\"{}\"", english.replace('\t', "\\t")))).collect();
        gone.sort();
        assert!(gone.is_empty(), "no longer in the code: {gone:#?}");
        // A template's parts, all there in the translation, as written.
        let parts = |text: &str| {
            let mut found: Vec<String> =
                regex::Regex::new(r"\{[a-z_0-9]*\}").unwrap().find_iter(text).map(|m| m.as_str().to_string()).collect();
            found.sort();
            found
        };
        let mut wrong: Vec<(&String, &gpui::SharedString)> =
            table.iter().filter(|(english, french)| parts(english) != parts(french)).collect();
        wrong.sort();
        assert!(wrong.is_empty(), "parts missing or added: {wrong:#?}");
    }

    /// The guide's extension (docs/extension-guide.md, docs/extensions/my-first): its theme
    /// reads, and its command makes a list and takes it back.
    #[test]
    fn the_guide_s_extension_works() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/extensions/my-first");
        let extension = read(&dir).unwrap();
        assert!(extension.problems.is_empty(), "{:?}", extension.problems);
        assert_eq!(extension.brings(), "a theme, a command");
        assert!(extension.commands[0].for_file("notes.md") && !extension.commands[0].for_file("main.rs"));
        let run = |text: &str| {
            let request = crate::extension_code::Request {
                command: "bullets",
                text,
                selection: true,
                file: Some("notes.md"),
                language: "Markdown",
            };
            extension.code.as_ref().unwrap().run(&request).unwrap().text.unwrap()
        };
        assert_eq!(run("milk\neggs\n"), "- milk\n- eggs\n");
        assert_eq!(run("- milk\n- eggs\n"), "milk\neggs\n");
        // The guide shows the same code as the example's.
        let guide = std::fs::read_to_string(dir.join("../../extension-guide.md")).unwrap();
        let code = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert!(guide.contains(code.trim()), "docs/extension-guide.md shows other code than my-first/src/lib.rs");
    }

    #[test]
    fn commands_without_code_and_code_outside_are_said() {
        let dir = std::env::temp_dir().join(format!("null-ext-code-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |manifest: &str| {
            std::fs::write(dir.join("extension.json"), manifest).unwrap();
            read(&dir).unwrap()
        };
        let base = r#""id": "x", "name": "X", "version": "1""#;
        let e = write(&format!(r#"{{ {base}, "commands": [{{ "id": "go", "title": "Go" }}] }}"#));
        assert!(e.commands.is_empty() && e.problems[0].contains("no code"), "{:?}", e.problems);
        let e = write(&format!(r#"{{ {base}, "code": "../x.wasm", "commands": [{{ "id": "go", "title": "Go" }}] }}"#));
        assert!(e.commands.is_empty() && e.problems[0].contains("outside"), "{:?}", e.problems);
        std::fs::write(dir.join("bad.wasm"), b"\0asm nonsense").unwrap();
        let e = write(&format!(r#"{{ {base}, "code": "bad.wasm", "commands": [{{ "id": "go", "title": "Go" }}] }}"#));
        assert!(e.commands.is_empty() && e.problems[0].contains("isn't WebAssembly"), "{:?}", e.problems);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_command_knows_its_files() {
        let command = Command { id: "a".into(), title: "A".into(), takes: Takes::Selection, files: vec!["md".into()] };
        assert!(command.for_file("notes.MD"));
        assert!(!command.for_file("main.rs"));
        assert!(!command.for_file("Makefile"));
        assert!(Command { files: vec![], ..command }.for_file("Makefile"));
    }

    /// The catalog the site publishes (site/extensions/index.json) reads whole: every entry
    /// Null's own, from null-ide.com, with its checksum. (A 0.3.0 found it empty: the file
    /// was a bare list, read as `{ "extensions": … }`.)
    #[test]
    fn the_published_catalog_reads() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("site/extensions/index.json");
        let listed = read_catalog(&std::fs::read(path).unwrap()).unwrap();
        let ids: Vec<&str> = listed.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["french", "zig", "encode"]);
        for entry in &listed {
            assert!(entry.download.starts_with("https://null-ide.com/extensions/"), "{}", entry.download);
            assert_eq!(entry.sha256.len(), 64, "{}", entry.id);
        }
        // Either shape reads.
        assert_eq!(
            read_catalog(br#"[{"id":"a","name":"A","version":"1","download":"https://x/a.zip","sha256":"0"}]"#)
                .unwrap()
                .len(),
            1
        );
        assert!(read_catalog(b"{}").unwrap().is_empty());
    }

    #[test]
    fn github_addresses_are_known() {
        assert_eq!(github_repository("https://github.com/acme/null-zig"), Some(("acme".into(), "null-zig".into())));
        assert_eq!(github_repository("https://github.com/acme/null-zig.git"), Some(("acme".into(), "null-zig".into())));
        assert_eq!(github_repository("https://github.com/acme/null-zig/releases"), None);
    }
}
