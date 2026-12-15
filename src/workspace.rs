use crate::ai::ProviderId;
use crate::editor::{Editor, EditorEvent, GoToDefinition, Redo, Save, SelectAll, ShowInfo, Undo};
use crate::file_tree::{FileTree, FileTreeEvent};
use crate::find_bar::{DeployFind, DeployReplace};
use crate::fonts::CodeFont;
use crate::fonts::Fonts;
use crate::git;
use crate::key_prompt::{KeyPrompt, KeyPromptEvent};
use crate::lsp::store::{LspStore, Readiness};
use crate::menus::{self, Quit, ToggleFadeWhileTyping, ToggleSmoothMotion, ToggleWordWrap};
use crate::palette::{Category, Command, Palette, PaletteEvent, PaletteKind, PaletteOptions, PathFor, format_keys};
use crate::project_search::{ProjectSearch, ProjectSearchEvent};
use crate::settings::AutoSave;
use crate::settings::{self, DEFAULT_FONT_SIZE, Settings};
use crate::settings_panel::{Section, SettingsPanel, SettingsPanelEvent, Shortcut};
use crate::terminal::{Shell, TerminalEvent, TerminalView};
use crate::theme::{Theme, ThemeName};
use crate::ui;
use crate::ui::Pressable as _;
use crate::ui::px;
use crate::welcome::{Welcome, WelcomeEvent};
use gpui::AnimationExt as _;
use gpui::{
    Action, AnyElement, App, ClickEvent, Context, DragMoveEvent, Entity, FocusHandle, Focusable, KeyBinding,
    MouseButton, MouseDownEvent, MouseMoveEvent, PathPromptOptions, Pixels, Point, PromptLevel, ScrollStrategy,
    SharedString, Subscription, Task, UniformListScrollHandle, Window, WindowControlArea, actions, div, prelude::*,
    relative, svg, uniform_list,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod ai;
mod debugging;
mod file_actions;
mod git_actions;
mod navigation;
mod new_file;
mod palette;
mod problems;
mod projects;
mod renames;
mod render;
mod saving;
mod session;
mod sidebar;
mod tab_bar;
mod tabs;
mod terminal_panel;
#[cfg(test)]
mod tests;
mod tests_panel;
mod watching;

actions!(
    workspace,
    [
        Open,
        OpenFolder,
        AddFolderToWindow,
        CloseFolder,
        ShowAllCommands,
        ShowFeatures,
        ShowExtensions,
        ShowKeyboardShortcuts,
        CloseTab,
        ToggleSidebar,
        NextTab,
        SwitchTab,
        SwitchTabBack,
        MoveTabRight,
        MoveTabLeft,
        MoveTabDown,
        MoveTabUp,
        OpenOnOtherSide,
        NewAiTask,
        ReviewChanges,
        CommitAll,
        UndoLastCommit,
        SetChangesAside,
        BringBackChanges,
        OpenInBrowser,
        FindTodos,
        RunSelectionInTerminal,
        PasteFromHistory,
        ExportHtml,
        ShowBookmarks,
        EditSnippets,
        PushBranch,
        PullBranch,
        FileHistory,
        CompareWithSaved,
        CopyLineLink,
        OpenLineOnWeb,
        FetchBranch,
        CopyFilePath,
        CopyRelativeFilePath,
        CopyAsCodeBlock,
        CopyAsRichText,
        OrganizeImports,
        RevertToSaved,
        RevealFile,
        RenameFile,
        TrashFile,
        CompareWithClipboard,
        CompareWithFile,
        RevertAllChanges,
        SwitchBranch,
        GoBack,
        GoForward,
        GoToLastEdit,
        ShowWelcome,
        InstallShellCommand,
        UninstallNull,
        ReviewAiTask,
        StopAiTask,
        KeepAllTaskChanges,
        UndoAllTaskChanges,
        PreviousTab,
        TogglePalette,
        ShowCommands,
        AskAi,
        ToggleAi,
        ShowProblems,
        ToggleFormatOnSave,
        ToggleOrganizeImportsOnSave,
        AutoSaveOff,
        ToggleLineBlame,
        ToggleSpellCheck,
        ToggleInlayHints,
        ToggleCodeLens,
        ShowServerLog,
        InstallLanguageServer,
        ToggleBracketColours,
        ToggleProblemsAtLineEnds,
        ToggleFocusMode,
        RunTask,
        RunTestAtCursor,
        DebugTestAtCursor,
        DebugAgain,
        RunTestsInFile,
        OpenPreviewToTheSide,
        PreviewInBrowser,
        StopLivePreview,
        OpenRecent,
        NewWindow,
        StartDebugging,
        ToggleStopOnErrors,
        StopDebugging,
        StepOver,
        StepInto,
        StepOut,
        AddWatch,
        EvaluateInDebugger,
        PauseDebugging,
        NextProblem,
        ToggleIndentGuides,
        ToggleLineGuide,
        ToggleStickyScroll,
        ToggleSymbolMarks,
        ToggleAutoClose,
        PreviousProblem,
        AutoSaveAfterPause,
        AutoSaveWhenLeaving,
        OpenSettings,
        OpenSettingsFile,
        OpenProjectSettings,
        IncreaseFontSize,
        DecreaseFontSize,
        ResetFontSize,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        CompactLineSpacing,
        NormalLineSpacing,
        RelaxedLineSpacing,
        UseNullTheme,
        NewOwnTheme,
        UseAshTheme,
        UseMidnightTheme,
        UseMossTheme,
        UseContrastTheme,
        UsePaperTheme,
        UseDuneTheme,
        SearchProject,
        ReplaceInProject,
        ShowFiles,
        /// Esc in the files (or wherever the keys went off to): back to the code.
        FocusCode,
        /// The other side's file, with the keys (two sides open).
        FocusOtherSide,
        /// The tab one place left (or right) on its side.
        MoveTabEarlier,
        MoveTabLater,
        /// Every open tab, last used first, to pick one.
        ShowOpenTabs,
        /// The AI drawer opened (or closed): a conversation, or a task.
        ToggleAiDrawer,
        /// The current tab's menu, from the keys.
        ShowTabMenu,
        /// The Tests panel's Run All and Run Failed, from the keys.
        RunAllTests,
        RunFailedTests,
        TestsDown,
        TestsUp,
        TestsOpen,
        TestsRun,
        /// A merge (rebase, …) under way: the banner's Stop and Commit (Continue).
        StopJoining,
        FinishJoining,
        /// The Debug panel closed (the session stopped).
        CloseDebugPanel,
        /// The keys to the Debug panel (Tab through its rows and buttons).
        FocusDebugPanel,
        /// In an open menu (a tab's, the text's): the arrows, Return, Esc.
        PopupNext,
        PopupPrevious,
        PopupConfirm,
        PopupClose,
        /// ✦ Draft and Review in the Git panel, from the keys.
        DraftCommitMessage,
        ReviewBeforeCommit,
        ShowOutline,
        ShowChanges,
        ImportVsCodeSettings,
        /// Esc in project search: what's typed cleared, or (nothing typed) back to the files.
        LeaveSearch,
        ShowTests,
        ToggleAutocomplete,
        ToggleTerminal,
        NewTerminal,
        NextTerminal,
        PreviousTerminal,
        CloseTerminal,
        SplitTerminal,
        GoToLine,
        GoToSymbol,
        GoToSymbolInProject,
        NewUntitled,
        SaveAs,
        SaveAll,
        ReopenClosedTab,
        TogglePinTab,
        RenameTerminal,
        ConfirmTerminalName,
        CancelTerminalName,
        ConfirmFileName,
        CancelFileName,
        DuplicateFile,
        CloseAllTabs,
        CloseOtherTabs,
        CloseSavedTabs,
        ToggleMaximizeTerminal,
        AboutNull,
        RecentNotices,
        JoinSides,
        SaveWithoutFormatting,
        UseNvidia,
        UseOllama,
        UseOpenAiCompatible,
        UseClaudeApi,
        UseClaudeCode,
        UseCodex,
        UseAntigravity,
        UseMistral,
        UseGroq,
        UseGemini,
        UseOpenRouter,
        TurnOffAi,
        TurnOnAi,
        SetApiKey,
        /// The key of the provider suggestions come from, when not the provider of answers.
        SetSuggestionsKey,
        /// How many tokens AI used: the last request, and this month.
        ShowAiUsage,
        /// Every note on the project's code, to go to.
        ShowNotes,
        /// The failed test at the cursor (or the first one that failed) explained by AI.
        ExplainTestFailure,
        /// Why the terminal's last command went wrong, from AI.
        ExplainTerminalError,
        TrustFolder,
        StopTrustingFolder,
        /// Asks now whether a newer Null is out.
        CheckForUpdates,
        /// What changed in this version (since the one before, after an update).
        WhatsNew,
        /// What to send when something's wrong (see `report`), copied.
        CopyProblemReport,
        /// The newer Null out: downloaded, checked and installed; once it's ready, Null
        /// restarts with it.
        UpdateNull,
        /// A folder inside WSL as the project (Windows).
        OpenWslFolder,
        /// A folder on a server, over SSH, as the project.
        OpenSshFolder,
    ]
);

/// Where ssh's answer goes (see `askpass`).
type SshAnswer = futures::channel::oneshot::Sender<Option<String>>;

/// ⌘1…⌘8: the tab at that place on the side in use; ⌘9: its last one.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct GoToTab(pub usize);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Workspace");
    let mut keys = vec![
        KeyBinding::new("secondary-p", TogglePalette, ctx),
        // (⇧⌘P for VS Code hands; ⌘K bound last, so it's the one shown.)
        KeyBinding::new("secondary-shift-p", ShowCommands, ctx),
        KeyBinding::new("secondary-k", ShowCommands, ctx),
        KeyBinding::new("secondary-w", CloseTab, ctx),
        KeyBinding::new("secondary-b", ToggleSidebar, ctx),
        KeyBinding::new("alt-secondary-enter", ToggleFocusMode, ctx),
        KeyBinding::new("secondary-shift-b", RunTask, ctx),
        // (Ctrl+Alt+T opens a terminal on Linux desktops: JetBrains' keys there.)
        KeyBinding::new(
            if cfg!(all(unix, not(target_os = "macos"))) { "ctrl-shift-f10" } else { "alt-secondary-t" },
            RunTestAtCursor,
            ctx,
        ),
        KeyBinding::new(
            if cfg!(all(unix, not(target_os = "macos"))) { "ctrl-shift-f9" } else { "alt-shift-secondary-t" },
            DebugTestAtCursor,
            ctx,
        ),
        KeyBinding::new("alt-secondary-o", OpenRecent, ctx),
        KeyBinding::new("secondary-shift-n", NewWindow, ctx),
        KeyBinding::new("f5", StartDebugging, ctx),
        KeyBinding::new("shift-f5", StopDebugging, ctx),
        KeyBinding::new("f6", PauseDebugging, ctx),
        KeyBinding::new("f10", StepOver, ctx),
        KeyBinding::new("f11", StepInto, ctx),
        KeyBinding::new("shift-f11", StepOut, ctx),
        KeyBinding::new("enter", AddWatch, Some("DebugWatch")),
        KeyBinding::new("enter", EvaluateInDebugger, Some("DebugConsole")),
        KeyBinding::new("escape", LeaveSearch, Some("ProjectSearch")),
        KeyBinding::new("enter", ConfirmTerminalName, Some("TerminalName")),
        // The Tests list, while it has the keys itself: arrows through it, Return to the
        // file or test, Space to run it (Tab still goes through its rows and ▶ buttons).
        KeyBinding::new("down", TestsDown, Some("TestsList")),
        KeyBinding::new("up", TestsUp, Some("TestsList")),
        KeyBinding::new("enter", TestsOpen, Some("TestsList")),
        KeyBinding::new("space", TestsRun, Some("TestsList")),
        KeyBinding::new("escape", CancelTerminalName, Some("TerminalName")),
        KeyBinding::new("enter", ConfirmFileName, Some("FileName")),
        KeyBinding::new("escape", CancelFileName, Some("FileName")),
        KeyBinding::new("f8", NextProblem, ctx),
        KeyBinding::new("shift-f8", PreviousProblem, ctx),
        KeyBinding::new("ctrl-tab", SwitchTab, ctx),
        KeyBinding::new("ctrl-shift-tab", SwitchTabBack, ctx),
        KeyBinding::new("secondary-,", OpenSettings, ctx),
        KeyBinding::new("secondary-shift-f", SearchProject, ctx),
        KeyBinding::new("secondary-shift-h", ReplaceInProject, ctx),
        // Arrows rather than ⌘\, which takes several keys on many layouts.
        KeyBinding::new("alt-secondary-i", ToggleAiDrawer, ctx),
        KeyBinding::new("ctrl-shift-g", ReviewChanges, ctx),
        // (Off the Mac, Ctrl+arrows move by words: Ctrl+Shift+PgUp and PgDn there.)
        KeyBinding::new(
            if cfg!(target_os = "macos") { "ctrl-cmd-right" } else { "ctrl-shift-pagedown" },
            MoveTabRight,
            ctx,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") { "ctrl-alt-cmd-right" } else { "ctrl-alt-right" },
            OpenOnOtherSide,
            ctx,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") { "ctrl-cmd-left" } else { "ctrl-shift-pageup" },
            MoveTabLeft,
            ctx,
        ),
        KeyBinding::new("secondary-shift-e", ShowFiles, ctx),
        KeyBinding::new("escape", FocusCode, Some("FileTree")),
        KeyBinding::new("escape", FocusCode, Some("Controls")),
        KeyBinding::new("secondary-\\", FocusOtherSide, ctx),
        KeyBinding::new("down", PopupNext, Some("PopupMenu")),
        KeyBinding::new("up", PopupPrevious, Some("PopupMenu")),
        KeyBinding::new("enter", PopupConfirm, Some("PopupMenu")),
        KeyBinding::new("space", PopupConfirm, Some("PopupMenu")),
        KeyBinding::new("escape", PopupClose, Some("PopupMenu")),
        KeyBinding::new(
            if cfg!(target_os = "macos") { "cmd-alt-shift-left" } else { "alt-shift-pageup" },
            MoveTabEarlier,
            ctx,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") { "cmd-alt-shift-right" } else { "alt-shift-pagedown" },
            MoveTabLater,
            ctx,
        ),
        KeyBinding::new("ctrl-`", ToggleTerminal, ctx),
        KeyBinding::new("ctrl-shift-`", NewTerminal, ctx),
        KeyBinding::new("ctrl-~", NewTerminal, ctx),
        KeyBinding::new("ctrl-g", GoToLine, ctx),
        KeyBinding::new("secondary-shift-m", ShowProblems, ctx),
        KeyBinding::new("secondary-shift-o", GoToSymbol, ctx),
        KeyBinding::new("secondary-t", GoToSymbolInProject, ctx),
        // (On a Mac ⌥ with a letter types a character, ⌥Z an Â in French: ⌃⌥Z there.)
        KeyBinding::new(if cfg!(target_os = "macos") { "ctrl-alt-z" } else { "alt-z" }, ToggleWordWrap, ctx),
        KeyBinding::new("secondary-n", NewUntitled, ctx),
        KeyBinding::new("secondary-shift-s", SaveAs, ctx),
        // Also here, not only in the editor: saving must work wherever the keyboard is
        // (the file tree after clicking a file, the terminal, the find bar...).
        KeyBinding::new("secondary-s", Save, ctx),
        KeyBinding::new("secondary-alt-s", SaveAll, ctx),
        KeyBinding::new("secondary-shift-t", ReopenClosedTab, ctx),
        KeyBinding::new("secondary-=", IncreaseFontSize, ctx),
        KeyBinding::new("secondary-+", IncreaseFontSize, ctx),
        KeyBinding::new("secondary--", DecreaseFontSize, ctx),
        KeyBinding::new("secondary-0", ResetFontSize, ctx),
        KeyBinding::new("alt-secondary-=", ZoomIn, ctx),
        KeyBinding::new("alt-secondary-+", ZoomIn, ctx),
        KeyBinding::new("alt-secondary--", ZoomOut, ctx),
        KeyBinding::new("alt-secondary-0", ResetZoom, ctx),
        KeyBinding::new("secondary-1", GoToTab(1), ctx),
        KeyBinding::new("secondary-2", GoToTab(2), ctx),
        KeyBinding::new("secondary-3", GoToTab(3), ctx),
        KeyBinding::new("secondary-4", GoToTab(4), ctx),
        KeyBinding::new("secondary-5", GoToTab(5), ctx),
        KeyBinding::new("secondary-6", GoToTab(6), ctx),
        KeyBinding::new("secondary-7", GoToTab(7), ctx),
        KeyBinding::new("secondary-8", GoToTab(8), ctx),
        KeyBinding::new("secondary-9", GoToTab(9), ctx),
        KeyBinding::new("secondary-shift-backspace", GoToLastEdit, ctx),
    ];
    if cfg!(target_os = "macos") {
        keys.extend([
            KeyBinding::new("cmd-o", Open, ctx),
            KeyBinding::new("cmd-shift-]", NextTab, ctx),
            KeyBinding::new("cmd-shift-[", PreviousTab, ctx),
            KeyBinding::new("ctrl--", GoBack, ctx),
            KeyBinding::new("ctrl-r", OpenRecent, ctx),
            KeyBinding::new("ctrl-shift--", GoForward, ctx),
            KeyBinding::new("ctrl-_", GoForward, ctx),
            // As in iTerm: in the terminal, another beside it; another, one closed, the next.
            KeyBinding::new("cmd-d", SplitTerminal, Some("Terminal")),
            KeyBinding::new("cmd-t", NewTerminal, Some("Terminal")),
            KeyBinding::new("cmd-w", CloseTerminal, Some("Terminal")),
            KeyBinding::new("cmd-shift-]", NextTerminal, Some("Terminal")),
            KeyBinding::new("cmd-shift-[", PreviousTerminal, Some("Terminal")),
        ]);
    } else {
        keys.extend([
            // (The system's dialog picks files or folders, not both: Ctrl+O a folder, the
            // project, as work starts there; a file from inside it is Ctrl+P away.)
            KeyBinding::new("ctrl-o", OpenFolder, ctx),
            // A letter: on every keyboard (Ctrl+` too, where the keyboard has it).
            KeyBinding::new("ctrl-j", ToggleTerminal, ctx),
            KeyBinding::new("alt-left", GoBack, ctx),
            KeyBinding::new("alt-right", GoForward, ctx),
            KeyBinding::new("ctrl-pagedown", NextTab, ctx),
            KeyBinding::new("ctrl-pageup", PreviousTab, ctx),
            // As in VS Code: in the terminal, another beside it; one closed, the next.
            KeyBinding::new("ctrl-shift-5", SplitTerminal, Some("Terminal")),
            KeyBinding::new("ctrl-shift-w", CloseTerminal, Some("Terminal")),
            KeyBinding::new("ctrl-pagedown", NextTerminal, Some("Terminal")),
            KeyBinding::new("ctrl-pageup", PreviousTerminal, Some("Terminal")),
            // The shell's own word keys (Alt+←/→ go back and forth elsewhere; Alt+Z wraps).
            KeyBinding::new("alt-left", gpui::NoAction {}, Some("Terminal")),
            KeyBinding::new("alt-right", gpui::NoAction {}, Some("Terminal")),
            KeyBinding::new("alt-z", gpui::NoAction {}, Some("Terminal")),
        ]);
    }
    cx.bind_keys(keys);
}

/// What a tab's right-click menu offers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum TabMenuItem {
    Pin,
    Unpin,
    Close,
    CloseOthers,
    CloseToTheRight,
    CloseSaved,
    CopyPath,
    CopyRelativePath,
    Reveal,
    OpenInTerminal,
    OtherSide,
    MoveRight,
    MoveDown,
    /// Back to the first side: left, or above.
    MoveBack,
    History,
    CopyLink,
    /// A copy of it in a new tab, its name asked for.
    Duplicate,
    /// Its name asked for in its tab: renamed there.
    Rename,
}

impl TabMenuItem {
    fn label(self) -> &'static str {
        match self {
            TabMenuItem::Pin => "Pin Tab",
            TabMenuItem::Unpin => "Unpin Tab",
            TabMenuItem::Close => "Close",
            TabMenuItem::CloseOthers => "Close Others",
            TabMenuItem::CloseToTheRight => "Close Tabs to the Right",
            TabMenuItem::CloseSaved => "Close Saved Tabs",
            TabMenuItem::CopyPath => "Copy Path",
            TabMenuItem::CopyRelativePath => "Copy Relative Path",
            TabMenuItem::Reveal => crate::file_tree::REVEAL_LABEL,
            TabMenuItem::OpenInTerminal => "Open in Terminal",
            TabMenuItem::OtherSide => "Open on the Other Side Too",
            TabMenuItem::MoveRight => "Move to the Right",
            TabMenuItem::MoveDown => "Move Below",
            TabMenuItem::MoveBack => "Move Back",
            TabMenuItem::History => "Show History",
            TabMenuItem::CopyLink => "Copy Link to Line",
            TabMenuItem::Duplicate => "Duplicate…",
            TabMenuItem::Rename => "Rename…",
        }
    }

    /// Items that start a group get a line above them.
    fn starts_group(self) -> bool {
        matches!(
            self,
            TabMenuItem::Close
                | TabMenuItem::Rename
                | TabMenuItem::OtherSide
                | TabMenuItem::MoveRight
                | TabMenuItem::MoveBack
                | TabMenuItem::Duplicate
        )
    }
}

/// A tab's right-click menu: the tab, and where the click was.
struct TabMenu {
    editor: Entity<Editor>,
    position: Point<Pixels>,
}

/// A right-click in a file's text or a terminal: what can be done there, where it was
/// clicked, and where the keys go to do it.
struct TextMenu {
    keys: FocusHandle,
    position: Point<Pixels>,
    items: Vec<TextMenuItem>,
    /// In a file's text: the file, and where in it the click was.
    clicked: Option<(Entity<Editor>, usize)>,
}

/// Whether Null is in its first few launches (counted once a launch, in its own data
/// folder): the status bar's tips show only then.
fn early_launch() -> bool {
    const TIPS_FOR: u32 = 3;
    static EARLY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *EARLY.get_or_init(|| {
        if cfg!(test) {
            return true;
        }
        let Some(file) = crate::tools::data_dir().map(|d| d.join("launches")) else { return true };
        let launches: u32 = std::fs::read_to_string(&file).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0) + 1;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        std::fs::write(&file, launches.to_string()).ok();
        launches <= TIPS_FOR
    })
}

/// What a merge (rebase, …) is called in what's said about it.
fn joining_name(kind: git::Joining) -> &'static str {
    match kind {
        git::Joining::Merge => "the merge",
        git::Joining::Rebase => "the rebase",
        git::Joining::CherryPick => "the cherry-pick",
        git::Joining::Revert => "the revert",
    }
}

/// What a terminal's menu offers: copying what's selected, pasting, clearing; another
/// terminal beside it or a new one.
fn terminal_menu_items(selected: bool) -> Vec<TextMenuItem> {
    let item = |label, action: Box<dyn Action>, group| TextMenuItem { label, action, group, at_click: false };
    let mut items = Vec::new();
    if selected {
        items.push(item("Copy", Box::new(crate::terminal::Copy), false));
    }
    items.push(item("Paste", Box::new(crate::terminal::Paste), false));
    items.push(item("Clear", Box::new(crate::terminal::Clear), false));
    items.push(item("Split Terminal", Box::new(SplitTerminal), true));
    items.push(item("New Terminal", Box::new(NewTerminal), false));
    items
}

/// An item of the text's menu: what it's called, what it does, and whether a line sets it
/// apart from the ones above.
struct TextMenuItem {
    label: &'static str,
    action: Box<dyn Action>,
    group: bool,
    /// Done on the word clicked, even when that was inside a selection (Go to
    /// Definition...): the caret goes there first.
    at_click: bool,
}

/// The program `cargo build` makes for a project: its first `[[bin]]`, or the package
/// named in Cargo.toml, in target/debug.
/// The program `cargo build --message-format=json` says it built: the one named as
/// `expected` is (its file name), else the only one; None when it built none, or several
/// and none of them is the one expected (which, isn't for Null to guess).
fn built_program(messages: &str, expected: Option<&Path>) -> Option<PathBuf> {
    let programs: Vec<PathBuf> = messages
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-artifact")
        .filter(|m| {
            m["target"]["kind"].as_array().is_some_and(|kinds| kinds.iter().any(|k| k == "bin" || k == "example"))
        })
        .filter_map(|m| m["executable"].as_str().map(PathBuf::from))
        .collect();
    let wanted = expected.and_then(Path::file_name);
    let only = (programs.len() == 1).then(|| &programs[0]);
    programs.iter().find(|p| p.file_name() == wanted).or(only).cloned()
}

/// The test programs in cargo's messages (`cargo test --no-run`); with `of_src`, only the
/// library's and programs' own (a test in `src/` is in one of those, not in `tests/`,
/// `benches/` or an example, which may not even list their tests: `harness = false`).
fn test_programs(messages: &str, of_src: bool) -> Vec<PathBuf> {
    let elsewhere = |m: &serde_json::Value| {
        m["target"]["kind"]
            .as_array()
            .is_some_and(|kinds| kinds.iter().any(|k| k == "test" || k == "bench" || k == "example"))
    };
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["profile"]["test"] == true)
        .filter(|m| !of_src || !elsewhere(m))
        .filter_map(|m| m["executable"].as_str().map(PathBuf::from))
        .collect()
}

/// Of the test `programs`, the one that has test `id` (each is asked for its list, and
/// given 10 seconds to answer).
/// cargo with `args`, in `dir`: on its server for a folder on one.
fn cargo_in(dir: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    if let Some(remote) = crate::remote::of(dir) {
        return crate::remote::command(&remote.host, Some(&remote.path), "cargo", args).output();
    }
    let cargo = crate::tools::find("cargo").unwrap_or_else(|| PathBuf::from("cargo"));
    crate::tools::command(cargo).args(args).current_dir(dir).output()
}

/// A path cargo printed, run for `dir`, as Null reaches it (a server's in Null's form).
fn printed_in(dir: &Path, path: PathBuf) -> PathBuf {
    match crate::remote::of(dir) {
        Some(remote) => crate::remote::path(&remote.host, &path.to_string_lossy()),
        None => path,
    }
}

fn program_with_test(programs: &[PathBuf], id: &str, cwd: &Path) -> Option<PathBuf> {
    if programs.len() == 1 {
        return programs.first().cloned();
    }
    programs.iter().find(|program| lists_test(program, id, cwd)).cloned()
}

fn lists_test(program: &Path, id: &str, cwd: &Path) -> bool {
    use std::io::Read;
    use std::process::Stdio;
    // On a server: asked there (10 seconds at most).
    if let (Some(remote), Some(on)) = (crate::remote::of(cwd), crate::remote::of(program)) {
        let q = crate::remote::quote;
        let script = format!("cd {} && timeout 10 {} --list --exact {}", q(&remote.path), q(&on.path), q(id));
        return crate::remote::run(&remote.host, &script)
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| l == format!("{id}: test")));
    }
    let Ok(mut child) = crate::tools::command(program)
        .args(["--list", "--exact", id])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    // Read as it comes (a long list would fill the pipe and wait).
    let mut out = child.stdout.take();
    let (sender, list) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(out) = out.as_mut() {
            out.read_to_string(&mut text).ok();
        }
        sender.send(text).ok();
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50))
            }
            _ => {
                child.kill().ok();
                child.wait().ok();
                return false;
            }
        }
    }
    // (Something it started may hold its output open: not waited for past the deadline.)
    let left = deadline.saturating_duration_since(std::time::Instant::now());
    list.recv_timeout(left.max(std::time::Duration::from_millis(200)))
        .unwrap_or_default()
        .lines()
        .any(|l| l == format!("{id}: test"))
}

fn cargo_program(root: &Path) -> Option<PathBuf> {
    let manifest = crate::project_fs::read_to_string(&root.join("Cargo.toml")).ok()?;
    let mut section = String::new();
    let (mut package, mut bin) = (None, None);
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        if key.trim() != "name" {
            continue;
        }
        let value = value.trim().trim_matches('"').to_string();
        match section.as_str() {
            "[[bin]]" if bin.is_none() => bin = Some(value),
            "[package]" => package = Some(value),
            _ => {}
        }
    }
    let name = bin.or(package)?;
    // (A server's: Linux's, no .exe.)
    let exe = if cfg!(windows) && !crate::remote::is_remote(root) { format!("{name}.exe") } else { name };
    Some(root.join("target").join("debug").join(exe))
}

/// A place visited, to come back to with Back and Forward.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    path: PathBuf,
    /// Line and column of the caret.
    point: (usize, usize),
}

/// How many places Back remembers.
const MAX_PLACES: usize = 100;

/// Where the window is, in the session's terms.
fn window_state(window: &Window) -> crate::session::WindowState {
    let (bounds, maximized) = match window.window_bounds() {
        gpui::WindowBounds::Windowed(b) => (b, false),
        gpui::WindowBounds::Maximized(b) | gpui::WindowBounds::Fullscreen(b) => (b, true),
    };
    crate::session::WindowState {
        x: f32::from(bounds.origin.x),
        y: f32::from(bounds.origin.y),
        width: f32::from(bounds.size.width),
        height: f32::from(bounds.size.height),
        maximized,
    }
}

/// Chrome dims to this while you type.
const DIMMED: f32 = 0.12;
const FADE_OUT: Duration = Duration::from_millis(700);
const FADE_IN: Duration = Duration::from_millis(180);
/// Mouse movement smaller than this (trackpad jitter) doesn't bring the chrome back.
const WAKE_DISTANCE: f32 = 6.;
const SIDEBAR_WIDTH: f32 = crate::file_tree::TREE_WIDTH;
/// Search results need more room than file names.
const SEARCH_SIDEBAR_WIDTH: f32 = 340.;
/// How narrow and wide the sidebar can be dragged.
const SIDEBAR_MIN: f32 = 170.;
const SIDEBAR_MAX: f32 = 640.;
const SIDEBAR_SLIDE: Duration = Duration::from_millis(260);
const TERMINAL_HEIGHT: f32 = 300.;
const TERMINAL_SLIDE: Duration = Duration::from_millis(240);
/// Room for the window buttons at the left of the title bar.
/// How many characters wide Focus mode's column of text is.
const FOCUS_COLUMNS: f32 = 100.;
/// What Open picks: on the Mac a file or a folder in one dialog; elsewhere files (folders
/// through Open Folder).
pub const OPEN_LABEL: &str = if cfg!(target_os = "macos") { "Open File or Folder…" } else { "Open File…" };

const TITLEBAR_INSET: f32 = if cfg!(target_os = "macos") { 84. } else { 12. };

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// A value that eases toward 0 or 1 when switched.
struct Transition {
    on: bool,
    from: f32,
    changed_at: Instant,
}

impl Transition {
    fn new(on: bool) -> Self {
        Self { on, from: if on { 1. } else { 0. }, changed_at: Instant::now() - Duration::from_secs(1) }
    }

    /// Current value and whether it's still moving.
    fn value(&self, on_duration: Duration, off_duration: Duration) -> (f32, bool) {
        let (target, duration) = if self.on { (1., on_duration) } else { (0., off_duration) };
        let t = (Instant::now() - self.changed_at).as_secs_f32() / duration.as_secs_f32();
        (self.from + (target - self.from) * smoothstep(t), t < 1.)
    }

    fn set(&mut self, on: bool, on_duration: Duration, off_duration: Duration) {
        if on != self.on {
            self.from = self.value(on_duration, off_duration).0;
            self.on = on;
            self.changed_at = Instant::now();
        }
    }
}

/// An AI task: running in the background, then waiting for its changes to be reviewed.
struct AiTaskRun {
    title: String,
    state: TaskState,
    /// The running tool, so it can be stopped.
    child: Arc<std::sync::Mutex<Option<std::process::Child>>>,
    /// Set to stop a task running through an API (between two steps).
    stop: Arc<std::sync::atomic::AtomicBool>,
    /// Files you saved while it ran: their changes aren't the task's alone.
    yours: HashSet<PathBuf>,
    /// The project as it was before the task (once copied): its changes shown in open
    /// files as it works.
    before: Option<Arc<crate::ai::task::Snapshot>>,
    /// A question the task waits on (may it run this?): where the answer goes.
    #[allow(clippy::type_complexity)]
    asking: Option<Arc<dyn Fn(Option<String>) + Send + Sync>>,
    _task: Option<Task<()>>,
}

/// How a test did when last run from the list (or a run that printed its name).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestStatus {
    Running,
    Passed,
    Failed,
}

enum TaskState {
    /// Saving open files and copying the project, to compare with afterwards.
    Starting,
    /// At work (its steps shown in AI's bubble).
    Running,
    /// Done: the files it changed, still to review.
    Review(Vec<crate::ai::task::FileChange>),
}

/// A tab being dragged: to another place in the tabs, or to the other side.
#[derive(Clone)]
struct DraggedTab {
    editor: Entity<Editor>,
    label: SharedString,
}

/// What follows the pointer while a tab is dragged: its name, as a small pill.
struct TabGhost {
    label: SharedString,
}

impl Render for TabGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        div()
            .px(px(12.))
            .py(px(4.))
            .rounded(px(ui::R_CONTROL))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.line_strong)
            .shadow_md()
            .text_size(px(ui::T_MD))
            .text_color(theme.foreground)
            .font_family(cx.global::<Fonts>().ui.clone())
            .child(self.label.clone())
    }
}

/// The line between the two sides, being dragged to resize them.
#[derive(Clone)]
struct DraggedDivider;

/// The terminal's top edge, dragged to make it taller or shorter.
struct DraggedTerminalEdge;

/// The sidebar's right edge, dragged to make it wider or narrower.
struct DraggedSidebarEdge;

/// How long the tabs' highlight takes to slide, and a closed tab to shrink away.
const TAB_SLIDE: Duration = Duration::from_millis(170);

/// What moves in a row of tabs: its highlight going to the tab shown, tabs closing.
#[derive(Default)]
struct TabMotion {
    /// Each tab's place in the row as last drawn (from the row's start): its editor's id,
    /// left, width.
    places: Vec<(gpui::EntityId, f32, f32)>,
    /// What each child of the row was, in order (a tab's editor, or None), for `places`.
    kinds: Vec<Option<gpui::EntityId>>,
    /// The tab the highlight is on, or going to.
    target: Option<gpui::EntityId>,
    /// Where it slides from, and since when.
    slide: Option<(f32, f32, Instant)>,
    /// Where it was drawn last.
    drawn: Option<(f32, f32)>,
    /// Tabs closed, shrinking away: the tab before them in the row, their width, name, since.
    closing: Vec<(Option<gpui::EntityId>, f32, SharedString, Instant)>,
}

fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(4)
}

/// A new file being named in its tab (⌘N): its editor, the field, the folder it goes in,
/// and what's wrong with the name typed, if anything.
struct FileNaming {
    editor: Entity<Editor>,
    input: Entity<crate::text_input::TextInput>,
    dir: PathBuf,
    problem: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// A terminal being named: which one, the field, and the watch on the field losing focus.
struct TerminalRename {
    terminal: gpui::EntityId,
    input: Entity<crate::text_input::TextInput>,
    _blur: Subscription,
}

struct Tab {
    editor: Entity<Editor>,
    /// Which side it's on: 0 left (or the only one), 1 right.
    side: usize,
    /// Kept at the front of its side, and out of "Close Others" and the like.
    pinned: bool,
    /// Opened in passing (one click in the files): the next file so opened takes its place,
    /// until it's edited, double-clicked or pinned.
    passing: bool,
    _subscriptions: [Subscription; 2],
}

/// Files bigger than this are read in the background, a stand-in in their tab meanwhile.
#[cfg(not(test))]
const READ_IN_BACKGROUND_FROM: u64 = 64 * 1024 * 1024;
#[cfg(test)]
const READ_IN_BACKGROUND_FROM: u64 = 1024 * 1024;

pub struct Workspace {
    /// The folders the window has open (the files, search, git… work across them).
    roots: crate::roots::ProjectRoots,
    /// The folder whose repository git acts on: the Git panel, the branch in the status
    /// bar, commit, push… With several folders, the one of the file at hand (or picked).
    git_root: PathBuf,
    focus_handle: FocusHandle,
    tree: Entity<FileTree>,
    lsp: Entity<LspStore>,
    project_search: Entity<ProjectSearch>,
    /// On while the sidebar shows project search instead of files.
    sidebar_search: Transition,
    /// The open file's outline as last given to the files (its editor, text and caret's
    /// symbol), so it's given again only when that changes.
    tree_outline: Option<(gpui::EntityId, u64, Option<usize>)>,
    /// The sidebar shows the project's tests (see `crate::test_at::discover`).
    sidebar_tests: bool,
    /// The sidebar shows the Changes tab (git).
    sidebar_git: bool,
    git_view: Entity<crate::git::view::GitView>,
    /// AI's bubble (⌥⌘I), in the bottom right corner: its conversation or task.
    ai_drawer: Entity<crate::ai::drawer::AiDrawer>,
    /// A commit looked at, in the place of the code (until a file's opened, or Esc).
    git_page: Option<(Entity<crate::git::commit_page::CommitPage>, Subscription)>,
    /// A pull request (or issue) looked at, the same way.
    github_page: Option<(Entity<crate::git::github_page::GitHubPage>, Subscription)>,
    /// A merge (rebase, cherry-pick, revert) git is waiting in, and the files in it with
    /// conflicts left.
    joining: Option<git::JoiningState>,
    to_settle: Vec<PathBuf>,
    /// The project's own Python environment (`.venv`), if it has one.
    python_env: Option<PathBuf>,
    /// The open file's (its package's own, in a monorepo), and which file that was for.
    python_env_here: Option<(PathBuf, Option<PathBuf>)>,
    /// The tests found (None: not looked for yet), and the search for them.
    tests: Option<std::rc::Rc<Vec<crate::test_at::FileTests>>>,
    tests_task: Option<Task<()>>,
    /// Whether the project looks like one with tests (before they're looked for).
    testable: bool,
    /// How each test (file, name) did when last run.
    test_status: std::collections::HashMap<(PathBuf, String), TestStatus>,
    /// The output of the last run where a test failed, for explaining it.
    failed_run: Option<String>,
    /// A run's output that came before the project's tests were known (see `find_tests`).
    results_waiting: Vec<crate::terminal::Ran>,
    /// The tests run from the list, and the command running them.
    tests_running: Option<(String, Vec<(PathBuf, String)>)>,
    tests_scroll: UniformListScrollHandle,
    /// The Tests list's row the arrows are on.
    tests_cursor: usize,
    /// The outline last read: whose (an editor), at which revision of its text.
    outline: Option<(gpui::EntityId, u64, std::rc::Rc<Vec<crate::outline::Item>>)>,
    /// When the outline was last worked out, and the redraw asked for once typing pauses
    /// (a big file's isn't worked out again on every keystroke).
    outline_at: Instant,
    outline_later: Option<Task<()>>,
    tabs: Vec<Tab>,
    /// The tab with the keyboard: the one shown on the side being worked in.
    active: Option<usize>,
    /// The tab each side shows.
    shown: [Option<Entity<Editor>>; 2],
    /// The tabs' editors, the one used last first (for ⌃Tab).
    used: Vec<gpui::EntityId>,
    /// While ⌃ is held after ⌃Tab: how far down `used` it has gone. Letting go of ⌃ makes
    /// the tab reached the last used.
    switching: Option<usize>,
    /// How much of the width the left side takes when split (of the height, stacked).
    split_ratio: f32,
    /// The terminal's height, as dragged (`TERMINAL_HEIGHT` until then); and whether it
    /// takes all the room it can, over the code.
    terminal_height: f32,
    /// The sidebar's width (in points at 100%), as dragged.
    sidebar_base: f32,
    terminal_maximized: bool,
    /// The two sides one above the other, rather than side by side.
    stacked: bool,
    sidebar: Transition,
    chrome: Transition,
    last_mouse: Option<Point<Pixels>>,
    palette: Option<(Entity<Palette>, Subscription)>,
    /// Linux drawing its own frame: the title bar pressed, the window moved once the mouse
    /// goes (so a double-click still maximises).
    moving_window: bool,
    /// While AI's dot shows: a redraw soon, so it goes when AI's done (or its failure's old).
    ai_dot_watch: Option<Task<()>>,
    /// A web page's folder served for the browser, reloading it on changes.
    live_preview: Option<crate::live_preview::LivePreview>,
    settings_panel: Option<(Entity<SettingsPanel>, Subscription)>,
    /// The first-launch screen, until it's been seen.
    welcome: Option<(Entity<Welcome>, Subscription)>,
    /// Files whose tabs were closed, most recent last, for Cmd+Shift+T.
    recently_closed: Vec<PathBuf>,
    /// Files activated lately, most recent first, for the palette.
    recent_files: Vec<PathBuf>,
    /// Actions run from the palette lately, most recent first.
    recent_commands: Vec<&'static str>,
    /// Watches the project folder so the tree and open files follow changes made elsewhere.
    _watcher: Option<Box<dyn notify::Watcher + Send>>,
    /// The watcher being made, off the window's thread (see `watch_here`).
    _watcher_made: Option<Task<()>>,
    watch_task: Option<Task<()>>,
    index_task: Option<Task<()>>,
    session_task: Option<Task<()>>,
    /// The tab strip, scrolled so the current tab is always in view.
    tab_scroll: [gpui::ScrollHandle; 2],
    /// An open menu (a tab's, the text's) has the keys while it shows; where they were.
    menu_focus: FocusHandle,
    /// The Tests panel's, for its rows by keys.
    tests_focus: FocusHandle,
    /// The Debug panel's, for its controls by keys.
    debug_focus: FocusHandle,
    menu_keys_from: Option<FocusHandle>,
    /// The menu's item the keys are on.
    menu_selected: Option<usize>,
    /// Each row's highlight and closing tabs (filled in as they're drawn).
    tab_motion: std::rc::Rc<std::cell::RefCell<[TabMotion; 2]>>,
    /// The window's place on screen, for the session.
    window_state: Option<crate::session::WindowState>,
    reindex_task: Option<Task<()>>,
    /// The editor and its view (caret line, column, top line) before a symbol list
    /// started showing places in it.
    view_before_preview: Option<(Entity<Editor>, (usize, usize, usize))>,
    /// What git says changed since the last commit, and the task reading it.
    git_status: Vec<(PathBuf, git::FileStatus)>,
    git_status_task: Option<Task<()>>,
    /// When git's status was last asked (see `refresh_git_status`).
    git_status_at: Instant,
    /// The list of changes is open: opening a file from it shows its changes.
    git_listing: bool,
    /// The history a list shows (⌥ picking one compares the file with it), and its file.
    history: Option<(PathBuf, Vec<Past>)>,
    /// While Paste from History is open: what its rows stand for.
    clipboard_list: Option<Vec<gpui::ClipboardItem>>,
    /// A tab's right-click menu, while open.
    tab_menu: Option<TabMenu>,
    text_menu: Option<TextMenu>,
    /// Only the code: no sidebar, tabs, status bar or terminal, the text centered.
    focus_mode: bool,
    /// Places to go back and forward to, most recent last.
    back: Vec<Place>,
    forward: Vec<Place>,
    /// Going back or forward: the moves it makes aren't places to remember.
    navigating: bool,
    /// The file Compare with File… was asked from, while a file to compare it with is picked.
    compare_from: Option<Entity<Editor>>,
    /// Where the last edit was made, in any file: Go to Last Edit goes back there.
    last_edit: Option<Place>,
    /// Commands run from ⌘⇧B, the last first, and the task each was (by name): a task
    /// naming the file comes back for the file at hand, not the one it ran on.
    recent_runs: Vec<(String, Option<String>)>,
    /// The debugger, and its panel (shown while debugging, and after, until closed).
    debugger: Entity<crate::debugger::Debugger>,
    debug_panel_open: bool,
    debug_output_scroll: gpui::ScrollHandle,
    /// While paused, the panel shows the variables and the calls; this shows the output instead.
    debug_show_output: bool,
    /// The paused call's variables the code shows, with values worth showing.
    debug_locals: Vec<crate::debugger::Variable>,
    /// The variables' values at the stop before (by name): one that's changed shows so.
    debug_before: std::collections::HashMap<String, String>,
    /// The variables where it stopped (the top call's), whichever call is looked at: what
    /// the next stop's are compared with.
    debug_top: std::collections::HashMap<String, String>,
    /// The call looked at while paused (0: where it stopped): only its variables are told
    /// changed.
    debug_frame: usize,
    /// Renames asked for and waiting their turn (see `queue_rename`), and whether one is
    /// under way.
    renames: std::collections::VecDeque<(PathBuf, PathBuf)>,
    renaming: bool,
    /// The problems the last command in the terminal reported (a build's errors), and
    /// that command (`cargo build`).
    reported: Vec<(PathBuf, lsp_types::Diagnostic)>,
    reported_by: String,
    /// The shown terminal's new name, being typed.
    terminal_rename: Option<TerminalRename>,
    file_naming: Option<FileNaming>,
    /// Where an expression to watch is typed, under the variables while paused.
    debug_watch: Entity<crate::text_input::TextInput>,
    /// The Debug panel's console line (while paused).
    debug_console: Entity<crate::text_input::TextInput>,
    /// The program to debug, when the project doesn't say (no Cargo.toml): asked once.
    debug_program: Option<PathBuf>,
    /// The test debugged last (⌥⇧⌘T): what Debug Again runs, until F5 debugs the program.
    debugged_test: Option<crate::test_at::RustTest>,
    /// In tests: the VS Code settings file there is (never yours).
    #[cfg(test)]
    vs_code_settings_file: Option<(&'static str, PathBuf)>,
    /// Counts the builds started for debugging: only the latest one's program is run.
    debug_builds: u64,
    /// The projects for the list about to open.
    pending_projects: Vec<PathBuf>,
    /// The tasks for the list about to open.
    pending_tasks: Vec<crate::tasks::ProjectTask>,
    /// The branches for the branch list about to open.
    pending_branches: Vec<git::Branch>,
    /// The AI task running or waiting for review, if any.
    ai_task: Option<AiTaskRun>,
    /// Commands the next palette list shows after its places (a task's "Keep all").
    pending_commands: Vec<crate::palette::Command>,
    /// For a file open on both sides: each copy's buffer revision last passed to the other.
    twin_seen: std::collections::HashMap<gpui::EntityId, u64>,
    /// Quit was asked and this window's unsaved changes were answered for.
    pub quitting: bool,
    /// Unsaved work was just kept for next time: the backup stays.
    keeping_unsaved: bool,
    /// Opened by `null --wait <file>` (git's editor): that file's tab closing quits, and
    /// nothing of the project's session or backups is written.
    pub waiting_for: Option<PathBuf>,
    /// Quitting (or closing the window) though a command runs in a terminal: said yes to.
    stopping_commands: bool,
    /// Writing unsaved work to its backup, once typing pauses.
    backup_task: Option<Task<()>>,
    /// Saves waiting for a pause in typing, by editor.
    auto_saves: std::collections::HashMap<gpui::EntityId, Task<()>>,
    /// Changed source files waiting to be read again.
    reindex_pending: HashSet<PathBuf>,
    /// What the project's .gitignore leaves out of the index.
    /// Each folder's `.gitignore`: what changes there needn't be indexed or reported.
    ignore_rules: Vec<(PathBuf, ignore::gitignore::Gitignore)>,
    /// The AI answer panel, while open.
    key_prompt: Option<(Entity<KeyPrompt>, Subscription)>,
    /// What ssh asks, asked here (see `askpass`): the one shown, with whoever waits for its
    /// answer (the same question asked again meanwhile, all of them), then those after it.
    ssh_prompt: Option<(Entity<crate::ssh_prompt::SshPrompt>, Subscription, Vec<SshAnswer>)>,
    /// Whether to move what's picked in the files to the Trash.
    trash_prompt: Option<(Entity<crate::trash_prompt::TrashPrompt>, Subscription)>,
    ssh_questions: std::collections::VecDeque<crate::askpass::Ask>,
    /// A short message at the bottom of the window, and when it appeared.
    notice: Option<(String, Instant)>,
    /// What a click on the notice does, if anything.
    notice_click: Option<Box<dyn gpui::Action>>,
    /// The notices shown lately, newest last (Recent Notices lists them).
    past_notices: Vec<(String, std::time::SystemTime)>,
    notice_task: Option<Task<()>>,
    /// Where suggestions come from was asked this session (answers from a command line
    /// tool, too slow for them): asked once.
    asked_suggestions: bool,
    /// A notice for when Null comes back to the front (a command finished meanwhile).
    notice_on_return: Option<String>,
    /// The terminal, once opened. It keeps running while the panel is hidden.
    /// The shells open in the terminal panel, and the one shown.
    terminals: Vec<(Entity<TerminalView>, Vec<Subscription>)>,
    active_terminal: usize,
    /// Two terminals side by side (left, right), shown while one of them is the current.
    terminal_pair: Option<(gpui::EntityId, gpui::EntityId)>,
    terminal_open: Transition,
    /// The current git branch of the project, if it's a repository.
    branch: Option<String>,
    /// Commits to push and to pull, against the branch's upstream as last fetched.
    sync: Option<(usize, usize)>,
    branch_task: Option<Task<()>>,
    /// When language support first became ready this session, to show a short tip once.
    ready_since: Option<Instant>,
    /// Since when the language server has been starting or checking: said only once it's
    /// taken a moment (a quick check isn't worth a word flickering by).
    busy_since: Option<Instant>,
    /// Where focus goes back to when the palette closes.
    focus_before_palette: Option<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let roots = crate::roots::ProjectRoots::new(root.clone());
        let _step = crate::trace::step(|| "workspace made (its session restored)".into());
        crate::palette::list_files_soon(crate::roots::ProjectRoots::new(root.clone()), cx);
        let testable = Self::looks_testable(&root);
        // This project's own settings, over yours, while its window is in front.
        crate::settings::use_project(&root, cx);
        let project_search = cx.new(|cx| ProjectSearch::new(root.clone(), cx));
        let git_view = cx.new(|cx| crate::git::view::GitView::new(root.clone(), cx));
        let lsp = cx.new(|_| LspStore::new(root.clone()));
        let ignore_rules = vec![(root.clone(), crate::project_index::ignore_rules(&root))];
        let tree = cx.new(|cx| {
            let mut tree = FileTree::new(root, cx);
            // Renaming a file can update the code that names it: the workspace sees to it.
            tree.ask_before_renaming = true;
            tree.set_hidden(&cx.global::<Settings>().hidden_paths(), cx);
            tree
        });
        let subscriptions = vec![
            cx.subscribe_in(&tree, window, |this, _, event, window, cx| match event {
                FileTreeEvent::Open(path) | FileTreeEvent::Created(path) => this.open_file(path.clone(), window, cx),
                FileTreeEvent::OpenToTheSide(path) => this.open_to_the_side(path.clone(), window, cx),
                FileTreeEvent::GoToLine(path, row) => {
                    let (path, row) = (path.clone(), *row);
                    this.open_file(path, window, cx);
                    this.go_to_outline_row(row, window, cx);
                }
                FileTreeEvent::Preview(path) => {
                    this.open_file_passing(path.clone(), window, cx);
                    window.focus(&this.tree.focus_handle(cx));
                }
                FileTreeEvent::Renamed { from, to } => this.paths_renamed(from, to, cx),
                FileTreeEvent::RenameRequested { from, to } => this.queue_rename(from.clone(), to.clone(), cx),
                FileTreeEvent::Trashed(path) => this.path_trashed(path, window, cx),
                FileTreeEvent::AskToTrash { question, detail } => {
                    this.ask_to_trash(question.clone(), detail.clone(), window, cx)
                }
                FileTreeEvent::OpenTerminal(dir) => this.open_terminal_in(dir.clone(), window, cx),
                FileTreeEvent::FindInFolder(dir) => this.find_in_folder(dir, window, cx),
                // Two files picked in the tree: the first opened, compared with the second.
                FileTreeEvent::Compare(first, second) => {
                    this.open_file(first.clone(), window, cx);
                    if let Some(editor) = this.active_editor().cloned() {
                        this.compare_with_file(&editor, second, cx);
                    }
                }
                FileTreeEvent::DiscardChanges(path, status) => this.discard_changes(path.clone(), *status, window, cx),
                FileTreeEvent::Notice(message) => this.show_notice(message.clone(), cx),
                FileTreeEvent::FoldersDropped { paths, into } => {
                    this.folders_dropped(paths.clone(), into.clone(), window, cx)
                }
                FileTreeEvent::RemoveRoot(root) => this.remove_root(root.clone(), window, cx),
                FileTreeEvent::Hide(path, folder) => {
                    // (Into the primary folder's settings, the ones in use; with several folders,
                    // the pattern counts in each, from its top.)
                    let root = this.roots.primary().to_path_buf();
                    let Some(base) = this.roots.root_of(path).map(Path::to_path_buf) else { return };
                    let Ok(inside) = path.strip_prefix(&base) else { return };
                    // From the project's top, as .gitignore writes it: `/build/` (a folder), its
                    // names as they are (`a[1].txt` not read as a pattern).
                    let names: Vec<String> =
                        inside.components().map(|c| gitignore_literal(&c.as_os_str().to_string_lossy())).collect();
                    let pattern = format!("/{}{}", names.join("/"), if *folder { "/" } else { "" });
                    match crate::settings::hide_in_project(&root, &pattern, cx) {
                        Ok(()) => this.show_notice(
                            crate::i18n::t_with(
                                "{pattern} hidden from the files, {0} and search (this project's settings)",
                                &[
                                    ("pattern", &pattern.to_string()),
                                    ("0", &(ui::keys(&TogglePalette, "⌘P", cx)).to_string()),
                                ],
                            ),
                            cx,
                        ),
                        Err(message) => this.show_notice(message, cx),
                    }
                }
            }),
            cx.observe_global::<crate::trust::Changed>(|this, cx| this.trust_changed(cx)),
            cx.observe_global_in::<Settings>(window, |this, window, cx| {
                this.apply_settings(cx);
                this.ask_where_suggestions_come_from(window, cx);
                this.check_for_updates_soon(cx);
            }),
            cx.observe(&lsp, |_, _, cx| cx.notify()),
            cx.subscribe(&lsp, |this, _, event, cx| match event {
                crate::lsp::store::LspEvent::Installed(result) => {
                    let message = match result {
                        Ok(name) => crate::i18n::t_with("{name} is installed", &[("name", name)]),
                        Err(reason) => reason.clone(),
                    };
                    this.show_notice(message, cx);
                }
                crate::lsp::store::LspEvent::ApplyEdit(edit) => this.apply_fix_edit(edit.clone(), cx),
                // Files with errors stand out in the files.
                crate::lsp::store::LspEvent::DiagnosticsChanged => {
                    let errors = this.lsp.read(cx).files_with_errors();
                    this.tree.update(cx, |tree, cx| tree.set_errors(errors, cx));
                }
            }),
            cx.subscribe_in(&project_search, window, |this, _, event, window, cx| match event {
                ProjectSearchEvent::Open { path, line, columns, end, query, keep_focus } => {
                    let (line, columns, end, query) = (*line, columns.clone(), *end, query.clone());
                    // It becomes the latest search: ⌘G and ⌘F in any file go on with it.
                    crate::find_bar::remember_search(&query.text, cx);
                    if this.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf)).as_ref()
                        == Some(path)
                    {
                        let here = this.here(cx);
                        this.remember_place(here);
                    }
                    this.open_file(path.clone(), window, cx);
                    if let Some(editor) = this.active_editor() {
                        editor.update(cx, |editor, cx| match end {
                            // Across lines: all of it selected.
                            Some(end) => editor.reveal_range((line, columns.start), end, query, cx),
                            None => editor.reveal_match(line, columns, query, cx),
                        });
                    }
                    if *keep_focus {
                        let search = this.project_search.focus_handle(cx);
                        window.focus(&search);
                    }
                }
                ProjectSearchEvent::Replace { query, replacement, targets } => {
                    let (query, replacement, targets) = (query.clone(), replacement.clone(), targets.clone());
                    this.replace_in_files(&query, &replacement, &targets, cx);
                }
            }),
        ];
        let this = cx.entity().downgrade();
        // Coming back to the window: files may have been committed or the branch switched meanwhile.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_git(cx);
                // (Drawn again: a desktop that shows a window late may have missed its frame.)
                window.refresh();
            } else {
                // ⌃ let go elsewhere (another Space, Mission Control): the tab reached is shown.
                this.settle_switch_to(window, cx);
            }
        })
        .detach();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| this.confirm_unsaved(CloseAction::CloseWindow, window, cx)).unwrap_or(true)
        });
        let debugger = cx.new(|_| crate::debugger::Debugger::default());
        let debugger_events =
            cx.subscribe_in(&debugger, window, |this, _, event, window, cx| this.debugger_event(event, window, cx));
        let debugger_changes = cx.observe(&debugger, |this, _, cx| {
            // New output: keep the end of it in sight.
            this.debug_output_scroll.scroll_to_bottom();
            cx.notify();
        });
        let mut workspace = Self {
            focus_handle: cx.focus_handle(),
            tree,
            git_root: roots.primary().to_path_buf(),
            roots,
            lsp,
            project_search,
            sidebar_search: Transition::new(false),
            tree_outline: None,
            sidebar_tests: false,
            sidebar_git: false,
            git_view,
            ai_drawer: cx.new(crate::ai::drawer::AiDrawer::new),
            git_page: None,
            github_page: None,
            joining: None,
            to_settle: Vec::new(),
            python_env: None,
            python_env_here: None,
            tests: None,
            testable,
            tests_task: None,
            test_status: std::collections::HashMap::new(),
            failed_run: None,
            results_waiting: Vec::new(),
            tests_running: None,
            tests_scroll: UniformListScrollHandle::new(),
            tests_cursor: 0,
            outline: None,
            outline_at: Instant::now(),
            outline_later: None,
            tabs: Vec::new(),
            shown: [None, None],
            split_ratio: 0.5,
            terminal_height: TERMINAL_HEIGHT,
            sidebar_base: SIDEBAR_WIDTH,
            terminal_maximized: false,
            used: Vec::new(),
            switching: None,
            stacked: false,
            active: None,
            sidebar: Transition::new(cx.global::<Settings>().sidebar_visible),
            chrome: Transition::new(true),
            last_mouse: None,
            palette: None,
            ai_dot_watch: None,
            live_preview: None,
            moving_window: false,
            settings_panel: None,
            welcome: None,
            ready_since: None,
            busy_since: None,
            branch: None,
            sync: None,
            branch_task: None,
            terminals: Vec::new(),
            active_terminal: 0,
            terminal_pair: None,
            terminal_open: Transition::new(false),
            recently_closed: Vec::new(),
            recent_files: Vec::new(),
            recent_commands: Vec::new(),
            _watcher: None,
            _watcher_made: None,
            watch_task: None,
            index_task: None,
            session_task: None,
            tab_scroll: [gpui::ScrollHandle::new(), gpui::ScrollHandle::new()],
            tab_motion: Default::default(),
            menu_focus: cx.focus_handle(),
            // (Stops themselves: Tab from the panel goes to its first row, not elsewhere's.)
            tests_focus: cx.focus_handle().tab_stop(true),
            debug_focus: cx.focus_handle().tab_stop(true),
            menu_keys_from: None,
            menu_selected: None,
            window_state: None,
            reindex_task: None,
            reindex_pending: HashSet::new(),
            twin_seen: Default::default(),
            auto_saves: Default::default(),
            backup_task: None,
            quitting: false,
            keeping_unsaved: false,
            waiting_for: None,
            stopping_commands: false,
            view_before_preview: None,
            ai_task: None,
            git_status: Vec::new(),
            git_status_task: None,
            git_status_at: Instant::now() - Duration::from_secs(10),
            git_listing: false,
            history: None,
            clipboard_list: None,
            pending_branches: Vec::new(),
            recent_runs: Vec::new(),
            pending_tasks: Vec::new(),
            pending_projects: Vec::new(),
            debugger: debugger.clone(),
            debug_panel_open: false,
            debug_output_scroll: gpui::ScrollHandle::new(),
            debug_show_output: false,
            debug_locals: Vec::new(),
            debug_before: std::collections::HashMap::new(),
            debug_top: std::collections::HashMap::new(),
            debug_frame: 0,
            debug_watch: cx.new(|cx| crate::text_input::TextInput::new("Watch an expression", cx).tab_stop()),
            debug_console: cx
                .new(|cx| crate::text_input::TextInput::new("An expression, or an lldb command", cx).tab_stop()),
            terminal_rename: None,
            file_naming: None,
            reported: Vec::new(),
            renames: Default::default(),
            renaming: false,
            reported_by: String::new(),
            debug_program: None,
            debugged_test: None,
            debug_builds: 0,
            #[cfg(test)]
            vs_code_settings_file: None,
            focus_mode: false,
            tab_menu: None,
            text_menu: None,
            back: Vec::new(),
            forward: Vec::new(),
            navigating: false,
            compare_from: None,
            last_edit: None,
            pending_commands: Vec::new(),
            ignore_rules,
            key_prompt: None,
            ssh_prompt: None,
            trash_prompt: None,
            ssh_questions: std::collections::VecDeque::new(),
            notice: None,
            past_notices: Vec::new(),
            notice_on_return: None,
            notice_task: None,
            notice_click: None,
            asked_suggestions: false,
            focus_before_palette: None,
            _subscriptions: subscriptions,
        };
        workspace.refresh_git(cx);
        workspace.watch(workspace.tree.read(cx).root().to_path_buf(), cx);
        workspace.build_index(cx);
        // Save the session when quitting, when the window moves or resizes, and when Null
        // goes to the background (so a crash loses little).
        cx.on_app_quit(|this, cx| {
            this.write_backups_now(cx);
            this.save_session(cx);
            async {}
        })
        .detach();
        let git_events = cx.subscribe_in(&workspace.git_view, window, Self::git_view_event);
        workspace._subscriptions.push(cx.subscribe_in(&workspace.ai_drawer, window, Self::drawer_event));
        workspace._subscriptions.push(git_events);
        workspace._subscriptions.push(debugger_events);
        workspace._subscriptions.push(debugger_changes);
        // A key while a tab's or the text's menu is open: it closes, as menus do, and does
        // nothing else (Esc doesn't also take back a change being reviewed, a letter doesn't
        // type over the selection). Caught before the text or the terminal gets it.
        let this = cx.weak_entity();
        let own_window = window.window_handle();
        let menus_close = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != own_window {
                return;
            }
            let Some(this) = this.upgrade() else { return };
            // (The menu's own keys, while it has them: its arrows, Return, Space, Esc.)
            let stroke = &event.keystroke;
            let menu_key = !stroke.modifiers.modified()
                && matches!(stroke.key.as_str(), "up" | "down" | "enter" | "space" | "escape");
            if menu_key && this.read(cx).menu_focus.is_focused(window) {
                return;
            }
            this.update(cx, |this, cx| {
                if this.text_menu.take().is_some() | this.tab_menu.take().is_some() {
                    cx.stop_propagation();
                    cx.notify();
                }
            });
        });
        workspace._subscriptions.push(menus_close);
        workspace._subscriptions.push(cx.observe_window_bounds(window, |this, window, cx| {
            this.window_state = Some(window_state(window));
            this.schedule_session_save(cx);
        }));
        // The Mac going light or dark: the theme follows, when Settings say to.
        workspace
            ._subscriptions
            .push(cx.observe_window_appearance(window, |_, _, cx| crate::settings::appearance_changed(cx)));
        workspace._subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let root = this.tree.read(cx).root().to_path_buf();
                crate::settings::use_project(&root, cx);
                // What's typed in its terminal is for Linux's shell when its folder's in WSL.
                crate::shell::set_linux_project(crate::wsl::is_wsl(&root) || crate::remote::is_remote(&root));
            }
            if window.is_window_active()
                && let Some(message) = this.notice_on_return.take()
            {
                this.show_notice(message, cx);
            }
            if !window.is_window_active() {
                // Off to another app: files save now when they save by themselves.
                // As files save by themselves: the line being typed on keeps its spaces, and
                // one changed on disk waits for a save that asks.
                if cx.global::<Settings>().auto_save != AutoSave::Off {
                    let editors: Vec<Entity<Editor>> = this.tabs.iter().map(|t| t.editor.clone()).collect();
                    for editor in &editors {
                        Self::save_if_named(editor, cx);
                    }
                }
                this.save_session(cx);
            }
        }));
        workspace.python_env = crate::python_env::find(workspace.tree.read(cx).root());
        // Null crashed last time: said once, with where it's written down.
        if !cfg!(test)
            && let Some(said) = crate::crash::untold()
        {
            workspace.show_notice(said, cx);
        }
        // Drawn without the graphics card (Linux, its Vulkan driver not there): said once.
        if let Some(why) = crate::drawing::without_card() {
            workspace.show_notice(why, cx);
        }
        // settings.json couldn't be read at launch: said, not left to pass for the defaults.
        if let Some(why) = Settings::unreadable() {
            workspace.show_notice(
                format!("settings.json can't be read ({why}): the defaults are used until it's put right"),
                cx,
            );
        }
        // Already answering from a command line tool with suggestions on: asked once, here.
        cx.defer_in(window, |this, window, cx| this.ask_where_suggestions_come_from(window, cx));
        workspace.check_for_updates_soon(cx);
        workspace
    }

    /// The window's minimise, maximise and close, where Null draws them (not on the Mac).
    fn window_controls(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        if !crate::window_frame::draws_controls(window) {
            return None;
        }
        let this = cx.entity().downgrade();
        Some(crate::window_frame::controls(window, cx.global::<Theme>(), move |window, cx| {
            let close = this.update(cx, |this, cx| this.confirm_unsaved(CloseAction::CloseWindow, window, cx));
            if close.unwrap_or(true) {
                window.remove_window();
            }
        }))
    }

    /// The title bar as Linux's window frame, where Null draws it: dragged, it moves the
    /// window; double-clicked, maximises it; right-clicked, the system's window menu. (The
    /// Mac and Windows do all this themselves.)
    fn moves_window(&self, bar: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        if !cfg!(target_os = "linux") {
            return bar;
        }
        bar.on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, _| {
                // (A tab pressed: the tab's.)
                if window.default_prevented() || !crate::window_frame::draws_controls(window) {
                    return;
                }
                if event.click_count == 2 {
                    this.moving_window = false;
                    window.zoom_window();
                } else {
                    this.moving_window = true;
                }
            }),
        )
        .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, _| {
            if std::mem::take(&mut this.moving_window) && event.pressed_button == Some(MouseButton::Left) {
                window.start_window_move();
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.moving_window = false))
        .on_mouse_down(MouseButton::Right, |event: &MouseDownEvent, window, _| {
            if !window.default_prevented() && crate::window_frame::draws_controls(window) {
                window.show_window_menu(event.position);
            }
        })
    }

    /// What the language servers said about themselves, in a tab of its own (not a file):
    /// the one already open, brought up to date.
    fn show_server_log(&mut self, _: &ShowServerLog, window: &mut Window, cx: &mut Context<Self>) {
        const NAME: &str = "Language server log";
        let log = crate::lsp::log::text();
        let body = if log.is_empty() { "Nothing yet: no language server has started.".to_string() } else { log };
        let text = format!("{body}\n");
        let open = self.tabs.iter().position(|t| t.editor.read(cx).untitled_name.as_deref() == Some(NAME));
        let editor = match open {
            Some(ix) => {
                let editor = self.tabs[ix].editor.clone();
                editor.update(cx, |e, cx| {
                    e.restore_unsaved(&text, cx);
                    e.buffer.mark_saved();
                });
                self.activate(ix, window, cx);
                editor
            }
            None => {
                let editor = cx.new(|cx| {
                    let mut editor = Editor::new(crate::buffer::Buffer::from_text(&text), None, cx);
                    editor.untitled_name = Some(NAME.into());
                    editor
                });
                self.add_tab(editor.clone(), window, cx);
                editor
            }
        };
        // At its end: the latest.
        editor.update(cx, |e, cx| {
            let last = e.buffer.len_lines().saturating_sub(1);
            e.set_caret_point((last, 0), cx);
        });
    }

    /// What's running in the terminals, as said before quitting: "cargo is still running".
    pub fn commands_running(&self, cx: &App) -> Option<String> {
        let running: Vec<String> = self.terminals.iter().filter_map(|(t, _)| t.read(cx).running.clone()).collect();
        still_running(&running)
    }

    /// The notices shown lately, newest first, with when: one picked is copied.
    fn recent_notices(&mut self, _: &RecentNotices, window: &mut Window, cx: &mut Context<Self>) {
        if self.past_notices.is_empty() {
            self.show_notice("Nothing to say yet.".into(), cx);
            self.past_notices.clear();
            return;
        }
        let seconds =
            |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let now = seconds(std::time::SystemTime::now());
        let locations = self
            .past_notices
            .iter()
            .rev()
            .map(|(said, at)| crate::palette::Location {
                path: PathBuf::new(),
                position: Default::default(),
                text: format!("{said}\t{}", crate::git::ago(seconds(*at), now)),
                kind: crate::palette::LocationKind::Notice,
            })
            .collect();
        self.open_locations("Recent notices".into(), locations, window, cx);
    }

    /// Null's name and version, where it comes from.
    fn about(&mut self, _: &AboutNull, window: &mut Window, cx: &mut Context<Self>) {
        let detail = format!("{}\n{}", env!("CARGO_PKG_DESCRIPTION"), env!("CARGO_PKG_REPOSITORY"));
        let answer = crate::modal::ask(
            window,
            PromptLevel::Info,
            &crate::i18n::t_with("Null {0}", &[("0", env!("CARGO_PKG_VERSION"))]),
            Some(&detail),
            &["OK"],
            cx,
        );
        cx.spawn(async move |_, _| {
            answer.await.ok();
        })
        .detach();
    }

    /// Quits, after asking about unsaved changes (finishing the close quits).
    pub fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_unsaved(CloseAction::Quit, window, cx);
    }

    /// Your settings from VS Code (the one used last, of VS Code, Insiders, VSCodium and
    /// Cursor): what Null has too, said first, brought over when you say so.
    fn import_vs_code_settings(&mut self, _: &ImportVsCodeSettings, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(test)]
        let found = self.vs_code_settings_file.clone();
        #[cfg(not(test))]
        let found = crate::vscode_import::latest();
        let Some((editor, path)) = found else {
            return self.show_notice(
                if cfg!(target_os = "macos") {
                    "No VS Code settings found on this Mac."
                } else {
                    "No VS Code settings found on this computer."
                }
                .into(),
                cx,
            );
        };
        let Ok(written) = crate::settings::read_project(&path) else {
            return self.show_notice(format!("{editor}'s settings couldn't be read."), cx);
        };
        let here = crate::vscode_import::Here::of(cx);
        // Yours (a project's over them stays the project's).
        let Some(own) = settings::own() else {
            return self.show_notice("Your settings.json can't be read: put it right first.".into(), cx);
        };
        let (_, changed) = crate::vscode_import::changes(&own, &written, &here);
        if changed.is_empty() {
            return self.show_notice(
                crate::i18n::t_with("Null already has your {editor} settings.", &[("editor", editor)]),
                cx,
            );
        }
        let count = if changed.len() == 1 {
            "1 setting".to_string()
        } else {
            crate::i18n::t_with("{0} settings", &[("0", &(changed.len()).to_string())])
        };
        let answer = crate::modal::ask(
            window,
            PromptLevel::Info,
            &crate::i18n::t_with(
                "Bring over {count} from {editor}?",
                &[("count", &count.to_string()), ("editor", editor)],
            ),
            Some(&changed.join("\n")),
            &["Bring Over", "Cancel"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            this.update(cx, |this, cx| {
                let saved = settings::update_own(cx, |s| *s = crate::vscode_import::changes(s, &written, &here).0);
                let said = if saved {
                    crate::i18n::t_with(
                        "{count} brought over from {editor}",
                        &[("count", &count.to_string()), ("editor", editor)],
                    )
                } else {
                    "Your settings.json can't be read: nothing brought over".to_string()
                };
                this.show_notice(said, cx);
            })
            .ok();
        })
        .detach();
    }

    /// The Outline view: the open file's functions and types (its headings, in Markdown),
    /// the one the caret is in marked; a click goes there.
    /// Shows the theme of your own called `name`, saying what in it couldn't be read.
    fn use_own_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        match crate::theme::own::load(name) {
            Err(why) => self.show_notice(
                crate::i18n::t_with("Couldn't use {name}: {why}", &[("name", name), ("why", &why.to_string())]),
                cx,
            ),
            Ok((_, problems)) => {
                let name = name.to_string();
                // Already in use: its file read again (changed elsewhere, maybe).
                if cx.global::<Settings>().own_theme.as_deref() == Some(name.as_str()) {
                    settings::reapply_theme(cx);
                }
                settings::update(cx, |s| s.own_theme = Some(name.clone()));
                if !problems.is_empty() {
                    self.show_notice(format!("{name}: {}", problems.join("; ")), cx);
                }
            }
        }
    }

    /// A theme file of yours was saved: in use, its colours show now.
    fn theme_saved(&mut self, name: &str, cx: &mut Context<Self>) {
        if cx.global::<Settings>().own_theme.as_deref() != Some(name) {
            return;
        }
        match crate::theme::own::load(name) {
            Err(why) => self
                .show_notice(crate::i18n::t_with("The theme can't be read: {why}", &[("why", &why.to_string())]), cx),
            Ok((_, problems)) => {
                settings::reapply_theme(cx);
                if !problems.is_empty() {
                    self.show_notice(problems.join("; "), cx);
                }
            }
        }
    }

    /// A new theme of your own: the one shown now, every colour written out to change,
    /// opened, and in use (saving it shows the change).
    fn new_own_theme(&mut self, _: &NewOwnTheme, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = crate::theme::own::folder() else { return };
        if let Err(e) = std::fs::create_dir_all(&folder) {
            return self.show_notice(
                crate::i18n::t_with("Couldn't make the themes folder: {e}", &[("e", &e.to_string())]),
                cx,
            );
        }
        let name = (1..)
            .map(|n| {
                if n == 1 {
                    "My Theme".to_string()
                } else {
                    crate::i18n::t_with("My Theme {n}", &[("n", &n.to_string())])
                }
            })
            .find(|n| !folder.join(format!("{n}.json")).exists())
            .unwrap_or_default();
        let path = folder.join(format!("{name}.json"));
        // The colours on screen (one of yours, maybe), made from Null's theme under them.
        let base = cx.global::<Settings>().shown_theme(cx);
        let starter = crate::theme::own::starter(base, cx.global::<Theme>());
        if let Err(e) = std::fs::write(&path, starter) {
            return self
                .show_notice(crate::i18n::t_with("Couldn't write the theme: {e}", &[("e", &e.to_string())]), cx);
        }
        settings::update(cx, |s| s.own_theme = Some(name.clone()));
        self.open_file(path, window, cx);
        let message = if cx.global::<Settings>().shown_own_theme(cx).is_none() {
            // Following the Mac, light now: yours is the dark one.
            format!(
                "{name}: used when {} is in dark mode.",
                if cfg!(target_os = "macos") { "the Mac" } else { "the system" }
            )
        } else {
            format!("{name}: change a colour and save to see it.")
        };
        self.show_notice(message, cx);
    }

    /// When the focused field is about to disappear (the search box when switching
    /// to files, or the sidebar being hidden), focus the text instead. Otherwise
    /// focus would sit on something no longer on screen and shortcuts would stop working.
    fn leave_hidden_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let search_hidden = !self.sidebar_search.on || !cx.global::<Settings>().sidebar_visible;
        if search_hidden && self.project_search.focus_handle(cx).contains_focused(window, cx) {
            self.focus_main(window, cx);
        }
        // The commit message (or another git field), out of sight: the same.
        let git_hidden = !self.sidebar_git || self.sidebar_search.on || !cx.global::<Settings>().sidebar_visible;
        if git_hidden && self.git_view.focus_handle(cx).contains_focused(window, cx) {
            self.focus_main(window, cx);
        }
    }

    /// The commit (or pull request) looked at in the code's place, gone.
    fn drop_pages(&mut self, cx: &mut Context<Self>) {
        if self.git_page.take().is_some() || self.github_page.take().is_some() {
            self.git_view.update(cx, |view, cx| {
                view.shown = None;
                cx.notify();
            });
            cx.notify();
        }
    }

    /// Focuses what's in the code's place: a commit (or pull request) looked at, the open
    /// file, or the window itself when nothing is open.
    fn focus_main(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((page, _)) = &self.git_page {
            return window.focus(&page.focus_handle(cx));
        }
        if let Some((page, _)) = &self.github_page {
            return window.focus(&page.focus_handle(cx));
        }
        match self.active_editor() {
            Some(editor) => window.focus(&editor.focus_handle(cx)),
            None => window.focus(&self.focus_handle),
        }
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.sidebar_visible = !s.sidebar_visible);
        self.leave_hidden_focus(window, cx);
    }

    fn toggle_fade_while_typing(&mut self, _: &ToggleFadeWhileTyping, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.fade_bars_while_typing = !s.fade_bars_while_typing);
    }

    fn toggle_smooth_motion(&mut self, _: &ToggleSmoothMotion, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.smooth_motion = !s.smooth_motion);
    }

    /// ⌃⌥Z (⌥Z off a Mac): wrapping on or off for the kind of file at hand, prose or code.
    fn toggle_word_wrap(&mut self, _: &ToggleWordWrap, _: &mut Window, cx: &mut Context<Self>) {
        if self.active_editor().is_some_and(|e| e.read(cx).is_prose()) {
            return settings::update(cx, |s| s.wrap_prose = !s.wrap_prose);
        }
        let language = self.active_language(cx);
        settings::update(cx, |s| s.flip(settings::PerLanguage::WordWrap, language));
    }

    /// The language of the file being worked on ("Plain Text" with none).
    fn active_language(&self, cx: &App) -> &'static str {
        self.active_editor().map_or("Plain Text", |e| e.read(cx).language_name())
    }

    /// The window's folders not trusted to run their code (see `trust`), and the open file's
    /// when it's in none of them.
    fn untrusted_folders(&self, cx: &App) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = self.roots.all().to_vec();
        if let Some(path) = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf))
            && !folders.iter().any(|root| path.starts_with(root))
            && let Some(folder) = path.parent()
        {
            folders.push(folder.to_path_buf());
        }
        folders.retain(|folder| !crate::trust::is_trusted(folder));
        folders
    }

    /// Trusts the window's folders to run their own code: language servers start, a new
    /// terminal activates the folder's environment, all of its `.null/settings.json` counts.
    fn trust_folder(&mut self, _: &TrustFolder, _: &mut Window, cx: &mut Context<Self>) {
        let folders = self.untrusted_folders(cx);
        for folder in &folders {
            crate::trust::trust(folder);
        }
        crate::trust::changed(cx);
        if let [folder] = folders.as_slice() {
            let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.show_notice(
                crate::i18n::t_with("Trusted {name}: its language servers start now", &[("name", &name.to_string())]),
                cx,
            );
        }
    }

    /// Back to Safe mode for the window's folders.
    fn stop_trusting_folder(&mut self, _: &StopTrustingFolder, _: &mut Window, cx: &mut Context<Self>) {
        for root in self.roots.all().to_vec() {
            crate::trust::distrust(&root);
        }
        crate::trust::changed(cx);
        self.show_notice("Safe mode: this folder's code doesn't run until you trust it again".into(), cx);
    }

    /// The folders trusted changed (here, in another window or in Settings).
    fn trust_changed(&mut self, cx: &mut Context<Self>) {
        crate::settings::use_project(self.root(cx), cx);
        self.lsp.update(cx, |lsp, cx| lsp.trust_changed(cx));
        cx.notify();
    }

    /// When asked to be told of new versions: what the last check found, and a new check
    /// a few seconds after launch if the last is a day old (once a run, whatever the windows).
    fn check_for_updates_soon(&mut self, cx: &mut Context<Self>) {
        // Just updated: said once, and a click shows what changed.
        if crate::whats_new::to_tell().is_some() {
            let message = crate::i18n::t_with(
                "Null {0} is installed: click to see what's new.",
                &[("0", (crate::updates::current()))],
            );
            self.show_notice_to_click(message, Box::new(WhatsNew), cx);
        }
        // (An update that couldn't be put in place at the last quit: said, and Update again.)
        if let Some(version) = crate::updates::not_installed() {
            self.show_notice(
                crate::i18n::t_with(
                    "Null {version} couldn't be installed: Update in the status bar tries again.",
                    &[("version", &version.to_string())],
                ),
                cx,
            );
        }
        if !cx.global::<Settings>().check_for_updates || !crate::updates::first_this_run() {
            return;
        }
        crate::updates::remember();
        cx.notify();
        if !crate::updates::due() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            let found = cx.background_executor().spawn(async { crate::updates::check() }).await;
            if let Ok(Some(_)) = found {
                this.update(cx, |_, cx| cx.notify()).ok();
            }
        })
        .detach();
    }

    /// What's New: the changes since the version before (this one's, if it's not known),
    /// read in the preview of a Markdown file of Null's own, which can't be changed.
    fn copy_problem_report(&mut self, _: &CopyProblemReport, _: &mut Window, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(crate::report::text()));
        self.show_notice(
            "Problem report copied: paste it into an issue (github.com/ShortPlanet3058/null-ide/issues), with what went wrong."
                .into(),
            cx,
        );
    }

    fn whats_new(&mut self, _: &WhatsNew, window: &mut Window, cx: &mut Context<Self>) {
        let since = crate::whats_new::since().flatten();
        let Some(path) = crate::tools::data_dir().map(|d| d.join("What's New.md")) else { return };
        let written = path
            .parent()
            .map(std::fs::create_dir_all)
            .transpose()
            .and_then(|_| std::fs::write(&path, crate::whats_new::text(since.as_deref())));
        if let Err(error) = written {
            return self.show_notice(
                crate::i18n::t_with("What's New couldn't be shown: {error}", &[("error", &error.to_string())]),
                cx,
            );
        }
        self.open_file(path.clone(), window, cx);
        if let Some(editor) = self.active_editor().filter(|e| e.read(cx).path() == Some(path.as_path())) {
            editor.update(cx, |editor, cx| {
                editor.read_only = true;
                if !editor.reading {
                    editor.toggle_markdown_preview(&crate::editor::ToggleMarkdownPreview, window, cx);
                }
            });
        }
    }

    /// Check for Updates: asked now, and said.
    fn check_for_updates(&mut self, _: &CheckForUpdates, _: &mut Window, cx: &mut Context<Self>) {
        self.show_notice("Checking for a new version…".into(), cx);
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async { crate::updates::check() }).await;
            this.update(cx, |this, cx| {
                let message = match found {
                    Ok(Some(version)) if crate::updates::how().is_some() => crate::i18n::t_with(
                        "Null {version} is out: Update in the status bar installs it.",
                        &[("version", &version.to_string())],
                    ),
                    Ok(Some(version)) => crate::i18n::t_with(
                        "Null {version} is out: get it at null-ide.com.",
                        &[("version", &version.to_string())],
                    ),
                    Ok(None) => {
                        crate::i18n::t_with("Null {0} is the latest version.", &[("0", (crate::updates::current()))])
                    }
                    Err(error) => error,
                };
                this.show_notice(message, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Update Null: the newer version downloaded and checked (its progress in the status
    /// bar), then Null restarts with it. Where Null can't replace itself, null-ide.com.
    fn update_null(&mut self, _: &UpdateNull, window: &mut Window, cx: &mut Context<Self>) {
        use crate::updates::State;
        match crate::updates::state() {
            State::Ready(_) => {
                crate::updates::restart_after();
                self.quit(&Quit, window, cx);
            }
            State::Getting(..) => {}
            State::Out(_) if crate::updates::how().is_none() => cx.open_url(crate::updates::DOWNLOAD),
            State::Out(_) => self.get_update(cx),
            State::Nothing => self.check_for_updates(&CheckForUpdates, window, cx),
        }
    }

    fn get_update(&mut self, cx: &mut Context<Self>) {
        let (sender, mut receiver) = futures::channel::mpsc::unbounded::<u8>();
        // (Every window's status bar shows how far it is.)
        cx.spawn(async move |_, cx| {
            while futures::StreamExt::next(&mut receiver).await.is_some() {
                cx.update(|cx| cx.refresh_windows()).ok();
            }
        })
        .detach();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_executor()
                .spawn(async move { crate::updates::get(move |percent| drop(sender.unbounded_send(percent))) })
                .await;
            this.update(cx, |this, cx| {
                let message = match got {
                    Ok(version) => crate::i18n::t_with(
                        "Null {version} is ready: Restart to Update, or it's installed when Null quits.",
                        &[("version", &version.to_string())],
                    ),
                    Err(error) => error,
                };
                this.show_notice(message, cx);
                cx.refresh_windows();
            })
            .ok();
        })
        .detach();
    }

    /// Whether to move what's picked in the files to the Trash, asked in the window.
    fn ask_to_trash(&mut self, question: String, detail: String, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.new(|cx| crate::trash_prompt::TrashPrompt::new(question, detail, cx));
        let subscription = cx.subscribe_in(&prompt, window, |this, _, event, window, cx| {
            let crate::trash_prompt::TrashPromptEvent::Answered { trash, dont_ask } = *event;
            this.answer_trash(trash, dont_ask, window, cx);
        });
        window.focus(&prompt.focus_handle(cx));
        self.trash_prompt = Some((prompt, subscription));
        cx.notify();
    }

    fn answer_trash(&mut self, trash: bool, dont_ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.trash_prompt = None;
        if dont_ask {
            crate::settings::update(cx, |s| s.confirm_trash = false);
            self.show_notice("Not asked again: Settings → Window brings the question back.".into(), cx);
        }
        self.tree.update(cx, |tree, cx| tree.trash_asked(trash, window, cx));
        cx.notify();
    }

    /// What ssh asks, asked in this window: now, or after the question already shown (the
    /// same question again waits for the same answer).
    pub fn ask_for_ssh(&mut self, ask: crate::askpass::Ask, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((prompt, _, waiting)) = &mut self.ssh_prompt {
            if prompt.read(cx).asks(&ask.prompt) {
                waiting.push(ask.answer);
            } else {
                self.ssh_questions.push_back(ask);
            }
            return;
        }
        if self.focus_before_palette.is_none() {
            self.focus_before_palette = window.focused(cx);
        }
        let prompt = cx.new(|cx| crate::ssh_prompt::SshPrompt::new(ask.prompt, cx));
        let subscription = cx.subscribe_in(&prompt, window, |this, _, event, window, cx| {
            let crate::ssh_prompt::SshPromptEvent::Answered(answer) = event;
            this.answer_ssh(answer.clone(), window, cx);
        });
        window.focus(&prompt.focus_handle(cx));
        window.activate_window();
        self.ssh_prompt = Some((prompt, subscription, vec![ask.answer]));
        cx.notify();
    }

    /// ssh's question answered (or not): told to all who asked it, and the next one asked.
    fn answer_ssh(&mut self, answer: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, _, waiting)) = self.ssh_prompt.take() {
            for sender in waiting {
                let _ = sender.send(answer.clone());
            }
        }
        match self.ssh_questions.pop_front() {
            Some(next) => self.ask_for_ssh(next, window, cx),
            None => {
                if let Some(focus) = self.focus_before_palette.take() {
                    window.focus(&focus);
                }
                cx.notify();
            }
        }
    }

    fn ask_for_key(&mut self, provider: ProviderId, window: &mut Window, cx: &mut Context<Self>) {
        if !provider.uses_api_key() {
            let message = match provider {
                ProviderId::Off => "Choose a provider first with “AI: Use …”.".to_string(),
                _ => crate::i18n::t_with("{0} doesn't use an API key.", &[("0", (provider.label()))]),
            };
            return self.show_notice(message, cx);
        }
        self.focus_before_palette = window.focused(cx);
        let prompt = cx.new(|cx| KeyPrompt::new(provider, cx));
        let subscription = cx.subscribe_in(&prompt, window, |this, _, event, window, cx| {
            if let KeyPromptEvent::Finished(message) = event {
                this.show_notice(message.clone(), cx);
            }
            this.key_prompt = None;
            this.close_palette(window, cx);
        });
        window.focus(&prompt.focus_handle(cx));
        self.key_prompt = Some((prompt, subscription));
        cx.notify();
    }

    /// A notice a click on acts on (`action`): shown longer, to have the time to.
    fn show_notice_to_click(&mut self, message: String, action: Box<dyn gpui::Action>, cx: &mut Context<Self>) {
        self.show_notice_for(message, Duration::from_secs(12), cx);
        self.notice_click = Some(action);
    }

    fn show_notice(&mut self, message: String, cx: &mut Context<Self>) {
        // (A longer one, as why a server can't be reached and what to do, stays to be read.)
        let shown_for = Duration::from_secs((4 + message.chars().count() as u64 / 25).min(10));
        self.show_notice_for(message, shown_for, cx);
    }

    fn show_notice_for(&mut self, message: String, shown_for: Duration, cx: &mut Context<Self>) {
        let message = crate::i18n::t(message).to_string();
        if self.past_notices.len() == 30 {
            self.past_notices.remove(0);
        }
        self.past_notices.push((message.clone(), std::time::SystemTime::now()));
        self.notice = Some((message, Instant::now()));
        self.notice_click = None;
        self.notice_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(shown_for).await;
            this.update(cx, |this, cx| {
                this.notice = None;
                this.notice_click = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// ⌥⌘O: projects opened lately (not this one), to switch to.
    fn open_recent(&mut self, _: &OpenRecent, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.roots.primary().to_path_buf();
        let projects: Vec<PathBuf> = crate::session::recent_projects().into_iter().filter(|p| *p != root).collect();
        if projects.is_empty() {
            return self.show_notice("No other projects opened lately.".into(), cx);
        }
        self.pending_projects = projects;
        self.open_palette_with(PaletteKind::Projects, None, Vec::new(), window, cx);
    }

    fn toggle_autocomplete(&mut self, _: &ToggleAutocomplete, _: &mut Window, cx: &mut Context<Self>) {
        let language = self.active_language(cx);
        settings::update(cx, |s| s.flip(settings::PerLanguage::Autocomplete, language));
    }

    /// ⌥⌘+ / ⌥⌘−: the interface a step bigger or smaller (the text being written keeps its
    /// size: ⌘+ / ⌘− for that); ⌥⌘0 back to 100%.
    fn zoom_by(&mut self, steps: f32, cx: &mut Context<Self>) {
        use settings::{MAX_ZOOM, MIN_ZOOM, ZOOM_STEP};
        let now = ui::zoom(cx);
        let next = if steps == 0. { 1. } else { ((now + steps * ZOOM_STEP) * 10.).round() / 10. };
        let next = next.clamp(MIN_ZOOM, MAX_ZOOM);
        settings::update(cx, |s| s.ui_zoom = next);
        self.show_notice(format!("Interface at {:.0}%", next * 100.), cx);
    }

    fn increase_font_size(&mut self, _: &IncreaseFontSize, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.font_size += 1.);
    }

    fn decrease_font_size(&mut self, _: &DecreaseFontSize, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.font_size -= 1.);
    }

    fn reset_font_size(&mut self, _: &ResetFontSize, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.font_size = DEFAULT_FONT_SIZE);
    }

    /// ⌘, opens the Settings window, or closes it.
    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_at(None, window, cx);
    }

    /// Opens Settings, at `section` if given. With Settings already open: goes to `section`,
    /// or with none, closes it.
    fn open_settings_at(&mut self, section: Option<Section>, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome.is_some() {
            return;
        }
        if let Some((panel, _)) = &self.settings_panel {
            let Some(section) = section else { return self.close_palette(window, cx) };
            return panel.update(cx, |panel, cx| {
                panel.show_section(section);
                cx.notify();
            });
        }
        if self.palette.is_some() {
            self.palette = None;
        } else {
            self.focus_before_palette = window.focused(cx);
        }
        let shortcuts = self
            .commands(window, cx)
            .into_iter()
            .map(|c| Shortcut { category: c.category, label: c.label, action: c.action })
            .collect();
        let lsp = self.lsp.clone();
        let panel = cx.new(|cx| {
            let mut panel = SettingsPanel::new(shortcuts, lsp, cx);
            if let Some(section) = section {
                panel.show_section(section);
            }
            panel
        });
        let subscription = cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
            SettingsPanelEvent::Closed => this.close_palette(window, cx),
            SettingsPanelEvent::Run(action) => {
                let action = action.boxed_clone();
                this.close_palette(window, cx);
                window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
            }
        });
        window.focus(&panel.focus_handle(cx));
        self.settings_panel = Some((panel, subscription));
        cx.notify();
    }

    /// ⌥⌘↵: only the code, or everything back.
    fn toggle_focus_mode(&mut self, _: &ToggleFocusMode, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_mode = !self.focus_mode;
        if self.focus_mode {
            let keys = crate::palette::shortcut(&ToggleFocusMode, cx).unwrap_or_default();
            self.show_notice(
                crate::i18n::t_with("Focus mode · {keys} to come back", &[("keys", &keys.to_string())]),
                cx,
            );
        }
        self.focus_main(window, cx);
        cx.notify();
    }

    /// The first-launch screen: look, shortcuts and AI.
    pub fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let welcome = cx.new(Welcome::new);
        let subscription = cx.subscribe_in(&welcome, window, |this, _, WelcomeEvent::Finished, window, cx| {
            this.welcome = None;
            this.focus_main(window, cx);
            this.ask_where_suggestions_come_from(window, cx);
            cx.notify();
        });
        window.focus(&welcome.focus_handle(cx));
        self.welcome = Some((welcome, subscription));
        cx.notify();
    }

    fn open_settings_file(&mut self, _: &OpenSettingsFile, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = Settings::ensure_file(cx) {
            self.open_file(path, window, cx);
        }
    }

    /// The editor in front (for `qa`'s steps).
    #[cfg(debug_assertions)]
    pub(crate) fn qa_editor(&self) -> Option<Entity<Editor>> {
        self.active_editor().cloned()
    }

    /// Runs `command` in the terminal (for `qa`'s steps).
    #[cfg(debug_assertions)]
    pub(crate) fn qa_run(&mut self, command: String, window: &mut Window, cx: &mut Context<Self>) {
        self.run_in_terminal(command, None, window, cx);
    }

    /// A Vim command typed after `:` (see `PaletteKind::Ex`).
    fn run_ex(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let command = text.trim().trim_start_matches(':').trim();
        let Some(editor) = self.active_editor().cloned() else { return };
        window.focus(&editor.focus_handle(cx));
        if command.is_empty() {
            return;
        }
        if let Ok(line) = command.parse::<usize>() {
            return editor.update(cx, |e, cx| e.vim_go_to_line(line, cx));
        }
        match command {
            "w" | "write" => editor.update(cx, |e, cx| e.save_from_keyboard(cx)),
            "wa" | "wall" => self.save_all(&SaveAll, window, cx),
            "q" | "quit" | "close" => self.close_tab(&CloseTab, window, cx),
            // Without saving: the changes go (from disk again), then the tab.
            "q!" | "quit!" => {
                if editor.read(cx).path().is_some() {
                    editor.update(cx, |e, cx| e.revert_to_disk(cx));
                }
                self.close_tab(&CloseTab, window, cx);
            }
            // Formatted first when that's on: the tab closes once it's saved (`SavedToClose`).
            // :x writes only what changed (a file as it was saved isn't formatted again).
            "x" | "xit" if !editor.read(cx).buffer.is_dirty() => {
                self.confirm_unsaved(CloseAction::CloseTabs(vec![editor]), window, cx);
            }
            "wq" | "x" | "xit" => editor.update(cx, |e, cx| e.save_and_close(cx)),
            "qa" | "qa!" | "qall" => self.close_all_tabs(&CloseAllTabs, window, cx),
            "wqa" | "xa" | "wqall" | "xall" => {
                self.save_all(&SaveAll, window, cx);
                self.close_all_tabs(&CloseAllTabs, window, cx);
            }
            "noh" | "nohlsearch" => editor.update(cx, |e, cx| e.close_find(window, cx)),
            _ if command.starts_with('s') || command.starts_with("%s") => {
                match editor.update(cx, |e, cx| e.vim_substitute(command, cx)) {
                    Ok(1) => self.show_notice("1 replaced".into(), cx),
                    Ok(n) => self.show_notice(crate::i18n::t_with("{n} replaced", &[("n", &n.to_string())]), cx),
                    Err(why) => self.show_notice(why, cx),
                }
            }
            _ => self.show_notice(crate::i18n::t_with("Not a command here: {command}", &[("command", command)]), cx),
        }
    }

    /// The project's own settings (`.null/settings.json`), made if there are none yet: any
    /// setting there is used over yours in this project.
    fn open_project_settings(&mut self, _: &OpenProjectSettings, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.roots.primary().to_path_buf();
        let path = crate::settings::project_file(&root);
        if !path.exists() {
            let made = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
                crate::fs_ops::write_file(
                    &path,
                    b"{\n  // Settings for this project only, over yours: \"indent_size\": 2, \"format_on_save\": true\n  // (Its .vscode/settings.json, if it has one, is read too: these win over it.)\n}\n",
                )
            });
            if let Err(err) = made {
                return self.show_notice(
                    crate::i18n::t_with("Couldn't make .null/settings.json: {err}", &[("err", &err.to_string())]),
                    cx,
                );
            }
        }
        self.open_file(path, window, cx);
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let moved = self.last_mouse.is_none_or(|last| {
            let d = event.position - last;
            f32::from(d.x).abs() + f32::from(d.y).abs() > WAKE_DISTANCE
        });
        if moved {
            self.last_mouse = Some(event.position);
            if !self.chrome.on {
                self.chrome.set(true, FADE_IN, FADE_OUT);
                cx.notify();
            }
        }
    }

    /// What the status bar says about code intelligence for the open file.
    /// Installs the language server for the open file, or says what's needed first.
    fn install_language_server(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf)) else { return };
        let Some(server) = crate::lsp::servers::for_path(&path) else { return };
        if let Err(reason) = crate::lsp::servers::can_install_for(server, self.root(cx)) {
            return self.show_notice(reason, cx);
        }
        self.lsp.update(cx, |lsp, cx| lsp.install(&path, cx));
    }

    fn language_status(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const TIP_FOR: Duration = Duration::from_secs(8);
        const BUSY_AFTER: Duration = Duration::from_millis(1200);
        // (No server here: whatever was busy before isn't timed on.)
        let Some(readiness) = self.active_editor().and_then(|e| e.read(cx).readiness(cx)) else {
            self.busy_since = None;
            return None;
        };
        let busy = matches!(readiness, Readiness::Starting | Readiness::Ready { checking: true });
        let busy_long = match (busy, self.busy_since) {
            (false, _) => {
                self.busy_since = None;
                false
            }
            (true, Some(since)) => since.elapsed() >= BUSY_AFTER,
            (true, None) => {
                self.busy_since = Some(Instant::now());
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(BUSY_AFTER).await;
                    this.update(cx, |_, cx| cx.notify()).ok();
                })
                .detach();
                false
            }
        };
        let theme = cx.global::<Theme>();
        let dot = |color| div().size(px(6.)).rounded_full().bg(color);
        let item = |color, text: String| {
            div().flex().items_center().gap(px(6.)).whitespace_nowrap().child(dot(color)).child(text).into_any_element()
        };
        match readiness {
            // (Work in progress: a quiet dot, the accent kept for the cursor and main actions.)
            Readiness::Starting => busy_long.then(|| item(theme.muted, "Starting…".into())),
            Readiness::Indexing { percent } => {
                let percent = percent.map(|p| format!(" {p}%")).unwrap_or_default();
                Some(item(theme.muted, crate::i18n::t_with("Indexing{percent}", &[("percent", &percent.to_string())])))
            }
            // One quiet line: what's missing, and a word to fix it.
            Readiness::Missing { server } | Readiness::InstallFailed { server } => {
                let failed = matches!(readiness, Readiness::InstallFailed { .. });
                let text = if failed {
                    crate::i18n::t_with("Couldn't install {0}", &[("0", server.name)])
                } else {
                    crate::i18n::t_with("No {0} language server", &[("0", server.label)])
                };
                Some(
                    div()
                        .id("install-server")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .child(div().text_color(theme.faint).child(text))
                        .child(div().text_color(theme.caret).child(crate::i18n::t(if failed {
                            "Retry"
                        } else {
                            "Install"
                        })))
                        .active(|s| s.opacity(0.7))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.install_language_server(cx)))
                        .into_any_element(),
                )
            }
            Readiness::Installing { server } => {
                Some(item(theme.muted, crate::i18n::t_with("Installing {0}…", &[("0", server.name)])))
            }
            // A folder not trusted yet: its code doesn't run until it is (see `trust`).
            Readiness::Untrusted => Some(
                div()
                    .id("trust-folder")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .child(div().text_color(theme.faint).child(crate::i18n::t("Safe mode")))
                    .child(div().text_color(theme.caret).child(crate::i18n::t("Trust Folder")))
                    .active(|s| s.opacity(0.7))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.trust_folder(&TrustFolder, window, cx)),
                    )
                    .into_any_element(),
            ),
            Readiness::Unavailable { program } => Some(
                div()
                    .text_color(theme.faint)
                    .child(crate::i18n::t_with("{program} didn't start", &[("program", program)]))
                    .into_any_element(),
            ),
            Readiness::Ready { checking } => {
                let since = *self.ready_since.get_or_insert_with(|| {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(TIP_FOR).await;
                        this.update(cx, |_, cx| cx.notify()).ok();
                    })
                    .detach();
                    Instant::now()
                });
                // (A tip for the first few launches only: then it's known.)
                if since.elapsed() < TIP_FOR && early_launch() {
                    let tip = if cfg!(target_os = "macos") {
                        "Hold ⌥ over code for info · ⌘-click to jump"
                    } else {
                        "Hold Alt over code for info · Ctrl+click to jump"
                    };
                    return Some(
                        div()
                            .text_color(theme.muted)
                            .whitespace_nowrap()
                            .child(spaced(&crate::i18n::t(tip)))
                            .into_any_element(),
                    );
                }
                (checking && busy_long)
                    .then(|| div().text_color(theme.muted).child(crate::i18n::t("Checking…")).into_any_element())
            }
        }
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>();
        // The keys as they're bound now: another preset's, or the person's own.
        let hint = |action: &dyn Action, label: &'static str| {
            let keys = crate::palette::shortcut(action, cx)?;
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().w(px(64.)).flex().justify_end().child(ui::key_cap(keys, theme)))
                    .child(div().text_color(theme.muted).child(crate::i18n::t(label))),
            )
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .text_size(px(ui::T_MD))
            // One column, so the keys and the words line up from row to row.
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children(if cfg!(target_os = "macos") {
                        hint(&Open, "Open a file or folder")
                    } else {
                        hint(&OpenFolder, "Open a folder")
                    })
                    .children(hint(&OpenRecent, "Open a recent project"))
                    .children(hint(&TogglePalette, "Find a file"))
                    .children(hint(&ShowCommands, "Quick settings and commands")),
            )
            .into_any_element()
    }
}

/// The action that switches to `theme` (menus and ⌘K).
pub fn spacing_action(spacing: crate::settings::LineSpacing) -> Box<dyn Action> {
    use crate::settings::LineSpacing;
    match spacing {
        LineSpacing::Compact => Box::new(CompactLineSpacing),
        LineSpacing::Normal => Box::new(NormalLineSpacing),
        LineSpacing::Relaxed => Box::new(RelaxedLineSpacing),
    }
}

/// Shows a theme of your own (`themes/<name>.json`).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = workspace, no_json)]
pub struct UseOwnTheme {
    pub name: String,
}

pub fn theme_action(theme: ThemeName) -> Box<dyn Action> {
    match theme {
        ThemeName::Null => Box::new(UseNullTheme),
        ThemeName::Ash => Box::new(UseAshTheme),
        ThemeName::Midnight => Box::new(UseMidnightTheme),
        ThemeName::Moss => Box::new(UseMossTheme),
        ThemeName::Contrast => Box::new(UseContrastTheme),
        ThemeName::Paper => Box::new(UsePaperTheme),
        ThemeName::Dune => Box::new(UseDuneTheme),
    }
}

/// The status bar's path is cut to about this many characters, from the left.
const STATUS_PATH_CHARS: usize = 60;

/// Where the caret is, and how much is selected: "Ln 4, Col 9 · 12 selected" on one line,
/// "· 3 lines selected" over several.
fn position_label(editor: &Editor, line: usize, col: usize) -> String {
    let place =
        crate::i18n::t_with("Ln {0}, Col {1}", &[("0", &(line + 1).to_string()), ("1", &(col + 1).to_string())]);
    let range = editor.selection.range();
    // Prose: how many words, in the file or the selection.
    if editor.is_prose() {
        let plural = |n: usize| {
            if n == 1 {
                crate::i18n::t("1 word").to_string()
            } else {
                crate::i18n::t_with("{0} words", &[("0", &(thousands(n)).to_string())])
            }
        };
        return match (range.is_empty(), editor.word_count()) {
            (true, Some(words)) => match reading_time(words) {
                Some(time) => format!("{place} · {} · {time}", plural(words)),
                None => format!("{place} · {}", plural(words)),
            },
            (true, None) => place,
            (false, _) => match editor.selected_words() {
                Some(words) => format!("{place} · {}", crate::i18n::t_with("{0} selected", &[("0", &plural(words))])),
                None => place,
            },
        };
    }
    // Data in columns: which one the caret's in, by its name in the first line.
    if let Some((column, name)) = editor.data_column().filter(|_| range.is_empty()) {
        return match name {
            Some(name) => format!(
                "{place} · {}",
                crate::i18n::t_with("{name} (field {column})", &[("name", &name), ("column", &column.to_string())])
            ),
            None => format!("{place} · {}", crate::i18n::t_with("field {column}", &[("column", &column.to_string())])),
        };
    }
    if range.is_empty() {
        return place;
    }
    let (first, _) = editor.buffer.point(range.start);
    let (last, last_col) = editor.buffer.point(range.end);
    // A selection ending at the start of a line doesn't take that line.
    let lines = last + 1 - first - usize::from(last > first && last_col == 0);
    if lines > 1 {
        format!("{place} · {}", crate::i18n::t_with("{lines} lines selected", &[("lines", &lines.to_string())]))
    } else {
        format!("{place} · {}", crate::i18n::t_with("{0} selected", &[("0", &range.len().to_string())]))
    }
}

/// About how long `words` take to read, at 230 a minute; nothing under half a minute.
fn reading_time(words: usize) -> Option<String> {
    let minutes = (words + 115) / 230;
    (minutes > 0).then(|| crate::i18n::t_with("{minutes} min read", &[("minutes", &minutes.to_string())]))
}

/// Of the actions a server offers for organizing imports, the one to run: its own
/// `source.organizeImports` (some servers send others too, or a command alone).
pub(crate) fn organize_action(actions: Vec<lsp_types::CodeActionOrCommand>) -> Option<lsp_types::CodeActionOrCommand> {
    use lsp_types::{CodeActionKind, CodeActionOrCommand};
    let organizes = |a: &CodeActionOrCommand| match a {
        CodeActionOrCommand::CodeAction(action) => {
            action.disabled.is_none()
                && action
                    .kind
                    .as_ref()
                    .is_some_and(|k| k.as_str().starts_with(CodeActionKind::SOURCE_ORGANIZE_IMPORTS.as_str()))
        }
        CodeActionOrCommand::Command(_) => false,
    };
    let mut actions = actions;
    // A lone answer counts only when it says nothing else: a command, or an action of no kind.
    let plain = |a: &CodeActionOrCommand| match a {
        CodeActionOrCommand::Command(_) => true,
        CodeActionOrCommand::CodeAction(action) => action.kind.is_none() && action.disabled.is_none(),
    };
    let at = actions.iter().position(organizes).or_else(|| (actions.len() == 1 && plain(&actions[0])).then_some(0))?;
    Some(actions.swap_remove(at))
}

/// A status bar text with room around its `·`: the interface font's spaces are narrow, and
/// "Col 1 · 3 words" read as "Col 1·3 words". En spaces instead.
fn spaced(text: &str) -> String {
    text.replace(" · ", "\u{2002}·\u{2002}")
}

/// How much of the changes AI reads to write a commit message, in characters.
const COMMIT_DIFF_CHARS: usize = 24_000;

/// What changed in files (name, committed text, text now), as a unified diff, cut short
/// past `max` characters.
/// What a run said about the test `id`: its own part of the output (cargo's "---- id stdout
/// ----", pytest's "____ name ____", the lines that name it), else the end of the output;
/// cut to size.
fn failure_output(output: &str, id: &str) -> String {
    const MAX: usize = 6_000;
    let lines: Vec<&str> = output.lines().collect();
    let name = id.rsplit([':', '.', ' ']).next().unwrap_or(id);
    let start = lines.iter().position(|l| {
        let l = l.trim();
        (l.starts_with("----") && l.contains(id)) || (l.starts_with("___") && l.contains(name))
    });
    let part: Vec<&str> = match start {
        Some(start) => {
            let end = lines[start + 1..]
                .iter()
                .position(|l| {
                    let l = l.trim();
                    (l.starts_with("----") && l.ends_with("----")) || l.starts_with("___") || l == "failures:"
                })
                .map_or(lines.len(), |i| start + 1 + i);
            lines[start..end].to_vec()
        }
        None => lines[lines.len().saturating_sub(80)..].to_vec(),
    };
    let text = part.join("\n");
    if text.len() <= MAX {
        return text;
    }
    let mut cut = text.len() - MAX;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    format!("[…]\n{}", &text[cut..])
}

/// How much of the changes a review reads, at most.
const REVIEW_DIFF_CHARS: usize = 60_000;

/// A review's answer, line by line: (file, line, the line's code, the note). Lines that
/// aren't what was asked for are left out.
fn review_findings(answer: &str) -> Vec<(String, usize, String, String)> {
    answer
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim().trim_end_matches(',')).ok())
        .filter_map(|v| {
            let file = v["file"].as_str()?.trim_start_matches("b/").to_string();
            let note = v["note"].as_str()?.trim().to_string();
            (!note.is_empty()).then_some((
                file,
                v["line"].as_u64().unwrap_or(1) as usize,
                v["code"].as_str().unwrap_or_default().to_string(),
                note,
            ))
        })
        .take(8)
        .collect()
}

fn changes_as_diff(changes: &[(String, Option<String>, Option<String>)], max: usize) -> String {
    let mut out = String::new();
    for (name, before, after) in changes {
        let (before, after) = (before.as_deref().unwrap_or(""), after.as_deref().unwrap_or(""));
        let diff = similar::TextDiff::from_lines(before, after);
        let patch =
            diff.unified_diff().context_radius(3).header(&format!("a/{name}"), &format!("b/{name}")).to_string();
        out.push_str(&patch);
        if out.len() > max {
            let mut cut = max;
            while !out.is_char_boundary(cut) {
                cut -= 1;
            }
            out.truncate(cut);
            out.push_str("\n[… more changes left out]\n");
            break;
        }
    }
    out
}

/// Lines of code as Markdown: "`src/a.rs` lines 3–5", then the code fenced (named by the
/// file's extension, the fence longer than any in the code), the indentation they share off.
fn code_block(name: &str, ext: &str, first: usize, last: usize, lines: &[String]) -> String {
    let indent = |l: &String| l.len() - l.trim_start_matches([' ', '\t']).len();
    let shared = lines.iter().filter(|l| !l.trim().is_empty()).map(indent).min().unwrap_or(0);
    let body: Vec<&str> = lines.iter().map(|l| l.get(shared..).unwrap_or("").trim_end()).collect();
    let longest_run = body.iter().flat_map(|l| l.split(|c| c != '`').map(str::len)).max().unwrap_or(0);
    let fence = "`".repeat(longest_run.max(2) + 1);
    let place = if first == last { format!("line {first}") } else { format!("lines {first}–{last}") };
    format!("`{name}` {place}\n\n{fence}{ext}\n{}\n{fence}\n", body.join("\n"))
}

/// 1234567 as "1,234,567".
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// A long path with its first folders replaced by "…", keeping the file and the folders
/// nearest to it, which say the most: `…/editor/assist.rs`.
fn shorten_path(path: &str, max: usize) -> String {
    if path.chars().count() <= max {
        return path.to_string();
    }
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let mut kept = parts.last().copied().unwrap_or(path).to_string();
    for part in parts.iter().rev().skip(1) {
        if kept.chars().count() + part.chars().count() + 3 > max {
            break;
        }
        kept = format!("{part}/{kept}");
    }
    format!("…/{kept}")
}

/// The `null` command: each path made absolute (created when missing, as editors do; a
/// place after it, `a.rs:42`, isn't part of its name), then handed to Null with `launch`
/// (or `waiting`, after `--wait`), which reads it as `$p` (`$f` without its place).
/// Windows' `null` (null.cmd): each path made whole and handed to Null, started on its own
/// (or, with `--wait`, run until it's closed: git's editor).
fn cmd_script(exe: &Path) -> String {
    let exe = exe.display();
    format!(
        "@echo off\r\n\
         rem Opens files and folders in Null: null . / null src\\main.rs / null a.rs:42\r\n\
         rem null --wait <file> returns once its tab is closed (git's editor).\r\n\
         setlocal\r\n\
         set \"wait=\"\r\n\
         if \"%~1\"==\"--version\" (\"{exe}\" --version & exit /b)\r\n\
         if \"%~1\"==\"--help\" (\"{exe}\" --help & exit /b)\r\n\
         if \"%~1\"==\"--report\" (\"{exe}\" --report & exit /b)\r\n\
         if \"%~1\"==\"--wait\" set \"wait=1\"\r\n\
         if defined wait shift\r\n\
         if \"%~1\"==\"\" (start \"\" \"{exe}\" \"%CD%\\.\" & exit /b)\r\n\
         rem Several folders (every one a folder): one window with them all.\r\n\
         set \"folders=\"\r\n\
         if not defined wait if not \"%~2\"==\"\" set \"folders=1\"\r\n\
         if defined folders for %%a in (%*) do if not exist \"%%~a\\\" set \"folders=\"\r\n\
         if defined folders (start \"\" \"{exe}\" %* & exit /b)\r\n\
         :next\r\n\
         if \"%~1\"==\"\" exit /b\r\n\
         if defined wait (\"{exe}\" --wait \"%~f1\") else (start \"\" \"{exe}\" \"%~f1\")\r\n\
         shift\r\n\
         goto next\r\n"
    )
}

/// Windows' `null` for Git Bash (and git's editor, run by its sh): each path made whole and
/// Windows' own (`cygpath`), then handed to Null as null.cmd does.
fn git_bash_script(exe: &Path) -> String {
    let exe = exe.display().to_string().replace('\\', "/");
    format!(
        "#!/bin/sh\n# Opens files and folders in Null from Git Bash (and a WSL shell): `null .`, `null a.rs:42`, `null --wait <file>`.\n\
         exe=\"{exe}\"\n\
         # In WSL: Null's own path as Linux has it, and paths given in Windows' form.\n\
         [ -n \"$WSL_DISTRO_NAME\" ] && exe=$(wslpath -u \"$exe\")\n\
         win() {{ cygpath -aw \"$1\" 2>/dev/null || wslpath -aw \"$1\" 2>/dev/null || printf '%s' \"$1\"; }}\n\
         case \"$1\" in --version|-V|--help|-h) exec \"$exe\" \"$1\" ;; esac\n\
         wait=\n\
         [ \"$1\" = --wait ] && {{ wait=1; shift; }}\n\
         [ $# -eq 0 ] && set -- .\n\
         # Several folders (every one a folder): one window with them all.\n\
         folders=\n\
         if [ -z \"$wait\" ] && [ $# -gt 1 ]; then folders=1; for p in \"$@\"; do [ -d \"$p\" ] || folders=; done; fi\n\
         if [ -n \"$folders\" ]; then\n\
         \tn=$#\n\
         \tfor p in \"$@\"; do set -- \"$@\" \"$(win \"$p\")\"; done\n\
         \tshift \"$n\"\n\
         \t\"$exe\" \"$@\" &\n\
         \texit 0\n\
         fi\n\
         for p in \"$@\"; do\n\
         \tw=$(win \"$p\")\n\
         \tif [ -n \"$wait\" ]; then \"$exe\" --wait \"$w\"; else \"$exe\" \"$w\" & fi\n\
         done\n"
    )
}

/// The Null.app this Null runs from, when it's one.
fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

/// Words in every `null` script Install Shell Command writes: what makes one Null's to remove.
const SHELL_SCRIPT_MARK: &str = "Opens files and folders in Null";

/// Removes the `null` command Install Shell Command put on the Mac (Null's own only).
fn remove_shell_command() {
    let home = crate::tools::home_dir().unwrap_or_default();
    for path in [PathBuf::from("/usr/local/bin/null"), home.join(".local/bin/null")] {
        if std::fs::read_to_string(&path).is_ok_and(|text| text.contains(SHELL_SCRIPT_MARK)) {
            std::fs::remove_file(&path).ok();
        }
    }
}

/// Run as `sh -c REMOVE_AFTER_QUIT sh PID FOLDER…`: once Null (PID) has quit, the folders
/// are deleted.
const REMOVE_AFTER_QUIT: &str = r#"pid=$1; shift
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
for folder in "$@"; do rm -rf "$folder"; done"#;

fn shell_script(exe: &str, launch: &str, waiting: &str, all: &str) -> String {
    format!(
        "#!/bin/sh\n# Opens files and folders in Null: `null .`, `null src/main.rs`, `null a.rs:42`.\n\
         # `null --wait <file>` returns once its tab is closed (git's editor: GIT_EDITOR=\"null --wait\").\n\
         # `null api web`: several folders, one window.\n\
         case \"$1\" in --version|-V|--help|-h) exec \"{exe}\" \"$1\" ;; esac\n\
         wait=\n\
         [ \"$1\" = --wait ] && {{ wait=1; shift; }}\n\
         [ $# -eq 0 ] && set -- .\n\
         if [ -z \"$wait\" ] && [ $# -gt 1 ]; then\n\
         \tfolders=1; for p in \"$@\"; do [ -d \"$p\" ] || folders=; done\n\
         \tif [ -n \"$folders\" ]; then\n\
         \t\tn=$#; while [ \"$n\" -gt 0 ]; do p=$1; shift; case \"$p\" in /*) ;; *) p=\"$PWD/$p\" ;; esac; set -- \"$@\" \"$p\"; n=$((n - 1)); done\n\
         \t\t{all}\n\
         \t\texit 0\n\
         \tfi\n\
         fi\n\
         for p in \"$@\"; do\n\
         \tcase \"$p\" in /*) ;; *) p=\"$PWD/$p\" ;; esac\n\
         \tf=\"$p\"\n\
         \tfor i in 1 2; do r=\"${{f##*:}}\"; case \"$r\" in ''|*[!0-9]*) break ;; esac; [ \"$r\" = \"$f\" ] && break; f=\"${{f%:*}}\"; done\n\
         \t[ -e \"$p\" ] && f=\"$p\"\n\
         \t[ -e \"$f\" ] || : > \"$f\"\n\
         \tif [ -n \"$wait\" ]; then {waiting}; else {launch}; fi\n\
         done\n"
    )
}

/// A file's tests, run in `root` (one of a window's several folders), whichever folder the
/// terminal is in.
fn run_in_root(tests: &mut crate::test_at::FileTests, root: &Path) {
    let folder = root.display().to_string();
    let wrap = |c: &mut Option<String>| {
        if let Some(command) = c {
            *command = crate::shell::in_folder(&folder, command, crate::shell::kind());
        }
    };
    wrap(&mut tests.command);
    wrap(&mut tests.every);
    for test in &mut tests.tests {
        test.command = crate::shell::in_folder(&folder, &test.command, crate::shell::kind());
    }
}

/// Where `path` ends up when `from` (it, or a folder above it) is renamed to `to`.
/// Where `path`, gone from disk, went among the `changed` paths: a file holding the same
/// text, alone of its kind. As (what moved, where to): the file itself, or its folder when
/// the folder moved. Files already open elsewhere don't count.
fn moved_to(
    path: &Path,
    print: crate::editor::Fingerprint,
    changed: &[PathBuf],
    open: &[PathBuf],
) -> Option<(PathBuf, PathBuf)> {
    // (what moved, where to, the file it is now), folders first so they win.
    let mut found: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::new();
    for gone in changed.iter().filter(|g| path.starts_with(g) && g.as_path() != path && !g.exists()) {
        let Ok(rest) = path.strip_prefix(gone) else { continue };
        found.extend(changed.iter().filter(|v| v.is_dir()).map(|v| (gone.clone(), v.clone(), v.join(rest))));
    }
    found.extend(changed.iter().filter(|v| v.is_file()).map(|v| (path.to_path_buf(), v.clone(), v.clone())));
    let same_text = |file: &Path| {
        file != path
            && !open.iter().any(|o| o == file)
            // Its size, near enough (another encoding writes the same text in other sizes).
            && std::fs::metadata(file).is_ok_and(|m| {
                let len = m.len() as usize;
                m.is_file() && len >= print.0 / 3 && len <= print.0 * 2 + 3
            })
            && crate::encoding::read(file).is_ok_and(|(text, _)| crate::editor::fingerprint(&text) == print)
    };
    found.retain(|(_, _, file)| same_text(file));
    let mut files: Vec<&PathBuf> = found.iter().map(|(_, _, f)| f).collect();
    files.sort();
    files.dedup();
    (files.len() == 1).then(|| found.swap_remove(0)).map(|(from, to, _)| (from, to))
}

/// A version in a file's history: a commit, or one Null wrote over.
#[derive(Clone)]
enum Past {
    Commit(git::FileCommit),
    Saved(crate::local_history::Saved),
}

impl Past {
    /// Unix seconds.
    fn time(&self) -> i64 {
        match self {
            Past::Commit(c) => c.time,
            Past::Saved(s) => s.time / 1000,
        }
    }
}

/// Whether two paths name the same file, one maybe through a link (/tmp and /private/tmp
/// on macOS, as git gives paths). The file itself needn't exist anymore.
fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| match (p.parent().and_then(|d| dunce::canonicalize(d).ok()), p.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => p.to_path_buf(),
    };
    a == b || (a.file_name() == b.file_name() && real(a) == real(b))
}

fn moved_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    // Joining an empty rest would add a trailing slash and turn the file into a "folder".
    Some(if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) })
}

/// A file or folder name as .gitignore matches it literally: its `\ * ? [ ]` and a trailing
/// space escaped.
fn gitignore_literal(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '\\' | '*' | '?' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    if out.ends_with(' ') {
        out.insert(out.len() - 1, '\\');
    }
    out
}

/// What's said before quitting with these commands running in terminals.
fn still_running(running: &[String]) -> Option<String> {
    match running {
        [] => None,
        [one] => Some(crate::i18n::t_with("{one} is still running in the terminal", &[("one", &one.to_string())])),
        many => Some(crate::i18n::t_with(
            "{0} commands are still running in the terminals",
            &[("0", &(many.len()).to_string())],
        )),
    }
}

#[derive(Clone)]
enum CloseAction {
    Quit,
    CloseWindow,
    CloseTabs(Vec<Entity<Editor>>),
    /// Open another folder as the project: every tab closes first.
    SwitchProject(PathBuf),
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
