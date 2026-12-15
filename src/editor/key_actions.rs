//! Actions bound to keys, each a thin step to what does the work.

use super::*;

impl Editor {
    pub(super) fn on_key_down(&mut self, _: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.mouse.alt_held && !self.hovering.suppressed {
            self.hovering.suppressed = true;
            self.close_hover(cx);
        }
    }

    /// Shows what's known about the code at the caret: its problems, then its type and docs.
    pub fn show_info_now(&mut self, cx: &mut Context<Self>) {
        self.show_info_at_caret(cx);
    }

    pub(super) fn show_info(&mut self, _: &ShowInfo, _: &mut Window, cx: &mut Context<Self>) {
        self.show_info_at_caret(cx);
    }

    pub(super) fn show_completions(&mut self, _: &ShowCompletions, _: &mut Window, cx: &mut Context<Self>) {
        self.show_completions_now(cx);
    }

    // The suggestion list's keys also drive ⌘.'s list of fixes while it's open.

    pub(super) fn completion_next(&mut self, _: &CompletionNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.fix_menu.is_some() {
            return self.move_fix(1, cx);
        }
        self.move_completion(1, cx);
    }

    pub(super) fn completion_previous(&mut self, _: &CompletionPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if self.fix_menu.is_some() {
            return self.move_fix(-1, cx);
        }
        self.move_completion(-1, cx);
    }

    pub(super) fn confirm_completion(&mut self, _: &ConfirmCompletion, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = &self.fix_menu {
            return self.accept_fix(menu.selected, window, cx);
        }
        // The word is already written as suggested (`end`): ↩ and ⇥ do what they'd do.
        if self.completion_adds_nothing() {
            self.close_completion(cx);
            return cx.propagate();
        }
        let selected = self.completion.as_ref().map_or(0, |m| m.selected);
        self.accept_completion(selected, cx);
    }

    /// Runs a line command on each cursor's lines, once per line.
    pub(super) fn on_each_cursors_lines(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnMut(&mut Self, &mut Context<Self>),
    ) {
        self.merge_cursors_on_shared_lines();
        self.for_each_cursor(cx, f);
    }

    pub(super) fn toggle_comment_action(&mut self, _: &ToggleComment, _: &mut Window, cx: &mut Context<Self>) {
        self.on_each_cursors_lines(cx, |this, cx| this.toggle_comment(cx));
    }

    pub(super) fn toggle_block_comment_action(
        &mut self,
        _: &ToggleBlockComment,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.single_cursor();
        self.toggle_block_comment(cx);
    }

    pub(super) fn indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        self.on_each_cursors_lines(cx, |this, cx| this.indent_lines(cx));
    }

    pub(super) fn outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        // In a Markdown table, Shift+Tab goes to the cell before.
        if !self.multi_cursor() && self.table_step(false, cx) {
            return;
        }
        self.on_each_cursors_lines(cx, |this, cx| this.outdent_lines(cx));
    }

    /// ⇥ or ⇧⇥ with the caret in a Markdown table: the table lined up and the caret in the
    /// next (or previous) cell, as one undo step. False out of a table.
    pub(super) fn table_step(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        if !self.is_markdown() || !self.selection.is_empty() || self.multi_cursor() {
            return false;
        }
        let (line, column) = self.buffer.point(self.selection.head);
        // The table is around the caret: a window of lines is enough.
        let first = line.saturating_sub(500);
        let last = (line + 500).min(self.buffer.len_lines());
        let texts: Vec<String> = (first..last).map(|l| self.buffer.line_text(l)).collect();
        let lines: Vec<&str> = texts.iter().map(String::as_str).collect();
        let Some(step) = crate::markdown::view::table_step(&lines, line - first, column, forward) else { return false };
        let (start, end) = (first + step.lines.start, first + step.lines.end - 1);
        let range = self.buffer.line_to_char(start)..self.buffer.line_to_char(end) + self.buffer.line_len(end);
        self.edit(range, &step.new.join(self.style.line_ending.text()), EditKind::Other, cx);
        let (row, col) = step.caret;
        self.selection = Selection::caret(self.buffer.offset(start + row, col));
        self.touch(cx);
        true
    }

    // Moving lines works on the main cursor only: with several, the blocks would trip over each other.
    pub(super) fn move_line_up(&mut self, _: &MoveLineUp, _: &mut Window, cx: &mut Context<Self>) {
        self.single_cursor();
        self.move_lines(false, cx);
    }

    pub(super) fn move_line_down(&mut self, _: &MoveLineDown, _: &mut Window, cx: &mut Context<Self>) {
        self.single_cursor();
        self.move_lines(true, cx);
    }

    pub(super) fn duplicate_line_up(&mut self, _: &DuplicateLineUp, _: &mut Window, cx: &mut Context<Self>) {
        self.on_each_cursors_lines(cx, |this, cx| this.duplicate_lines(false, cx));
    }

    pub(super) fn duplicate_line_down(&mut self, _: &DuplicateLineDown, _: &mut Window, cx: &mut Context<Self>) {
        self.on_each_cursors_lines(cx, |this, cx| this.duplicate_lines(true, cx));
    }

    pub(super) fn delete_line(&mut self, _: &DeleteLine, _: &mut Window, cx: &mut Context<Self>) {
        self.on_each_cursors_lines(cx, |this, cx| this.delete_lines(cx));
    }

    pub(super) fn select_line_action(&mut self, _: &SelectLine, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| this.select_line(cx));
    }

    pub(super) fn add_next_occurrence_action(&mut self, _: &AddNextOccurrence, _: &mut Window, cx: &mut Context<Self>) {
        self.remember_cursors();
        self.add_next_occurrence(cx);
    }

    pub(super) fn skip_occurrence_action(&mut self, _: &SkipOccurrence, _: &mut Window, cx: &mut Context<Self>) {
        self.remember_cursors();
        self.skip_occurrence(cx);
    }

    pub(super) fn add_cursors_to_line_ends(
        &mut self,
        _: &AddCursorsToLineEnds,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remember_cursors();
        self.cursors_at_line_ends(cx);
    }

    pub(super) fn undo_cursor(&mut self, _: &UndoCursor, _: &mut Window, cx: &mut Context<Self>) {
        self.restore_cursors(cx);
    }

    pub(super) fn select_all_occurrences_action(
        &mut self,
        _: &SelectAllOccurrences,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_all_occurrences(cx);
    }

    pub(super) fn add_cursor_above(&mut self, _: &AddCursorAbove, _: &mut Window, cx: &mut Context<Self>) {
        self.remember_cursors();
        self.add_cursor_vertically(false, cx);
    }

    pub(super) fn add_cursor_below(&mut self, _: &AddCursorBelow, _: &mut Window, cx: &mut Context<Self>) {
        self.remember_cursors();
        self.add_cursor_vertically(true, cx);
    }

    pub(super) fn inline_assist(&mut self, _: &InlineAssist, window: &mut Window, cx: &mut Context<Self>) {
        self.open_inline_assist(false, window, cx);
    }

    /// Where the caret is and the first line shown, for the session.
    pub fn view_state(&self) -> (usize, usize, usize) {
        let (line, column) = self.caret_point();
        let top_row = (self.scroll.y / f32::from(self.line_height())).round().max(0.) as usize;
        (line, column, self.wrap.line_of_row(top_row))
    }

    /// Puts the caret and the view back as they were, without scrolling there visibly.
    pub fn restore_view(&mut self, line: usize, column: usize, top_line: usize, cx: &mut Context<Self>) {
        if let Some(opening) = &mut self.opening {
            opening.view = Some((line, column, Some(top_line)));
            return;
        }
        self.single_cursor();
        self.selection = Selection::caret(self.buffer.offset(line, column));
        self.goal_column = None;
        // Before its first frame, the editor's rows aren't laid out yet.
        self.wrap.update(&self.buffer, self.wrap.width(), &self.block_specs());
        let top = self.wrap.first_row(top_line.min(self.buffer.len_lines().saturating_sub(1))) as f32;
        self.scroll.y = top * f32::from(self.line_height());
        self.scroll.target_y = self.scroll.y;
        self.caret.placed = false;
        cx.notify();
    }

    /// Opens the ⌘I field to ask about the code at the caret.
    pub fn ask_inline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_inline_assist(true, window, cx);
    }

    pub(super) fn cancel_completion(&mut self, _: &CancelCompletion, _: &mut Window, cx: &mut Context<Self>) {
        self.close_completion(cx);
        self.close_fixes(cx);
    }

    /// F12 (⌘-click's key): a link at the caret is followed (Markdown's, a URL in a
    /// comment), else the definition of the name there.
    pub(super) fn go_to_definition(&mut self, _: &GoToDefinition, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.selection.head;
        match self.link_under(at) {
            Some((_, target)) => self.follow_link(target, cx),
            None => self.go_to_definition_at(at, cx),
        }
    }

    pub(super) fn peek_definition(&mut self, _: &PeekDefinition, _: &mut Window, cx: &mut Context<Self>) {
        self.peek_definition_at(self.selection.head, cx);
    }

    pub(super) fn expand_macro(&mut self, _: &ExpandMacro, _: &mut Window, cx: &mut Context<Self>) {
        self.expand_macro_at(self.selection.head, cx);
    }

    pub(super) fn open_documentation(&mut self, _: &OpenDocumentation, _: &mut Window, cx: &mut Context<Self>) {
        self.open_docs_at(self.selection.head, cx);
    }

    pub(super) fn go_to_parent_module(&mut self, _: &GoToParentModule, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_target(crate::lsp::store::Target::ParentModule, cx);
    }

    pub(super) fn open_cargo_toml(&mut self, _: &OpenCargoToml, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_target(crate::lsp::store::Target::CargoToml, cx);
    }

    pub(super) fn go_to_type_definition(&mut self, _: &GoToTypeDefinition, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_target(crate::lsp::store::Target::TypeDefinition, cx);
    }

    pub(super) fn go_to_implementation(&mut self, _: &GoToImplementation, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_target(crate::lsp::store::Target::Implementation, cx);
    }

    /// The file's changes since the last commit, to keep (⇥) or take back (Esc), from the
    /// caret's line: what a click on a change's mark does.
    pub(super) fn review_changes_here(&mut self, _: &ReviewChangesHere, _: &mut Window, cx: &mut Context<Self>) {
        if self.git_marks.base.is_none() {
            let at = self.selection.head;
            return self.show_notice(at, "No changes since the last commit here.".into(), cx);
        }
        let line = self.buffer.point(self.selection.head).0;
        self.review_change_at(line, cx);
    }

    /// The text's menu at the caret (Shift+F10), its first item ready for Return.
    pub(super) fn show_text_menu_at_caret(&mut self, _: &ShowTextMenu, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.selection.head;
        let Some(caret) = self.caret_bounds(at) else { return };
        cx.emit(EditorEvent::TextMenu(caret.bottom_left(), at));
    }

    /// Screen bounds of the caret position at `offset`, if it was drawn last frame.
    pub(crate) fn caret_bounds(&self, offset: usize) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let (line, col) = self.buffer.point(offset);
        let (row, x) = crate::element::position(
            &layout.rows,
            layout.first_row,
            &self.wrap,
            &self.buffer,
            layout.char_width,
            line,
            col,
        );
        Some(Bounds::new(
            point(layout.text_origin.x + x, layout.text_origin.y + layout.line_height * row as f32),
            size(px(2.), layout.line_height),
        ))
    }
}
