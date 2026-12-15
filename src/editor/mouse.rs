//! The mouse: clicks, drags (selecting, moving text), the gutter, the scrollbar and scrolling.

use super::*;

/// The mouse: a drag under way (text, or the scrollbar) and the keys held while it moves.
pub(super) struct MouseState {
    pub(super) dragging: Option<DragUnit>,
    /// While dragging the scrollbar: where on the thumb it was grabbed.
    pub(super) scrollbar_drag: Option<Pixels>,
    pub(super) alt_held: bool,
    /// Cmd on macOS, Ctrl elsewhere: held to make words clickable for go to definition.
    pub(super) secondary_held: bool,
}

impl Editor {
    /// One caret, at `offset`, as a click puts it: the text doesn't scroll to it.
    pub fn caret_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.single_cursor();
        self.selection = Selection::caret(offset.min(self.buffer.len_chars()));
        self.goal_column = None;
        self.touch(cx);
        self.reveal_only = true;
    }

    pub(super) fn offset_at(&self, position: Point<Pixels>) -> usize {
        let Some(layout) = &self.layout else { return self.selection.head };
        let y = (position.y - layout.text_origin.y) / layout.line_height;
        if y < 0. {
            return 0;
        }
        let row = y.floor() as usize;
        if row >= self.wrap.rows() {
            return self.buffer.len_chars();
        }
        let x = position.x - layout.text_origin.x;
        match row.checked_sub(layout.first_row).and_then(|i| layout.rows.get(i)) {
            Some(r) => {
                let byte = r.text_byte(crate::ui::index_at_x(&r.shaped, x - r.x));
                // The row can show more than its text (a ghost completion): clicks past it land at its end.
                let chars = r.text.get(..byte).map_or(r.text.chars().count(), |t| t.chars().count());
                let col = r.row.cols.start + chars;
                // Past the end of a wrapped row, stay on it rather than jump to the next.
                let col =
                    if r.row.last { col } else { col.min(r.row.cols.end.saturating_sub(1)).max(r.row.cols.start) };
                self.buffer.offset(r.row.line, col)
            }
            None => self.wrap.to_offset(row, (x / layout.char_width).round().max(0.) as usize, &self.buffer),
        }
    }

    /// The column under a window position on its line, counting past the line's end as
    /// if it went on in spaces (a box selection can reach beyond short lines).
    fn column_at_x(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let offset = self.offset_at(position);
        let (line, col) = self.buffer.point(offset);
        let len = self.buffer.line_len(line);
        if col < len {
            return Some(col);
        }
        // Past the end: the line's width on screen, then whole columns beyond it.
        let text = self.buffer.line_text(line);
        let width = text.chars().fold(0, |c, ch| c + crate::wrap::char_columns(ch, c));
        let x = f32::from(position.x - layout.text_origin.x) / f32::from(layout.char_width);
        let screen_col = x.round().max(0.) as usize;
        Some(len + screen_col.saturating_sub(width))
    }

    fn line_range(&self, offset: usize) -> Range<usize> {
        let (line, _) = self.buffer.point(offset);
        let end = if line + 1 < self.buffer.len_lines() {
            self.buffer.line_to_char(line + 1)
        } else {
            self.buffer.len_chars()
        };
        self.buffer.line_to_char(line)..end
    }

    pub(super) fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle);
        self.vim_clicked();
        self.close_hover(cx);
        self.close_completion(cx);
        // A lens's words at the end of the line: what they say, done.
        // (A plain click: not a double one, nor one held with ⌘ or ⇧ to select.)
        let plain = event.click_count == 1 && !event.modifiers.modified();
        if event.button == MouseButton::Left && plain && self.click_lens(event.position, window, cx) {
            return;
        }
        if self.scrollbar_mouse_down(event.position, cx) {
            return;
        }
        if let Some(line) = self.change_mark_at(event.position) {
            return self.review_change_at(line, cx);
        }
        if let Some(line) = self.breakpoint_click(event.position) {
            return self.toggle_breakpoint_at(line, cx);
        }
        if let Some(line) = self.fold_click(event.position) {
            return self.toggle_fold(line, cx);
        }
        // A line pinned at the top: go to it.
        if let Some(&(_, line)) =
            self.layout.as_ref().and_then(|l| l.sticky.iter().find(|(b, _)| b.contains(&event.position)))
        {
            cx.emit(EditorEvent::Jumped { from: self.caret_point() });
            let indent = self.buffer.line_text(line).chars().take_while(|c| c.is_whitespace()).count();
            return self.set_caret_point((line, indent), cx);
        }
        // A color's square: pick another in the Mac's color panel (none elsewhere yet).
        if cfg!(target_os = "macos")
            && event.click_count == 1
            && !event.modifiers.modified()
            && let Some((start, written, color)) = self.swatch_at(event.position)
        {
            return self.pick_color(start, written, color, cx);
        }
        let offset = self.offset_at(event.position);
        // ⌥⇧-drag selects a box: the same columns on every line it crosses.
        if event.modifiers.alt && event.modifiers.shift && event.click_count == 1 {
            self.remember_cursors();
            let line = self.buffer.point(offset).0;
            let column = self.column_at_x(event.position).unwrap_or_else(|| self.buffer.point(offset).1);
            self.hovering.suppressed = true;
            self.single_cursor();
            self.selection = Selection::caret(offset);
            self.mouse.dragging = Some(DragUnit::Column(line, column));
            return self.touch(cx);
        }
        // Pressed inside the selection: it may be dragged elsewhere (to move it, or with ⌥
        // to copy it). Nothing changes until it is.
        let plain = !(event.modifiers.shift || event.modifiers.secondary() || event.modifiers.control);
        let range = self.selection.range();
        if event.click_count == 1 && plain && self.extra.is_empty() && range.start < offset && offset < range.end {
            self.mouse.dragging =
                Some(DragUnit::Move { range, pressed: offset, version: self.buffer.version(), moved: false });
            self.drop_at = None;
            return cx.notify();
        }
        // Cmd+Shift+click (Ctrl+Shift elsewhere) adds a cursor, or removes the one clicked.
        // Not Alt+click: holding Alt opens the info card.
        let add_cursor = event.modifiers.secondary() && event.modifiers.shift;
        let unit = match event.click_count {
            2 => DragUnit::Word(self.word_at(offset)),
            3 => DragUnit::Line(self.line_range(offset)),
            _ => DragUnit::Char,
        };
        match &unit {
            DragUnit::Word(range) | DragUnit::Line(range) => {
                self.selection = Selection { anchor: range.start, head: range.end }
            }
            DragUnit::Char if add_cursor => {
                self.remember_cursors();
                self.toggle_cursor_at(offset)
            }
            DragUnit::Char if event.modifiers.shift => self.selection.head = offset,
            DragUnit::Char => self.selection = Selection::caret(offset),
            // Started above, before this match.
            DragUnit::Column(..) | DragUnit::Move { .. } => {}
        }
        if !(add_cursor || event.modifiers.shift) {
            self.single_cursor();
        }
        self.goal_column = None;
        self.mouse.dragging = Some(unit);
        self.touch(cx);
        self.reveal_only = true;
        if event.modifiers.secondary() && !add_cursor && event.click_count == 1 {
            self.mouse.dragging = None;
            // ⌘-click on a task's box in Markdown ticks it.
            let (line, col) = self.buffer.point(offset);
            let text = self.buffer.line_text(line);
            let byte = text.char_indices().nth(col).map_or(text.len(), |(b, _)| b);
            if self.is_markdown()
                && !self.in_fence(line)
                && crate::markdown::view::task_box(&text).is_some_and(|b| b.contains(&byte) || b.end == byte)
                && let Some(ticked) = crate::markdown::view::toggle_task(&text)
            {
                let start = self.buffer.line_to_char(line);
                let caret = self.selection;
                self.edit(start..start + self.buffer.line_len(line), &ticked, EditKind::Other, cx);
                self.selection = caret;
                return;
            }
            match self.link_under(offset) {
                Some((_, target)) => self.follow_link(target, cx),
                None => self.go_to_definition_at(offset, cx),
            }
        }
    }

    pub(super) fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let was_over_scrollbar = self.over_scrollbar();
        let was_over_gutter = self.over_gutter();
        self.mouse_position = Some(event.position);
        // The fold chevrons show while the mouse is over the gutter.
        if was_over_gutter != self.over_gutter() {
            cx.notify();
        }
        if self.mouse.scrollbar_drag.is_some() && event.pressed_button == Some(MouseButton::Left) {
            return self.scrollbar_drag_to(event.position, cx);
        }
        if was_over_scrollbar != self.over_scrollbar() {
            cx.notify();
        }
        // (A colour's square takes a click on the Mac only: its colour panel.)
        let over_mark = self.change_mark_at(event.position).is_some()
            || (cfg!(target_os = "macos") && self.swatch_at(event.position).is_some());
        if over_mark != self.git_marks.over_mark {
            self.git_marks.over_mark = over_mark;
            cx.notify();
        }
        if self.mouse.alt_held || self.mouse.secondary_held || self.link_word.is_some() {
            self.update_hover(cx);
        }
        // Dragging is followed window-wide, from the element (see `drag_to`).
    }

    fn over_gutter(&self) -> bool {
        match (&self.layout, self.mouse_position) {
            (Some(layout), Some(p)) => layout.bounds.contains(&p) && p.x < layout.text_bounds.left(),
            _ => false,
        }
    }

    /// The line whose fold a click toggles: its chevron in the gutter, or the "⋯" after a
    /// folded line.
    fn fold_click(&mut self, position: Point<Pixels>) -> Option<usize> {
        let (line, first_row, last_row, in_gutter, past_text) = {
            let layout = self.layout.as_ref()?;
            let row = ((position.y - layout.text_origin.y) / layout.line_height).floor();
            let r = layout.rows.get((row as usize).checked_sub(layout.first_row)?)?;
            if r.row.block.is_some() || !layout.bounds.contains(&position) {
                return None;
            }
            let text_end = r.shaped.x_for_index(r.shown_byte(r.text.len()));
            (
                r.row.line,
                self.wrap.first_row(r.row.line) == row as usize,
                r.row.last,
                position.x < layout.text_bounds.left(),
                position.x - layout.text_origin.x - r.x > text_end,
            )
        };
        if in_gutter {
            let can_fold = self.is_folded(line) || self.foldable().iter().any(|f| f.start == line);
            return (can_fold && first_row).then_some(line);
        }
        (last_row && self.is_folded(line) && past_text).then_some(line)
    }

    pub fn is_dragging(&self) -> bool {
        self.mouse.dragging.is_some() || self.mouse.scrollbar_drag.is_some()
    }

    /// The mouse moved while a selection or the scrollbar is being dragged, wherever it is
    /// in the window. Past the top or bottom, the text scrolls, faster the further away.
    pub fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.mouse_position = Some(position);
        if self.mouse.scrollbar_drag.is_some() {
            return self.scrollbar_drag_to(position, cx);
        }
        if self.mouse.dragging.is_none() {
            return;
        }
        if let Some(layout) = &self.layout {
            let (top, bottom) = (layout.text_bounds.top(), layout.text_bounds.bottom());
            let past = if position.y < top {
                position.y - top
            } else if position.y > bottom {
                position.y - bottom
            } else {
                px(0.)
            };
            if past != px(0.) {
                let step = f32::from(past) * 0.25;
                self.scroll.target_y = (self.scroll.target_y + step).max(0.);
                self.scroll.y = self.scroll.target_y;
            }
        }
        let offset = self.offset_at(position);
        let (origin, target) = match &self.mouse.dragging {
            None => return,
            Some(DragUnit::Move { range, moved, .. }) => {
                // Over the text itself it wouldn't go anywhere; outside this editor's text (the
                // other side, the files) it isn't dropped at all.
                let within = range.start <= offset && offset <= range.end;
                let over_text = self.layout.as_ref().is_some_and(|l| l.text_bounds.contains(&position));
                self.drop_at = (!within && over_text).then_some(offset);
                let left = *moved || !within || !over_text;
                if let Some(DragUnit::Move { moved, .. }) = &mut self.mouse.dragging {
                    *moved = left;
                }
                return cx.notify();
            }
            Some(DragUnit::Char) => {
                self.selection.head = offset;
                self.touch(cx);
                self.reveal_only = true;
                return;
            }
            &Some(DragUnit::Column(line, column)) => {
                let to_line = self.buffer.point(offset).0;
                let to_column = self.column_at_x(position).unwrap_or_else(|| self.buffer.point(offset).1);
                self.select_box((line, column), (to_line, to_column));
                self.touch(cx);
                self.reveal_only = true;
                return;
            }
            Some(DragUnit::Word(origin)) => (origin.clone(), self.word_at(offset)),
            Some(DragUnit::Line(origin)) => (origin.clone(), self.line_range(offset)),
        };
        // Grow by whole words or lines, keeping the one first clicked selected.
        self.selection = if target.start < origin.start {
            Selection { anchor: origin.end, head: target.start }
        } else {
            Selection { anchor: origin.start, head: target.end.max(origin.end) }
        };
        self.touch(cx);
        self.reveal_only = true;
    }

    /// Dragged text dropped at `at`: moved there (or copied, with ⌥), selected, as one step.
    fn drop_text(&mut self, range: Range<usize>, at: usize, copy: bool, cx: &mut Context<Self>) {
        let text = self.buffer.slice(range.clone());
        let len = text.chars().count();
        self.record_undo(EditKind::Other);
        let start = if copy {
            self.buffer.replace(at..at, &text);
            at
        } else if at > range.end {
            // Put down first, then taken from where it was (which is before it).
            self.buffer.replace(at..at, &text);
            self.buffer.replace(range.clone(), "");
            at - len
        } else {
            self.buffer.replace(range.clone(), "");
            self.buffer.replace(at..at, &text);
            at
        };
        self.single_cursor();
        self.selection = Selection { anchor: start, head: start + len };
        self.text_changed(cx);
        cx.emit(EditorEvent::Edited);
        self.touch(cx);
    }

    /// While dragging past an edge without moving, keeps scrolling.
    pub fn continue_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let (Some(position), Some(layout)) = (self.mouse_position, &self.layout) else { return false };
        let outside = position.y < layout.text_bounds.top() || position.y > layout.text_bounds.bottom();
        if self.mouse.dragging.is_some() && outside {
            self.drag_to(position, cx);
            return true;
        }
        false
    }

    pub(super) fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(DragUnit::Move { range, pressed, version, moved }) = self.mouse.dragging.take() {
            match self.drop_at.take() {
                // The text changed under the drag: what was picked up isn't there anymore.
                Some(_) if self.buffer.version() != version => cx.notify(),
                Some(at) => self.drop_text(range, at, event.modifiers.alt, cx),
                // A click in the selection without a drag: the caret goes there. Dragged and
                // brought back (or let go elsewhere): nothing changes.
                None if !moved => {
                    self.selection = Selection::caret(pressed);
                    self.touch(cx);
                    self.reveal_only = true;
                }
                None => cx.notify(),
            }
            return;
        }
        self.mouse.dragging = None;
        if self.mouse.scrollbar_drag.take().is_some() {
            cx.notify();
        }
    }

    pub fn over_scrollbar(&self) -> bool {
        let (Some(layout), Some(position)) = (&self.layout, self.mouse_position) else { return false };
        layout.scrollbar.as_ref().is_some_and(|s| s.track.contains(&position))
    }

    /// A press on the scrollbar: grab the thumb, or jump to where the track was clicked.
    fn scrollbar_mouse_down(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(bar) = self.layout.as_ref().and_then(|l| l.scrollbar.as_ref()) else { return false };
        if !bar.track.contains(&position) {
            return false;
        }
        let grab =
            if bar.thumb.contains(&position) { position.y - bar.thumb.top() } else { bar.thumb.size.height / 2. };
        self.mouse.scrollbar_drag = Some(grab);
        self.scrollbar_drag_to(position, cx);
        true
    }

    fn scrollbar_drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(grab), Some(bar)) =
            (self.mouse.scrollbar_drag, self.layout.as_ref().and_then(|l| l.scrollbar.as_ref()))
        else {
            return;
        };
        let travel = f32::from(bar.track.size.height - bar.thumb.size.height).max(1.);
        let fraction = (f32::from(position.y - grab - bar.track.top()) / travel).clamp(0., 1.);
        self.scroll.y = fraction * bar.max_scroll;
        self.scroll.target_y = self.scroll.y;
        cx.notify();
    }

    pub(super) fn on_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mouse.alt_held = event.modifiers.alt;
        // With Shift too it's Cmd+Shift+click (add a cursor), so no link underline.
        self.mouse.secondary_held = event.modifiers.secondary() && !event.modifiers.shift;
        if !self.mouse.alt_held {
            self.hovering.suppressed = false;
        }
        self.update_hover(cx);
    }

    pub(super) fn on_scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line_height = f32::from(self.line_height());
        match event.delta {
            // Trackpads report exact pixels and already feel smooth: follow them 1:1. A swipe
            // keeps to the direction it started in, so scrolling down doesn't drift sideways.
            ScrollDelta::Pixels(delta) => {
                if matches!(event.touch_phase, gpui::TouchPhase::Started) {
                    self.scroll.swipe_sideways = None;
                }
                let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                if self.scroll.swipe_sideways.is_none() && (dx.abs() > 1. || dy.abs() > 1.) {
                    self.scroll.swipe_sideways = Some(dx.abs() > dy.abs());
                }
                match self.scroll.swipe_sideways {
                    Some(true) => self.scroll.x -= dx,
                    Some(false) => {
                        self.scroll.y -= dy;
                        self.scroll.target_y = self.scroll.y;
                    }
                    None => {}
                }
                if matches!(event.touch_phase, gpui::TouchPhase::Ended) {
                    self.scroll.swipe_sideways = None;
                }
            }
            // Mouse wheels jump in notches: glide to the new position instead.
            ScrollDelta::Lines(delta) => {
                self.scroll.target_y -= delta.y * line_height * 3.;
                self.scroll.x -= delta.x * line_height * 3.;
            }
        }
        cx.notify();
    }
}
