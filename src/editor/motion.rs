//! Moving the caret and selecting: by character, word, line, page and the whole file.

use super::*;

impl Editor {
    pub(super) fn move_head(&mut self, offset: usize, select: bool, cx: &mut Context<Self>) {
        self.close_completion(cx);
        let offset = offset.min(self.buffer.len_chars());
        if select {
            self.selection.head = offset;
        } else {
            self.selection = Selection::caret(offset);
        }
        self.goal_column = None;
        self.touch(cx);
    }

    /// One character to the left, where a character is what people see as one: a flag,
    /// an emoji with its skin tone, a letter with its accent.
    pub(super) fn left_of(&self, offset: usize) -> usize {
        let (line, col) = self.buffer.point(offset);
        match (line, col) {
            (0, 0) => 0,
            (_, 0) => self.buffer.offset(line - 1, usize::MAX),
            _ => {
                let text = self.buffer.line_text(line);
                let start = grapheme_columns(&text).into_iter().take_while(|&c| c < col).last().unwrap_or(col - 1);
                offset - (col - start)
            }
        }
    }

    pub(super) fn right_of(&self, offset: usize) -> usize {
        let (line, col) = self.buffer.point(offset);
        if col >= self.buffer.line_len(line) {
            if line + 1 < self.buffer.len_lines() { self.buffer.offset(line + 1, 0) } else { offset }
        } else {
            let text = self.buffer.line_text(line);
            let next = grapheme_columns(&text).into_iter().find(|&c| c > col).unwrap_or(col + 1);
            offset + (next - col)
        }
    }

    pub(super) fn word_left_of(&self, offset: usize) -> usize {
        let mut i = offset;
        while i > 0 && self.buffer.char_at(i - 1).is_some_and(|c| c.is_whitespace()) {
            i -= 1;
        }
        let Some(class) = i.checked_sub(1).and_then(|j| self.buffer.char_at(j)).map(char_class) else {
            return i;
        };
        while i > 0 && self.buffer.char_at(i - 1).map(char_class) == Some(class) {
            i -= 1;
        }
        i
    }

    pub(super) fn word_right_of(&self, offset: usize) -> usize {
        let len = self.buffer.len_chars();
        let mut i = offset;
        while i < len && self.buffer.char_at(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        let Some(class) = self.buffer.char_at(i).map(char_class) else {
            return i;
        };
        while i < len && self.buffer.char_at(i).map(char_class) == Some(class) {
            i += 1;
        }
        i
    }

    pub(super) fn word_at(&self, offset: usize) -> Range<usize> {
        let class_at = |i: usize| self.buffer.char_at(i).map(char_class);
        // Clicking just after a word (on its right edge) selects that word.
        let offset =
            if class_at(offset) != Some(CharClass::Word) && offset > 0 && class_at(offset - 1) == Some(CharClass::Word)
            {
                offset - 1
            } else {
                offset
            };
        let class = class_at(offset);
        let mut start = offset;
        let mut end = offset;
        while start > 0 && class_at(start - 1) == class {
            start -= 1;
        }
        while end < self.buffer.len_chars() && class_at(end) == class {
            end += 1;
        }
        start..end
    }

    fn line_start_smart(&self, offset: usize) -> usize {
        let (line, col) = self.buffer.point(offset);
        let indent = indent_len(&self.buffer.line_text(line));
        self.buffer.offset(line, if col == indent { 0 } else { indent })
    }

    /// Up and down move by rows on screen, so a wrapped line takes several presses.
    /// The goal column is a screen column, kept while moving through shorter rows.
    pub(super) fn move_vertically(&mut self, lines: isize, select: bool, cx: &mut Context<Self>) {
        self.close_completion(cx);
        if !select && !self.selection.is_empty() && lines.abs() == 1 {
            let edge = if lines < 0 { self.selection.range().start } else { self.selection.range().end };
            self.selection = Selection::caret(edge);
        }
        self.wrap.update(&self.buffer, self.wrap.width(), &self.block_specs());
        let (line, col) = self.buffer.point(self.selection.head);
        let (row, display_col) = self.wrap.to_display(line, col, &self.buffer);
        let goal = self.goal_column.unwrap_or(display_col);
        let last = self.wrap.rows() - 1;
        let mut target = row as isize + lines;
        // Step over rows that aren't text (the AI's field, a note...).
        let step = lines.signum();
        while target >= 0 && (target as usize) <= last && self.wrap.block_at(target as usize).is_some() {
            target += step;
        }
        let offset = if target < 0 {
            0
        } else if target as usize > last {
            self.buffer.len_chars()
        } else {
            self.wrap.to_offset(target as usize, goal, &self.buffer)
        };
        if select {
            self.selection.head = offset;
        } else {
            self.selection = Selection::caret(offset);
        }
        self.goal_column = Some(goal);
        self.touch(cx);
    }

    pub(super) fn page_lines(&self) -> isize {
        self.layout
            .as_ref()
            .map(|l| (l.text_bounds.size.height / l.line_height).floor() as isize - 2)
            .unwrap_or(30)
            .max(1)
    }

    pub(super) fn move_left(&mut self, _: &MoveLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            let target = if this.selection.is_empty() {
                this.left_of(this.selection.head)
            } else {
                this.selection.range().start
            };
            this.move_head(target, false, cx);
        });
    }

    pub(super) fn move_right(&mut self, _: &MoveRight, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            let target =
                if this.selection.is_empty() { this.right_of(this.selection.head) } else { this.selection.range().end };
            this.move_head(target, false, cx);
        });
    }

    pub(super) fn move_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_vertically(-1, false, cx);
        });
    }

    pub(super) fn move_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_vertically(1, false, cx);
        });
    }

    pub(super) fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.left_of(this.selection.head), true, cx);
        });
    }

    pub(super) fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.right_of(this.selection.head), true, cx);
        });
    }

    pub(super) fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_vertically(-1, true, cx);
        });
    }

    pub(super) fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_vertically(1, true, cx);
        });
    }

    pub(super) fn move_word_left(&mut self, _: &MoveWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.word_left_of(this.selection.head), false, cx);
        });
    }

    pub(super) fn move_word_right(&mut self, _: &MoveWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.word_right_of(this.selection.head), false, cx);
        });
    }

    pub(super) fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.word_left_of(this.selection.head), true, cx);
        });
    }

    pub(super) fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.word_right_of(this.selection.head), true, cx);
        });
    }

    pub(super) fn move_line_start(&mut self, _: &MoveLineStart, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.line_start_smart(this.selection.head), false, cx);
        });
    }

    pub(super) fn move_line_end(&mut self, _: &MoveLineEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            let (line, _) = this.caret_point();
            this.move_head(this.buffer.offset(line, usize::MAX), false, cx);
        });
    }

    pub(super) fn select_line_start(&mut self, _: &SelectLineStart, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.line_start_smart(this.selection.head), true, cx);
        });
    }

    pub(super) fn select_line_end(&mut self, _: &SelectLineEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            let (line, _) = this.caret_point();
            this.move_head(this.buffer.offset(line, usize::MAX), true, cx);
        });
    }

    pub(super) fn move_doc_start(&mut self, _: &MoveDocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(0, false, cx);
        });
    }

    pub(super) fn move_doc_end(&mut self, _: &MoveDocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.buffer.len_chars(), false, cx);
        });
    }

    pub(super) fn select_doc_start(&mut self, _: &SelectDocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(0, true, cx);
        });
    }

    pub(super) fn select_doc_end(&mut self, _: &SelectDocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.for_each_cursor(cx, |this, cx| {
            this.move_head(this.buffer.len_chars(), true, cx);
        });
    }

    /// Page Up and Down move the view by a page too, with the caret, not just the caret.
    pub(super) fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_lines();
        self.scroll.target_y = (self.scroll.target_y - page as f32 * f32::from(self.line_height())).max(0.);
        self.for_each_cursor(cx, |this, cx| {
            this.move_vertically(-page, false, cx);
        });
    }

    pub(super) fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_lines();
        self.scroll.target_y += page as f32 * f32::from(self.line_height());
        self.for_each_cursor(cx, |this, cx| {
            this.move_vertically(page, false, cx);
        });
    }

    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.single_cursor();
        self.selection = Selection { anchor: 0, head: self.buffer.len_chars() };
        self.last_activity = Instant::now();
        cx.notify();
    }

    // ---------- editing ----------
}
