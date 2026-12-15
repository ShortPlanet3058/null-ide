//! ⌘P's files: listing a project's, ranking them for what's typed, places pasted after a name, and a new file to make.

use super::*;

impl Palette {
    /// Whether a "Create …" row is listed (tests).
    #[cfg(test)]
    pub fn offers_to_create(&self) -> bool {
        self.rows.iter().any(|r| r.item == Item::NewFile)
    }

    /// A path pasted whole, inside one of the folders, as ⌘P lists it (`src/a.rs`).
    pub(super) fn inside_project(&self, name: &str) -> String {
        let path = Path::new(name);
        match path.is_absolute() && self.roots.contains(path) {
            true => self.roots.display(path),
            false => name.to_string(),
        }
    }

    /// Whether `name` (as typed in ⌘P) could be a new file: a file's name (an extension, or
    /// in a folder), no file listed already, and nothing in the way on disk.
    pub(super) fn could_create(&self, name: &str) -> bool {
        let name = name.trim();
        let last = name.rsplit(['/', '\\']).next().unwrap_or("");
        let looks_like_a_file = last.contains('.') || name.contains('/');
        looks_like_a_file
            && !name.ends_with(['/', '\\'])
            && !self.files.iter().any(|f| f.relative == name)
            && crate::fs_ops::check_name(name, true).is_ok()
            && !crate::project_fs::exists(&self.typed_path(name))
    }

    /// Where a name typed in ⌘P is: whole if it's a whole path, in the folder it starts with
    /// when the window has several (`api/src/x.rs`), else in the first.
    pub(super) fn typed_path(&self, name: &str) -> PathBuf {
        let path = Path::new(name.trim());
        if path.is_absolute() {
            return path.to_path_buf();
        }
        if self.roots.several() {
            let mut parts = path.components();
            if let Some(first) = parts.next() {
                let first = first.as_os_str().to_string_lossy();
                if let Some(root) = self.roots.all().iter().find(|r| self.roots.label(r) == first) {
                    return root.join(parts.as_path());
                }
            }
        }
        self.roots.primary().join(path)
    }

    pub(super) fn file_rows(&mut self, query: &str) {
        // A hidden extra for those who know it: ":42" goes to line 42.
        if let Some(line) = query.strip_prefix(':').and_then(|n| n.trim().parse().ok()) {
            return self.push(Item::Line(line), Vec::new(), false);
        }
        if query.is_empty() {
            if self.recent_files.is_empty() {
                for i in 0..self.files.len().min(MAX_STARTER_FILES) {
                    self.push(Item::File(i), Vec::new(), false);
                }
            } else {
                for i in 0..self.recent_files.len() {
                    self.push(Item::RecentFile(i), Vec::new(), false);
                }
            }
            return;
        }
        let recent: HashSet<PathBuf> = self.recent_files.iter().map(|f| f.path.clone()).collect();
        let mut found = rank_files(&self.files, query, &recent);
        // Only those shown sorted (the best first), not every match.
        if found.len() > MAX_RESULTS {
            found.select_nth_unstable_by_key(MAX_RESULTS, |(score, i, _)| sort_key(*score, &self.files[*i], *i));
            found.truncate(MAX_RESULTS);
        }
        found.sort_by_key(|(score, i, _)| sort_key(*score, &self.files[*i], *i));
        for (_, i, highlights) in found.into_iter().take(MAX_RESULTS) {
            self.push(Item::File(i), highlights, false);
        }
    }
}

/// The order of ⌘P's files: the best score first, then the shorter name (the source
/// before what's built from it: test_cart.py before test_cart.cpython-312.pyc).
pub(super) fn sort_key(score: i32, file: &FileEntry, i: usize) -> (std::cmp::Reverse<i32>, usize, usize) {
    (std::cmp::Reverse(score), file.relative.len() - file.name_start, i)
}

/// The files matching `query`, each with its score (`recent` ones a little higher), its
/// place in `files` and the letters matched.
pub(super) fn rank_files(files: &[FileEntry], query: &str, recent: &HashSet<PathBuf>) -> Vec<(i32, usize, Vec<usize>)> {
    let folded = fuzzy::folded(query);
    let rank = |(i, f): (usize, &FileEntry)| -> Option<(i32, usize, Vec<usize>)> {
        // A quick look first: most files don't have the letters at all (a name that
        // matches is in the path that does).
        if !fuzzy::fits(&f.relative, &folded) {
            return None;
        }
        {
            // A match within the file name beats one spread across folders.
            let in_name = fuzzy::score(&f.relative[f.name_start..], query)
                .map(|(s, h)| (s + 15, h.into_iter().map(|b| b + f.name_start).collect()));
            let in_path = fuzzy::score(&f.relative, query);
            let (score, highlights) = match (in_name, in_path) {
                (Some(a), Some(b)) => {
                    if a.0 >= b.0 {
                        a
                    } else {
                        b
                    }
                }
                (a, b) => a.or(b)?,
            };
            let boost = if recent.contains(&f.path) { 10 } else { 0 };
            Some((score + boost, i, highlights))
        }
    };
    // A big project's files ranked on every core (one by one, a letter typed took up
    // to 80 ms over 42,000 files).
    const SIDE_BY_SIDE_FROM: usize = 4_000;
    if files.len() < SIDE_BY_SIDE_FROM {
        files.iter().enumerate().filter_map(rank).collect()
    } else {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let size = files.len().div_ceil(cores);
        std::thread::scope(|s| {
            let parts: Vec<_> = files
                .chunks(size)
                .enumerate()
                .map(|(n, chunk)| {
                    let rank = &rank;
                    s.spawn(move || {
                        chunk.iter().enumerate().filter_map(|(i, f)| rank((n * size + i, f))).collect::<Vec<_>>()
                    })
                })
                .collect();
            parts.into_iter().flat_map(|part| part.join().unwrap_or_default()).collect()
        })
    }
}

/// The project's files as ⌘P last listed them, when it listed these folders (else none).
pub(crate) fn files_listed(roots: &[PathBuf]) -> Vec<PathBuf> {
    LISTED
        .lock()
        .ok()
        .and_then(|last| {
            last.as_ref()
                .filter(|((r, _), _)| r == roots)
                .map(|(_, files)| files.iter().map(|f| f.path.clone()).collect())
        })
        .unwrap_or_default()
}

/// The project's files listed a moment after it opens (in the background), so the first
/// ⌘P shows them at once.
pub(crate) fn list_files_soon(roots: crate::roots::ProjectRoots, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
        // (The settings now: the project's own, read since it opened.)
        let Ok(hide) = cx.update(|cx| cx.global::<crate::settings::Settings>().hidden_paths()) else { return };
        let key = (roots.all().to_vec(), hide.clone());
        let files = cx.background_executor().spawn(async move { list_files_in(&roots, &hide) }).await;
        if let Ok(mut last) = LISTED.lock() {
            // (Unless ⌘P has listed them meanwhile.)
            if last.as_ref().is_none_or(|(k, _)| *k != key) {
                *last = Some((key, files));
            }
        }
    })
    .detach();
}

/// Every file in the window's folders, each as [`list_files`] lists them, folder after folder.
pub(crate) fn list_files_in(roots: &crate::roots::ProjectRoots, hide: &[String]) -> Vec<FileEntry> {
    if !roots.several() {
        return list_files_under(roots.primary(), roots, hide);
    }
    // (Each folder its share of the most listed: a big first one doesn't leave the others out.)
    let share = MAX_FILES / roots.all().len();
    roots
        .all()
        .iter()
        .flat_map(|root| {
            let mut files = list_files_under(root, roots, hide);
            files.truncate(share);
            files
        })
        .collect()
}

/// Every file in the project, respecting `.gitignore` and the `hide` setting, sorted by path.
#[cfg(test)]
pub(crate) fn list_files(root: &Path, hide: &[String]) -> Vec<FileEntry> {
    list_files_under(root, &crate::roots::ProjectRoots::new(root.to_path_buf()), hide)
}

/// The files in `root` (one of `roots`), as shown among them all. Its folders are read side
/// by side (one by one, 42,000 files took 1.4 s).
fn list_files_under(root: &Path, roots: &crate::roots::ProjectRoots, hide: &[String]) -> Vec<FileEntry> {
    use ignore::WalkState;
    let hidden = crate::project_index::hidden_rules(root, hide);
    // A server's: listed there, in one go.
    if let Some(remote) = crate::remote::of(root) {
        let listed = crate::remote::list_files(&remote.host, &remote.path, MAX_FILES * 4).unwrap_or_default();
        let mut files: Vec<FileEntry> = listed
            .iter()
            .map(|p| crate::remote::path(&remote.host, p))
            .filter(|p| !hidden.matched_path_or_any_parents(p, false).is_ignore())
            .map(|p| FileEntry::new(p, roots))
            .collect();
        files.sort_by(|a, b| a.relative.cmp(&b.relative));
        files.truncate(MAX_FILES);
        return files;
    }
    let found: std::sync::Mutex<Vec<FileEntry>> = std::sync::Mutex::new(Vec::new());
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(move |e| {
            e.file_name() != ".git" && !hidden.matched(e.path(), e.file_type().is_some_and(|t| t.is_dir())).is_ignore()
        })
        .build_parallel()
        .run(|| {
            let found = &found;
            Box::new(move |entry| {
                let Ok(entry) = entry else { return WalkState::Continue };
                if !entry.file_type().is_some_and(|t| t.is_file()) {
                    return WalkState::Continue;
                }
                let Ok(mut found) = found.lock() else { return WalkState::Quit };
                // (Read side by side, the first found differ each time: some to spare, then
                // the same ones kept, first by path.)
                if found.len() >= MAX_FILES * 4 {
                    return WalkState::Quit;
                }
                found.push(FileEntry::new(entry.into_path(), roots));
                WalkState::Continue
            })
        });
    let mut files = found.into_inner().unwrap_or_default();
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    files.truncate(MAX_FILES);
    files
}

/// A file query with a place after it, as compilers, tracebacks and terminals print them,
/// pasted as it is: "a.rs:283", "a.rs:283:13", "a.rs:283:13: error: …" (gcc, grep),
/// "--> a.rs:283:13" (rustc), `File "a.py", line 283` (Python), "a.cs(283,13)" (MSVC, C#),
/// "at f (a.js:283:13)" (JavaScript), "./a.rs:283". The name, and the 1-based line and
/// column (column 1 if none).
pub(super) fn split_place(query: &str) -> (String, Option<(u32, u32)>) {
    use std::sync::LazyLock;
    static PYTHON: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"^\s*File "([^"]+)", line (\d+)"#).unwrap());
    static PARENS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^(.+?)\((\d+)(?:,\s*(\d+))?\)\s*(?::.*)?$").unwrap());
    // The name: a drive's letter allowed (C:\…), no `:` after it; then :line[:column][: what follows].
    static COLONS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^((?:[A-Za-z]:[\\/])?[^:]+?):(\d+)(?::(\d+))?(?::.*)?$").unwrap());
    let number = |s: Option<regex::Match>| s.and_then(|m| m.as_str().parse::<u32>().ok()).filter(|&n| n > 0);
    let tidy = |name: &str| {
        let name = name.trim().trim_matches(['"', '\'', '`']);
        name.strip_prefix("./").unwrap_or(name).to_string()
    };
    let mut text = query.trim();
    if let Some(found) = PYTHON.captures(text) {
        return (tidy(&found[1]), number(found.get(2)).map(|line| (line, 1)));
    }
    // What comes before the file in some: rustc's arrow, a stack frame's "at f (…)".
    for lead in ["-->", "at "] {
        if let Some(rest) = text.strip_prefix(lead) {
            text = rest.trim_start();
        }
    }
    if let Some(inner) = text.rsplit_once('(').map(|(_, i)| i).and_then(|i| i.strip_suffix(')'))
        && text.contains(' ')
        && COLONS.is_match(inner)
    {
        text = inner;
    }
    for pattern in [&*COLONS, &*PARENS] {
        if let Some(found) = pattern.captures(text)
            && let Some(line) = number(found.get(2))
        {
            let name = tidy(&found[1]);
            if !name.is_empty() && !name.contains(' ') {
                return (name, Some((line, number(found.get(3)).unwrap_or(1))));
            }
        }
    }
    (query.to_string(), None)
}
