//! ⌘K and its commands, the palette, and project search.

use super::*;

impl Workspace {
    /// Every command the palette offers right now, by category, with its shortcut.
    pub(super) fn commands(&self, window: &Window, cx: &App) -> Vec<Command> {
        use Category::*;
        let settings = cx.global::<Settings>();
        let current = |on: bool| if on { " (current)" } else { "" };
        let ai_label = |id: ProviderId| {
            crate::i18n::t_with("Use {0}{1}", &[("0", (id.label())), ("1", (current(settings.ai.provider == id)))])
        };
        let theme_label = |name: ThemeName| {
            format!("{} Theme{}", name.label(), current(settings.theme == name && settings.own_theme.is_none()))
        };
        let toggle = |on: bool, stop: &str, start: &str| if on { stop.to_string() } else { start.to_string() };
        // The file at hand's own settings, where its language has them.
        let language = self.active_language(cx);
        let mut commands: Vec<(Category, String, Box<dyn Action>)> = vec![
            (File, "New File".into(), Box::new(NewUntitled)),
            (File, "New File in Project…".into(), Box::new(crate::file_tree::NewFile)),
            (File, "Duplicate File…".into(), Box::new(DuplicateFile)),
            (File, "New Folder in Project…".into(), Box::new(crate::file_tree::NewFolder)),
            (File, OPEN_LABEL.into(), Box::new(Open)),
            (File, "Open Folder…".into(), Box::new(OpenFolder)),
            #[cfg(windows)]
            (File, "Open WSL Folder…".into(), Box::new(OpenWslFolder)),
            (File, "Open SSH Folder…".into(), Box::new(OpenSshFolder)),
            (File, "Add Folder to Window…".into(), Box::new(AddFolderToWindow)),
            (File, "Open Recent…".into(), Box::new(OpenRecent)),
            (File, "Open Folder in New Window…".into(), Box::new(NewWindow)),
            (File, "Close Folder".into(), Box::new(CloseFolder)),
            (File, "Reopen Closed Tab".into(), Box::new(ReopenClosedTab)),
            (Go, "Go to File…".into(), Box::new(TogglePalette)),
            (Go, "Go to Symbol in Project…".into(), Box::new(GoToSymbolInProject)),
            (Go, "Search in Project…".into(), Box::new(SearchProject)),
            (Go, "Back".into(), Box::new(GoBack)),
            (Go, "Go to Last Edit".into(), Box::new(GoToLastEdit)),
            (Go, "Forward".into(), Box::new(GoForward)),
            (
                View,
                toggle(settings.line_blame, "Hide Who Changed the Line", "Show Who Changed the Line"),
                Box::new(ToggleLineBlame),
            ),
            (View, toggle(settings.inlay_hints, "Hide Type Hints", "Show Type Hints"), Box::new(ToggleInlayHints)),
            (
                View,
                toggle(settings.code_lens, "Hide References and Run Links", "Show References and Run Links"),
                Box::new(ToggleCodeLens),
            ),
            (View, "Show Language Server Log".into(), Box::new(ShowServerLog)),
            (
                View,
                toggle(settings.bracket_colours, "Plain Brackets", "Colour Bracket Pairs"),
                Box::new(ToggleBracketColours),
            ),
            (
                View,
                toggle(settings.problems_at_line_ends, "Problems Only on the Cursor's Line", "Problems at Line Ends"),
                Box::new(ToggleProblemsAtLineEnds),
            ),
            (Git, "Commit…".into(), Box::new(CommitAll)),
            (Git, "Undo Last Commit".into(), Box::new(UndoLastCommit)),
            (Git, "Discard All Changes…".into(), Box::new(RevertAllChanges)),
            (Git, "Set Changes Aside".into(), Box::new(SetChangesAside)),
            (Git, "Bring Back Changes".into(), Box::new(BringBackChanges)),
            (Git, "Push".into(), Box::new(PushBranch)),
            (Git, "Pull".into(), Box::new(PullBranch)),
            (Git, "Show File History".into(), Box::new(FileHistory)),
            (File, "Compare with Saved".into(), Box::new(CompareWithSaved)),
            (Git, "Copy Link to Line".into(), Box::new(CopyLineLink)),
            (Git, "Open Line on the Web".into(), Box::new(OpenLineOnWeb)),
            (Git, "Fetch".into(), Box::new(FetchBranch)),
            (Go, "Find TODOs".into(), Box::new(FindTodos)),
            (Edit, "Toggle Bookmark".into(), Box::new(crate::editor::ToggleBookmark)),
            (Go, "Next Bookmark".into(), Box::new(crate::editor::NextBookmark)),
            (Go, "Previous Bookmark".into(), Box::new(crate::editor::PreviousBookmark)),
            (Go, "Bookmarks…".into(), Box::new(ShowBookmarks)),
            (Edit, "Add Note".into(), Box::new(crate::editor::AddNote)),
            (Go, "Notes…".into(), Box::new(ShowNotes)),
            (App, "Edit Snippets…".into(), Box::new(EditSnippets)),
            (View, "Run Selection in Terminal".into(), Box::new(RunSelectionInTerminal)),
            (Edit, "Paste from History…".into(), Box::new(PasteFromHistory)),
            (Edit, "Copy as Code Block".into(), Box::new(CopyAsCodeBlock)),
            (Edit, "Paste as Is".into(), Box::new(crate::editor::PasteAsIs)),
            (App, "Install Shell Command".into(), Box::new(InstallShellCommand)),
            (Edit, "Organise Imports".into(), Box::new(OrganizeImports)),
            (File, "Rename File…".into(), Box::new(RenameFile)),
            (
                File,
                crate::i18n::t_with("Move File to {0}…", &[("0", crate::i18n::t(crate::fs_ops::TRASH).as_ref())]),
                Box::new(TrashFile),
            ),
            (File, "Copy Path".into(), Box::new(CopyFilePath)),
            (File, "Copy Relative Path".into(), Box::new(CopyRelativeFilePath)),
            (File, crate::file_tree::REVEAL_LABEL.into(), Box::new(RevealFile)),
            (File, "Compare with Clipboard".into(), Box::new(CompareWithClipboard)),
            (File, "Compare with File…".into(), Box::new(CompareWithFile)),
            (Git, "Switch Branch…".into(), Box::new(SwitchBranch)),
            (Edit, "Replace in Project…".into(), Box::new(ReplaceInProject)),
            (View, "Show Files".into(), Box::new(ShowFiles)),
            (View, "Show Outline".into(), Box::new(ShowOutline)),
            (View, "Show Tests".into(), Box::new(ShowTests)),
            (
                View,
                toggle(settings.word_wrap_for(language), "Stop Wrapping Lines", "Wrap Lines"),
                Box::new(ToggleWordWrap),
            ),
            (
                View,
                toggle(settings.fade_bars_while_typing, "Stop Fading Bars While Typing", "Fade Bars While Typing"),
                Box::new(ToggleFadeWhileTyping),
            ),
            (
                View,
                toggle(settings.smooth_motion, "Stop Smooth Caret and Scrolling", "Smooth Caret and Scrolling"),
                Box::new(ToggleSmoothMotion),
            ),
            (Appearance, theme_label(ThemeName::Null), theme_action(ThemeName::Null)),
            (Appearance, theme_label(ThemeName::Ash), theme_action(ThemeName::Ash)),
            (Appearance, theme_label(ThemeName::Midnight), theme_action(ThemeName::Midnight)),
            (Appearance, theme_label(ThemeName::Moss), theme_action(ThemeName::Moss)),
            (Appearance, theme_label(ThemeName::Contrast), theme_action(ThemeName::Contrast)),
            (Appearance, theme_label(ThemeName::Paper), theme_action(ThemeName::Paper)),
            (Appearance, theme_label(ThemeName::Dune), theme_action(ThemeName::Dune)),
            (Appearance, "New Theme of Your Own…".into(), Box::new(NewOwnTheme)),
            (Appearance, "Bigger Text".into(), Box::new(IncreaseFontSize)),
            (Appearance, "Compact Line Spacing".into(), Box::new(CompactLineSpacing)),
            (Appearance, "Normal Line Spacing".into(), Box::new(NormalLineSpacing)),
            (Appearance, "Relaxed Line Spacing".into(), Box::new(RelaxedLineSpacing)),
            (Appearance, "Smaller Text".into(), Box::new(DecreaseFontSize)),
            (Appearance, "Actual Text Size".into(), Box::new(ResetFontSize)),
            (Appearance, "Bigger Interface".into(), Box::new(ZoomIn)),
            (Appearance, "Smaller Interface".into(), Box::new(ZoomOut)),
            (Appearance, "Actual Interface Size".into(), Box::new(ResetZoom)),
            (
                Edit,
                toggle(
                    settings.autocomplete_for(language),
                    "Turn Off Suggestions While Typing",
                    "Turn On Suggestions While Typing",
                ),
                Box::new(ToggleAutocomplete),
            ),
            (App, "Settings…".into(), Box::new(OpenSettings)),
            (App, "Keyboard Shortcuts".into(), Box::new(ShowKeyboardShortcuts)),
            (App, "Import Settings from VS Code…".into(), Box::new(ImportVsCodeSettings)),
            (View, "Show Changes".into(), Box::new(ReviewChanges)),
            (View, toggle(self.focus_mode, "Leave Focus Mode", "Focus Mode"), Box::new(ToggleFocusMode)),
            (View, "Run Task…".into(), Box::new(RunTask)),
            (View, "Run Test at Cursor".into(), Box::new(RunTestAtCursor)),
            (View, "Debug Test at Cursor".into(), Box::new(DebugTestAtCursor)),
            (View, "Markdown Preview".into(), Box::new(crate::editor::ToggleMarkdownPreview)),
            (View, "Markdown Preview to the Side".into(), Box::new(OpenPreviewToTheSide)),
            (View, "Preview in Browser".into(), Box::new(PreviewInBrowser)),
            (View, "Run Tests in File".into(), Box::new(RunTestsInFile)),
            (Go, "Start Debugging".into(), Box::new(StartDebugging)),
            (Go, "Stop Debugging".into(), Box::new(StopDebugging)),
            (
                Go,
                toggle(
                    self.debugger.read(cx).stop_on_errors,
                    "Don't Stop on Errors While Debugging",
                    "Stop on Errors While Debugging",
                ),
                Box::new(ToggleStopOnErrors),
            ),
            (Edit, "Toggle Breakpoint".into(), Box::new(crate::editor::ToggleBreakpoint)),
            (
                View,
                toggle(settings.indent_guides, "Hide Indent Guides", "Show Indent Guides"),
                Box::new(ToggleIndentGuides),
            ),
            (
                View,
                toggle(settings.line_guide, "Hide Line-Length Guide", "Show Line-Length Guide"),
                Box::new(ToggleLineGuide),
            ),
            (
                View,
                toggle(settings.sticky_scroll, "Turn Off Sticky Scroll", "Turn On Sticky Scroll"),
                Box::new(ToggleStickyScroll),
            ),
            (
                View,
                toggle(settings.symbol_marks, "Stop Marking Other Uses of a Name", "Mark Other Uses of a Name"),
                Box::new(ToggleSymbolMarks),
            ),
            (
                Edit,
                toggle(settings.auto_close, "Stop Closing Brackets and Quotes", "Close Brackets and Quotes"),
                Box::new(ToggleAutoClose),
            ),
            (Go, "Next Problem".into(), Box::new(NextProblem)),
            (Go, "Previous Problem".into(), Box::new(PreviousProblem)),
            (Go, "Next Change".into(), Box::new(crate::editor::NextChange)),
            (Go, "Previous Change".into(), Box::new(crate::editor::PreviousChange)),
            (Go, "Next Conflict".into(), Box::new(crate::editor::NextConflict)),
            (Go, "Previous Conflict".into(), Box::new(crate::editor::PreviousConflict)),
            (View, toggle(settings.sidebar_visible, "Hide Sidebar", "Show Sidebar"), Box::new(ToggleSidebar)),
            (View, toggle(self.terminal_panel.open.on, "Hide Terminal", "Show Terminal"), Box::new(ToggleTerminal)),
            (
                View,
                toggle(self.terminal_panel.maximized, "Restore Terminal Size", "Maximise Terminal"),
                Box::new(ToggleMaximizeTerminal),
            ),
            (View, "New Terminal".into(), Box::new(NewTerminal)),
            (View, "Next Terminal".into(), Box::new(NextTerminal)),
            (View, "Split Terminal".into(), Box::new(SplitTerminal)),
            (App, "Edit Settings as JSON".into(), Box::new(OpenSettingsFile)),
            (App, "About Null".into(), Box::new(AboutNull)),
            (App, "Check for Updates".into(), Box::new(CheckForUpdates)),
            (App, "What's New".into(), Box::new(WhatsNew)),
            (App, "Copy Problem Report".into(), Box::new(CopyProblemReport)),
            (App, "Update Null".into(), Box::new(UpdateNull)),
            (App, "Recent Notices…".into(), Box::new(RecentNotices)),
            (App, "Edit Settings for This Project".into(), Box::new(OpenProjectSettings)),
        ];
        // What the status bar offers, for the keyboard too.
        if let Some(Readiness::Missing { server } | Readiness::InstallFailed { server }) =
            self.active_editor().and_then(|e| e.read(cx).readiness(cx))
        {
            commands.push((
                App,
                crate::i18n::t_with("Install {0} Language Server", &[("0", server.label)]),
                Box::new(InstallLanguageServer),
            ));
        }
        // (Windows and Linux have their own uninstallers.)
        if cfg!(target_os = "macos") && app_bundle().is_some() {
            commands.push((App, "Uninstall Null…".into(), Box::new(UninstallNull)));
        }
        if self.is_split() {
            commands.push((View, "Join Sides".into(), Box::new(JoinSides)));
        }
        if self.active.is_some() {
            commands.extend([
                (File, "Save".into(), Box::new(Save) as Box<dyn Action>),
                (File, "Save As…".into(), Box::new(SaveAs)),
                (File, "Revert to Saved".into(), Box::new(RevertToSaved)),
                (File, "Save All".into(), Box::new(SaveAll)),
                (File, "Save Without Formatting".into(), Box::new(SaveWithoutFormatting)),
                (File, "Close Tab".into(), Box::new(CloseTab)),
                (File, "Close All Tabs".into(), Box::new(CloseAllTabs)),
                (File, "Close Other Tabs".into(), Box::new(CloseOtherTabs)),
                (File, "Close Saved Tabs".into(), Box::new(CloseSavedTabs)),
                (Edit, "Undo".into(), Box::new(Undo)),
                (Edit, "Redo".into(), Box::new(Redo)),
                (Edit, "Select All".into(), Box::new(SelectAll)),
                (Edit, "Find…".into(), Box::new(DeployFind)),
                (Edit, "Replace…".into(), Box::new(DeployReplace)),
                (Lines, "Toggle Comment".into(), Box::new(crate::editor::ToggleComment)),
                (Lines, "Toggle Block Comment".into(), Box::new(crate::editor::ToggleBlockComment)),
                (Lines, "Indent".into(), Box::new(crate::editor::Indent)),
                (Lines, "Outdent".into(), Box::new(crate::editor::Outdent)),
                (Lines, "Move Line Up".into(), Box::new(crate::editor::MoveLineUp)),
                (Lines, "Move Line Down".into(), Box::new(crate::editor::MoveLineDown)),
                (Lines, "Duplicate Line".into(), Box::new(crate::editor::DuplicateLineDown)),
                (Edit, "Duplicate Selection".into(), Box::new(crate::editor::DuplicateSelection)),
                (Lines, "Delete Line".into(), Box::new(crate::editor::DeleteLine)),
                (Lines, "Select Line".into(), Box::new(crate::editor::SelectLine)),
                (Lines, "Insert Line Below".into(), Box::new(crate::editor::NewlineBelow)),
                (Lines, "Insert Line Above".into(), Box::new(crate::editor::NewlineAbove)),
                (Lines, "Join Lines".into(), Box::new(crate::editor::JoinLines)),
                (Lines, "Sort Lines".into(), Box::new(crate::editor::SortLines)),
                (Edit, "Remove Invisible Characters".into(), Box::new(crate::editor::RemoveInvisibleCharacters)),
                (Lines, "Reverse Lines".into(), Box::new(crate::editor::ReverseLines)),
                (Lines, "Remove Duplicate Lines".into(), Box::new(crate::editor::RemoveDuplicateLines)),
                (Lines, "Trim Trailing Whitespace".into(), Box::new(crate::editor::TrimTrailingWhitespace)),
                (Lines, "Rewrap".into(), Box::new(crate::editor::Rewrap)),
                (Edit, "To Upper Case".into(), Box::new(crate::editor::UpperCase)),
                (Edit, "To snake_case".into(), Box::new(crate::editor::SnakeCase)),
                (Edit, "To camelCase".into(), Box::new(crate::editor::CamelCase)),
                (Edit, "To PascalCase".into(), Box::new(crate::editor::PascalCase)),
                (Edit, "To kebab-case".into(), Box::new(crate::editor::KebabCase)),
                (Edit, "To Title Case".into(), Box::new(crate::editor::TitleCase)),
                (Edit, "To Lower Case".into(), Box::new(crate::editor::LowerCase)),
                (Edit, "Increment Number or Flip Value".into(), Box::new(crate::editor::Increment)),
                (Edit, "Decrement Number or Flip Value".into(), Box::new(crate::editor::Decrement)),
                (Edit, "Expand Selection".into(), Box::new(crate::editor::ExpandSelection)),
                (Edit, "Shrink Selection".into(), Box::new(crate::editor::ShrinkSelection)),
                (Go, "Go to Matching Bracket".into(), Box::new(crate::editor::GoToMatchingBracket)),
                (Edit, "Select to Matching Bracket".into(), Box::new(crate::editor::SelectToBracket)),
                (Lines, "Indent with Tabs".into(), Box::new(crate::editor::IndentWithTabs)),
                (Lines, "Indent with 2 Spaces".into(), Box::new(crate::editor::IndentWith2Spaces)),
                (Lines, "Indent with 4 Spaces".into(), Box::new(crate::editor::IndentWith4Spaces)),
                (Lines, "Use LF Line Endings (macOS, Linux)".into(), Box::new(crate::editor::UseLfLineEndings)),
                (Lines, "Use CRLF Line Endings (Windows)".into(), Box::new(crate::editor::UseCrlfLineEndings)),
                (Lines, "Fold".into(), Box::new(crate::editor::Fold)),
                (Lines, "Unfold".into(), Box::new(crate::editor::Unfold)),
                (Lines, "Fold All".into(), Box::new(crate::editor::FoldAll)),
                (Lines, "Fold Level 1".into(), Box::new(crate::editor::FoldLevel1)),
                (Lines, "Fold Level 2".into(), Box::new(crate::editor::FoldLevel2)),
                (Lines, "Fold Level 3".into(), Box::new(crate::editor::FoldLevel3)),
                (Lines, "Unfold All".into(), Box::new(crate::editor::UnfoldAll)),
                (Cursors, "Add Next Occurrence".into(), Box::new(crate::editor::AddNextOccurrence)),
                (Cursors, "Skip This Occurrence".into(), Box::new(crate::editor::SkipOccurrence)),
                (Cursors, "Select All Occurrences".into(), Box::new(crate::editor::SelectAllOccurrences)),
                (Cursors, "Add Cursor Above".into(), Box::new(crate::editor::AddCursorAbove)),
                (Cursors, "Add Cursor Below".into(), Box::new(crate::editor::AddCursorBelow)),
                (Cursors, "Add Cursors to Line Ends".into(), Box::new(crate::editor::AddCursorsToLineEnds)),
                (Cursors, "Undo Last Cursor".into(), Box::new(crate::editor::UndoCursor)),
                (Go, "Go to Line…".into(), Box::new(GoToLine)),
                (Go, "Go to Symbol…".into(), Box::new(GoToSymbol)),
                (Go, "Go to Definition".into(), Box::new(GoToDefinition)),
                (Go, "Peek Definition".into(), Box::new(crate::editor::PeekDefinition)),
                (Go, "Find References".into(), Box::new(crate::editor::FindReferences)),
                (Go, "Show Callers".into(), Box::new(crate::editor::ShowCallers)),
                (Go, "Show What This Calls".into(), Box::new(crate::editor::ShowCallees)),
                (Go, "Show What This Extends".into(), Box::new(crate::editor::ShowSupertypes)),
                (Go, "Show What Extends This".into(), Box::new(crate::editor::ShowSubtypes)),
                (Go, "Go to Implementation".into(), Box::new(crate::editor::GoToImplementation)),
                (Go, "Go to Type Definition".into(), Box::new(crate::editor::GoToTypeDefinition)),
                (Go, "Show Problems".into(), Box::new(ShowProblems)),
                (Edit, "Rename Symbol".into(), Box::new(crate::editor::RenameSymbol)),
                (Edit, "Quick Fix…".into(), Box::new(crate::editor::QuickFix)),
                (Edit, "Format Document".into(), Box::new(crate::editor::FormatDocument)),
                (Edit, "Format Selection".into(), Box::new(crate::editor::FormatSelection)),
                (
                    Edit,
                    toggle(settings.format_on_save_for(language), "Stop Formatting on Save", "Format on Save"),
                    Box::new(ToggleFormatOnSave),
                ),
                (
                    Edit,
                    toggle(
                        settings.organize_imports_on_save_for(language),
                        "Stop Organizing Imports on Save",
                        "Organise Imports on Save",
                    ),
                    Box::new(ToggleOrganizeImportsOnSave),
                ),
                (
                    File,
                    crate::i18n::t_with(
                        "Save Automatically After a Pause{0}",
                        &[("0", (current(settings.auto_save == AutoSave::AfterPause)))],
                    ),
                    Box::new(AutoSaveAfterPause),
                ),
                (
                    File,
                    crate::i18n::t_with(
                        "Save Automatically When Leaving a File{0}",
                        &[("0", (current(settings.auto_save == AutoSave::WhenLeaving)))],
                    ),
                    Box::new(AutoSaveWhenLeaving),
                ),
                (
                    File,
                    crate::i18n::t_with(
                        "Don't Save Automatically{0}",
                        &[("0", (current(settings.auto_save == AutoSave::Off)))],
                    ),
                    Box::new(AutoSaveOff),
                ),
                (Go, "Show Info at Cursor".into(), Box::new(ShowInfo)),
                (Go, "Next Tab".into(), Box::new(NextTab)),
                (Go, "Last Used Tab".into(), Box::new(SwitchTab)),
                (View, "Move Tab to the Right Side".into(), Box::new(MoveTabRight)),
                (View, "Move Tab to the Left Side".into(), Box::new(MoveTabLeft)),
                (View, "Move Tab Below".into(), Box::new(MoveTabDown)),
                (View, "Move Tab Above".into(), Box::new(MoveTabUp)),
                (View, "Open on the Other Side Too".into(), Box::new(OpenOnOtherSide)),
                (Go, "Previous Tab".into(), Box::new(PreviousTab)),
            ]);
        }
        // With AI switched off, nothing about it shows up.
        if crate::spell::available() {
            let label = toggle(settings.spell_check, "Hide Spelling Mistakes", "Show Spelling Mistakes");
            commands.push((View, label, Box::new(ToggleSpellCheck)));
        }
        // AI off: one way back in (⌘K's switch for it shows only while it's on).
        if !settings.ai.ready() {
            commands.push((Ai, "Turn On AI…".into(), Box::new(TurnOnAi)));
        }
        // With it on but no provider yet: only where answers can come from.
        if settings.ai.enabled {
            commands.extend([
                (Ai, ai_label(ProviderId::Nvidia), Box::new(UseNvidia) as Box<dyn Action>),
                (Ai, ai_label(ProviderId::Ollama), Box::new(UseOllama)),
                (Ai, ai_label(ProviderId::OpenaiCompatible), Box::new(UseOpenAiCompatible)),
                (Ai, ai_label(ProviderId::Claude), Box::new(UseClaudeApi)),
                (Ai, ai_label(ProviderId::ClaudeCode), Box::new(UseClaudeCode)),
                (Ai, ai_label(ProviderId::Codex), Box::new(UseCodex)),
                (Ai, ai_label(ProviderId::Antigravity), Box::new(UseAntigravity)),
                (Ai, ai_label(ProviderId::Mistral), Box::new(UseMistral)),
                (Ai, ai_label(ProviderId::Groq), Box::new(UseGroq)),
                (Ai, ai_label(ProviderId::Gemini), Box::new(UseGemini)),
                (Ai, ai_label(ProviderId::OpenRouter), Box::new(UseOpenRouter)),
                (Ai, "Set API Key…".into(), Box::new(SetApiKey)),
            ]);
        }
        if self.untrusted_folders(cx).is_empty() {
            if !crate::session::is_scratch(self.root(cx)) {
                commands.push((File, "Stop Trusting This Folder".into(), Box::new(StopTrustingFolder)));
            }
        } else {
            commands.push((File, "Trust This Folder".into(), Box::new(TrustFolder)));
        }
        if settings.ai.ready() {
            commands.push((Ai, "Ask About This File…".into(), Box::new(AskAi)));
            if self.tests_panel.status.values().any(|s| *s == TestStatus::Failed) {
                commands.push((Ai, "Explain Test Failure".into(), Box::new(ExplainTestFailure)));
            }
            if self.terminal().is_some_and(|t| t.read(cx).went_wrong()) {
                commands.push((Ai, "Explain What Went Wrong in the Terminal".into(), Box::new(ExplainTerminalError)));
            }
            commands.push((Ai, "AI Usage".into(), Box::new(ShowAiUsage)));
            if self.active.is_some() {
                commands.push((Ai, "Edit with AI…".into(), Box::new(crate::editor::InlineAssist)));
            }
        }
        if settings.ai.enabled {
            match self.ai_task.as_ref().map(|t| &t.state) {
                None if settings.ai.ready() => {
                    commands.push((Ai, "New AI Task…".into(), Box::new(NewAiTask)));
                    commands.push((Ai, "AI Bubble".into(), Box::new(ToggleAiDrawer)));
                }
                None => {}
                Some(TaskState::Review(_)) => commands.extend([
                    (Ai, "Review AI Task Changes…".into(), Box::new(ReviewAiTask) as Box<dyn Action>),
                    (Ai, "Keep All AI Task Changes".into(), Box::new(KeepAllTaskChanges)),
                    (Ai, "Undo All AI Task Changes".into(), Box::new(UndoAllTaskChanges)),
                ]),
                Some(_) => commands.push((Ai, "Stop AI Task".into(), Box::new(StopAiTask))),
            }
        }
        // Rust: what a macro expands to (rust-analyzer).
        if self.active_editor().is_some_and(|e| e.read(cx).language_name() == "Rust") {
            commands.push((Go, "Expand Macro".into(), Box::new(crate::editor::ExpandMacro)));
            commands.push((Go, "Open Documentation".into(), Box::new(crate::editor::OpenDocumentation)));
            commands.push((Go, "Go to Parent Module".into(), Box::new(crate::editor::GoToParentModule)));
            commands.push((Go, "Open Cargo.toml".into(), Box::new(crate::editor::OpenCargoToml)));
        }
        // C, C++, Objective-C: from a source to its header and back.
        if self.active_editor().and_then(|e| e.read(cx).path()).is_some_and(crate::editor::has_counterpart) {
            commands.push((Go, "Switch Header/Source".into(), Box::new(crate::editor::SwitchSourceHeader)));
        }
        // Markdown formatted, code in its colours: to paste into Mail, Keynote, Pages.
        if let Some(editor) = self.active_editor() {
            let label = if editor.read(cx).is_markdown() { "Copy as Rich Text" } else { "Copy with Colours" };
            commands.push((Edit, label.into(), Box::new(CopyAsRichText)));
        }
        // Markdown: a table of contents of its headings; the document as a page.
        if self.active_editor().is_some_and(|e| e.read(cx).is_markdown()) {
            commands.push((Edit, "Insert Table of Contents".into(), Box::new(crate::editor::InsertTableOfContents)));
            commands.push((Edit, "Insert Footnote".into(), Box::new(crate::editor::InsertFootnote)));
            commands.push((Edit, "Toggle Task".into(), Box::new(crate::editor::ToggleTask)));
            commands.push((File, "Export as HTML".into(), Box::new(ExportHtml)));
        }
        // A page or a picture: open it in the browser.
        if self.active_editor().and_then(|e| e.read(cx).path()).is_some_and(crate::file_tree::opens_in_browser) {
            commands.push((File, "Open in Browser".into(), Box::new(OpenInBrowser)));
        }
        // Themes of your own, beside Null's.
        for name in crate::theme::own::names() {
            let label = format!("{name} Theme{}", current(settings.own_theme.as_deref() == Some(name.as_str())));
            commands.push((Appearance, label, Box::new(UseOwnTheme { name })));
        }
        // The file's encoding: read again as another, or written in another.
        if let Some(editor) = self.active_editor().filter(|e| e.read(cx).path().is_some()) {
            let now = editor.read(cx).encoding;
            for encoding in crate::encoding::Encoding::ALL {
                let label = crate::i18n::t_with("Encoding: Reopen as {0}", &[("0", (encoding.label()))]);
                commands.push((File, label, Box::new(crate::editor::ReopenWithEncoding { encoding })));
            }
            for encoding in crate::encoding::Encoding::ALL {
                let label = crate::i18n::t_with(
                    "Encoding: Save as {0}{1}",
                    &[("0", (encoding.label())), ("1", (current(encoding == now)))],
                );
                commands.push((File, label, Box::new(crate::editor::SaveWithEncoding { encoding })));
            }
        }
        // The file's language, to put it in another (a script without an extension).
        if let Some(editor) = self.active_editor() {
            let now = editor.read(cx).language_name();
            // The one it's in first: what the language in the status bar opens on.
            let mut names: Vec<&'static str> = crate::editor::language_names().into_iter().collect();
            names.sort_by_key(|name| *name != now);
            for name in names {
                let label =
                    crate::i18n::t_with("Language: {name}{0}", &[("name", name), ("0", (current(name == now)))]);
                commands.push((View, label, Box::new(crate::editor::SetLanguage { name })));
            }
        }
        if !self.terminal_panel.terminals.is_empty() {
            commands.push((View, "Rename Terminal".into(), Box::new(RenameTerminal)));
            commands.push((View, "Close Terminal".into(), Box::new(CloseTerminal)));
            commands.push((View, "Previous Terminal".into(), Box::new(PreviousTerminal)));
        }
        if self.live_preview.is_some() {
            commands.push((View, "Stop Browser Preview".into(), Box::new(StopLivePreview)));
        }
        if let Some(tab) = self.active.and_then(|a| self.tabs.get(a)) {
            let label = if tab.pinned { "Unpin Tab" } else { "Pin Tab" };
            commands.push((View, label.into(), Box::new(TogglePinTab)));
        }
        commands.push((App, "Everything Null Can Do…".into(), Box::new(ShowFeatures)));
        commands.push((App, "Extensions…".into(), Box::new(ShowExtensions)));
        // Extensions' own commands, for the file open.
        if let Some(editor) = self.active_editor().map(|e| e.read(cx)) {
            for (extension, command) in crate::extensions::commands(Some(&editor.file_name())) {
                let action =
                    crate::editor::RunExtensionCommand { extension: extension.id.clone(), command: command.id.clone() };
                commands.push((Edit, format!("{}: {}", extension.name, command.title), Box::new(action)));
            }
        }
        if !self.tabs.is_empty() {
            commands.push((View, "Tab Menu…".into(), Box::new(ShowTabMenu)));
        }
        if self.active_editor().is_some() && self.repo.branch.is_some() {
            commands.push((Git, "Review the File's Changes Here".into(), Box::new(crate::editor::ReviewChangesHere)));
        }
        // What AI showed by the caret, and in the terminal: kept, replied to, put to use.
        if let Some(editor) = self.active_editor().map(|e| e.read(cx)) {
            if editor.answer_showing() {
                commands.push((Ai, "Keep the Answer as a Note".into(), Box::new(crate::editor::KeepAnswerAsNote)));
            }
            if editor.thread_here().is_some() {
                commands.push((Ai, "Reply to the Conversation Here".into(), Box::new(crate::editor::ReplyToNoteHere)));
            }
            if editor.ai_note_here().is_some() {
                commands.push((Ai, "Remove the AI's Note Here".into(), Box::new(crate::editor::RemoveAiNoteHere)));
            }
        }
        if let Some(terminal) = self.terminal().map(|t| t.read(cx)) {
            if terminal.suggested_fix().is_some() {
                commands.push((
                    Ai,
                    "Put the Suggested Fix on the Line".into(),
                    Box::new(crate::terminal::PutFixOnLine),
                ));
            }
            if terminal.explaining() {
                commands.push((Ai, "Close the Explanation".into(), Box::new(crate::terminal::CloseExplanation)));
            }
        }
        if self.tests_panel.found.as_ref().is_some_and(|t| !t.is_empty()) {
            commands.push((View, "Run All Tests".into(), Box::new(RunAllTests)));
            commands.push((View, "Run Failed Tests".into(), Box::new(RunFailedTests)));
        }
        if let Some(state) = &self.repo.joining {
            let finish = if state.kind == git::Joining::Rebase { "Continue the Rebase" } else { "Commit the Merge" };
            commands.push((Git, "Stop the Merge (or Rebase)".into(), Box::new(StopJoining)));
            commands.push((Git, finish.into(), Box::new(FinishJoining)));
        }
        if self.debug_panel.open {
            commands.push((Go, "Close the Debug Panel".into(), Box::new(CloseDebugPanel)));
            commands.push((Go, "Go to the Debug Panel".into(), Box::new(FocusDebugPanel)));
            if self.debug_panel.test.is_some() {
                commands.push((Go, "Debug Again".into(), Box::new(DebugAgain)));
            }
        }
        if cx.global::<Settings>().ai.ready() && self.repo.branch.is_some() {
            commands.push((Ai, "Draft the Commit Message".into(), Box::new(DraftCommitMessage)));
            commands.push((Ai, "Review the Changes Before Committing".into(), Box::new(ReviewBeforeCommit)));
        }
        if !self.tabs.is_empty() {
            commands.push((Go, "Open Tabs…".into(), Box::new(ShowOpenTabs)));
            commands.push((View, "Move Tab Left".into(), Box::new(MoveTabEarlier)));
            commands.push((View, "Move Tab Right".into(), Box::new(MoveTabLater)));
        }
        if self.is_split() {
            commands.push((View, "Go to the Other Side".into(), Box::new(FocusOtherSide)));
        }
        commands.push((App, "Welcome to Null…".into(), Box::new(ShowWelcome)));
        commands.push((App, "Quit Null".into(), Box::new(Quit)));
        commands
            .into_iter()
            .map(|(category, label, action)| Command {
                category,
                english: crate::i18n::translated().then(|| label.clone().into()),
                label: crate::i18n::t(label),
                keys: window.highest_precedence_binding_for_action(action.as_ref()).map(|b| format_keys(&b)),
                action,
            })
            .collect()
    }

    /// Opens the palette of that kind. Pressing the same shortcut again closes it;
    /// another one switches to that kind.
    pub fn open_palette(&mut self, kind: PaletteKind, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette_with(kind, None, Vec::new(), window, cx);
    }

    /// A list of places (references, problems), shown like the palette.
    pub(super) fn open_locations(
        &mut self,
        title: String,
        locations: Vec<crate::palette::Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Replacing a list keeps the way back to where the keyboard was before it.
        let replacing = self.palette.take().is_some();
        let saved = self.focus_before_palette.clone();
        self.open_palette_with(PaletteKind::Locations, Some(title), locations, window, cx);
        if replacing {
            self.focus_before_palette = saved;
        }
    }

    pub(super) fn open_palette_with(
        &mut self,
        kind: PaletteKind,
        title: Option<String>,
        locations: Vec<crate::palette::Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.welcome.is_some() {
            return;
        }
        // A list replacing another: what the last one's rows stood for is forgotten (its
        // own is set after this, by whoever opens it).
        self.clipboard_list = None;
        self.history = None;
        if let Some((palette, _)) = &self.palette {
            if palette.read(cx).kind() == kind {
                return self.close_palette(window, cx);
            }
            self.palette = None;
        } else if self.settings_panel.take().is_none() {
            // The palette replaces the Settings window, if it's open.
            self.focus_before_palette = window.focused(cx);
        }
        let active_path = self.active_editor().and_then(|e| e.read(cx).path().map(Path::to_path_buf));
        let options = PaletteOptions {
            kind,
            commands: if matches!(kind, PaletteKind::Quick | PaletteKind::Commands) {
                self.commands(window, cx)
            } else {
                std::mem::take(&mut self.pending_commands)
            },
            roots: self.roots.clone(),
            recent_files: if kind == PaletteKind::Tabs {
                // The open tabs, last used first.
                let mut paths: Vec<PathBuf> = Vec::new();
                let by_use = self.used.iter().filter_map(|id| self.tabs.iter().find(|t| t.editor.entity_id() == *id));
                for tab in by_use.chain(self.tabs.iter()) {
                    if let Some(path) = tab.editor.read(cx).path().map(Path::to_path_buf)
                        && !paths.contains(&path)
                    {
                        paths.push(path);
                    }
                }
                paths
            } else {
                self.recent_files.iter().filter(|p| Some(*p) != active_path.as_ref()).cloned().collect()
            },
            recent_commands: self.recent_commands.clone(),
            line_count: self.active_editor().map(|e| e.read(cx).buffer.len_lines()),
            terminal_open: self.terminal_panel.open.on,
            prose_here: self.active_editor().is_some_and(|e| e.read(cx).is_prose()),
            language_here: self.active_language(cx),
            title,
            locations,
            branches: std::mem::take(&mut self.pending_branches),
            tasks: std::mem::take(&mut self.pending_tasks),
            projects: std::mem::take(&mut self.pending_projects),
            for_this_file: (kind == PaletteKind::Quick).then(|| self.for_this_file(cx)).flatten(),
        };
        let palette = cx.new(|cx| Palette::new(options, cx));
        let subscription = cx.subscribe_in(&palette, window, |this, palette, event, window, cx| match event {
            PaletteEvent::Dismissed => this.close_palette(window, cx),
            PaletteEvent::SwitchBranch(branch) => {
                let branch = branch.clone();
                this.close_palette(window, cx);
                this.change_branch(Ok(branch), window, cx);
            }
            PaletteEvent::SearchSettings(query) => {
                let query = query.clone();
                this.close_palette(window, cx);
                this.open_settings_at(None, window, cx);
                if let Some((panel, _)) = &this.settings_panel {
                    panel.update(cx, |panel, cx| panel.search_for(&query, cx));
                }
            }
            PaletteEvent::ServerChosen(host) => {
                let host = host.clone();
                this.close_palette(window, cx);
                this.connect_to_server(host, window, cx);
            }
            PaletteEvent::PathChosen(purpose, path) => {
                let path = path.clone();
                this.close_palette(window, cx);
                match purpose {
                    PathFor::Folder | PathFor::File => this.open_path(path, window, cx),
                    PathFor::NewWindow => crate::open_project_window(path, None, cx),
                    PathFor::AddFolder => this.add_roots(vec![path], window, cx),
                    PathFor::Program => {
                        this.debug_panel.program = Some(path.clone());
                        this.debug(path, cx);
                    }
                }
            }
            PaletteEvent::OpenProjectInNewWindow(path) => {
                let path = path.clone();
                this.close_palette(window, cx);
                crate::open_project_window(path, None, cx);
            }
            PaletteEvent::OpenProject(path) => {
                let path = path.clone();
                this.close_palette(window, cx);
                this.open_paths(vec![path], window, cx);
            }
            PaletteEvent::RunCommand(command, task) => {
                let (command, task) = (command.clone(), task.clone());
                this.close_palette(window, cx);
                this.run_in_terminal(command, task, window, cx);
            }
            PaletteEvent::CreateBranch(name) => {
                let name = name.clone();
                this.close_palette(window, cx);
                this.change_branch(Err(name), window, cx);
            }
            PaletteEvent::StartTask(text) => {
                let text = text.clone();
                this.close_palette(window, cx);
                this.start_task(text, window, cx);
            }
            PaletteEvent::Ex(text) => {
                let text = text.clone();
                this.close_palette(window, cx);
                this.run_ex(&text, window, cx);
            }
            PaletteEvent::CreateFile(path) => {
                let path = path.clone();
                this.close_palette(window, cx);
                this.open_new_file(path, window, cx);
            }
            PaletteEvent::OpenFile(path) => {
                let path = path.clone();
                let compare_from = this.compare_from.take();
                this.close_palette(window, cx);
                match compare_from {
                    Some(editor) => this.compare_with_file(&editor, &path, cx),
                    None => this.open_file(path, window, cx),
                }
            }
            PaletteEvent::OpenLocation(path, position) => {
                let (path, position) = (path.clone(), *position);
                // Going there: no going back to the view before the preview.
                this.view_before_preview = None;
                // What the list was, before closing it forgets.
                let (git_listing, history) = (this.repo.listing, this.history.take());
                let clipboard = this.clipboard_list.take();
                this.close_palette(window, cx);
                // A copy picked: on the clipboard again, and pasted where the caret is.
                if let Some(item) = clipboard.and_then(|list| list.get(position.line as usize).cloned()) {
                    crate::system_clipboard::write(cx, item);
                    if let Some(editor) = this.active_editor().cloned() {
                        window.focus(&editor.focus_handle(cx));
                        window.dispatch_action(Box::new(crate::editor::Paste), cx);
                    }
                    return;
                }
                if let Some((file, past)) = history
                    && let Some(version) = past.get(position.line as usize)
                {
                    return match version {
                        Past::Commit(commit) => this.compare_with(&file, commit.clone(), window, cx),
                        Past::Saved(saved) => this.compare_with_version(&file, saved, window, cx),
                    };
                }
                if this.review_file(&path, window, cx) {
                    return;
                }
                if git_listing && this.review_git_file(&path, window, cx) {
                    return;
                }
                this.go_to(path, lsp_types::Range { start: position, end: position }, window, cx);
            }
            PaletteEvent::Preview(path, position) => {
                // Copies aren't places in a file.
                if this.clipboard_list.is_some() {
                    return;
                }
                if let Some(editor) = this
                    .active_editor()
                    .filter(|e| e.read(cx).path() == Some(path.as_path()) || e.read(cx).path().is_none())
                {
                    let range = lsp_types::Range { start: *position, end: *position };
                    editor.update(cx, |editor, cx| editor.preview_lsp_range(range, cx));
                }
            }
            PaletteEvent::SymbolsHere(typed) => {
                let typed = typed.clone();
                this.go_to_symbol(&GoToSymbol, window, cx);
                if let Some((palette, _)) = &this.palette
                    && palette.read(cx).kind() == PaletteKind::Locations
                {
                    palette.update(cx, |palette, cx| palette.set_query(&typed, cx));
                }
            }
            PaletteEvent::GoToLine(line) => {
                let line = *line;
                this.close_palette(window, cx);
                let here = this.here(cx);
                this.remember_place(here);
                if let Some(editor) = this.active_editor().cloned() {
                    editor.update(cx, |editor, cx| editor.go_to_line(line, cx));
                    // The keys go where the caret went (not back to a list that had them).
                    window.focus(&editor.focus_handle(cx));
                }
            }
            PaletteEvent::Run(action) => {
                let action = action.boxed_clone();
                this.remember_command(action.name());
                this.close_palette(window, cx);
                // Run once focus is back where it was, so editor commands reach the editor.
                window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
            }
            PaletteEvent::Apply(action) => {
                // A quick setting: change it and stay in the palette to see the effect.
                let action = action.boxed_clone();
                let palette = palette.clone();
                let workspace = cx.entity();
                window.defer(cx, move |window, cx| {
                    window.dispatch_action(action, cx);
                    // Opening the terminal takes focus; give it back to the palette.
                    window.focus(&palette.focus_handle(cx));
                    let open = workspace.read(cx).terminal_panel.open.on;
                    palette.update(cx, |palette, cx| palette.set_terminal_open(open, cx));
                });
            }
        });
        window.focus(&palette.focus_handle(cx));
        self.palette = Some((palette, subscription));
        cx.notify();
    }

    fn remember_command(&mut self, name: &'static str) {
        self.recent_commands.retain(|n| *n != name);
        self.recent_commands.insert(0, name);
        self.recent_commands.truncate(20);
    }

    /// The ≡ button off the Mac (the menu bar's place): every command, listed.
    pub(super) fn show_features(&mut self, _: &ShowFeatures, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteKind::Features, window, cx);
    }

    /// What can be done with the open file, best first, for ⌘K with nothing typed: its
    /// preview, its tests, its language's tools, its changes.
    fn for_this_file(&self, cx: &App) -> Option<(String, Vec<&'static str>)> {
        let editor = self.active_editor()?.read(cx);
        let path = editor.path()?;
        let name = path.file_name()?.to_string_lossy().to_string();
        let mut actions = Vec::new();
        if crate::editor::is_web_page(path) {
            actions.push("workspace::PreviewInBrowser");
        }
        if editor.has_preview() {
            actions.push("markdown_preview::ToggleMarkdownPreview");
        }
        if editor.is_markdown() {
            actions.push("workspace::OpenPreviewToTheSide");
        }
        // (A Rust file only when it has tests in it.)
        let rust = path.extension().is_some_and(|x| x == "rs");
        let small = editor.buffer.len_chars() < 400_000;
        if crate::test_at::may_hold_tests(path) && (!rust || (small && editor.buffer.to_string().contains("#[test]"))) {
            actions.extend(["workspace::RunTestAtCursor", "workspace::RunTestsInFile"]);
        }
        actions.push("workspace::ShowOutline");
        if editor.has_language_server(cx) {
            actions.extend(["workspace::GoToSymbol", "editor::FormatDocument"]);
        }
        if self.repo.branch.is_some() {
            actions.extend(["workspace::CompareWithSaved", "workspace::FileHistory"]);
        }
        Some((name, actions))
    }

    pub(super) fn show_all_commands(&mut self, _: &ShowAllCommands, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteKind::Commands, window, cx);
    }

    pub(super) fn show_commands(&mut self, _: &ShowCommands, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteKind::Quick, window, cx);
    }

    /// ⌘K with something already typed: the status bar's indentation opens on "indent".
    pub(super) fn show_commands_for(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
        }
        self.open_palette(PaletteKind::Quick, window, cx);
        if let Some((palette, _)) = &self.palette {
            palette.update(cx, |palette, cx| palette.set_query(query, cx));
        }
    }

    pub(super) fn ask_ai(&mut self, _: &AskAi, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor() {
            editor.update(cx, |editor, cx| editor.ask_inline(window, cx));
        }
    }

    pub(super) fn toggle_ai(&mut self, _: &ToggleAi, _: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.ai.enabled = !s.ai.enabled);
        let ai = &cx.global::<Settings>().ai;
        if ai.enabled && ai.provider == ProviderId::Off {
            let keys = crate::palette::shortcut(&OpenSettings, cx).map(|k| format!(" ({k})")).unwrap_or_default();
            self.show_notice(
                crate::i18n::t_with(
                    "AI is on. Choose where answers come from in Settings → AI{keys}.",
                    &[("keys", &keys.to_string())],
                ),
                cx,
            );
        }
    }

    /// ⌘K's way in while AI is off (its switch hidden then): on, and with no provider yet,
    /// Settings → AI to choose one.
    pub(super) fn turn_on_ai(&mut self, _: &TurnOnAi, window: &mut Window, cx: &mut Context<Self>) {
        settings::update(cx, |s| s.ai.enabled = true);
        if cx.global::<Settings>().ai.provider == ProviderId::Off {
            return self.open_settings_at(Some(Section::Ai), window, cx);
        }
        self.show_notice("AI is on.".into(), cx);
    }

    pub(super) fn toggle_palette(&mut self, _: &TogglePalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(PaletteKind::Files, window, cx);
    }

    pub(super) fn go_to_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_editor().is_none() {
            return self.show_notice("Open a file to go to one of its lines.".into(), cx);
        }
        self.open_palette(PaletteKind::Line, window, cx);
    }

    /// Closes whichever floating layer is open (the palette or the Settings window)
    /// and puts focus back where it was.
    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.repo.listing = false;
        self.history = None;
        self.clipboard_list = None;
        // Leaving a symbol list without choosing: the view goes back to where it was.
        if let Some((editor, (line, column, top))) = self.view_before_preview.take() {
            editor.update(cx, |editor, cx| editor.restore_view(line, column, top, cx));
        }
        self.palette = None;
        self.settings_panel = None;
        self.compare_from = None;
        let fallback = self.active_editor().map(|e| e.focus_handle(cx)).unwrap_or(self.focus_handle.clone());
        window.focus(&self.focus_before_palette.take().unwrap_or(fallback));
        cx.notify();
    }

    /// Brings the window in line with settings after they change.
    pub(super) fn apply_settings(&mut self, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().clone();
        self.tree.update(cx, |tree, cx| tree.set_hidden(&settings.hidden_paths(), cx));
        self.sidebar.set(settings.sidebar_visible, SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        if !settings.fade_bars_while_typing {
            self.chrome.set(true, FADE_IN, FADE_OUT);
        }
        for tab in &self.tabs {
            tab.editor.update(cx, |editor, cx| {
                editor.set_text_size(gpui::px(settings.font_size), settings.line_spacing.factor(), cx);
                // Wrapping on or off moves everything: keep the caret in view.
                editor.autoscroll = true;
                cx.notify();
            });
        }
        menus::set(cx);
        cx.notify();
    }

    /// What project search starts with: the selection, or with nothing selected and nothing
    /// typed yet, the latest search in any file.
    pub(super) fn project_search_text(&self, cx: &App) -> Option<String> {
        let selected =
            self.active_editor().map(|e| e.read(cx).selected_text()).filter(|t| !t.is_empty() && !t.contains('\n'));
        selected.or_else(|| {
            (!self.project_search.read(cx).has_query(cx)).then(|| crate::find_bar::latest_search(cx)).flatten()
        })
    }

    /// Every TODO, FIXME, HACK and XXX in the project, in project search.
    pub(super) fn find_todos(&mut self, _: &FindTodos, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_search.set(true, SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        settings::update(cx, |s| s.sidebar_visible = true);
        let query = crate::project_search::todo_query();
        self.project_search.update(cx, |search, cx| search.search_for(query, window, cx));
        cx.notify();
    }

    /// Bookmarks…: the lines bookmarked in every open file, to go to.
    pub(super) fn show_bookmarks(&mut self, _: &ShowBookmarks, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows: Vec<crate::palette::Location> = Vec::new();
        for tab in &self.tabs {
            let editor = tab.editor.read(cx);
            let Some(path) = editor.path() else { continue };
            // A file open on both sides is listed once.
            if rows.iter().any(|r| r.path == path) {
                continue;
            }
            rows.extend(editor.bookmarks.iter().map(|&line| crate::palette::Location {
                path: path.to_path_buf(),
                position: lsp_types::Position::new(line as u32, 0),
                text: editor.buffer.line_text(line).trim().to_string(),
                kind: crate::palette::LocationKind::Reference,
            }));
        }
        rows.sort_by(|a, b| (&a.path, a.position.line).cmp(&(&b.path, b.position.line)));
        if rows.is_empty() {
            let mark = ui::keys(&crate::editor::ToggleBookmark, "⌘F2", cx);
            self.show_notice(
                crate::i18n::t_with(
                    "No bookmarks yet: {mark} marks the cursor's line.",
                    &[("mark", &mark.to_string())],
                ),
                cx,
            );
            return;
        }
        self.open_locations("Bookmarks".into(), rows, window, cx);
    }

    /// Edit Snippets…: the snippets file for the current file's language, made with a short
    /// how-to the first time.
    pub(super) fn edit_snippets(&mut self, _: &EditSnippets, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.active_editor().map(|e| e.read(cx));
        let (id, name) = match editor.and_then(|e| e.path().map(|p| (p, e.language()))) {
            Some((path, language)) => {
                let name = language.map(|l| l.name);
                (crate::snippets::language_id(name, path), name.unwrap_or("plain text"))
            }
            None => ("plaintext", "plain text"),
        };
        let Some(folder) = crate::snippets::folder() else { return };
        let file = folder.join(format!("{id}.json"));
        if !file.exists() {
            let made =
                std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, crate::snippets::new_file(name)));
            if let Err(error) = made {
                return self.show_notice(
                    crate::i18n::t_with(
                        "Couldn't make {0}: {error}",
                        &[("0", &(file.display()).to_string()), ("error", &error.to_string())],
                    ),
                    cx,
                );
            }
        }
        self.open_file(file, window, cx);
    }

    /// Project search, in folder `dir` only (from the files' menu).
    pub(super) fn find_in_folder(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.roots.root_for(dir).to_path_buf();
        let inside = dir.strip_prefix(&root).unwrap_or(dir).to_string_lossy().replace('\\', "/");
        // (Several folders: the folder's name first, so only it is searched.)
        let folder = match self.roots.several() {
            true if inside.is_empty() => crate::roots::ProjectRoots::name(&root),
            true => format!("{}/{inside}", crate::roots::ProjectRoots::name(&root)),
            false => inside,
        };
        self.sidebar_search.set(true, SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        settings::update(cx, |s| s.sidebar_visible = true);
        self.project_search.update(cx, |search, cx| search.search_in_folder(&folder, window, cx));
        cx.notify();
    }

    pub(super) fn search_project(&mut self, _: &SearchProject, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.project_search_text(cx);
        self.sidebar_search.set(true, SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        settings::update(cx, |s| s.sidebar_visible = true);
        self.project_search.update(cx, |search, cx| search.focus(selected, window, cx));
        cx.notify();
    }

    /// ⌘⇧H: project search with its replace field open.
    pub(super) fn replace_in_project(&mut self, _: &ReplaceInProject, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.project_search_text(cx);
        self.sidebar_search.set(true, SIDEBAR_SLIDE, SIDEBAR_SLIDE);
        settings::update(cx, |s| s.sidebar_visible = true);
        self.project_search.update(cx, |search, cx| search.show_replace(selected, window, cx));
        cx.notify();
    }

    /// Tells project search about a tab's unsaved text (or that it's saved now).
    pub(super) fn share_unsaved(&self, editor: &Entity<Editor>, cx: &mut Context<Self>) {
        let editor = editor.read(cx);
        let Some(path) = editor.path().map(Path::to_path_buf) else { return };
        // (A notebook's always: its cells are what's searched and replaced in, not its JSON.)
        let text = (editor.buffer.is_dirty() || editor.notebook.is_some()).then(|| editor.buffer.rope().clone());
        let unsaved = &mut cx.default_global::<crate::project_search::UnsavedFiles>().0;
        match text {
            Some(text) => unsaved.insert(path, text),
            None => unsaved.remove(&path),
        };
    }

    /// Replaces a search's matches across files. Files open in a tab change in their
    /// editor (one undo step each, saved when you save); the others are written on disk.
    pub(super) fn replace_in_files(
        &mut self,
        query: &crate::search::SearchQuery,
        replacement: &str,
        targets: &[(PathBuf, Option<Vec<usize>>)],
        cx: &mut Context<Self>,
    ) {
        let (mut replaced, mut files, mut failed) = (0, 0, Vec::new());
        for (path, line) in targets {
            let open =
                self.tabs.iter().find(|t| t.editor.read(cx).path() == Some(path.as_path())).map(|t| t.editor.clone());
            match open {
                Some(editor) => {
                    let count = editor.update(cx, |editor, cx| {
                        let text = editor.buffer.to_string();
                        let rope = editor.buffer.rope().clone();
                        let edits: Vec<_> =
                            crate::project_search::replacements(&text, query, replacement, line.as_deref())
                                .into_iter()
                                .map(|(r, new)| (rope.byte_to_char(r.start)..rope.byte_to_char(r.end), new))
                                .collect();
                        let count = edits.len();
                        editor.apply_char_edits(edits, cx);
                        count
                    });
                    // Before the search runs again, so it sees the new text.
                    self.share_unsaved(&editor, cx);
                    replaced += count;
                    files += (count > 0) as usize;
                }
                None => {
                    // Not one that would come back changed where nothing was replaced.
                    let Ok((text, encoding)) = crate::encoding::read_whole(path) else {
                        failed.push(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                        continue;
                    };
                    // A notebook: replaced in its cells (as searched), written back into its JSON.
                    let json = text.clone();
                    let text = crate::notebook::cells_of_file(path, text);
                    let notebook = text != json;
                    let edits = crate::project_search::replacements(&text, query, replacement, line.as_deref());
                    if edits.is_empty() {
                        continue;
                    }
                    let mut new = text.clone();
                    for (range, with) in edits.iter().rev() {
                        new.replace_range(range.clone(), with);
                    }
                    let new = match notebook {
                        true => match crate::notebook::with_cells(&json, &new) {
                            Some(new) => new,
                            None => {
                                failed.push(
                                    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                                );
                                continue;
                            }
                        },
                        false => new,
                    };
                    // Written back in its own encoding; one that can't hold the new text fails.
                    let written = crate::encoding::encode(&new, encoding)
                        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))
                        .and_then(|bytes| crate::fs_ops::write_file(path, &bytes));
                    match written {
                        Ok(()) => {
                            replaced += edits.len();
                            files += 1;
                        }
                        Err(_) => {
                            failed.push(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
                        }
                    }
                }
            }
        }
        let matches = if replaced == 1 {
            "1 match".to_string()
        } else {
            crate::i18n::t_with("{replaced} matches", &[("replaced", &replaced.to_string())])
        };
        let files = if files == 1 {
            "1 file".to_string()
        } else {
            crate::i18n::t_with("{files} files", &[("files", &files.to_string())])
        };
        let mut message = crate::i18n::t_with(
            "Replaced {matches} in {files}",
            &[("matches", &matches.to_string()), ("files", &files.to_string())],
        );
        if !failed.is_empty() {
            message.push_str(&format!(". Couldn't write {}", failed.join(", ")));
        }
        self.show_notice(message, cx);
        self.project_search.update(cx, |search, cx| search.refresh(cx));
    }
}
