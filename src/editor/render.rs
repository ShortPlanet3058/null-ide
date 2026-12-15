//! The editor drawn.

use super::*;

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keys_back_after_writing(window, cx);
        if let Some(preview) = &self.preview {
            // A PDF: its pages.
            if let Some(path) = self.path.clone().filter(|p| crate::pdf_view::is_pdf(p))
                && !matches!(preview, crate::preview::Preview::Unreadable { .. })
            {
                let focus = self.focus_handle.clone();
                let view = self
                    .views
                    .pdf
                    .get_or_insert_with(|| cx.new(|cx| crate::pdf_view::PdfView::new(path, focus, cx)))
                    .clone();
                return view.into_any_element();
            }
            return self.render_preview(preview, cx);
        }
        if let Some(opening) = &self.opening {
            let theme = cx.global::<Theme>();
            let name = self.file_name();
            // (A server's file: its size isn't asked for first.)
            let size = match opening.bytes {
                0 => String::new(),
                bytes => format!(" ({})", crate::preview::file_size(bytes)),
            };
            return div()
                .track_focus(&self.focus_handle)
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted)
                .child(crate::i18n::t_with(
                    "Opening {name}{size}…",
                    &[("name", &name.to_string()), ("size", &size.to_string())],
                ))
                .into_any_element();
        }
        if self.reading && self.is_svg() {
            return self.render_svg(window, cx);
        }
        // Out of the SVG's preview: its drawing's place on the GPU goes.
        if let Some((_, _, Some((image, _)))) = self.views.svg_image.take() {
            window.drop_image(image).ok();
        }
        if self.reading {
            let shown = self.render_reading(cx);
            self.draw_what_was_asked(window, cx);
            return shown;
        }
        // The find bar sits beside the text, not inside the "Editor" key context,
        // so typing in it never triggers editor shortcuts.
        let find_bar = self.finding.bar.clone();
        let mut key_context = KeyContext::new_with_defaults();
        key_context.add("Editor");
        if self.completion.is_some() || self.fix_menu.is_some() {
            key_context.add("showing_completions");
        }
        if self.snippet.is_some() {
            key_context.add("in_snippet");
        }
        self.ai_key_context(&mut key_context);
        self.repeat_key_context(&mut key_context);
        let text = div()
            .key_context(key_context)
            .track_focus(&self.focus_handle)
            // In Markdown, files dropped from the Finder become links where they land.
            .when(self.is_markdown(), |text| {
                text.on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, window, cx| {
                    let at = this.offset_at(window.mouse_position());
                    cx.emit(EditorEvent::FilesDropped { paths: dropped.paths().to_vec(), at });
                }))
            })
            // A file dragged from the files: linked where it lands in Markdown, opened elsewhere.
            .on_drop(cx.listener(|this, dragged: &crate::file_tree::DraggedEntry, window, cx| {
                let paths = dragged.paths();
                if this.is_markdown() {
                    let at = this.offset_at(window.mouse_position());
                    cx.emit(EditorEvent::FilesDropped { paths, at });
                } else {
                    for path in paths.into_iter().filter(|p| p.is_file()) {
                        cx.emit(EditorEvent::GoTo { path, range: Default::default() });
                    }
                }
            }))
            .size_full()
            .cursor(if self.link_word.is_some() || self.git_marks.over_mark {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            })
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::move_word_left))
            .on_action(cx.listener(Self::move_word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::move_line_start))
            .on_action(cx.listener(Self::move_line_end))
            .on_action(cx.listener(Self::select_line_start))
            .on_action(cx.listener(Self::select_line_end))
            .on_action(cx.listener(Self::move_doc_start))
            .on_action(cx.listener(Self::move_doc_end))
            .on_action(cx.listener(Self::select_doc_start))
            .on_action(cx.listener(Self::select_doc_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::backspace_word))
            .on_action(cx.listener(Self::backspace_line))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::paste_as_is))
            .on_action(cx.listener(Self::toggle_task))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::deploy_find))
            .on_action(cx.listener(Self::deploy_replace))
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_previous))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(|this, _: &IndentWithTabs, _, cx| this.set_indent(IndentStyle::Tabs, cx)))
            .on_action(cx.listener(|this, _: &IndentWith2Spaces, _, cx| this.set_indent(IndentStyle::Spaces(2), cx)))
            .on_action(cx.listener(|this, _: &IndentWith4Spaces, _, cx| this.set_indent(IndentStyle::Spaces(4), cx)))
            .on_action(cx.listener(|this, _: &UseLfLineEndings, _, cx| {
                this.set_line_ending(crate::file_style::LineEnding::Lf, cx)
            }))
            .on_action(cx.listener(|this, _: &UseCrlfLineEndings, _, cx| {
                this.set_line_ending(crate::file_style::LineEnding::Crlf, cx)
            }))
            .on_action(cx.listener(|this, _: &UseUtf8Encoding, _, cx| this.use_utf8(cx)))
            .on_action(cx.listener(|this, a: &ReopenWithEncoding, _, cx| this.reopen_with(a.encoding, cx)))
            .on_action(cx.listener(|this, a: &SaveWithEncoding, _, cx| this.set_encoding(a.encoding, cx)))
            .on_action(cx.listener(Self::toggle_markdown_preview))
            .on_action(cx.listener(Self::show_text_menu_at_caret))
            .on_action(cx.listener(Self::review_changes_here))
            .on_action(cx.listener(Self::keep_hunk))
            .on_action(cx.listener(Self::undo_hunk))
            .on_action(cx.listener(Self::fold))
            .on_action(cx.listener(Self::unfold))
            .on_action(cx.listener(Self::fold_all))
            .on_action(cx.listener(Self::fold_level_1))
            .on_action(cx.listener(Self::fold_level_2))
            .on_action(cx.listener(Self::fold_level_3))
            .on_action(cx.listener(Self::unfold_all))
            .on_action(cx.listener(Self::go_to_definition))
            .on_action(cx.listener(Self::expand_macro))
            .on_action(cx.listener(Self::open_documentation))
            .on_action(cx.listener(Self::go_to_parent_module))
            .on_action(cx.listener(Self::open_cargo_toml))
            .on_action(cx.listener(Self::peek_definition))
            .on_action(cx.listener(Self::go_to_type_definition))
            .on_action(cx.listener(Self::go_to_implementation))
            .on_action(cx.listener(Self::show_info))
            .on_action(cx.listener(Self::show_completions))
            .on_action(cx.listener(Self::completion_next))
            .on_action(cx.listener(Self::completion_previous))
            .on_action(cx.listener(Self::confirm_completion))
            .on_action(cx.listener(Self::cancel_completion))
            .on_action(cx.listener(Self::inline_assist))
            .on_action(cx.listener(Self::keep_change_action))
            // (Esc while the AI writes, the keys in the code: see `bind_writing_keys`.)
            .on_action(cx.listener(Self::cancel_prompt))
            .on_action(cx.listener(Self::undo_change_action))
            .on_action(cx.listener(Self::close_note_action))
            .on_action(cx.listener(Self::accept_ghost_action))
            .on_action(cx.listener(Self::rename_symbol))
            .on_action(cx.listener(Self::quick_fix))
            .on_action(cx.listener(Self::toggle_breakpoint))
            .on_action(cx.listener(Self::toggle_bookmark))
            .on_action(cx.listener(Self::add_note))
            .on_action(cx.listener(Self::keep_answer_by_keys))
            .on_action(cx.listener(Self::reply_here))
            .on_action(cx.listener(Self::remove_ai_note_here))
            .on_action(cx.listener(Self::next_bookmark))
            .on_action(cx.listener(Self::previous_bookmark))
            .on_action(cx.listener(Self::expand_selection))
            .on_action(cx.listener(Self::next_placeholder))
            .on_action(cx.listener(Self::previous_placeholder))
            .on_action(cx.listener(Self::end_snippet))
            .on_action(cx.listener(Self::shrink_selection))
            .on_action(cx.listener(Self::go_to_matching_bracket))
            .on_action(cx.listener(Self::newline_below))
            .on_action(cx.listener(Self::newline_above))
            .on_action(cx.listener(Self::use_selection_for_find))
            .on_action(cx.listener(Self::show_callers))
            .on_action(cx.listener(Self::show_callees))
            .on_action(cx.listener(|this, _: &ShowSupertypes, _, cx| this.show_types_around(true, cx)))
            .on_action(cx.listener(|this, _: &ShowSubtypes, _, cx| this.show_types_around(false, cx)))
            .on_action(cx.listener(Self::join_lines))
            .on_action(cx.listener(Self::rewrap))
            .on_action(cx.listener(Self::delete_to_line_end))
            .on_action(cx.listener(Self::center_caret_line))
            .on_action(cx.listener(Self::move_subword_left))
            .on_action(cx.listener(Self::move_subword_right))
            .on_action(cx.listener(Self::select_subword_left))
            .on_action(cx.listener(Self::select_subword_right))
            .on_action(cx.listener(Self::delete_subword_left))
            .on_action(cx.listener(Self::delete_subword_right))
            .on_action(cx.listener(Self::skip_occurrence_action))
            .on_action(cx.listener(Self::jump_to_selection))
            .on_action(cx.listener(Self::yank))
            .on_action(cx.listener(Self::transpose))
            .on_action(cx.listener(Self::open_line))
            .on_action(cx.listener(Self::next_change))
            .on_action(cx.listener(Self::next_conflict))
            .on_action(cx.listener(Self::repeat_edit))
            .on_action(cx.listener(Self::forget_repeat))
            .on_action(cx.listener(Self::previous_conflict))
            .on_action(cx.listener(Self::previous_change))
            .on_action(cx.listener(Self::reverse_lines))
            .on_action(cx.listener(Self::remove_duplicate_lines))
            .on_action(cx.listener(Self::sort_lines))
            .on_action(cx.listener(Self::run_extension_command))
            .on_action(cx.listener(Self::select_to_bracket))
            .on_action(cx.listener(Self::duplicate_selection))
            .on_action(cx.listener(Self::trim_trailing_whitespace))
            .on_action(cx.listener(Self::remove_invisible_characters))
            .on_action(cx.listener(Self::upper_case))
            .on_action(cx.listener(Self::lower_case))
            .on_action(cx.listener(Self::snake_case))
            .on_action(cx.listener(Self::camel_case))
            .on_action(cx.listener(Self::pascal_case))
            .on_action(cx.listener(Self::kebab_case))
            .on_action(cx.listener(Self::title_case))
            .on_action(cx.listener(Self::set_language))
            .on_action(cx.listener(Self::switch_source_header))
            .on_action(cx.listener(Self::increment))
            .on_action(cx.listener(Self::decrement))
            .on_action(cx.listener(Self::increment_by_ten))
            .on_action(cx.listener(Self::decrement_by_ten))
            .on_action(cx.listener(Self::find_references))
            .on_action(cx.listener(Self::format_document))
            .on_action(cx.listener(Self::insert_table_of_contents))
            .on_action(cx.listener(Self::insert_footnote))
            .on_action(cx.listener(Self::format_selection))
            .on_action(cx.listener(Self::accept_ghost_word))
            .on_action(cx.listener(Self::accept_ghost_line))
            .on_action(cx.listener(Self::next_ghost))
            .on_action(cx.listener(Self::previous_ghost))
            .on_action(cx.listener(Self::dismiss_ghost_action))
            .on_action(cx.listener(Self::toggle_block_comment_action))
            .on_action(cx.listener(Self::toggle_comment_action))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::move_line_up))
            .on_action(cx.listener(Self::move_line_down))
            .on_action(cx.listener(Self::duplicate_line_up))
            .on_action(cx.listener(Self::duplicate_line_down))
            .on_action(cx.listener(Self::delete_line))
            .on_action(cx.listener(Self::select_line_action))
            .on_action(cx.listener(Self::add_next_occurrence_action))
            .on_action(cx.listener(Self::add_cursors_to_line_ends))
            .on_action(cx.listener(Self::undo_cursor))
            .on_action(cx.listener(Self::select_all_occurrences_action))
            .on_action(cx.listener(Self::add_cursor_above))
            .on_action(cx.listener(Self::add_cursor_below))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .child(EditorElement::new(cx.entity()));
        let hover = self.render_hover(cx);
        let rename = self.render_rename(cx);
        let completions = self.render_completions(cx);
        let fixes = self.render_fixes(cx);
        let condition = self.render_condition(cx);
        let signature = self.render_signature(cx);
        let ai_blocks = self.render_ai_blocks(cx);
        div()
            .relative()
            .size_full()
            // The AI's rows scroll with the code; clip them to the editor.
            .overflow_hidden()
            .child(text)
            .when_some(find_bar, |editor, bar| editor.child(div().absolute().top(px(8.)).right(px(16.)).child(bar)))
            .children(hover)
            .children(rename)
            .children(completions)
            .children(fixes)
            .children(condition)
            .children(signature)
            .children(ai_blocks)
            .into_any_element()
    }
}
