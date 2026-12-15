//! Reviewing what an AI task changed in a file: each change shows as an inline diff, as
//! ⌘I's do, the old lines struck through above the new ones. ⇥ keeps the change at the
//! caret, Esc undoes it, and the caret moves on to the next.

use super::{EditKind, Editor, EditorEvent, Selection};
use gpui::{App, Context, KeyBinding, Window, actions};
use std::ops::Range;

actions!(review, [KeepHunk, UndoHunk]);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Editor && review");
    cx.bind_keys([KeyBinding::new("tab", KeepHunk, ctx), KeyBinding::new("escape", UndoHunk, ctx)]);
}

/// One change: lines of the text before (`old`) that became lines of the text now (`new`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: Range<usize>,
    pub new: Range<usize>,
    /// The old lines, without their line breaks, to show struck through.
    pub old_lines: Vec<String>,
}

/// What [`Editor::word_changes`] finds: char columns on each side.
#[derive(Default)]
pub struct WordChanges {
    pub added: std::collections::HashMap<usize, Vec<Range<usize>>>,
    pub removed: std::collections::HashMap<(usize, usize), Vec<Range<usize>>>,
}

pub(super) struct Review {
    /// The text as it was before the task, with the changes kept so far applied.
    base: String,
    pub hunks: Vec<Hunk>,
    /// The buffer revision `hunks` was worked out for.
    revision: u64,
    /// An AI task's changes (Esc undoes them), not the file's own (Esc discards them).
    pub of_ai: bool,
    /// A task still at work: its changes shown as they come, nothing to decide yet (the
    /// keys stay the code's, the caret where it is).
    pub live: bool,
}

/// The changes between two texts, by lines.
pub fn hunks(before: &str, after: &str) -> Vec<Hunk> {
    let old = crate::git::lines(before);
    crate::git::line_ops(before, after)
        .iter()
        .filter_map(|op| {
            let (old_range, new_range) = match *op {
                similar::DiffOp::Equal { .. } => return None,
                similar::DiffOp::Delete { old_index, old_len, new_index } => {
                    (old_index..old_index + old_len, new_index..new_index)
                }
                similar::DiffOp::Insert { old_index, new_index, new_len } => {
                    (old_index..old_index, new_index..new_index + new_len)
                }
                similar::DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                    (old_index..old_index + old_len, new_index..new_index + new_len)
                }
            };
            let old_lines =
                old[old_range.clone()].iter().map(|l| l.trim_end_matches(['\n', '\r']).to_string()).collect();
            Some(Hunk { old: old_range, new: new_range, old_lines })
        })
        .collect()
}

/// A line in pieces to compare: words (letters, digits, `_`), runs of spaces, and each
/// other character alone (so `count;` and `quantity;` differ by the word, not the `;`).
fn tokens(line: &str) -> Vec<&str> {
    let kind = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            0
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let mut found = Vec::new();
    let mut start = 0;
    let mut last: Option<u8> = None;
    for (i, c) in line.char_indices() {
        let k = kind(c);
        if last.is_some_and(|l| l != k || k == 2) {
            found.push(&line[start..i]);
            start = i;
        }
        last = Some(k);
    }
    if start < line.len() {
        found.push(&line[start..]);
    }
    found
}

/// The words that changed between a line before and after (char columns, on each side),
/// to stand out in a changed line. Nothing for a line rewritten past recognition (most of
/// it changed): its tint says so already.
pub fn changed_words(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (old_tokens, new_tokens) = (tokens(old), tokens(new));
    let diff = similar::TextDiff::from_slices(&old_tokens, &new_tokens);
    let (mut old_at, mut new_at) = (0, 0);
    let (mut removed, mut added): (Vec<Range<usize>>, Vec<Range<usize>>) = (Vec::new(), Vec::new());
    let push = |ranges: &mut Vec<Range<usize>>, range: Range<usize>| match ranges.last_mut() {
        Some(last) if last.end == range.start => last.end = range.end,
        _ => ranges.push(range),
    };
    for change in diff.iter_all_changes() {
        let len = change.value().chars().count();
        match change.tag() {
            similar::ChangeTag::Equal => {
                old_at += len;
                new_at += len;
            }
            similar::ChangeTag::Delete => {
                push(&mut removed, old_at..old_at + len);
                old_at += len;
            }
            similar::ChangeTag::Insert => {
                push(&mut added, new_at..new_at + len);
                new_at += len;
            }
        }
    }
    let changed = |ranges: &[Range<usize>]| ranges.iter().map(|r| r.len()).sum::<usize>();
    let mostly = |ranges: &[Range<usize>], total: usize| total > 0 && changed(ranges) * 10 > total * 6;
    if mostly(&removed, old.chars().count()) || mostly(&added, new.chars().count()) {
        return (Vec::new(), Vec::new());
    }
    (removed, added)
}

/// `base` once `hunk` (of `base` against `now`) is kept: its new lines taken.
pub fn kept(base: &str, now: &str, hunk: &Hunk) -> String {
    let mut base = base.to_string();
    base.replace_range(line_bytes(&base, &hunk.old), &now[line_bytes(now, &hunk.new)]);
    base
}

/// `now` once `hunk` (of `base` against `now`) is undone: its old lines put back.
pub fn undone(base: &str, now: &str, hunk: &Hunk) -> String {
    let mut now = now.to_string();
    now.replace_range(line_bytes(&now, &hunk.new), &base[line_bytes(base, &hunk.old)]);
    now
}

/// Byte range of lines `lines` in `text`, line breaks included.
fn line_bytes(text: &str, lines: &Range<usize>) -> Range<usize> {
    let mut start = text.len();
    let mut end = text.len();
    let mut offset = 0;
    for (i, line) in crate::git::lines(text).into_iter().enumerate() {
        if i == lines.start {
            start = offset;
        }
        if i == lines.end {
            end = offset;
            break;
        }
        offset += line.len();
    }
    start.min(end)..end
}

impl Editor {
    /// Shows what changed since `before` as changes to keep or undo.
    pub fn start_review(&mut self, before: String, cx: &mut Context<Self>) {
        // A notebook written in as its cells: compared with the other one's cells.
        let before = match self.notebook {
            Some(_) if crate::notebook::is_notebook(&before) => match crate::notebook::to_cells_text(&before) {
                Some(cells) => cells,
                None => {
                    let at = self.selection.head;
                    return self.show_notice(at, "That version can't be shown as cells to compare.".into(), cx);
                }
            },
            _ => before,
        };
        self.assisting.review =
            Some(Review { base: before, hunks: Vec::new(), revision: u64::MAX, of_ai: false, live: false });
        self.refresh_review();
        if self.assisting.review.as_ref().is_some_and(|r| r.hunks.is_empty()) {
            self.assisting.review = None;
        }
        self.go_to_hunk(0, cx);
        self.rebuild_blocks();
        cx.notify();
    }

    /// [`Self::start_review`] for what an AI task changed.
    pub fn start_ai_review(&mut self, before: String, cx: &mut Context<Self>) {
        self.start_review(before, cx);
        if let Some(review) = &mut self.assisting.review {
            review.of_ai = true;
            self.rebuild_blocks();
        }
    }

    /// What a task still at work changed in this file so far, shown as a review is but
    /// only to watch: the caret stays, the keys are the code's (see [`Review::live`]).
    /// Shown again on each change on disk; the real review takes over when it's done.
    pub fn show_live_changes(&mut self, before: String, cx: &mut Context<Self>) {
        if self.notebook.is_some() || self.assisting.review.as_ref().is_some_and(|r| !r.live) {
            return;
        }
        self.assisting.review =
            Some(Review { base: before, hunks: Vec::new(), revision: u64::MAX, of_ai: true, live: true });
        self.refresh_review();
        if self.assisting.review.as_ref().is_some_and(|r| r.hunks.is_empty()) {
            self.assisting.review = None;
        }
        self.rebuild_blocks();
        cx.notify();
    }

    /// Whether the changes shown are a task's still at work (see [`Self::show_live_changes`]).
    pub fn live_review(&self) -> bool {
        self.assisting.review.as_ref().is_some_and(|r| r.live)
    }

    /// What a review compares against (the text before the changes, those kept since in).
    pub fn review_base(&self) -> Option<&str> {
        self.assisting.review.as_ref().map(|r| r.base.as_str())
    }

    pub fn in_review(&self) -> bool {
        self.assisting.review.is_some()
    }

    /// Changes still to keep or undo in the review shown.
    pub fn review_left(&self) -> usize {
        self.assisting.review.as_ref().map_or(0, |r| r.hunks.len())
    }

    /// Stops showing the changes (they stay as they are).
    pub fn end_review(&mut self, cx: &mut Context<Self>) {
        if self.assisting.review.take().is_some() {
            self.rebuild_blocks();
            cx.notify();
        }
    }

    /// Works the changes out again after an edit.
    pub(super) fn refresh_review(&mut self) {
        let revision = self.buffer.revision();
        let Some(review) = &mut self.assisting.review else { return };
        if review.revision != revision {
            review.hunks = hunks(&review.base, &self.buffer.to_string());
            review.revision = revision;
        }
    }

    /// The change the keys act on: the one the caret is in, or the next one below it.
    pub(super) fn current_hunk(&self) -> Option<usize> {
        let review = self.assisting.review.as_ref()?;
        let line = self.buffer.point(self.selection.head).0;
        review
            .hunks
            .iter()
            .position(|h| line < h.new.end.max(h.new.start + 1))
            .or_else(|| review.hunks.len().checked_sub(1))
    }

    /// In the changes shown (a review, ⌘I's), the words that changed in each changed line,
    /// on lines `lines`: by buffer line for the new text, by (block, row) for the old. Only
    /// where a change replaced lines one for one.
    pub fn word_changes(&self, lines: Range<usize>) -> std::rc::Rc<WordChanges> {
        // Worked out again only when the text, the changes shown or the lines in view move.
        let blocks: Vec<(usize, usize)> = self.blocks.iter().map(|b| (b.before_line, b.rows)).collect();
        let key = (self.buffer.version(), blocks, lines.clone());
        if let Some((k, changes)) = &*self.word_changes.borrow()
            && *k == key
        {
            return changes.clone();
        }
        let changes = std::rc::Rc::new(self.find_word_changes(lines));
        *self.word_changes.borrow_mut() = Some((key, changes.clone()));
        changes
    }

    fn find_word_changes(&self, lines: Range<usize>) -> WordChanges {
        /// Lines longer than this aren't compared word by word (a minified line).
        const LONGEST: usize = 2_000;
        let mut changes = WordChanges::default();
        let added = self.ai_added_lines();
        for (b, block) in self.blocks.iter().enumerate() {
            let super::BlockKind::Removed(old) = &block.kind else { continue };
            let start = block.before_line;
            let one_for_one = added.iter().any(|r| r.start == start && r.len() == old.len());
            if !one_for_one || start + old.len() < lines.start || start > lines.end {
                continue;
            }
            for (i, old_line) in old.iter().enumerate() {
                // Only around what's in view: a long change isn't compared all at once.
                if start + i + old.len() < lines.start || start + i > lines.end || old_line.len() > LONGEST {
                    continue;
                }
                let new_line = self.buffer.line_text(start + i);
                if new_line.len() > LONGEST {
                    continue;
                }
                let (removed, added) = changed_words(old_line, new_line.trim_end_matches(['\n', '\r']));
                if !removed.is_empty() {
                    changes.removed.insert((b, i), removed);
                }
                if !added.is_empty() {
                    changes.added.insert(start + i, added);
                }
            }
        }
        changes
    }

    /// The lines changes added, tinted like ⌘I's.
    pub(super) fn review_added_lines(&self) -> Vec<Range<usize>> {
        self.assisting
            .review
            .iter()
            .flat_map(|r| r.hunks.iter().map(|h| h.new.clone()))
            .filter(|r| !r.is_empty())
            .collect()
    }

    fn go_to_hunk(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(hunk) =
            self.assisting.review.as_ref().and_then(|r| r.hunks.get(index.min(r.hunks.len().saturating_sub(1))))
        else {
            return;
        };
        let line = hunk.new.start;
        self.single_cursor();
        self.selection = Selection::caret(self.buffer.line_to_char(line));
        self.goal_column = None;
        self.touch(cx);
    }

    /// ⇥: the change stays as it is.
    pub(super) fn keep_hunk(&mut self, _: &KeepHunk, _: &mut Window, cx: &mut Context<Self>) {
        if self.view_only {
            return cx.propagate();
        }
        self.refresh_review();
        let Some(index) = self.current_hunk() else { return };
        self.keep_hunk_at(index, cx);
    }

    /// Change `index` kept (from elsewhere: AI's bubble).
    pub fn keep_hunk_at(&mut self, index: usize, cx: &mut Context<Self>) {
        self.refresh_review();
        if self.assisting.review.as_ref().is_none_or(|r| index >= r.hunks.len()) {
            return;
        }
        let text = self.buffer.to_string();
        let Some(review) = &mut self.assisting.review else { return };
        let hunk = review.hunks[index].clone();
        // The base takes the new lines, so this is no longer a change.
        review.base = kept(&review.base, &text, &hunk);
        review.revision = u64::MAX;
        self.after_hunk(index, cx);
    }

    /// Esc: the change is undone, the old lines put back.
    pub(super) fn undo_hunk(&mut self, _: &UndoHunk, _: &mut Window, cx: &mut Context<Self>) {
        if self.view_only {
            return cx.propagate();
        }
        self.refresh_review();
        let Some(index) = self.current_hunk() else { return };
        self.undo_hunk_at(index, cx);
    }

    /// Change `index` undone (from elsewhere: AI's bubble).
    pub fn undo_hunk_at(&mut self, index: usize, cx: &mut Context<Self>) {
        self.refresh_review();
        let Some(review) = self.assisting.review.as_ref().filter(|r| index < r.hunks.len()) else { return };
        let hunk = review.hunks[index].clone();
        let old_text = review.base[line_bytes(&review.base, &hunk.old)].to_string();
        let start = self.buffer.line_to_char(hunk.new.start);
        let end = if hunk.new.end >= self.buffer.len_lines() {
            self.buffer.len_chars()
        } else {
            self.buffer.line_to_char(hunk.new.end)
        };
        self.record_undo(EditKind::Other);
        self.buffer.replace(start..end, &old_text);
        self.text_changed(cx);
        cx.emit(EditorEvent::Edited);
        self.after_hunk(index, cx);
    }

    /// On to the next change, or the end of the review.
    fn after_hunk(&mut self, index: usize, cx: &mut Context<Self>) {
        self.refresh_review();
        cx.emit(EditorEvent::ReviewMoved);
        if self.assisting.review.as_ref().is_some_and(|r| r.hunks.is_empty()) {
            self.assisting.review = None;
            cx.emit(EditorEvent::Reviewed);
        } else {
            self.go_to_hunk(index, cx);
        }
        self.rebuild_blocks();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_that_changed() {
        let (old, new) = changed_words("let total = price * count;", "let total = price * quantity;");
        let ends = |v: &[Range<usize>]| v.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>();
        assert_eq!((ends(&old), ends(&new)), (vec![(20, 25)], vec![(20, 28)]));
        // Rewritten: nothing singled out.
        assert_eq!(changed_words("fn a() {}", "struct Point { x: f32 }"), (vec![], vec![]));
        // Accented letters count as one column.
        let (_, new) = changed_words("café noir", "café crème");
        assert_eq!(ends(&new), [(5, 10)]);
    }

    #[test]
    fn changes_are_found_by_lines() {
        let found = hunks("a\nb\nc\nd\n", "a\nB\nc\nd\ne\n");
        assert_eq!(
            found,
            vec![
                Hunk { old: 1..2, new: 1..2, old_lines: vec!["b".into()] },
                Hunk { old: 4..4, new: 4..5, old_lines: vec![] },
            ]
        );
        assert_eq!(line_bytes("a\nb\nc", &(1..2)), 2..4);
        assert_eq!(line_bytes("a\nb\nc", &(2..3)), 4..5);
        assert_eq!(line_bytes("a\nb\n", &(2..2)), 4..4);
    }
}

#[cfg(test)]
mod editor_tests {
    use super::*;
    use crate::buffer::Buffer;
    use gpui::TestAppContext;
    use std::path::PathBuf;

    /// A line changed by one word: that word, on both sides; a line added outright, none.
    #[gpui::test]
    fn a_changed_line_shows_its_changed_word(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        });
        let now = "let total = price * quantity;\nprint(total)\nnew line\n";
        let (e, cx) = cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(now), Some(PathBuf::from("x.py")), cx));
        e.update(cx, |e, cx| e.start_review("let total = price * count;\nprint(total)\n".into(), cx));
        e.read_with(cx, |e, _| {
            let words = e.word_changes(0..10);
            let ends = |v: &[Range<usize>]| v.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>();
            assert_eq!(words.added.get(&0).map(|v| ends(v)), Some(vec![(20, 28)]));
            assert_eq!(words.removed.values().map(|v| ends(v)).collect::<Vec<_>>(), [vec![(20, 25)]]);
            assert!(!words.added.contains_key(&2), "an added line has no counterpart");
        });
    }

    #[gpui::test]
    fn changes_are_kept_or_undone_one_by_one(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        });
        let (e, cx) = cx
            .add_window_view(|_, cx| Editor::new(Buffer::from_text("a\nB\nc\nd\n"), Some(PathBuf::from("x.txt")), cx));
        e.update_in(cx, |e, window, cx| {
            e.start_review("a\nb\nc\n".into(), cx);
            assert_eq!(e.assisting.review.as_ref().unwrap().hunks.len(), 2);
            // The caret starts on the first change: b became B. Keep it.
            assert_eq!(e.buffer.point(e.selection.head).0, 1);
            e.keep_hunk(&KeepHunk, window, cx);
            assert_eq!(e.assisting.review.as_ref().unwrap().hunks.len(), 1);
            // Then on the added "d": undo it, and the review is over.
            e.undo_hunk(&UndoHunk, window, cx);
            assert_eq!(e.buffer.to_string(), "a\nB\nc\n");
            assert!(!e.in_review());
        });
    }
}
