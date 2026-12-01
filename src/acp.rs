//! Agents that speak the Agent Client Protocol (ACP: JSON-RPC 2.0, a message a line, over
//! the agent's stdin and stdout): Antigravity (`agy acp`, which took Gemini CLI's place) or any other. The
//! person's own program, signed in by them: Null starts it in the project, asks, shows what
//! it says and does, answers its questions (may it run this?), and reads and writes the
//! project's files for it, inside the project only.
//!
//! Protocol version 1: `initialize`, `session/new`, `session/prompt`, `session/cancel`;
//! from the agent, `session/update` (its words, thoughts, tool calls, plan),
//! `session/request_permission`, `fs/read_text_file`, `fs/write_text_file`.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{Arc, Mutex};

/// What happens in a session, as the agent says it.
#[derive(Clone, Debug, PartialEq)]
pub enum AcpEvent {
    /// Some of its answer.
    Text(String),
    /// Some of its thinking (shown quieter).
    Thought(String),
    /// A step begun (reading, editing, running…): its id, what it says it does, its kind,
    /// and the command line when it runs one.
    Step { id: String, title: String, kind: String, command: Option<String> },
    /// A step's state changed: "in_progress", "completed", "failed" (and a new title).
    StepState { id: String, status: String, title: Option<String> },
    /// Its plan, each entry and its state ("pending", "in_progress", "completed").
    Plan(Vec<(String, String)>),
    /// May it do this? `request` answers it (see [`Session::answer_permission`]). What it
    /// would run, or the change it would make, when it says.
    Permission { request: Value, title: String, options: Vec<PermissionOption>, detail: Detail },
    /// A file it wrote (in the project).
    Wrote(PathBuf),
    /// The prompt's turn ended: why ("end_turn", "cancelled", "max_tokens"…).
    Done(String),
    /// Something went wrong, said for people.
    Failed(String),
}

/// What a step or a question is about, beyond its title.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    /// A command line it runs.
    pub command: Option<String>,
    /// Changes to files: the path, the text there before (empty: a new file), after.
    pub diffs: Vec<(PathBuf, String, String)>,
}

/// One of the agent's settings (its model, how much it thinks, how freely it acts): what
/// it's set to and what it can be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigOption {
    pub id: String,
    pub current: String,
    /// Each value and its name.
    pub values: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PermissionOption {
    pub id: String,
    pub name: String,
    /// "allow_once", "allow_always", "reject_once", "reject_always".
    pub kind: String,
}

/// Where the answer to a request goes.
type Answer = std::sync::mpsc::Sender<Result<Value, String>>;

/// A running agent and its one session in `root`.
pub struct Session {
    child: Mutex<Child>,
    stdin: Arc<Mutex<ChildStdin>>,
    next_id: Mutex<u64>,
    /// Requests sent, waiting for their answer.
    pending: Arc<Mutex<HashMap<u64, Answer>>>,
    session_id: Mutex<Option<String>>,
    pub root: PathBuf,
    /// Who hears what the agent says now (each question or task its own).
    listener: Mutex<Option<futures::channel::mpsc::UnboundedSender<AcpEvent>>>,
    pub label: &'static str,
    /// Its settings, as the last session opened said them.
    options: Mutex<Vec<ConfigOption>>,
    /// The conversation the session holds (see [`Session::thread`]); None while unused.
    thread: Mutex<Option<u64>>,
}

/// The program and arguments that start an agent's ACP side.
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub program: String,
    pub args: Vec<String>,
    pub label: &'static str,
}

impl Agent {
    pub fn antigravity() -> Self {
        Agent { program: "agy".into(), args: vec!["acp".into()], label: "Antigravity" }
    }

    /// Any other, from settings: `"command": "my-agent --acp"`.
    pub fn other(command: &str) -> Option<Self> {
        let mut words = command.split_whitespace().map(str::to_string);
        let program = words.next()?;
        Some(Agent { program, args: words.collect(), label: "ACP agent" })
    }
}

impl Session {
    #[cfg(all(test, unix))]
    /// Starts `agent` in `root`, says hello, opens a session. Blocking (seconds at most,
    /// unless the agent hangs): run it off the window's thread. `events` hears what it says.
    pub fn start(
        agent: &Agent,
        root: &Path,
        events: futures::channel::mpsc::UnboundedSender<AcpEvent>,
    ) -> Result<Arc<Session>, String> {
        let session = Self::launch(agent, root)?;
        session.listen(events);
        session.renew()?;
        Ok(session)
    }

    /// The agent started and greeted, no session open yet (see [`Session::renew`]).
    pub fn launch(agent: &Agent, root: &Path) -> Result<Arc<Session>, String> {
        let program = crate::ai::find_cli(&agent.program).ok_or_else(|| {
            format!("{} isn't installed (no `{}` on this computer's PATH).", agent.label, agent.program)
        })?;
        let mut child = crate::tools::command(program)
            .args(&agent.args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Couldn't start {}: {e}", agent.label))?;
        let stdin = child.stdin.take().ok_or("No way to talk to the agent")?;
        let stdout = child.stdout.take().ok_or("No way to hear the agent")?;
        let session = Arc::new(Session {
            child: Mutex::new(child),
            stdin: Arc::new(Mutex::new(stdin)),
            next_id: Mutex::new(1),
            pending: Arc::default(),
            session_id: Mutex::new(None),
            root: root.to_path_buf(),
            listener: Mutex::new(None),
            label: agent.label,
            options: Mutex::default(),
            thread: Mutex::default(),
        });
        let reader = session.clone();
        std::thread::Builder::new()
            .name("acp".into())
            .spawn(move || reader.read(BufReader::new(stdout)))
            .map_err(|e| e.to_string())?;
        session.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": { "fs": { "readTextFile": true, "writeTextFile": true }, "terminal": false },
                "clientInfo": { "name": "null", "version": env!("CARGO_PKG_VERSION") },
            }),
        )?;
        Ok(session)
    }

    /// Who hears the agent from now on.
    pub fn listen(&self, events: futures::channel::mpsc::UnboundedSender<AcpEvent>) {
        *self.listener.lock().unwrap_or_else(|e| e.into_inner()) = Some(events);
    }

    /// A new session (a fresh conversation) with the agent already running.
    pub fn renew(&self) -> Result<(), String> {
        let made = self.request("session/new", json!({ "cwd": self.root, "mcpServers": [] })).map_err(|e| {
            // Not signed in: said so, with what to do.
            if e.to_lowercase().contains("auth") {
                format!("{} needs you to sign in first: start it once in a terminal and sign in there.", self.label)
            } else {
                e
            }
        })?;
        let id = made["sessionId"].as_str().ok_or("The agent opened no session")?.to_string();
        *self.session_id.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
        *self.options.lock().unwrap_or_else(|e| e.into_inner()) = config_options(&made);
        *self.thread.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(())
    }

    /// The agent's settings (model, thinking, mode), as its session says them.
    pub fn options(&self) -> Vec<ConfigOption> {
        self.options.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Sets one of them ("model", "thought_level", "mode") for this session, if the agent
    /// has it and it isn't so already. Older agents' `session/set_model` and
    /// `session/set_mode` when the general way is refused.
    pub fn set_option(&self, option: &str, value: &str) -> Result<(), String> {
        let id = self.id().ok_or("No session")?;
        let known = self.options();
        let Some(had) = known.iter().find(|o| o.id == option) else { return Ok(()) };
        if had.current == value {
            return Ok(());
        }
        if !had.values.iter().any(|(v, _)| v == value) {
            return Err(format!("{} has no {option} “{value}”.", self.label));
        }
        let set = self
            .request("session/set_config_option", json!({ "sessionId": id, "configId": option, "value": value }))
            .or_else(|e| match option {
                "model" => self.request("session/set_model", json!({ "sessionId": id, "modelId": value })),
                "mode" => self.request("session/set_mode", json!({ "sessionId": id, "modeId": value })),
                _ => Err(e),
            })?;
        let mut options = self.options.lock().unwrap_or_else(|e| e.into_inner());
        // (The answer may carry them all again; else the one set.)
        let told = config_options(&set);
        if !told.is_empty() {
            *options = told;
        } else if let Some(o) = options.iter_mut().find(|o| o.id == option) {
            o.current = value.to_string();
        }
        Ok(())
    }

    /// Which conversation the session holds: a question carrying on the same one is asked
    /// in it (the agent remembers the rest), another starts a new session. A session opened
    /// and not used yet takes whichever comes. True when `thread` can carry on here.
    pub fn take_for(&self, thread: u64) -> bool {
        let mut held = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        match *held {
            Some(t) => t == thread,
            None => {
                *held = Some(thread);
                true
            }
        }
    }

    /// Whether a session is open and nothing was asked in it yet.
    pub fn unused(&self) -> bool {
        self.id().is_some() && self.thread.lock().unwrap_or_else(|e| e.into_inner()).is_none()
    }

    /// Whether the agent's program still runs.
    pub fn alive(&self) -> bool {
        self.child.lock().unwrap_or_else(|e| e.into_inner()).try_wait().is_ok_and(|done| done.is_none())
    }

    fn id(&self) -> Option<String> {
        self.session_id.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Asks: blocks until this turn ends (its events come meanwhile).
    pub fn prompt(&self, text: &str) -> Result<String, String> {
        let id = self.id().ok_or("No session")?;
        let done =
            self.request("session/prompt", json!({ "sessionId": id, "prompt": [{ "type": "text", "text": text }] }))?;
        Ok(done["stopReason"].as_str().unwrap_or("end_turn").to_string())
    }

    /// Stops the turn going on.
    pub fn cancel(&self) {
        if let Some(id) = self.id() {
            self.send(&json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": id } }));
        }
    }

    /// The answer to a permission asked: the option picked, or None (cancelled).
    pub fn answer_permission(&self, request: &Value, option: Option<&str>) {
        let outcome = match option {
            Some(id) => json!({ "outcome": "selected", "optionId": id }),
            None => json!({ "outcome": "cancelled" }),
        };
        self.send(&json!({ "jsonrpc": "2.0", "id": request.clone(), "result": { "outcome": outcome } }));
    }

    fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = {
            let mut next = self.next_id.lock().unwrap_or_else(|e| e.into_inner());
            *next += 1;
            *next
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).insert(id, tx);
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        rx.recv().map_err(|_| "The agent stopped".to_string())?
    }

    fn send(&self, message: &Value) {
        trace("→", &message.to_string());
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(stdin, "{message}");
        let _ = stdin.flush();
    }

    /// The agent's lines: answers to requests, what it tells, what it asks.
    fn read(self: Arc<Self>, out: impl BufRead) {
        for line in out.lines() {
            let Ok(line) = line else { break };
            trace("←", &line);
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            let method = message["method"].as_str();
            match (method, message.get("id")) {
                // An answer to one of ours.
                (None, Some(id)) => {
                    let Some(id) = id.as_u64() else { continue };
                    if let Some(tx) = self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&id) {
                        let result = match message.get("error") {
                            Some(error) => Err(error["message"].as_str().unwrap_or("The agent refused").to_string()),
                            None => Ok(message["result"].clone()),
                        };
                        let _ = tx.send(result);
                    }
                }
                (Some(method), id) => {
                    for event in self.handle(method, &message["params"], id) {
                        if let Some(events) = self.listener.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                            events.unbounded_send(event).ok();
                        }
                    }
                }
                _ => {}
            }
        }
        // Gone: whatever waits, told.
        for (_, tx) in self.pending.lock().unwrap_or_else(|e| e.into_inner()).drain() {
            let _ = tx.send(Err("The agent stopped".into()));
        }
    }

    /// What the agent says or asks; requests other than permissions are answered here.
    fn handle(&self, method: &str, params: &Value, id: Option<&Value>) -> Vec<AcpEvent> {
        match method {
            "session/update" => updates(&params["update"]),
            "session/request_permission" => {
                let Some(id) = id else { return Vec::new() };
                let title = params["toolCall"]["title"].as_str().unwrap_or("Do something").to_string();
                let options = params["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| PermissionOption {
                        id: o["optionId"].as_str().unwrap_or_default().to_string(),
                        name: o["name"].as_str().unwrap_or_default().to_string(),
                        kind: o["kind"].as_str().unwrap_or_default().to_string(),
                    })
                    .collect();
                let detail = detail_of(&params["toolCall"]);
                vec![AcpEvent::Permission { request: id.clone(), title, options, detail }]
            }
            "fs/read_text_file" => {
                let Some(id) = id else { return Vec::new() };
                let answer = match self.inside(params["path"].as_str().unwrap_or_default()) {
                    Some(path) => match std::fs::read_to_string(&path) {
                        Ok(text) => {
                            Ok(json!({ "content": lines_of(&text, params["line"].as_u64(), params["limit"].as_u64()) }))
                        }
                        Err(e) => Err(e.to_string()),
                    },
                    None => Err("Only files in the project".to_string()),
                };
                self.reply(id, answer);
                Vec::new()
            }
            "fs/write_text_file" => {
                let Some(id) = id else { return Vec::new() };
                let path = self.inside(params["path"].as_str().unwrap_or_default());
                let content = params["content"].as_str().unwrap_or_default();
                let written = match &path {
                    // (Its folder made, as an editor saving a new file does.)
                    Some(path) => path
                        .parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|()| std::fs::write(path, content))
                        .map_err(|e| e.to_string()),
                    None => Err("Only files in the project".to_string()),
                };
                let ok = written.is_ok();
                self.reply(id, written.map(|()| Value::Null));
                match (ok, path) {
                    (true, Some(path)) => vec![AcpEvent::Wrote(path)],
                    _ => Vec::new(),
                }
            }
            _ => {
                // Something asked that Null doesn't do: said so, so it doesn't wait.
                if let Some(id) = id {
                    self.send(
                        &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Not supported" } }),
                    );
                }
                Vec::new()
            }
        }
    }

    fn reply(&self, id: &Value, answer: Result<Value, String>) {
        let message = match answer {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(message) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } }),
        };
        self.send(&message);
    }

    /// `path` if it's inside the project (as given, or after its links), else None.
    fn inside(&self, path: &str) -> Option<PathBuf> {
        let path = Path::new(path);
        let path = if path.is_absolute() { path.to_path_buf() } else { self.root.join(path) };
        if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return None;
        }
        let root = dunce::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        // (A new file: its folder's real place.)
        let real = dunce::canonicalize(&path)
            .or_else(|_| {
                path.parent()
                    .map_or(Err(std::io::ErrorKind::NotFound.into()), dunce::canonicalize)
                    .map(|p| p.join(path.file_name().unwrap_or_default()))
            })
            .ok()?;
        real.starts_with(&root).then_some(real)
    }
}

impl Session {
    /// Ends the agent's program (its reader then lets the session go).
    #[cfg(test)]
    pub fn stop(&self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// With `NULL_ACP_LOG=<file>`: every line to and from agents, written down there (to see
/// what an agent says and asks; nothing of it is kept otherwise).
fn trace(way: &str, line: &str) {
    if let Some(path) = std::env::var_os("NULL_ACP_LOG")
        && let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = writeln!(file, "{way} {line}");
    }
}

/// A `session/new` (or a setting's) answer's settings: `configOptions`, else the older
/// `models` and `modes`.
fn config_options(made: &Value) -> Vec<ConfigOption> {
    let values = |list: &Value, id: &str, name: &str| -> Vec<(String, String)> {
        list.as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                let value = v[id].as_str()?.to_string();
                let name = v[name].as_str().map_or_else(|| value.clone(), str::to_string);
                Some((value, name))
            })
            .collect()
    };
    let mut out: Vec<ConfigOption> = made["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            Some(ConfigOption {
                id: o["id"].as_str()?.to_string(),
                current: o["currentValue"].as_str().unwrap_or_default().to_string(),
                values: values(&o["options"], "value", "name"),
            })
        })
        .collect();
    if !out.iter().any(|o| o.id == "model") && made["models"].is_object() {
        out.push(ConfigOption {
            id: "model".into(),
            current: made["models"]["currentModelId"].as_str().unwrap_or_default().to_string(),
            values: values(&made["models"]["availableModels"], "modelId", "name"),
        });
    }
    if !out.iter().any(|o| o.id == "mode") && made["modes"].is_object() {
        out.push(ConfigOption {
            id: "mode".into(),
            current: made["modes"]["currentModeId"].as_str().unwrap_or_default().to_string(),
            values: values(&made["modes"]["availableModes"], "id", "name"),
        });
    }
    out
}

/// A tool call's command line (when it runs one) and the changes it makes (when it says).
fn detail_of(call: &Value) -> Detail {
    let input = &call["rawInput"];
    let command = ["CommandLine", "command", "commandLine", "cmd"]
        .iter()
        .find_map(|k| match &input[k] {
            Value::String(s) => Some(s.clone()),
            Value::Array(parts) => Some(parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
            _ => None,
        })
        .or_else(|| (call["kind"] == "execute").then(|| call["title"].as_str().map(str::to_string)).flatten())
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
    let diffs = call["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["type"] == "diff")
        .filter_map(|c| {
            Some((
                PathBuf::from(c["path"].as_str()?),
                c["oldText"].as_str().unwrap_or_default().to_string(),
                c["newText"].as_str().unwrap_or_default().to_string(),
            ))
        })
        .collect();
    Detail { command, diffs }
}

/// A file's text from `line` (1-based), `limit` lines of it.
fn lines_of(text: &str, line: Option<u64>, limit: Option<u64>) -> String {
    if line.is_none() && limit.is_none() {
        return text.to_string();
    }
    let skip = line.unwrap_or(1).saturating_sub(1) as usize;
    let take = limit.map_or(usize::MAX, |l| l as usize);
    text.split_inclusive('\n').skip(skip).take(take).collect()
}

/// A `session/update`'s events.
fn updates(update: &Value) -> Vec<AcpEvent> {
    let text = |v: &Value| v["content"]["text"].as_str().map(str::to_string);
    match update["sessionUpdate"].as_str() {
        Some("agent_message_chunk") => text(update).map(AcpEvent::Text).into_iter().collect(),
        Some("agent_thought_chunk") => text(update).map(AcpEvent::Thought).into_iter().collect(),
        Some("tool_call") => vec![AcpEvent::Step {
            id: update["toolCallId"].as_str().unwrap_or_default().to_string(),
            title: update["title"].as_str().unwrap_or("A step").to_string(),
            kind: update["kind"].as_str().unwrap_or("other").to_string(),
            command: detail_of(update).command,
        }],
        Some("tool_call_update") => vec![AcpEvent::StepState {
            id: update["toolCallId"].as_str().unwrap_or_default().to_string(),
            status: update["status"].as_str().unwrap_or("in_progress").to_string(),
            title: update["title"].as_str().map(str::to_string),
        }],
        Some("plan") => vec![AcpEvent::Plan(
            update["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| {
                    (
                        e["content"].as_str().unwrap_or_default().to_string(),
                        e["status"].as_str().unwrap_or("pending").to_string(),
                    )
                })
                .collect(),
        )],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_become_events() {
        let chunk = json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Hi" } });
        assert_eq!(updates(&chunk), [AcpEvent::Text("Hi".into())]);
        let call = json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Read main.rs", "kind": "read" });
        assert_eq!(
            updates(&call),
            [AcpEvent::Step { id: "t1".into(), title: "Read main.rs".into(), kind: "read".into(), command: None }]
        );
        let run = json!({ "sessionUpdate": "tool_call", "toolCallId": "t2", "kind": "execute", "title": "ls",
            "rawInput": { "CommandLine": "ls -la", "WaitMsBeforeAsync": 5000 } });
        assert!(matches!(&updates(&run)[0], AcpEvent::Step { command: Some(c), .. } if c == "ls -la"));
        let plan = json!({ "sessionUpdate": "plan", "entries": [{ "content": "Write tests", "status": "pending" }] });
        assert_eq!(updates(&plan), [AcpEvent::Plan(vec![("Write tests".into(), "pending".into())])]);
    }

    /// As Antigravity says them (cut down from what it sent).
    #[test]
    fn its_settings_and_what_it_asks_about() {
        let made = json!({
            "sessionId": "s",
            "models": { "currentModelId": "neon-high", "availableModels": [{ "modelId": "neon-high", "name": "Neon (High)" }] },
            "modes": { "currentModeId": "default", "availableModes": [{ "id": "default", "name": "Default" }, { "id": "auto", "name": "Auto" }] },
            "configOptions": [
                { "id": "model", "currentValue": "neon", "options": [{ "value": "neon", "name": "Neon" }, { "value": "carbon", "name": "Carbon" }] },
                { "id": "thought_level", "currentValue": "high", "options": [{ "value": "low", "name": "Low" }, { "value": "high", "name": "High" }] }
            ]
        });
        let options = config_options(&made);
        assert_eq!(options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["model", "thought_level", "mode"]);
        assert_eq!(options[0].values[1], ("carbon".to_string(), "Carbon".to_string()));
        assert_eq!(options[2].current, "default");
        let older = config_options(&json!({ "models": made["models"].clone() }));
        assert_eq!(older[0].values, [("neon-high".to_string(), "Neon (High)".to_string())]);
        let edit = json!({ "kind": "edit", "title": "File notes.txt",
            "content": [{ "type": "diff", "path": "/p/notes.txt", "oldText": "one", "newText": "one\ntwo" }] });
        assert_eq!(
            detail_of(&edit),
            Detail { command: None, diffs: vec![("/p/notes.txt".into(), "one".into(), "one\ntwo".into())] }
        );
        let run = json!({ "kind": "execute", "title": "Run", "rawInput": { "command": ["cargo", "test"] } });
        assert_eq!(detail_of(&run).command.as_deref(), Some("cargo test"));
    }

    #[test]
    fn a_files_lines_as_asked() {
        assert_eq!(lines_of("a\nb\nc\n", Some(2), Some(1)), "b\n");
        assert_eq!(lines_of("a\nb\n", None, None), "a\nb\n");
    }

    /// A stand-in agent (a shell script speaking ACP): hello, a session, a prompt whose
    /// turn reads a file, asks permission, writes one, says something and ends.
    #[test]
    #[cfg(unix)]
    fn a_session_with_a_stand_in_agent() {
        let dir = crate::tools::test_dir("acp-session");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.txt"), "one\ntwo\n").unwrap();
        // The agent: answers by the ids it reads (1 is skipped: requests start at 2).
        let script = r#"#!/bin/sh
read -r line; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"protocolVersion":1}}'
read -r line; printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"sessionId":"s1"}}'
read -r line
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"tool_call","toolCallId":"t1","title":"Read a.txt","kind":"read"}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":100,"method":"fs/read_text_file","params":{"sessionId":"s1","path":"src/a.txt","line":2,"limit":1}}'
read -r answer; printf '%s\n' "$answer" > read-answer.json
printf '%s\n' '{"jsonrpc":"2.0","id":101,"method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"toolCallId":"t2","title":"Write b.txt"},"options":[{"optionId":"yes","name":"Allow","kind":"allow_once"}]}}'
read -r answer; printf '%s\n' "$answer" > permission-answer.json
printf '%s\n' '{"jsonrpc":"2.0","id":102,"method":"fs/write_text_file","params":{"sessionId":"s1","path":"src/b.txt","content":"new\n"}}'
read -r answer
printf '%s\n' '{"jsonrpc":"2.0","id":103,"method":"fs/write_text_file","params":{"sessionId":"s1","path":"../outside.txt","content":"no"}}'
read -r answer; printf '%s\n' "$answer" > outside-answer.json
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done."}}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}'
read -r line
"#;
        let agent_path = dir.join("agent.txt");
        std::fs::write(&agent_path, script).unwrap();
        let agent = Agent { program: "sh".into(), args: vec![agent_path.display().to_string()], label: "Stand-in" };
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let session = Session::start(&agent, &dir, tx).expect("started");
        // The permission is answered as it comes, by another thread, as the window would.
        let answering = session.clone();
        let listener = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for event in futures::executor::block_on_stream(rx) {
                if let AcpEvent::Permission { request, .. } = &event {
                    answering.answer_permission(request, Some("yes"));
                }
                let done = matches!(event, AcpEvent::Done(_));
                seen.push(event);
                if done || seen.len() > 20 {
                    break;
                }
            }
            seen
        });
        assert_eq!(session.prompt("Write b").unwrap(), "end_turn");
        session.stop();
        let _ = listener;
        assert_eq!(std::fs::read_to_string(dir.join("src/b.txt")).unwrap(), "new\n");
        assert!(!dir.parent().unwrap().join("outside.txt").exists(), "nothing written outside");
        let read = std::fs::read_to_string(dir.join("read-answer.json")).unwrap();
        assert!(read.contains(r#""content":"two\n""#), "{read}");
        let permission = std::fs::read_to_string(dir.join("permission-answer.json")).unwrap();
        assert!(permission.contains(r#""optionId":"yes""#), "{permission}");
        let outside = std::fs::read_to_string(dir.join("outside-answer.json")).unwrap();
        assert!(outside.contains("error"), "{outside}");
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// With the person's own Antigravity, signed in: `cargo test antigravity_answers -- --ignored
/// --nocapture`. One short question, in an empty folder.
#[cfg(test)]
mod live_tests {
    use super::*;

    #[test]
    #[ignore]
    fn antigravity_answers() {
        let dir = crate::tools::test_dir("acp-live");
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let session = Session::launch(&Agent::antigravity(), &dir).expect("agy started");
        session.listen(tx.clone());
        session.renew().expect("a session");
        let asking = session.clone();
        let done = std::thread::spawn(move || asking.prompt("Reply with exactly one word: pong"));
        let reason = done.join().unwrap();
        drop(tx);
        session.listen(futures::channel::mpsc::unbounded().0);
        let mut text = String::new();
        let mut other = Vec::new();
        for event in futures::executor::block_on_stream(rx) {
            match event {
                AcpEvent::Text(t) => text.push_str(&t),
                e => other.push(format!("{e:?}")),
            }
        }
        println!("stop: {reason:?}\ntext: {text:?}\nother: {other:?}");
        session.stop();
        std::fs::remove_dir_all(&dir).ok();
        assert!(text.to_lowercase().contains("pong"), "{text}");
    }

    /// What Antigravity does with a small job: run with NULL_ACP_LOG to see every line.
    /// Its permissions are answered with the first option (allow once).
    #[test]
    #[ignore]
    fn antigravity_does_a_small_job() {
        let dir = crate::tools::test_dir("acp-live-job");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), "one\n").unwrap();
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let session = Session::launch(&Agent::antigravity(), &dir).expect("agy started");
        session.listen(tx);
        session.renew().expect("a session");
        let asking = session.clone();
        let done = std::thread::spawn(move || {
            asking.prompt("Add a line \"two\" to notes.txt, then run `ls` in a terminal and tell me what it printed.")
        });
        let answering = session.clone();
        let seen = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for event in futures::executor::block_on_stream(rx) {
                if let AcpEvent::Permission { request, options, .. } = &event {
                    answering.answer_permission(request, options.first().map(|o| o.id.as_str()));
                }
                seen.push(format!("{event:?}"));
            }
            seen
        });
        let reason = done.join().unwrap();
        println!("stop: {reason:?}");
        println!("notes.txt: {:?}", std::fs::read_to_string(dir.join("notes.txt")));
        session.listen(futures::channel::mpsc::unbounded().0);
        session.stop();
        let _ = seen;
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Its settings, set (a quicker model, little thinking, the mode asked for), then a
    /// job asked: what it does then, and how long each part takes. `NULL_ACP_MODE` picks
    /// the mode (plan by default).
    #[test]
    #[ignore]
    fn antigravity_settings_and_modes() {
        let dir = crate::tools::test_dir("acp-live-modes");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), "one\n").unwrap();
        let started = std::time::Instant::now();
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let session = Session::launch(&Agent::antigravity(), &dir).expect("agy started");
        println!("launched: {:?}", started.elapsed());
        session.listen(tx);
        session.renew().expect("a session");
        println!("session: {:?}", started.elapsed());
        for option in session.options() {
            println!("{} = {} of {:?}", option.id, option.current, option.values);
        }
        let mode = std::env::var("NULL_ACP_MODE").unwrap_or_else(|_| "plan".into());
        println!("model: {:?}", session.set_option("model", "gemini-4-carbon"));
        println!("thinking: {:?}", session.set_option("thought_level", "low"));
        println!("mode: {:?}", session.set_option("mode", &mode));
        println!("set: {:?}", started.elapsed());
        let asking = session.clone();
        let done = std::thread::spawn(move || {
            asking.prompt("Add a line \"two\" to notes.txt, then run `ls` and tell me what it printed.")
        });
        let answering = session.clone();
        let seen = std::thread::spawn(move || {
            for event in futures::executor::block_on_stream(rx) {
                if let AcpEvent::Permission { request, options, .. } = &event {
                    let no = options.iter().find(|o| o.kind.starts_with("reject")).map(|o| o.id.as_str());
                    answering.answer_permission(request, no);
                }
                println!("{:?} {event:?}", started.elapsed());
            }
        });
        let reason = done.join().unwrap();
        println!("stop: {reason:?} at {:?}", started.elapsed());
        println!("notes.txt: {:?}", std::fs::read_to_string(dir.join("notes.txt")));
        // A short follow-up in the same session: how long it takes once going.
        let again = std::time::Instant::now();
        println!("follow-up: {:?} in {:?}", session.prompt("Reply with exactly one word: pong"), again.elapsed());
        session.listen(futures::channel::mpsc::unbounded().0);
        session.stop();
        let _ = seen;
        std::fs::remove_dir_all(&dir).ok();
    }
}
