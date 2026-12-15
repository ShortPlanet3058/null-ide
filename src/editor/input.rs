//! Text input from the system: typing, IME composition, and where the caret is for it.

use super::*;

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.buffer.utf16_to_char(range_utf16.start)..self.buffer.utf16_to_char(range_utf16.end);
        actual_range.replace(self.buffer.char_to_utf16(range.start)..self.buffer.char_to_utf16(range.end));
        Some(self.buffer.slice(range))
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let range = self.selection.range();
        Some(UTF16Selection {
            range: self.buffer.char_to_utf16(range.start)..self.buffer.char_to_utf16(range.end),
            reversed: self.selection.head < self.selection.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.buffer.char_to_utf16(r.start)..self.buffer.char_to_utf16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Vim, not typing: what an accent key (`^` on a French keyboard) gave is a key.
        if self.vim_takes_text(cx) {
            self.marked = None;
            return self.vim_text(text, window, cx);
        }
        let explicit = range_utf16.is_some();
        let range = range_utf16
            .map(|r| self.buffer.utf16_to_char(r.start)..self.buffer.utf16_to_char(r.end))
            .or(self.marked.clone())
            .unwrap_or(self.selection.range());
        // With several cursors, plain typing (and finishing an accent) goes to all of them.
        if !self.extra.is_empty() && (!explicit || range == self.selection.range() || self.marked.is_some()) {
            let marked = self.marked.take();
            let text = text.to_string();
            return self.for_each_cursor(cx, |this, cx| {
                let range = match &marked {
                    Some(m) if this.on_primary_cursor() => m.clone(),
                    _ => this.selection.range(),
                };
                let mut chars = text.chars();
                if let (Some(c), None, None) = (chars.next(), chars.next(), &marked)
                    && (this.wrap_in_tag(c, cx) || this.type_smart_char(c, cx) || this.type_pair_char(c, cx))
                {
                    return;
                }
                this.edit(range, &text, EditKind::Typing, cx);
            });
        }
        // Typing what the suggestion shows keeps it.
        let kept =
            if self.marked.is_none() && range == self.selection.range() { self.type_into_ghost(text) } else { None };
        let mut chars = text.chars();
        if let (Some(c), None, None) = (chars.next(), chars.next(), &self.marked)
            && range == self.selection.range()
            && (self.wrap_in_tag(c, cx) || self.type_smart_char(c, cx) || self.type_pair_char(c, cx))
        {
            return;
        }
        self.edit(range, text, EditKind::Typing, cx);
        match text {
            ">" => self.close_tag(cx),
            "/" => self.finish_closing_tag(cx),
            "}" | ")" | "]" => self.outdent_closer(cx),
            ":" if self.language_name() == "Python" => self.outdent_python_clause(cx),
            _ if crate::word_blocks::has_words(self.language_name()) => self.outdent_word(cx),
            _ => {}
        }
        self.completion_after_typing(text, cx);
        self.signature_after_typing(text, cx);
        self.schedule_ghost(kept, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Vim, not typing: an accent being composed isn't text (it's a key once done).
        if self.vim_takes_text(cx) {
            return;
        }
        let range = range_utf16
            .map(|r| self.buffer.utf16_to_char(r.start)..self.buffer.utf16_to_char(r.end))
            .or(self.marked.clone())
            .unwrap_or(self.selection.range());
        self.record_undo(EditKind::Typing);
        let end = self.buffer.replace(range.clone(), text);
        // Other cursors after it move along with the text being composed.
        let delta = (end - range.start) as isize - range.len() as isize;
        for cursor in &mut self.extra {
            for offset in [&mut cursor.selection.anchor, &mut cursor.selection.head] {
                if *offset >= range.end {
                    *offset = (*offset as isize + delta).max(0) as usize;
                }
            }
        }
        self.marked = (!text.is_empty()).then_some(range.start..end);
        let utf16_to_chars = |u: usize| {
            let mut units = 0;
            text.chars()
                .take_while(|c| {
                    units += c.len_utf16();
                    units <= u
                })
                .count()
        };
        self.selection = match new_selected_range_utf16 {
            Some(r) => {
                Selection { anchor: range.start + utf16_to_chars(r.start), head: range.start + utf16_to_chars(r.end) }
            }
            None => Selection::caret(end),
        };
        self.text_changed(cx);
        self.touch(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.caret_bounds(self.buffer.utf16_to_char(range_utf16.start))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.buffer.char_to_utf16(self.offset_at(point)))
    }
}
