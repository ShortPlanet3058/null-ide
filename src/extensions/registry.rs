//! The extensions installed: read once at launch (and again when they change), and what each part of Null asks of them.

use super::*;

/// Where extensions are installed: Null's own folder, never the project's.
pub fn folder() -> Option<PathBuf> {
    Some(crate::tools::data_dir()?.join("extensions"))
}

/// What was read last: shared with whoever's using one when it's read again, and let go
/// of when they're done. (The languages and servers in them are made once, see
/// `manifest::made_once`.)
static LOADED: RwLock<Option<Installed>> = RwLock::new(None);

type Installed = Arc<[Arc<Extension>]>;

/// Every extension installed (those turned off too), as last read.
pub fn installed() -> Installed {
    LOADED.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| Arc::from(Vec::new()))
}

fn set(extensions: Vec<Extension>) {
    *LOADED.write().unwrap_or_else(|e| e.into_inner()) = Some(extensions.into_iter().map(Arc::new).collect());
}

/// Uses `extensions` as if read from Null's folder (tests).
#[cfg(test)]
pub fn use_for_test(extensions: Vec<Extension>) {
    set(extensions);
}

/// The extensions in use.
pub fn enabled() -> Vec<Arc<Extension>> {
    installed().iter().filter(|e| e.enabled).cloned().collect()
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
    set(found);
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
    let ids: Vec<&'static (String, String)> = enabled().iter().flat_map(|e| e.language_ids.clone()).collect();
    ids.into_iter().find(|(x, _)| *x == extension).map(|(_, id)| id.as_str())
}

/// The commands extensions bring, with their extension, for a file called `name` (every
/// command when `None`).
pub fn commands(name: Option<&str>) -> Vec<(Arc<Extension>, Command)> {
    enabled()
        .into_iter()
        .flat_map(|e| e.commands.clone().into_iter().map(move |c| (e.clone(), c)))
        .filter(|(_, c)| name.is_none_or(|n| c.for_file(n)))
        .collect()
}

/// The extension `id`, in use, and its command `command`.
pub fn command(id: &str, command: &str) -> Option<(Arc<Extension>, Command)> {
    let extension = enabled().into_iter().find(|e| e.id == id)?;
    let command = extension.commands.iter().find(|c| c.id == command)?.clone();
    Some((extension, command))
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
