//! Installing an extension (from a folder, an archive, a GitHub repository) and removing one.

use super::*;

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
pub(super) fn github_repository(address: &str) -> Option<(String, String)> {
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
