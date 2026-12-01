//! Everything Null can do, on one list: grouped by what you want to do, each with a line
//! saying what it is, its keys, and Enter to do it. For finding what's there without
//! reading the menus top to bottom (⌘K, then "Everything Null can do…", or Help).

use gpui::Action;

pub struct Feature {
    pub group: &'static str,
    pub label: &'static str,
    /// What it is or how it's reached, in a few words.
    pub hint: &'static str,
    pub action: fn() -> Box<dyn Action>,
}

macro_rules! feature {
    ($group:expr, $label:expr, $hint:expr, $action:expr) => {
        Feature { group: $group, label: $label, hint: $hint, action: || Box::new($action) }
    };
}

use crate::editor as e;
use crate::workspace as w;

pub const ALL: &[Feature] = &[
    // Finding things.
    feature!("Find", "Go to a file", "type a few letters of its name", w::TogglePalette),
    feature!("Find", "Search the project", "text or a pattern, in every file; replace too", w::SearchProject),
    feature!("Find", "Go to a symbol in this file", "a function, a type, a heading", w::GoToSymbol),
    feature!("Find", "Go to a symbol anywhere", "by name, across the project", w::GoToSymbolInProject),
    feature!("Find", "Go to a line", "its number", w::GoToLine),
    feature!("Find", "Go back", "where you were before", w::GoBack),
    feature!("Find", "Go to definition", "of the name at the caret", e::GoToDefinition),
    feature!("Find", "Problems", "errors and warnings in the project", w::ShowProblems),
    feature!("Find", "Notes and TODOs", "every TODO and FIXME", w::FindTodos),
    // Writing code.
    feature!("Write", "Rename everywhere", "the name at the caret, in every file", crate::editor::RenameSymbol),
    feature!("Write", "Another cursor below", "edit several lines at once", e::AddCursorBelow),
    feature!("Write", "Select the next match", "the word again, with another cursor", e::AddNextOccurrence),
    feature!("Write", "Comment lines", "or take the comment away", e::ToggleComment),
    feature!("Write", "Move a line", "up or down, with what's selected", e::MoveLineDown),
    feature!("Write", "Format the file", "as its language server writes it", crate::editor::FormatDocument),
    feature!("Write", "Paste from history", "anything copied lately", w::PasteFromHistory),
    feature!("Write", "Edit snippets", "your own shortcuts for code you type often", w::EditSnippets),
    // Reading and previewing.
    feature!("Read and preview", "Markdown preview", "the file as it reads; Edit to go back", e::ToggleMarkdownPreview),
    feature!(
        "Read and preview",
        "Preview beside the text",
        "Markdown, following as you write",
        w::OpenPreviewToTheSide
    ),
    feature!("Read and preview", "Preview a web page", "in your browser, reloading on each save", w::PreviewInBrowser),
    feature!("Read and preview", "Outline", "the file's parts, under it in the files", w::ShowOutline),
    feature!("Read and preview", "Focus mode", "only the text, in a column", w::ToggleFocusMode),
    // Running.
    feature!("Run and test", "Terminal", "show or hide it", w::ToggleTerminal),
    feature!("Run and test", "Another terminal", "as many as you like, side by side too", w::NewTerminal),
    feature!("Run and test", "Run a task", "the project's scripts, or a command", w::RunTask),
    feature!("Run and test", "Run the test at the caret", "and see it pass or fail in the code", w::RunTestAtCursor),
    feature!("Run and test", "Tests", "every test of the project", w::ShowTests),
    feature!("Run and test", "Debug", "breakpoints, values shown in the code", w::StartDebugging),
    // Git.
    feature!("Git", "Changes", "what changed, to commit", w::ShowChanges),
    feature!("Git", "Commit everything", "with a message", w::CommitAll),
    feature!("Git", "Switch branch", "or start one", w::SwitchBranch),
    feature!("Git", "File history", "this file's commits", w::FileHistory),
    feature!("Git", "Who changed this line", "the line's last commit, beside it", w::ToggleLineBlame),
    feature!("Git", "Compare with saved", "what you changed since saving", w::CompareWithSaved),
    // AI.
    feature!("AI", "Change code with AI", "describe it; keep or undo each change", e::InlineAssist),
    feature!("AI", "Ask AI", "a question, the code staying in sight", w::AskAi),
    feature!("AI", "AI's bubble", "a question or a task, in the corner, Esc to fold it", w::ToggleAiDrawer),
    feature!(
        "AI",
        "A task for AI",
        "a bigger job: its steps and commands shown, each change reviewed line by line",
        w::NewAiTask
    ),
    feature!("AI", "Turn AI on or off", "nothing of it shows while it's off", w::ToggleAi),
    // Layout.
    feature!("Layout", "Open on the other side", "two files side by side", w::OpenOnOtherSide),
    feature!("Layout", "Go to the other side", "its file gets the keys", w::FocusOtherSide),
    feature!("Layout", "Go to the files", "arrows, Enter, F2 there; Esc back", w::ShowFiles),
    feature!("Layout", "Sidebar", "show or hide it", w::ToggleSidebar),
    feature!("Layout", "Reopen a closed tab", "the last one closed", w::ReopenClosedTab),
    feature!("Layout", "All open tabs", "to pick one, last used first", w::ShowOpenTabs),
    feature!("Layout", "Move a tab", "one place along, left or right", w::MoveTabLater),
    feature!("Layout", "Pin a tab", "it stays, first", w::TogglePinTab),
    feature!("Layout", "Interface size", "bigger or smaller, all of it", w::ZoomIn),
    // Null itself.
    feature!("Null", "Settings", "everything else that can be set", w::OpenSettings),
    feature!("Null", "Keyboard shortcuts", "all keys, and yours", w::ShowKeyboardShortcuts),
    feature!("Null", "Import from VS Code", "your settings and keys", w::ImportVsCodeSettings),
    feature!(
        "Null",
        "Extensions",
        "themes, languages, language servers and commands made by others",
        w::ShowExtensions
    ),
    feature!("Null", "What's new", "in this version", w::WhatsNew),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_feature_once_in_its_group() {
        let mut seen = std::collections::HashSet::new();
        for f in ALL {
            assert!(seen.insert((f.group, f.label)), "{} twice", f.label);
            assert!(!f.hint.is_empty());
            let _ = (f.action)();
        }
        // Groups stay together, so each heading shows once.
        let mut groups: Vec<&str> = ALL.iter().map(|f| f.group).collect();
        groups.dedup();
        let unique: std::collections::HashSet<_> = groups.iter().collect();
        assert_eq!(groups.len(), unique.len());
    }
}
