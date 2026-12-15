//! The catalog of extensions, listed on null-ide.com (Settings → Extensions).

use super::*;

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
pub(super) fn read_catalog(bytes: &[u8]) -> Result<Vec<Listed>, String> {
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
