use crate::fonts::CodeFont;
use crate::fs_ops;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::Theme;
use crate::ui;
use crate::ui::px;
use gpui::{
    App, ClickEvent, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, KeyContext,
    MouseButton, MouseDownEvent, Pixels, Point, ScrollStrategy, SharedString, Subscription, Transformation,
    UniformListScrollHandle, Window, actions, anchored, deferred, div, prelude::*, radians, svg, uniform_list,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

actions!(
    file_tree,
    [
        NewFile,
        NewFolder,
        Rename,
        Duplicate,
        CopyFiles,
        CutFiles,
        PasteFiles,
        Trash,
        CopyPath,
        CopyRelativePath,
        Reveal,
        CollapseAll,
        SelectNext,
        SelectPrevious,
        ExpandOrOpen,
        Collapse,
        Activate,
        CommitEdit,
        CancelEdit,
        MenuNext,
        MenuPrevious,
        MenuConfirm,
        MenuClose,
        /// Shift+F10 (⌃Return on the Mac too): the picked row's menu, as a right-click
        /// opens it, its first item ready for the arrows.
        OpenMenu,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let tree = Some("FileTree");
    let menu = Some("FileTree && menu_open");
    let edit = Some("TreeEdit");
    let mut keys = vec![
        KeyBinding::new("down", SelectNext, tree),
        KeyBinding::new("up", SelectPrevious, tree),
        KeyBinding::new("right", ExpandOrOpen, tree),
        KeyBinding::new("left", Collapse, tree),
        KeyBinding::new("f2", Rename, tree),
        KeyBinding::new("enter", CommitEdit, edit),
        KeyBinding::new("escape", CancelEdit, edit),
        // Arrows stay in the name being typed instead of moving through the tree.
        KeyBinding::new("up", gpui::NoAction {}, edit),
        KeyBinding::new("down", gpui::NoAction {}, edit),
    ];
    if cfg!(target_os = "macos") {
        // As in Finder: Return renames, Cmd+Down opens, Cmd+Backspace moves to the Trash.
        keys.extend([
            KeyBinding::new("enter", Rename, tree),
            KeyBinding::new("cmd-down", Activate, tree),
            // As in Finder: copied, or cut, then pasted into the folder picked.
            KeyBinding::new("cmd-c", CopyFiles, tree),
            KeyBinding::new("cmd-x", CutFiles, tree),
            KeyBinding::new("cmd-v", PasteFiles, tree),
            KeyBinding::new("cmd-backspace", Trash, tree),
            KeyBinding::new("delete", Trash, tree),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("enter", Activate, tree),
            KeyBinding::new("delete", Trash, tree),
            KeyBinding::new("ctrl-c", CopyFiles, tree),
            KeyBinding::new("ctrl-x", CutFiles, tree),
            KeyBinding::new("ctrl-v", PasteFiles, tree),
        ]);
    }
    keys.extend([KeyBinding::new("shift-f10", OpenMenu, tree), KeyBinding::new("ctrl-enter", OpenMenu, tree)]);
    // Last, so that with the menu open its keys win over the tree's (Return renames otherwise).
    keys.extend([
        KeyBinding::new("down", MenuNext, menu),
        KeyBinding::new("up", MenuPrevious, menu),
        KeyBinding::new("enter", MenuConfirm, menu),
        KeyBinding::new("escape", MenuClose, menu),
    ]);
    cx.bind_keys(keys);
}

pub const ROW_HEIGHT: f32 = ui::ROW;
/// Width of the sidebar the tree is drawn in.
pub const TREE_WIDTH: f32 = 280.;
const INDENT: f32 = 14.;
const CHEVRON: &str = "icons/chevron-right.svg";
/// How long a folder's arrow takes to turn when it opens or closes.
const TURN: Duration = Duration::from_millis(160);
/// Never worth showing in a project tree.
const ALWAYS_HIDDEN: &[&str] = &[".git", ".DS_Store", "Thumbs.db", "desktop.ini"];
pub const REVEAL_LABEL: &str = if cfg!(target_os = "macos") {
    "Reveal in Finder"
} else if cfg!(target_os = "windows") {
    "Reveal in File Explorer"
} else {
    "Open Containing Folder"
};

/// Files copied (⌘C) or cut (⌘X) in the files, for ⌘V: one for all windows.
#[derive(Clone)]
struct FileClipboard {
    paths: Vec<PathBuf>,
    cut: bool,
}

impl gpui::Global for FileClipboard {}

/// A file or folder being dragged to another folder.
#[derive(Clone)]
pub struct DraggedEntry {
    path: PathBuf,
    name: SharedString,
    /// Picked along with it, and dragged with it.
    also: Vec<PathBuf>,
}

impl DraggedEntry {
    /// Everything dragged: the one held, and those picked with it.
    pub fn paths(&self) -> Vec<PathBuf> {
        std::iter::once(self.path.clone()).chain(self.also.iter().cloned()).collect()
    }
}

/// What follows the pointer while dragging: the name, as a small pill.
struct EntryGhost {
    name: SharedString,
}

impl Render for EntryGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        div()
            .px(px(10.))
            .py(px(3.))
            .rounded(px(ui::R_CONTROL))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.line_strong)
            .shadow_md()
            .text_size(px(ui::T_MD))
            .text_color(theme.foreground)
            .font_family(cx.global::<crate::fonts::Fonts>().ui.clone())
            .child(self.name.clone())
    }
}

pub enum FileTreeEvent {
    /// Open and move to the file (double-click, Enter).
    Open(PathBuf),
    /// To a line of the open file (one of its symbols, under its row, clicked).
    GoToLine(PathBuf, usize),
    /// Open the file in the other half of the window (⌥-click, Open to the Side).
    OpenToTheSide(PathBuf),
    /// Two files picked, compared: the first against the second.
    Compare(PathBuf, PathBuf),
    /// Show the file but keep the keyboard in the tree (single click, arrows),
    /// so shortcuts like rename and delete act on the tree.
    Preview(PathBuf),
    Created(PathBuf),
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    /// A file or folder is to be renamed: the workspace lets language servers update the
    /// code that names it, then calls [`FileTree::finish_rename`].
    RenameRequested {
        from: PathBuf,
        to: PathBuf,
    },
    Trashed(PathBuf),
    /// Whether to move what's picked to the Trash: asked in the window (see
    /// `trash_prompt`), then [`FileTree::trash_asked`].
    AskToTrash {
        question: String,
        detail: String,
    },
    /// A new terminal, started in this folder.
    OpenTerminal(PathBuf),
    /// Find in Folder…: project search, in this folder only.
    FindInFolder(PathBuf),
    /// Back to the last commit, this file (after asking).
    DiscardChanges(PathBuf, crate::git::FileStatus),
    /// Something to tell the person, like a failed operation.
    Notice(String),
    /// Hide from Files: this path (a folder, if so) kept out, in the project's settings.
    Hide(PathBuf, bool),
    /// Folders dropped from outside (the Finder, Explorer): added to the window, or copied
    /// into `into`, as the person says (files dropped along go in either way).
    FoldersDropped {
        paths: Vec<PathBuf>,
        into: PathBuf,
    },
    /// Remove Folder from Window: this one of its folders.
    RemoveRoot(PathBuf),
}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: SharedString,
    is_dir: bool,
    /// Matched by a `.gitignore`. Still shown, but dimmed: files like `.env`
    /// are ignored by git and still worth opening.
    ignored: bool,
}

enum RowKind {
    Entry(Entry),
    /// Where the name of a new file or folder is typed.
    NewItem {
        is_dir: bool,
    },
    /// One of the open file's functions or types, under its row (`outline.symbols[i]`).
    Symbol(usize),
}

/// A function, type or heading of the open file, as its outline lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: SharedString,
    /// The word that defines it (`fn`, `class`), or the heading's `##`.
    pub kind: &'static str,
    /// Its line (from 0).
    pub row: usize,
    pub depth: usize,
}

/// The open file's outline, shown under its row when opened there.
#[derive(Clone, Debug, PartialEq)]
struct Outline {
    path: PathBuf,
    symbols: Vec<Symbol>,
    /// The one the caret is in.
    current: Option<usize>,
}

struct Row {
    kind: RowKind,
    depth: usize,
    expanded: bool,
    /// Folders that each hold only the next, shown as one row (`src / main / java`): the
    /// first of them, which opens and closes the row, and the names before the last.
    chain: Option<(PathBuf, SharedString)>,
}

#[derive(Clone, PartialEq)]
enum EditKind {
    NewFile { dir: PathBuf },
    NewFolder { dir: PathBuf },
    Rename { path: PathBuf },
}

struct Edit {
    kind: EditKind,
    input: Entity<TextInput>,
    error: Option<String>,
    _subscription: Subscription,
}

/// Where Open in Terminal starts: in a folder, the folder; at a file, its folder; on the
/// empty space below the files, the project's.
fn terminal_dir(target: Option<(&Path, bool)>, root: &Path) -> PathBuf {
    match target {
        Some((path, true)) => path.to_path_buf(),
        Some((path, false)) => path.parent().unwrap_or(root).to_path_buf(),
        None => root.to_path_buf(),
    }
}

/// Whether opening the file with its app would run it: a script or a program (`.sh`,
/// `.command`, or anything executable).
fn runs_when_opened(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    // (On the Mac also what Terminal, Java, the Finder or Automator runs: a `.terminal` file
    // holds a command, a `.fileloc` opens a program.)
    if matches!(
        ext.as_str(),
        "sh" | "command"
            | "tool"
            | "zsh"
            | "bash"
            | "app"
            | "pkg"
            | "mpkg"
            | "terminal"
            | "jar"
            | "fileloc"
            | "inetloc"
            | "webloc"
            | "workflow"
            | "prefpane"
            | "scpt"
            | "applescript"
    ) {
        return true;
    }
    // Windows runs these when they're opened (scripts too: .js and .vbs by Windows Script Host).
    if cfg!(windows)
        && matches!(
            ext.as_str(),
            "exe"
                | "bat"
                | "cmd"
                | "com"
                | "ps1"
                | "msi"
                | "lnk"
                | "vbs"
                | "vbe"
                | "js"
                | "jse"
                | "wsf"
                | "scr"
                | "pif"
                | "reg"
                | "hta"
                | "cpl"
                | "url"
                | "appref-ms"
                | "application"
                | "msc"
                | "settingcontent-ms"
                | "chm"
                | "scf"
                | "library-ms"
                | "wsh"
                | "inf"
                | "jar"
                | "psm1"
                | "vb"
        )
    {
        return true;
    }
    #[cfg(unix)]
    if crate::project_fs::metadata(path).is_ok_and(|m| m.executable()) {
        return true;
    }
    // (A server's file, from Windows: its mode says.)
    #[cfg(not(unix))]
    if crate::remote::is_remote(path) && crate::project_fs::metadata(path).is_ok_and(|m| m.executable()) {
        return true;
    }
    false
}

/// Whether the file is a page or a picture a browser shows (HTML, SVG): it can open there.
pub fn opens_in_browser(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    matches!(ext.as_str(), "html" | "htm" | "xhtml" | "svg")
}

/// Opens the file in the default browser: the app web addresses open in, not the one for
/// the file's kind (an SVG's is Preview; an HTML file's can be an editor, Null itself).
pub fn open_in_browser(path: &Path, cx: &mut App) {
    #[cfg(target_os = "macos")]
    if let Some(browser) = default_browser() {
        crate::tools::command("open").arg("-a").arg(browser).arg(path).spawn().ok();
        return;
    }
    if let Ok(url) = url::Url::from_file_path(path) {
        cx.open_url(url.as_str());
    }
}

/// The app that opens web addresses.
#[cfg(target_os = "macos")]
fn default_browser() -> Option<std::path::PathBuf> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};
    let web = NSURL::URLWithString(&NSString::from_str("https://example.com"))?;
    let app = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&web)?;
    Some(std::path::PathBuf::from(app.path()?.to_string()))
}

#[derive(Clone, Copy, PartialEq)]
enum MenuItem {
    Open,
    OpenToTheSide,
    OpenInBrowser,
    /// In the app the system opens its kind with (Preview, Numbers...).
    OpenWithApp,
    NewFile,
    NewFolder,
    Rename,
    Duplicate,
    CopyPath,
    CopyRelativePath,
    Reveal,
    OpenInTerminal,
    FindInFolder,
    /// Kept out of the files, ⌘P and search, in this project (its settings).
    Hide,
    DiscardChanges,
    CollapseAll,
    Trash,
    /// With several picked: their paths, a line each.
    CopyPaths,
    /// With two files picked: one against the other.
    Compare,
    /// On a folder's heading, with several: the window lets it go (nothing on disk changes).
    RemoveRoot,
}

impl MenuItem {
    fn label(self) -> &'static str {
        match self {
            MenuItem::Open => "Open",
            MenuItem::OpenToTheSide => "Open to the Side",
            MenuItem::OpenInBrowser => "Open in Browser",
            MenuItem::OpenWithApp => "Open with Default App",
            MenuItem::NewFile => "New File…",
            MenuItem::NewFolder => "New Folder…",
            MenuItem::Rename => "Rename…",
            MenuItem::Duplicate => "Duplicate",
            MenuItem::CopyPath => "Copy Path",
            MenuItem::CopyRelativePath => "Copy Relative Path",
            MenuItem::Reveal => REVEAL_LABEL,
            MenuItem::OpenInTerminal => "Open in Terminal",
            MenuItem::FindInFolder => "Find in Folder…",
            MenuItem::Hide => "Hide from Files",
            MenuItem::DiscardChanges => "Discard Changes…",
            MenuItem::CollapseAll => "Collapse All Folders",
            MenuItem::Trash => fs_ops::MOVE_TO_TRASH,
            MenuItem::CopyPaths => "Copy Paths",
            MenuItem::Compare => "Compare the Two",
            MenuItem::RemoveRoot => "Remove Folder from Window",
        }
    }

    fn keys(self) -> Option<&'static str> {
        match self {
            MenuItem::Rename => Some(if cfg!(target_os = "macos") { "↵" } else { "F2" }),
            MenuItem::Trash => Some(if cfg!(target_os = "macos") { "⌘⌫" } else { "Del" }),
            _ => None,
        }
    }

    /// A line is drawn above these, to group the menu.
    fn starts_group(self) -> bool {
        matches!(
            self,
            MenuItem::Rename | MenuItem::CopyPath | MenuItem::DiscardChanges | MenuItem::Trash | MenuItem::RemoveRoot
        )
    }
}

struct Menu {
    /// What was right-clicked. None for the empty space below the files (the project root).
    target: Option<Entry>,
    position: Point<Pixels>,
    items: Vec<MenuItem>,
    selected: Option<usize>,
}

/// The project's files, folders first. Folders are read when first expanded.
pub struct FileTree {
    focus_handle: FocusHandle,
    /// The window's folders, the first its primary one: with several, each is a heading
    /// row (an open or closed folder), its files under it.
    roots: Vec<PathBuf>,
    expanded: HashSet<PathBuf>,
    /// When each folder was last opened or closed, to animate its arrow.
    toggled_at: HashMap<PathBuf, Instant>,
    children: HashMap<PathBuf, Vec<Entry>>,
    /// What the `hide` setting keeps out of the files (`*.pyc`), as written and as rules
    /// (anchored at each folder: `/build/` is each one's own).
    hide: Vec<String>,
    hidden: Vec<(PathBuf, ignore::gitignore::Gitignore)>,
    rows: Vec<Row>,
    /// The open file, highlighted.
    active: Option<PathBuf>,
    /// What keyboard actions and the menu apply to.
    selected: Option<PathBuf>,
    /// Picked along with it: ⌘-click adds one, ⇧-click the ones in between.
    also: Vec<PathBuf>,
    /// Waiting for the question about moving them to the Trash.
    to_trash: Vec<Entry>,
    edit: Option<Edit>,
    menu: Option<Menu>,
    scroll: UniformListScrollHandle,
    /// Files changed since the last commit, and the folders holding any.
    git: HashMap<PathBuf, crate::git::FileStatus>,
    git_folders: HashSet<PathBuf>,
    /// Files a language server finds errors in, and the folders holding any.
    errors: HashSet<PathBuf>,
    error_folders: HashSet<PathBuf>,
    /// Files and folders aren't renamed straight away: the workspace is asked first (see
    /// [`FileTreeEvent::RenameRequested`]).
    pub ask_before_renaming: bool,
    /// What's been typed to go to a file by its name (as in the Finder), and when.
    typed: (String, Instant),
    /// The open file's outline, and whether it's shown under the file.
    outline: Option<Outline>,
    outline_open: bool,
}

impl EventEmitter<FileTreeEvent> for FileTree {}

/// A pause this long starts a new name.
const TYPING_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);

impl FileTree {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut tree = Self {
            focus_handle: cx.focus_handle(),
            expanded: HashSet::from([root.clone()]),
            toggled_at: HashMap::new(),
            hidden: vec![(root.clone(), ignore::gitignore::Gitignore::empty())],
            roots: vec![root],
            children: HashMap::new(),
            hide: Vec::new(),
            rows: Vec::new(),
            active: None,
            selected: None,
            also: Vec::new(),
            to_trash: Vec::new(),
            edit: None,
            menu: None,
            ask_before_renaming: false,
            scroll: UniformListScrollHandle::new(),
            git: HashMap::new(),
            git_folders: HashSet::new(),
            errors: HashSet::new(),
            error_folders: HashSet::new(),
            typed: (String::new(), Instant::now()),
            outline: None,
            outline_open: false,
        };
        tree.rebuild();
        tree
    }

    /// The primary folder.
    pub fn root(&self) -> &Path {
        &self.roots[0]
    }

    /// The folder `path` is in (the innermost), else the primary one.
    fn root_of(&self, path: &Path) -> &Path {
        self.roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.as_os_str().len()).unwrap_or(&self.roots[0])
    }

    fn is_root(&self, path: &Path) -> bool {
        self.roots.iter().any(|r| r == path)
    }

    /// Whether the window has several folders (each a heading row).
    fn several(&self) -> bool {
        self.roots.len() > 1
    }

    /// Whether `folder` is shown as a row: inside a folder of the window, and with several,
    /// those folders' headings too.
    fn shown_as_row(&self, folder: &Path) -> bool {
        self.roots.iter().any(|r| folder.starts_with(r)) && (self.several() || !self.is_root(folder))
    }

    /// The `hide` rules for what's in `dir`: those of its folder.
    fn hidden_for(&self, dir: &Path) -> &ignore::gitignore::Gitignore {
        let root = self.root_of(dir);
        self.hidden.iter().find(|(r, _)| r == root).map(|(_, rules)| rules).unwrap_or(&self.hidden[0].1)
    }

    /// The folders expanded below the window's folders, for the session (headings closed by
    /// hand too, as their folders not being there).
    pub fn expanded_folders(&self) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = self.expanded.iter().filter(|p| !self.is_root(p)).cloned().collect();
        folders.sort();
        folders
    }

    /// Expands folders again, as they were last time.
    pub fn expand_folders(&mut self, folders: &[PathBuf], cx: &mut Context<Self>) {
        // (A server's folders aren't asked about one by one: a gone one just lists nothing.)
        let inside =
            |p: &PathBuf| self.roots.iter().any(|r| p.starts_with(r)) && (crate::remote::is_remote(p) || p.is_dir());
        let folders: Vec<PathBuf> = folders.iter().filter(|p| inside(p)).cloned().collect();
        self.expanded.extend(folders);
        self.rebuild();
        cx.notify();
    }

    pub fn set_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.set_roots(vec![root], cx);
    }

    /// The window's folders, the first primary: a new one starts open. Folders opened in
    /// those that stay, stay open, and what's picked stays picked; a new primary (another
    /// project) starts afresh.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let same_project = roots.first() == self.roots.first();
        let inside = |p: &PathBuf| roots.iter().any(|r| p.starts_with(r));
        if same_project {
            let added: Vec<PathBuf> = roots.iter().filter(|r| !self.roots.contains(r)).cloned().collect();
            self.expanded.retain(|p| inside(p));
            self.expanded.extend(added);
            self.children.retain(|dir, _| inside(dir));
            self.hidden =
                roots.iter().map(|r| (r.clone(), crate::project_index::hidden_rules(r, &self.hide))).collect();
            self.roots = roots;
            if self.active.as_ref().is_some_and(|a| !self.roots.iter().any(|r| a.starts_with(r))) {
                self.active = None;
            }
            if self.selected.as_ref().is_some_and(|s| !self.roots.iter().any(|r| s.starts_with(r))) {
                self.selected = None;
            }
            self.also.clear();
            self.rebuild();
            return cx.notify();
        }
        self.expanded = roots.iter().cloned().collect();
        self.hidden = roots.iter().map(|r| (r.clone(), crate::project_index::hidden_rules(r, &self.hide))).collect();
        self.roots = roots;
        self.children.clear();
        self.active = None;
        self.selected = None;
        self.also.clear();
        self.edit = None;
        self.menu = None;
        self.rebuild();
        cx.notify();
    }

    /// Shows `path` in the files, its folders opened, picked and scrolled to.
    pub fn show_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.expand_to(path);
        self.selected = Some(path.to_path_buf());
        self.also.clear();
        self.rebuild();
        self.reveal_selected();
        cx.notify();
    }

    /// Highlights `path` and expands its folders so it's visible.
    pub fn set_active(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        // Already the one shown and picked, and in view (not in a folder closed since): nothing
        // to lay out again.
        if self.active == path
            && path.is_some()
            && self.selected == path
            && self.also.is_empty()
            && self.selected_ix().is_some()
        {
            return;
        }
        if let Some(path) = &path {
            self.expand_to(path);
            // Another file shown: the one picked now (not along with others picked before).
            if self.selected.as_ref() != Some(path) {
                self.also.clear();
            }
            self.selected = Some(path.clone());
        }
        self.active = path;
        self.rebuild();
        self.reveal_selected();
        cx.notify();
    }

    fn expand_to(&mut self, path: &Path) {
        let root = self.root_of(path).to_path_buf();
        if let Ok(relative) = path.strip_prefix(&root) {
            // (With several folders, its heading opens too.)
            self.expanded.insert(root.clone());
            let mut dir = root.clone();
            for part in relative.parent().into_iter().flat_map(Path::components) {
                dir.push(part);
                self.expanded.insert(dir.clone());
            }
        }
    }

    /// The `hide` setting: what it keeps out goes from the files at once (and comes back).
    pub fn set_hidden(&mut self, hide: &[String], cx: &mut Context<Self>) {
        if self.hide == hide {
            return;
        }
        self.hide = hide.to_vec();
        self.hidden = self.roots.iter().map(|r| (r.clone(), crate::project_index::hidden_rules(r, hide))).collect();
        self.children.clear();
        self.rebuild();
        cx.notify();
    }

    /// Re-reads the folders affected by changes on disk (from the file watcher).
    pub fn refresh(&mut self, changed: &[PathBuf], cx: &mut Context<Self>) {
        let mut stale = false;
        for path in changed {
            for dir in [Some(path.as_path()), path.parent()].into_iter().flatten() {
                stale |= self.children.remove(dir).is_some();
            }
        }
        if stale {
            self.rebuild();
            cx.notify();
        }
    }

    /// The folder's entries, folders first. Everything inside an ignored folder is ignored
    /// (dimmed) too: `node_modules/x` as well as `node_modules`.
    fn read_dir(dir: &Path, inside_ignored: bool, hidden: &ignore::gitignore::Gitignore) -> Vec<Entry> {
        if crate::remote::is_remote(dir) {
            return Self::read_server_dir(dir, inside_ignored, hidden);
        }
        let visible: HashSet<PathBuf> = ignore::WalkBuilder::new(dir)
            .max_depth(Some(1))
            .hidden(false)
            .build()
            .filter_map(Result::ok)
            .filter(|e| e.depth() == 1)
            .map(|e| e.into_path())
            .collect();
        let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut entries: Vec<Entry> = read
            .filter_map(Result::ok)
            .filter(|e| !ALWAYS_HIDDEN.contains(&e.file_name().to_string_lossy().as_ref()))
            .filter_map(|e| {
                let path = e.path();
                // The entry's own type, without another look at the disk (links: what they point to).
                let is_dir = e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && path.is_dir()));
                if hidden.matched(&path, is_dir).is_ignore() {
                    return None;
                }
                Some(Entry {
                    name: e.file_name().to_string_lossy().into_owned().into(),
                    is_dir,
                    ignored: inside_ignored || !visible.contains(&path),
                    path,
                })
            })
            .collect();
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        entries
    }

    /// A server's folder (see `read_dir`): git's rules from the `.gitignore`s here and in the
    /// folders above, up to the repository's (those their listings show, read).
    fn read_server_dir(dir: &Path, inside_ignored: bool, hidden: &ignore::gitignore::Gitignore) -> Vec<Entry> {
        let Ok(listed) = crate::project_fs::read_dir(dir) else { return Vec::new() };
        let mut levels = Vec::new();
        let mut at = Some(dir);
        while let Some(folder) = at.filter(|f| crate::remote::is_remote(f)) {
            let file = folder.join(".gitignore");
            if crate::project_fs::exists_now(&file, false)
                && let Ok(text) = crate::project_fs::read_to_string(&file)
            {
                levels.push(crate::project_index::rules_from(folder, &[text]));
            }
            if crate::project_fs::exists_now(&folder.join(".git"), false) {
                break;
            }
            at = folder.parent();
        }
        // (The nearest `.gitignore` that says something decides.)
        let ignored = |path: &Path, is_dir: bool| {
            levels.iter().find_map(|rules| match rules.matched(path, is_dir) {
                ignore::Match::Ignore(_) => Some(true),
                ignore::Match::Whitelist(_) => Some(false),
                ignore::Match::None => None,
            }) == Some(true)
        };
        let mut entries: Vec<Entry> = listed
            .into_iter()
            .filter_map(|(path, meta)| {
                let name = path.file_name()?.to_string_lossy().into_owned();
                if ALWAYS_HIDDEN.contains(&name.as_str()) || hidden.matched(&path, meta.is_dir()).is_ignore() {
                    return None;
                }
                Some(Entry {
                    name: name.into(),
                    is_dir: meta.is_dir(),
                    ignored: inside_ignored || ignored(&path, meta.is_dir()),
                    path,
                })
            })
            .collect();
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        entries
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        if !self.several() {
            let root = self.roots[0].clone();
            self.push_new_item_row(&root, 0);
            self.push_children(&root, 0);
            return;
        }
        // Several folders: each a heading (an open or closed folder), its files under it.
        for root in self.roots.clone() {
            let expanded = self.expanded.contains(&root);
            let entry = Entry {
                name: crate::roots::ProjectRoots::label_among(&self.roots, &root).into(),
                is_dir: true,
                ignored: false,
                path: root.clone(),
            };
            self.rows.push(Row { kind: RowKind::Entry(entry), depth: 0, expanded, chain: None });
            if expanded {
                self.push_new_item_row(&root, 1);
                self.push_children(&root, 1);
            }
        }
    }

    fn push_new_item_row(&mut self, dir: &Path, depth: usize) {
        match self.edit.as_ref().map(|e| &e.kind) {
            Some(EditKind::NewFile { dir: d }) if d == dir => {
                self.rows.push(Row { kind: RowKind::NewItem { is_dir: false }, depth, expanded: false, chain: None })
            }
            Some(EditKind::NewFolder { dir: d }) if d == dir => {
                self.rows.push(Row { kind: RowKind::NewItem { is_dir: true }, depth, expanded: false, chain: None })
            }
            _ => {}
        }
    }

    fn push_children(&mut self, dir: &Path, depth: usize) {
        self.push_children_of(dir, depth, false);
    }

    fn push_children_of(&mut self, dir: &Path, depth: usize, inside_ignored: bool) {
        let entries = match self.children.get(dir) {
            Some(entries) => entries.clone(),
            None => {
                let read = Self::read_dir(dir, inside_ignored, self.hidden_for(dir));
                self.children.insert(dir.to_path_buf(), read.clone());
                read
            }
        };
        for mut entry in entries {
            let expanded = entry.is_dir && self.expanded.contains(&entry.path);
            // Open, and holding only a folder: that folder joins this row, and so on down.
            let mut chain: Option<(PathBuf, String)> = None;
            // The folders gone through, as they really are: a link back up ends the chain.
            let mut seen: Vec<PathBuf> = Vec::new();
            while expanded && !self.new_item_in(&entry.path) {
                // (A server's folders as they're named: no asking each where it leads. A
                // chain that long is a link going round.)
                let real = if crate::remote::is_remote(&entry.path) {
                    Ok(entry.path.clone())
                } else {
                    dunce::canonicalize(&entry.path)
                };
                match real {
                    Ok(real) if !seen.contains(&real) && seen.len() < 64 => seen.push(real),
                    _ => break,
                }
                let inner = match self.children.get(&entry.path) {
                    Some(inner) => inner.clone(),
                    None => {
                        let read = Self::read_dir(&entry.path, entry.ignored, self.hidden_for(&entry.path));
                        self.children.insert(entry.path.clone(), read.clone());
                        read
                    }
                };
                let [only] = inner.as_slice() else { break };
                if !only.is_dir {
                    break;
                }
                let (_, names) = chain.get_or_insert_with(|| (entry.path.clone(), String::new()));
                names.push_str(&entry.name);
                names.push_str(" / ");
                entry = only.clone();
            }
            let chain = chain.map(|(head, names)| (head, names.into()));
            let (path, ignored) = (entry.path.clone(), entry.ignored);
            let is_dir = entry.is_dir;
            self.rows.push(Row { kind: RowKind::Entry(entry), depth, expanded, chain });
            // The open file's outline, under it, when opened there.
            if !is_dir
                && self.outline_open
                && let Some(outline) = self.outline.as_ref().filter(|o| o.path == path)
            {
                let symbols: Vec<Row> = outline
                    .symbols
                    .iter()
                    .enumerate()
                    .map(|(i, s)| Row {
                        kind: RowKind::Symbol(i),
                        depth: depth + 1 + s.depth.min(6),
                        expanded: false,
                        chain: None,
                    })
                    .collect();
                self.rows.extend(symbols);
            }
            if expanded {
                self.push_new_item_row(&path, depth + 1);
                self.push_children_of(&path, depth + 1, ignored);
            }
        }
    }

    /// Whether a new file or folder is being named in `dir`.
    fn new_item_in(&self, dir: &Path) -> bool {
        matches!(
            self.edit.as_ref().map(|e| &e.kind),
            Some(EditKind::NewFile { dir: d } | EditKind::NewFolder { dir: d }) if d == dir
        )
    }

    /// The folder `path`'s row: the folder that opens and closes it (a joined row's first),
    /// and whether it's open.
    fn folder_row(&self, path: &Path) -> (PathBuf, bool) {
        let row = self.rows.iter().find(|r| matches!(&r.kind, RowKind::Entry(e) if e.path == path));
        match row {
            Some(row) => {
                (row.chain.as_ref().map_or_else(|| path.to_path_buf(), |(head, _)| head.clone()), row.expanded)
            }
            None => (path.to_path_buf(), self.expanded.contains(path)),
        }
    }

    /// Opens or closes a folder's row. A joined row closing goes back to its first folder
    /// alone, which stays selected.
    fn toggle_row(&mut self, path: &Path, cx: &mut Context<Self>) {
        let (head, open) = self.folder_row(path);
        if open && head != path && self.selected.as_deref() == Some(path) {
            self.selected = Some(head.clone());
        }
        self.toggle(&head, cx);
        // Opened into a joined row: the selection goes along to it.
        if !open && self.selected.as_deref() == Some(head.as_path()) && self.selected_ix().is_none() {
            let joined = self.rows.iter().find_map(|r| match (&r.kind, &r.chain) {
                (RowKind::Entry(e), Some((h, _))) if *h == head => Some(e.path.clone()),
                _ => None,
            });
            if joined.is_some() {
                self.selected = joined;
                cx.notify();
            }
        }
    }

    /// What a row shows: a joined row's folders, then its name.
    fn row_label(&self, ix: usize) -> Option<String> {
        let row = self.rows.get(ix)?;
        let RowKind::Entry(entry) = &row.kind else { return None };
        Some(match &row.chain {
            Some((_, names)) => format!("{names}{}", entry.name),
            None => entry.name.to_string(),
        })
    }

    /// Scrolls the selected row into view, the least needed.
    fn reveal_selected(&mut self) {
        if let Some(ix) = self.selected_ix() {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
    }

    /// The names shown, in order.
    #[cfg(test)]
    pub fn shown_names(&self) -> Vec<String> {
        (0..self.rows.len()).filter_map(|i| self.entry_at(i)).map(|e| e.name.to_string()).collect()
    }

    /// The symbols shown under the open file, in order.
    #[cfg(test)]
    pub fn shown_symbols(&self) -> Vec<String> {
        let Some(outline) = &self.outline else { return Vec::new() };
        self.rows
            .iter()
            .filter_map(|r| match r.kind {
                RowKind::Symbol(i) => outline.symbols.get(i).map(|s| s.name.to_string()),
                _ => None,
            })
            .collect()
    }

    fn entry_at(&self, ix: usize) -> Option<&Entry> {
        match &self.rows.get(ix)?.kind {
            RowKind::Entry(entry) => Some(entry),
            RowKind::NewItem { .. } | RowKind::Symbol(_) => None,
        }
    }

    /// The open file's outline (`path`'s symbols, the caret in `current`): shown under its
    /// row when that's opened. Laid out again only when something changed.
    pub fn set_outline(
        &mut self,
        path: Option<PathBuf>,
        symbols: Vec<Symbol>,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let outline = path.map(|path| Outline { path, symbols, current });
        if outline == self.outline {
            return;
        }
        // (Only the caret's place changed: the row it's on brought into view.)
        let moved =
            matches!((&outline, &self.outline), (Some(a), Some(b)) if a.path == b.path && a.symbols == b.symbols);
        self.outline = outline;
        if self.outline_open {
            self.rebuild();
            if moved {
                self.reveal_current_symbol();
            }
            cx.notify();
        }
    }

    /// The outline under the open file, shown or not (and the file brought into view).
    pub fn show_outline(&mut self, open: bool, cx: &mut Context<Self>) {
        self.outline_open = open;
        if let Some(path) = self.outline.as_ref().map(|o| o.path.clone()).filter(|_| open) {
            self.expand_to(&path);
        }
        self.rebuild();
        if open {
            self.reveal_current_symbol();
        }
        cx.notify();
    }

    pub fn outline_open(&self) -> bool {
        self.outline_open
    }

    /// The symbol the caret is in, in view.
    fn reveal_current_symbol(&mut self) {
        let Some(current) = self.outline.as_ref().and_then(|o| o.current) else { return };
        if let Some(ix) = self.rows.iter().position(|r| matches!(r.kind, RowKind::Symbol(i) if i == current)) {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
    }

    fn selected_ix(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().position(|r| matches!(&r.kind, RowKind::Entry(e) if &e.path == selected))
    }

    fn selected_entry(&self) -> Option<Entry> {
        self.selected_ix().and_then(|ix| self.entry_at(ix)).cloned()
    }

    /// How far a folder's arrow has turned: 0 points right (closed), 1 points down (open).
    /// Also says whether it's still turning.
    fn chevron_turn(&self, path: &Path, expanded: bool) -> (f32, bool) {
        let target = if expanded { 1. } else { 0. };
        let Some(at) = self.toggled_at.get(path) else { return (target, false) };
        let t = (at.elapsed().as_secs_f32() / TURN.as_secs_f32()).min(1.);
        let eased = 1. - (1. - t).powi(3);
        (1. - target + (2. * target - 1.) * eased, t < 1.)
    }

    fn toggle(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_path_buf());
        }
        self.toggled_at.insert(path.to_path_buf(), Instant::now());
        self.rebuild();
        cx.notify();
    }

    fn click(
        &mut self,
        ix: usize,
        click_count: usize,
        modifiers: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.entry_at(ix).cloned() else { return };
        // ⌥-click on a file: in the other half of the window.
        if modifiers.alt && !entry.is_dir && !modifiers.secondary() && !modifiers.shift {
            self.also.clear();
            self.selected = Some(entry.path.clone());
            self.menu = None;
            cx.emit(FileTreeEvent::OpenToTheSide(entry.path));
            return cx.notify();
        }
        // ⌘-click picks one more (or lets one go); ⇧-click, all from the one picked to here.
        if modifiers.secondary() || modifiers.shift {
            self.menu = None;
            window.focus(&self.focus_handle);
            if modifiers.shift {
                let anchor = self.selected_ix().unwrap_or(ix);
                let (from, to) = (anchor.min(ix), anchor.max(ix));
                self.also = (from..=to)
                    .filter(|&i| i != anchor)
                    .filter_map(|i| self.entry_at(i).map(|e| e.path.clone()))
                    .collect();
                if self.selected.is_none() {
                    self.selected = Some(entry.path);
                }
            } else if self.selected.as_ref() == Some(&entry.path) {
                self.selected = self.also.pop();
            } else if let Some(i) = self.also.iter().position(|p| *p == entry.path) {
                self.also.remove(i);
            } else {
                self.also.extend(self.selected.take());
                self.selected = Some(entry.path);
            }
            return cx.notify();
        }
        self.also.clear();
        self.selected = Some(entry.path.clone());
        self.menu = None;
        window.focus(&self.focus_handle);
        if entry.is_dir {
            if click_count == 1 {
                self.toggle_row(&entry.path, cx);
            }
        } else if click_count >= 2 {
            cx.emit(FileTreeEvent::Open(entry.path));
        } else {
            cx.emit(FileTreeEvent::Preview(entry.path));
        }
        cx.notify();
    }

    // ---------- keyboard ----------

    /// Letters typed with the files focused go to the first one shown whose name starts with
    /// them (from the one selected on), as in the Finder; a pause starts over.
    fn type_to_select(&mut self, event: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if self.edit.is_some() || self.menu.is_some() || keys.modifiers.control || keys.modifiers.platform {
            return;
        }
        let Some(typed) = keys.key_char.as_deref().filter(|t| t.chars().all(|c| !c.is_control()) && *t != " ") else {
            return;
        };
        let (so_far, at) = &mut self.typed;
        if at.elapsed() > TYPING_PAUSE {
            so_far.clear();
        }
        so_far.push_str(&typed.to_lowercase());
        *at = Instant::now();
        let wanted = so_far.clone();
        // The same letter again goes on to the next name with it (as in the Finder).
        let again = wanted.len() > 1 && wanted.chars().all(|c| wanted.starts_with(c));
        let prefix = if again { &wanted[..wanted.chars().next().map_or(1, char::len_utf8)] } else { &wanted[..] };
        let current = self.selected_ix().unwrap_or(0);
        let start = if again { current + 1 } else { current };
        let rows = self.rows.len();
        let found = (0..rows)
            .map(|i| (start + i) % rows.max(1))
            .find(|&ix| self.row_label(ix).is_some_and(|label| label.to_lowercase().starts_with(prefix)));
        if let Some(ix) = found {
            self.also.clear();
            self.selected = self.entry_at(ix).map(|e| e.path.clone());
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Nothing shown by that name: a file in a closed folder (the project's files as ⌘P
        // lists them), the one nearest the top, its folders opened.
        let deeper = crate::palette::files_listed(&self.roots)
            .into_iter()
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(prefix)))
            .min_by_key(|p| (p.components().count(), p.clone()));
        if let Some(path) = deeper {
            self.expand_to(&path);
            self.also.clear();
            self.selected = Some(path);
            self.rebuild();
            self.reveal_selected();
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn select_offset(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.also.clear();
        let entries: Vec<usize> = (0..self.rows.len()).filter(|&i| self.entry_at(i).is_some()).collect();
        if entries.is_empty() {
            return;
        }
        let current = self.selected_ix().and_then(|ix| entries.iter().position(|&i| i == ix));
        let next = match current {
            Some(i) => (i as isize + delta).clamp(0, entries.len() as isize - 1) as usize,
            None => 0,
        };
        let ix = entries[next];
        self.selected = self.entry_at(ix).map(|e| e.path.clone());
        // Moving down keeps the row at the bottom edge, moving up at the top: never a jump.
        self.scroll.scroll_to_item(ix, if delta > 0 { ScrollStrategy::Bottom } else { ScrollStrategy::Top });
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.select_offset(1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.select_offset(-1, cx);
    }

    fn expand_or_open(&mut self, _: &ExpandOrOpen, _: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else { return };
        if entry.is_dir {
            if !self.folder_row(&entry.path).1 {
                self.toggle_row(&entry.path, cx);
            }
        } else {
            cx.emit(FileTreeEvent::Preview(entry.path));
        }
    }

    fn collapse(&mut self, _: &Collapse, _: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else { return };
        if entry.is_dir && self.folder_row(&entry.path).1 {
            self.toggle_row(&entry.path, cx);
        } else if let Some(parent) = entry.path.parent().filter(|p| self.shown_as_row(p)) {
            // On a file or closed folder, Left goes up to the parent folder (alone).
            self.also.clear();
            self.selected = Some(parent.to_path_buf());
            self.reveal_selected();
            cx.notify();
        }
    }

    fn activate(&mut self, _: &Activate, _: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else { return };
        if entry.is_dir {
            self.toggle_row(&entry.path, cx);
        } else {
            cx.emit(FileTreeEvent::Open(entry.path));
        }
    }

    // ---------- creating and renaming ----------

    /// The folder new items go into for a target: itself if it's a folder, else its folder.
    fn dir_for(&self, target: Option<&Entry>) -> PathBuf {
        match target {
            Some(e) if e.is_dir => e.path.clone(),
            Some(e) => e.path.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root().to_path_buf()),
            None => self.root().to_path_buf(),
        }
    }

    fn start_edit(&mut self, kind: EditKind, initial: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let input = cx.new(|cx| {
            let mut input = TextInput::new("Name", cx);
            input.set_text(initial, cx);
            // For a rename, select the name without its extension, like Finder does.
            if let Some(dot) = initial.rfind('.').filter(|&i| i > 0) {
                input.select_range(0..dot, cx);
            }
            input
        });
        let subscription = cx.subscribe(&input, |this, _, TextInputEvent::Changed, cx| {
            if let Some(edit) = &mut this.edit {
                edit.error = None;
                cx.notify();
            }
        });
        if let EditKind::NewFile { dir } | EditKind::NewFolder { dir } = &kind
            && (self.several() || !self.is_root(dir))
        {
            self.expanded.insert(dir.clone());
        }
        self.edit = Some(Edit { kind, input: input.clone(), error: None, _subscription: subscription });
        self.rebuild();
        if let Some(ix) =
            self.rows.iter().position(|r| matches!(r.kind, RowKind::NewItem { .. })).or(self.selected_ix())
        {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Top);
        }
        window.focus(&input.focus_handle(cx));
        cx.notify();
    }

    pub fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.dir_for(self.selected_entry().as_ref());
        self.start_edit(EditKind::NewFile { dir }, "", window, cx);
    }

    pub fn new_folder(&mut self, _: &NewFolder, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.dir_for(self.selected_entry().as_ref());
        self.start_edit(EditKind::NewFolder { dir }, "", window, cx);
    }

    pub fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        // (A folder of the window's: not renamed from its heading.)
        if let Some(entry) = self.selected_entry().filter(|e| !self.is_root(&e.path)) {
            self.start_edit(EditKind::Rename { path: entry.path }, &entry.name, window, cx);
        }
    }

    fn commit_edit(&mut self, _: &CommitEdit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &self.edit else { return };
        let name = edit.input.read(cx).text().to_string();
        let result = match &edit.kind {
            EditKind::NewFile { dir } => fs_ops::create_file(dir, &name).map(|p| (None, p)),
            EditKind::NewFolder { dir } => fs_ops::create_dir(dir, &name).map(|p| (None, p)),
            // A rename waits for the workspace (the code naming it may need updating first).
            EditKind::Rename { path } if self.ask_before_renaming => {
                let from = path.clone();
                match fs_ops::rename_target(&from, &name) {
                    Ok(to) => {
                        self.edit = None;
                        self.rebuild();
                        window.focus(&self.focus_handle);
                        if to != from {
                            cx.emit(FileTreeEvent::RenameRequested { from, to });
                        }
                    }
                    Err(error) => {
                        if let Some(edit) = &mut self.edit {
                            edit.error = Some(error);
                        }
                    }
                }
                return cx.notify();
            }
            EditKind::Rename { path } => fs_ops::rename(path, &name).map(|p| (Some(path.clone()), p)),
        };
        match result {
            Ok((from, path)) => {
                // (On a server too: asked there.)
                let is_file = crate::project_fs::is_file(&path);
                self.edit = None;
                self.children.clear();
                self.expand_to(&path);
                self.selected = Some(path.clone());
                self.rebuild();
                self.reveal_selected();
                window.focus(&self.focus_handle);
                match from {
                    Some(from) if from != path => cx.emit(FileTreeEvent::Renamed { from, to: path }),
                    Some(_) => {}
                    None if is_file => cx.emit(FileTreeEvent::Created(path)),
                    None => {}
                }
            }
            Err(error) => {
                if let Some(edit) = &mut self.edit {
                    edit.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    /// A file or folder dropped on a folder: it moves there (through the workspace, which
    /// lets language servers update the code naming it).
    fn drop_into(&mut self, dragged: &DraggedEntry, dir: PathBuf, cx: &mut Context<Self>) {
        self.move_into(dragged.paths(), dir, cx);
    }

    /// ⌘C, ⌘X: what's picked, to paste into a folder (⌘V), copied there or moved.
    fn copy_files(&mut self, _: &CopyFiles, _: &mut Window, cx: &mut Context<Self>) {
        self.keep_files(false, cx);
    }

    fn cut_files(&mut self, _: &CutFiles, _: &mut Window, cx: &mut Context<Self>) {
        self.keep_files(true, cx);
    }

    fn keep_files(&mut self, cut: bool, cx: &mut Context<Self>) {
        // (A folder of the window's is copied, never cut away from it.)
        let paths: Vec<PathBuf> =
            self.picked().into_iter().map(|e| e.path).filter(|p| !cut || !self.is_root(p)).collect();
        if paths.is_empty() {
            return;
        }
        let what = match paths.as_slice() {
            [one] => one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            many => crate::i18n::t_with("{0} items", &[("0", &(many.len()).to_string())]),
        };
        let note = if cut {
            format!("{what}: {} in a folder moves it there.", crate::ui::keys(&PasteFiles, "⌘V", cx))
        } else {
            crate::i18n::t_with("Copied {what}.", &[("what", &what.to_string())])
        };
        cx.set_global(FileClipboard { paths, cut });
        cx.emit(FileTreeEvent::Notice(note));
    }

    /// ⌘V: what was copied, into the folder picked (or the picked file's), beside what has
    /// the same name; what was cut, moved there.
    fn paste_files(&mut self, _: &PasteFiles, _: &mut Window, cx: &mut Context<Self>) {
        let Some(FileClipboard { paths, cut }) = cx.try_global::<FileClipboard>().cloned() else { return };
        let dir = self.dir_for(self.selected_entry().as_ref());
        let paths: Vec<PathBuf> = paths.into_iter().filter(|p| crate::project_fs::exists(p)).collect();
        if paths.is_empty() {
            cx.remove_global::<FileClipboard>();
            return cx.emit(FileTreeEvent::Notice("What was copied isn't there any more".into()));
        }
        if cut {
            // Kept while nothing moves (pasted where it already is, or into itself).
            if paths.iter().all(|p| p.parent() == Some(dir.as_path()) || dir.starts_with(p)) {
                return;
            }
            cx.remove_global::<FileClipboard>();
            self.move_into(paths, dir, cx);
        } else {
            self.copy_in(&paths, &dir, cx);
        }
    }

    /// Moves `paths` into `dir` (see `drop_into`).
    fn move_into(&mut self, paths: Vec<PathBuf>, dir: PathBuf, cx: &mut Context<Self>) {
        // (The window's own folders stay where they are.)
        let paths: Vec<PathBuf> = paths.into_iter().filter(|p| !self.is_root(p)).collect();
        // Two with one name (`a/index.ts`, `b/index.ts`) can't both go there: none go.
        let mut names = HashSet::new();
        if let Some(twice) = paths.iter().filter_map(|p| p.file_name()).find(|name| !names.insert(*name)) {
            let message = crate::i18n::t_with(
                "Two of these are called {0}: they can't share a folder",
                &[("0", (twice.to_string_lossy()).as_ref())],
            );
            return cx.emit(FileTreeEvent::Notice(message));
        }
        // Each of what's dragged: those already there stay.
        for path in paths {
            if path.parent() == Some(dir.as_path()) {
                continue;
            }
            match fs_ops::move_target(&path, &dir) {
                Err(message) => cx.emit(FileTreeEvent::Notice(message)),
                Ok(to) if self.ask_before_renaming => cx.emit(FileTreeEvent::RenameRequested { from: path, to }),
                Ok(to) => {
                    if let Err(message) = self.finish_rename(&path, &to, cx) {
                        cx.emit(FileTreeEvent::Notice(message));
                    }
                }
            }
        }
        self.also.clear();
    }

    /// The last of the window's folders: what's at the bottom of the files.
    fn last_root(&self) -> PathBuf {
        self.roots.last().cloned().unwrap_or_default()
    }

    /// Dropped from outside: files are copied in; folders, the workspace asks (add them to
    /// the window, or copy them in).
    fn dropped_in(&mut self, paths: &[PathBuf], dir: &Path, cx: &mut Context<Self>) {
        if paths.iter().any(|p| p.is_dir()) {
            return cx.emit(FileTreeEvent::FoldersDropped { paths: paths.to_vec(), into: dir.to_path_buf() });
        }
        self.copy_in(paths, dir, cx);
    }

    /// Files and folders dropped from the Finder on a folder: copied into it (beside what
    /// has the same name, never over it), the last one chosen.
    pub fn copy_in(&mut self, paths: &[PathBuf], dir: &Path, cx: &mut Context<Self>) {
        let mut problems = Vec::new();
        for path in paths {
            match fs_ops::copy_into(path, dir) {
                Ok(copy) => {
                    self.expand_to(&copy);
                    self.selected = Some(copy);
                }
                Err(problem) => problems.push(problem),
            }
        }
        self.children.clear();
        self.rebuild();
        self.reveal_selected();
        if !problems.is_empty() {
            cx.emit(FileTreeEvent::Notice(problems.join("; ")));
        }
        cx.notify();
    }

    /// Renames what the workspace was asked about (see [`FileTreeEvent::RenameRequested`]).
    pub fn finish_rename(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) -> Result<(), String> {
        // A new name in the same folder, or (dragged) the same name in another.
        let to = fs_ops::move_path(from, to)?;
        self.children.clear();
        self.expand_to(&to);
        // Picked ones keep their paths only while they're where they were: a moved one's go.
        self.also.retain(|p| !p.starts_with(from));
        self.selected = Some(to.clone());
        self.rebuild();
        self.reveal_selected();
        cx.emit(FileTreeEvent::Renamed { from: from.to_path_buf(), to });
        cx.notify();
        Ok(())
    }

    fn cancel_edit(&mut self, _: &CancelEdit, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        self.rebuild();
        window.focus(&self.focus_handle);
        cx.notify();
    }

    // ---------- other operations ----------

    fn duplicate(&mut self, _: &Duplicate, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry().filter(|e| !self.is_root(&e.path)) else { return };
        match fs_ops::duplicate(&entry.path) {
            // The copy made ("name copy.rs"), its name asked for at once: typed over, or
            // Return to keep it.
            Ok(copy) => {
                self.children.clear();
                self.selected = Some(copy.clone());
                self.rebuild();
                let name = copy.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.start_edit(EditKind::Rename { path: copy }, &name, window, cx);
                cx.notify();
            }
            Err(message) => cx.emit(FileTreeEvent::Notice(message)),
        }
    }

    /// What's picked: the selected row and those picked with it, in the order shown; a
    /// file or folder inside a picked folder goes with it, so isn't counted again.
    fn picked(&self) -> Vec<Entry> {
        let chosen: HashSet<&PathBuf> = self.also.iter().chain(&self.selected).collect();
        let all: Vec<&Entry> =
            (0..self.rows.len()).filter_map(|i| self.entry_at(i)).filter(|e| chosen.contains(&e.path)).collect();
        let folders: HashSet<&Path> = all.iter().filter(|e| e.is_dir).map(|e| e.path.as_path()).collect();
        all.into_iter().filter(|e| !e.path.ancestors().skip(1).any(|a| folders.contains(a))).cloned().collect()
    }

    pub fn trash(&mut self, _: &Trash, window: &mut Window, cx: &mut Context<Self>) {
        // (A folder of the window's isn't trashed from its heading.)
        let mut picked: Vec<Entry> = self.picked().into_iter().filter(|e| !self.is_root(&e.path)).collect();
        if picked.len() <= 1 {
            picked = self.selected_entry().filter(|e| !self.is_root(&e.path)).into_iter().collect();
        }
        let (question, detail) = match picked.as_slice() {
            [] => return,
            [entry] => (
                crate::i18n::t_with(
                    if entry.is_dir {
                        "Move the folder “{1}” to the {2}?"
                    } else {
                        "Move the file “{1}” to the {2}?"
                    },
                    &[("1", entry.name.as_ref()), ("2", crate::i18n::t(fs_ops::TRASH).as_ref())],
                ),
                crate::i18n::t_with(
                    "You can restore it from the {0}.",
                    &[("0", crate::i18n::t(fs_ops::TRASH).as_ref())],
                ),
            ),
            several => (
                crate::i18n::t_with(
                    "Move these {0} items to the {1}?",
                    &[("0", &(several.len()).to_string()), ("1", crate::i18n::t(fs_ops::TRASH).as_ref())],
                ),
                crate::i18n::t_with(
                    "You can restore them from the {0}.",
                    &[("0", crate::i18n::t(fs_ops::TRASH).as_ref())],
                ),
            ),
        };
        self.to_trash = picked;
        if cx.global::<crate::settings::Settings>().confirm_trash {
            cx.emit(FileTreeEvent::AskToTrash { question, detail });
        } else {
            self.trash_asked(true, window, cx);
        }
    }

    /// The question about the Trash answered: what was picked moved there, or left.
    pub fn trash_asked(&mut self, trash: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picked = std::mem::take(&mut self.to_trash);
        if !trash || picked.is_empty() {
            return window.focus(&self.focus_handle);
        }
        if let [entry] = picked.as_slice() {
            return self.trash_now(entry, window, cx);
        }
        let first = self.rows.iter().position(|r| matches!(&r.kind, RowKind::Entry(e) if e.path == picked[0].path));
        let mut moved = 0;
        let mut problems = Vec::new();
        for entry in &picked {
            match fs_ops::move_to_trash(&entry.path) {
                Ok(()) => {
                    moved += 1;
                    if let Some(parent) = entry.path.parent() {
                        self.children.remove(parent);
                    }
                    cx.emit(FileTreeEvent::Trashed(entry.path.clone()));
                }
                Err(message) => problems.push(message),
            }
        }
        self.also.clear();
        self.rebuild();
        let next = first.unwrap_or(0).min(self.rows.len().saturating_sub(1));
        self.selected = self.entry_at(next).map(|e| e.path.clone());
        window.focus(&self.focus_handle);
        // One line says it all (a second would replace the first).
        let mut notice = match moved {
            0 => String::new(),
            1 => crate::i18n::t_with("Moved 1 item to the {0}", &[("0", crate::i18n::t(fs_ops::TRASH).as_ref())]),
            n => crate::i18n::t_with(
                "Moved {n} items to the {0}",
                &[("n", &n.to_string()), ("0", crate::i18n::t(fs_ops::TRASH).as_ref())],
            ),
        };
        if !problems.is_empty() {
            if !notice.is_empty() {
                notice.push_str(" · ");
            }
            notice.push_str(&problems.join("; "));
        } else if !notice.is_empty() {
            notice.push('.');
        }
        cx.emit(FileTreeEvent::Notice(notice));
        cx.notify();
    }

    fn trash_now(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        // Keep a place in the tree for the keyboard: the row that takes its spot.
        let ix =
            self.rows.iter().position(|r| matches!(&r.kind, RowKind::Entry(e) if e.path == entry.path)).unwrap_or(0);
        match fs_ops::move_to_trash(&entry.path) {
            Ok(()) => {
                if let Some(parent) = entry.path.parent() {
                    self.children.remove(parent);
                }
                self.rebuild();
                let next = ix.min(self.rows.len().saturating_sub(1));
                self.selected = self.entry_at(next).map(|e| e.path.clone());
                window.focus(&self.focus_handle);
                cx.emit(FileTreeEvent::Trashed(entry.path.clone()));
                cx.emit(FileTreeEvent::Notice(crate::i18n::t_with(
                    "Moved {0} to the {1}.",
                    &[("0", entry.name.as_ref()), ("1", crate::i18n::t(fs_ops::TRASH).as_ref())],
                )));
                cx.notify();
            }
            Err(message) => cx.emit(FileTreeEvent::Notice(message)),
        }
    }

    fn copy_path(&mut self, _: &CopyPath, _: &mut Window, cx: &mut Context<Self>) {
        let path = self.selected_entry().map(|e| e.path).unwrap_or_else(|| self.root().to_path_buf());
        crate::system_clipboard::write(cx, ClipboardItem::new_string(path.display().to_string()));
    }

    fn copy_relative_path(&mut self, _: &CopyRelativePath, _: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected_entry() else { return };
        let relative = entry.path.strip_prefix(self.root_of(&entry.path)).unwrap_or(&entry.path).display().to_string();
        crate::system_clipboard::write(cx, ClipboardItem::new_string(relative));
    }

    fn reveal(&mut self, _: &Reveal, _: &mut Window, cx: &mut Context<Self>) {
        let path = self.selected_entry().map(|e| e.path).unwrap_or_else(|| self.root().to_path_buf());
        cx.reveal_path(&path);
    }

    fn collapse_all(&mut self, _: &CollapseAll, _: &mut Window, cx: &mut Context<Self>) {
        self.expanded = self.roots.iter().cloned().collect();
        self.rebuild();
        cx.notify();
    }

    // ---------- context menu ----------

    /// What git says changed: those files are tinted, their folders get a dot.
    pub fn set_git_status(&mut self, changed: Vec<(PathBuf, crate::git::FileStatus)>, cx: &mut Context<Self>) {
        let git: HashMap<_, _> = changed.into_iter().collect();
        if git == self.git {
            return;
        }
        self.git_folders = git
            .keys()
            .flat_map(|p| p.ancestors().skip(1).take_while(|a| self.shown_as_row(a)))
            .map(Path::to_path_buf)
            .collect();
        self.git = git;
        cx.notify();
    }

    /// The files with errors in them: their names in the error colour, their folders with a
    /// red dot.
    pub fn set_errors(&mut self, files: HashSet<PathBuf>, cx: &mut Context<Self>) {
        if files == self.errors {
            return;
        }
        self.error_folders = files
            .iter()
            .flat_map(|p| p.ancestors().skip(1).take_while(|a| self.shown_as_row(a)))
            .map(Path::to_path_buf)
            .collect();
        self.errors = files;
        cx.notify();
    }

    /// Whether `path` is marked for errors: in it (a file) or under it (a folder).
    #[cfg(test)]
    pub fn marked_for_errors(&self, path: &Path) -> bool {
        self.errors.contains(path) || self.error_folders.contains(path)
    }

    /// The picked row's menu, beside it, from the keys.
    fn open_menu_by_keys(&mut self, _: &OpenMenu, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.selected.clone();
        let ix = picked
            .as_ref()
            .and_then(|path| self.rows.iter().position(|r| matches!(&r.kind, RowKind::Entry(e) if &e.path == path)));
        let entry = ix.and_then(|ix| match &self.rows[ix].kind {
            RowKind::Entry(e) => Some(e.clone()),
            _ => None,
        });
        // Where the row is on screen (the list's place, its scroll, the rows before it).
        let list = self.scroll.0.borrow().base_handle.clone();
        let bounds = list.bounds();
        let row = gpui::px(ui::zoomed(ROW_HEIGHT, cx));
        let y = bounds.top() + list.offset().y + row * (ix.unwrap_or(0) as f32 + 1.);
        let at = gpui::point(bounds.left() + gpui::px(ui::zoomed(40., cx)), y.min(bounds.bottom()).max(bounds.top()));
        self.open_menu(entry, at, window, cx);
        if let Some(menu) = self.menu.as_mut() {
            menu.selected = Some(0);
        }
        cx.notify();
    }

    fn open_menu(
        &mut self,
        target: Option<Entry>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use MenuItem::*;
        // Right-clicked among several picked: what can be done with them all.
        let picked = self.picked();
        if picked.len() > 1 && target.as_ref().is_some_and(|t| picked.iter().any(|p| p.path == t.path)) {
            let mut items = vec![CopyPaths];
            if picked.len() == 2 && picked.iter().all(|e| !e.is_dir) {
                items.insert(0, Compare);
            }
            items.push(Trash);
            self.menu = Some(Menu { target, position, items, selected: None });
            window.focus(&self.focus_handle);
            return cx.notify();
        }
        self.also.clear();
        let items = match &target {
            // A folder's heading: what's done in it, and letting it go from the window (it's
            // not renamed or trashed from here).
            Some(e) if self.is_root(&e.path) => {
                let mut items = vec![NewFile, NewFolder, CopyPath, Reveal, OpenInTerminal, FindInFolder];
                // (Not the first: the window is kept by it.)
                if self.several() && e.path != self.roots[0] {
                    items.push(RemoveRoot);
                }
                items
            }
            Some(e) if e.is_dir => {
                let mut items = vec![
                    NewFile,
                    NewFolder,
                    Rename,
                    Duplicate,
                    CopyPath,
                    CopyRelativePath,
                    Reveal,
                    OpenInTerminal,
                    FindInFolder,
                ];
                // (Not the project's settings folder: what's hidden is written there.)
                if e.name.as_ref() != ".null" {
                    items.push(Hide);
                }
                items.push(Trash);
                items
            }
            Some(e) => {
                let mut items = vec![Open, OpenToTheSide];
                if opens_in_browser(&e.path) {
                    items.push(OpenInBrowser);
                }
                // (Not a script or a program: its app would run it.)
                if !e.is_dir && !runs_when_opened(&e.path) {
                    items.push(OpenWithApp);
                }
                items.extend([
                    NewFile,
                    NewFolder,
                    Rename,
                    Duplicate,
                    CopyPath,
                    CopyRelativePath,
                    Reveal,
                    OpenInTerminal,
                ]);
                // A changed file (not one in a merge conflict: that's resolved, not discarded).
                if self.git.get(&e.path).is_some_and(|s| *s != crate::git::FileStatus::Conflicted) {
                    items.push(DiscardChanges);
                }
                items.extend([Hide, Trash]);
                items
            }
            None => vec![NewFile, NewFolder, CopyPath, Reveal, OpenInTerminal, CollapseAll],
        };
        self.selected = target.as_ref().map(|e| e.path.clone());
        self.menu = Some(Menu { target, position, items, selected: None });
        window.focus(&self.focus_handle);
        cx.notify();
    }

    fn run_menu_item(&mut self, item: MenuItem, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.menu.take().and_then(|m| m.target);
        // With several picked, they stay picked for what the item does.
        if self.also.is_empty() {
            self.selected = target.as_ref().map(|e| e.path.clone());
        }
        match item {
            MenuItem::CopyPaths => {
                let paths: Vec<String> = self.picked().iter().map(|e| e.path.display().to_string()).collect();
                crate::system_clipboard::write(cx, ClipboardItem::new_string(paths.join("\n")));
            }
            MenuItem::Compare => {
                if let [a, b] = self.picked().as_slice() {
                    cx.emit(FileTreeEvent::Compare(a.path.clone(), b.path.clone()));
                }
            }
            MenuItem::Open => {
                if let Some(entry) = target {
                    cx.emit(FileTreeEvent::Open(entry.path));
                }
            }
            MenuItem::OpenToTheSide => {
                if let Some(entry) = target {
                    cx.emit(FileTreeEvent::OpenToTheSide(entry.path));
                }
            }
            MenuItem::OpenInBrowser => {
                if let Some(entry) = target {
                    open_in_browser(&entry.path, cx);
                }
            }
            MenuItem::OpenWithApp => {
                if let Some(entry) = target {
                    cx.open_with_system(&entry.path);
                }
            }
            MenuItem::NewFile => {
                let dir = self.dir_for(target.as_ref());
                self.start_edit(EditKind::NewFile { dir }, "", window, cx);
            }
            MenuItem::NewFolder => {
                let dir = self.dir_for(target.as_ref());
                self.start_edit(EditKind::NewFolder { dir }, "", window, cx);
            }
            MenuItem::Rename => self.rename(&Rename, window, cx),
            MenuItem::Duplicate => self.duplicate(&Duplicate, window, cx),
            MenuItem::CopyPath => self.copy_path(&CopyPath, window, cx),
            MenuItem::CopyRelativePath => self.copy_relative_path(&CopyRelativePath, window, cx),
            MenuItem::Reveal => self.reveal(&Reveal, window, cx),
            MenuItem::DiscardChanges => {
                if let Some(entry) = target
                    && let Some(&status) = self.git.get(&entry.path)
                {
                    cx.emit(FileTreeEvent::DiscardChanges(entry.path, status));
                }
            }
            MenuItem::FindInFolder => {
                if let Some(entry) = target {
                    cx.emit(FileTreeEvent::FindInFolder(entry.path));
                }
            }
            MenuItem::Hide => {
                if let Some(entry) = target {
                    cx.emit(FileTreeEvent::Hide(entry.path, entry.is_dir));
                }
            }
            MenuItem::OpenInTerminal => {
                let root = target.as_ref().map_or_else(|| self.root(), |e| self.root_of(&e.path)).to_path_buf();
                let dir = terminal_dir(target.as_ref().map(|e| (e.path.as_path(), e.is_dir)), &root);
                cx.emit(FileTreeEvent::OpenTerminal(dir));
            }
            MenuItem::CollapseAll => self.collapse_all(&CollapseAll, window, cx),
            MenuItem::Trash => self.trash(&Trash, window, cx),
            MenuItem::RemoveRoot => {
                if let Some(entry) = target {
                    cx.emit(FileTreeEvent::RemoveRoot(entry.path));
                }
            }
        }
        cx.notify();
    }

    fn menu_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu {
            let len = menu.items.len() as isize;
            let next =
                menu.selected.map_or(if delta > 0 { 0 } else { len - 1 }, |s| (s as isize + delta).rem_euclid(len));
            menu.selected = Some(next as usize);
            cx.notify();
        }
    }

    fn menu_next(&mut self, _: &MenuNext, _: &mut Window, cx: &mut Context<Self>) {
        self.menu_step(1, cx);
    }

    fn menu_previous(&mut self, _: &MenuPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.menu_step(-1, cx);
    }

    fn menu_confirm(&mut self, _: &MenuConfirm, window: &mut Window, cx: &mut Context<Self>) {
        let item = self.menu.as_ref().and_then(|m| m.items.get(m.selected?).copied());
        if let Some(item) = item {
            self.run_menu_item(item, window, cx);
        }
    }

    fn menu_close(&mut self, _: &MenuClose, _: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
    }

    // ---------- drawing ----------

    /// What's picked, worked out once for all the rows drawn: every row picked, and what
    /// goes along in a drag (see `picked`).
    fn picked_group(&self) -> (HashSet<PathBuf>, Vec<PathBuf>) {
        let chosen = self.also.iter().chain(&self.selected).cloned().collect();
        let along = if self.also.is_empty() { Vec::new() } else { self.picked().into_iter().map(|e| e.path).collect() };
        (chosen, along)
    }

    fn render_row(
        &self,
        ix: usize,
        (chosen, group): &(HashSet<PathBuf>, Vec<PathBuf>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.global::<Theme>();
        let row = &self.rows[ix];
        // Rows sit inset from the sidebar's edges, so their highlight has rounded ends.
        let indent = px(10. + row.depth as f32 * INDENT);
        let marker = |path: &Path, is_dir: bool, turn: f32, color: gpui::Hsla, dot: gpui::Hsla| {
            if is_dir {
                div().size(px(14.)).flex().items_center().justify_center().child(
                    svg()
                        .path(CHEVRON)
                        .size(px(12.))
                        .text_color(color)
                        .with_transformation(Transformation::rotate(radians(turn * std::f32::consts::FRAC_PI_2))),
                )
            } else {
                // (Its language's logo, in the dot's colour, when it has one.)
                div().size(px(14.)).flex().items_center().justify_center().child(crate::file_icons::marker(path, dot))
            }
        };
        // The error (like "already exists") sits at the end of the field, in red.
        // Rows in the list don't stretch, so the field gets an explicit width:
        // the sidebar minus the indent, the marker and the padding.
        let field_width = (TREE_WIDTH - 12. - 10. - row.depth as f32 * INDENT - 14. - 8. - 12.).max(80.);
        let name_field = |edit: &Edit| {
            div()
                .w(px(field_width))
                .flex_none()
                .h(px(22.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(ui::R_KEY))
                .bg(theme.background)
                .border_1()
                .border_color(if edit.error.is_some() { theme.error } else { theme.caret })
                .line_height(px(18.))
                .child(div().flex_1().min_w(px(40.)).overflow_hidden().child(edit.input.clone()))
                .children(edit.error.clone().map(|e| {
                    div().flex_none().text_size(px(ui::T_XS)).text_color(theme.error).whitespace_nowrap().child(e)
                }))
        };

        let editing_this = |path: &Path| matches!(self.edit.as_ref().map(|e| &e.kind), Some(EditKind::Rename { path: p }) if p == path);
        let base = div()
            .id(ix)
            .h(px(ROW_HEIGHT))
            .w_full()
            .rounded(px(ui::R_ROW))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(indent)
            .pr(px(6.))
            .text_size(px(ui::T_MD));
        match &row.kind {
            RowKind::Symbol(i) => {
                let Some((outline, symbol)) = self.outline.as_ref().and_then(|o| Some((o, o.symbols.get(*i)?))) else {
                    return base.into_any_element();
                };
                let here = outline.current == Some(*i);
                let heading = symbol.kind.starts_with('#');
                let (path, line) = (outline.path.clone(), symbol.row);
                // Code by its name in the code's font, the word defining it beside it; a
                // heading as written (as the Outline listed them).
                base.text_color(if here { theme.foreground } else { theme.muted })
                    .when(here, |r| r.bg(theme.hairline))
                    .when(!here, |r| r.hover(|s| s.bg(ui::hover(theme))))
                    .cursor_pointer()
                    .child(div().w(px(14.)).flex_none())
                    .child(div().min_w_0().truncate().when(!heading, |d| d.code_font(cx)).child(symbol.name.clone()))
                    .when(!heading, |r| {
                        r.child(div().flex_none().text_size(px(ui::T_SM)).text_color(theme.faint).child(symbol.kind))
                    })
                    .active(|s| s.opacity(0.7))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(FileTreeEvent::GoToLine(path.clone(), line));
                    }))
                    .into_any_element()
            }
            RowKind::NewItem { is_dir } => {
                let edit = self.edit.as_ref().expect("a new-item row exists only while editing");
                base.key_context("TreeEdit")
                    .child(marker(Path::new(""), *is_dir, 0., theme.muted, theme.faint))
                    .child(name_field(edit))
                    .into_any_element()
            }
            RowKind::Entry(entry) => {
                let active = self.active.as_ref() == Some(&entry.path);
                let picked = chosen.contains(&entry.path);
                let selected = picked && self.focus_handle.contains_focused(window, cx);
                let head = row.chain.as_ref().map_or(entry.path.as_path(), |(head, _)| head.as_path());
                let (turn, turning) = self.chevron_turn(head, row.expanded);
                if turning {
                    window.request_animation_frame();
                }
                // Changed since the last commit: the name takes git's colour for it.
                let changed = self.git.get(&entry.path).map(|status| match status {
                    crate::git::FileStatus::Added => theme.git_added,
                    crate::git::FileStatus::Conflicted => theme.error,
                    _ => theme.git_modified,
                });
                // An error in it outweighs what git says.
                let changed = if self.errors.contains(&entry.path) { Some(theme.error) } else { changed };
                let color = if let Some(changed) = changed {
                    changed
                } else if active || selected {
                    theme.foreground
                } else if entry.ignored {
                    theme.faint
                } else {
                    theme.muted
                };
                let holds_changes = entry.is_dir && self.git_folders.contains(&entry.path);
                let holds_errors = entry.is_dir && self.error_folders.contains(&entry.path);
                let dot = if active { theme.caret } else { theme.faint };
                let path = entry.path.clone();
                let menu_entry = entry.clone();
                // Dropped on a folder: into it; on a file: beside it.
                let drop_dir = if entry.is_dir {
                    entry.path.clone()
                } else {
                    entry.path.parent().map(Path::to_path_buf).unwrap_or_default()
                };
                // One of several picked: they all go along (held by a picked folder it's in, if
                // it is, so it isn't moved out of it).
                let (held, along) = match group.iter().find(|p| entry.path.starts_with(p)) {
                    Some(head) if picked && group.len() > 1 => {
                        (head.clone(), group.iter().filter(|p| *p != head).cloned().collect())
                    }
                    _ => (entry.path.clone(), Vec::new()),
                };
                let name: SharedString = if along.is_empty() {
                    entry.name.clone()
                } else {
                    crate::i18n::t_with("{0} items", &[("0", &(along.len() + 1).to_string())]).into()
                };
                let dragged = DraggedEntry { path: held, name, also: along };
                let tint = theme.accent_soft;
                let row_el = base
                    // Tests find a row by its path (no cost outside them).
                    .debug_selector(|| format!("tree-row {}", entry.path.display()))
                    .text_color(color)
                    .when(active, |r| r.bg(theme.accent_soft))
                    .when(selected && !active, |r| r.bg(theme.hairline))
                    .when(!active && !selected, |r| r.hover(|s| s.bg(ui::hover(theme))))
                    .child(marker(
                        &entry.path,
                        entry.is_dir,
                        turn,
                        if active { theme.foreground } else { theme.muted },
                        dot,
                    ));
                if editing_this(&path) {
                    let edit = self.edit.as_ref().unwrap();
                    row_el.key_context("TreeEdit").child(name_field(edit)).into_any_element()
                } else {
                    // A folder of the window's, with several: a heading, as the sidebar's are.
                    let heading = self.several() && row.depth == 0;
                    let shown: SharedString = match &row.chain {
                        // A joined row: the folders it goes through, then its own name, one line.
                        Some((_, names)) => format!("{names}{}", entry.name).into(),
                        None if heading => entry.name.to_uppercase().into(),
                        None => entry.name.clone(),
                    };
                    row_el
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(heading, |d| d.text_size(px(ui::T_XS)).font_weight(gpui::FontWeight::SEMIBOLD))
                                .child(shown),
                        )
                        // The open file: its outline opened (and closed) under it, from the
                        // end of its row.
                        .when(
                            active
                                && !entry.is_dir
                                && self.outline.as_ref().is_some_and(|o| o.path == entry.path && !o.symbols.is_empty()),
                            |r| {
                                let open = self.outline_open;
                                r.child(
                                    div()
                                        .id("outline-toggle")
                                        .flex_none()
                                        .size(px(16.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(ui::R_KEY))
                                        .hover(|s| s.bg(ui::hover(theme)))
                                        .tooltip(ui::tip(if open { "Hide outline" } else { "Show outline" }, None))
                                        .child(
                                            svg()
                                                .path(CHEVRON)
                                                .size(px(11.))
                                                .text_color(theme.faint)
                                                .with_transformation(Transformation::rotate(radians(if open {
                                                    std::f32::consts::FRAC_PI_2
                                                } else {
                                                    0.
                                                }))),
                                        )
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.show_outline(!open, cx);
                                        })),
                                )
                            },
                        )
                        // A folder with changes inside: a small dot at the end.
                        .when(holds_changes || holds_errors, |r| {
                            let dot = if holds_errors { theme.error } else { theme.git_modified };
                            r.child(div().flex_none().size(px(5.)).rounded_full().bg(dot.opacity(0.8)))
                        })
                        .active(|s| s.opacity(0.7))
                        // (A folder of the window's isn't dragged away: it'd move on disk.)
                        .when(!self.is_root(&entry.path), |r| {
                            r.on_drag(dragged, |d, _, _, cx| cx.new(|_| EntryGhost { name: d.name.clone() }))
                        })
                        .drag_over::<DraggedEntry>(move |style, _, _, _| style.bg(tint))
                        .drag_over::<gpui::ExternalPaths>(move |style, _, _, _| style.bg(tint))
                        .on_drop(cx.listener({
                            let drop_dir = drop_dir.clone();
                            move |this, dragged: &DraggedEntry, _, cx| {
                                cx.stop_propagation();
                                this.drop_into(dragged, drop_dir.clone(), cx);
                            }
                        }))
                        .on_drop(cx.listener(move |this, dropped: &gpui::ExternalPaths, _, cx| {
                            cx.stop_propagation();
                            this.dropped_in(dropped.paths(), &drop_dir, cx);
                        }))
                        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.click(ix, event.click_count(), event.modifiers(), window, cx)
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.open_menu(Some(menu_entry.clone()), event.position, window, cx)
                            }),
                        )
                        .into_any_element()
                }
            }
        }
    }

    fn render_menu(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.menu.as_ref()?;
        let theme = cx.global::<Theme>();
        let items = menu.items.iter().enumerate().map(|(i, &item)| {
            let selected = menu.selected == Some(i);
            let destructive = item == MenuItem::Trash;
            div()
                .when(item.starts_group() && i > 0, |d| {
                    d.mt(px(4.)).pt(px(4.)).border_t_1().border_color(theme.hairline)
                })
                .child(
                    div()
                        .id(("tree-menu", i))
                        .h(px(26.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .rounded(px(ui::R_ROW))
                        .cursor_pointer()
                        .text_color(if destructive { theme.error } else { theme.foreground })
                        .when(selected, |d| d.bg(theme.accent_soft))
                        .hover(|s| s.bg(ui::hover_on_raised(theme)))
                        .child(div().flex_1().child(crate::i18n::t(item.label())))
                        .children(item.keys().map(|k| div().text_size(px(ui::T_SM)).text_color(theme.muted).child(k)))
                        .active(|s| s.opacity(0.7))
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| this.run_menu_item(item, window, cx)),
                        ),
                )
        });
        Some(
            deferred(
                anchored().position(menu.position).snap_to_window_with_margin(gpui::px(8.)).child(
                    div()
                        .occlude()
                        .min_w(px(220.))
                        .p(px(4.))
                        .rounded(px(ui::R_POPOVER))
                        .bg(theme.raised)
                        .border_1()
                        .border_color(theme.hairline)
                        .shadow_lg()
                        .text_size(px(ui::T_MD))
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.menu = None;
                            cx.notify();
                        }))
                        .children(items),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

impl Focusable for FileTree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for FileTree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = self.render_menu(cx);
        let theme = cx.global::<Theme>();
        // (Several folders: each its own heading below, none up here.)
        let title = if self.several() {
            String::new()
        } else if crate::session::is_scratch(self.root()) {
            // No folder open (Null's own empty one, as after Close Folder).
            "NO FOLDER OPEN".to_string()
        } else {
            self.root().file_name().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_default()
        };
        let header_button = |id: &'static str, icon: &'static str| {
            let (label, action): (&'static str, Box<dyn gpui::Action>) = match id {
                "tree-new-file" => ("New file", Box::new(NewFile)),
                "tree-new-folder" => ("New folder", Box::new(NewFolder)),
                _ => ("Collapse all folders", Box::new(CollapseAll)),
            };
            div()
                .id(id)
                .tooltip(crate::ui::tip(label, Some(action)))
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(ui::R_KEY))
                .cursor_pointer()
                .group(id)
                .hover(|s| s.bg(ui::hover(theme)))
                .child(
                    svg()
                        .path(icon)
                        .size(px(14.))
                        .text_color(theme.muted)
                        .group_hover(id, |s| s.text_color(theme.foreground)),
                )
        };
        let mut key_context = KeyContext::new_with_defaults();
        key_context.add("FileTree");
        if self.menu.is_some() {
            key_context.add("menu_open");
        }
        div()
            .key_context(key_context)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::type_to_select))
            .on_action(cx.listener(Self::new_file))
            .on_action(cx.listener(Self::new_folder))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::duplicate))
            .on_action(cx.listener(Self::copy_files))
            .on_action(cx.listener(Self::cut_files))
            .on_action(cx.listener(Self::paste_files))
            .on_action(cx.listener(Self::trash))
            .on_action(cx.listener(Self::copy_path))
            .on_action(cx.listener(Self::copy_relative_path))
            .on_action(cx.listener(Self::reveal))
            .on_action(cx.listener(Self::collapse_all))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::expand_or_open))
            .on_action(cx.listener(Self::collapse))
            .on_action(cx.listener(Self::activate))
            .on_action(cx.listener(Self::commit_edit))
            .on_action(cx.listener(Self::cancel_edit))
            .on_action(cx.listener(Self::menu_next))
            .on_action(cx.listener(Self::open_menu_by_keys))
            .on_action(cx.listener(Self::menu_previous))
            .on_action(cx.listener(Self::menu_confirm))
            .on_action(cx.listener(Self::menu_close))
            .size_full()
            .flex()
            .flex_col()
            .pt(px(10.))
            .child(
                div()
                    .group("tree-header")
                    .h(px(24.))
                    .pl(px(16.))
                    .pr(px(10.))
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(ui::section_heading(&title, theme).flex_1().min_w_0().truncate())
                    .child(
                        div()
                            .flex()
                            .gap(px(2.))
                            .invisible()
                            .group_hover("tree-header", |s| s.visible())
                            .child(
                                header_button("tree-new-file", "icons/file-plus.svg")
                                    .active(|s| s.opacity(0.7))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.selected = None;
                                        this.new_file(&NewFile, window, cx)
                                    })),
                            )
                            .child(
                                header_button("tree-new-folder", "icons/folder-plus.svg")
                                    .active(|s| s.opacity(0.7))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.selected = None;
                                        this.new_folder(&NewFolder, window, cx)
                                    })),
                            )
                            .child(
                                header_button("tree-collapse", "icons/collapse.svg")
                                    .active(|s| s.opacity(0.7))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.collapse_all(&CollapseAll, window, cx)
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("tree-body")
                    .flex_1()
                    .min_h_0()
                    // Dropped below the files: into the folder just above (the last one's).
                    .on_drop(cx.listener(|this, dragged: &DraggedEntry, _, cx| {
                        let root = this.last_root();
                        this.drop_into(dragged, root, cx);
                    }))
                    .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, _, cx| {
                        cx.stop_propagation();
                        let root = this.last_root();
                        this.dropped_in(dropped.paths(), &root, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            this.open_menu(None, event.position, window, cx)
                        }),
                    )
                    .child(
                        uniform_list(
                            "file-tree",
                            self.rows.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                                let picked = this.picked_group();
                                // Each row the sidebar's width, inset a little so its highlight
                                // has rounded ends.
                                range
                                    .map(|ix| {
                                        div()
                                            .w_full()
                                            .px(px(6.))
                                            .child(this.render_row(ix, &picked, window, cx))
                                            .into_any_element()
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(self.scroll.clone())
                        .size_full(),
                    ),
            )
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Several folders: each a heading with its files under it, closed and opened as a
    /// folder; one is never renamed or trashed from its heading; one folder again, no heading.
    #[gpui::test]
    fn several_folders_each_have_a_heading(cx: &mut gpui::TestAppContext) {
        let dir = crate::tools::test_dir("tree-roots");
        let _ = std::fs::remove_dir_all(&dir);
        for (folder, file) in [("api", "lib.rs"), ("web", "page.tsx")] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join(file), "").unwrap();
        }
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
            bind_keys(cx);
        });
        let (api, web) = (dir.join("api"), dir.join("web"));
        let (tree, cx) = cx.add_window_view(|_, cx| FileTree::new(api.clone(), cx));
        let rows = |t: &FileTree| {
            t.rows
                .iter()
                .filter_map(|r| match &r.kind {
                    RowKind::Entry(e) => Some(format!("{}{}", "  ".repeat(r.depth), e.name)),
                    RowKind::NewItem { .. } | RowKind::Symbol(_) => None,
                })
                .collect::<Vec<_>>()
        };
        tree.update(cx, |t, _| assert_eq!(rows(t), ["lib.rs"], "one folder: no heading"));
        tree.update_in(cx, |t, window, cx| {
            t.set_roots(vec![api.clone(), web.clone()], cx);
            assert_eq!(rows(t), ["api", "  lib.rs", "web", "  page.tsx"]);
            // Closed from its heading, as a folder.
            t.toggle_row(&web, cx);
            assert_eq!(rows(t), ["api", "  lib.rs", "web"]);
            // Not renamed or trashed from its heading.
            t.selected = Some(api.clone());
            t.rename(&Rename, window, cx);
            assert!(t.edit.is_none());
            t.trash(&Trash, window, cx);
            assert!(api.exists());
            t.set_roots(vec![web.clone()], cx);
            assert_eq!(rows(t), ["page.tsx"]);
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    /// ⌘-click and ⇧-click pick several; their menu copies their paths, compares two files,
    /// and moves them all to the Trash with one question.
    /// Shift+F10: the picked file's menu, its first item ready for Return.
    #[gpui::test]
    fn the_menu_opens_by_keys(cx: &mut gpui::TestAppContext) {
        let dir = crate::tools::test_dir("tree-menu-keys");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
            bind_keys(cx);
        });
        let root = dir.clone();
        let (tree, cx) = cx.add_window_view(|_, cx| FileTree::new(root, cx));
        tree.update_in(cx, |t, window, cx| {
            let ix = (0..t.rows.len()).find(|&i| t.entry_at(i).is_some_and(|e| e.name.as_ref() == "a.txt")).unwrap();
            t.click(ix, 1, Default::default(), window, cx);
            window.focus(&t.focus_handle);
        });
        cx.simulate_keystrokes("shift-f10");
        tree.update_in(cx, |t, _, _| {
            let menu = t.menu.as_ref().expect("open");
            assert_eq!(menu.target.as_ref().map(|e| e.name.to_string()).as_deref(), Some("a.txt"));
            assert_eq!(menu.selected, Some(0));
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    #[gpui::test]
    fn several_files_are_picked_together(cx: &mut gpui::TestAppContext) {
        let dir = crate::tools::test_dir("tree-picked");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
            bind_keys(cx);
        });
        let root = dir.clone();
        let (tree, cx) = cx.add_window_view(|_, cx| FileTree::new(root, cx));
        let names = |t: &FileTree| t.picked().iter().map(|e| e.name.to_string()).collect::<Vec<_>>();
        let cmd = gpui::Modifiers::secondary_key();
        let shift = gpui::Modifiers { shift: true, ..Default::default() };
        tree.update_in(cx, |t, window, cx| {
            let ix = |t: &FileTree, name: &str| {
                (0..t.rows.len()).find(|&i| t.entry_at(i).is_some_and(|e| e.name.as_ref() == name)).unwrap()
            };
            t.click(ix(t, "a.txt"), 1, Default::default(), window, cx);
            t.click(ix(t, "c.txt"), 1, cmd, window, cx);
            assert_eq!(names(t), ["a.txt", "c.txt"]);
            // Two files: Compare, Copy Paths, Trash.
            let c = t.entry_at(ix(t, "c.txt")).cloned();
            t.open_menu(c, Default::default(), window, cx);
            assert!(
                t.menu.as_ref().is_some_and(|m| m.items == [MenuItem::Compare, MenuItem::CopyPaths, MenuItem::Trash])
            );
            t.run_menu_item(MenuItem::CopyPaths, window, cx);
            let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
            assert_eq!(copied.lines().count(), 2);
            // ⌘-click again lets it go; ⇧-click picks the ones between.
            t.click(ix(t, "c.txt"), 1, cmd, window, cx);
            assert_eq!(names(t), ["a.txt"]);
            t.click(ix(t, "c.txt"), 1, shift, window, cx);
            assert_eq!(names(t), ["a.txt", "b.txt", "c.txt"]);
            // Asked first (in the window): nothing moves until it's answered.
            t.trash(&Trash, window, cx);
            assert_eq!(t.to_trash.len(), 3);
            assert!(dir.join("a.txt").exists());
            t.trash_asked(true, window, cx);
        });
        cx.run_until_parked();
        assert!(!dir.join("a.txt").exists() && !dir.join("b.txt").exists() && !dir.join("c.txt").exists());
        assert!(dir.join("d.txt").exists());
        // Not asked any more: straight to the Trash.
        cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.confirm_trash = false));
        tree.update_in(cx, |t, window, cx| {
            t.children.clear();
            t.rebuild();
            t.selected = Some(dir.join("d.txt"));
            t.also.clear();
            t.trash(&Trash, window, cx);
        });
        assert!(!dir.join("d.txt").exists());
        std::fs::write(dir.join("d.txt"), "d").unwrap();
        // Several dragged onto a folder: all of them move there.
        std::fs::create_dir_all(dir.join("dest")).unwrap();
        std::fs::write(dir.join("e.txt"), "e").unwrap();
        tree.update(cx, |t, cx| {
            t.children.clear();
            t.rebuild();
            let dragged =
                DraggedEntry { path: dir.join("d.txt"), name: "2 items".into(), also: vec![dir.join("e.txt")] };
            t.drop_into(&dragged, dir.join("dest"), cx);
        });
        assert!(dir.join("dest/d.txt").exists() && dir.join("dest/e.txt").exists());
        // Two with one name can't share a folder: neither moves.
        std::fs::create_dir_all(dir.join("x")).unwrap();
        std::fs::create_dir_all(dir.join("y")).unwrap();
        std::fs::write(dir.join("x/index.ts"), "x").unwrap();
        std::fs::write(dir.join("y/index.ts"), "y").unwrap();
        tree.update(cx, |t, cx| {
            let dragged = DraggedEntry {
                path: dir.join("x/index.ts"),
                name: "2 items".into(),
                also: vec![dir.join("y/index.ts")],
            };
            t.drop_into(&dragged, dir.join("dest"), cx);
        });
        assert!(dir.join("x/index.ts").exists() && dir.join("y/index.ts").exists());
        assert!(!dir.join("dest/index.ts").exists());
        // A plain click: one again.
        tree.update_in(cx, |t, window, cx| {
            t.click(0, 1, Default::default(), window, cx);
            assert_eq!(t.picked().len(), 1);
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    /// ⌘C then ⌘V in a folder: a copy there; ⌘X then ⌘V: moved there.
    #[gpui::test]
    fn files_copied_cut_and_pasted(cx: &mut gpui::TestAppContext) {
        let dir = crate::tools::test_dir("tree-paste");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dest")).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        });
        let root = dir.clone();
        let (tree, cx) = cx.add_window_view(|_, cx| FileTree::new(root, cx));
        tree.update_in(cx, |t, window, cx| {
            t.selected = Some(dir.join("a.txt"));
            t.copy_files(&CopyFiles, window, cx);
            t.selected = Some(dir.join("dest"));
            t.paste_files(&PasteFiles, window, cx);
            t.selected = Some(dir.join("b.txt"));
            t.cut_files(&CutFiles, window, cx);
            t.selected = Some(dir.join("dest"));
            t.paste_files(&PasteFiles, window, cx);
        });
        assert!(dir.join("a.txt").exists() && dir.join("dest/a.txt").exists(), "copied");
        assert!(!dir.join("b.txt").exists() && dir.join("dest/b.txt").exists(), "moved");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Duplicate: the copy made beside it ("a copy.txt"), its name asked for at once with
    /// the part before the extension selected; what's typed names it.
    #[gpui::test]
    fn a_duplicate_is_named_at_once(cx: &mut gpui::TestAppContext) {
        let dir = crate::tools::test_dir("tree-duplicate");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
        });
        let root = dir.clone();
        let (tree, cx) = cx.add_window_view(|_, cx| FileTree::new(root, cx));
        tree.update_in(cx, |t, window, cx| {
            t.selected = Some(dir.join("a.txt"));
            t.duplicate(&Duplicate, window, cx);
            let edit = t.edit.as_ref().expect("its name asked for");
            assert!(matches!(&edit.kind, EditKind::Rename { path } if *path == dir.join("a copy.txt")));
            edit.input.update(cx, |input, cx| {
                assert_eq!(input.text(), "a copy.txt");
                input.set_text("b.txt", cx);
            });
            t.commit_edit(&CommitEdit, window, cx);
        });
        cx.run_until_parked();
        assert!(dir.join("a.txt").exists() && dir.join("b.txt").exists() && !dir.join("a copy.txt").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Folders that each hold only the next show as one row, which opens and closes as one.
    #[gpui::test]
    fn single_folders_join_into_one_row(cx: &mut gpui::TestAppContext) {
        let dir = crate::tools::test_dir("tree-compact");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/main/java/app")).unwrap();
        std::fs::write(dir.join("src/main/java/app/App.java"), "x").unwrap();
        std::fs::write(dir.join("src/main/java/app/Util.java"), "x").unwrap();
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("docs/a.md"), "x").unwrap();
        std::fs::write(dir.join("docs/b.md"), "x").unwrap();
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
            bind_keys(cx);
        });
        let root = dir.clone();
        let (tree, cx) = cx.add_window_view(|_, cx| FileTree::new(root, cx));
        let labels = |cx: &mut gpui::VisualTestContext| {
            tree.read_with(cx, |t, _| (0..t.rows.len()).filter_map(|ix| t.row_label(ix)).collect::<Vec<_>>())
        };
        assert_eq!(labels(cx), ["docs", "src"]);
        let src = dir.join("src");
        tree.update(cx, |t, cx| t.toggle_row(&src, cx));
        assert_eq!(labels(cx), ["docs", "src / main / java / app", "App.java", "Util.java"]);
        // The row is the last folder's: new files go there.
        let app = dir.join("src/main/java/app");
        tree.read_with(cx, |t, _| {
            let ix = t.rows.iter().position(|r| matches!(&r.kind, RowKind::Entry(e) if e.path == app)).unwrap();
            assert_eq!(t.dir_for(t.entry_at(ix)), app);
        });
        // Closed from its last folder (selected): back to `src` alone, still selected.
        tree.update(cx, |t, cx| {
            t.selected = Some(app.clone());
            t.toggle_row(&app, cx);
            assert_eq!(t.selected.as_deref(), Some(src.as_path()));
        });
        assert_eq!(labels(cx), ["docs", "src"]);
        // Opened from the keyboard: the joined row is selected.
        tree.update(cx, |t, cx| {
            t.selected = Some(src.clone());
            t.toggle_row(&src, cx);
            assert_eq!(t.selected.as_deref(), Some(app.as_path()));
        });
        tree.update(cx, |t, cx| t.toggle_row(&app, cx));
        // A link back up ends the chain rather than going round.
        #[cfg(unix)]
        {
            std::fs::create_dir_all(dir.join("loop")).unwrap();
            std::os::unix::fs::symlink(dir.join("loop"), dir.join("loop/again")).unwrap();
            tree.update(cx, |t, cx| {
                t.children.clear();
                t.toggle_row(&dir.join("loop"), cx);
            });
            assert!(labels(cx).contains(&"loop / again".to_string()), "{:?}", labels(cx));
            tree.update(cx, |t, cx| t.toggle_row(&dir.join("loop"), cx));
        }
        // A folder with two things in it isn't joined.
        tree.update(cx, |t, cx| t.toggle_row(&dir.join("docs"), cx));
        let shown = labels(cx);
        assert_eq!(shown[..3], ["docs", "a.md", "b.md"]);
        assert_eq!(shown.last().map(String::as_str), Some("src"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Typing with the files focused goes to a name starting with what's typed; the same
    /// letter again, to the next one with it.
    #[gpui::test]
    fn typing_goes_to_a_name(cx: &mut gpui::TestAppContext) {
        let dir = crate::tools::test_dir("tree-typing");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        for f in ["alpha.rs", "beta.md", "Build.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings::default());
            cx.set_global(crate::theme::Theme::oled());
            cx.set_global(crate::fonts::Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
            bind_keys(cx);
        });
        let root = dir.clone();
        let (tree, cx) = cx.add_window_view(|_, cx| FileTree::new(root, cx));
        tree.update_in(cx, |t, window, _| window.focus(&t.focus_handle));
        let selected = |cx: &mut gpui::VisualTestContext| {
            tree.read_with(cx, |t, _| {
                t.selected.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())
            })
        };
        cx.simulate_keystrokes("b e");
        assert_eq!(selected(cx).as_deref(), Some("beta.md"));
        // Typing on after a pause: a new name.
        tree.update(cx, |t, _| t.typed.1 -= TYPING_PAUSE * 2);
        cx.simulate_keystrokes("a");
        assert_eq!(selected(cx).as_deref(), Some("alpha.rs"));
        tree.update(cx, |t, _| t.typed.1 -= TYPING_PAUSE * 2);
        cx.simulate_keystrokes("b b");
        let second = selected(cx);
        cx.simulate_keystrokes("b");
        assert_ne!(selected(cx), second, "the same letter goes on to the next");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Which app is the browser, asked of macOS (run by hand: nothing is opened).
    #[test]
    #[ignore]
    #[cfg(target_os = "macos")]
    fn finds_the_default_browser() {
        let browser = default_browser().expect("a browser");
        println!("browser: {}", browser.display());
        assert!(browser.extension().is_some_and(|e| e == "app"));
    }

    #[test]
    fn pages_and_pictures_open_in_the_browser() {
        assert!(opens_in_browser(Path::new("site/index.HTML")));
        assert!(opens_in_browser(Path::new("logo.svg")));
        assert!(!opens_in_browser(Path::new("main.rs")));
        assert!(!opens_in_browser(Path::new("notes.md")));
    }

    #[test]
    fn a_terminal_opens_in_the_folder_chosen() {
        let root = Path::new("/p");
        assert_eq!(terminal_dir(Some((Path::new("/p/src"), true)), root), Path::new("/p/src"));
        assert_eq!(terminal_dir(Some((Path::new("/p/src/a.rs"), false)), root), Path::new("/p/src"));
        assert_eq!(terminal_dir(None, root), root);
    }

    #[test]
    fn lists_folders_first_and_dims_ignored_files() {
        let dir = crate::tools::test_dir("tree-test");
        let _ = std::fs::remove_dir_all(&dir);
        for sub in [".git", "src", "target"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(dir.join(".gitignore"), "target/\n.env\n").unwrap();
        std::fs::write(dir.join(".env"), "").unwrap();
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();

        let entries = FileTree::read_dir(&dir, false, &ignore::gitignore::Gitignore::empty());
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_ref()).collect();
        assert_eq!(names, ["src", "target", ".env", ".gitignore", "Cargo.toml"]);
        let ignored = |name: &str| entries.iter().find(|e| e.name.as_ref() == name).unwrap().ignored;
        assert!(ignored("target") && ignored(".env"));
        assert!(!ignored("src") && !ignored("Cargo.toml"));
        // What the `hide` setting names isn't listed at all.
        let hidden = crate::project_index::hidden_rules(&dir, &["*.toml".into(), "src/".into()]);
        let entries = FileTree::read_dir(&dir, false, &hidden);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_ref()).collect();
        assert_eq!(names, ["target", ".env", ".gitignore"]);
        // Nor in ⌘P: files inside a hidden folder neither.
        std::fs::write(dir.join("src/main.rs"), "").unwrap();
        std::fs::write(dir.join("README.md"), "").unwrap();
        let files = |hide: &[String]| -> Vec<String> {
            crate::palette::list_files(&dir, hide).into_iter().map(|f| f.relative.replace('\\', "/")).collect()
        };
        assert!(files(&[]).contains(&"src/main.rs".to_string()));
        assert_eq!(files(&["src/".into(), "*.toml".into()]), [".gitignore", "README.md"]);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
