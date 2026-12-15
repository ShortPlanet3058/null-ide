//! The floating search box, in a few kinds that each do one thing:
//!
//! - Files (⌘P): go to a file, the recent ones first.
//! - Quick (⌘K): the settings changed all the time, changed right in the list
//!   (switches, ←→ on choices), and every command once you type.
//! - Line (⌃G): go to a line.

mod choosing;
mod drawing;
mod files;
mod render;
mod rows;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use files::list_files;
use files::*;
pub(crate) use files::{files_listed, list_files_in, list_files_soon};

use crate::fonts::CodeFont;
use crate::fuzzy;
use crate::settings::Settings;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, ThemeName};
use crate::ui;
use crate::ui::px;
use gpui::{
    Action, AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    HighlightStyle, KeyBinding, KeyContext, MouseMoveEvent, ScrollHandle, SharedString, StyledText, Subscription,
    Window, actions, div, prelude::*, relative,
};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

actions!(palette, [SelectNext, SelectPrevious, Confirm, ConfirmAside, Dismiss, AdjustLeft, AdjustRight, ForgetProject]);

/// Registered after the text field's keys: on a choice row, ←→ change the choice
/// instead of moving the caret (the query is empty there anyway).
pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Palette");
    let adjusting = Some("(Palette && adjusting) > TextInput");
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, ctx),
        KeyBinding::new("ctrl-n", SelectNext, ctx),
        KeyBinding::new("up", SelectPrevious, ctx),
        KeyBinding::new("ctrl-p", SelectPrevious, ctx),
        KeyBinding::new("enter", Confirm, ctx),
        KeyBinding::new("secondary-enter", ConfirmAside, ctx),
        KeyBinding::new("escape", Dismiss, ctx),
        KeyBinding::new("left", AdjustLeft, adjusting),
        KeyBinding::new("right", AdjustRight, adjusting),
        // In the recent projects, ⌘⌫ takes the one picked off the list.
        KeyBinding::new("secondary-backspace", ForgetProject, Some("(Palette && projects) > TextInput")),
    ]);
}

const ROW_HEIGHT: f32 = ui::ROW_LG;
const LIST_HEIGHT: f32 = 380.;
const MAX_RESULTS: usize = 100;
/// ⌘P with nothing typed shows this many recent files.
const MAX_RECENT: usize = 6;
/// ...or, before anything was opened, this many of the project's files.
const MAX_STARTER_FILES: usize = 8;
/// Large projects are walked up to this many files.
const MAX_FILES: usize = 50_000;
const APPEAR: Duration = Duration::from_millis(140);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteKind {
    Files,
    Quick,
    Line,
    /// Places in the code: where a symbol is used, or the problems found.
    Locations,
    /// A task for the AI, typed in one line.
    Task,
    /// The git branches, to switch to one or start a new one.
    Branch,
    /// The project's tasks, to run one in the terminal (or a command typed).
    Run,
    /// Projects opened lately, to open one.
    Projects,
    /// Vim's command line (:w, :q, :42, :%s/a/b/g).
    Ex,
    /// Every command, listed with nothing typed (the menu bar's place off the Mac).
    Commands,
    /// Everything Null can do, grouped by what it's for (see `features`).
    Features,
    /// The open tabs, last used first (their paths in `recent_files`).
    Tabs,
    /// A path typed, for when the system has no file dialog to show (Linux without a
    /// desktop portal): what's in the folder typed so far, listed.
    Path(PathFor),
    /// A server to open a folder on, as ssh takes it (`me@box`): those in `~/.ssh/config`
    /// and those used before, listed.
    Server,
}

/// What a typed path is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathFor {
    /// A folder, as the project in this window.
    Folder,
    /// A folder, in a window of its own.
    NewWindow,
    /// A folder, beside those in this window.
    AddFolder,
    /// A file (or a folder) to open.
    File,
    /// A program to debug.
    Program,
}

impl PathFor {
    fn files_too(self) -> bool {
        matches!(self, PathFor::File | PathFor::Program)
    }
}

/// What the folder `typed` points into holds, starting with what was typed so far: its
/// folders (and files, with `files_too`), the typed folder itself first when it is one.
/// `~` is the home folder; a path that isn't absolute is from it.
pub fn path_candidates(typed: &str, home: &Path, files_too: bool) -> Vec<PathBuf> {
    let typed = typed.trim();
    let expand = |t: &str| -> PathBuf {
        if crate::remote::is_remote(Path::new(t)) {
            PathBuf::from(t)
        } else if t.is_empty() || t == "~" {
            home.to_path_buf()
        } else if let Some(rest) = t.strip_prefix("~/").or_else(|| t.strip_prefix("~\\")) {
            home.join(rest)
        } else if Path::new(t).is_absolute() {
            PathBuf::from(t)
        } else {
            home.join(t)
        }
    };
    // Split as typed (a path would drop a last `.`, typed to see hidden folders).
    let (folder, start) = match typed.rfind(['/', '\\']) {
        Some(i) => (&typed[..=i], &typed[i + 1..]),
        None if typed == "~" => ("~", ""),
        None => ("", typed),
    };
    let dir = expand(folder);
    let start = start.to_lowercase();
    let expanded = expand(typed);
    let into = start.is_empty();
    let mut found: Vec<(bool, bool, String, PathBuf)> = crate::project_fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .filter_map(|(path, meta)| {
            let is_dir = meta.is_dir();
            if !is_dir && !files_too {
                return None;
            }
            let name = path.file_name()?.to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            // (Hidden ones only once a dot is typed.)
            if lower.starts_with('.') && !start.starts_with('.') {
                return None;
            }
            let begins = lower.starts_with(&start);
            (begins || (!start.is_empty() && lower.contains(&start))).then_some((!begins, !is_dir, lower, path))
        })
        .collect();
    found.sort();
    let mut paths: Vec<PathBuf> = found.into_iter().map(|(.., p)| p).take(60).collect();
    if !into && start != "." && start != ".." && crate::project_fs::is_dir(&expanded) {
        paths.retain(|p| *p != expanded);
        paths.insert(0, expanded);
    }
    paths
}

/// The lines added and removed a file change shows when it isn't text (no lines).
pub const NOT_TEXT: usize = usize::MAX;

/// What a place in the list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationKind {
    Reference,
    Error,
    Warning,
    /// A definition, with the word that defines it (`fn`, `class`...).
    Symbol(&'static str),
    /// A file an AI task changed, with the lines added and removed.
    FileChange(crate::ai::task::ChangeKind, usize, usize),
    /// A commit in a file's history: its subject, then (after a tab) who and when.
    Commit,
    /// A notice shown lately: what it said, then (after a tab) when.
    Notice,
}

/// A place in the code, with the text to show for it.
#[derive(Clone, Debug)]
pub struct Location {
    pub path: PathBuf,
    pub position: lsp_types::Position,
    /// The line's code for a reference, the message for a problem.
    pub text: String,
    pub kind: LocationKind,
}

impl PaletteKind {
    fn placeholder(self) -> &'static str {
        match self {
            PaletteKind::Files => "Go to file",
            PaletteKind::Quick => "Quick settings and commands",
            PaletteKind::Line => "Go to line",
            PaletteKind::Locations => "Filter",
            PaletteKind::Task => "Describe the task",
            PaletteKind::Branch => "Switch to a branch, or name a new one",
            PaletteKind::Run => "Run a task, or type a command",
            PaletteKind::Projects => "Open a recent project",
            PaletteKind::Ex => ":",
            PaletteKind::Commands => "Commands",
            PaletteKind::Features => "Everything Null can do: type to find",
            PaletteKind::Tabs => "Open tabs",
            PaletteKind::Path(f) if f.files_too() => "A file's path: ~/code/app/main.rs",
            PaletteKind::Path(_) => "A folder's path: ~/code/app",
            PaletteKind::Server => "A server, as for ssh: me@example.com",
        }
    }
}

/// Where a command is listed, shown beside it when searching.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    File,
    Git,
    Edit,
    Lines,
    Cursors,
    Go,
    View,
    Appearance,
    Ai,
    App,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::File,
        Category::Git,
        Category::Edit,
        Category::Lines,
        Category::Cursors,
        Category::Go,
        Category::View,
        Category::Appearance,
        Category::Ai,
        Category::App,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::File => "File",
            Category::Git => "Git",
            Category::Edit => "Edit",
            Category::Lines => "Lines",
            Category::Cursors => "Cursors",
            Category::Go => "Go",
            Category::View => "View",
            Category::Appearance => "Appearance",
            Category::Ai => "AI",
            Category::App => "Null",
        }
    }
}

pub struct Command {
    pub category: Category,
    /// Its name, in the interface's language.
    pub label: SharedString,
    /// Its English name, when shown in another language: typed, it finds it too.
    pub english: Option<SharedString>,
    pub action: Box<dyn Action>,
    /// The shortcut, formatted for display.
    pub keys: Option<String>,
}

/// The settings in ⌘K, changed without leaving the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quick {
    Theme,
    TextSize,
    LineSpacing,
    Wrap,
    Sidebar,
    Terminal,
    Suggestions,
    Fade,
    Ai,
    AllSettings,
}

impl Quick {
    const ALL: [Quick; 10] = [
        Quick::Theme,
        Quick::TextSize,
        Quick::LineSpacing,
        Quick::Wrap,
        Quick::Sidebar,
        Quick::Terminal,
        Quick::Suggestions,
        Quick::Fade,
        Quick::Ai,
        Quick::AllSettings,
    ];

    fn label(self) -> &'static str {
        match self {
            Quick::Theme => "Theme",
            Quick::TextSize => "Text size",
            Quick::LineSpacing => "Line spacing",
            Quick::Wrap => "Wrap lines",
            Quick::Sidebar => "Sidebar",
            Quick::Terminal => "Terminal",
            Quick::Suggestions => "Suggestions while typing",
            Quick::Fade => "Fade bars while typing",
            Quick::Ai => "AI",
            Quick::AllSettings => "All settings",
        }
    }

    /// What Enter (or a click) does; for choices, the next one.
    fn action(self, settings: &Settings) -> Box<dyn Action> {
        use crate::workspace::*;
        match self {
            Quick::Theme => theme_action(next_theme(settings.theme, 1)),
            Quick::TextSize => Box::new(IncreaseFontSize),
            Quick::LineSpacing => spacing_action(settings.line_spacing.step(1)),
            Quick::Wrap => Box::new(crate::menus::ToggleWordWrap),
            Quick::Sidebar => Box::new(ToggleSidebar),
            Quick::Terminal => Box::new(ToggleTerminal),
            Quick::Suggestions => Box::new(ToggleAutocomplete),
            Quick::Fade => Box::new(crate::menus::ToggleFadeWhileTyping),
            Quick::Ai => Box::new(ToggleAi),
            Quick::AllSettings => Box::new(OpenSettings),
        }
    }

    fn is_choice(self) -> bool {
        matches!(self, Quick::Theme | Quick::TextSize | Quick::LineSpacing)
    }
}

const THEMES: [ThemeName; 7] = ThemeName::ALL;

fn next_theme(current: ThemeName, step: isize) -> ThemeName {
    let i = THEMES.iter().position(|t| *t == current).unwrap_or(0) as isize;
    THEMES[(i + step).rem_euclid(THEMES.len() as isize) as usize]
}

fn theme_action(theme: ThemeName) -> Box<dyn Action> {
    crate::workspace::theme_action(theme)
}

/// Commands that a quick setting already covers, left out of ⌘K's search.
/// The quick setting that stands in for a command in ⌘K, if one does.
fn quick_for(name: &str) -> Option<Quick> {
    Some(match name.rsplit("::").next().unwrap_or(name) {
        "ToggleWordWrap" => Quick::Wrap,
        "ToggleSidebar" => Quick::Sidebar,
        "ToggleTerminal" => Quick::Terminal,
        "ToggleAutocomplete" => Quick::Suggestions,
        "ToggleFadeWhileTyping" => Quick::Fade,
        "ToggleAi" => Quick::Ai,
        "UseNullTheme" | "UseAshTheme" | "UseMidnightTheme" | "UseMossTheme" | "UseContrastTheme" | "UsePaperTheme"
        | "UseDuneTheme" => Quick::Theme,
        "IncreaseFontSize" | "DecreaseFontSize" => Quick::TextSize,
        "CompactLineSpacing" | "NormalLineSpacing" | "RelaxedLineSpacing" => Quick::LineSpacing,
        "OpenSettings" => Quick::AllSettings,
        _ => return None,
    })
}

/// Whether the action picks one value of its quick setting (a theme, a line spacing).
fn picks_a_value(name: &str) -> bool {
    let name = name.rsplit("::").next().unwrap_or(name);
    (name.starts_with("Use") && name.ends_with("Theme")) || name.ends_with("LineSpacing")
}

/// What the palette starts with.
pub struct PaletteOptions {
    pub kind: PaletteKind,
    pub commands: Vec<Command>,
    /// The window's folders: its files listed from them all.
    pub roots: crate::roots::ProjectRoots,
    /// Files opened lately, most recent first (the current one left out).
    pub recent_files: Vec<PathBuf>,
    /// Names of the actions run lately, most recent first; they rank higher.
    pub recent_commands: Vec<&'static str>,
    /// Lines in the current file, for going to a line.
    pub line_count: Option<usize>,
    pub terminal_open: bool,
    /// The current file is prose (Markdown, text): Wrap shows its own setting.
    pub prose_here: bool,
    /// The current file's language: its own settings (wrap, suggestions) are shown.
    pub language_here: &'static str,
    /// For a list of places: what it is ("Problems", "References to x") and the places.
    pub title: Option<String>,
    pub locations: Vec<Location>,
    pub branches: Vec<crate::git::Branch>,
    pub tasks: Vec<crate::tasks::ProjectTask>,
    pub projects: Vec<PathBuf>,
    /// ⌘K with nothing typed: the open file's name and what can be done with it (action
    /// names, best first), listed under the quick settings.
    pub for_this_file: Option<(String, Vec<&'static str>)>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct FileEntry {
    path: PathBuf,
    pub(crate) relative: String,
    /// Byte offset where the file name starts in `relative`.
    name_start: usize,
}

impl FileEntry {
    /// As shown and searched: inside its folder (with that folder's name first when the
    /// window has several).
    fn new(path: PathBuf, roots: &crate::roots::ProjectRoots) -> Self {
        let relative = roots.display(&path);
        let name_start = relative.rfind(['/', '\\']).map_or(0, |i| i + 1);
        Self { path, relative, name_start }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Command(usize),
    File(usize),
    RecentFile(usize),
    Quick(Quick),
    /// ":42" typed in ⌘P.
    Line(usize),
    Location(usize),
    Branch(usize),
    /// Start a branch named after what's typed.
    NewBranch,
    /// ⌘K: what's typed, looked for in Settings (a setting not among the quick ones).
    SearchSettings,
    RunTask(usize),
    Project(usize),
    /// Run what's typed, as a command.
    RunTyped,
    Server(usize),
    /// Connect to what's typed, as a server.
    ServerTyped,
    /// One of everything Null can do (`features::ALL`).
    Feature(usize),
    /// ⌘P: a file of the name typed, which no file has yet: made (named, saved later).
    NewFile,
}

struct Row {
    item: Item,
    highlights: Vec<usize>,
    /// Commands found by searching show their category beside them.
    show_category: bool,
    /// A heading over it, starting a part of the list ("For README.md", "Git").
    heading: Option<SharedString>,
    /// A line over it, setting it apart from what's above.
    separated: bool,
}

pub enum PaletteEvent {
    Dismissed,
    OpenFile(PathBuf),
    /// Run a command and close.
    Run(Box<dyn Action>),
    /// Change a setting and stay open, so its effect shows at once.
    Apply(Box<dyn Action>),
    GoToLine(usize),
    /// `@` typed in the files: the open file's symbols, filtered by what follows it.
    SymbolsHere(String),
    OpenLocation(PathBuf, lsp_types::Position),
    /// The keyboard is on a place in the open file: show it, without going there yet.
    Preview(PathBuf, lsp_types::Position),
    /// Start an AI task with this description.
    StartTask(String),
    /// A Vim command typed after `:`.
    Ex(String),
    SwitchBranch(crate::git::Branch),
    /// Start a branch with this name, here.
    CreateBranch(String),
    /// Run this command in the terminal; the task it is, if one (its name).
    RunCommand(String, Option<String>),
    /// Open this folder as the project.
    OpenProject(PathBuf),
    /// Open this folder in a window of its own.
    OpenProjectInNewWindow(PathBuf),
    /// ⌘P: a new file of this name, nothing written until it's saved.
    CreateFile(PathBuf),
    /// Settings opened, looking for this.
    SearchSettings(String),
    /// A path typed (no file dialog on this system), and what it's for.
    PathChosen(PathFor, PathBuf),
    /// A server to open a folder on.
    ServerChosen(String),
}

pub struct Palette {
    kind: PaletteKind,
    input: Entity<TextInput>,
    commands: Vec<Command>,
    files: Vec<FileEntry>,
    files_loaded: bool,
    recent_files: Vec<FileEntry>,
    recent_commands: Vec<&'static str>,
    /// Whether AI can answer: its switch is listed only then (nothing AI while it's off).
    ai_ready: bool,
    line_count: Option<usize>,
    terminal_open: bool,
    prose_here: bool,
    language_here: &'static str,
    title: Option<String>,
    locations: Vec<Location>,
    branches: Vec<crate::git::Branch>,
    tasks: Vec<crate::tasks::ProjectTask>,
    projects: Vec<PathBuf>,
    /// The servers offered, for a folder on one.
    servers: Vec<String>,
    /// The open file's name and what can be done with it (⌘K, nothing typed).
    for_this_file: Option<(String, Vec<&'static str>)>,
    /// Symbols of the open file: their line is enough, and moving through them shows each.
    in_file: bool,
    roots: crate::roots::ProjectRoots,
    rows: Vec<Row>,
    selected: usize,
    /// Where the pointer was when the keyboard last moved the selection.
    pointer_anchor: Option<gpui::Point<gpui::Pixels>>,
    scroll: ScrollHandle,
    opened_at: Instant,
    query: String,
    _subscription: Subscription,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(options: PaletteOptions, cx: &mut Context<Self>) -> Self {
        let kind = options.kind;
        // One-line entries keep their own placeholder; their title is the line under them.
        let placeholder = match kind {
            PaletteKind::Task => crate::i18n::t(kind.placeholder()).to_string(),
            _ => options.title.clone().unwrap_or_else(|| crate::i18n::t(kind.placeholder()).to_string()),
        };
        // A task can take several lines (⇧↵).
        let input = cx.new(|cx| {
            let input = TextInput::new(placeholder, cx);
            if kind == PaletteKind::Task { input.multiline() } else { input }
        });
        let subscription = cx.subscribe(&input, |this, _, TextInputEvent::Changed, cx| this.update_rows(cx));
        // The project's files as last listed, at once; listed again meanwhile (on a big
        // project that took 1.4 s), and the rows updated if they've changed.
        let mut listed = None;
        if kind == PaletteKind::Files {
            let roots = options.roots.clone();
            let hide = cx.global::<crate::settings::Settings>().hidden_paths();
            let key = (roots.all().to_vec(), hide.clone());
            listed =
                LISTED.lock().ok().and_then(|last| last.as_ref().filter(|(k, _)| *k == key).map(|(_, f)| f.clone()));
            cx.spawn(async move |this, cx| {
                let files = cx.background_executor().spawn(async move { list_files_in(&roots, &hide) }).await;
                if let Ok(mut last) = LISTED.lock() {
                    *last = Some((key, files.clone()));
                }
                this.update(cx, |this, cx| {
                    let changed = !this.files_loaded || this.files != files;
                    // The row picked stays picked (an ↵ on its way opens what was chosen).
                    let picked = match this.selected_item() {
                        Some(Item::File(i)) => this.files.get(i).map(|f| f.path.clone()),
                        _ => None,
                    };
                    this.files = files;
                    this.files_loaded = true;
                    if changed {
                        this.update_rows(cx);
                        let again = picked.and_then(|path| {
                            this.rows.iter().position(|r| matches!(r.item, Item::File(i) if this.files[i].path == path))
                        });
                        if let Some(ix) = again.filter(|&ix| ix > 0) {
                            this.select(ix, cx);
                        }
                    }
                })
                .ok();
            })
            .detach();
        }
        let recent_files = options
            .recent_files
            .into_iter()
            .filter(|p| crate::remote::is_remote(p) || p.is_file())
            .take(if kind == PaletteKind::Tabs { usize::MAX } else { MAX_RECENT })
            .map(|p| FileEntry::new(p, &options.roots))
            .collect();
        let mut palette = Self {
            kind,
            input,
            commands: options.commands,
            files_loaded: listed.is_some(),
            files: listed.unwrap_or_default(),
            recent_files,
            recent_commands: options.recent_commands,
            ai_ready: cx.global::<crate::settings::Settings>().ai.ready(),
            line_count: options.line_count,
            terminal_open: options.terminal_open,
            prose_here: options.prose_here,
            language_here: options.language_here,
            title: options.title,
            in_file: matches!(options.locations.first(), Some(l) if matches!(l.kind, LocationKind::Symbol(_)))
                && options.locations.iter().all(|l| Some(&l.path) == options.locations.first().map(|f| &f.path)),
            locations: options.locations,
            branches: options.branches,
            tasks: options.tasks,
            projects: options.projects,
            servers: if kind == PaletteKind::Server { crate::remote::hosts_to_offer() } else { Vec::new() },
            for_this_file: options.for_this_file,
            roots: options.roots.clone(),
            rows: Vec::new(),
            selected: 0,
            pointer_anchor: None,
            scroll: ScrollHandle::new(),
            opened_at: Instant::now(),
            query: String::new(),
            _subscription: subscription,
        };
        palette.update_rows(cx);
        palette
    }

    /// Types `query` into the field, as if the person had.
    /// Opens on these commands (`language: `), the caret after them: typing narrows them.
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_text_caret_at_end(query, cx));
    }

    pub fn kind(&self) -> PaletteKind {
        self.kind
    }

    /// The workspace says when a quick setting it applied changed something only it knows.
    pub fn set_terminal_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.terminal_open = open;
        cx.notify();
    }

    fn update_rows(&mut self, cx: &mut Context<Self>) {
        self.query = self.input.read(cx).text().trim().to_string();
        let query = self.query.clone();
        self.rows.clear();
        match self.kind {
            // A hidden extra, as `:42` is: `@` lists the open file's symbols instead (with a
            // file open; `@scope/pkg` is a path).
            PaletteKind::Files if query.starts_with('@') && self.line_count.is_some() && !query.contains('/') => {
                cx.emit(PaletteEvent::SymbolsHere(query[1..].to_string()));
            }
            PaletteKind::Files => {
                let (name, place) = split_place(&query);
                let name = self.inside_project(&name);
                self.file_rows(&name);
                // A name no file has: made, last (not with a place: that's for one there).
                if place.is_none() && self.title.is_none() && self.files_loaded && self.could_create(&name) {
                    self.push(Item::NewFile, Vec::new(), false);
                }
            }
            PaletteKind::Quick => self.quick_rows(&query),
            // Nothing typed: every command, as listed; typed, as ⌘K finds them.
            PaletteKind::Commands if query.is_empty() => {
                for i in 0..self.commands.len() {
                    self.push(Item::Command(i), Vec::new(), false);
                }
            }
            PaletteKind::Commands => self.quick_rows(&query),
            PaletteKind::Features => self.feature_rows(&query),
            PaletteKind::Tabs => {
                for i in 0..self.recent_files.len() {
                    match fuzzy::score(&self.recent_files[i].relative, &query) {
                        _ if query.is_empty() => self.push(Item::RecentFile(i), Vec::new(), false),
                        Some((_, highlights)) => self.push(Item::RecentFile(i), highlights, false),
                        None => {}
                    }
                }
            }
            PaletteKind::Line | PaletteKind::Task | PaletteKind::Ex => {}
            PaletteKind::Locations => self.location_rows(&query),
            PaletteKind::Branch => self.branch_rows(&query),
            PaletteKind::Run => self.task_rows(&query),
            PaletteKind::Projects => self.project_rows(&query),
            PaletteKind::Path(f) => {
                let home = crate::tools::home_dir().unwrap_or_default();
                self.projects = path_candidates(&query, &home, f.files_too());
                for i in 0..self.projects.len() {
                    self.push(Item::Project(i), Vec::new(), false);
                }
            }
            PaletteKind::Server => {
                let typed = query.trim().to_lowercase();
                if !typed.is_empty() && !self.servers.iter().any(|s| s.to_lowercase() == typed) {
                    self.push(Item::ServerTyped, Vec::new(), false);
                }
                for i in 0..self.servers.len() {
                    let name = self.servers[i].to_lowercase();
                    if let Some(at) = name.find(&typed) {
                        self.push(Item::Server(i), (at..at + typed.len()).collect(), false);
                    }
                }
            }
        }
        self.selected = 0;
        // ↵ goes somewhere: past the branch you're on.
        if let (Some(Row { item: Item::Branch(i), .. }), true) = (self.rows.first(), self.rows.len() > 1)
            && self.branches[*i].current
        {
            self.selected = 1;
        }
        self.scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        self.preview(cx);
        cx.notify();
    }

    /// Shows the chosen symbol of the open file in the editor behind.
    fn preview(&self, cx: &mut Context<Self>) {
        if let (true, Some(Row { item: Item::Location(i), .. })) = (self.in_file, self.rows.get(self.selected)) {
            let location = &self.locations[*i];
            cx.emit(PaletteEvent::Preview(location.path.clone(), location.position));
        }
    }

    fn push(&mut self, item: Item, highlights: Vec<usize>, show_category: bool) {
        self.rows.push(Row { item, highlights, show_category, heading: None, separated: false });
    }

    fn push_under(&mut self, item: Item, heading: Option<SharedString>, separated: bool) {
        self.rows.push(Row { item, highlights: Vec::new(), show_category: false, heading, separated });
    }

    /// What's typed in the field.
    #[cfg(test)]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The places listed, as their text reads.
    #[cfg(test)]
    pub fn location_texts(&self) -> Vec<String> {
        self.locations.iter().map(|l| l.text.clone()).collect()
    }
}

/// The project's files as ⌘P last listed them (its folders, the `hide` setting then).
type Listed = ((Vec<PathBuf>, Vec<String>), Vec<FileEntry>);
static LISTED: std::sync::Mutex<Option<Listed>> = std::sync::Mutex::new(None);

/// The shortcut for `action` with the current keymap, formatted, whatever has focus
/// (asking the window only knows the keys of what's focused). The last binding added wins,
/// as a keymap preset's do over the defaults. A lone Esc (the way back out of a preview,
/// say) is the shortcut only when there's no other.
pub fn shortcut(action: &dyn Action, cx: &App) -> Option<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let bindings: Vec<&KeyBinding> = keymap.bindings_for_action(action).collect();
    let lone_escape = |b: &&KeyBinding| matches!(b.keystrokes(), [stroke] if stroke.key() == "escape" && !stroke.modifiers().modified());
    bindings.iter().rev().find(|b| !lone_escape(b)).or(bindings.last()).map(|b| format_keys(b))
}

/// Formats a shortcut the way the platform shows them: ⌘⇧] on macOS, Ctrl+Shift+] elsewhere.
pub fn format_keys(binding: &KeyBinding) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|stroke| {
            let m = stroke.modifiers();
            let mac = cfg!(target_os = "macos");
            let key = match stroke.key() {
                // (The Mac's symbols there; names elsewhere, as their keyboards say.)
                "enter" if mac => "↵".to_string(),
                "tab" if mac => "⇥".to_string(),
                "backspace" if mac => "⌫".to_string(),
                "enter" => "Enter".to_string(),
                "tab" => "Tab".to_string(),
                "backspace" => "Backspace".to_string(),
                "escape" => "Esc".to_string(),
                "pageup" => "PgUp".to_string(),
                "pagedown" => "PgDn".to_string(),
                "up" => "↑".to_string(),
                "down" => "↓".to_string(),
                "left" => "←".to_string(),
                "right" => "→".to_string(),
                // (Linux's names for an AZERTY's keys.)
                "eacute" => "É".to_string(),
                "egrave" => "È".to_string(),
                "ccedilla" => "Ç".to_string(),
                "agrave" => "À".to_string(),
                "ugrave" => "Ù".to_string(),
                "section" => "§".to_string(),
                key if key.chars().count() == 1 => key.to_uppercase(),
                key => key[..1].to_uppercase() + &key[1..],
            };
            if cfg!(target_os = "macos") {
                let mut s = String::new();
                for (on, symbol) in [(m.control, "⌃"), (m.alt, "⌥"), (m.shift, "⇧"), (m.platform, "⌘")] {
                    if on {
                        s.push_str(symbol);
                    }
                }
                s + &key
            } else {
                let mut parts: Vec<&str> = Vec::new();
                for (on, name) in [
                    (m.control, "Ctrl"),
                    (m.alt, "Alt"),
                    (m.shift, "Shift"),
                    (m.platform, if cfg!(windows) { "Win" } else { "Super" }),
                ] {
                    if on {
                        parts.push(name);
                    }
                }
                parts.push(&key);
                parts.join("+")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Focusable for Palette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

/// Other words a command is looked for by, that its name doesn't have.
fn also_called(action: &str) -> Option<&'static str> {
    Some(match action {
        "workspace::MoveTabRight" => "split right",
        "workspace::MoveTabLeft" => "split left",
        "workspace::MoveTabDown" => "split down",
        "workspace::MoveTabUp" => "split up",
        "workspace::OpenOnOtherSide" => "split",
        // (Named Show/Hide now; VS Code's name still finds them.)
        "workspace::ToggleSidebar" => "toggle sidebar",
        "workspace::ToggleTerminal" => "toggle terminal",
        _ => return None,
    })
}
