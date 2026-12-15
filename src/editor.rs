mod ai_scope;
mod assist;
mod bookmarks;
mod brackets;
mod breakpoints;
mod broken_links;
mod changes;
mod color_pick;
mod colouring;
mod commands;
mod completion;
mod conflicts;
mod counterpart;
mod cursors;
mod editing;
mod extension_run;
mod file_io;
mod find;
mod fixes;
mod fold;
mod ghost;
mod hints;
mod input;
mod intel;
pub mod invisible;
mod key_actions;
mod language_pick;
pub mod lens;
mod links;
mod mac_keys;
mod marks;
mod meaning;
mod motion;
mod mouse;
mod notes;
mod numbers;
mod popups;
mod reading;
mod refactor;
mod reindent;
mod render;
mod repeat_edit;
mod review;
mod rewrap;
mod signature;
mod snippet;
mod spelling;
mod structure;
mod tags;
#[cfg(test)]
mod tests;
pub mod vim;

pub use assist::{Block, BlockKind, Thread};
pub use bookmarks::{NextBookmark, PreviousBookmark, ToggleBookmark};
pub use breakpoints::{BreakWhen, Breakpoint, ToggleBreakpoint};
pub use completion::CompletionMenu;
pub use conflicts::{Conflict, NextConflict, PreviousConflict};
pub use counterpart::{SwitchSourceHeader, has_counterpart};
pub use cursors::Cursor;
pub use extension_run::RunExtensionCommand;
pub use fixes::QuickFix;
pub use fold::{Fold, FoldAll, FoldLevel1, FoldLevel2, FoldLevel3, Unfold, UnfoldAll};
pub use ghost::{AcceptGhost, AcceptGhostLine, AcceptGhostWord, NextGhost};
pub use intel::{HoverCard, Problem};
pub use invisible::RemoveInvisibleCharacters;
pub use language_pick::{
    SetLanguage, by_name as language_by_name, by_path as language_by_path, names as language_names,
};
pub use meaning::SEMANTIC_TYPES;
pub use notes::{AddNote, KeepAnswerAsNote, LineNote, RemoveAiNoteHere, ReplyToNoteHere};
pub use numbers::{Decrement, Increment};
pub use refactor::{
    FindReferences, FormatDocument, FormatSelection, InsertFootnote, InsertTableOfContents, RenameSymbol, apply_edits,
};
pub use review::{KeepHunk, UndoHunk};
pub use rewrap::Rewrap;
pub use structure::{
    CamelCase, DuplicateSelection, ExpandSelection, GoToMatchingBracket, JoinLines, KebabCase, LowerCase, NewlineAbove,
    NewlineBelow, NextChange, PascalCase, PreviousChange, RemoveDuplicateLines, ReverseLines, SelectToBracket,
    ShrinkSelection, SnakeCase, SortLines, TitleCase, TrimTrailingWhitespace, UpperCase,
};

use crate::buffer::Buffer;
use crate::element::{EditorElement, RowLayout};
use crate::file_style::Indent as IndentStyle;
use crate::find_bar::{CloseFind, DeployFind, DeployReplace, FindBar, FindNext, FindPrevious, UseSelectionForFind};
use crate::fonts::CodeFont;
use crate::fonts::Fonts;
use crate::highlight::{Highlighter, Span};
use crate::languages;
use crate::lsp::store::LspStore;
use crate::search::SearchQuery;
use crate::settings::Settings;
use crate::theme::Theme;
use crate::ui;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, HighlightStyle, KeyBinding, KeyContext, KeyDownEvent, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollWheelEvent, StyledText,
    Subscription, Task, UTF16Selection, Window, actions, anchored, deferred, div, point, prelude::*, px, size,
};
use regex::Regex;
use ropey::Rope;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Markdown for `html` copied along with `text`, when it's the same words (not left over
/// from an earlier copy) and says more than the plain text does.
fn formatted_paste(html: &str, text: &str) -> Option<String> {
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    // Letters only, in lower case: list numbers and CSS's capitals differ between the two.
    let letters =
        |s: &str| s.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).take(200).collect::<String>();
    if letters(&crate::markdown::from_html::plain_text(html)) != letters(text) {
        return None;
    }
    let markdown = crate::markdown::from_html::markdown(html)?;
    (words(&markdown) != words(text)).then_some(markdown)
}

/// A snippet's text with its variables filled in for `here` (placeholders dropped): for
/// checking what a snippet becomes.
#[cfg(test)]
pub fn fill_snippet(snippet: &str, here: &crate::snippets::Here) -> String {
    snippet::parse_with(snippet, &|name| crate::snippets::variable(name, here)).text
}

actions!(markdown_preview, [ToggleMarkdownPreview, NextLink, PreviousLink, OpenLink]);
// Shift+F10: the text's menu at the caret, as a right-click opens it under the pointer.
actions!(editor_menu, [ShowTextMenu, ReviewChangesHere]);

actions!(
    file_style,
    [IndentWithTabs, IndentWith2Spaces, IndentWith4Spaces, UseLfLineEndings, UseCrlfLineEndings, UseUtf8Encoding]
);

/// Reads the file again as this encoding (one taken for another shows its accents garbled).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = file_style, no_json)]
pub struct ReopenWithEncoding {
    pub encoding: crate::encoding::Encoding,
}

/// Writes the file in this encoding, from the next save.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = file_style, no_json)]
pub struct SaveWithEncoding {
    pub encoding: crate::encoding::Encoding,
}

actions!(
    editor,
    [
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        MoveWordLeft,
        MoveWordRight,
        SelectWordLeft,
        SelectWordRight,
        MoveLineStart,
        MoveLineEnd,
        SelectLineStart,
        SelectLineEnd,
        MoveDocStart,
        MoveDocEnd,
        SelectDocStart,
        SelectDocEnd,
        PageUp,
        PageDown,
        Backspace,
        BackspaceWord,
        BackspaceLine,
        Delete,
        DeleteWord,
        Newline,
        Tab,
        SelectAll,
        Copy,
        Cut,
        Paste,
        PasteAsIs,
        ToggleTask,
        Undo,
        Redo,
        Save,
        GoToDefinition,
        PeekDefinition,
        ExpandMacro,
        OpenDocumentation,
        GoToParentModule,
        OpenCargoToml,
        GoToTypeDefinition,
        GoToImplementation,
        ShowCallers,
        ShowCallees,
        ShowSupertypes,
        ShowSubtypes,
        SkipOccurrence,
        ShowInfo,
        ShowCompletions,
        CompletionNext,
        CompletionPrevious,
        ConfirmCompletion,
        CancelCompletion,
        InlineAssist,
        ToggleComment,
        ToggleBlockComment,
        Indent,
        Outdent,
        MoveLineUp,
        MoveLineDown,
        DuplicateLineUp,
        DuplicateLineDown,
        DeleteLine,
        SelectLine,
        AddNextOccurrence,
        SelectAllOccurrences,
        AddCursorAbove,
        AddCursorBelow,
        AddCursorsToLineEnds,
        UndoCursor,
    ]
);

pub const TAB_SIZE: usize = 4;
/// Edits of the same kind closer together than this undo as one step.
const UNDO_GROUP: Duration = Duration::from_millis(1000);

/// The keys for the AI's field and changes; registered after every other part's keys.
pub fn bind_refactor_keys(cx: &mut App) {
    refactor::bind_keys(cx);
    fold::bind_keys(cx);
    fixes::bind_keys(cx);
    conflicts::bind_keys(cx);
    repeat_edit::bind_keys(cx);
    breakpoints::bind_keys(cx);
    bookmarks::bind_keys(cx);
    notes::bind_keys(cx);
    structure::bind_keys(cx);
    numbers::bind_keys(cx);
    counterpart::bind_keys(cx);
    snippet::bind_keys(cx);
    mac_keys::bind_keys(cx);
}

pub fn bind_ai_keys(cx: &mut App) {
    assist::bind_keys(cx);
    review::bind_keys(cx);
    ghost::bind_keys(cx);
    assist::bind_writing_keys(cx);
}

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("secondary-shift-v", ToggleMarkdownPreview, ctx),
        KeyBinding::new("escape", ToggleMarkdownPreview, Some("MarkdownPreview")),
        KeyBinding::new("space", PageDown, Some("MarkdownPreview")),
        KeyBinding::new("shift-f10", ShowTextMenu, ctx),
        KeyBinding::new("shift-space", PageUp, Some("MarkdownPreview")),
        // The page's links, with the keys: Tab and Shift+Tab light one, Return opens it.
        KeyBinding::new("tab", NextLink, Some("MarkdownPreview")),
        KeyBinding::new("shift-tab", PreviousLink, Some("MarkdownPreview")),
        KeyBinding::new("enter", OpenLink, Some("MarkdownPreview")),
    ]);
    let mut keys = vec![
        KeyBinding::new("left", MoveLeft, ctx),
        KeyBinding::new("right", MoveRight, ctx),
        KeyBinding::new("up", MoveUp, ctx),
        KeyBinding::new("down", MoveDown, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("home", MoveLineStart, ctx),
        KeyBinding::new("end", MoveLineEnd, ctx),
        KeyBinding::new("shift-home", SelectLineStart, ctx),
        KeyBinding::new("shift-end", SelectLineEnd, ctx),
        KeyBinding::new("pageup", PageUp, ctx),
        KeyBinding::new("pagedown", PageDown, ctx),
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("shift-backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("enter", Newline, ctx),
        KeyBinding::new("shift-enter", Newline, ctx),
        KeyBinding::new("tab", Tab, ctx),
        KeyBinding::new("secondary-a", SelectAll, ctx),
        KeyBinding::new("secondary-c", Copy, ctx),
        KeyBinding::new("secondary-x", Cut, ctx),
        KeyBinding::new("secondary-v", Paste, ctx),
        KeyBinding::new("alt-shift-secondary-v", PasteAsIs, ctx),
        KeyBinding::new("secondary-shift-x", ToggleTask, ctx),
        KeyBinding::new("secondary-z", Undo, ctx),
        KeyBinding::new("secondary-shift-z", Redo, ctx),
        KeyBinding::new("secondary-s", Save, ctx),
        KeyBinding::new("f12", GoToDefinition, ctx),
        KeyBinding::new("alt-f12", PeekDefinition, ctx),
        KeyBinding::new("secondary-f12", GoToImplementation, ctx),
        KeyBinding::new("ctrl-alt-h", ShowCallers, ctx),
        KeyBinding::new("secondary-shift-i", ShowInfo, ctx),
        KeyBinding::new("ctrl-space", ShowCompletions, ctx),
        KeyBinding::new("secondary-i", InlineAssist, ctx),
        KeyBinding::new("secondary-/", ToggleComment, ctx),
        KeyBinding::new("alt-secondary-/", ToggleBlockComment, ctx),
        KeyBinding::new("secondary-]", Indent, ctx),
        KeyBinding::new("secondary-[", Outdent, ctx),
        KeyBinding::new("shift-tab", Outdent, ctx),
        KeyBinding::new("alt-up", MoveLineUp, ctx),
        KeyBinding::new("alt-down", MoveLineDown, ctx),
        KeyBinding::new("alt-shift-up", DuplicateLineUp, ctx),
        KeyBinding::new("alt-shift-down", DuplicateLineDown, ctx),
        KeyBinding::new("secondary-shift-k", DeleteLine, ctx),
        KeyBinding::new("secondary-l", SelectLine, ctx),
        KeyBinding::new("secondary-d", AddNextOccurrence, ctx),
        KeyBinding::new("secondary-shift-l", SelectAllOccurrences, ctx),
        // (Ctrl+Alt+↑↓ switch workspaces on Linux desktops: Ctrl+Shift there.)
        KeyBinding::new(
            if cfg!(all(unix, not(target_os = "macos"))) { "ctrl-shift-up" } else { "secondary-alt-up" },
            AddCursorAbove,
            ctx,
        ),
        KeyBinding::new(
            if cfg!(all(unix, not(target_os = "macos"))) { "ctrl-shift-down" } else { "secondary-alt-down" },
            AddCursorBelow,
            ctx,
        ),
        // (⌥⇧I types ï on a Mac: ⌃⇧L there, beside ⌘⇧L.)
        KeyBinding::new(
            if cfg!(target_os = "macos") { "ctrl-shift-l" } else { "alt-shift-i" },
            AddCursorsToLineEnds,
            ctx,
        ),
        KeyBinding::new("secondary-u", UndoCursor, ctx),
    ];
    if cfg!(target_os = "macos") {
        keys.extend([
            KeyBinding::new("alt-left", MoveWordLeft, ctx),
            KeyBinding::new("alt-right", MoveWordRight, ctx),
            KeyBinding::new("alt-shift-left", SelectWordLeft, ctx),
            KeyBinding::new("alt-shift-right", SelectWordRight, ctx),
            KeyBinding::new("cmd-left", MoveLineStart, ctx),
            KeyBinding::new("cmd-right", MoveLineEnd, ctx),
            KeyBinding::new("cmd-shift-left", SelectLineStart, ctx),
            KeyBinding::new("cmd-shift-right", SelectLineEnd, ctx),
            KeyBinding::new("cmd-up", MoveDocStart, ctx),
            KeyBinding::new("cmd-down", MoveDocEnd, ctx),
            KeyBinding::new("cmd-shift-up", SelectDocStart, ctx),
            KeyBinding::new("cmd-shift-down", SelectDocEnd, ctx),
            KeyBinding::new("alt-backspace", BackspaceWord, ctx),
            KeyBinding::new("cmd-backspace", BackspaceLine, ctx),
            KeyBinding::new("alt-delete", DeleteWord, ctx),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("ctrl-left", MoveWordLeft, ctx),
            KeyBinding::new("ctrl-right", MoveWordRight, ctx),
            KeyBinding::new("ctrl-shift-left", SelectWordLeft, ctx),
            KeyBinding::new("ctrl-shift-right", SelectWordRight, ctx),
            KeyBinding::new("ctrl-home", MoveDocStart, ctx),
            KeyBinding::new("ctrl-end", MoveDocEnd, ctx),
            KeyBinding::new("ctrl-shift-home", SelectDocStart, ctx),
            KeyBinding::new("ctrl-shift-end", SelectDocEnd, ctx),
            KeyBinding::new("ctrl-backspace", BackspaceWord, ctx),
            KeyBinding::new("ctrl-delete", DeleteWord, ctx),
            KeyBinding::new("ctrl-y", Redo, ctx),
        ]);
    }
    // While the suggestion list is open these win over the editor's own keys.
    let menu = Some("Editor && showing_completions");
    keys.extend([
        KeyBinding::new("up", CompletionPrevious, menu),
        KeyBinding::new("down", CompletionNext, menu),
        // (⌃N/⌃P: the Mac's, in mac_keys. Elsewhere Ctrl+N and Ctrl+P are a new file and Go to File.)
        KeyBinding::new("enter", ConfirmCompletion, menu),
        KeyBinding::new("tab", ConfirmCompletion, menu),
        KeyBinding::new("escape", CancelCompletion, menu),
    ]);
    cx.bind_keys(keys);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    fn caret(offset: usize) -> Self {
        Self { anchor: offset, head: offset }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

struct Snapshot {
    text: Rope,
    /// The buffer's version for this text: back to the saved one means saved.
    version: u64,
    selection: Selection,
    extra: Vec<Selection>,
}

pub enum EditorEvent {
    Edited,
    /// The text was read again from disk (a reload, a revert): its other copies take it as
    /// it is now, not as edits replayed on theirs.
    ReadFromDisk,
    /// The file was read again in another encoding: its other copies are too.
    Reread {
        encoding: crate::encoding::Encoding,
        became_text: bool,
    },
    /// The file will be written in another encoding: its other copies too.
    EncodingChanged(crate::encoding::Encoding),
    Saved,
    /// Saved for `:wq`: the tab closes now.
    SavedToClose,
    /// Save was asked for, but the buffer has no file yet.
    NeedsPath,
    /// A command to run in the terminal (a code lens's "▶ Run Test").
    RunCommand(String),
    /// A commit's page to show (a click on the line's blame).
    ShowCommit(String),
    /// Vim's `:`: its command line, to open.
    VimCommandLine,
    /// The file changed on disk while there were unsaved edits here.
    ChangedOnDisk,
    /// Save was asked for, but the file changed on disk under the unsaved edits: saving
    /// would write over that, so it waits for an answer.
    SaveConflict,
    /// Writing the file failed; the message says why.
    SaveFailed(String),
    /// Open this file, where it was last read (a header's source).
    Open(PathBuf),
    /// Go to definition landed in another file.
    GoTo {
        path: PathBuf,
        range: lsp_types::Range,
    },
    /// Rename the symbol at `position` everywhere: the workspace applies it to every file.
    Rename {
        position: lsp_types::Position,
        new_name: String,
    },
    /// A change of a review was kept or undone (others may be left).
    ReviewMoved,
    /// Every change of a review was kept or undone.
    Reviewed,
    /// A thread's Reply clicked (a pull request's review comments): its id.
    ReplyAsked(u64),
    /// ⌘I's answer, to carry on in the AI drawer.
    ContinueInDrawer {
        question: String,
        answer: String,
    },
    /// Files dropped from the Finder on a Markdown file, at char offset `at`: the workspace
    /// puts links to them there.
    FilesDropped {
        paths: Vec<PathBuf>,
        at: usize,
    },
    /// The breakpoints changed (set, removed, or moved by an edit).
    BreakpointsChanged,
    /// The bookmarks changed (set, removed, or moved by an edit).
    BookmarksChanged,
    /// A note on a line was written, changed or removed, or notes moved with their lines.
    NotesChanged,
    /// A right-click in the text, at this place in the window: the workspace shows what can
    /// be done there.
    TextMenu(Point<Pixels>, usize),
    /// Several places to choose from (implementations): the workspace lists them.
    ShowLocations {
        title: String,
        locations: Vec<lsp_types::Location>,
    },
    /// The caret jumped within the file (to a definition): Back comes back to `from`.
    Jumped {
        from: (usize, usize),
    },
    /// A quick fix was picked: the workspace works out its edits and applies them.
    CodeAction(Box<lsp_types::CodeActionOrCommand>),
    /// Show where the symbol at `position` is used.
    FindReferences {
        position: lsp_types::Position,
        name: String,
    },
}

impl EventEmitter<EditorEvent> for Editor {}

/// Where things were drawn last frame, for mouse hit testing and IME.
pub struct Layout {
    /// Screen position of line 0, column 0, with scrolling applied.
    pub text_origin: Point<Pixels>,
    pub text_bounds: Bounds<Pixels>,
    /// The whole editor, gutter included.
    pub bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    pub char_width: Pixels,
    /// The rows on screen (lines, or parts of lines when they wrap), from `first_row`.
    pub first_row: usize,
    pub rows: Vec<RowLayout>,
    /// Lines pinned at the top by sticky scroll: where each is, and which line it is.
    pub sticky: Vec<(Bounds<Pixels>, usize)>,
    /// None when everything fits and there's nothing to scroll.
    pub scrollbar: Option<ScrollbarLayout>,
}

pub struct ScrollbarLayout {
    pub track: Bounds<Pixels>,
    pub thumb: Bounds<Pixels>,
    /// How far the view can scroll, in pixels.
    pub max_scroll: f32,
}

/// A file's text and state, to open a second copy of it (see [`Editor::twin`]).
pub struct TwinSource {
    text: String,
    dirty: bool,
    path: PathBuf,
    style: crate::file_style::FileStyle,
    encoding: crate::encoding::Encoding,
    view: (usize, usize, usize),
    bookmarks: Vec<usize>,
    language: Option<language_pick::Kind>,
    /// A notebook's JSON (see `Editor::notebook`), and the disk's fingerprint.
    notebook: Option<String>,
    on_disk: Option<Fingerprint>,
}

pub struct Scroll {
    pub y: f32,
    pub target_y: f32,
    pub x: f32,
    pub last_tick: Option<Instant>,
    /// The direction a trackpad swipe settled on (true: sideways), until it ends.
    pub swipe_sideways: Option<bool>,
}

pub struct CaretMotion {
    pub from: Point<Pixels>,
    pub to: Point<Pixels>,
    pub started: Instant,
    pub visual: Point<Pixels>,
    pub placed: bool,
}

/// The active search in an editor. Match ranges are char offsets, kept up to date as the text changes.
pub struct SearchState {
    pub query: SearchQuery,
    regex: Option<Regex>,
    pub matches: Vec<Range<usize>>,
    pub current: Option<usize>,
}

impl SearchState {
    pub fn is_invalid(&self) -> bool {
        self.regex.is_none() && !self.query.text.is_empty()
    }
}

pub struct Editor {
    focus_handle: FocusHandle,
    pub buffer: Buffer,
    path: Option<PathBuf>,
    highlighter: Option<Highlighter>,
    /// How this file is written: its indentation and line endings, kept when editing.
    pub style: crate::file_style::FileStyle,
    /// Colours for the lines around the view (see [`Self::highlight_bytes`]).
    pub spans: Vec<Span>,
    /// The longest line's width in columns, for the buffer revision it was measured at.
    longest_line: std::cell::Cell<(u64, usize)>,
    /// A big file's longest line, being measured in the background as it opens.
    measuring_longest: Option<Task<()>>,
    /// Set for an image or a file that isn't text, shown instead of the text.
    pub preview: Option<crate::preview::Preview>,
    /// A PDF's pages, once shown (see `pdf_view`).
    pdf_view: Option<Entity<crate::pdf_view::PdfView>>,
    /// What a tab with no file is called, when it's one Null opened ("Language server log").
    pub untitled_name: Option<String>,
    /// A file that isn't text, as its bytes (the first `HEX_LIMIT` of them), to show in hex.
    binary: Option<std::sync::Arc<Vec<u8>>>,
    /// A picture on a server, as read from there (gpui shows only this computer's files).
    server_image: Option<gpui::ImageSource>,
    hex_scroll: gpui::UniformListScrollHandle,
    /// The file was deleted on disk while open (a checkout, the terminal): the text is
    /// still here, and saving puts the file back.
    pub missing: bool,
    /// Named, never written (a new file, ⌘N): the first save makes its folders, and asks
    /// before writing over a file that has come to be there since.
    pub unborn: bool,
    /// The file changed on disk under unsaved edits here (or under ones brought back from
    /// last time): a save asks before writing over it.
    pub disk_changed: bool,
    /// Set while saving by itself (see `save_by_itself`).
    saving_by_itself: bool,
    /// The next write is as it is (see `save_as_is`): kept until the file is written, through
    /// asking where to save it or about a change on disk.
    saving_as_is: bool,
    /// What the file last held on disk, as far as Null knows, to recognise it moved.
    pub on_disk: Option<Fingerprint>,
    /// The file's size and time when `on_disk` was taken: the same still, it wasn't
    /// written since (and needn't be read again to know).
    disk_stamp: Option<DiskStamp>,
    /// The file can't be written (its permissions): saving would fail, its tab says so.
    pub read_only: bool,
    /// Only looked at (a commit's or pull request's version of a file): typing changes
    /// nothing, and a review's keys (⇥, Esc) go to what shows it.
    pub view_only: bool,
    /// How the file's bytes are text, kept when saving.
    pub encoding: crate::encoding::Encoding,
    /// The view's height when last drawn, to keep the caret in view as it shrinks.
    pub viewport_height: Option<f32>,
    /// Markdown shown as it reads (⌘⇧V) instead of its source, or an SVG drawn.
    pub reading: bool,
    /// The SVG drawn (and its size in points), for the revision and screen scale it's of.
    svg_image: Option<(u64, f32, Option<crate::svg_image::Drawn>)>,
    /// Drawing it again for a newer text, in the background, and for which.
    svg_task: Option<(u64, f32, Task<()>)>,
    /// The parsed document for the preview, and the revision it's of.
    #[allow(clippy::type_complexity)]
    pub(crate) markdown: Option<(u64, Rc<Vec<(usize, crate::markdown::view::Block)>>)>,
    /// The source line the preview last scrolled to, following the other side.
    /// A notebook (`.ipynb`) written in as its cells' text: its JSON as last read from disk
    /// or written, which the cells go back into on saving (see `crate::notebook`).
    pub(crate) notebook: Option<String>,
    followed_line: Option<usize>,
    /// The preview was scrolled by hand: its source beside it follows (once).
    preview_scrolled: bool,
    /// The preview's links as last drawn (each one's block and address), and the one the
    /// keys are on.
    preview_links: Vec<(usize, String)>,
    preview_link: Option<usize>,
    pub(crate) reading_scroll: gpui::ScrollHandle,
    /// The merge conflicts in the text, and the revision they were found at.
    conflicts: std::cell::RefCell<(u64, std::rc::Rc<[Conflict]>)>,
    /// A big file's conflicts, being looked for in the background as it opens.
    finding_conflicts: Option<Task<()>>,
    /// The buffer revision and byte range `spans` cover.
    spans_for: Option<(u64, Range<usize>)>,
    /// `problems()` for a (diagnostics version, buffer revision).
    #[allow(clippy::type_complexity)]
    problems_cache: std::cell::RefCell<Option<((u64, u64), std::rc::Rc<Vec<intel::Problem>>)>>,
    /// The caret's column in a CSV (see `data_column`), for this text and caret.
    data_column_cache: std::cell::RefCell<DataColumnCache>,
    pinned: std::cell::RefCell<intel::Pinned>,
    /// The main cursor: the one the view follows. Any others are in `extra`.
    pub selection: Selection,
    goal_column: Option<usize>,
    pub extra: Vec<Cursor>,
    batch: Option<cursors::Batch>,
    /// Vim's mode and what's pending, when its keys are in use.
    vim: vim::Vim,
    /// A word typed over, and the other places the old one stands (see `repeat_edit`).
    repeat: Option<repeat_edit::Repeat>,
    /// The edit under way is in that word.
    repeat_follows: bool,
    /// The edit under way is the change made at one of those places.
    repeating: bool,
    _vim_keys: Subscription,
    /// The word ⌘D picked from a bare caret: its occurrences must be whole words too.
    word_pick: Option<Range<usize>>,
    occurrence_whole_word: bool,
    pub marked: Option<Range<usize>>,
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    /// The last edit, for grouping undo steps: its kind, when, and where the caret ended.
    last_edit: Option<(EditKind, Instant, usize)>,
    pub scroll: Scroll,
    pub caret: CaretMotion,
    /// Last caret move or edit. The caret stays solid until it has been idle a moment.
    pub last_activity: Instant,
    wake_task: Option<Task<()>>,
    pub layout: Option<Layout>,
    /// Which screen rows each line takes; kept up to date when drawing.
    pub wrap: crate::wrap::WrapMap,
    pub autoscroll: bool,
    /// Set by the mouse: bring the caret into view without the keyboard's margin, so a
    /// click near an edge doesn't scroll the text under the pointer.
    pub reveal_only: bool,
    /// The next scroll to the caret puts its line in the middle (⌃L).
    pub center_once: bool,
    /// Lines pinned at the top, coloured without a grammar: for a (revision, line).
    pinned_spans: Vec<((u64, usize), Vec<Span>)>,
    /// The tag pair outlined, for a (revision, caret).
    #[allow(clippy::type_complexity)]
    tag_pair_seen: Option<((u64, usize), Option<[Range<usize>; 2]>)>,
    dragging: Option<DragUnit>,
    /// Where dragged text would land, shown as a caret while it's dragged.
    pub drop_at: Option<usize>,
    pub font_size: Pixels,
    /// A line's height as a multiple of the font size (the "Line spacing" setting).
    line_spacing: f32,
    /// The words in a prose file, for the revision counted.
    words: std::cell::Cell<Option<(u64, usize)>>,
    /// The selection's words, for the revision and selection (start, end) they were counted at.
    selected_words: std::cell::Cell<Option<(u64, usize, usize, usize)>>,
    /// Which lines are in Markdown fences, as of a version of the text (for spelling).
    fences: std::cell::RefCell<Option<(u64, Vec<bool>)>>,
    /// Whether linked files exist, and since when that's known (for broken links).
    link_targets: std::cell::RefCell<std::collections::HashMap<PathBuf, (bool, Instant)>>,
    /// The `#anchors` the headings make, as of a version of the text.
    anchors: std::cell::RefCell<Option<(u64, Vec<String>)>>,
    /// The words changed in the changes shown, for the version, blocks and lines they were
    /// worked out for (see `word_changes`).
    #[allow(clippy::type_complexity)]
    word_changes:
        std::cell::RefCell<Option<((u64, Vec<(usize, usize)>, Range<usize>), std::rc::Rc<review::WordChanges>)>>,
    pub search: Option<SearchState>,
    /// Find looks only here (bytes, as of a revision of the text): the lines selected when
    /// the find bar opened. It follows edits, Replace All's own included.
    find_scope: Option<(Range<usize>, u64)>,
    /// Where the scope was at each version of the text, so an undo (which brings an
    /// earlier version back whole) brings its scope back too.
    find_scope_at: Vec<(u64, Range<usize>)>,
    find_bar: Option<Entity<FindBar>>,
    /// Reused by Find Next when the find bar is closed, and to prefill it.
    last_query: SearchQuery,
    lsp: Option<Entity<LspStore>>,
    lsp_version: i32,
    /// The buffer revision the language server has.
    lsp_revision: u64,
    /// A second copy of a file open on both sides: it leaves talking to the language
    /// server to the first, so the server doesn't hear every change twice.
    pub lsp_follower: bool,
    lsp_subscription: Option<Subscription>,
    pub hover: Option<HoverCard>,
    hover_word: Option<Range<usize>>,
    hover_task: Option<Task<()>>,
    hover_close_task: Option<Task<()>>,
    mouse_in_card: bool,
    /// Opened from the keyboard (or as a notice): the mouse doesn't close it.
    hover_from_keyboard: bool,
    /// Typing with Alt held (e.g. Alt+arrows) hides the card until Alt is released.
    hover_suppressed: bool,
    /// Where the caret was after the last ⌃K, so another adds to what was cut.
    killed_at: Option<(u64, usize)>,
    /// A tag's name and its pair's, edited together.
    linked: Option<tags::LinkedTag>,
    alt_held: bool,
    /// Cmd on macOS, Ctrl elsewhere: held to make words clickable for go to definition.
    secondary_held: bool,
    /// The word underlined as a link while Cmd/Ctrl is held.
    pub link_word: Option<Range<usize>>,
    pub(crate) mouse_position: Option<Point<Pixels>>,
    definition_task: Option<Task<()>>,
    /// While dragging the scrollbar: where on the thumb it was grabbed.
    scrollbar_drag: Option<Pixels>,
    pub completion: Option<CompletionMenu>,
    completion_task: Option<Task<()>>,
    /// ⌘.'s list of quick fixes.
    fix_menu: Option<fixes::FixMenu>,
    /// Type hints from the language server.
    hints: hints::Hints,
    lenses: lens::Lenses,
    /// What the language server says each name is, to colour it.
    meaning: meaning::Meaning,
    /// The brackets in colour (see `brackets`), for the buffer revision they're of.
    brackets: std::cell::RefCell<Option<(u64, std::rc::Rc<Vec<Span>>)>>,
    /// Asking for a header's source (or the other way round).
    counterpart_task: Option<Task<()>>,
    /// Other uses of the symbol at the caret.
    symbol_marks: marks::SymbolMarks,
    /// Lines (from 0) where the debugger should stop; they move with edits.
    pub breakpoints: Vec<usize>,
    /// How the tests on these lines did, from the Tests view: (line, 0 running, 1 passed,
    /// 2 failed). A dot in the gutter each.
    pub test_marks: Vec<(usize, u8)>,
    /// Breakpoints that only stop when something holds: (line, condition).
    pub breakpoint_conditions: Vec<(usize, String)>,
    breakpoints_revision: u64,
    /// Lines (from 0) marked to come back to; they move with edits.
    pub bookmarks: Vec<usize>,
    bookmarks_revision: u64,
    /// The field a breakpoint's condition is being typed in.
    editing_condition: Option<breakpoints::ConditionEdit>,
    /// The line the debugger stopped on, while it's stopped in this file.
    pub execution_line: Option<usize>,
    /// While stopped: values of the variables the lines above name, shown faintly at
    /// their end (line, text).
    pub inline_values: Vec<(usize, String)>,
    /// While stopped in this file: the call's variables, for the info card (⌥ over a name).
    pub debug_locals: Vec<(String, String)>,
    /// The snippet being filled in, if any.
    snippet: Option<snippet::Session>,
    /// Cursors as they were before each one was added, for ⌘U.
    cursor_history: Vec<(Selection, Vec<Cursor>)>,
    /// ⌃⇧⌘→'s steps, to shrink back through.
    expansions: structure::Expansions,
    fixes_task: Option<Task<()>>,
    /// Parameter hints while typing a call.
    signature: signature::Signature,
    folds: fold::Folds,
    /// The file as last committed, to mark changed lines in the gutter.
    git_base: Option<std::sync::Arc<str>>,
    /// The mouse is over a changed line's mark in the gutter (a click opens the change), or
    /// a color's square (a click picks another).
    over_change_mark: bool,
    /// A color being picked in the Mac's color panel.
    color_pick: Option<color_pick::ColorPick>,
    /// The line just moved out for a word like `end` (see `outdent_word`).
    word_outdent: Option<commands::WordOutdent>,
    /// The language chosen for the file, over the one its name or first line says.
    chosen_language: Option<language_pick::Kind>,
    /// The language the first line says (`#!/bin/bash`), for a file whose name says none.
    first_line_language: Option<language_pick::Kind>,
    pub git_hunks: Vec<crate::git::Hunk>,
    git_base_task: Option<Task<()>>,
    /// Who last changed the caret's line, once it rests there.
    blame: Option<changes::Blame>,
    blame_task: Option<Task<()>>,
    git_diff_task: Option<Task<()>>,
    /// ⌘I: the field while it's open, a change until it's kept or undone, an answer.
    prompt: Option<assist::Prompting>,
    ai_change: Option<assist::Change>,
    /// The keys while the AI writes a change: on its "Writing…" bar (Esc stops it; nothing
    /// typed reaches the code it's rewriting).
    writing_focus: FocusHandle,
    /// An AI task's changes to this file, being reviewed.
    review: Option<review::Review>,
    note: Option<assist::Note>,
    /// Notes on this file's lines (`code_notes`), and one being written.
    line_notes: Vec<LineNote>,
    line_notes_revision: u64,
    note_draft: Option<notes::NoteDraft>,
    /// Conversations shown between the lines (a pull request's review comments).
    threads: Vec<assist::Thread>,
    /// The text's width the blocks drawn over it were last sized for.
    pub blocks_width: Option<Pixels>,
    /// A big file's first syntax tree, being made in the background, and how to stop it.
    parse_task: Option<Task<()>>,
    parse_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// …or wanted, once the file's first drawn.
    parse_wanted: bool,
    /// A very big file still being read: this is its stand-in.
    opening: Option<Opening>,
    /// With `NULL_TRACE`: when its file began opening, until it's first drawn.
    pub trace_opened: Option<(PathBuf, std::time::Instant)>,
    ghost: Option<ghost::Ghost>,
    ghost_task: Option<Task<()>>,
    ghost_cache: Vec<(String, Vec<String>)>,
    renaming: Option<refactor::Renaming>,
    format_task: Option<Task<()>>,
    /// What the whole file's formatting under way does once done: save, then close the tab
    /// (`:wq`). A second one started meanwhile takes these on, not drops them.
    format_after: (bool, bool),
    /// A search to run again once typing pauses, in a big file (see `search_after_edit`).
    search_task: Option<Task<()>>,
    /// Pasted code being formatted (Format on paste): apart, so it can't cancel a save's.
    paste_format_task: Option<Task<()>>,
    /// Rows between the lines for those, rebuilt as they change.
    pub blocks: Vec<Block>,
}

/// A file's text in brief: its length and a hash, enough to tell it again somewhere else.
pub type Fingerprint = (usize, u64);

/// (revision, caret) and the column found there with its name.
type DataColumnCache = Option<((u64, usize), Option<(usize, Option<String>)>)>;

/// A file's size and modification time.
type DiskStamp = (u64, std::time::SystemTime);

/// Whether the file can't be written by Null (its permissions, its owner, a read-only
/// disk): its tab shows a lock.
fn is_read_only(path: &Path) -> bool {
    // (A server's file: saving says so if it can't be written.)
    if crate::remote::is_remote(path) {
        return false;
    }
    // (Asked of the system on Unix: the owner and groups count, not only the mode bits.)
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
        // SAFETY: a NUL-ended path, read only for the call.
        path.exists() && unsafe { libc::access(c_path.as_ptr(), libc::W_OK) } != 0
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
    }
}

fn disk_stamp(path: &Path) -> Option<DiskStamp> {
    let meta = crate::project_fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// Whether `path` is a Jupyter notebook's, by its name.
/// How many changes (runs of lines) there are from `before` to `after`.
pub use review::{hunks, kept, undone};

/// A web page, which the browser shows (Preview in Browser).
pub fn is_web_page(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

fn is_notebook_path(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ipynb"))
}

pub fn fingerprint(text: &str) -> Fingerprint {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    (text.len(), hasher.finish())
}

/// A file this big has its longest line counted in bytes, and measured in the background
/// as it opens.
const BIG_FILE: usize = 4 * 1024 * 1024;

/// The longest line of `rope`, in bytes.
fn longest_in_bytes(rope: &ropey::Rope) -> usize {
    let (mut longest, mut current) = (0, 0);
    for chunk in rope.chunks() {
        let bytes = chunk.as_bytes();
        let mut start = 0;
        for end in memchr::memchr_iter(b'\n', bytes) {
            longest = longest.max(current + end - start);
            current = 0;
            start = end + 1;
        }
        current += bytes.len() - start;
    }
    longest.max(current)
}

/// A file read for opening (see `Editor::read_file`): what reading it gave, and its buffer
/// (with its cells, for a notebook, and its fingerprint) unless it isn't text.
pub struct ReadFile {
    path: PathBuf,
    read: std::io::Result<(String, crate::encoding::Encoding)>,
    made: Option<(Option<String>, Buffer, Fingerprint)>,
    /// How it opens when it isn't text, and its size, time and whether it can be written:
    /// asked as it's read (a server's file is asked of the network).
    preview: Option<crate::preview::Preview>,
    stamp: Option<DiskStamp>,
    read_only: bool,
}

/// A stand-in's file (see `Editor::stand_in`): its size, where it was asked to show
/// (line, column, and the line at the top when a session says), and unsaved text kept
/// from last time, to bring back once it's read.
pub struct Opening {
    pub bytes: u64,
    pub view: Option<(usize, usize, Option<usize>)>,
    pub unsaved: Option<String>,
}

/// Colours for a file, unless it's too big to colour as you type: a minified bundle's one
/// long line, or a file of many megabytes, is parsed again after every keystroke, which
/// took longer than the keystroke. Those show as plain text, as in other editors.
fn highlighter_for(language: Option<&'static languages::Language>, buffer: &Buffer) -> Option<Highlighter> {
    const MAX_COLOURED_LINE: usize = 20_000;
    const MAX_COLOURED_FILE: usize = 8 * 1024 * 1024;
    let language = language?;
    let rope = buffer.rope();
    if rope.len_bytes() > MAX_COLOURED_FILE || rope.lines().any(|l| l.len_bytes() > MAX_COLOURED_LINE) {
        return None;
    }
    Highlighter::new(language)
}

impl Editor {
    pub fn new(buffer: Buffer, path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        // A file whose name says nothing: its first line may (`#!/usr/bin/env python3`).
        let by_name = path.as_deref().and_then(language_pick::by_path);
        let first_line_language = if by_name.is_none() {
            language_pick::from_first_line(&buffer.rope().line(0).chars().take(200).collect::<String>())
        } else {
            None
        };
        let language = match by_name.or(first_line_language) {
            Some(language_pick::Kind::Grammar(l)) => Some(l),
            _ => None,
        };
        let highlighter = {
            let _step = crate::trace::step(|| "    highlighter made (its query, once a language)".into());
            highlighter_for(language, &buffer)
        };
        let language_name = by_name.or(first_line_language).map_or(language_pick::PLAIN, |k| k.name());
        let _style_step = crate::trace::step(|| "    indentation and line endings read".into());
        let style = crate::file_style::FileStyle::for_file(
            path.as_deref(),
            &buffer.slice(0..buffer.len_chars().min(200_000)),
            cx.global::<Settings>().indent_for(language_name),
        );
        drop(_style_step);
        let mut editor = Self {
            focus_handle: cx.focus_handle(),
            writing_focus: cx.focus_handle(),
            buffer,
            path,
            highlighter,
            style,
            spans: Vec::new(),
            spans_for: None,
            longest_line: std::cell::Cell::new((u64::MAX, 0)),
            measuring_longest: None,
            preview: None,
            pdf_view: None,
            untitled_name: None,
            binary: None,
            server_image: None,
            hex_scroll: gpui::UniformListScrollHandle::new(),
            missing: false,
            unborn: false,
            disk_changed: false,
            saving_by_itself: false,
            saving_as_is: false,
            on_disk: None,
            disk_stamp: None,
            read_only: false,
            view_only: false,
            encoding: Default::default(),
            viewport_height: None,
            reading: false,
            svg_image: None,
            svg_task: None,
            markdown: None,
            notebook: None,
            followed_line: None,
            preview_scrolled: false,
            preview_links: Vec::new(),
            preview_link: None,
            reading_scroll: gpui::ScrollHandle::new(),
            conflicts: std::cell::RefCell::new((u64::MAX, std::rc::Rc::from([]))),
            finding_conflicts: None,
            problems_cache: Default::default(),
            data_column_cache: Default::default(),
            pinned: Default::default(),
            selection: Selection::caret(0),
            goal_column: None,
            extra: Vec::new(),
            batch: None,
            vim: vim::Vim::default(),
            repeat: None,
            repeat_follows: false,
            repeating: false,
            _vim_keys: vim::listen(cx),
            word_pick: None,
            occurrence_whole_word: false,
            marked: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            last_edit: None,
            scroll: Scroll { y: 0., target_y: 0., x: 0., last_tick: None, swipe_sideways: None },
            caret: CaretMotion {
                from: Point::default(),
                to: Point::default(),
                started: Instant::now(),
                visual: Point::default(),
                placed: false,
            },
            last_activity: Instant::now(),
            wake_task: None,
            layout: None,
            wrap: Default::default(),
            autoscroll: false,
            reveal_only: false,
            center_once: false,
            tag_pair_seen: None,
            pinned_spans: Vec::new(),
            dragging: None,
            drop_at: None,
            font_size: px(cx.global::<Settings>().font_size),
            line_spacing: cx.global::<Settings>().line_spacing.factor(),
            words: Default::default(),
            selected_words: Default::default(),
            fences: Default::default(),
            link_targets: Default::default(),
            anchors: Default::default(),
            word_changes: Default::default(),
            search: None,
            find_scope: None,
            find_scope_at: Vec::new(),
            find_bar: None,
            last_query: SearchQuery::default(),
            lsp: None,
            lsp_version: 0,
            lsp_revision: 0,
            lsp_follower: false,
            lsp_subscription: None,
            hover: None,
            hover_word: None,
            hover_task: None,
            hover_close_task: None,
            mouse_in_card: false,
            hover_from_keyboard: false,
            hover_suppressed: false,
            linked: None,
            killed_at: None,
            alt_held: false,
            secondary_held: false,
            link_word: None,
            mouse_position: None,
            definition_task: None,
            scrollbar_drag: None,
            completion: None,
            completion_task: None,
            fix_menu: None,
            expansions: Default::default(),
            cursor_history: Vec::new(),
            snippet: None,
            test_marks: Vec::new(),
            breakpoints: Vec::new(),
            breakpoint_conditions: Vec::new(),
            breakpoints_revision: 0,
            bookmarks: Vec::new(),
            bookmarks_revision: 0,
            editing_condition: None,
            execution_line: None,
            inline_values: Vec::new(),
            debug_locals: Vec::new(),
            symbol_marks: Default::default(),
            hints: Default::default(),
            lenses: Default::default(),
            meaning: Default::default(),
            brackets: Default::default(),
            counterpart_task: None,
            fixes_task: None,
            signature: Default::default(),
            folds: Default::default(),
            git_base: None,
            over_change_mark: false,
            color_pick: None,
            word_outdent: None,
            chosen_language: None,
            first_line_language,
            git_hunks: Vec::new(),
            git_base_task: None,
            blame: None,
            blame_task: None,
            git_diff_task: None,
            prompt: None,
            ai_change: None,
            review: None,
            note: None,
            line_notes: Vec::new(),
            line_notes_revision: 0,
            note_draft: None,
            threads: Vec::new(),
            blocks_width: None,
            trace_opened: None,
            ghost: None,
            ghost_task: None,
            ghost_cache: Vec::new(),
            renaming: None,
            format_task: None,
            format_after: (false, false),
            search_task: None,
            paste_format_task: None,
            blocks: Vec::new(),
            parse_task: None,
            parse_cancel: None,
            parse_wanted: false,
            opening: None,
        };
        editor.start_colouring(cx);
        editor.rehighlight();
        editor
    }

    /// The text's revision: it changes with every edit (to tell an answer about older text).
    pub fn revision(&self) -> u64 {
        self.buffer.revision()
    }

    pub fn file_name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| self.untitled_name.clone())
            .unwrap_or_else(|| "Untitled".into())
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn language(&self) -> Option<&'static languages::Language> {
        match self.kind()? {
            language_pick::Kind::Grammar(language) => Some(language),
            _ => None,
        }
    }

    pub fn language_name(&self) -> &'static str {
        self.kind().map_or(language_pick::PLAIN, |k| k.name())
    }

    /// Zero-based line and column of the caret.
    pub fn caret_point(&self) -> (usize, usize) {
        self.buffer.point(self.selection.head)
    }

    /// Brings back unsaved text kept from last time: the whole text replaced, as one edit
    /// that can be undone, and the file unsaved.
    pub fn restore_unsaved(&mut self, text: &str, cx: &mut Context<Self>) {
        // (A stand-in: once the file's read. Put in the stand-in, it went with it.)
        if let Some(opening) = &mut self.opening {
            opening.unsaved = Some(text.to_string());
            return;
        }
        if self.buffer.to_string() == text {
            return;
        }
        let caret = self.caret_point();
        let all = 0..self.buffer.len_chars();
        self.edit(all, text, EditKind::Other, cx);
        self.set_caret_point(caret, cx);
    }

    /// Puts the caret at a line and column (kept within the text), and shows it.
    pub fn set_caret_point(&mut self, (line, column): (usize, usize), cx: &mut Context<Self>) {
        // (A stand-in: there, once the file's read.)
        if let Some(opening) = &mut self.opening {
            opening.view = Some((line, column, None));
            return;
        }
        let line = line.min(self.buffer.len_lines().saturating_sub(1));
        let column = column.min(self.buffer.line_len(line));
        self.single_cursor();
        self.selection = Selection::caret(self.buffer.offset(line, column));
        self.goal_column = None;
        self.touch(cx);
    }

    pub fn scrollbar_dragging(&self) -> bool {
        self.scrollbar_drag.is_some()
    }

    pub fn line_height(&self) -> Pixels {
        (self.font_size * self.line_spacing).round()
    }

    /// Call after every change to the text.
    /// Every cursor kept inside the text: an edit made without moving them (a change put
    /// back, a review's hunk undone at the end of the file) can leave one past its end.
    fn cursors_inside_text(&mut self) {
        let len = self.buffer.len_chars();
        let inside = |s: &mut Selection| {
            s.anchor = s.anchor.min(len);
            s.head = s.head.min(len);
        };
        inside(&mut self.selection);
        for cursor in &mut self.extra {
            inside(&mut cursor.selection);
        }
    }

    fn text_changed(&mut self, cx: &mut Context<Self>) {
        // Running once per cursor: catch up once at the end.
        if let Some(batch) = &mut self.batch {
            batch.changed = true;
            return;
        }
        self.cursors_inside_text();
        self.search_after_edit(cx);
        self.folds_after_edit(cx);
        self.ai_text_changed();
        self.repeat_after_edit();
        self.sync_lsp(cx);
        self.text_changed_for_git(cx);
        self.hints_after_edit();
        self.lenses_after_edit();
        self.meaning_after_edit();
        self.first_line_after_edit(cx);
        self.breakpoints_after_edit(cx);
        self.bookmarks_after_edit(cx);
        self.notes_after_edit(cx);
        // Cursors from before an edit aren't somewhere to go back to.
        self.cursor_history.clear();
        self.close_hover(cx);
        self.close_fixes(cx);
    }

    /// Escape: closes the find bar or clears search highlights, otherwise collapses the selection.
    fn escape(&mut self, _: &CloseFind, window: &mut Window, cx: &mut Context<Self>) {
        if self.hover.is_some() {
            self.close_hover(cx);
        } else if self.signature.card.is_some() {
            self.close_signature(cx);
        } else if !self.extra.is_empty() {
            self.single_cursor();
            cx.notify();
        } else if self.find_bar.is_some() || self.search.is_some() {
            self.close_find(window, cx);
        } else if !self.selection.is_empty() {
            self.selection = Selection::caret(self.selection.head);
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// Marks the caret as just used: it stops blinking and the view follows it.
    fn touch(&mut self, cx: &mut Context<Self>) {
        self.check_ghost();
        if self.hover_from_keyboard {
            self.close_hover(cx);
        }
        self.signature_after_move(cx);
        self.unfold_around_caret(cx);
        self.refresh_symbol_marks(cx);
        self.refresh_blame(cx);
        self.last_activity = Instant::now();
        self.autoscroll = true;
        // The caret moved by the keyboard (or an edit): the view follows it all the way, as
        // typewriter scrolling has it. A click sets `reveal_only` after this.
        self.reveal_only = false;
        cx.notify();
    }

    /// Repaints after `delay`, replacing any earlier request. Used for caret blinking.
    pub fn wake_after(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.wake_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        }));
    }

    // ---------- selection & movement ----------

    /// Types `text` at `at`, as the keyboard would (for tests elsewhere in the crate).
    #[cfg(test)]
    pub fn type_text_for_test(&mut self, at: usize, text: &str, cx: &mut Context<Self>) {
        self.edit(at..at, text, EditKind::Typing, cx);
    }

    /// All the text replaced with `text`, as typing would (for tests elsewhere in the crate).
    #[cfg(test)]
    pub fn set_text_for_test(&mut self, text: &str, cx: &mut Context<Self>) {
        let len = self.buffer.len_chars();
        self.edit(0..len, text, EditKind::Typing, cx);
    }

    /// An image from the clipboard saved next to this Markdown file as
    /// `pasted-2026-10-06-120312.png` (UTC), and a link to it in place of the selection.
    fn paste_image(&mut self, image: gpui::Image, cx: &mut Context<Self>) {
        use gpui::ImageFormat as F;
        let at = self.selection.head;
        let Some(dir) = self.path.as_deref().and_then(Path::parent).map(Path::to_path_buf) else {
            return self.show_notice(at, "Save the file first: the image goes next to it.".into(), cx);
        };
        let ext = match image.format {
            F::Png => "png",
            F::Jpeg => "jpg",
            F::Webp => "webp",
            F::Gif => "gif",
            F::Svg => "svg",
            F::Bmp => "bmp",
            F::Tiff => "tiff",
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let stamp = utc_stamp(now.as_secs());
        let Some(target) = (1..100)
            .map(|n| if n == 1 { format!("pasted-{stamp}.{ext}") } else { format!("pasted-{stamp}-{n}.{ext}") })
            .map(|name| dir.join(name))
            .find(|p| !crate::project_fs::exists(p))
        else {
            return;
        };
        if let Err(error) = crate::project_fs::write(&target, &image.bytes) {
            return self.show_notice(
                at,
                crate::i18n::t_with("Couldn't save the image: {error}", &[("error", &error.to_string())]),
                cx,
            );
        }
        let link = crate::markdown::view::link_to(&dir, &target);
        self.single_cursor();
        self.edit(self.selection.range(), &link, EditKind::Other, cx);
    }

    /// Toggle Task (⇧⌘X) in Markdown, on the caret's line or every selected one: a task
    /// ticked or unticked, a list item or a line made a task. Selected lines all tick, or all
    /// untick, as the first one goes.
    fn toggle_task(&mut self, _: &ToggleTask, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_markdown() {
            return;
        }
        let range = self.selection.range();
        let (first, _) = self.buffer.point(range.start);
        let (mut last, last_col) = self.buffer.point(range.end);
        if last > first && last_col == 0 {
            last -= 1;
        }
        let mut edits = Vec::new();
        let mut tick: Option<bool> = None;
        for line in first..=last {
            let text = self.buffer.line_text(line);
            // Code, and the fences around it, aren't tasks.
            if self.in_fence(line) || crate::markdown::view::fence_of(text.trim_start()).is_some() {
                continue;
            }
            let Some(mut new) = crate::markdown::view::task_toggled(&text) else { continue };
            // The first line says which way they all go.
            let ticked = |t: &str| crate::markdown::view::task_box(t).is_some_and(|b| t[b].contains(['x', 'X']));
            let wanted = *tick.get_or_insert(ticked(&new));
            if ticked(&new) != wanted
                && let Some(again) = crate::markdown::view::task_toggled(&new)
            {
                new = again;
            }
            if new != text {
                let start = self.buffer.line_to_char(line);
                edits.push((start..start + self.buffer.line_len(line), new));
            }
        }
        let selection = self.selection;
        let (line, col) = self.caret_point();
        let before = self.buffer.line_len(line);
        self.apply_char_edits(edits, cx);
        // The caret stays by its text; a selection stays on its lines.
        if selection.is_empty() {
            let grew = self.buffer.line_len(line) as isize - before as isize;
            let col = if col == 0 { 0 } else { (col as isize + grew).max(0) as usize };
            self.selection = Selection::caret(self.buffer.offset(line, col));
        } else {
            let start = self.buffer.line_to_char(first);
            let end = self.buffer.line_to_char(last) + self.buffer.line_len(last);
            self.selection = Selection { anchor: start, head: end };
        }
        cx.notify();
    }

    /// A box clicked in the preview: the `task`th of the `drawn` ones, ticked or unticked in
    /// the text. Left alone if the text doesn't show as many (it changed, or reads differently).
    fn tick_task(&mut self, task: usize, drawn: usize, cx: &mut Context<Self>) {
        let lines = crate::markdown::view::task_lines(&self.buffer.to_string());
        if lines.len() != drawn {
            return;
        }
        let Some(&line) = lines.get(task) else { return };
        let Some(ticked) = crate::markdown::view::toggle_task(&self.buffer.line_text(line)) else { return };
        let start = self.buffer.line_to_char(line);
        let end = start + self.buffer.line_len(line);
        let selection = self.selection;
        self.edit(start..end, &ticked, EditKind::Other, cx);
        // Reading, the caret stays where it was.
        self.selection = selection;
    }

    /// How many words a prose file has (counted again only after it changes); None for a
    /// file too big to count on every keystroke.
    pub fn word_count(&self) -> Option<usize> {
        let revision = self.buffer.revision();
        if let Some((counted, words)) = self.words.get()
            && counted == revision
        {
            return Some(words);
        }
        if self.buffer.rope().len_bytes() > WORD_COUNT_BYTES {
            return None;
        }
        let words = self.buffer.rope().chunks().fold((0, false), |(n, carried), chunk| count_words(chunk, n, carried));
        let words = words.0 + usize::from(words.1);
        self.words.set(Some((revision, words)));
        Some(words)
    }

    /// How many words are selected (counted again only when the text or the selection
    /// changes, from the text itself, not a copy); None for a selection too big to count.
    pub fn selected_words(&self) -> Option<usize> {
        let range = self.selection.range();
        let revision = self.buffer.revision();
        if let Some((r, start, end, words)) = self.selected_words.get()
            && (r, start, end) == (revision, range.start, range.end)
        {
            return Some(words);
        }
        let slice = self.buffer.rope().slice(range.clone());
        if slice.len_bytes() > WORD_COUNT_BYTES {
            return None;
        }
        let (n, carried) = slice.chunks().fold((0, false), |(n, carried), chunk| count_words(chunk, n, carried));
        let words = n + usize::from(carried);
        self.selected_words.set(Some((revision, range.start, range.end, words)));
        Some(words)
    }

    /// Text put in at char offset `at`, as one undo step, the caret after it.
    pub fn insert_at(&mut self, at: usize, text: &str, cx: &mut Context<Self>) {
        let at = at.min(self.buffer.len_chars());
        self.single_cursor();
        self.edit(at..at, text, EditKind::Other, cx);
    }

    /// Switches the file's line endings, converting every line break.
    /// The test the caret is in (or with `at_caret` false, the file's tests), as a command.
    pub fn test_run(&mut self, root: &std::path::Path, at_caret: bool) -> Option<crate::test_at::TestRun> {
        let path = self.path.clone()?;
        let language = self.language()?.name;
        let highlighter = self.highlighter.as_mut()?;
        highlighter.sync(&self.buffer);
        let tree = highlighter.tree()?.clone();
        let byte = at_caret.then(|| self.buffer.rope().char_to_byte(self.selection.head));
        crate::test_at::find(language, root, &path, &self.buffer.to_string(), &tree, byte)
    }

    /// The Rust test the caret is in, to debug.
    pub fn rust_test_at_caret(&mut self) -> Option<crate::test_at::RustTest> {
        let path = self.path.clone()?;
        if self.language()?.name != "Rust" {
            return None;
        }
        let highlighter = self.highlighter.as_mut()?;
        highlighter.sync(&self.buffer);
        let tree = highlighter.tree()?.clone();
        let byte = self.buffer.rope().char_to_byte(self.selection.head);
        crate::test_at::rust_test_at(&path, &self.buffer.to_string(), &tree, byte)
    }

    /// The text's size and the room between its lines, from the settings.
    pub fn set_text_size(&mut self, size: Pixels, spacing: f32, cx: &mut Context<Self>) {
        if size != self.font_size || spacing != self.line_spacing {
            self.font_size = size;
            self.line_spacing = spacing;
            self.caret.placed = false;
            self.touch(cx);
        }
    }
}

/// What a mouse drag selects by, set by the click that started it.
enum DragUnit {
    Char,
    /// The selection itself, pressed to be dragged elsewhere: its chars, where it was
    /// pressed (a click that doesn't drag puts the caret there), the text's version then (if
    /// the text changes under the drag, it's off), and whether it has left the selection.
    Move {
        range: Range<usize>,
        pressed: usize,
        version: u64,
        moved: bool,
    },
    /// ⌥⇧-drag: a box from this (line, column), a cursor on each line.
    Column(usize, usize),
    Word(Range<usize>),
    Line(Range<usize>),
}

/// A one-letter hint of what a suggestion is, in the color code uses for it.
/// The dot beside a suggestion: the color its kind has in code.
fn kind_color(kind: Option<lsp_types::CompletionItemKind>, theme: &Theme) -> gpui::Hsla {
    use crate::theme::Syntax;
    use lsp_types::CompletionItemKind as K;
    match kind {
        Some(K::FUNCTION | K::METHOD | K::CONSTRUCTOR) => theme.syntax(Syntax::Function),
        Some(K::STRUCT | K::CLASS | K::TYPE_PARAMETER | K::ENUM | K::ENUM_MEMBER | K::INTERFACE) => {
            theme.syntax(Syntax::Type)
        }
        Some(K::FIELD | K::PROPERTY) => theme.syntax(Syntax::Property),
        Some(K::CONSTANT) => theme.syntax(Syntax::Number),
        Some(K::MODULE | K::KEYWORD) => theme.syntax(Syntax::Keyword),
        _ => theme.faint,
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum CharClass {
    Word,
    Space,
    Punct,
    Newline,
}

/// The columns where each visible character (grapheme) starts, then the line's end.
fn grapheme_columns(text: &str) -> Vec<usize> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut columns = Vec::new();
    let mut col = 0;
    for g in text.graphemes(true) {
        columns.push(col);
        col += g.chars().count();
    }
    columns.push(col);
    columns
}

fn char_class(c: char) -> CharClass {
    if c == '\n' || c == '\r' {
        // Its own kind, so double-clicking spaces never reaches into the next line.
        CharClass::Newline
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else if c.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Punct
    }
}

fn indent_len(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Editor {}

/// How much of a file that isn't text the hex view reads.
const HEX_LIMIT: usize = 16 << 20;

/// Bytes on a row of the hex view.
const HEX_ROW: usize = 16;

/// Row `row` of `bytes` in hex: its offset ("0000a0f0"), its bytes in two groups of eight,
/// and the characters they are (ASCII; a dot for the rest).
fn hex_row(bytes: &[u8], row: usize, digits: usize) -> (String, String, String) {
    let start = row * HEX_ROW;
    let chunk = &bytes[start.min(bytes.len())..(start + HEX_ROW).min(bytes.len())];
    let mut hex = String::with_capacity(HEX_ROW * 3 + 1);
    for i in 0..HEX_ROW {
        if i == HEX_ROW / 2 {
            hex.push(' ');
        }
        match chunk.get(i) {
            Some(b) => hex.push_str(&format!("{b:02x} ")),
            None => hex.push_str("   "),
        }
    }
    let chars: String = chunk.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
    // (The last row padded as the others: its characters line up under theirs.)
    (format!("{start:0digits$x}"), hex, chars)
}

/// Prose files bigger than this don't show their word count.
const WORD_COUNT_BYTES: usize = 1 << 20;

/// Words in `text`: runs of non-space with a letter or digit in them (so `#`, `-` and `|`
/// in Markdown don't count). `n` and `in_word` carry the count over from the text before.
fn count_words(text: &str, mut n: usize, mut in_word: bool) -> (usize, bool) {
    for c in text.chars() {
        if c.is_whitespace() {
            n += usize::from(in_word);
            in_word = false;
        } else if c.is_alphanumeric() {
            in_word = true;
        }
    }
    (n, in_word)
}

/// The words in `text`.
#[cfg(test)]
pub fn words_in(text: &str) -> usize {
    let (n, in_word) = count_words(text, 0, false);
    n + usize::from(in_word)
}

/// `[words](address)` when `selected` is some words on one line and `pasted` a single web
/// address (and the words aren't an address themselves). ⌥⇧⌘V pastes the address as it is.
fn markdown_link(selected: &str, pasted: &str) -> Option<String> {
    let is_address =
        |t: &str| (t.starts_with("https://") || t.starts_with("http://")) && !t.contains(char::is_whitespace);
    let words = selected.trim();
    (is_address(pasted) && !words.is_empty() && !words.contains('\n') && !is_address(words)).then(|| {
        // Spaces around the words stay outside the link.
        let before = &selected[..selected.len() - selected.trim_start().len()];
        let after = &selected[selected.trim_end().len()..];
        format!("{before}[{words}]({pasted}){after}")
    })
}

/// A moment as `2026-10-06-120312`, in UTC (seconds since 1970).
fn utc_stamp(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970 to a date (Howard Hinnant's civil_from_days).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}-{:02}{:02}{:02}", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// A picture on a server, read from there: gpui draws pictures from this computer's files,
/// so it's given the bytes (an SVG drawn here, as a local one is).
fn server_image(path: &std::path::Path) -> Option<gpui::ImageSource> {
    let bytes = crate::project_fs::read(path).ok()?;
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    let format = match extension.as_str() {
        "svg" => {
            let (image, _) = crate::svg_image::draw(&bytes, 2., None)?;
            return Some(gpui::ImageSource::Render(image));
        }
        "png" => gpui::ImageFormat::Png,
        "jpg" | "jpeg" => gpui::ImageFormat::Jpeg,
        "gif" => gpui::ImageFormat::Gif,
        "webp" => gpui::ImageFormat::Webp,
        "bmp" => gpui::ImageFormat::Bmp,
        "tif" | "tiff" => gpui::ImageFormat::Tiff,
        _ => return None,
    };
    Some(gpui::ImageSource::Image(std::sync::Arc::new(gpui::Image::from_bytes(format, bytes))))
}
