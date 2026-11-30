//! The AI drawer (⌘⇧I): on the right, closed until called. A conversation with room to
//! read (Markdown, code with Apply), follow-ups, @files; or a task, its steps as they
//! happen, what it asks before acting, then its changes to review. The code stays in
//! sight; Esc closes it.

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

actions!(ai_drawer, [Send, CloseDrawer, AskMode, TaskMode]);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some("AiDrawer");
    cx.bind_keys([
        KeyBinding::new("enter", Send, Some("AiDrawer > TextInput")),
        KeyBinding::new("escape", CloseDrawer, ctx),
        KeyBinding::new("secondary-1", AskMode, ctx),
        KeyBinding::new("secondary-2", TaskMode, ctx),
    ]);
}

/// How wide the drawer is, in points at 100%.
pub const WIDTH: f32 = 400.;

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
}

/// A step of a task, as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: String,
    pub title: String,
    /// "in_progress", "completed", "failed".
    pub status: String,
}

/// May the task do this? The options it gives (allow once, always, refuse…).
#[derive(Clone, Debug)]
pub struct Asking {
    pub title: String,
    pub options: Vec<crate::acp::PermissionOption>,
    pub request: serde_json::Value,
}

pub enum DrawerEvent {
    /// A question, to be answered with the context the window has (its file, @files).
    Asked(String),
    /// A task to start, as typed.
    StartTask(String),
    StopTask,
    /// The task's changes, to go through.
    Review,
    /// Code from an answer, into the file shown (as a change to keep or undo).
    Apply {
        code: String,
        asked: String,
    },
    /// A permission's answer: the option picked (None: refused, the task stopped).
    Permit {
        request: serde_json::Value,
        option: Option<String>,
    },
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
    _subscription: Subscription,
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
            _subscription: subscription,
        }
    }

    /// The field gets the keys (the drawer just opened, or a mode picked).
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
        self.messages = vec![Message { role: Role::You, text: question }, Message { role: Role::Ai, text: answer }];
        self.set_mode(Mode::Ask, cx);
    }

    fn new_conversation(&mut self) {
        if !self.messages.is_empty() {
            let old = std::mem::take(&mut self.messages);
            self.earlier.insert(0, old);
            self.earlier.truncate(20);
        }
        self.answering = None;
    }

    fn send(&mut self, _: &Send, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() || self.answering.is_some() {
            return;
        }
        self.input.update(cx, |input, cx| input.set_text("", cx));
        match self.mode {
            Mode::Ask => cx.emit(DrawerEvent::Asked(text)),
            Mode::Task => {
                self.task = Some(text.clone());
                self.steps.clear();
                self.asking = None;
                self.task_said.clear();
                self.task_done = None;
                cx.emit(DrawerEvent::StartTask(text));
            }
        }
        cx.notify();
    }

    /// `question` answered with `context` (the file shown, @files), the conversation so far
    /// going with it.
    pub fn answer(&mut self, question: String, context: String, root: std::path::PathBuf, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>().ai.clone();
        let before: String = self
            .messages
            .iter()
            .map(|m| match m.role {
                Role::You => format!("Question: {}\n", m.text),
                Role::Ai => format!("Answer: {}\n\n", m.text),
            })
            .collect();
        self.messages.push(Message { role: Role::You, text: question.clone() });
        self.messages.push(Message { role: Role::Ai, text: String::new() });
        let prompt = Prompt {
            system: "You answer questions about code in a code editor. Be clear and brief. Use Markdown; \
                     put code in fenced blocks with their language, complete enough to paste in."
                .into(),
            context,
            user: if before.is_empty() { question } else { format!("{before}Question: {question}") },
            root: Some(root),
            ..Default::default()
        };
        let mut events = ai::stream(settings, prompt);
        self.answering = Some(cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(event) = events.next().await {
                let alive = this.update(cx, |this, cx| {
                    match event {
                        AiEvent::Text(text) => {
                            if let Some(last) = this.messages.last_mut() {
                                last.text.push_str(&text);
                            }
                        }
                        AiEvent::Done => this.answering = None,
                        AiEvent::Failed(why) => {
                            if let Some(last) = this.messages.last_mut() {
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
        cx.notify();
    }

    // ---------- drawing ----------

    fn markdown(&self, text: &str, asked: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.global::<Theme>().clone();
        let fonts = cx.global::<crate::fonts::Fonts>();
        let this = cx.entity().downgrade();
        let asked = asked.to_string();
        let actions_theme = theme.clone();
        let code_actions: crate::markdown_view::CodeActions = Rc::new(move |_language, code| {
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
        let style = crate::markdown_view::Style {
            theme: theme.clone(),
            ui_font: fonts.ui.clone(),
            code_font: fonts.code.clone(),
            code_features: crate::fonts::code_features(cx.global::<Settings>().ligatures),
            base: std::path::PathBuf::new(),
            open: Rc::new(|target, _, cx| {
                if let crate::markdown_view::Follow::Web(url) = target {
                    cx.open_url(&url)
                }
            }),
            tick: None,
            tasks: Default::default(),
            code_actions: Some(code_actions),
        };
        let blocks = crate::markdown_view::parse_located(text);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(crate::markdown_view::render_blocks(&blocks, &style))
            .into_any_element()
    }

    fn render_conversation(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>().clone();
        let mut out = Vec::new();
        let mut asked = String::new();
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
                Role::Ai if message.text.is_empty() => {
                    out.push(div().text_color(theme.faint).child("Thinking…").into_any_element())
                }
                Role::Ai => out.push(self.markdown(&message.text, &asked, cx)),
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
                    .child("A job for AI: it reads and changes the project's files on its own. Each change is shown after, to keep or undo.")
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
            out.push(div().text_color(theme.faint).child("Starting…").into_any_element());
        }
        for step in &self.steps {
            let (mark, color) = match step.status.as_str() {
                "completed" => ("✓", theme.git_added),
                "failed" => ("✕", theme.error),
                _ => ("●", theme.caret),
            };
            out.push(
                div()
                    .flex()
                    .gap(px(8.))
                    .text_size(px(ui::T_SM))
                    .child(div().flex_none().w(px(12.)).text_color(color).child(mark))
                    .child(div().min_w_0().text_color(theme.muted).child(step.title.clone()))
                    .into_any_element(),
            );
        }
        if let Some(asking) = &self.asking {
            let buttons = asking.options.iter().enumerate().map(|(i, option)| {
                let (request, id) = (asking.request.clone(), option.id.clone());
                let allow = option.kind.starts_with("allow");
                let button = if i == 0 && allow {
                    ui::primary_button(("permit", i), option.name.clone(), true, &theme)
                } else {
                    ui::button(("permit", i), option.name.clone(), &theme)
                };
                button.on_press(
                    &theme,
                    cx.listener(move |_, _: &(), _, cx| {
                        let option = (!id.is_empty()).then(|| id.clone());
                        cx.emit(DrawerEvent::Permit { request: request.clone(), option })
                    }),
                )
            });
            out.push(
                ui::card(&theme)
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_color(theme.foreground).child(format!("It asks: {}", asking.title)))
                    .child(div().flex().flex_wrap().gap(px(6.)).children(buttons))
                    .into_any_element(),
            );
        }
        if !self.task_said.trim().is_empty() {
            out.push(self.markdown(&self.task_said.clone(), task, cx));
        }
        let footer = match &self.task_done {
            None => div().flex().gap(px(8.)).child(
                ui::button("task-stop", "Stop", &theme)
                    .on_press(&theme, cx.listener(|_, _: &(), _, cx| cx.emit(DrawerEvent::StopTask))),
            ),
            Some(Ok(0)) => div().text_color(theme.muted).child("Done: nothing changed."),
            Some(Ok(n)) => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().text_color(theme.muted).child(if *n == 1 {
                    "1 file changed".to_string()
                } else {
                    format!("{n} files changed")
                }))
                .child(
                    ui::primary_button("task-review", "Review the Changes", true, &theme)
                        .on_press(&theme, cx.listener(|_, _: &(), _, cx| cx.emit(DrawerEvent::Review))),
                ),
            Some(Err(why)) => div().text_color(theme.error).child(why.clone()),
        };
        out.push(footer.mt(px(6.)).into_any_element());
        out
    }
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let provider = cx.global::<Settings>().ai.active().label();
        let mode_chip = |id: &'static str, label: &'static str, mode: Mode, cx: &mut Context<Self>| {
            let on = self.mode == mode;
            ui::segment(on, &theme).id(id).cursor_pointer().child(label).on_press(
                &theme,
                cx.listener(move |this, _: &(), window, cx| {
                    this.set_mode(mode, cx);
                    this.focus_input(window, cx);
                }),
            )
        };
        let header = div()
            .flex_none()
            .h(px(40.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(theme.hairline)
            .child(ui::segmented(&theme).child(mode_chip("drawer-ask", "Ask", Mode::Ask, cx)).child(mode_chip(
                "drawer-task",
                "Task",
                Mode::Task,
                cx,
            )))
            .child(div().flex_1())
            .child(div().text_size(px(ui::T_SM)).text_color(theme.faint).child(provider))
            .child(ui::icon_button("drawer-new", "icons/plus.svg", "New conversation", &theme).on_press(
                &theme,
                cx.listener(|this, _: &(), window, cx| {
                    this.new_conversation();
                    this.focus_input(window, cx);
                    cx.notify();
                }),
            ))
            .child(
                ui::icon_button("drawer-close", "icons/x.svg", "Close", &theme)
                    .on_press(&theme, cx.listener(|_, _: &(), _, cx| cx.emit(DrawerEvent::Close))),
            );
        let body: Vec<AnyElement> = match self.mode {
            Mode::Ask if self.messages.is_empty() => {
                let mut hints = vec![
                    div()
                        .text_color(theme.muted)
                        .child("Ask about the file shown, its selection, or the project. @ adds a file. Code in answers has Apply.")
                        .into_any_element(),
                ];
                if !self.earlier.is_empty() {
                    hints.push(
                        div()
                            .mt(px(14.))
                            .text_size(px(ui::T_SM))
                            .text_color(theme.faint)
                            .child("Earlier")
                            .into_any_element(),
                    );
                    for (i, conversation) in self.earlier.iter().enumerate().take(6) {
                        let title = conversation.first().map(|m| m.text.clone()).unwrap_or_default();
                        hints.push(
                            div()
                                .id(("earlier", i))
                                .truncate()
                                .text_size(px(ui::T_SM))
                                .text_color(theme.muted)
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme.foreground))
                                .child(title)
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
        ui::controls(div())
            .key_context("AiDrawer")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::send))
            .on_action(cx.listener(|_, _: &CloseDrawer, _, cx| cx.emit(DrawerEvent::Close)))
            .on_action(cx.listener(|this, _: &AskMode, window, cx| {
                this.set_mode(Mode::Ask, cx);
                this.focus_input(window, cx);
            }))
            .on_action(cx.listener(|this, _: &TaskMode, window, cx| {
                this.set_mode(Mode::Task, cx);
                this.focus_input(window, cx);
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.surface)
            .border_l_1()
            .border_color(theme.hairline)
            .text_size(px(ui::T_MD))
            .child(header)
            .child(
                div()
                    .id("drawer-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(body),
            )
            .child(
                // (Its width said outright: left to the layout, it shrank to its field's text.)
                div()
                    .flex_none()
                    .w(gpui::px(ui::zoomed(WIDTH, cx) - 1.))
                    .flex()
                    .flex_col()
                    .p(px(10.))
                    .border_t_1()
                    .border_color(theme.hairline)
                    .child(
                        ui::field(&theme)
                            .w_full()
                            .h_auto()
                            .min_h(px(36.))
                            .py(px(6.))
                            .child(div().flex_1().min_w_0().child(self.input.clone())),
                    )
                    .child(div().mt(px(4.)).text_size(px(ui::T_XS)).text_color(theme.faint).child(hint)),
            )
    }
}
