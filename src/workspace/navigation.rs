//! Back and forward through the places visited.

use super::*;

/// Back and forward: the places left, those gone back from, and the last edit.
pub(super) struct Places {
    /// Places to go back and forward to, most recent last.
    pub(super) back: Vec<Place>,
    pub(super) forward: Vec<Place>,
    /// Going back or forward: the moves it makes aren't places to remember.
    pub(super) navigating: bool,
    /// Where the last edit was made, in any file: Go to Last Edit goes back there.
    pub(super) last_edit: Option<Place>,
}

impl Workspace {
    /// Places a server named, as rows to pick from: each with its line's code, in order.
    pub(super) fn location_rows(&self, found: Vec<lsp_types::Location>, cx: &App) -> Vec<crate::palette::Location> {
        let mut rows: Vec<crate::palette::Location> = found
            .into_iter()
            .filter_map(|l| {
                let path = crate::lsp::path_for(&l.uri)?;
                let text = self.line_text(&path, l.range.start.line as usize, cx);
                Some(crate::palette::Location {
                    path,
                    position: l.range.start,
                    text: text.trim().to_string(),
                    kind: crate::palette::LocationKind::Reference,
                })
            })
            .collect();
        rows.sort_by(|a, b| {
            (&a.path, a.position.line, a.position.character).cmp(&(&b.path, b.position.line, b.position.character))
        });
        rows
    }

    /// The caret in the current file, as a place to come back to.
    pub(super) fn here(&self, cx: &App) -> Option<Place> {
        let editor = self.active_editor()?.read(cx);
        Some(Place { path: editor.path()?.to_path_buf(), point: editor.caret_point() })
    }

    /// Remembers a place being left, for Back. A new place ends any way Forward.
    pub(super) fn remember_place(&mut self, place: Option<Place>) {
        let Some(place) = place.filter(|_| !self.places.navigating) else { return };
        // Another spot on the same line is the same place.
        if self.places.back.last().is_some_and(|p| p.path == place.path && p.point.0 == place.point.0) {
            self.places.back.pop();
        }
        self.places.back.push(place);
        if self.places.back.len() > MAX_PLACES {
            self.places.back.remove(0);
        }
        self.places.forward.clear();
    }

    /// Opens `path` with `range` selected, remembering where the caret was.
    pub(crate) fn go_to(
        &mut self,
        path: PathBuf,
        range: lsp_types::Range,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = self.here(cx);
        if here.as_ref().is_some_and(|h| h.path == path) {
            self.remember_place(here);
        }
        self.open_file(path, window, cx);
        if let Some(editor) = self.active_editor() {
            editor.update(cx, |editor, cx| editor.select_lsp_range(range, cx));
        }
    }

    pub(super) fn go_back(&mut self, _: &GoBack, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(true, window, cx);
    }

    pub(super) fn go_forward(&mut self, _: &GoForward, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(false, window, cx);
    }

    /// ⇧⌘⌫: back to where the last edit was made, in whichever file (Back returns).
    pub(super) fn go_to_last_edit(&mut self, _: &GoToLastEdit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.places.last_edit.clone().filter(|p| p.path.is_file()) else {
            return self.show_notice("Nothing edited yet.".into(), cx);
        };
        let here = self.here(cx);
        self.remember_place(here);
        self.places.navigating = true;
        self.open_file(place.path, window, cx);
        if let Some(editor) = self.active_editor() {
            editor.update(cx, |editor, cx| editor.set_caret_point(place.point, cx));
        }
        self.places.navigating = false;
    }

    /// Back (or Forward) to the last place, skipping ones that are here already or whose
    /// file is gone.
    pub(super) fn navigate(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.here(cx);
        loop {
            let next = if back { self.places.back.pop() } else { self.places.forward.pop() };
            let Some(place) = next else { return };
            let same = here.as_ref().is_some_and(|h| h.path == place.path && h.point.0 == place.point.0);
            if same || !place.path.is_file() {
                continue;
            }
            if let Some(here) = here {
                if back { self.places.forward.push(here) } else { self.places.back.push(here) }
            }
            self.places.navigating = true;
            self.open_file(place.path, window, cx);
            if let Some(editor) = self.active_editor() {
                editor.update(cx, |editor, cx| editor.set_caret_point(place.point, cx));
            }
            self.places.navigating = false;
            return;
        }
    }
}
