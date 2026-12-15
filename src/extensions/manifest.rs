//! Reading an extension's folder: its `extension.json`, and what it brings, checked.

use super::*;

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
    /// The oldest Null it works with ("0.4"): an older one doesn't install it, or use it.
    #[serde(default)]
    needs: Option<String>,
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

#[derive(Deserialize, Debug)]
pub(super) struct ServerSpec {
    pub(super) name: String,
    #[serde(default)]
    pub(super) label: Option<String>,
    #[serde(default)]
    pub(super) extensions: Vec<String>,
    #[serde(default)]
    pub(super) file_names: Vec<String>,
    /// The id the server knows the language by (`zig`); the first extension's when unsaid.
    #[serde(default)]
    pub(super) language_id: Option<String>,
    pub(super) program: String,
    #[serde(default)]
    pub(super) args: Vec<String>,
    pub(super) install: InstallSpec,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
pub(super) enum InstallSpec {
    /// npm packages (the first is the server).
    Npm(Vec<String>),
    /// A Go module.
    Go(String),
    /// A program of its own, for each system, with its checksum.
    Download { version: String, program: String, assets: Vec<AssetSpec> },
    /// Installed by the person themselves: how.
    Yours(String),
}

#[derive(Deserialize, Debug)]
pub(super) struct AssetSpec {
    /// `mac-arm`, `mac-x64`, `linux-arm`, `linux-x64`, `windows-arm`, `windows-x64`.
    target: String,
    url: String,
    sha256: String,
    /// `plain`, `gz`, `tar.gz` or `zip`.
    #[serde(default = "plain")]
    packed: String,
}

pub(super) fn plain() -> String {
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
pub(super) fn inside(dir: &Path, file: &str) -> Option<PathBuf> {
    let relative = Path::new(file);
    if relative.is_absolute() || relative.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    Some(dir.join(relative))
}

/// What reading an extension makes `'static` (its languages, its servers: they're used as
/// Null's own are), kept by what it was made from. Read again (at each reload, one turned
/// off and on, the same version installed again), the one made before is used: reading
/// doesn't keep taking memory; only a changed description makes another.
static MADE: std::sync::Mutex<BTreeMap<String, &'static (dyn std::any::Any + Send + Sync)>> =
    std::sync::Mutex::new(BTreeMap::new());

fn kept<T: std::any::Any + Send + Sync>(key: &str) -> Option<&'static T> {
    MADE.lock().unwrap_or_else(|e| e.into_inner()).get(key).and_then(|made| made.downcast_ref::<T>())
}

fn keep<T: std::any::Any + Send + Sync>(key: String, made: T) -> &'static T {
    let made: &'static T = Box::leak(Box::new(made));
    MADE.lock().unwrap_or_else(|e| e.into_inner()).insert(key, made);
    made
}

/// The one made from `key` before, else `make`'s, kept.
fn made_once<T: std::any::Any + Send + Sync>(key: String, make: impl FnOnce() -> &'static T) -> &'static T {
    if let Some(made) = kept::<T>(&key) {
        return made;
    }
    let made = make();
    MADE.lock().unwrap_or_else(|e| e.into_inner()).insert(key, made);
    made
}

pub(super) fn leak(text: String) -> &'static str {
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
    // Made for a newer Null: not installed, and not used (a step back after an update).
    if let Some(needs) = &manifest.needs
        && crate::updates::newer(crate::updates::current(), needs)
    {
        return Err(crate::i18n::t_with(
            "it needs Null {needs} or later (this is {current}): update Null first",
            &[("needs", needs.trim()), ("current", crate::updates::current())],
        ));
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
        .map(|l| made_once(format!("language {l:?}"), || crate::basic_syntax::made(l.clone())))
        .collect();
    let mut servers = Vec::new();
    let mut language_ids = Vec::new();
    for spec in manifest.servers {
        let key = format!("server {spec:?}");
        let made = match kept::<Made>(&key) {
            Some(made) => Ok(made),
            None => server(spec).map(|made| keep(key, made)),
        };
        match made {
            Ok((server, ids)) => {
                servers.push(*server);
                language_ids.extend(ids.iter());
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
                    let read = crate::extensions::code::Code::read(&path);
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
pub(super) fn server(spec: ServerSpec) -> Result<Made, String> {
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
