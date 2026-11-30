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
    /// A step begun (reading, editing, running…): its id, what it says it does, its kind.
    Step { id: String, title: String, kind: String },
    /// A step's state changed: "in_progress", "completed", "failed" (and a new title).
    StepState { id: String, status: String, title: Option<String> },
    /// Its plan, each entry and its state ("pending", "in_progress", "completed").
    Plan(Vec<(String, String)>),
    /// May it do this? `request` answers it (see [`Session::answer_permission`]).
    Permission { request: Value, title: String, options: Vec<PermissionOption> },
    /// A file it wrote (in the project).
    Wrote(PathBuf),
    /// The prompt's turn ended: why ("end_turn", "cancelled", "max_tokens"…).
    Done(String),
    /// Something went wrong, said for people.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PermissionOption {
    pub id: String,
    pub name: String,
    /// "allow_once", "allow_always", "reject_once", "reject_always".
    pub kind: String,
}

/// A running agent and its one session in `root`.
pub struct Session {
    child: Mutex<Child>,
    stdin: Arc<Mutex<ChildStdin>>,
    next_id: Mutex<u64>,
    /// Requests sent, waiting for their answer.
    pending: Arc<Mutex<HashMap<u64, std::sync::mpsc::Sender<Result<Value, String>>>>>,
    session_id: Mutex<Option<String>>,
    pub root: PathBuf,
    /// Who hears what the agent says now (each question or task its own).
    listener: Mutex<Option<futures::channel::mpsc::UnboundedSender<AcpEvent>>>,
    pub label: &'static str,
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
    #[cfg(test)]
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
        Ok(())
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
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(stdin, "{message}");
        let _ = stdin.flush();
    }

    /// The agent's lines: answers to requests, what it tells, what it asks.
    fn read(self: Arc<Self>, out: impl BufRead) {
        for line in out.lines() {
            let Ok(line) = line else { break };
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
                vec![AcpEvent::Permission { request: id.clone(), title, options }]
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
            [AcpEvent::Step { id: "t1".into(), title: "Read main.rs".into(), kind: "read".into() }]
        );
        let plan = json!({ "sessionUpdate": "plan", "entries": [{ "content": "Write tests", "status": "pending" }] });
        assert_eq!(updates(&plan), [AcpEvent::Plan(vec![("Write tests".into(), "pending".into())])]);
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
}
