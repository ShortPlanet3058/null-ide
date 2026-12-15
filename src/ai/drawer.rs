//! AI's bubble, in the window's bottom right corner (never a panel: Null has the files
//! and the terminal, nothing else docked). Folded, a pill saying what AI is at (answering,
//! a task's step, changes to review), or nothing at all. Open (⌥⌘I, or a click), a card as
//! big as what it holds, up to half the window (wider and taller on demand): a
//! conversation (Markdown, code with Apply, @files, what the agent looked at), or a task's
//! steps and the commands it ran, what it asks before acting (the command, the change),
//! then every change it made, line by line, each to keep or undo, as git stages them.
//! Esc folds it back.

use crate::ai::{self, AiEvent, Prompt};
use crate::settings::Settings;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::Theme;
use crate::ui::{self, Pressable as _, px};
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, ScrollHandle, SharedString,
    Subscription, Task, Window, actions, div, prelude::*,
};
use std::rc::Rc;

actions!(ai_drawer, [Send, CloseDrawer, AskMode, TaskMode, AllowAsked]);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("AiDrawer");
    cx.bind_keys([
        KeyBinding::new("enter", Send, Some("AiDrawer > TextInput")),
        KeyBinding::new("escape", CloseDrawer, ctx),
        KeyBinding::new("secondary-1", AskMode, ctx),
        KeyBinding::new("secondary-2", TaskMode, ctx),
        KeyBinding::new("secondary-enter", AllowAsked, ctx),
    ]);
}

/// How wide the open bubble is, in points at 100%; made wider, [`WIDE`].
pub const WIDTH: f32 = 420.;
pub const WIDE: f32 = 760.;

/// A change's lines shown at most, on each side; Open shows the rest.
const SHOWN_LINES: usize = 10;

/// A file a task changed, as the bubble lists it: its changes left to decide.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewRow {
    pub path: std::path::PathBuf,
    pub shown: String,
    /// "new file", "deleted", or nothing.
    pub kind: &'static str,
    /// Each change still to keep or undo (none: decided).
    pub hunks: Vec<ShownHunk>,
    /// Opened in its tab, being reviewed there.
    pub open: bool,
}

impl ReviewRow {
    pub fn left(&self) -> usize {
        self.hunks.len()
    }
}

/// One change, as shown: where it is, the lines it takes away and those it puts.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownHunk {
    /// Its first line, 1-based, in the file as it is now.
    pub line: usize,
    pub old: Vec<String>,
    pub new: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Questions, answered here.
    Ask,
    /// A job handed over: it works on the project's files.
    Task,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Role {
    You,
    Ai,
}

#[derive(Clone, Debug)]
pub struct Message {
    pub role: Role,
    pub text: String,
    /// What an agent looked at or ran on the way (a command: true).
    pub steps: Vec<(String, bool)>,
    /// What it wanted to change or run, and wasn't let: a question changes nothing.
    pub wanted: Option<String>,
}

impl Message {
    fn new(role: Role, text: String) -> Self {
        Message { role, text, steps: Vec::new(), wanted: None }
    }
}

/// A step of a task, as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: String,
    pub title: String,
    /// "in_progress", "completed", "failed".
    pub status: String,
    /// A command it ran (the title is the command line).
    pub command: bool,
}

/// May the task do this? What it would run or change, and the options it gives (allow
/// once, always, refuse…).
#[derive(Clone, Debug)]
pub struct Asking {
    pub title: String,
    pub detail: crate::ai::acp::Detail,
    pub options: Vec<crate::ai::acp::PermissionOption>,
}

pub enum DrawerEvent {
    /// A question, to be answered with the context the window has (its file, @files).
    Asked(String),
    /// A task to start, as typed.
    StartTask(String),
    StopTask,
    /// A changed file, opened at its first change to keep (⇥) or undo (Esc).
    ReviewFile(std::path::PathBuf),
    /// One change of a file (its index among those left) kept, or undone; or all of the
    /// file's (None).
    Keep(std::path::PathBuf, Option<usize>),
    Undo(std::path::PathBuf, Option<usize>),
    /// What's left of the task's changes: all kept, or all undone.
    KeepRest,
    UndoRest,
    /// Code from an answer, into the file shown (as a change to keep or undo).
    Apply {
        code: String,
        asked: String,
    },
    /// A permission's answer: the option picked (None: refused).
    Permit(Option<String>),
    /// An agent's turn opened ahead (the bubble opened): the question then goes at once.
    WarmUp,
    Close,
}

impl EventEmitter<DrawerEvent> for AiDrawer {}

pub struct AiDrawer {
    focus: FocusHandle,
    input: Entity<TextInput>,
    pub mode: Mode,
    /// The conversation shown, and earlier ones (newest first).
    pub messages: Vec<Message>,
    earlier: Vec<Vec<Message>>,
    answering: Option<Task<()>>,
    scroll: ScrollHandle,
    /// The task: what was asked, its steps, what it asks now, and how it ended.
    pub task: Option<String>,
    pub steps: Vec<Step>,
    pub asking: Option<Asking>,
    pub task_said: String,
    pub task_done: Option<Result<usize, String>>,
    /// Open (the card), else folded (a pill, when there's something to say).
    pub open: bool,
    /// The task's files to review (kept up to date by the window).
    pub review: Vec<ReviewRow>,
    /// Wider and taller, to read more at once.
    pub wide: bool,
    /// The conversation's number, for agents that remember one; and whether it was told
    /// what was said before it (a conversation picked again, from earlier).
    thread: u64,
    thread_told: bool,
    _subscription: Subscription,
}

/// A new conversation's number: never the same twice in a run.
fn next_thread() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl AiDrawer {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Ask about the code · @ a file", cx).multiline());
        let subscription = cx.subscribe(&input, |_, _, _: &TextInputEvent, cx| cx.notify());
        AiDrawer {
            focus: cx.focus_handle(),
            input,
            mode: Mode::Ask,
            messages: Vec::new(),
            earlier: Vec::new(),
            answering: None,
            scroll: ScrollHandle::new(),
            task: None,
            steps: Vec::new(),
            asking: None,
            task_said: String::new(),
            task_done: None,
            open: false,
            review: Vec::new(),
            wide: false,
            thread: next_thread(),
            thread_told: false,
            _subscription: subscription,
        }
    }

    /// What the folded bubble says, if anything's going on.
    pub fn pill(&self) -> Option<String> {
        if self.asking.is_some() {
            return Some(crate::i18n::t("The task asks something").to_string());
        }
        if self.task.is_some() && self.task_done.is_none() {
            let at = self.steps.last().map(|s| format!(" · {}", s.title)).unwrap_or_default();
            return Some(crate::i18n::t_with("Working{at}", &[("at", &at.to_string())]));
        }
        let left: usize = self.review.iter().map(ReviewRow::left).sum();
        if left > 0 {
            let files = self.review.iter().filter(|r| r.left() > 0).count();
            let files = if files == 1 {
                "1 file".into()
            } else {
                crate::i18n::t_with("{files} files", &[("files", &files.to_string())])
            };
            let changes = if left == 1 {
                "1 change".into()
            } else {
                crate::i18n::t_with("{left} changes", &[("left", &left.to_string())])
            };
            return Some(crate::i18n::t_with(
                "{changes} to review in {files}",
                &[("changes", &changes.to_string()), ("files", &files.to_string())],
            ));
        }
        if self.answering.is_some() {
            return Some(crate::i18n::t("Answering…").to_string());
        }
        None
    }

    /// The field gets the keys (the bubble just opened, or a mode picked).
    pub fn focus_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.input.focus_handle(cx));
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        let hint = match mode {
            Mode::Ask => "Ask about the code · @ a file",
            Mode::Task => "Describe a job for AI: it works on the files, you review after",
        };
        self.input.update(cx, |input, cx| {
            input.set_placeholder(hint);
            cx.notify();
        });
        cx.notify();
    }

    /// A conversation started from ⌘I's answer: carried on here.
    pub fn continue_with(&mut self, question: String, answer: String, cx: &mut Context<Self>) {
        self.new_conversation();
        self.messages = vec![Message::new(Role::You, question), Message::new(Role::Ai, answer)];
        self.set_mode(Mode::Ask, cx);
    }

    fn new_conversation(&mut self) {
        if !self.messages.is_empty() {
            let old = std::mem::take(&mut self.messages);
            self.earlier.insert(0, old);
            self.earlier.truncate(20);
        }
        self.answering = None;
        self.thread = next_thread();
        self.thread_told = false;
    }

    /// `text` as a task (asked as a question, it wanted to change things).
    pub fn start_as_task(&mut self, text: String, cx: &mut Context<Self>) {
        if self.task.is_some() && self.task_done.is_none() {
            return;
        }
        self.set_mode(Mode::Task, cx);
        self.task = Some(text.clone());
        self.steps.clear();
        self.asking = None;
        self.task_said.clear();
        self.task_done = None;
        cx.emit(DrawerEvent::StartTask(text));
        cx.notify();
    }

    fn send(&mut self, _: &Send, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() || self.answering.is_some() {
            return;
        }
        self.input.update(cx, |input, cx| input.set_text("", cx));
        match self.mode {
            Mode::Ask => cx.emit(DrawerEvent::Asked(text)),
            Mode::Task => self.start_as_task(text, cx),
        }
        cx.notify();
    }

    /// `question` answered with `context` (the file shown, @files), the conversation so far
    /// going with it.
    pub fn answer(&mut self, question: String, context: String, root: std::path::PathBuf, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().ai.clone();
        // An agent remembering the conversation is told only what's new (all of it once, for
        // one picked again from earlier); the others, all of it each time.
        let remembers = settings.active().is_acp();
        let before: String = if remembers && self.thread_told {
            String::new()
        } else {
            self.messages
                .iter()
                .map(|m| match m.role {
                    Role::You => format!("Question: {}\n", m.text),
                    Role::Ai => format!("Answer: {}\n\n", m.text),
                })
                .collect()
        };
        self.thread_told = true;
        self.messages.push(Message::new(Role::You, question.clone()));
        self.messages.push(Message::new(Role::Ai, String::new()));
        let prompt = Prompt {
            system: "You answer questions about code in a code editor. Be clear and brief. Use Markdown; \
                     put code in fenced blocks with their language, complete enough to paste in. You are \
                     answering, not doing: change no files and run nothing that changes anything."
                .into(),
            context,
            user: if before.is_empty() { question } else { format!("{before}Question: {question}") },
            root: Some(root),
            thread: remembers.then_some(self.thread),
            ..Default::default()
        };
        let mut events = ai::stream(settings, prompt);
        self.answering = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(event) = events.next().await {
                let alive = this.update(cx, |this, cx| {
                    let last = this.messages.last_mut();
                    match event {
                        AiEvent::Text(text) => {
                            if let Some(last) = last {
                                last.text.push_str(&text);
                            }
                        }
                        AiEvent::Step(step) => last.into_iter().for_each(|m| m.steps.push((step.clone(), false))),
                        AiEvent::Ran(command) => last.into_iter().for_each(|m| m.steps.push((command.clone(), true))),
                        AiEvent::Wanted(what) => last.into_iter().for_each(|m| m.wanted = Some(what.clone())),
                        AiEvent::Done => this.answering = None,
                        AiEvent::Failed(why) => {
                            if let Some(last) = last {
                                last.text = format!("*{why}*");
                            }
                            this.answering = None;
                        }
                    }
                    this.scroll.scroll_to_bottom();
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
        cx.notify();
    }

    // ---------- the task, as the window tells it ----------

    pub fn task_step(&mut self, step: Step, cx: &mut Context<Self>) {
        match self.steps.iter_mut().find(|s| s.id == step.id) {
            Some(known) => {
                known.status = step.status;
                if !step.title.is_empty() {
                    known.title = step.title;
                }
            }
            None => {
                // (One at work at a time: the one before it is done.)
                if let Some(last) = self.steps.last_mut().filter(|s| s.status == "in_progress") {
                    last.status = "completed".into();
                }
                self.steps.push(step);
            }
        }
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn task_asks(&mut self, asking: Option<Asking>, cx: &mut Context<Self>) {
        self.asking = asking;
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn task_finished(&mut self, result: Result<usize, String>, said: Option<String>, cx: &mut Context<Self>) {
        for step in &mut self.steps {
            if step.status == "in_progress" {
                step.status = if result.is_ok() { "completed".into() } else { "failed".into() };
            }
        }
        if let Some(said) = said.filter(|s| !s.trim().is_empty() && self.task_said.trim().is_empty()) {
            self.task_said = said;
        }
        self.asking = None;
        self.task_done = Some(result);
        // (What it changed, in sight: the review is at the end.)
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    // ---------- drawing ----------

    fn markdown(&self, text: &str, asked: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let fonts = cx.global::<crate::fonts::Fonts>();
        let this = cx.entity().downgrade();
        let asked = asked.to_string();
        let actions_theme = theme.clone();
        let code_actions: crate::markdown::view::CodeActions = Rc::new(move |_language, code| {
            let (this, code, asked) = (this.clone(), code.to_string(), asked.clone());
            let copy = code.clone();
            let (apply_id, copy_id) = (
                SharedString::from(format!("apply-{}", fxhash(&code))),
                SharedString::from(format!("copy-{}", fxhash(&code))),
            );
            div()
                .flex()
                .gap(px(6.))
                .child(ui::button(apply_id, "Apply to the File", &actions_theme).on_press(&actions_theme, {
                    let this = this.clone();
                    move |_, _, cx| {
                        this.update(cx, |_, cx| {
                            cx.emit(DrawerEvent::Apply { code: code.clone(), asked: asked.clone() })
                        })
                        .ok();
                    }
                }))
                .child(ui::button(copy_id, "Copy", &actions_theme).on_press(&actions_theme, move |_, _, cx| {
                    crate::system_clipboard::write(cx, gpui::ClipboardItem::new_string(copy.clone()));
                }))
                .into_any_element()
        });
        let style = crate::markdown::view::Style {
            theme: theme.clone(),
            ui_font: fonts.ui.clone(),
            code_font: fonts.code.clone(),
            code_features: crate::fonts::code_features(cx.global::<Settings>().ligatures),
            base: std::path::PathBuf::new(),
            open: Rc::new(|target, _, cx| {
                if let crate::markdown::view::Follow::Web(url) = target {
                    cx.open_url(&url)
                }
            }),
            tick: None,
            tasks: Default::default(),
            links: Default::default(),
            block: Default::default(),
            lit_link: None,
            code_actions: Some(code_actions),
        };
        let blocks = crate::markdown::view::parse_located(text);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(crate::markdown::view::render_blocks(&blocks, &style))
            .into_any_element()
    }

    fn render_conversation(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let mut out = Vec::new();
        let mut asked = String::new();
        let last = self.messages.len().saturating_sub(1);
        for (i, message) in self.messages.iter().enumerate() {
            match message.role {
                Role::You => {
                    asked = message.text.clone();
                    out.push(
                        div()
                            .mt(px(if i == 0 { 0. } else { 10. }))
                            .text_color(theme.foreground)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(message.text.clone())
                            .into_any_element(),
                    );
                }
                Role::Ai => {
                    // What it looked at and ran on the way: the latest few, quietly.
                    let working = i == last && self.answering.is_some();
                    let from = if working { message.steps.len().saturating_sub(4) } else { message.steps.len() };
                    if !working && !message.steps.is_empty() {
                        let n = message.steps.len();
                        out.push(
                            div()
                                .text_size(px(ui::T_XS))
                                .text_color(theme.faint)
                                .child(if n == 1 {
                                    crate::i18n::t("Looked at 1 thing").to_string()
                                } else {
                                    crate::i18n::t_with("Looked at {n} things", &[("n", &n.to_string())])
                                })
                                .into_any_element(),
                        );
                    }
                    for (step, command) in &message.steps[from..] {
                        out.push(step_line(step, *command, "completed", &theme, cx));
                    }
                    if message.text.is_empty() {
                        let at = if message.steps.is_empty() { "Thinking…" } else { "Working it out…" };
                        out.push(div().text_color(theme.faint).child(crate::i18n::t(at)).into_any_element());
                    } else {
                        out.push(self.markdown(&message.text, &asked, cx));
                    }
                    if let Some(wanted) = &message.wanted {
                        let task = asked.clone();
                        out.push(
                            ui::card(&theme)
                                .p(px(10.))
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .text_size(px(ui::T_SM))
                                .child(div().text_color(theme.muted).child(crate::i18n::t_with("It wanted to {wanted}. A question changes nothing: as a task, it can, and you review each change.", &[("wanted", &wanted.to_string())])))
                                .child(div().flex().child(ui::button(("as-task", i), "Do It as a Task", &theme).on_press(
                                    &theme,
                                    cx.listener(move |this, _: &(), _, cx| this.start_as_task(task.clone(), cx)),
                                )))
                                .into_any_element(),
                        );
                    }
                }
            }
        }
        out
    }

    fn render_task(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let mut out = Vec::new();
        let Some(task) = &self.task else {
            out.push(
                div()
                    .text_color(theme.muted)
                    .child(crate::i18n::t("A job for AI: it reads and changes the project's files on its own, runs what it needs in its sandbox, and asks before anything more. Each change is shown after, line by line, to keep or undo."))
                    .into_any_element(),
            );
            return out;
        };
        out.push(
            div()
                .text_color(theme.foreground)
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(task.clone())
                .into_any_element(),
        );
        if self.steps.is_empty() && self.task_done.is_none() {
            out.push(div().text_color(theme.faint).child(crate::i18n::t("Starting…")).into_any_element());
        }
        for step in &self.steps {
            out.push(step_line(&step.title, step.command, &step.status, &theme, cx));
        }
        if let Some(asking) = &self.asking {
            out.push(self.render_asking(asking, &theme, cx));
        } else if self.task_done.is_none()
            && !self.steps.is_empty()
            && self.steps.iter().all(|s| s.status != "in_progress")
        {
            // Every step said is done, and it's still at work on the next.
            out.push(step_line(&crate::i18n::t("Working…"), false, "in_progress", &theme, cx));
        }
        if !self.task_said.trim().is_empty() {
            out.push(self.markdown(&self.task_said.clone(), task, cx));
        }
        let footer = match &self.task_done {
            None => div().flex().gap(px(8.)).child(
                ui::button("task-stop", "Stop", &theme)
                    .on_press(&theme, cx.listener(|_, _: &(), _, cx| cx.emit(DrawerEvent::StopTask))),
            ),
            Some(Ok(0)) => div().text_color(theme.muted).child(crate::i18n::t("Done: nothing changed.")),
            Some(Ok(_)) if self.review.iter().all(|r| r.left() == 0) => {
                div().text_color(theme.muted).child(crate::i18n::t("Every change decided."))
            }
            Some(Ok(_)) => self.render_review(&theme, cx),
            Some(Err(why)) => div().text_color(theme.error).child(why.clone()),
        };
        out.push(footer.mt(px(6.)).into_any_element());
        out
    }

    /// What the task asks: the command it would run, the change it would make, and the
    /// answers it takes.
    fn render_asking(&self, asking: &Asking, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let code_font = cx.global::<crate::fonts::Fonts>().code.clone();
        let buttons = asking.options.iter().enumerate().map(|(i, option)| {
            let id = option.id.clone();
            let allow = option.kind.starts_with("allow");
            let button = if i == 0 && allow {
                ui::primary_button(("permit", i), option.name.clone(), true, theme)
            } else {
                ui::button(("permit", i), option.name.clone(), theme)
            };
            button.on_press(
                theme,
                cx.listener(move |_, _: &(), _, cx| {
                    cx.emit(DrawerEvent::Permit((!id.is_empty()).then(|| id.clone())));
                }),
            )
        });
        let question = match (&asking.detail.command, asking.detail.diffs.is_empty()) {
            (Some(_), _) => crate::i18n::t("It asks to run this command:").to_string(),
            (None, false) => crate::i18n::t("It asks to make this change:").to_string(),
            (None, true) => crate::i18n::t_with("It asks: {0}", &[("0", &asking.title.to_string())]),
        };
        let mut card = ui::card(theme)
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .border_color(theme.caret)
            .child(div().text_color(theme.foreground).child(question));
        if let Some(command) = &asking.detail.command {
            card = card.child(command_block(command, &code_font, theme));
        }
        for (i, (path, old, new)) in asking.detail.diffs.iter().enumerate() {
            let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into());
            card = card.child(div().text_size(px(ui::T_SM)).text_color(theme.muted).child(name));
            for (j, hunk) in crate::editor::hunks(old, new).iter().enumerate() {
                let new_lines: Vec<&str> = crate::git::lines(new);
                let shown = ShownHunk {
                    line: hunk.new.start + 1,
                    old: hunk.old_lines.clone(),
                    new: new_lines[hunk.new.clone()]
                        .iter()
                        .map(|l| l.trim_end_matches(['\n', '\r']).to_string())
                        .collect(),
                };
                card = card.child(diff_lines(("ask-diff", i * 1000 + j), &shown, &code_font, theme));
            }
        }
        let keys = crate::palette::shortcut(&AllowAsked, cx);
        card.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .children(buttons)
                .children(keys.map(|k| div().ml(px(4.)).child(ui::key_cap(k, theme)))),
        )
        .into_any_element()
    }

    /// Every change left, file by file, line by line: each kept or undone here, or the file
    /// opened to decide in the code (⇥ keeps, Esc undoes).
    fn render_review(&self, theme: &Theme, cx: &mut Context<Self>) -> gpui::Div {
        let code_font = cx.global::<crate::fonts::Fonts>().code.clone();
        let left: usize = self.review.iter().map(ReviewRow::left).sum();
        let mut list = div().flex().flex_col().gap(px(10.)).child(
            div().text_size(px(ui::T_SM)).text_color(theme.faint).child(if left == 1 {
                "1 change to review: keep it or undo it".to_string()
            } else {
                crate::i18n::t_with("{left} changes to review: keep or undo each", &[("left", &left.to_string())])
            }),
        );
        for (f, row) in self.review.iter().enumerate().filter(|(_, r)| r.left() > 0) {
            let (added, removed): (usize, usize) =
                row.hunks.iter().fold((0, 0), |(a, r), h| (a + h.new.len(), r + h.old.len()));
            let path = row.path.clone();
            let header = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(ui::T_SM))
                .child(
                    div()
                        .id(("review-file", f))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_color(theme.foreground)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .hover(|s| s.text_color(theme.caret))
                        .child(row.shown.clone())
                        .on_press(theme, {
                            let path = path.clone();
                            cx.listener(move |_, _: &(), _, cx| cx.emit(DrawerEvent::ReviewFile(path.clone())))
                        }),
                )
                .when(!row.kind.is_empty(), |d| d.child(div().flex_none().text_color(theme.faint).child(row.kind)))
                .child(div().flex_none().text_color(theme.git_added).child(format!("+{added}")))
                .child(div().flex_none().text_color(theme.git_deleted).child(format!("−{removed}")))
                .child(ui::link(("open-file", f), if row.open { "In the code" } else { "Open" }, theme).on_press(
                    theme,
                    {
                        let path = path.clone();
                        cx.listener(move |_, _: &(), _, cx| cx.emit(DrawerEvent::ReviewFile(path.clone())))
                    },
                ))
                .child(ui::link(("keep-file", f), "Keep", theme).on_press(theme, {
                    let path = path.clone();
                    cx.listener(move |_, _: &(), _, cx| cx.emit(DrawerEvent::Keep(path.clone(), None)))
                }))
                .child(ui::link(("undo-file", f), "Undo", theme).on_press(theme, {
                    let path = path.clone();
                    cx.listener(move |_, _: &(), _, cx| cx.emit(DrawerEvent::Undo(path.clone(), None)))
                }));
            let mut file = div().flex().flex_col().gap(px(6.)).child(header);
            // Shown in the file itself: decided there (or with the links above).
            if row.open {
                let keys = match (
                    crate::palette::shortcut(&crate::editor::KeepHunk, cx),
                    crate::palette::shortcut(&crate::editor::UndoHunk, cx),
                ) {
                    (Some(keep), Some(undo)) => format!(": {keep} keeps the change at the caret, {undo} undoes it"),
                    _ => String::new(),
                };
                let n = row.left();
                let changes = if n == 1 {
                    "Its change is".to_string()
                } else {
                    crate::i18n::t_with("Its {n} changes are", &[("n", &n.to_string())])
                };
                list = list.child(file.child(div().text_size(px(ui::T_SM)).text_color(theme.muted).child(
                    crate::i18n::t_with(
                        "{changes} shown in the code{keys}.",
                        &[("changes", &changes.to_string()), ("keys", &keys.to_string())],
                    ),
                )));
                continue;
            }
            for (h, hunk) in row.hunks.iter().enumerate() {
                let id = f * 10_000 + h;
                let (keep_path, undo_path) = (path.clone(), path.clone());
                file = file.child(
                    div()
                        .flex()
                        .flex_col()
                        .rounded(px(ui::R_ROW))
                        .border_1()
                        .border_color(theme.hairline)
                        .overflow_hidden()
                        .child(
                            div()
                                .h(px(ui::ROW_SM))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .bg(theme.hairline)
                                .text_size(px(ui::T_XS))
                                .child(div().flex_1().text_color(theme.faint).child(format!("line {}", hunk.line)))
                                .child(ui::link(("undo-change", id), "Undo", theme).on_press(
                                    theme,
                                    cx.listener(move |_, _: &(), _, cx| {
                                        cx.emit(DrawerEvent::Undo(undo_path.clone(), Some(h)))
                                    }),
                                ))
                                .child(
                                    div()
                                        .id(("keep-change", id))
                                        .flex_none()
                                        .text_color(theme.caret)
                                        .cursor_pointer()
                                        .hover(|d| d.opacity(0.8))
                                        .child(crate::i18n::t("Keep"))
                                        .on_press(
                                            theme,
                                            cx.listener(move |_, _: &(), _, cx| {
                                                cx.emit(DrawerEvent::Keep(keep_path.clone(), Some(h)))
                                            }),
                                        ),
                                ),
                        )
                        .child(diff_lines(("review-diff", id), hunk, &code_font, theme)),
                );
            }
            list = list.child(file);
        }
        list.child(
            div()
                .flex()
                .gap(px(6.))
                .child(
                    ui::button("keep-rest", "Keep Everything", theme)
                        .on_press(theme, cx.listener(|_, _: &(), _, cx| cx.emit(DrawerEvent::KeepRest))),
                )
                .child(
                    ui::button("undo-rest", "Undo Everything", theme)
                        .on_press(theme, cx.listener(|_, _: &(), _, cx| cx.emit(DrawerEvent::UndoRest))),
                ),
        )
    }
}

/// A step, or a command it ran (as a command: in the code font, after a `$`).
fn step_line(title: &str, command: bool, status: &str, theme: &Theme, cx: &mut Context<AiDrawer>) -> AnyElement {
    let (mark, color) = match status {
        "completed" => ("✓", theme.git_added),
        "failed" => ("✕", theme.error),
        _ => ("●", theme.caret),
    };
    let line = div()
        .flex()
        .when(command, |d| d.items_center())
        .gap(px(8.))
        .text_size(px(ui::T_SM))
        .child(div().flex_none().w(px(12.)).text_color(color).child(mark));
    if command {
        let code_font = cx.global::<crate::fonts::Fonts>().code.clone();
        line.child(div().flex_1().min_w_0().child(command_block(title, &code_font, theme))).into_any_element()
    } else {
        line.child(div().min_w_0().text_color(theme.muted).child(title.to_string())).into_any_element()
    }
}

/// A command line, unmistakably one: the code font, a `$`, on its own dark ground.
fn command_block(command: &str, code_font: &SharedString, theme: &Theme) -> gpui::Div {
    div()
        .w_full()
        .px(px(8.))
        .py(px(4.))
        .flex()
        .gap(px(6.))
        .rounded(px(ui::R_KEY))
        .bg(theme.background)
        .border_1()
        .border_color(theme.hairline)
        .font_family(code_font.clone())
        .text_size(px(ui::T_SM))
        .child(div().flex_none().text_color(theme.caret).child("$"))
        .child(div().min_w_0().text_color(theme.foreground).child(command.to_string()))
}

/// A change's lines: the old ones struck through on red, the new ones on green, as ⌘I and
/// the review in the code show them. Long ones cut at [`SHOWN_LINES`] a side.
fn diff_lines(id: impl Into<gpui::ElementId>, hunk: &ShownHunk, code_font: &SharedString, theme: &Theme) -> AnyElement {
    let line = |sign: &'static str, text: &str, added: bool| {
        let color = if added { theme.git_added } else { theme.git_deleted };
        div()
            .flex()
            .gap(px(6.))
            .px(px(8.))
            .bg(color.opacity(0.12))
            .child(div().flex_none().w(px(8.)).text_color(color).child(sign))
            .child({
                // (The indent isn't struck through: only what was written.)
                let text = text.replace('\t', "    ");
                let body = text.trim_start();
                let indent = text.len() - body.len();
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_color(if added { theme.foreground } else { theme.muted })
                    .when(indent > 0, |d| d.child(text[..indent].to_string()))
                    .child(div().when(!added, |d| d.line_through()).child(if body.is_empty() {
                        " ".to_string()
                    } else {
                        body.to_string()
                    }))
            })
    };
    let more = |n: usize| {
        div().px(px(8.)).text_color(theme.faint).child(if n == 1 {
            "… 1 more line".to_string()
        } else {
            format!("… {n} more lines")
        })
    };
    div()
        .id(id)
        .flex()
        .flex_col()
        .py(px(2.))
        .font_family(code_font.clone())
        .text_size(px(ui::T_SM))
        .children(hunk.old.iter().take(SHOWN_LINES).map(|l| line("−", l, false)))
        .when(hunk.old.len() > SHOWN_LINES, |d| d.child(more(hunk.old.len() - SHOWN_LINES)))
        .children(hunk.new.iter().take(SHOWN_LINES).map(|l| line("+", l, true)))
        .when(hunk.new.len() > SHOWN_LINES, |d| d.child(more(hunk.new.len() - SHOWN_LINES)))
        .into_any_element()
}

/// A short id for a code block's buttons.
fn fxhash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl Focusable for AiDrawer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AiDrawer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        // Folded: a pill saying what's going on (a click opens it), or nothing.
        if !self.open {
            let Some(said) = self.pill() else { return div().into_any_element() };
            let keys = crate::palette::shortcut(&crate::workspace::ToggleAiDrawer, cx);
            return div()
                .id("ai-pill")
                .occlude()
                .max_w(px(360.))
                .h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .border_1()
                .border_color(if self.asking.is_some() { theme.caret } else { theme.line_strong })
                .bg(theme.raised)
                .shadow_md()
                .cursor_pointer()
                .text_size(px(ui::T_SM))
                .text_color(theme.muted)
                .hover(|s| s.text_color(theme.foreground))
                .child(div().flex_none().text_color(theme.caret).child("✦"))
                .child(div().min_w_0().truncate().child(said))
                .children(keys.map(|k| ui::key_cap(k, &theme)))
                .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                    this.open = true;
                    this.focus_input(window, cx);
                    cx.emit(DrawerEvent::WarmUp);
                    cx.notify();
                }))
                .into_any_element();
        }
        let ai = &cx.global::<Settings>().ai;
        // Who answers: the provider, and its model when one is chosen.
        let provider = match ai.model(ai.active()) {
            Some(model) => format!("{} · {}", ai.active().label(), crate::ai::model_name(ai.active(), ai, &model)),
            None => ai.active().label().to_string(),
        };
        let mode_chip = |id: &'static str, label: &'static str, mode: Mode, cx: &mut Context<Self>| {
            let on = self.mode == mode;
            div()
                .id(id)
                .px(px(8.))
                .py(px(2.))
                .rounded(px(ui::R_KEY))
                .cursor_pointer()
                .text_color(if on { theme.foreground } else { theme.muted })
                .when(on, |d| d.bg(theme.hairline))
                .child(crate::i18n::t(label))
                .on_press(
                    &theme,
                    cx.listener(move |this, _: &(), window, cx| {
                        this.set_mode(mode, cx);
                        this.focus_input(window, cx);
                    }),
                )
        };
        let header = div()
            .flex_none()
            .px(px(12.))
            .pt(px(10.))
            .pb(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(ui::T_SM))
            .child(div().flex_none().text_color(theme.caret).child("✦"))
            .child(mode_chip("bubble-ask", "Ask", Mode::Ask, cx))
            .child(mode_chip("bubble-task", "Task", Mode::Task, cx))
            .child(div().flex_1())
            .child(div().min_w_0().truncate().text_color(theme.faint).child(provider))
            .child(
                ui::icon_button(
                    "bubble-wide",
                    if self.wide { "icons/window-restore.svg" } else { "icons/window-maximize.svg" },
                    if self.wide { "Smaller" } else { "Bigger" },
                    &theme,
                )
                .on_press(
                    &theme,
                    cx.listener(|this, _: &(), _, cx| {
                        this.wide = !this.wide;
                        cx.notify();
                    }),
                ),
            )
            .child(ui::icon_button("bubble-new", "icons/plus.svg", "New conversation", &theme).on_press(
                &theme,
                cx.listener(|this, _: &(), window, cx| {
                    this.new_conversation();
                    this.focus_input(window, cx);
                    cx.notify();
                }),
            ))
            .child(div().text_color(theme.faint).child("esc"));
        let body: Vec<AnyElement> = match self.mode {
            Mode::Ask if self.messages.is_empty() => {
                let mut hints = vec![
                    div()
                        .text_color(theme.muted)
                        .child(crate::i18n::t(
                            "Ask about the file shown, its selection, or the project; @ adds a file.",
                        ))
                        .into_any_element(),
                ];
                for (i, conversation) in self.earlier.iter().enumerate().take(4) {
                    let title = conversation.first().map(|m| m.text.clone()).unwrap_or_default();
                    hints.push(
                        div()
                            .id(("earlier", i))
                            .truncate()
                            .text_size(px(ui::T_SM))
                            .text_color(theme.faint)
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme.foreground))
                            .child(crate::i18n::t_with("Earlier: {title}", &[("title", &title.to_string())]))
                            .on_press(
                                &theme,
                                cx.listener(move |this, _: &(), _, cx| {
                                    if i < this.earlier.len() {
                                        let picked = this.earlier.remove(i);
                                        this.new_conversation();
                                        this.messages = picked;
                                        cx.notify();
                                    }
                                }),
                            )
                            .into_any_element(),
                    );
                }
                hints
            }
            Mode::Ask => self.render_conversation(cx),
            Mode::Task => self.render_task(cx),
        };
        let hint = match self.mode {
            Mode::Ask => "↵ ask · ⇧↵ new line",
            Mode::Task => "↵ start · ⇧↵ new line",
        };
        // As big as what it holds, up to half the window's height (most of it, made bigger;
        // never wider than the window leaves).
        let viewport = window.viewport_size();
        let width = ui::zoomed(if self.wide { WIDE } else { WIDTH }, cx).min(f32::from(viewport.width) - 48.);
        let share = if self.wide { 0.82 } else { 0.55 };
        let most = f32::from(viewport.height) * share - ui::zoomed(110., cx);
        ui::controls(div())
            // (Its scrolling and clicks stay in it, not the code under it.)
            .occlude()
            .key_context("AiDrawer")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::send))
            .on_action(cx.listener(|_, _: &CloseDrawer, _, cx| cx.emit(DrawerEvent::Close)))
            // ⌘↵: what the task asks, allowed (its first "allow" answer).
            .on_action(cx.listener(|this, _: &AllowAsked, _, cx| {
                let allow = this
                    .asking
                    .as_ref()
                    .and_then(|a| a.options.iter().find(|o| o.kind.starts_with("allow")).map(|o| o.id.clone()));
                if let Some(id) = allow {
                    cx.emit(DrawerEvent::Permit(Some(id)));
                }
            }))
            .on_action(cx.listener(|this, _: &AskMode, window, cx| {
                this.set_mode(Mode::Ask, cx);
                this.focus_input(window, cx);
            }))
            .on_action(cx.listener(|this, _: &TaskMode, window, cx| {
                this.set_mode(Mode::Task, cx);
                this.focus_input(window, cx);
            }))
            // A click inside stays inside (not through to the code under it).
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(gpui::px(width))
            .flex()
            .flex_col()
            .rounded(px(ui::R_MODAL))
            .border_1()
            .border_color(theme.line_strong)
            .bg(theme.raised)
            .shadow_lg()
            .text_size(px(ui::T_MD))
            .child(header)
            .child(
                div()
                    .id("bubble-body")
                    .max_h(gpui::px(most.max(120.)))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(14.))
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(body),
            )
            .child(
                div()
                    .flex_none()
                    .w(gpui::px(width - 2.))
                    .flex()
                    .flex_col()
                    .px(px(10.))
                    .pb(px(10.))
                    .pt(px(6.))
                    .child(
                        ui::field(&theme)
                            .w_full()
                            .h_auto()
                            .min_h(px(34.))
                            .py(px(6.))
                            .child(div().flex_1().min_w_0().child(self.input.clone())),
                    )
                    .child(
                        div().mt(px(4.)).text_size(px(ui::T_XS)).text_color(theme.faint).child(crate::i18n::t(hint)),
                    ),
            )
            .into_any_element()
    }
}
