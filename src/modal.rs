//! Null's questions in a dialog ("Save changes?"). On Windows the window behind GPUI's
//! dialog was seen taking keys: it's disabled here until the question is answered, as
//! Windows' own modal dialogs do (and enabled again even when the answer isn't waited for).
//! Elsewhere it's the platform's dialog as it is.

use gpui::{App, PromptButton, PromptLevel, Window};
use std::future::Future;

/// `window.prompt`, with the window kept from taking input while it's open (Windows).
pub fn ask<T>(
    window: &mut Window,
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    answers: &[T],
    cx: &mut App,
) -> impl Future<Output = Result<usize, futures::channel::oneshot::Canceled>> + use<T>
where
    T: Clone + Into<PromptButton>,
{
    #[cfg(all(windows, not(test)))]
    let held = windows::Held::new(window);
    let (message, detail, answers) = translated(message, detail, answers, &|text| crate::i18n::t(text.to_string()));
    let answer = window.prompt(level, &message, detail.as_deref(), &answers, cx);
    async move {
        let answered = answer.await;
        #[cfg(all(windows, not(test)))]
        drop(held);
        answered
    }
}

/// The question, what it says under it and its buttons, in the interface's language (each
/// button keeps its kind: the one Esc presses stays the one Esc presses).
fn translated<T: Clone + Into<PromptButton>>(
    message: &str,
    detail: Option<&str>,
    answers: &[T],
    t: &dyn Fn(&str) -> gpui::SharedString,
) -> (String, Option<String>, Vec<PromptButton>) {
    let answers = answers
        .iter()
        .map(|a| match a.clone().into() {
            PromptButton::Ok(label) => PromptButton::Ok(t(&label)),
            PromptButton::Cancel(label) => PromptButton::Cancel(t(&label)),
            PromptButton::Other(label) => PromptButton::Other(t(&label)),
        })
        .collect();
    (t(message).to_string(), detail.map(|d| t(d).to_string()), answers)
}

// (Not in tests: GPUI's test windows have no handle to give.)
#[cfg(all(windows, not(test)))]
mod windows {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnableWindow(hwnd: isize, enable: i32) -> i32;
    }

    /// Dialogs open over each window: it's enabled again when the last one closes.
    static OPEN: Mutex<Option<HashMap<isize, usize>>> = Mutex::new(None);

    /// A window disabled while a dialog is over it; enabled again when dropped.
    pub struct Held(Option<isize>);

    impl Held {
        pub fn new(window: &gpui::Window) -> Self {
            let hwnd = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
                _ => return Held(None),
            };
            if let Ok(mut open) = OPEN.lock() {
                let count = open.get_or_insert_with(HashMap::new).entry(hwnd).or_insert(0);
                *count += 1;
            }
            // SAFETY: a window handle GPUI gave for a window that's open; no pointers.
            unsafe { EnableWindow(hwnd, 0) };
            Held(Some(hwnd))
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            let Some(hwnd) = self.0 else { return };
            let last = OPEN.lock().ok().and_then(|mut open| {
                let count = open.as_mut()?.get_mut(&hwnd)?;
                *count -= 1;
                Some(*count == 0)
            });
            if last != Some(false) {
                // SAFETY: as above; a closed window's handle is simply refused.
                unsafe { EnableWindow(hwnd, 1) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_asked_in_the_interface_s_language() {
        let french = |text: &str| -> gpui::SharedString {
            match text {
                "Delete it?" => "Le supprimer\u{a0}?",
                "It's gone for good." => "Il disparaît pour de bon.",
                "Delete" => "Supprimer",
                "Cancel" => "Annuler",
                other => return other.to_string().into(),
            }
            .into()
        };
        let (message, detail, answers) =
            translated("Delete it?", Some("It's gone for good."), &["Delete", "Keep", "Cancel"], &french);
        assert_eq!(message, "Le supprimer\u{a0}?");
        assert_eq!(detail.as_deref(), Some("Il disparaît pour de bon."));
        let labels: Vec<&str> = answers.iter().map(|a| a.label().as_ref()).collect();
        assert_eq!(labels, ["Supprimer", "Keep", "Annuler"]);
        // Esc still presses the one that cancels.
        assert!(matches!(answers[2], PromptButton::Cancel(_)));
    }
}
