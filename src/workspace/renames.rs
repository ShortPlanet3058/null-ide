//! Files renamed, moved or trashed: the tabs and references that follow.

use super::*;

impl Workspace {
    /// Points open tabs at their new location after a file or folder was renamed.
    /// Renames a file or folder, first letting language servers update the code that names
    /// it (`mod parser;`, imports). A server that's slow to answer doesn't hold it up long.
    pub(super) fn rename_file(&mut self, from: PathBuf, to: PathBuf, cx: &mut Context<Self>) {
        const WAIT: Duration = Duration::from_secs(2);
        let request = self.lsp.read(cx).will_rename(&from, &to);
        // Markdown's links to it (and a moved Markdown file's own), which no server keeps.
        let root = self.roots.root_for(&from).to_path_buf();
        let (old, new) = (from.clone(), to.clone());
        // Open files as they are in their tabs, saved or not.
        let open: std::collections::HashMap<PathBuf, String> = self
            .tabs
            .iter()
            .filter_map(|t| {
                let editor = t.editor.read(cx);
                if !editor.is_markdown() {
                    return None;
                }
                Some((editor.path()?.to_path_buf(), editor.buffer.to_string()))
            })
            .collect();
        // Their versions now: one typed in while this waits isn't edited from the text read.
        let versions: std::collections::HashMap<PathBuf, u64> = self
            .tabs
            .iter()
            .filter_map(|t| {
                let editor = t.editor.read(cx);
                Some((editor.path()?.to_path_buf(), editor.buffer.version()))
            })
            .collect();
        let links = cx
            .background_executor()
            .spawn(async move { crate::markdown::links::edits_for_move(&root, &old, &new, &open) });
        cx.spawn(async move |this, cx| {
            let timeout = cx.background_executor().timer(WAIT);
            let mut edits = futures::select_biased! {
                edits = futures::FutureExt::fuse(request) => edits,
                _ = futures::FutureExt::fuse(timeout) => Vec::new(),
            };
            let links = links.await;
            this.update(cx, |this, cx| {
                let unchanged = |path: &Path| {
                    versions.get(path).is_none_or(|v| {
                        this.tabs
                            .iter()
                            .any(|t| t.editor.read(cx).path() == Some(path) && t.editor.read(cx).buffer.version() == *v)
                    })
                };
                edits.extend(links.map(|mut edit| {
                    if let Some(changes) = &mut edit.changes {
                        changes.retain(|uri, _| crate::lsp::path_for(uri).is_none_or(|p| unchanged(&p)));
                    }
                    edit
                }));
                // Still possible (another move, dropped together, may have taken the name since)?
                // If not, nothing that names it changes either.
                // (A new case for the same name, on a disk that ignores case, is the same file.)
                if !from.exists() || (to != from && to.exists() && !crate::fs_ops::same_file(&from, &to)) {
                    let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    return this.show_notice(
                        crate::i18n::t_with("Couldn't move it: {name} is taken there.", &[("name", &name.to_string())]),
                        cx,
                    );
                }
                // Moved first: if that fails (no room, no right, another disk), nothing that
                // names it has been changed to a place it isn't.
                let result = this.tree.update(cx, |tree, cx| tree.finish_rename(&from, &to, cx));
                if let Err(error) = result {
                    return this.show_notice(error, cx);
                }
                // Its tabs moved with it now, not once the tree's word of it arrives (after
                // this): edits to the moved file itself go to its open tab, not the disk.
                this.paths_renamed(&from, &to, cx);
                // What every server asked for, as one, at the files where they are now: the
                // files changed and those that couldn't be.
                let changed = (!edits.is_empty()).then(|| {
                    edits
                        .into_iter()
                        .map(|edit| this.apply_edit_after_move(edit, Some((from.as_path(), to.as_path())), cx))
                        .fold((0, 0, Vec::new()), |(places, files, mut failed), (p, f, mut x)| {
                            failed.append(&mut x);
                            (places + p, files + f, failed)
                        })
                });
                this.lsp.read(cx).did_rename(&from, &to);
                match changed {
                    Some((_, _, failed)) if !failed.is_empty() => this.show_notice(
                        crate::i18n::t_with(
                            "Renamed, but couldn't update {0}.",
                            &[("0", &(failed.join(", ")).to_string())],
                        ),
                        cx,
                    ),
                    Some((_, files, _)) if files > 0 => {
                        let which = if files == 1 {
                            "1 file".to_string()
                        } else {
                            crate::i18n::t_with("{files} files", &[("files", &files.to_string())])
                        };
                        this.show_notice(
                            crate::i18n::t_with(
                                "Renamed, and updated {which} that named it.",
                                &[("which", &which.to_string())],
                            ),
                            cx,
                        )
                    }
                    _ => {}
                }
            })
            .ok();
            // The next one asked for (several dropped together), from what this left.
            this.update(cx, |this, cx| {
                this.renaming = false;
                this.next_rename(cx);
            })
            .ok();
        })
        .detach();
    }

    /// A rename or move asked for: done after those before it, each working out what
    /// names it from the files as the last one left them (two at once read the same
    /// text, and the second's changes landed in the wrong places).
    pub(super) fn queue_rename(&mut self, from: PathBuf, to: PathBuf, cx: &mut Context<Self>) {
        self.renames.push_back((from, to));
        self.next_rename(cx);
    }

    fn next_rename(&mut self, cx: &mut Context<Self>) {
        if self.renaming {
            return;
        }
        if let Some((from, to)) = self.renames.pop_front() {
            self.renaming = true;
            self.rename_file(from, to, cx);
        }
    }

    /// Files moved outside Null (`mv`, `git mv`, another tool): an open file that's gone,
    /// and one with the same text that appeared with it, is the same file moved. Its tab
    /// follows, with the others from its folder when the folder moved.
    pub(super) fn follow_moves(&mut self, changed: &[PathBuf], cx: &mut Context<Self>) {
        // Only for a tab whose file is gone; among a few hundred changes at most (each one
        // looked at on disk: a checkout of thousands isn't searched through).
        if !self.tabs.iter().any(|t| t.editor.read(cx).missing) {
            return;
        }
        let changed = &changed[..changed.len().min(300)];
        let open: Vec<PathBuf> =
            self.tabs.iter().filter_map(|t| t.editor.read(cx).path().map(Path::to_path_buf)).collect();
        let moves: Vec<(PathBuf, PathBuf)> = self
            .tabs
            .iter()
            .filter_map(|t| {
                let editor = t.editor.read(cx);
                let (true, Some(path), Some(print)) = (editor.missing, editor.path(), editor.on_disk) else {
                    return None;
                };
                moved_to(path, print, changed, &open)
            })
            .collect();
        // Nothing moved: the files' selection (what's picked in them) stays as it is.
        if moves.is_empty() {
            return;
        }
        for (from, to) in moves {
            // An earlier move (its folder's) may have taken this one along already.
            if self.tabs.iter().any(|t| t.editor.read(cx).path().is_some_and(|p| p.starts_with(&from))) {
                self.paths_renamed(&from, &to, cx);
            }
        }
        let active = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        self.tree.update(cx, |tree, cx| tree.set_active(active, cx));
    }

    pub(super) fn paths_renamed(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        for tab in &self.tabs {
            let moved = tab.editor.read(cx).path().and_then(|p| moved_path(p, from, to));
            if let Some(new_path) = moved {
                let lsp = self.lsp.clone();
                tab.editor.update(cx, |editor, cx| editor.set_path(new_path, Some(lsp), cx));
            }
        }
        cx.notify();
    }

    /// Closes tabs whose file went to the Trash, unless they have unsaved edits.
    pub(super) fn path_trashed(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let gone: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                let editor = t.editor.read(cx);
                editor.path().is_some_and(|p| p.starts_with(path)) && !editor.buffer.is_dirty()
            })
            .map(|(i, _)| i)
            .collect();
        for ix in gone.into_iter().rev() {
            self.remove_tab(ix, window, cx);
        }
    }
}
