//! The floating search box, in a few kinds that each do one thing:
//!
//! - Files (⌘P): go to a file, the recent ones first.
//! - Quick (⌘K): the settings changed all the time, changed right in the list
//!   (switches, ←→ on choices), and every command once you type.
//! - Line (⌃G): go to a line.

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

    /// Everything Null can do: in groups with nothing typed, the best matches when typing.
    fn feature_rows(&mut self, query: &str) {
        let features = crate::features::ALL;
        if query.is_empty() {
            let mut last = "";
            for (i, f) in features.iter().enumerate() {
                let heading = (f.group != last).then(|| crate::i18n::t(f.group));
                last = f.group;
                self.push_under(Item::Feature(i), heading, false);
            }
            return;
        }
        let mut found: Vec<(i32, usize, Vec<usize>)> = features
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                // (In the interface's language; its English name finds it too.)
                if let Some((score, highlights)) = fuzzy::score(&crate::i18n::t(f.label), query) {
                    return Some((score + 10, i, highlights));
                }
                if let Some((score, _)) = fuzzy::score(f.label, query) {
                    return Some((score + 5, i, Vec::new()));
                }
                // Its words or its group find it too ("browser", "git").
                let words = format!("{} {} {} {}", f.group, f.hint, crate::i18n::t(f.group), crate::i18n::t(f.hint));
                fuzzy::score(&words, query).map(|(score, _)| (score - 10, i, Vec::new()))
            })
            .collect();
        found.sort_by_key(|(score, ..)| std::cmp::Reverse(*score));
        for (_, i, highlights) in found.into_iter().take(MAX_RESULTS) {
            self.push(Item::Feature(i), highlights, true);
        }
    }

    /// Places matching what's typed, by their text or their file.
    fn location_rows(&mut self, query: &str) {
        if matches!(self.locations.first(), Some(l) if matches!(l.kind, LocationKind::Symbol(_))) {
            return self.symbol_rows(query);
        }
        // A task's changed files, then what to do with all of them.
        if matches!(self.locations.first(), Some(l) if matches!(l.kind, LocationKind::FileChange(..))) {
            for i in 0..self.locations.len() {
                if query.is_empty() || fuzzy::score(&self.locations[i].text, query).is_some() {
                    let highlights = fuzzy::score(&self.locations[i].text, query).map(|(_, h)| h).unwrap_or_default();
                    self.push(Item::Location(i), highlights, false);
                }
            }
            for i in 0..self.commands.len() {
                if query.is_empty() || fuzzy::score(&self.commands[i].label, query).is_some() {
                    self.push(Item::Command(i), Vec::new(), false);
                }
            }
            return;
        }
        // The first few hundred (typing narrows them): each row is laid out on every frame.
        const SHOWN_PLACES: usize = 500;
        for i in 0..self.locations.len() {
            if self.rows.len() >= SHOWN_PLACES {
                break;
            }
            if query.is_empty() {
                self.push(Item::Location(i), Vec::new(), false);
                continue;
            }
            let location = &self.locations[i];
            let file = self.roots.display(&location.path);
            if fuzzy::score(&format!("{} {file}", location.text), query).is_some() {
                let highlights = fuzzy::score(&location.text, query).map(|(_, h)| h).unwrap_or_default();
                self.push(Item::Location(i), highlights, false);
            }
        }
    }

    /// Branches matching what's typed, most recent first; then, unless one has that exact
    /// name, starting a new one with it.
    fn branch_rows(&mut self, query: &str) {
        let mut found: Vec<(i32, usize, Vec<usize>)> = self
            .branches
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                // Before typing, the current branch leads, to say where you are.
                if query.is_empty() {
                    return Some((b.current as i32, i, Vec::new()));
                }
                fuzzy::score(&b.name, query).map(|(score, h)| (score, i, h))
            })
            .collect();
        found.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
        for (_, i, highlights) in found {
            self.push(Item::Branch(i), highlights, false);
        }
        let name = crate::git::branch_name(query);
        // Not when a branch has that name already, here or on a remote (switching makes it here).
        let taken = |b: &crate::git::Branch| {
            let short = if b.remote { b.name.split_once('/').map_or(b.name.as_str(), |(_, s)| s) } else { &b.name };
            short == name
        };
        if !name.is_empty() && !self.branches.iter().any(taken) {
            self.push(Item::NewBranch, Vec::new(), false);
        }
    }

    /// Tasks matching what's typed (in order before typing: the last run first); then,
    /// unless a task is exactly that, running what's typed.
    fn task_rows(&mut self, query: &str) {
        let mut found: Vec<(i32, usize, Vec<usize>)> = self
            .tasks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                if query.is_empty() {
                    return Some((0, i, Vec::new()));
                }
                fuzzy::score(&t.label, query).map(|(score, h)| (score, i, h))
            })
            .collect();
        found.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
        for (_, i, highlights) in found {
            self.push(Item::RunTask(i), highlights, false);
        }
        if !query.is_empty() && !self.tasks.iter().any(|t| t.command == query) {
            self.push(Item::RunTyped, Vec::new(), false);
        }
    }

    /// Recent projects matching what's typed, by name or path; the most recent first.
    fn project_rows(&mut self, query: &str) {
        let mut found: Vec<(i32, usize, Vec<usize>)> = self
            .projects
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                if query.is_empty() {
                    return Some((0, i, Vec::new()));
                }
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                // A match in the name counts more than one across the path.
                fuzzy::score(&name, query)
                    .map(|(s, h)| (s + 10, i, h))
                    .or_else(|| fuzzy::score(&p.display().to_string(), query).map(|(s, _)| (s, i, Vec::new())))
            })
            .collect();
        found.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
        for (_, i, highlights) in found {
            self.push(Item::Project(i), highlights, false);
        }
    }

    /// Symbols by name: in file order before typing, best match first after.
    fn symbol_rows(&mut self, query: &str) {
        const SHOWN: usize = 300;
        if query.is_empty() {
            // A whole project's worth is too many to scroll: it starts with what's typed.
            if self.in_file {
                for i in 0..self.locations.len().min(SHOWN) {
                    self.push(Item::Location(i), Vec::new(), false);
                }
            }
            return;
        }
        let mut found: Vec<(i32, usize, Vec<usize>)> = self
            .locations
            .iter()
            .enumerate()
            .filter_map(|(i, l)| fuzzy::score(&l.text, query).map(|(score, h)| (score, i, h)))
            .collect();
        found.sort_by_key(|(score, i, _)| (std::cmp::Reverse(*score), *i));
        for (_, i, highlights) in found.into_iter().take(SHOWN) {
            self.push(Item::Location(i), highlights, false);
        }
    }

    /// Whether a "Create …" row is listed (tests).
    #[cfg(test)]
    pub fn offers_to_create(&self) -> bool {
        self.rows.iter().any(|r| r.item == Item::NewFile)
    }

    /// A path pasted whole, inside one of the folders, as ⌘P lists it (`src/a.rs`).
    fn inside_project(&self, name: &str) -> String {
        let path = Path::new(name);
        match path.is_absolute() && self.roots.contains(path) {
            true => self.roots.display(path),
            false => name.to_string(),
        }
    }

    /// Whether `name` (as typed in ⌘P) could be a new file: a file's name (an extension, or
    /// in a folder), no file listed already, and nothing in the way on disk.
    fn could_create(&self, name: &str) -> bool {
        let name = name.trim();
        let last = name.rsplit(['/', '\\']).next().unwrap_or("");
        let looks_like_a_file = last.contains('.') || name.contains('/');
        looks_like_a_file
            && !name.ends_with(['/', '\\'])
            && !self.files.iter().any(|f| f.relative == name)
            && crate::fs_ops::check_name(name, true).is_ok()
            && !crate::project_fs::exists(&self.typed_path(name))
    }

    /// Where a name typed in ⌘P is: whole if it's a whole path, in the folder it starts with
    /// when the window has several (`api/src/x.rs`), else in the first.
    fn typed_path(&self, name: &str) -> PathBuf {
        let path = Path::new(name.trim());
        if path.is_absolute() {
            return path.to_path_buf();
        }
        if self.roots.several() {
            let mut parts = path.components();
            if let Some(first) = parts.next() {
                let first = first.as_os_str().to_string_lossy();
                if let Some(root) = self.roots.all().iter().find(|r| self.roots.label(r) == first) {
                    return root.join(parts.as_path());
                }
            }
        }
        self.roots.primary().join(path)
    }

    fn file_rows(&mut self, query: &str) {
        // A hidden extra for those who know it: ":42" goes to line 42.
        if let Some(line) = query.strip_prefix(':').and_then(|n| n.trim().parse().ok()) {
            return self.push(Item::Line(line), Vec::new(), false);
        }
        if query.is_empty() {
            if self.recent_files.is_empty() {
                for i in 0..self.files.len().min(MAX_STARTER_FILES) {
                    self.push(Item::File(i), Vec::new(), false);
                }
            } else {
                for i in 0..self.recent_files.len() {
                    self.push(Item::RecentFile(i), Vec::new(), false);
                }
            }
            return;
        }
        let recent: HashSet<PathBuf> = self.recent_files.iter().map(|f| f.path.clone()).collect();
        let mut found = rank_files(&self.files, query, &recent);
        // Only those shown sorted (the best first), not every match.
        if found.len() > MAX_RESULTS {
            found.select_nth_unstable_by_key(MAX_RESULTS, |(score, i, _)| sort_key(*score, &self.files[*i], *i));
            found.truncate(MAX_RESULTS);
        }
        found.sort_by_key(|(score, i, _)| sort_key(*score, &self.files[*i], *i));
        for (_, i, highlights) in found.into_iter().take(MAX_RESULTS) {
            self.push(Item::File(i), highlights, false);
        }
    }

    fn quick_rows(&mut self, query: &str) {
        let ai_ready = self.ai_ready;
        let listed = move |q: &Quick| *q != Quick::Ai || ai_ready;
        if query.is_empty() {
            for quick in Quick::ALL.into_iter().filter(listed).filter(|q| *q != Quick::AllSettings) {
                self.push(Item::Quick(quick), Vec::new(), false);
            }
            // What can be done with the open file, under its name.
            if let Some((name, actions)) = self.for_this_file.clone() {
                let mut heading =
                    Some(SharedString::from(crate::i18n::t_with("For {name}", &[("name", &name.to_string())])));
                for action in actions.iter().take(4) {
                    if let Some(i) = self.commands.iter().position(|c| c.action.name() == *action) {
                        self.push_under(Item::Command(i), heading.take(), false);
                    }
                }
            }
            // And the way into everything else.
            if let Some(i) = self.commands.iter().position(|c| c.action.name() == "workspace::ShowFeatures") {
                self.push_under(Item::Command(i), None, true);
            }
            self.push(Item::Quick(Quick::AllSettings), Vec::new(), false);
            return;
        }
        let typed = query.trim().to_lowercase();
        // What's typed names a category ("git"): its commands before others whose name has
        // the letters only strewn across it ("Go to Last Edit"), which then go below them.
        let names_a_category = typed.len() >= 3
            && !typed.contains(char::is_whitespace)
            && Category::ALL.iter().any(|k| k.label().to_lowercase().starts_with(&typed));
        let below = |highlights: &[usize]| {
            let strewn = highlights.windows(2).any(|w| w[1] != w[0] + 1);
            if names_a_category && strewn { 30 } else { 0 }
        };
        // Quick settings and commands in one list, best match first.
        let mut found: Vec<(i32, Item, Vec<usize>)> = Quick::ALL
            .into_iter()
            .filter(listed)
            .filter_map(|q| {
                // (In the interface's language; its English name finds it too.)
                fuzzy::score(&crate::i18n::t(q.label()), query)
                    .map(|(s, h)| (s + 8 - below(&h), Item::Quick(q), h))
                    .or_else(|| fuzzy::score(q.label(), query).map(|(s, _)| (s + 4, Item::Quick(q), Vec::new())))
            })
            .collect();
        for (i, c) in self.commands.iter().enumerate() {
            // A command a quick setting stands in for: its own name finds that setting
            // ("toggle sidebar" finds Sidebar), shown once.
            // (One that picks a value, typed by that value's name — "paper" — is listed as
            // itself: Enter on the row would only step to the next theme.)
            let names_its_value = picks_a_value(c.action.name())
                && Quick::ALL
                    .iter()
                    .all(|q| quick_for(c.action.name()) != Some(*q) || fuzzy::score(q.label(), query).is_none());
            if let Some(quick) = quick_for(c.action.name()).filter(listed).filter(|_| !names_its_value) {
                let also = || also_called(c.action.name()).and_then(|words| fuzzy::score(words, query));
                if let Some((score, _)) = fuzzy::score(&c.label, query).or_else(also) {
                    match found.iter_mut().find(|(_, item, _)| *item == Item::Quick(quick)) {
                        Some(entry) => entry.0 = entry.0.max(score + 8),
                        None => found.push((score + 8, Item::Quick(quick), Vec::new())),
                    }
                }
                continue;
            }
            let recent = self.recent_commands.iter().position(|&n| n == c.action.name());
            // (One "Language: …" a language: below the rest, or "go" and "r" find only them.)
            let lower = if c.label.starts_with("Language: ") { 25 } else { 0 };
            let boost = recent.map_or(0, |r| 12 - r.min(12) as i32) - lower;
            if let Some((score, highlights)) = fuzzy::score(&c.label, query) {
                found.push((score + boost + 5 - below(&highlights), Item::Command(i), highlights));
                continue;
            }
            // In another language, its English name finds it too (without marks on the words shown).
            if let Some((score, _)) = c.english.as_ref().and_then(|e| fuzzy::score(e, query)) {
                found.push((score + boost, Item::Command(i), Vec::new()));
                continue;
            }
            // The category counts too, so "lines dup" finds "Duplicate Line", and "lines"
            // lists them all (with a space between, or the category's name alone: one word's
            // letters strewn across both would find most anything).
            let prefix = format!("{} ", c.category.label());
            let names_category = typed.len() >= 3 && c.category.label().to_lowercase().starts_with(&typed);
            if (typed.contains(char::is_whitespace) || names_category)
                && let Some((score, highlights)) = fuzzy::score(&format!("{prefix}{}", c.label), query)
            {
                // (Below what its own name finds: "file" lists Go to File before the rest of
                // the File commands.)
                let highlights = highlights.into_iter().filter_map(|b| b.checked_sub(prefix.len())).collect();
                found.push((score + boost - 20, Item::Command(i), highlights));
                continue;
            }
            // Or what it's also called ("split" for moving a tab to the other side).
            if let Some((score, _)) = also_called(c.action.name()).and_then(|words| fuzzy::score(words, query)) {
                found.push((score + boost, Item::Command(i), Vec::new()));
            }
        }
        found.sort_by_key(|(score, _, _)| std::cmp::Reverse(*score));
        for (_, item, highlights) in found.into_iter().take(MAX_RESULTS) {
            self.push(item, highlights, true);
        }
        // Every setting can be found from here: the rest are in Settings.
        self.push(Item::SearchSettings, Vec::new(), false);
    }

    fn selected_item(&self) -> Option<Item> {
        self.rows.get(self.selected).map(|r| r.item)
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.pointer_anchor = None;
        if ix < self.rows.len() && ix != self.selected {
            self.selected = ix;
            self.scroll.scroll_to_item(ix);
            self.preview(cx);
            cx.notify();
        }
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.select((self.selected + 1) % self.rows.len(), cx);
        }
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.select((self.selected + self.rows.len() - 1) % self.rows.len(), cx);
        }
    }

    fn adjust(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(Item::Quick(quick)) = self.selected_item() {
            self.adjust_quick(quick, step, cx);
        }
    }

    /// A quick setting stepped one way (`step` −1) or the other (+1): by ← → on its row, or a
    /// click on its arrows.
    fn adjust_quick(&mut self, quick: Quick, step: isize, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>();
        let action: Box<dyn Action> = match quick {
            Quick::Theme => theme_action(next_theme(settings.theme, step)),
            Quick::TextSize if step > 0 => Box::new(crate::workspace::IncreaseFontSize),
            Quick::TextSize => Box::new(crate::workspace::DecreaseFontSize),
            Quick::LineSpacing => crate::workspace::spacing_action(settings.line_spacing.step(step)),
            _ => return,
        };
        cx.emit(PaletteEvent::Apply(action));
    }

    fn adjust_left(&mut self, _: &AdjustLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.adjust(-1, cx);
    }

    fn adjust_right(&mut self, _: &AdjustRight, _: &mut Window, cx: &mut Context<Self>) {
        self.adjust(1, cx);
    }

    /// ⌘⌫ in the recent projects: with something typed, as in any field; with nothing
    /// typed, the project picked leaves the list (the folder itself stays where it is).
    fn forget_project(&mut self, _: &ForgetProject, _: &mut Window, cx: &mut Context<Self>) {
        if !self.query.is_empty() {
            return cx.propagate();
        }
        let Some(Item::Project(i)) = self.selected_item() else { return };
        let project = self.projects.remove(i);
        crate::session::forget_project(&project);
        let selected = self.selected;
        self.update_rows(cx);
        self.selected = selected.min(self.rows.len().saturating_sub(1));
        cx.notify();
    }

    /// ⌘↵: a recent project in a window of its own; anything else as ↵ does.
    fn confirm_aside(&mut self, _: &ConfirmAside, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Item::Project(i)) = self.selected_item() {
            return cx.emit(PaletteEvent::OpenProjectInNewWindow(self.projects[i].clone()));
        }
        self.confirm_at(self.selected, cx);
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

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        self.confirm_at(self.selected, cx);
    }

    fn line_target(&self) -> Option<usize> {
        self.query.parse().ok().filter(|&n| n > 0)
    }

    fn confirm_at(&mut self, ix: usize, cx: &mut Context<Self>) {
        match self.kind {
            PaletteKind::Line => {
                if let Some(line) = self.line_target() {
                    cx.emit(PaletteEvent::GoToLine(line));
                }
                return;
            }
            PaletteKind::Task => {
                if !self.query.is_empty() {
                    cx.emit(PaletteEvent::StartTask(self.query.clone()));
                }
                return;
            }
            PaletteKind::Ex => {
                cx.emit(PaletteEvent::Ex(self.query.clone()));
                return;
            }
            PaletteKind::Files
            | PaletteKind::Quick
            | PaletteKind::Commands
            | PaletteKind::Features
            | PaletteKind::Tabs
            | PaletteKind::Locations
            | PaletteKind::Branch
            | PaletteKind::Run
            | PaletteKind::Projects => {}
            PaletteKind::Server => {
                let chosen = match self.rows.get(ix).map(|r| r.item) {
                    Some(Item::Server(i)) => Some(self.servers[i].clone()),
                    Some(Item::ServerTyped) => Some(self.query.trim().to_string()),
                    _ => None,
                };
                if let Some(host) = chosen.filter(|h| !h.is_empty()) {
                    cx.emit(PaletteEvent::ServerChosen(host));
                }
                return;
            }
            PaletteKind::Path(f) => {
                let chosen = match self.rows.get(ix).map(|r| r.item) {
                    Some(Item::Project(i)) => Some(self.projects[i].clone()),
                    _ => None,
                };
                if let Some(path) = chosen {
                    cx.emit(PaletteEvent::PathChosen(f, path));
                }
                return;
            }
        }
        let Some(item) = self.rows.get(ix).map(|r| r.item) else { return };
        match item {
            Item::Command(i) => cx.emit(PaletteEvent::Run(self.commands[i].action.boxed_clone())),
            Item::File(_) | Item::RecentFile(_) => {
                let path = match item {
                    Item::File(i) => self.files[i].path.clone(),
                    Item::RecentFile(i) => self.recent_files[i].path.clone(),
                    _ => unreachable!(),
                };
                // Gone since the files were listed (renamed, deleted, another branch): not
                // opened as a new empty file; the list without it.
                // (On a server: asked there; the Mac's disk would never have it.)
                if let Item::File(i) = item
                    && !crate::project_fs::exists(&path)
                {
                    self.files.remove(i);
                    return self.update_rows(cx);
                }
                // "name:42" (or "name:42:7") opens it there.
                match split_place(&self.query).1 {
                    Some((line, column)) => cx.emit(PaletteEvent::OpenLocation(
                        path,
                        lsp_types::Position { line: line - 1, character: column.saturating_sub(1) },
                    )),
                    None => cx.emit(PaletteEvent::OpenFile(path)),
                }
            }
            Item::Line(line) => cx.emit(PaletteEvent::GoToLine(line)),
            // A notice: what it said, copied.
            Item::Location(i) if self.locations[i].kind == LocationKind::Notice => {
                let said = self.locations[i].text.split('\t').next().unwrap_or("").to_string();
                crate::system_clipboard::write(cx, gpui::ClipboardItem::new_string(said));
                cx.emit(PaletteEvent::Dismissed)
            }
            Item::Location(i) => {
                let location = &self.locations[i];
                cx.emit(PaletteEvent::OpenLocation(location.path.clone(), location.position))
            }
            Item::Quick(Quick::AllSettings) => {
                cx.emit(PaletteEvent::Run(Quick::AllSettings.action(cx.global::<Settings>())))
            }
            Item::Quick(quick) => cx.emit(PaletteEvent::Apply(quick.action(cx.global::<Settings>()))),
            Item::Branch(i) if self.branches[i].current => cx.emit(PaletteEvent::Dismissed),
            Item::Branch(i) => cx.emit(PaletteEvent::SwitchBranch(self.branches[i].clone())),
            Item::NewBranch => cx.emit(PaletteEvent::CreateBranch(crate::git::branch_name(&self.query))),
            Item::NewFile => {
                let name = self.inside_project(&split_place(&self.query).0);
                cx.emit(PaletteEvent::CreateFile(self.typed_path(&name)))
            }
            Item::SearchSettings => cx.emit(PaletteEvent::SearchSettings(self.query.clone())),
            Item::Feature(i) => cx.emit(PaletteEvent::Run((crate::features::ALL[i].action)())),
            Item::RunTask(i) => {
                let task = &self.tasks[i];
                cx.emit(PaletteEvent::RunCommand(task.command.clone(), Some(task.label.clone())))
            }
            Item::Project(i) => cx.emit(PaletteEvent::OpenProject(self.projects[i].clone())),
            Item::RunTyped => cx.emit(PaletteEvent::RunCommand(self.query.clone(), None)),
            // (Confirmed above, for the servers' list.)
            Item::Server(_) | Item::ServerTyped => {}
        }
    }

    fn dismiss(&mut self, _: &Dismiss, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(PaletteEvent::Dismissed);
    }

    /// The control at the right of a quick setting, showing its current value.
    fn quick_control(&self, quick: Quick, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // Its arrows (or − +) step it, as ← → do; a click there isn't a click on the row.
        let step = |label: &'static str, by: isize, cx: &mut Context<Self>| {
            let theme = cx.global::<Theme>();
            div()
                .id(SharedString::from(format!("quick-{}-{by}", quick.label())))
                .cursor_pointer()
                .child(ui::key_cap(label, theme))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.adjust_quick(quick, by, cx);
                }))
        };
        let (less, more) = match quick {
            Quick::TextSize => (Some(step("−", -1, cx)), Some(step("+", 1, cx))),
            Quick::Theme | Quick::LineSpacing => (Some(step("←", -1, cx)), Some(step("→", 1, cx))),
            _ => (None, None),
        };
        let theme = cx.global::<Theme>();
        let settings = cx.global::<Settings>();
        let keys = |action: &dyn Action| {
            window.highest_precedence_binding_for_action(action).map(|b| format_keys(&b)).map(|k| ui::key_cap(k, theme))
        };
        let switch = |on: bool| ui::switch(on, theme);
        let row = div().flex().items_center().gap(px(8.));
        match quick {
            // Six are too many to show at once: the current one, and ←→ for the others.
            Quick::Theme => row
                .text_size(px(ui::T_SM))
                .children(less)
                .child(div().min_w(px(64.)).text_center().text_color(theme.foreground).child(settings.theme.label()))
                .children(more)
                .into_any_element(),
            Quick::TextSize => row
                .text_size(px(ui::T_SM))
                .children(less)
                .child(
                    div()
                        .w(px(26.))
                        .text_center()
                        .text_color(theme.foreground)
                        .child(format!("{}", settings.font_size)),
                )
                .children(more)
                .into_any_element(),
            Quick::LineSpacing => row
                .text_size(px(ui::T_SM))
                .children(less)
                .child(
                    div()
                        .min_w(px(64.))
                        .text_center()
                        .text_color(theme.foreground)
                        .child(crate::i18n::t(settings.line_spacing.label())),
                )
                .children(more)
                .into_any_element(),
            Quick::AllSettings => row.children(keys(&crate::workspace::OpenSettings)).into_any_element(),
            _ => {
                let on = match quick {
                    Quick::Wrap if self.prose_here => settings.wrap_prose,
                    Quick::Wrap => settings.word_wrap_for(self.language_here),
                    Quick::Sidebar => settings.sidebar_visible,
                    Quick::Terminal => self.terminal_open,
                    Quick::Suggestions => settings.autocomplete_for(self.language_here),
                    Quick::Fade => settings.fade_bars_while_typing,
                    Quick::Ai => settings.ai.enabled,
                    _ => false,
                };
                row.children(keys(quick.action(settings).as_ref())).child(switch(on)).into_any_element()
            }
        }
    }

    fn render_row(&self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>();
        let row = &self.rows[ix];
        let selected = ix == self.selected;
        let highlight =
            HighlightStyle { color: Some(theme.caret), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let highlights_in = |text: &str, offset: usize| -> Vec<(Range<usize>, HighlightStyle)> {
            row.highlights
                .iter()
                .filter_map(|&b| {
                    let b = b.checked_sub(offset)?;
                    let len = text.get(b..)?.chars().next()?.len_utf8();
                    Some((b..b + len, highlight))
                })
                .collect()
        };
        let dim = theme.muted;
        let accent = if selected { theme.caret } else { theme.faint };
        let file_marker = |path: &Path| crate::file_icons::marker(path, accent);
        let (marker, label, right): (AnyElement, AnyElement, Option<AnyElement>) = match row.item {
            Item::Command(i) => {
                let command = &self.commands[i];
                let label = command.label.to_string();
                let marked = highlights_in(&label, 0);
                let right = div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .when(row.show_category, |d| {
                        d.child(div().text_color(dim).child(crate::i18n::t(command.category.label())))
                    })
                    .children(command.keys.clone().map(|k| ui::key_cap(k, theme)));
                (
                    div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                    StyledText::new(label).with_highlights(marked).into_any_element(),
                    Some(right.into_any_element()),
                )
            }
            Item::Feature(i) => {
                let feature = &crate::features::ALL[i];
                let label = crate::i18n::t(feature.label);
                let marked = highlights_in(&label, 0);
                let keys = shortcut((feature.action)().as_ref(), cx);
                let right = div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().truncate().text_color(dim).child(if row.show_category {
                        format!("{} · {}", crate::i18n::t(feature.group), crate::i18n::t(feature.hint))
                    } else {
                        crate::i18n::t(feature.hint).to_string()
                    }))
                    .children(keys.map(|k| ui::key_cap(k, theme)));
                (
                    div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                    StyledText::new(label).with_highlights(marked).into_any_element(),
                    Some(right.into_any_element()),
                )
            }
            Item::Quick(quick) => {
                let label = crate::i18n::t(quick.label()).to_string();
                let marked = highlights_in(&label, 0);
                // Its control says what it is: no marker needed.
                (
                    div().into_any_element(),
                    StyledText::new(label).with_highlights(marked).into_any_element(),
                    Some(self.quick_control(quick, window, cx)),
                )
            }
            Item::File(_) | Item::RecentFile(_) => {
                let file = match row.item {
                    Item::File(i) => &self.files[i],
                    Item::RecentFile(i) => &self.recent_files[i],
                    _ => unreachable!(),
                };
                let name = file.relative[file.name_start..].to_string();
                let marked = highlights_in(&name, file.name_start);
                let folder = file.relative[..file.name_start].trim_end_matches(['/', '\\']).to_string();
                (
                    file_marker(&file.path),
                    StyledText::new(name).with_highlights(marked).into_any_element(),
                    (!folder.is_empty()).then(|| div().text_color(dim).child(folder).into_any_element()),
                )
            }
            Item::Line(line) => (
                div().text_size(px(ui::T_MD)).text_color(accent).child(":").into_any_element(),
                div()
                    .child(crate::i18n::t_with("Go to line {line}", &[("line", &line.to_string())]))
                    .into_any_element(),
                None,
            ),
            Item::Branch(i) => {
                let branch = &self.branches[i];
                let marked = highlights_in(&branch.name, 0);
                let note = if branch.current {
                    "current".to_string()
                } else if branch.remote {
                    format!("remote · {}", branch.when)
                } else {
                    branch.when.clone()
                };
                let dot = if branch.current { theme.caret } else { accent };
                (
                    div().size(px(5.)).rounded_full().bg(dot).into_any_element(),
                    div()
                        .when(branch.remote, |d| d.text_color(dim))
                        .child(StyledText::new(branch.name.clone()).with_highlights(marked))
                        .into_any_element(),
                    Some(div().text_color(dim).child(note).into_any_element()),
                )
            }
            Item::RunTask(i) => {
                let task = &self.tasks[i];
                (
                    div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                    div()
                        .code_font(cx)
                        .text_size(px(ui::T_MD))
                        .child(StyledText::new(task.label.clone()).with_highlights(highlights_in(&task.label, 0)))
                        .into_any_element(),
                    Some(div().text_color(dim).child(task.source).into_any_element()),
                )
            }
            Item::Project(i) => {
                let path = &self.projects[i];
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let marked = highlights_in(&name, 0);
                let home = crate::tools::home_dir();
                let place = match home.as_ref().and_then(|h| path.parent()?.strip_prefix(h).ok()) {
                    Some(rest) => Path::new("~").join(rest).display().to_string(),
                    None => path.parent().map(crate::remote::shown).unwrap_or_default(),
                };
                (
                    // (A folder: no language.)
                    file_marker(Path::new("")),
                    StyledText::new(name).with_highlights(marked).into_any_element(),
                    Some(div().text_color(dim).child(place).into_any_element()),
                )
            }
            Item::Server(i) => (
                div().text_size(px(ui::T_MD)).text_color(dim).child("›").into_any_element(),
                StyledText::new(self.servers[i].clone())
                    .with_highlights(highlights_in(&self.servers[i], 0))
                    .into_any_element(),
                None,
            ),
            Item::ServerTyped => (
                div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                div().child(crate::i18n::t_with("Connect to {0}", &[("0", (self.query.trim()))])).into_any_element(),
                Some(div().text_color(dim).child("with your SSH keys").into_any_element()),
            ),
            Item::RunTyped => (
                div().text_size(px(ui::T_MD)).text_color(accent).child("›").into_any_element(),
                div().code_font(cx).text_size(px(ui::T_MD)).child(self.query.clone()).into_any_element(),
                Some(div().text_color(dim).child("in the terminal").into_any_element()),
            ),
            Item::SearchSettings => (
                div().text_size(px(ui::T_MD)).text_color(dim).child("›").into_any_element(),
                div()
                    .text_color(dim)
                    .child(crate::i18n::t_with("Search Settings for “{0}”", &[("0", &self.query.to_string())]))
                    .into_any_element(),
                crate::palette::shortcut(&crate::workspace::OpenSettings, cx)
                    .map(|keys| div().text_color(dim).child(keys).into_any_element()),
            ),
            Item::NewFile => {
                let name = self.inside_project(&split_place(&self.query).0);
                let logo = crate::file_icons::for_path(Path::new(&name))
                    .map(|logo| gpui::svg().path(logo).size(px(12.)).text_color(dim).into_any_element());
                (
                    logo.unwrap_or_else(|| {
                        div().text_size(px(ui::T_MD)).text_color(accent).child("+").into_any_element()
                    }),
                    div().child(crate::i18n::t_with("Create {name}", &[("name", name.trim())])).into_any_element(),
                    Some(div().text_color(dim).child(crate::i18n::t("written when you save")).into_any_element()),
                )
            }
            Item::NewBranch => {
                let from = self.branches.iter().find(|b| b.current).map(|b| format!("from {}", b.name));
                (
                    div().text_size(px(ui::T_MD)).text_color(accent).child("+").into_any_element(),
                    div()
                        .child(crate::i18n::t_with(
                            "Create branch “{0}”",
                            &[("0", &(crate::git::branch_name(&self.query)).to_string())],
                        ))
                        .into_any_element(),
                    from.map(|f| div().text_color(dim).child(f).into_any_element()),
                )
            }
            Item::Location(i) => {
                let location = &self.locations[i];
                let color = match location.kind {
                    LocationKind::Error => theme.error,
                    LocationKind::Warning => theme.warning,
                    LocationKind::Reference
                    | LocationKind::Symbol(_)
                    | LocationKind::FileChange(..)
                    | LocationKind::Commit
                    | LocationKind::Notice => accent,
                };
                if let LocationKind::FileChange(kind, added, removed) = location.kind {
                    use crate::ai::task::ChangeKind;
                    let text = StyledText::new(location.text.clone()).with_highlights(highlights_in(&location.text, 0));
                    let (dot, place) = match kind {
                        // (A file that isn't text has no lines to count.)
                        ChangeKind::Added if added == NOT_TEXT => (theme.git_added, "new · not text".to_string()),
                        ChangeKind::Changed if added == NOT_TEXT => (theme.git_modified, "not text".to_string()),
                        ChangeKind::Added => (theme.git_added, format!("new · +{added}")),
                        ChangeKind::Changed => (theme.git_modified, format!("+{added} −{removed}")),
                        ChangeKind::Deleted => (theme.git_deleted, ui::key_words("deleted · ↵ restores it")),
                    };
                    (
                        div().size(px(5.)).rounded_full().bg(dot).into_any_element(),
                        div().child(text).into_any_element(),
                        Some(div().text_color(dim).child(place).into_any_element()),
                    )
                } else if matches!(location.kind, LocationKind::Commit | LocationKind::Notice) {
                    // The subject, then who and when, faint.
                    let (subject, detail) = location.text.split_once('\t').unwrap_or((&location.text, ""));
                    let marked: Vec<_> =
                        highlights_in(&location.text, 0).into_iter().filter(|(r, _)| r.end <= subject.len()).collect();
                    (
                        div().size(px(5.)).rounded_full().bg(color).into_any_element(),
                        div().child(StyledText::new(subject.to_string()).with_highlights(marked)).into_any_element(),
                        Some(div().text_color(dim).child(detail.to_string()).into_any_element()),
                    )
                } else if let LocationKind::Symbol(kind) = location.kind {
                    // The name in the code font, the word that defines it beside it, faint.
                    let text = StyledText::new(location.text.clone()).with_highlights(highlights_in(&location.text, 0));
                    let place = if self.in_file {
                        format!("{}", location.position.line + 1)
                    } else {
                        let file = self.roots.display(&location.path);
                        format!("{file}:{}", location.position.line + 1)
                    };
                    (
                        div().size(px(5.)).rounded_full().bg(color).into_any_element(),
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .child(div().code_font(cx).text_size(px(ui::T_MD)).child(text))
                            .child(div().text_size(px(ui::T_SM)).text_color(dim).child(kind))
                            .into_any_element(),
                        Some(div().text_color(dim).child(place).into_any_element()),
                    )
                } else {
                    let file = self.roots.display(&location.path);
                    let marked = highlights_in(&location.text, 0);
                    let text = StyledText::new(location.text.clone()).with_highlights(marked);
                    // Code shows in the code font; a problem's message in the interface one.
                    let label = if location.kind == LocationKind::Reference {
                        div().code_font(cx).text_size(px(ui::T_MD)).child(text)
                    } else {
                        div().child(text)
                    };
                    (
                        div().size(px(5.)).rounded_full().bg(color).into_any_element(),
                        label.into_any_element(),
                        Some(
                            div()
                                .text_color(dim)
                                .child(format!("{file}:{}", location.position.line + 1))
                                .into_any_element(),
                        ),
                    )
                }
            }
        };
        self.render_row_parts(ix, marker, label, right, cx)
    }

    /// A row's frame around its marker, label and what's on the right.
    fn render_row_parts(
        &self,
        ix: usize,
        marker: AnyElement,
        label: AnyElement,
        right: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.global::<Theme>();
        let row = &self.rows[ix];
        let selected = ix == self.selected;
        let last_part = row.item == Item::Quick(Quick::AllSettings);
        // (All settings right under "Everything…" shares its line.)
        let after_everything = last_part && ix > 0 && self.rows[ix - 1].separated;
        let separated = (last_part && !after_everything) || row.separated;
        div()
            .id(ix)
            .debug_selector(|| format!("palette-row {ix}"))
            .flex_none()
            .when(separated, |d| d.mt(px(5.)).pt(px(5.)).border_t_1().border_color(theme.hairline))
            .children(row.heading.clone().map(|heading| {
                div()
                    .when(ix > 0, |d| d.mt(px(8.)))
                    .px(px(14.))
                    .pb(px(3.))
                    .text_size(px(ui::T_SM))
                    .text_color(theme.faint)
                    .child(heading)
            }))
            .child(
                div()
                    .h(px(ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(14.))
                    .rounded(px(ui::R_ROW_LG))
                    .text_size(px(ui::T_LG))
                    .cursor_pointer()
                    .text_color(if last_part || row.separated { theme.muted } else { theme.foreground })
                    .when(selected, |r| r.bg(theme.accent_soft))
                    .child(div().w(px(12.)).flex().justify_center().child(marker))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    // Paths and keys give way before the name does.
                    .children(right.map(|r| {
                        div().flex_shrink().min_w_0().max_w(relative(0.45)).truncate().text_size(px(ui::T_SM)).child(r)
                    })),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                // Only a real move takes over from the keyboard, not a pointer resting there
                // or a twitch of the trackpad.
                let anchor = *this.pointer_anchor.get_or_insert(event.position);
                let moved = (event.position.x - anchor.x).abs() + (event.position.y - anchor.y).abs();
                if moved > gpui::px(4.) && this.selected != ix {
                    this.selected = ix;
                    cx.notify();
                }
            }))
            .active(|s| s.opacity(0.7))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.confirm_at(ix, cx)))
            .into_any_element()
    }

    /// The one line shown when there's no list: going to a line, asking, or nothing found.
    fn render_message(&self, text: String, active: bool, cx: &App) -> AnyElement {
        let theme = cx.global::<Theme>();
        div()
            .p(px(6.))
            .child(
                div()
                    .h(px(ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .rounded(px(ui::R_ROW_LG))
                    .when(active, |d| d.bg(theme.accent_soft))
                    .text_size(px(ui::T_LG))
                    .text_color(if active { theme.foreground } else { theme.muted })
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(text)),
            )
            .into_any_element()
    }

    /// What Enter does right now, shown at the end of the field.
    fn hint(&self) -> &'static str {
        match self.kind {
            // Picking a file to compare with (its title says so).
            PaletteKind::Files if self.title.is_some() => "↵ compare",
            PaletteKind::Files if split_place(&self.query).1.is_some() => "↵ open there",
            PaletteKind::Files if self.selected_item() == Some(Item::NewFile) => "↵ create",
            PaletteKind::Files => "↵ open",
            PaletteKind::Tabs => "↵ show",
            // (Notices are copied, not gone to.)
            PaletteKind::Locations if self.locations.first().is_some_and(|l| l.kind == LocationKind::Notice) => {
                "↵ copy"
            }
            PaletteKind::Line | PaletteKind::Locations => "↵ go",
            PaletteKind::Task => "↵ start · ⇧↵ new line",
            PaletteKind::Path(_) => "↵ choose",
            PaletteKind::Server => "↵ connect",
            PaletteKind::Ex => "↵ run",
            PaletteKind::Run | PaletteKind::Features => "↵ run",
            PaletteKind::Projects if cfg!(target_os = "macos") => "↵ open · ⌘↵ new window · ⌘⌫ off the list",
            PaletteKind::Projects => "↵ open · Ctrl+↵ new window · Ctrl+⌫ off the list",
            PaletteKind::Branch => match self.selected_item() {
                Some(Item::NewBranch) => "↵ create",
                _ => "↵ switch",
            },
            PaletteKind::Quick | PaletteKind::Commands => match self.selected_item() {
                Some(Item::Quick(q)) if q.is_choice() => "←→ change",
                Some(Item::Quick(Quick::AllSettings)) | Some(Item::Command(_)) => "↵ run",
                Some(Item::Quick(_)) => "↵ switch",
                _ => "",
            },
        }
    }
}

/// The order of ⌘P's files: the best score first, then the shorter name (the source
/// before what's built from it: test_cart.py before test_cart.cpython-312.pyc).
fn sort_key(score: i32, file: &FileEntry, i: usize) -> (std::cmp::Reverse<i32>, usize, usize) {
    (std::cmp::Reverse(score), file.relative.len() - file.name_start, i)
}

/// The files matching `query`, each with its score (`recent` ones a little higher), its
/// place in `files` and the letters matched.
fn rank_files(files: &[FileEntry], query: &str, recent: &HashSet<PathBuf>) -> Vec<(i32, usize, Vec<usize>)> {
    let folded = fuzzy::folded(query);
    let rank = |(i, f): (usize, &FileEntry)| -> Option<(i32, usize, Vec<usize>)> {
        // A quick look first: most files don't have the letters at all (a name that
        // matches is in the path that does).
        if !fuzzy::fits(&f.relative, &folded) {
            return None;
        }
        {
            // A match within the file name beats one spread across folders.
            let in_name = fuzzy::score(&f.relative[f.name_start..], query)
                .map(|(s, h)| (s + 15, h.into_iter().map(|b| b + f.name_start).collect()));
            let in_path = fuzzy::score(&f.relative, query);
            let (score, highlights) = match (in_name, in_path) {
                (Some(a), Some(b)) => {
                    if a.0 >= b.0 {
                        a
                    } else {
                        b
                    }
                }
                (a, b) => a.or(b)?,
            };
            let boost = if recent.contains(&f.path) { 10 } else { 0 };
            Some((score + boost, i, highlights))
        }
    };
    // A big project's files ranked on every core (one by one, a letter typed took up
    // to 80 ms over 42,000 files).
    const SIDE_BY_SIDE_FROM: usize = 4_000;
    if files.len() < SIDE_BY_SIDE_FROM {
        files.iter().enumerate().filter_map(rank).collect()
    } else {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let size = files.len().div_ceil(cores);
        std::thread::scope(|s| {
            let parts: Vec<_> = files
                .chunks(size)
                .enumerate()
                .map(|(n, chunk)| {
                    let rank = &rank;
                    s.spawn(move || {
                        chunk.iter().enumerate().filter_map(|(i, f)| rank((n * size + i, f))).collect::<Vec<_>>()
                    })
                })
                .collect();
            parts.into_iter().flat_map(|part| part.join().unwrap_or_default()).collect()
        })
    }
}

/// The project's files as ⌘P last listed them (its folders, the `hide` setting then).
type Listed = ((Vec<PathBuf>, Vec<String>), Vec<FileEntry>);
static LISTED: std::sync::Mutex<Option<Listed>> = std::sync::Mutex::new(None);

/// The project's files as ⌘P last listed them, when it listed these folders (else none).
pub(crate) fn files_listed(roots: &[PathBuf]) -> Vec<PathBuf> {
    LISTED
        .lock()
        .ok()
        .and_then(|last| {
            last.as_ref()
                .filter(|((r, _), _)| r == roots)
                .map(|(_, files)| files.iter().map(|f| f.path.clone()).collect())
        })
        .unwrap_or_default()
}

/// The project's files listed a moment after it opens (in the background), so the first
/// ⌘P shows them at once.
pub(crate) fn list_files_soon(roots: crate::roots::ProjectRoots, cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
        // (The settings now: the project's own, read since it opened.)
        let Ok(hide) = cx.update(|cx| cx.global::<crate::settings::Settings>().hidden_paths()) else { return };
        let key = (roots.all().to_vec(), hide.clone());
        let files = cx.background_executor().spawn(async move { list_files_in(&roots, &hide) }).await;
        if let Ok(mut last) = LISTED.lock() {
            // (Unless ⌘P has listed them meanwhile.)
            if last.as_ref().is_none_or(|(k, _)| *k != key) {
                *last = Some((key, files));
            }
        }
    })
    .detach();
}

/// Every file in the window's folders, each as [`list_files`] lists them, folder after folder.
pub(crate) fn list_files_in(roots: &crate::roots::ProjectRoots, hide: &[String]) -> Vec<FileEntry> {
    if !roots.several() {
        return list_files_under(roots.primary(), roots, hide);
    }
    // (Each folder its share of the most listed: a big first one doesn't leave the others out.)
    let share = MAX_FILES / roots.all().len();
    roots
        .all()
        .iter()
        .flat_map(|root| {
            let mut files = list_files_under(root, roots, hide);
            files.truncate(share);
            files
        })
        .collect()
}

/// Every file in the project, respecting `.gitignore` and the `hide` setting, sorted by path.
#[cfg(test)]
pub(crate) fn list_files(root: &Path, hide: &[String]) -> Vec<FileEntry> {
    list_files_under(root, &crate::roots::ProjectRoots::new(root.to_path_buf()), hide)
}

/// The files in `root` (one of `roots`), as shown among them all. Its folders are read side
/// by side (one by one, 42,000 files took 1.4 s).
fn list_files_under(root: &Path, roots: &crate::roots::ProjectRoots, hide: &[String]) -> Vec<FileEntry> {
    use ignore::WalkState;
    let hidden = crate::project_index::hidden_rules(root, hide);
    // A server's: listed there, in one go.
    if let Some(remote) = crate::remote::of(root) {
        let listed = crate::remote::list_files(&remote.host, &remote.path, MAX_FILES * 4).unwrap_or_default();
        let mut files: Vec<FileEntry> = listed
            .iter()
            .map(|p| crate::remote::path(&remote.host, p))
            .filter(|p| !hidden.matched_path_or_any_parents(p, false).is_ignore())
            .map(|p| FileEntry::new(p, roots))
            .collect();
        files.sort_by(|a, b| a.relative.cmp(&b.relative));
        files.truncate(MAX_FILES);
        return files;
    }
    let found: std::sync::Mutex<Vec<FileEntry>> = std::sync::Mutex::new(Vec::new());
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(move |e| {
            e.file_name() != ".git" && !hidden.matched(e.path(), e.file_type().is_some_and(|t| t.is_dir())).is_ignore()
        })
        .build_parallel()
        .run(|| {
            let found = &found;
            Box::new(move |entry| {
                let Ok(entry) = entry else { return WalkState::Continue };
                if !entry.file_type().is_some_and(|t| t.is_file()) {
                    return WalkState::Continue;
                }
                let Ok(mut found) = found.lock() else { return WalkState::Quit };
                // (Read side by side, the first found differ each time: some to spare, then
                // the same ones kept, first by path.)
                if found.len() >= MAX_FILES * 4 {
                    return WalkState::Quit;
                }
                found.push(FileEntry::new(entry.into_path(), roots));
                WalkState::Continue
            })
        });
    let mut files = found.into_inner().unwrap_or_default();
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    files.truncate(MAX_FILES);
    files
}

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

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = (self.opened_at.elapsed().as_secs_f32() / APPEAR.as_secs_f32()).min(1.);
        if t < 1. {
            window.request_animation_frame();
        }
        let eased = 1. - (1. - t).powi(3);
        let list = match self.kind {
            PaletteKind::Ex => Some(self.render_message(
                "w save · q close · wq · wa · qa · 42 line · s/a/b/ this line · %s/a/b/g every line".into(),
                false,
                cx,
            )),
            PaletteKind::Line => {
                let text = match (self.line_target(), self.line_count) {
                    (Some(n), Some(total)) if n > total => crate::i18n::t_with(
                        "Line {n} (the file has {total})",
                        &[("n", &n.to_string()), ("total", &total.to_string())],
                    ),
                    (Some(n), _) => crate::i18n::t_with("Line {n}", &[("n", &n.to_string())]),
                    (None, Some(total)) => {
                        crate::i18n::t_with("A line number, 1 to {total}", &[("total", &total.to_string())])
                    }
                    (None, None) => "A line number".to_string(),
                };
                Some(self.render_message(text, self.line_target().is_some(), cx))
            }
            PaletteKind::Task => {
                let text = match &self.title {
                    Some(who) => crate::i18n::t_with(
                        "{who} changes the files; you review every change before it stays",
                        &[("who", &who.to_string())],
                    ),
                    None => "You review every change before it stays".into(),
                };
                Some(self.render_message(text, false, cx))
            }
            _ if self.rows.is_empty() => {
                let text = match self.kind {
                    PaletteKind::Files if !self.files_loaded => "Looking for files…".to_string(),
                    PaletteKind::Files if self.query.is_empty() => "No files in this folder".to_string(),
                    PaletteKind::Files => crate::i18n::t_with("No file named “{0}”", &[("0", &self.query.to_string())]),
                    PaletteKind::Locations if self.locations.is_empty() => crate::i18n::t_with(
                        "Nothing in {0}",
                        &[("0", &(self.title.as_deref().unwrap_or("this list").to_lowercase()).to_string())],
                    ),
                    PaletteKind::Locations if self.query.is_empty() => crate::i18n::t_with(
                        "Type a name: {0} functions, types and constants",
                        &[("0", &(self.locations.len()).to_string())],
                    ),
                    _ => crate::i18n::t_with("Nothing called “{0}”", &[("0", &self.query.to_string())]),
                };
                Some(self.render_message(text, false, cx))
            }
            _ => {
                let rows: Vec<AnyElement> = (0..self.rows.len()).map(|i| self.render_row(i, window, cx)).collect();
                // As tall as the window leaves room for (⌘K's parts all in sight), within bounds.
                let room = f32::from(window.viewport_size().height) / ui::zoomed(1., cx) - 200.;
                let height = room.clamp(LIST_HEIGHT.min(room.max(160.)), 640.);
                Some(
                    div()
                        .id("palette-results")
                        .max_h(px(height))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .children(rows)
                        .into_any_element(),
                )
            }
        };
        let hint = ui::key_words(&crate::i18n::t(self.hint()));
        let mut context = KeyContext::new_with_defaults();
        context.add("Palette");
        if matches!(self.selected_item(), Some(Item::Quick(q)) if q.is_choice()) {
            context.add("adjusting");
        }
        if self.kind == PaletteKind::Projects {
            context.add("projects");
        }
        let theme = cx.global::<Theme>();
        div()
            .key_context(context)
            // Clicks inside the palette shouldn't reach the backdrop, which closes it.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::confirm_aside))
            .on_action(cx.listener(Self::forget_project))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::adjust_left))
            .on_action(cx.listener(Self::adjust_right))
            .w(px(600.))
            .max_w_full()
            .mt(px(-8. * (1. - eased)))
            .opacity(eased)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(ui::R_MODAL))
            .border_1()
            .border_color(theme.hairline)
            .bg(theme.raised)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    // (A task's lines: the hint stays by the first.)
                    .when(self.kind == PaletteKind::Task, |d| d.items_start())
                    .when(self.kind != PaletteKind::Task, |d| d.items_center())
                    .gap(px(12.))
                    .px(px(20.))
                    .py(px(14.))
                    .text_size(px(ui::T_XL))
                    .line_height(px(24.))
                    .child(div().flex_1().min_w_0().child(self.input.clone()))
                    .child(div().flex_none().text_size(px(ui::T_SM)).text_color(theme.muted).child(hint)),
            )
            .children(list.map(|l| div().border_t_1().border_color(theme.hairline).child(l)))
    }
}

/// A file query with a place after it, as compilers, tracebacks and terminals print them,
/// pasted as it is: "a.rs:283", "a.rs:283:13", "a.rs:283:13: error: …" (gcc, grep),
/// "--> a.rs:283:13" (rustc), `File "a.py", line 283` (Python), "a.cs(283,13)" (MSVC, C#),
/// "at f (a.js:283:13)" (JavaScript), "./a.rs:283". The name, and the 1-based line and
/// column (column 1 if none).
fn split_place(query: &str) -> (String, Option<(u32, u32)>) {
    use std::sync::LazyLock;
    static PYTHON: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"^\s*File "([^"]+)", line (\d+)"#).unwrap());
    static PARENS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^(.+?)\((\d+)(?:,\s*(\d+))?\)\s*(?::.*)?$").unwrap());
    // The name: a drive's letter allowed (C:\…), no `:` after it; then :line[:column][: what follows].
    static COLONS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^((?:[A-Za-z]:[\\/])?[^:]+?):(\d+)(?::(\d+))?(?::.*)?$").unwrap());
    let number = |s: Option<regex::Match>| s.and_then(|m| m.as_str().parse::<u32>().ok()).filter(|&n| n > 0);
    let tidy = |name: &str| {
        let name = name.trim().trim_matches(['"', '\'', '`']);
        name.strip_prefix("./").unwrap_or(name).to_string()
    };
    let mut text = query.trim();
    if let Some(found) = PYTHON.captures(text) {
        return (tidy(&found[1]), number(found.get(2)).map(|line| (line, 1)));
    }
    // What comes before the file in some: rustc's arrow, a stack frame's "at f (…)".
    for lead in ["-->", "at "] {
        if let Some(rest) = text.strip_prefix(lead) {
            text = rest.trim_start();
        }
    }
    if let Some(inner) = text.rsplit_once('(').map(|(_, i)| i).and_then(|i| i.strip_suffix(')'))
        && text.contains(' ')
        && COLONS.is_match(inner)
    {
        text = inner;
    }
    for pattern in [&*COLONS, &*PARENS] {
        if let Some(found) = pattern.captures(text)
            && let Some(line) = number(found.get(2))
        {
            let name = tidy(&found[1]);
            if !name.is_empty() && !name.contains(' ') {
                return (name, Some((line, number(found.get(3)).unwrap_or(1))));
            }
        }
    }
    (query.to_string(), None)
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

#[cfg(test)]
mod tests {
    /// How long ⌘P takes on a big project (NULL_BENCH_DIR): listing its files, then each
    /// letter typed. `cargo test --release -- --ignored files_on_a_big_project --nocapture`.
    #[test]
    #[ignore]
    fn files_on_a_big_project() {
        let Some(dir) = std::env::var_os("NULL_BENCH_DIR") else { return };
        let root = std::path::PathBuf::from(dir);
        let started = std::time::Instant::now();
        let files = super::list_files(&root, &[]);
        println!("listed {} files in {:.0} ms", files.len(), started.elapsed().as_secs_f64() * 1000.);
        for query in ["l", "li", "lib", "librs", "parser", "srcmodrs", "tokio"] {
            let started = std::time::Instant::now();
            let found = super::rank_files(&files, query, &Default::default()).len();
            println!("{query:>9}: {found:>6} found in {:.1} ms", started.elapsed().as_secs_f64() * 1000.);
        }
    }

    #[test]
    fn reads_a_place_after_a_file_name() {
        use super::split_place;
        let place = |q: &str| {
            let (name, at) = split_place(q);
            (name, at)
        };
        let found = |name: &str, line: u32, column: u32| (name.to_string(), Some((line, column)));
        assert_eq!(place("conflicts.rs:283"), found("conflicts.rs", 283, 1));
        assert_eq!(place("src/a.rs:12:5"), found("src/a.rs", 12, 5));
        assert_eq!(place("main.rs"), ("main.rs".into(), None));
        assert_eq!(place("main.rs:"), ("main.rs:".into(), None));
        assert_eq!(place(":12"), (":12".into(), None));
        // Pasted from a terminal, as each tool prints it.
        assert_eq!(place("  ./src/a.rs:12  "), found("src/a.rs", 12, 1));
        assert_eq!(place("src/a.c:12:5: error: expected ';'"), found("src/a.c", 12, 5));
        assert_eq!(place("--> src/main.rs:42:9"), found("src/main.rs", 42, 9));
        assert_eq!(place(r#"  File "app/views.py", line 88, in index"#), found("app/views.py", 88, 1));
        assert_eq!(place("Program.cs(14,7): error CS1002"), found("Program.cs", 14, 7));
        assert_eq!(place("    at render (src/App.tsx:31:12)"), found("src/App.tsx", 31, 12));
        assert_eq!(place(r"C:\code\app\main.rs:3"), found(r"C:\code\app\main.rs", 3, 1));
        assert_eq!(place("/home/me/app/main.go:7:2"), found("/home/me/app/main.go", 7, 2));
    }

    use super::*;

    /// The source file comes before what's built from it: `test_cart` finds test_cart.py
    /// first, not __pycache__/test_cart.cpython-312.pyc.
    #[test]
    fn the_shorter_name_wins_a_tie() {
        let root = std::path::PathBuf::from("/p");
        let roots = crate::roots::ProjectRoots::new(root.clone());
        let files: Vec<FileEntry> = ["__pycache__/test_cart.cpython-312.pyc", "test_cart.py", "cart.py"]
            .iter()
            .map(|f| FileEntry::new(root.join(f), &roots))
            .collect();
        let mut found = rank_files(&files, "test_cart", &Default::default());
        found.sort_by_key(|(score, i, _)| sort_key(*score, &files[*i], *i));
        assert_eq!(files[found[0].1].relative, "test_cart.py");
    }

    /// A path typed with no file dialog: what's in the folder typed so far, listed.
    #[test]
    fn a_typed_path_lists_what_the_folder_holds() {
        let home = crate::tools::test_dir("typed-path");
        let _ = std::fs::remove_dir_all(&home);
        for d in ["code/app", "code/api", "code/.hidden", "notes"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join("code/readme.md"), "").unwrap();
        let names = |typed: &str, files: bool| -> Vec<String> {
            path_candidates(typed, &home, files)
                .iter()
                .map(|p| p.strip_prefix(&home).unwrap().display().to_string().replace('\\', "/"))
                .collect()
        };
        assert_eq!(names("", false), ["code", "notes"]);
        assert_eq!(names("~/code/", false), ["code/api", "code/app"]);
        assert_eq!(names("code/ap", false), ["code/api", "code/app"]);
        assert_eq!(names("code/pp", false), ["code/app"], "within a name too");
        assert_eq!(names("code", false), ["code"]);
        assert_eq!(names("code/", true), ["code/api", "code/app", "code/readme.md"]);
        assert_eq!(names("code/.", false), ["code/.hidden"]);
        assert!(names(&home.join("code/").display().to_string(), false).contains(&"code/app".to_string()));
        std::fs::remove_dir_all(&home).ok();
    }
    use gpui::TestAppContext;

    actions!(test, [One, Two]);

    fn palette(cx: &mut TestAppContext, kind: PaletteKind) -> Entity<Palette> {
        cx.update(|cx| cx.set_global(Settings::default()));
        let commands = vec![
            Command {
                category: Category::Lines,
                label: "Duplicate Line".into(),
                action: Box::new(One),
                english: None,
                keys: None,
            },
            Command {
                category: Category::File,
                label: "Save".into(),
                action: Box::new(Two),
                english: None,
                keys: None,
            },
            Command {
                category: Category::View,
                label: "Wrap Lines".into(),
                action: Box::new(crate::menus::ToggleWordWrap),
                english: None,
                keys: None,
            },
            Command {
                category: Category::View,
                label: "Move Tab to the Right Side".into(),
                action: Box::new(crate::workspace::MoveTabRight),
                english: None,
                keys: None,
            },
            Command {
                category: Category::View,
                label: "Use Paper Theme".into(),
                action: Box::new(crate::workspace::UsePaperTheme),
                english: None,
                keys: None,
            },
            Command {
                category: Category::Go,
                label: "Go to Last Edit".into(),
                action: Box::new(crate::workspace::CheckForUpdates),
                english: None,
                keys: None,
            },
            Command {
                category: Category::Git,
                label: "Push".into(),
                action: Box::new(crate::workspace::WhatsNew),
                english: None,
                keys: None,
            },
        ];
        let options = PaletteOptions {
            kind,
            commands,
            roots: crate::roots::ProjectRoots::new(PathBuf::from("/nonexistent")),
            recent_files: Vec::new(),
            recent_commands: Vec::new(),
            line_count: Some(10),
            terminal_open: false,
            prose_here: false,
            language_here: "Plain Text",
            title: None,
            locations: Vec::new(),
            branches: Vec::new(),
            tasks: Vec::new(),
            projects: Vec::new(),
            for_this_file: None,
        };
        cx.new(|cx| Palette::new(options, cx))
    }

    fn type_query(cx: &mut TestAppContext, p: &Entity<Palette>, text: &str) {
        let input = p.read_with(cx, |p, _| p.input.clone());
        input.update(cx, |input, cx| input.set_text(text, cx));
    }

    fn items(cx: &mut TestAppContext, p: &Entity<Palette>) -> Vec<String> {
        p.read_with(cx, |p, _| {
            p.rows
                .iter()
                // (Always last in ⌘K: looked at on its own.)
                .filter(|r| r.item != Item::SearchSettings)
                .map(|r| match r.item {
                    Item::Command(i) => p.commands[i].label.to_string(),
                    Item::Quick(q) => format!("quick: {}", q.label()),
                    Item::Line(n) => format!("line {n}"),
                    Item::Branch(i) => p.branches[i].name.clone(),
                    Item::NewBranch => format!("new {}", crate::git::branch_name(&p.query)),
                    Item::RunTask(i) => p.tasks[i].command.clone(),
                    Item::RunTyped => format!("typed {}", p.query),
                    _ => "file".into(),
                })
                .collect()
        })
    }

    #[gpui::test]
    fn quick_settings_first_then_commands_when_typing(cx: &mut TestAppContext) {
        let p = palette(cx, PaletteKind::Quick);
        // (AI off by default: its switch isn't listed.)
        assert_eq!(items(cx, &p).len(), Quick::ALL.len() - 1);
        assert!(!items(cx, &p).contains(&"quick: AI".to_string()));
        type_query(cx, &p, "dup");
        assert_eq!(items(cx, &p), ["Duplicate Line"]);
        // Last, whatever's typed: looked for in Settings.
        assert!(p.read_with(cx, |p, _| p.rows.last().is_some_and(|r| r.item == Item::SearchSettings)));
        // A command a quick setting covers isn't listed twice.
        type_query(cx, &p, "wrap");
        assert_eq!(items(cx, &p), ["quick: Wrap lines"]);
        type_query(cx, &p, "spacing");
        assert_eq!(items(cx, &p), ["quick: Line spacing"]);
        // The category with a space: "lines dup". One word strewn across both: nothing
        // ("split": the s of Lines, then Duplicate's p l i t).
        type_query(cx, &p, "lines dup");
        assert_eq!(items(cx, &p), ["Duplicate Line"]);
        type_query(cx, &p, "lines");
        assert!(items(cx, &p).contains(&"Duplicate Line".to_string()), "a category's name: what's in it");
        // A theme by its name: that theme, not the row that steps through them.
        type_query(cx, &p, "paper");
        assert_eq!(items(cx, &p), ["Use Paper Theme"]);
        type_query(cx, &p, "theme");
        assert_eq!(items(cx, &p), ["quick: Theme"]);
        // What a command is also called: splitting is moving a tab to a side.
        type_query(cx, &p, "split");
        assert_eq!(items(cx, &p), ["Move Tab to the Right Side"]);
        // A category's name: its commands before a name with the letters strewn across it.
        type_query(cx, &p, "git");
        assert_eq!(items(cx, &p)[0], "Push");
    }

    #[gpui::test]
    fn colon_and_a_number_in_files_goes_to_a_line(cx: &mut TestAppContext) {
        let p = palette(cx, PaletteKind::Files);
        type_query(cx, &p, ":42");
        assert_eq!(items(cx, &p), ["line 42"]);
    }

    #[gpui::test]
    fn a_list_of_places_filters_by_text_and_file(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Settings::default()));
        let place = |file: &str, text: &str| Location {
            path: PathBuf::from(format!("/p/{file}")),
            position: lsp_types::Position::new(3, 0),
            text: text.into(),
            kind: LocationKind::Reference,
        };
        let options = PaletteOptions {
            kind: PaletteKind::Locations,
            commands: Vec::new(),
            roots: crate::roots::ProjectRoots::new(PathBuf::from("/p")),
            recent_files: Vec::new(),
            recent_commands: Vec::new(),
            line_count: None,
            terminal_open: false,
            prose_here: false,
            language_here: "Plain Text",
            title: Some("2 uses of total".into()),
            locations: vec![place("a.rs", "let total = 1;"), place("b.rs", "print(total)")],
            branches: Vec::new(),
            tasks: Vec::new(),
            projects: Vec::new(),
            for_this_file: None,
        };
        let p = cx.new(|cx| Palette::new(options, cx));
        assert_eq!(p.read_with(cx, |p, _| p.rows.len()), 2);
        type_query(cx, &p, "b.rs");
        assert_eq!(p.read_with(cx, |p, _| p.rows.len()), 1);
    }

    #[gpui::test]
    fn branches_filter_and_offer_a_new_one(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Settings::default()));
        let branch = |name: &str, current: bool, remote: bool| crate::git::Branch {
            name: name.into(),
            current,
            remote,
            when: "2 days ago".into(),
        };
        let options = PaletteOptions {
            kind: PaletteKind::Branch,
            commands: Vec::new(),
            roots: crate::roots::ProjectRoots::new(PathBuf::from("/p")),
            recent_files: Vec::new(),
            recent_commands: Vec::new(),
            line_count: None,
            terminal_open: false,
            prose_here: false,
            language_here: "Plain Text",
            title: None,
            locations: Vec::new(),
            branches: vec![
                branch("main", true, false),
                branch("feature/parser", false, false),
                branch("origin/fix-ci", false, true),
            ],
            tasks: Vec::new(),
            projects: Vec::new(),
            for_this_file: None,
        };
        let p = cx.new(|cx| Palette::new(options, cx));
        assert_eq!(items(cx, &p), ["main", "feature/parser", "origin/fix-ci"]);
        // ↵ switches: the selection starts past the current branch.
        assert_eq!(p.read_with(cx, |p, _| p.selected), 1);
        type_query(cx, &p, "pars");
        assert_eq!(items(cx, &p), ["feature/parser", "new pars"]);
        // An existing name isn't offered as new, even one only on a remote.
        type_query(cx, &p, "main");
        assert_eq!(items(cx, &p), ["main"]);
        type_query(cx, &p, "fix ci");
        assert_eq!(items(cx, &p), ["origin/fix-ci"]);
    }

    #[gpui::test]
    fn tasks_filter_and_anything_typed_runs(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Settings::default()));
        let task = |command: &str| crate::tasks::ProjectTask {
            label: command.into(),
            command: command.into(),
            source: "Cargo",
        };
        let options = PaletteOptions {
            kind: PaletteKind::Run,
            commands: Vec::new(),
            roots: crate::roots::ProjectRoots::new(PathBuf::from("/p")),
            recent_files: Vec::new(),
            recent_commands: Vec::new(),
            line_count: None,
            terminal_open: false,
            prose_here: false,
            language_here: "Plain Text",
            title: None,
            locations: Vec::new(),
            branches: Vec::new(),
            tasks: vec![task("cargo run"), task("cargo test"), task("cargo build")],
            projects: Vec::new(),
            for_this_file: None,
        };
        let p = cx.new(|cx| Palette::new(options, cx));
        assert_eq!(items(cx, &p), ["cargo run", "cargo test", "cargo build"]);
        type_query(cx, &p, "test");
        assert_eq!(items(cx, &p), ["cargo test", "typed test"]);
        // A task's exact command isn't offered twice.
        type_query(cx, &p, "cargo test");
        assert_eq!(items(cx, &p), ["cargo test"]);
    }

    #[test]
    fn themes_cycle_both_ways() {
        assert_eq!(next_theme(ThemeName::Null, 1), ThemeName::Ash);
        assert_eq!(next_theme(ThemeName::Null, -1), ThemeName::Dune);
    }
}
