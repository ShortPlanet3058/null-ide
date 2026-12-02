use crate::editor::{
    AddCursorAbove, AddCursorBelow, AddNextOccurrence, Copy, Cut, DeleteLine, DuplicateLineDown, GoToDefinition,
    Indent, MoveLineDown, MoveLineUp, Outdent, Paste, Redo, Save, SelectAll, SelectAllOccurrences, SelectLine,
    ShowInfo, ToggleComment, Undo,
};
use crate::find_bar::{DeployFind, DeployReplace, FindNext, FindPrevious};
use crate::workspace::{
    CloseAllTabs, CloseTab, DecreaseFontSize, GoToLine, IncreaseFontSize, NewUntitled, NextTab, Open, OpenSettings,
    PreviousTab, ReopenClosedTab, ResetFontSize, SaveAll, SaveAs, SearchProject, ShowCommands, TogglePalette,
    ToggleSidebar, ToggleTerminal,
};
use gpui::{App, KeyBinding, Menu, MenuItem, SystemMenuType, actions};

actions!(
    null,
    [Quit, ToggleFadeWhileTyping, ToggleSmoothMotion, ToggleWordWrap, Hide, HideOthers, ShowAll, Minimize, Zoom]
);

/// The menu items every Mac app has: hiding the app, and the Window menu's two.
pub fn init(cx: &mut App) {
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| {
        if let Some(window) = cx.active_window() {
            window.update(cx, |_, window, _| window.minimize_window()).ok();
        }
    });
    cx.on_action(|_: &Zoom, cx| {
        if let Some(window) = cx.active_window() {
            window.update(cx, |_, window, _| window.zoom_window()).ok();
        }
    });
}

/// The app's own keys, the same whatever the keymap preset.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("secondary-q", Quit, None)]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
    }
}

/// What the window in front shows, for toggles that depend on it (the file's wrapping, the
/// window's terminal); unknown before a window says.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct InFront {
    pub wrapping: Option<bool>,
    pub terminal_open: Option<bool>,
}

impl gpui::Global for InFront {}

/// The window in front says what it shows: the menus are set again when that changes.
pub fn in_front(shown: InFront, cx: &mut App) {
    if cx.try_global::<InFront>() != Some(&shown) {
        cx.set_global(shown);
        set(cx);
    }
}

/// The menus' words in the interface's language.
fn translated(menus: Vec<Menu>) -> Vec<Menu> {
    fn item(item: MenuItem) -> MenuItem {
        match item {
            MenuItem::Action { name, action, os_action } => {
                MenuItem::Action { name: crate::i18n::t(name), action, os_action }
            }
            MenuItem::Submenu(menu) => MenuItem::Submenu(one(menu)),
            other => other,
        }
    }
    fn one(menu: Menu) -> Menu {
        Menu { name: crate::i18n::t(menu.name), items: menu.items.into_iter().map(item).collect() }
    }
    menus.into_iter().map(one).collect()
}

/// Installs the menu bar. Menu items can't show a checkmark yet, so toggles
/// are labelled with what choosing them will do.
pub fn set(cx: &mut App) {
    let settings = cx.global::<crate::settings::Settings>();
    let shown = cx.try_global::<InFront>().copied().unwrap_or_default();
    let fade_label =
        if settings.fade_bars_while_typing { "Stop Fading Bars While Typing" } else { "Fade Bars While Typing" };
    let smooth_label =
        if settings.smooth_motion { "Stop Smooth Caret and Scrolling" } else { "Smooth Caret and Scrolling" };
    let wrap_label = if shown.wrapping.unwrap_or_else(|| settings.word_wrap_for("Plain Text")) {
        "Stop Wrapping Lines"
    } else {
        "Wrap Lines"
    };
    let terminal_label = match shown.terminal_open {
        Some(true) => "Hide Terminal",
        Some(false) => "Show Terminal",
        None => "Show or Hide Terminal",
    };
    let sidebar_label = if settings.sidebar_visible { "Hide Sidebar" } else { "Show Sidebar" };
    cx.set_menus(translated(vec![
        Menu {
            name: "Null".into(),
            items: vec![
                MenuItem::action("About Null", crate::workspace::AboutNull),
                MenuItem::action("Welcome to Null…", crate::workspace::ShowWelcome),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::action("Install Shell Command", crate::workspace::InstallShellCommand),
                MenuItem::action("Uninstall Null…", crate::workspace::UninstallNull),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Hide Null", Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action("Quit Null", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New File", NewUntitled),
                MenuItem::action(crate::workspace::OPEN_LABEL, Open),
                MenuItem::action("Open Folder…", crate::workspace::OpenFolder),
                MenuItem::action("Add Folder to Window…", crate::workspace::AddFolderToWindow),
                MenuItem::action("Open Recent…", crate::workspace::OpenRecent),
                MenuItem::action("Open Folder in New Window…", crate::workspace::NewWindow),
                MenuItem::action("Close Folder", crate::workspace::CloseFolder),
                MenuItem::action("Reopen Closed Tab", ReopenClosedTab),
                MenuItem::separator(),
                MenuItem::action("Save", Save),
                MenuItem::action("Save As…", SaveAs),
                MenuItem::action("Save All", SaveAll),
                MenuItem::action("Revert to Saved", crate::workspace::RevertToSaved),
                MenuItem::action("Close Tab", CloseTab),
                MenuItem::action("Close All Tabs", CloseAllTabs),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Undo", Undo),
                MenuItem::action("Redo", Redo),
                MenuItem::separator(),
                MenuItem::action("Cut", Cut),
                MenuItem::action("Copy", Copy),
                MenuItem::action("Paste", Paste),
                MenuItem::action("Paste as Is", crate::editor::PasteAsIs),
                MenuItem::action("Select All", SelectAll),
                MenuItem::action("Expand Selection", crate::editor::ExpandSelection),
                MenuItem::action("Shrink Selection", crate::editor::ShrinkSelection),
                MenuItem::separator(),
                MenuItem::submenu(Menu {
                    name: "Lines".into(),
                    items: vec![
                        // Tab / Shift+Tab work on any selection; the menu shows the other shortcut.
                        MenuItem::action("Indent", Indent),
                        MenuItem::action("Outdent", Outdent),
                        MenuItem::action("Toggle Comment", ToggleComment),
                        MenuItem::action("Toggle Block Comment", crate::editor::ToggleBlockComment),
                        MenuItem::separator(),
                        MenuItem::action("Move Line Up", MoveLineUp),
                        MenuItem::action("Move Line Down", MoveLineDown),
                        MenuItem::action("Duplicate Line", DuplicateLineDown),
                        MenuItem::action("Delete Line", DeleteLine),
                        MenuItem::action("Select Line", SelectLine),
                        MenuItem::separator(),
                        MenuItem::action("Insert Line Below", crate::editor::NewlineBelow),
                        MenuItem::action("Insert Line Above", crate::editor::NewlineAbove),
                        MenuItem::action("Join Lines", crate::editor::JoinLines),
                        MenuItem::action("Sort Lines", crate::editor::SortLines),
                        MenuItem::action("Reverse Lines", crate::editor::ReverseLines),
                        MenuItem::action("Remove Duplicate Lines", crate::editor::RemoveDuplicateLines),
                        MenuItem::action("Rewrap", crate::editor::Rewrap),
                        MenuItem::separator(),
                        MenuItem::action("To Upper Case", crate::editor::UpperCase),
                        MenuItem::action("To Lower Case", crate::editor::LowerCase),
                        MenuItem::action("To snake_case", crate::editor::SnakeCase),
                        MenuItem::action("To camelCase", crate::editor::CamelCase),
                        MenuItem::action("To PascalCase", crate::editor::PascalCase),
                        MenuItem::action("To kebab-case", crate::editor::KebabCase),
                        MenuItem::action("To Title Case", crate::editor::TitleCase),
                        MenuItem::separator(),
                        MenuItem::action("Increment Number or Flip Value", crate::editor::Increment),
                        MenuItem::action("Decrement Number or Flip Value", crate::editor::Decrement),
                    ],
                }),
                MenuItem::submenu(Menu {
                    name: "Folding".into(),
                    items: vec![
                        MenuItem::action("Fold", crate::editor::Fold),
                        MenuItem::action("Unfold", crate::editor::Unfold),
                        MenuItem::separator(),
                        MenuItem::action("Fold All", crate::editor::FoldAll),
                        MenuItem::action("Unfold All", crate::editor::UnfoldAll),
                        MenuItem::separator(),
                        MenuItem::action("Fold Level 1", crate::editor::FoldLevel1),
                        MenuItem::action("Fold Level 2", crate::editor::FoldLevel2),
                        MenuItem::action("Fold Level 3", crate::editor::FoldLevel3),
                    ],
                }),
                MenuItem::submenu(Menu {
                    name: "Cursors".into(),
                    items: vec![
                        // Cmd+Shift+click in the text adds (or removes) a cursor too.
                        MenuItem::action("Add Next Occurrence", AddNextOccurrence),
                        MenuItem::action("Skip This Occurrence", crate::editor::SkipOccurrence),
                        MenuItem::action("Select All Occurrences", SelectAllOccurrences),
                        MenuItem::action("Add Cursor Above", AddCursorAbove),
                        MenuItem::action("Add Cursor Below", AddCursorBelow),
                        MenuItem::action("Add Cursors to Line Ends", crate::editor::AddCursorsToLineEnds),
                        MenuItem::action("Undo Last Cursor", crate::editor::UndoCursor),
                    ],
                }),
                MenuItem::separator(),
                MenuItem::action("Find…", DeployFind),
                MenuItem::action("Find Next", FindNext),
                MenuItem::action("Find Previous", FindPrevious),
                MenuItem::action("Replace…", DeployReplace),
                MenuItem::action("Search in Project…", SearchProject),
                MenuItem::action("Replace in Project…", crate::workspace::ReplaceInProject),
                MenuItem::separator(),
                MenuItem::action("Back", crate::workspace::GoBack),
                MenuItem::action("Go to Last Edit", crate::workspace::GoToLastEdit),
                MenuItem::action("Forward", crate::workspace::GoForward),
                MenuItem::action("Go to Matching Bracket", crate::editor::GoToMatchingBracket),
                MenuItem::separator(),
                MenuItem::action("Go to Definition", GoToDefinition),
                MenuItem::action("Go to Type Definition", crate::editor::GoToTypeDefinition),
                MenuItem::action("Go to Implementation", crate::editor::GoToImplementation),
                MenuItem::action("Find References", crate::editor::FindReferences),
                MenuItem::action("Show Callers", crate::editor::ShowCallers),
                MenuItem::action("Show What This Calls", crate::editor::ShowCallees),
                MenuItem::action("Show What This Extends", crate::editor::ShowSupertypes),
                MenuItem::action("Show What Extends This", crate::editor::ShowSubtypes),
                MenuItem::action("Rename Symbol", crate::editor::RenameSymbol),
                MenuItem::action("Quick Fix…", crate::editor::QuickFix),
                MenuItem::action("Format Document", crate::editor::FormatDocument),
                MenuItem::action("Format Selection", crate::editor::FormatSelection),
                MenuItem::action("Show Problems", crate::workspace::ShowProblems),
                MenuItem::action("Next Problem", crate::workspace::NextProblem),
                MenuItem::action("Previous Problem", crate::workspace::PreviousProblem),
                MenuItem::action("Next Change", crate::editor::NextChange),
                MenuItem::action("Previous Change", crate::editor::PreviousChange),
                MenuItem::action("Next Conflict", crate::editor::NextConflict),
                MenuItem::action("Previous Conflict", crate::editor::PreviousConflict),
                MenuItem::action("Show Info at Cursor", ShowInfo),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Quick Settings and Commands…", ShowCommands),
                MenuItem::action("Go to File…", TogglePalette),
                MenuItem::action("Go to Symbol…", crate::workspace::GoToSymbol),
                MenuItem::action("Go to Symbol in Project…", crate::workspace::GoToSymbolInProject),
                MenuItem::action("Go to Line…", GoToLine),
                MenuItem::separator(),
                MenuItem::action("Toggle Bookmark", crate::editor::ToggleBookmark),
                MenuItem::action("Next Bookmark", crate::editor::NextBookmark),
                MenuItem::action("Previous Bookmark", crate::editor::PreviousBookmark),
                MenuItem::action("Bookmarks…", crate::workspace::ShowBookmarks),
                MenuItem::separator(),
                MenuItem::action("Markdown Preview", crate::editor::ToggleMarkdownPreview),
                MenuItem::action("Markdown Preview to the Side", crate::workspace::OpenPreviewToTheSide),
                MenuItem::separator(),
                MenuItem::action("Focus Mode", crate::workspace::ToggleFocusMode),
                MenuItem::action(sidebar_label, ToggleSidebar),
                MenuItem::action(terminal_label, ToggleTerminal),
                MenuItem::action("Run Task…", crate::workspace::RunTask),
                MenuItem::action("Run Test at Cursor", crate::workspace::RunTestAtCursor),
                MenuItem::action("Run Tests in File", crate::workspace::RunTestsInFile),
                MenuItem::action("Next Tab", NextTab),
                MenuItem::action("Move Tab to the Right Side", crate::workspace::MoveTabRight),
                MenuItem::action("Move Tab to the Left Side", crate::workspace::MoveTabLeft),
                MenuItem::action("Open on the Other Side Too", crate::workspace::OpenOnOtherSide),
                MenuItem::action("Previous Tab", PreviousTab),
                MenuItem::separator(),
                MenuItem::action("Bigger Text", IncreaseFontSize),
                MenuItem::action("Smaller Text", DecreaseFontSize),
                MenuItem::action("Actual Text Size", ResetFontSize),
                MenuItem::separator(),
                MenuItem::action("Bigger Interface", crate::workspace::ZoomIn),
                MenuItem::action("Smaller Interface", crate::workspace::ZoomOut),
                MenuItem::action("Actual Interface Size", crate::workspace::ResetZoom),
                MenuItem::separator(),
                MenuItem::submenu(Menu {
                    name: "Theme".into(),
                    items: vec![
                        MenuItem::action("Null", crate::workspace::UseNullTheme),
                        MenuItem::action("Ash", crate::workspace::UseAshTheme),
                        MenuItem::action("Midnight", crate::workspace::UseMidnightTheme),
                        MenuItem::action("Moss", crate::workspace::UseMossTheme),
                        MenuItem::action("High Contrast", crate::workspace::UseContrastTheme),
                        MenuItem::separator(),
                        MenuItem::action("Paper", crate::workspace::UsePaperTheme),
                        MenuItem::action("Dune", crate::workspace::UseDuneTheme),
                    ],
                }),
                MenuItem::action(wrap_label, ToggleWordWrap),
                MenuItem::action(fade_label, ToggleFadeWhileTyping),
                MenuItem::action(smooth_label, ToggleSmoothMotion),
            ],
        },
        Menu {
            name: "Git".into(),
            items: vec![
                MenuItem::action("Show Changes", crate::workspace::ReviewChanges),
                MenuItem::action("Commit…", crate::workspace::CommitAll),
                MenuItem::action("Undo Last Commit", crate::workspace::UndoLastCommit),
                MenuItem::separator(),
                MenuItem::action("Push", crate::workspace::PushBranch),
                MenuItem::action("Pull", crate::workspace::PullBranch),
                MenuItem::action("Fetch", crate::workspace::FetchBranch),
                MenuItem::action("Switch Branch…", crate::workspace::SwitchBranch),
                MenuItem::separator(),
                MenuItem::action("Set Changes Aside", crate::workspace::SetChangesAside),
                MenuItem::action("Bring Back Changes", crate::workspace::BringBackChanges),
                MenuItem::action("Show File History", crate::workspace::FileHistory),
                MenuItem::separator(),
                MenuItem::action("Discard All Changes…", crate::workspace::RevertAllChanges),
            ],
        },
        Menu {
            name: "Debug".into(),
            items: vec![
                MenuItem::action("Start Debugging", crate::workspace::StartDebugging),
                MenuItem::action("Debug Test at Cursor", crate::workspace::DebugTestAtCursor),
                MenuItem::action("Pause", crate::workspace::PauseDebugging),
                MenuItem::action("Stop Debugging", crate::workspace::StopDebugging),
                MenuItem::separator(),
                MenuItem::action("Step Over", crate::workspace::StepOver),
                MenuItem::action("Step Into", crate::workspace::StepInto),
                MenuItem::action("Step Out", crate::workspace::StepOut),
                MenuItem::separator(),
                MenuItem::action("Toggle Breakpoint", crate::editor::ToggleBreakpoint),
            ],
        },
        Menu {
            name: "Window".into(),
            items: vec![MenuItem::action("Minimize", Minimize), MenuItem::action("Zoom", Zoom)],
        },
        // (macOS puts its search of every menu here.)
        Menu {
            name: "Help".into(),
            items: vec![
                MenuItem::action("Everything Null Can Do…", crate::workspace::ShowFeatures),
                MenuItem::action("Keyboard Shortcuts", crate::workspace::ShowKeyboardShortcuts),
                MenuItem::action("Quick Settings and Commands…", ShowCommands),
            ],
        },
    ]));
}
