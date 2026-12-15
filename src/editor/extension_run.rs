//! An extension's command run on the selection, or on the file: its code runs off the
//! window's thread, and what it gives back replaces the text it was given, as one edit
//! (only what changed, so marks and folds elsewhere stay put). Typing meanwhile wins: an
//! answer to text that has changed since is dropped.

use super::{EditKind, Editor, Selection};
use crate::extensions::Takes;
use gpui::{Context, Window};

/// Runs an extension's command (by the extension's id and the command's).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = editor, no_json)]
pub struct RunExtensionCommand {
    pub extension: String,
    pub command: String,
}

impl Editor {
    pub(super) fn run_extension_command(
        &mut self,
        action: &RunExtensionCommand,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.selection.head;
        let Some((extension, command)) = crate::extensions::command(&action.extension, &action.command) else {
            return self.show_notice(at, "That extension's command isn't there any more.".into(), cx);
        };
        if extension.code.is_none() {
            return;
        }
        self.single_cursor();
        let selection = command.takes == Takes::Selection && !self.selection.is_empty();
        let range = if selection { self.selection.range() } else { 0..self.buffer.len_chars() };
        let text = self.buffer.slice(range.clone());
        let file = self.path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        let language = self.language_name();
        let version = self.buffer.version();
        let title = command.title.clone();
        cx.spawn(async move |this, cx| {
            let given = text.clone();
            let answer = cx
                .background_executor()
                .spawn(async move {
                    let request = crate::extensions::code::Request {
                        command: &command.id,
                        text: &given,
                        selection,
                        file: file.as_deref(),
                        language,
                    };
                    match &extension.code {
                        Some(code) => code.run(&request),
                        None => Err("it has no code".into()),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                let at = this.selection.head;
                if this.buffer.version() != version {
                    let message = crate::i18n::t_with(
                        "The file changed while {title} ran: nothing done.",
                        &[("title", &title.to_string())],
                    );
                    return this.show_notice(at, message, cx);
                }
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(e) => {
                        return this.show_notice(
                            at,
                            crate::i18n::t_with(
                                "{title} didn't work: {e}.",
                                &[("title", &title.to_string()), ("e", &e.to_string())],
                            ),
                            cx,
                        );
                    }
                };
                if let Some(error) = answer.error {
                    return this.show_notice(at, format!("{title}: {error}"), cx);
                }
                match answer.text {
                    Some(new) if new != text => this.replace_changed(range, &text, &new, selection, cx),
                    Some(_) if answer.message.is_none() => this.show_notice(at, "Nothing to change.".into(), cx),
                    _ => {}
                }
                if let Some(message) = answer.message {
                    this.show_notice(this.selection.head, message, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// `old` (the text in `range`) made `new`: only the part that differs replaced. The new
    /// text stays selected when it was a selection; otherwise the caret keeps its line and
    /// column.
    fn replace_changed(
        &mut self,
        range: std::ops::Range<usize>,
        old: &str,
        new: &str,
        select: bool,
        cx: &mut Context<Self>,
    ) {
        let prefix = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
        let (old_len, new_len) = (old.chars().count(), new.chars().count());
        let suffix = old
            .chars()
            .rev()
            .zip(new.chars().rev())
            .take_while(|(a, b)| a == b)
            .count()
            .min(old_len - prefix)
            .min(new_len - prefix);
        let middle: String = new.chars().skip(prefix).take(new_len - prefix - suffix).collect();
        let (line, column) = self.buffer.point(self.selection.head);
        let start = range.start;
        self.edit(start + prefix..start + old_len - suffix, &middle, EditKind::Other, cx);
        self.selection = if select {
            Selection { anchor: start, head: start + new_len }
        } else {
            let line = line.min(self.buffer.len_lines().saturating_sub(1));
            Selection::caret(self.buffer.offset(line, column.min(self.buffer.line_len(line))))
        };
        self.touch(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;
    use crate::fonts::Fonts;
    use crate::settings::Settings;
    use crate::theme::Theme;
    use gpui::TestAppContext;
    use std::path::{Path, PathBuf};

    /// Encode (extensions/encode) run from ⌘K's action: the selection replaced and
    /// still selected, undone in one step.
    #[gpui::test]
    fn an_extension_s_command_replaces_the_selection(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Settings::default());
            cx.set_global(Theme::oled());
            cx.set_global(Fonts { code: "Menlo".into(), ui: "Helvetica".into() });
            crate::keymap::register(crate::keymap::Keymap::Null, cx);
        });
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions/encode");
        crate::extensions::use_for_test(vec![crate::extensions::read(&dir).unwrap()]);
        let text = "say hello there\n";
        let (e, cx) =
            cx.add_window_view(|_, cx| Editor::new(Buffer::from_text(text), Some(PathBuf::from("a.txt")), cx));
        e.update_in(cx, |e, window, _| {
            window.focus(&e.focus_handle);
            e.selection = Selection { anchor: 4, head: 9 };
        });
        let run = RunExtensionCommand { extension: "encode".into(), command: "base64-encode".into() };
        cx.dispatch_action(run);
        cx.run_until_parked();
        e.update(cx, |e, _| {
            assert_eq!(e.buffer.to_string(), "say aGVsbG8= there\n");
            assert_eq!(e.selection.range(), 4..12);
        });
        cx.simulate_keystrokes("secondary-z");
        e.update(cx, |e, _| assert_eq!(e.buffer.to_string(), text));
    }
}
