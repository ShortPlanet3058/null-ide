//! Editor: how text is typed, shown and saved.

use super::*;

impl SettingsPanel {
    pub(super) fn editor(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        let theme = cx.global::<Theme>().clone();
        let mut rows = vec![
            Self::heading("Text", &theme),
            Self::row(
                "Wrap long lines",
                Some(&crate::i18n::t_with(
                    "Fit lines to the window instead of scrolling sideways{0}",
                    &[("0", &(keys_line(";", &[&crate::menus::ToggleWordWrap], cx)).to_string())],
                )),
                Self::toggle("wrap", s.word_wrap, &theme, cx, |s| s.word_wrap = !s.word_wrap),
                &theme,
            ),
            Self::row(
                "Wrap Markdown and text",
                Some(if cfg!(target_os = "macos") {
                    "Paragraphs fit the window, whatever code does; ⌃⌥Z in one of these files switches this"
                } else {
                    "Paragraphs fit the window, whatever code does; Alt+Z in one of these files switches this"
                }),
                Self::toggle("wrap-prose", s.wrap_prose, &theme, cx, |s| s.wrap_prose = !s.wrap_prose),
                &theme,
            ),
            Self::row(
                "Wrap at the line guide",
                Some("Where the project sets a line length (.editorconfig, rustfmt…), wrapped lines break there"),
                Self::toggle("wrap-guide", s.wrap_at_guide, &theme, cx, |s| s.wrap_at_guide = !s.wrap_at_guide),
                &theme,
            ),
            Self::row(
                "Indentation",
                Some("For new files and files without indentation yet; .editorconfig wins"),
                {
                    use crate::file_style::Indent;
                    Self::choices(
                        "indent",
                        vec![
                            (Indent::Spaces(2), Indent::Spaces(2).label()),
                            (Indent::Spaces(4), Indent::Spaces(4).label()),
                            (Indent::Tabs, Indent::Tabs.label()),
                        ],
                        s.default_indent(),
                        &theme,
                        cx,
                        |_, indent, cx| {
                            settings::update(cx, |s| match indent {
                                Indent::Tabs => s.indent_with_tabs = true,
                                Indent::Spaces(n) => {
                                    s.indent_with_tabs = false;
                                    s.indent_size = n;
                                }
                            })
                        },
                    )
                },
                &theme,
            ),
            Self::row(
                "Close brackets and quotes",
                Some("Typing ( [ { or a quote types its partner too, and surrounds what's selected"),
                Self::toggle("auto-close", s.auto_close, &theme, cx, |s| s.auto_close = !s.auto_close),
                &theme,
            ),
            Self::row(
                "Format on paste",
                Some("Pasted code tidied by its language server, where it can do part of a file (clangd, TypeScript…)"),
                Self::toggle("format-on-paste", s.format_on_paste, &theme, cx, |s| {
                    s.format_on_paste = !s.format_on_paste
                }),
                &theme,
            ),
            Self::heading("Cursor", &theme),
            Self::row(
                "Smooth caret and scrolling",
                Some("The cursor glides to where it goes and the text eases when it scrolls; off, both jump"),
                Self::toggle("smooth-motion", s.smooth_motion, &theme, cx, |s| s.smooth_motion = !s.smooth_motion),
                &theme,
            ),
            Self::row(
                "Blinking cursor",
                Some("Blinks for a while after you stop typing, then stays lit"),
                Self::toggle("caret-blink", s.caret_blink, &theme, cx, |s| s.caret_blink = !s.caret_blink),
                &theme,
            ),
            Self::row(
                "Cursor",
                Some("A thin bar between characters, a block over one, or a line under it"),
                {
                    use crate::settings::CaretShape;
                    Self::choices(
                        "caret-shape",
                        vec![
                            (CaretShape::Bar, "Bar".into()),
                            (CaretShape::Block, "Block".into()),
                            (CaretShape::Underline, "Underline".into()),
                        ],
                        s.caret,
                        &theme,
                        cx,
                        |_, shape, cx| settings::update(cx, |s| s.caret = shape),
                    )
                },
                &theme,
            ),
            Self::row(
                "Typewriter scrolling",
                Some("Keeps the line you're writing in the middle of the window"),
                Self::toggle("typewriter", s.typewriter, &theme, cx, |s| s.typewriter = !s.typewriter),
                &theme,
            ),
            Self::heading("Writing", &theme),
            Self::row(
                "Dim other paragraphs",
                Some("In Markdown and text, the paragraph you're writing stands out"),
                Self::toggle("dim-paragraphs", s.dim_paragraphs, &theme, cx, |s| s.dim_paragraphs = !s.dim_paragraphs),
                &theme,
            ),
            Self::row(
                "Smart quotes and dashes",
                Some(if cfg!(target_os = "macos") {
                    "In Markdown and text, \"quotes\" curl as set on the Mac and -- becomes —; never in code"
                } else {
                    "In Markdown and text, \"quotes\" become curly “ ” and -- becomes —; never in code"
                }),
                Self::toggle("smart-punctuation", s.smart_punctuation, &theme, cx, |s| {
                    s.smart_punctuation = !s.smart_punctuation
                }),
                &theme,
            ),
        ];
        // (On Linux, only with dictionaries to read.)
        if crate::spell::available() {
            rows.extend([
                Self::row(
                    "Spelling",
                    Some(&crate::i18n::t_with(
                        "Marks misspelled words in Markdown and text; {0} on one offers corrections",
                        &[("0", &(ui::keys(&crate::editor::QuickFix, "⌘.", cx)).to_string())],
                    )),
                    Self::toggle("spell-check", s.spell_check, &theme, cx, |s| s.spell_check = !s.spell_check),
                    &theme,
                ),
                Self::row(
                    "Spelling in comments",
                    Some("Code's comments are checked too"),
                    Self::toggle("spell-check-comments", s.spell_check_comments, &theme, cx, |s| {
                        s.spell_check_comments = !s.spell_check_comments
                    }),
                    &theme,
                ),
            ]);
        }
        rows.extend([
            Self::heading("Guides", &theme),
            Self::row(
                "Indent guides",
                Some("Faint lines down the indentation, to see what's inside what"),
                Self::toggle("indent-guides", s.indent_guides, &theme, cx, |s| s.indent_guides = !s.indent_guides),
                &theme,
            ),
            Self::row(
                "Line-length guide",
                Some(
                    "A faint line at the length the project keeps to: .editorconfig, rustfmt, Prettier, Black or Ruff",
                ),
                Self::toggle("line-guide", s.line_guide, &theme, cx, |s| s.line_guide = !s.line_guide),
                &theme,
            ),
            Self::row(
                "Coloured bracket pairs",
                Some("Each bracket pair gets its own colour, by depth"),
                Self::toggle("bracket-colours", s.bracket_colours, &theme, cx, |s| {
                    s.bracket_colours = !s.bracket_colours
                }),
                &theme,
            ),
            Self::row(
                "Sticky scroll",
                Some("Inside a long function or block, its first line stays at the top"),
                Self::toggle("sticky-scroll", s.sticky_scroll, &theme, cx, |s| s.sticky_scroll = !s.sticky_scroll),
                &theme,
            ),
            Self::row(
                "Other uses of a name",
                Some(
                    "With the cursor on a name, its other uses in the file get a soft tint, and so does selected text",
                ),
                Self::toggle("symbol-marks", s.symbol_marks, &theme, cx, |s| s.symbol_marks = !s.symbol_marks),
                &theme,
            ),
            Self::heading("In the code", &theme),
            Self::row(
                "Problems at line ends",
                Some("Each line's error or warning written after it, faintly; when off, only on the cursor's line"),
                Self::toggle("problems-at-line-ends", s.problems_at_line_ends, &theme, cx, |s| {
                    s.problems_at_line_ends = !s.problems_at_line_ends
                }),
                &theme,
            ),
            Self::row(
                "Who changed the line",
                Some("At the end of the cursor's line, faintly: who last changed it, when, and why; from git"),
                Self::toggle("line-blame", s.line_blame, &theme, cx, |s| s.line_blame = !s.line_blame),
                &theme,
            ),
            Self::row(
                "Type hints",
                Some("Types and parameter names inside the code, faintly, from the language server"),
                Self::toggle("inlay-hints", s.inlay_hints, &theme, cx, |s| s.inlay_hints = !s.inlay_hints),
                &theme,
            ),
            Self::row(
                "References and run links",
                Some("At the end of the cursor's line: how often a name is used, ▶ to run a test"),
                Self::toggle("code-lens", s.code_lens, &theme, cx, |s| s.code_lens = !s.code_lens),
                &theme,
            ),
            Self::row(
                "Suggestions while typing",
                Some(&crate::i18n::t_with(
                    "From the language server; {0} asks for them either way",
                    &[("0", &(key(&crate::editor::ShowCompletions, cx)).to_string())],
                )),
                Self::toggle("autocomplete", s.autocomplete, &theme, cx, |s| s.autocomplete = !s.autocomplete),
                &theme,
            ),
            Self::heading("Saving", &theme),
            Self::row(
                "Save automatically",
                Some(&crate::i18n::t_with(
                    "Files with a name save by themselves (leaving one: another tab, the terminal, another app); {0} still formats first when that's on",
                    &[("0", &(ui::keys(&crate::editor::Save, "⌘S", cx)).to_string())],
                )),
                {
                    use crate::settings::AutoSave;
                    Self::choices(
                        "auto-save",
                        vec![
                            (AutoSave::Off, "Off".into()),
                            (AutoSave::AfterPause, "After a pause".into()),
                            (AutoSave::WhenLeaving, "When leaving the file".into()),
                        ],
                        s.auto_save,
                        &theme,
                        cx,
                        |_, mode, cx| settings::update(cx, |s| s.auto_save = mode),
                    )
                },
                &theme,
            ),
            Self::row(
                "Format on save",
                Some(&crate::i18n::t_with(
                    "Tidies the file with its language server when saving; {0} formats any time",
                    &[("0", &(key(&crate::editor::FormatDocument, cx)).to_string())],
                )),
                Self::toggle("format-on-save", s.format_on_save, &theme, cx, |s| s.format_on_save = !s.format_on_save),
                &theme,
            ),
            Self::row(
                "Organise imports on save",
                Some("Sorts the imports and takes out the unused ones, as the language server does, when saving"),
                Self::toggle("organize-on-save", s.organize_imports_on_save, &theme, cx, |s| {
                    s.organize_imports_on_save = !s.organize_imports_on_save
                }),
                &theme,
            ),
            Self::row(
                "Keep unsaved changes when quitting",
                Some("Quitting doesn't ask: what isn't saved comes back, still unsaved, next time"),
                Self::toggle("keep-unsaved", s.keep_unsaved, &theme, cx, |s| s.keep_unsaved = !s.keep_unsaved),
                &theme,
            ),
        ]);
        rows
    }
}
