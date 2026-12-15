//! Find and replace in the file.

use super::*;

/// Find and replace: its bar, the last thing looked for, where it's looked in, and the search running.
pub(super) struct Finding {
    pub(super) bar: Option<Entity<FindBar>>,
    /// Reused by Find Next when the find bar is closed, and to prefill it.
    pub(super) last_query: SearchQuery,
    /// Find looks only here (bytes, as of a revision of the text): the lines selected when
    /// the find bar opened. It follows edits, Replace All's own included.
    pub(super) scope: Option<(Range<usize>, u64)>,
    /// Where the scope was at each version of the text, so an undo (which brings an
    /// earlier version back whole) brings its scope back too.
    pub(super) scope_at: Vec<(u64, Range<usize>)>,
    /// A search to run again once typing pauses, in a big file (see `search_after_edit`).
    pub(super) task: Option<Task<()>>,
}

impl Editor {
    /// ⌘E: the selection (or the word at the caret) becomes what's searched for, its matches
    /// shown and ⌘G ⌘⇧G going through them, the find bar open or not.
    pub(super) fn use_selection_for_find(
        &mut self,
        _: &UseSelectionForFind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = if self.selection.is_empty() { self.word_at(self.selection.head) } else { self.selection.range() };
        let text = self.buffer.slice(range.clone());
        if text.is_empty() || text.contains('\n') {
            return;
        }
        crate::find_bar::remember_search(&text, cx);
        if let Some(bar) = self.finding.bar.clone() {
            return bar.update(cx, |bar, cx| bar.show(Some(text), false, window, cx));
        }
        // The word itself is the match it's on, so ⌘G goes on to the next.
        self.selection = Selection { anchor: range.start, head: range.end };
        let query = SearchQuery { text, regex: false, ..self.finding.last_query.clone() };
        self.set_search(query, cx);
    }

    pub fn set_search(&mut self, query: SearchQuery, cx: &mut Context<Self>) {
        if !query.text.is_empty() {
            self.finding.last_query = query.clone();
        }
        let regex = query.build().ok();
        self.search = Some(SearchState { query, regex, matches: Vec::new(), current: None });
        self.refresh_search();
        self.select_current_match(cx);
        cx.notify();
    }

    /// Where find looks, brought up to the current text: None for the whole file.
    fn find_scope_bytes(&mut self) -> Option<Range<usize>> {
        let (range, revision) = self.finding.scope.clone()?;
        let revision_now = self.buffer.revision();
        let version = self.buffer.version();
        if revision != revision_now {
            let moved = match self.buffer.edits_since(revision) {
                Some(mut edits) => edits.try_fold(range, intel::map_range),
                // After an undo: where it was at that version; not known, the whole file.
                None => self.finding.scope_at.iter().rev().find(|(v, _)| *v == version).map(|(_, r)| r.clone()),
            };
            self.finding.scope = moved.clone().map(|r| (r, revision_now));
            if let Some(range) = &moved {
                self.remember_find_scope(version, range.clone());
            }
            return moved;
        }
        Some(range)
    }

    fn remember_find_scope(&mut self, version: u64, range: Range<usize>) {
        if self.finding.scope_at.last().is_some_and(|(v, _)| *v == version) {
            self.finding.scope_at.pop();
        }
        self.finding.scope_at.push((version, range));
        if self.finding.scope_at.len() > 64 {
            self.finding.scope_at.remove(0);
        }
    }

    /// Whether find looks only in the lines selected when it opened.
    pub fn find_in_selection(&self) -> bool {
        self.finding.scope.is_some()
    }

    /// Find looks in the whole file again.
    pub fn find_in_whole_file(&mut self, cx: &mut Context<Self>) {
        self.finding.scope = None;
        self.refresh_search();
        cx.notify();
    }

    /// The search's matches after an edit: found again at once in a file of ordinary
    /// size; in a big one (each search is the whole file), once typing pauses.
    pub(super) fn search_after_edit(&mut self, cx: &mut Context<Self>) {
        const BIG: usize = 1 << 20;
        if self.search.is_none() {
            return;
        }
        if self.buffer.rope().len_bytes() < BIG {
            return self.refresh_search();
        }
        self.finding.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            this.update(cx, |this, cx| {
                this.finding.task = None;
                this.refresh_search();
                cx.notify();
            })
            .ok();
        }));
    }

    /// The matches as the text is now, before going to one or replacing it: a search still
    /// waiting for typing to pause (a big file) runs first, so no match from before an
    /// edit is taken for one now.
    pub(super) fn search_now(&mut self) {
        if self.finding.task.take().is_some() {
            self.refresh_search();
        }
    }

    pub(super) fn refresh_search(&mut self) {
        let scope = self.find_scope_bytes();
        let Some(search) = &mut self.search else { return };
        let Some(regex) = &search.regex else {
            search.matches.clear();
            search.current = None;
            return;
        };
        let text = self.buffer.to_string();
        let rope = self.buffer.rope();
        search.matches = search
            .query
            .find_within(regex, &text, scope.clone())
            .into_iter()
            .map(|r| rope.byte_to_char(r.start)..rope.byte_to_char(r.end))
            .collect();
        let from = match &scope {
            Some(s) => rope.byte_to_char(s.start),
            None => self.selection.range().start,
        };
        search.current =
            search.matches.iter().position(|m| m.start >= from).or((!search.matches.is_empty()).then_some(0));
    }

    fn select_current_match(&mut self, cx: &mut Context<Self>) {
        let Some(range) = self.search.as_ref().and_then(|s| s.matches.get(s.current?)).cloned() else { return };
        self.single_cursor();
        self.selection = Selection { anchor: range.start, head: range.end };
        self.goal_column = None;
        self.touch(cx);
    }

    /// What ⌘G and ⌘F start from: the latest search in any file (as the Mac shares one
    /// between apps), else this file's own.
    fn known_query(&self, cx: &App) -> SearchQuery {
        match crate::find_bar::latest_search(cx) {
            // Searched here: with this file's choices (case, word, regex).
            Some(text) if text == self.finding.last_query.text => self.finding.last_query.clone(),
            // From another file: as plain text (its choices there aren't known here).
            Some(text) => SearchQuery { text, ..SearchQuery::default() },
            None => self.finding.last_query.clone(),
        }
    }

    pub(super) fn step_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.search_now();
        if self.search.is_none() {
            let query = self.known_query(cx);
            if query.text.is_empty() {
                return;
            }
            let before = self.selection.range();
            self.set_search(query, cx);
            // Already on that match (the find bar was just closed on it): on to the next.
            if self.selection.range() != before {
                return;
            }
        }
        let selection = self.selection.range();
        let Some(search) = &mut self.search else { return };
        if search.matches.is_empty() {
            return;
        }
        let last = search.matches.len() - 1;
        let next = if forward {
            search.matches.iter().position(|m| m.start >= selection.end && *m != selection)
        } else {
            search.matches.iter().rposition(|m| m.end <= selection.start && *m != selection)
        };
        // Past the last (or the first): round to the other end, and a word says so.
        let wrapped = next.is_none() && last > 0;
        search.current = Some(next.unwrap_or(if forward { 0 } else { last }));
        self.select_current_match(cx);
        if wrapped {
            let note = if forward { "Back at the top" } else { "Back at the bottom" };
            self.show_notice(self.selection.head, note.into(), cx);
        }
    }

    pub fn select_next_match(&mut self, cx: &mut Context<Self>) {
        self.step_match(true, cx);
    }

    pub fn select_previous_match(&mut self, cx: &mut Context<Self>) {
        self.step_match(false, cx);
    }

    /// Replaces the selected match (if the selection is one), then moves to the next.
    pub fn replace_next_match(&mut self, replacement: &str, cx: &mut Context<Self>) {
        self.search_now();
        let selection = self.selection.range();
        let Some(search) = &self.search else { return };
        if let (Some(regex), true) = (&search.regex, search.matches.contains(&selection)) {
            let text = self.buffer.to_string();
            let rope = self.buffer.rope();
            let bytes = rope.char_to_byte(selection.start)..rope.char_to_byte(selection.end);
            let new_text = search.query.replacement_for(regex, &text, bytes, replacement);
            self.edit(selection, &new_text, EditKind::Other, cx);
        }
        self.step_match(true, cx);
    }

    /// Replaces every match as a single undo step.
    pub fn replace_all_matches(&mut self, replacement: &str, cx: &mut Context<Self>) {
        let scope = self.find_scope_bytes();
        let Some(search) = &self.search else { return };
        let Some(regex) = &search.regex else { return };
        if search.matches.is_empty() {
            return;
        }
        let text = self.buffer.to_string();
        let rope = self.buffer.rope();
        // Every match, not just the ones highlighted (which stop at 10,000).
        let edits: Vec<(Range<usize>, String)> = search
            .query
            .find_every(regex, &text)
            .into_iter()
            .filter(|r| scope.as_ref().is_none_or(|s| s.start <= r.start && r.end <= s.end))
            .map(|bytes| {
                let chars = rope.byte_to_char(bytes.start)..rope.byte_to_char(bytes.end);
                (chars, search.query.replacement_for(regex, &text, bytes, replacement))
            })
            .collect();
        if edits.is_empty() {
            return;
        }
        self.record_undo(EditKind::Other);
        for (range, new_text) in edits.iter().rev() {
            self.buffer.replace(range.clone(), new_text);
        }
        self.single_cursor();
        self.selection = Selection::caret(edits[0].0.start);
        self.marked = None;
        self.text_changed(cx);
        cx.emit(EditorEvent::Edited);
        self.touch(cx);
    }

    pub(super) fn deploy_find_bar(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.buffer.slice(self.selection.range());
        let prefill = (!selected.is_empty() && !selected.contains('\n')).then_some(selected.clone());
        // Lines selected: find looks only there (a word or none: the whole file).
        self.finding.scope = selected.contains('\n').then(|| {
            let range = self.selection.range();
            let rope = self.buffer.rope();
            (rope.char_to_byte(range.start)..rope.char_to_byte(range.end), self.buffer.revision())
        });
        self.finding.scope_at.clear();
        if let Some((range, _)) = self.finding.scope.clone() {
            self.remember_find_scope(self.buffer.version(), range);
        }
        if let Some(bar) = self.finding.bar.clone() {
            bar.update(cx, |bar, cx| bar.show(prefill, replace, window, cx));
            self.refresh_search();
            cx.notify();
            return;
        }
        let known = self.known_query(cx);
        let query = SearchQuery { text: prefill.unwrap_or_else(|| known.text.clone()), ..known };
        let editor = cx.entity().downgrade();
        let bar = cx.new(|cx| FindBar::new(editor, &query, replace, cx));
        bar.update(cx, |bar, cx| bar.show(None, replace, window, cx));
        self.finding.bar = Some(bar);
        self.set_search(query, cx);
    }

    /// Selects a match found by project search and highlights the query's other matches.
    pub fn reveal_match(&mut self, line: usize, columns: Range<usize>, query: SearchQuery, cx: &mut Context<Self>) {
        self.reveal_range((line, columns.start), (line, columns.end), query, cx);
    }

    /// Selects from `start` to `end` (line, char column each), as a match found elsewhere.
    pub fn reveal_range(
        &mut self,
        (line, column): (usize, usize),
        (end_line, end_column): (usize, usize),
        query: SearchQuery,
        cx: &mut Context<Self>,
    ) {
        self.show_text_for_place();
        let start = self.buffer.offset(line, column);
        let end = self.buffer.offset(end_line, end_column);
        self.single_cursor();
        self.selection = Selection { anchor: start, head: end };
        self.set_search(query, cx);
    }

    pub fn selected_text(&self) -> String {
        self.buffer.slice(self.selection.range())
    }

    /// Closes the find bar, keeps the current match selected, and returns to the text.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding.bar = None;
        self.search = None;
        self.finding.scope = None;
        window.focus(&self.focus_handle);
        cx.notify();
    }

    pub(super) fn deploy_find(&mut self, _: &DeployFind, window: &mut Window, cx: &mut Context<Self>) {
        self.deploy_find_bar(false, window, cx);
    }

    pub(super) fn deploy_replace(&mut self, _: &DeployReplace, window: &mut Window, cx: &mut Context<Self>) {
        self.deploy_find_bar(true, window, cx);
    }

    pub(super) fn find_next(&mut self, _: &FindNext, _: &mut Window, cx: &mut Context<Self>) {
        self.select_next_match(cx);
    }

    pub(super) fn find_previous(&mut self, _: &FindPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.select_previous_match(cx);
    }

    /// The find bar's search, while it's open.
    #[cfg(test)]
    pub fn find_query(&self, cx: &App) -> Option<crate::search::SearchQuery> {
        self.finding.bar.as_ref().map(|bar| bar.read(cx).query(cx))
    }
}
