//! A minimal Language Server Protocol client: JSON-RPC over a child process's stdio.

pub mod log;
pub mod node;
pub mod servers;
pub mod store;

use futures::channel::{mpsc, oneshot};
use lsp_types::notification::Notification;
use lsp_types::request::Request;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

/// Something the server sent that isn't a reply to one of our requests.
pub enum ServerMessage {
    Notification { method: String, params: Value },
    Request { id: Value, method: String, params: Value },
}

type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, String>>>>>;

/// Whether a server is one of Python's (it runs with the project's environment).
pub fn is_python_server(name: &str) -> bool {
    matches!(name, "pyright" | "pyright-langserver" | "basedpyright" | "pylsp" | "ruff" | "jedi-language-server")
}

/// What a server needs set to start: marksman (.NET) stops at once without the ICU library,
/// which minimal Linux installs (WSL's Ubuntu) lack, and doesn't use it.
pub fn variables_for(name: &str) -> &'static [(&'static str, &'static str)] {
    match name {
        "marksman" => &[("DOTNET_SYSTEM_GLOBALIZATION_INVARIANT", "1")],
        _ => &[],
    }
}

/// With `NULL_LSP_LOG=/some/file` set, every message to and from language
/// servers is appended there. For figuring out why a server misbehaves.
fn trace(direction: &str, message: &str) {
    static LOG: std::sync::OnceLock<Option<Mutex<std::fs::File>>> = std::sync::OnceLock::new();
    let log = LOG.get_or_init(|| {
        let path = std::env::var_os("NULL_LSP_LOG")?;
        std::fs::OpenOptions::new().create(true).append(true).open(path).ok().map(Mutex::new)
    });
    if let Some(file) = log {
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let short: String = message.chars().take(600).collect();
        let _ = writeln!(file.lock().unwrap(), "{:.3} {direction} {short}", time.as_secs_f64());
    }
}

pub struct LanguageServer {
    stdin: Mutex<ChildStdin>,
    child: Mutex<Child>,
    next_id: AtomicI64,
    pending: Pending,
    /// Whether it takes just the changed parts of a file, rather than all of it each time.
    incremental: AtomicBool,
    /// Whether it can format part of a file, not only all of it.
    range_formatting: AtomicBool,
    /// The names of its kinds of tokens (`function`, `struct`…) and of their modifiers,
    /// when it can say what each name in a file is.
    semantic_legend: Mutex<Option<Arc<SemanticLegend>>>,
    /// A server in WSL: file addresses translated both ways.
    addresses: Option<Addresses>,
}

/// What the numbers in a server's semantic tokens stand for.
pub struct SemanticLegend {
    pub types: Vec<String>,
    pub modifiers: Vec<String>,
}

impl LanguageServer {
    pub fn incremental(&self) -> bool {
        self.incremental.load(Ordering::Relaxed)
    }

    /// Reads, from what the server said it can do, how it wants file changes.
    pub fn set_capabilities(&self, capabilities: &lsp_types::ServerCapabilities) {
        use lsp_types::{TextDocumentSyncCapability as Sync, TextDocumentSyncKind as Kind};
        let kind = match &capabilities.text_document_sync {
            Some(Sync::Kind(kind)) => Some(*kind),
            Some(Sync::Options(options)) => options.change,
            None => None,
        };
        self.incremental.store(kind == Some(Kind::INCREMENTAL), Ordering::Relaxed);
        let ranges = match &capabilities.document_range_formatting_provider {
            Some(lsp_types::OneOf::Left(on)) => *on,
            Some(lsp_types::OneOf::Right(_)) => true,
            None => false,
        };
        self.range_formatting.store(ranges, Ordering::Relaxed);
        use lsp_types::SemanticTokensServerCapabilities as Tokens;
        let options = match &capabilities.semantic_tokens_provider {
            Some(Tokens::SemanticTokensOptions(o)) => Some(o),
            Some(Tokens::SemanticTokensRegistrationOptions(o)) => Some(&o.semantic_tokens_options),
            None => None,
        };
        let full = options.is_some_and(|o| {
            matches!(
                o.full,
                Some(
                    lsp_types::SemanticTokensFullOptions::Bool(true)
                        | lsp_types::SemanticTokensFullOptions::Delta { .. }
                )
            )
        });
        *self.semantic_legend.lock().unwrap() = options.filter(|_| full).map(|o| {
            Arc::new(SemanticLegend {
                types: o.legend.token_types.iter().map(|t| t.as_str().to_string()).collect(),
                modifiers: o.legend.token_modifiers.iter().map(|m| m.as_str().to_string()).collect(),
            })
        });
    }

    pub fn semantic_legend(&self) -> Option<Arc<SemanticLegend>> {
        self.semantic_legend.lock().unwrap().clone()
    }

    pub fn formats_ranges(&self) -> bool {
        self.range_formatting.load(Ordering::Relaxed)
    }

    /// Starts `program` in `root` and returns it with a stream of its messages.
    #[cfg(test)]
    pub fn spawn(
        program: &Path,
        args: &[&str],
        root: &Path,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<ServerMessage>)> {
        let name = program.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Self::spawn_named(program, args, root, &name)
    }

    /// As `spawn`, what it prints on its error output kept in the server log as `name`'s.
    pub fn spawn_named(
        program: &Path,
        args: &[&str],
        root: &Path,
        name: &str,
    ) -> io::Result<(Self, mpsc::UnboundedReceiver<ServerMessage>)> {
        // A folder inside WSL: the server runs there, in the folder's Linux path (its PATH
        // set there, with Null's folders).
        let wsl = crate::wsl::of(root);
        let server = crate::remote::of(root);
        let mut command = match &wsl {
            // A folder on a server: the server runs there, in the folder (through `env`, as
            // in WSL; `program` is its path there).
            _ if server.is_some() => {
                let server = server.as_ref().expect("checked");
                let set: Vec<String> = variables_for(name).iter().map(|(k, v)| format!("{k}={v}")).collect();
                let program = program.to_string_lossy();
                let with: Vec<&str> =
                    set.iter().map(String::as_str).chain([program.as_ref()]).chain(args.iter().copied()).collect();
                crate::remote::command(&server.host, Some(&server.path), "env", &with)
            }
            Some(wsl) => {
                // (Through `env`: what's set for wsl.exe doesn't reach Linux.)
                let set: Vec<String> = variables_for(name).iter().map(|(k, v)| format!("{k}={v}")).collect();
                let program = program.to_string_lossy();
                let with: Vec<&str> =
                    set.iter().map(String::as_str).chain([program.as_ref()]).chain(args.iter().copied()).collect();
                crate::wsl::command(&wsl.distro, Some(&wsl.linux), "env", &with)
            }
            None => {
                let mut command = crate::tools::command(program);
                command
                    .args(args)
                    .current_dir(root)
                    // Where Null looks for programs, so a server finds what it runs in turn (an
                    // npm package's `node`, Null's own when the computer has none).
                    .env("PATH", crate::tools::search_path())
                    .envs(variables_for(name).iter().copied())
                    // A Python project's own environment first, for Python's server (pyright
                    // reads its packages from there); other servers keep the PATH they'd have.
                    .envs(if is_python_server(name) {
                        crate::python_env::variables(root, Some(crate::tools::search_path()))
                    } else {
                        Vec::new()
                    });
                command
            }
        };
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let addresses = match (&server, &wsl) {
            (Some(server), _) => Addresses::for_server(&server.host),
            (None, Some(wsl)) => Some(Addresses::for_distro(&wsl.distro)),
            (None, None) => None,
        };
        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        // What it says about itself (why it fails, often): into the server log.
        if let Some(stderr) = child.stderr.take() {
            let name = name.to_string();
            std::thread::Builder::new().name("lsp-stderr".into()).spawn(move || {
                use std::io::BufRead;
                // Read to the end whatever comes (not UTF-8, say): a pipe left unread would stop
                // the server when it next writes to it.
                let mut reader = BufReader::new(stderr);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.read_until(b'\n', &mut line) {
                        Ok(0) => break,
                        Ok(_) => crate::lsp::log::append(&name, &String::from_utf8_lossy(&line)),
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            })?;
        }
        let stopped_name = name.to_string();
        let pending: Pending = Arc::default();
        let (tx, rx) = mpsc::unbounded();

        let replies = pending.clone();
        let incoming = addresses.clone();
        std::thread::Builder::new().name("lsp-reader".into()).spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(message) = read_message(&mut reader) {
                let message = match &incoming {
                    Some(addresses) => addresses.for_null(message),
                    None => message,
                };
                let id = message.get("id").cloned();
                let method = message.get("method").and_then(Value::as_str).map(str::to_owned);
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                match (id, method) {
                    (Some(id), None) => {
                        let reply = match message.get("error") {
                            Some(error) => {
                                Err(error.get("message").and_then(Value::as_str).unwrap_or("error").to_owned())
                            }
                            None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                        };
                        if let Some(waiter) = id.as_i64().and_then(|id| replies.lock().unwrap().remove(&id)) {
                            waiter.send(reply).ok();
                        }
                    }
                    (Some(id), Some(method)) => {
                        tx.unbounded_send(ServerMessage::Request { id, method, params }).ok();
                    }
                    (None, Some(method)) => {
                        tx.unbounded_send(ServerMessage::Notification { method, params }).ok();
                    }
                    (None, None) => {}
                }
            }
            // The server exited: fail whatever is still waiting.
            replies.lock().unwrap().clear();
            crate::lsp::log::append(&stopped_name, "(stopped)");
        })?;

        let server = Self {
            stdin: Mutex::new(stdin),
            child: Mutex::new(child),
            next_id: AtomicI64::new(1),
            pending,
            incremental: AtomicBool::new(false),
            range_formatting: AtomicBool::new(false),
            semantic_legend: Mutex::new(None),
            addresses,
        };
        Ok((server, rx))
    }

    fn send(&self, message: Value) {
        let body = match &self.addresses {
            Some(addresses) => addresses.to_server(&message.to_string()),
            None => message.to_string(),
        };
        trace("->", &body);
        let mut stdin = self.stdin.lock().unwrap();
        let _ = write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).and_then(|()| stdin.flush());
    }

    /// Sends a request; the returned future resolves with the server's reply.
    pub fn request<R: Request>(&self, params: R::Params) -> impl Future<Output = Result<R::Result, String>> + use<R> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": R::METHOD, "params": params }));
        async move {
            let value = rx.await.map_err(|_| "the language server stopped".to_string())??;
            serde_json::from_value(value).map_err(|e| e.to_string())
        }
    }

    pub fn notify<N: Notification>(&self, params: N::Params) {
        self.send(json!({ "jsonrpc": "2.0", "method": N::METHOD, "params": params }));
    }

    pub fn respond(&self, id: Value, result: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }
}

impl Drop for LanguageServer {
    fn drop(&mut self) {
        // Stopped, then waited for (killed, it ends at once): no process left behind as a
        // zombie each time one's started again.
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if child.kill().is_ok() {
            let _ = child.wait();
        }
    }
}

/// File addresses between Null and a server in WSL: Null's are Windows' way to WSL's files
/// (`file://wsl.localhost/Ubuntu/home/me/a.rs`), the server's Linux's (`file:///home/me/a.rs`).
#[derive(Clone)]
struct Addresses {
    /// How Windows writes the distribution's root, as a file address.
    windows: Vec<String>,
    linux: String,
}

impl Addresses {
    /// A server over SSH: Null's addresses for its files are `file:///ssh:host:/…` (see
    /// `uri_for`), the server's its own.
    fn for_server(host: &str) -> Option<Self> {
        let root = uri_for(&crate::remote::path(host, "/"))?;
        Some(Self { windows: vec![root.as_str().to_string()], linux: "file:///".to_string() })
    }

    fn for_distro(distro: &str) -> Self {
        let windows = ["wsl.localhost", "wsl$", "wsl%24"].iter().map(|h| format!("file://{h}/{distro}/")).collect();
        Self { windows, linux: "file:///".to_string() }
    }

    /// A message as the server is to read it.
    fn to_server(&self, body: &str) -> String {
        let mut body = body.to_string();
        for windows in &self.windows {
            body = body.replace(windows.as_str(), &self.linux);
        }
        body
    }

    /// A message from the server as Null reads it (every file address in it).
    fn for_null(&self, message: Value) -> Value {
        let body = message.to_string().replace("\"file:///", &format!("\"{}", self.windows[0]));
        serde_json::from_str(&body).unwrap_or(message)
    }
}

/// Reads one `Content-Length`-framed JSON message. None at end of stream.
pub(crate) fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut length = None;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).ok()? == 0 {
                return None;
            }
            let header = header.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some(value) = header.strip_prefix("Content-Length:") {
                length = value.trim().parse::<usize>().ok();
            }
        }
        let Some(length) = length else { continue };
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok()?;
        if let Ok(value) = serde_json::from_slice::<Value>(&body) {
            trace("<-", &value.to_string());
            return Some(value);
        }
    }
}

/// Every place the function at `at` is called from: the call itself, in its caller (the
/// call hierarchy's incoming calls, each call site on its own).
pub async fn callers(server: &LanguageServer, at: lsp_types::TextDocumentPositionParams) -> Vec<lsp_types::Location> {
    use lsp_types::request::{CallHierarchyIncomingCalls, CallHierarchyPrepare};
    let prepared = server
        .request::<CallHierarchyPrepare>(lsp_types::CallHierarchyPrepareParams {
            text_document_position_params: at,
            work_done_progress_params: Default::default(),
        })
        .await;
    let Some(item) = prepared.ok().flatten().and_then(|items| items.into_iter().next()) else { return Vec::new() };
    let calls = server
        .request::<CallHierarchyIncomingCalls>(lsp_types::CallHierarchyIncomingCallsParams {
            item,
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await;
    calls
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .flat_map(|call| {
            let uri = call.from.uri;
            call.from_ranges.into_iter().map(move |range| lsp_types::Location { uri: uri.clone(), range })
        })
        .collect()
}

/// What the function at `at` calls: each function, where it's defined (the call
/// hierarchy's outgoing calls), once however often it's called.
pub async fn callees(server: &LanguageServer, at: lsp_types::TextDocumentPositionParams) -> Vec<lsp_types::Location> {
    use lsp_types::request::{CallHierarchyOutgoingCalls, CallHierarchyPrepare};
    let prepared = server
        .request::<CallHierarchyPrepare>(lsp_types::CallHierarchyPrepareParams {
            text_document_position_params: at,
            work_done_progress_params: Default::default(),
        })
        .await;
    let Some(item) = prepared.ok().flatten().and_then(|items| items.into_iter().next()) else { return Vec::new() };
    let calls = server
        .request::<CallHierarchyOutgoingCalls>(lsp_types::CallHierarchyOutgoingCallsParams {
            item,
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .await;
    let mut found: Vec<lsp_types::Location> = Vec::new();
    for call in calls.ok().flatten().unwrap_or_default() {
        let place = lsp_types::Location { uri: call.to.uri, range: call.to.selection_range };
        if !found.contains(&place) {
            found.push(place);
        }
    }
    found
}

/// The types the type at `at` comes from (`up`: what it extends or implements), or those
/// that come from it: each where it's defined.
pub async fn types_around(
    server: &LanguageServer,
    at: lsp_types::TextDocumentPositionParams,
    up: bool,
) -> Vec<lsp_types::Location> {
    use lsp_types::request::{TypeHierarchyPrepare, TypeHierarchySubtypes, TypeHierarchySupertypes};
    let prepared = server
        .request::<TypeHierarchyPrepare>(lsp_types::TypeHierarchyPrepareParams {
            text_document_position_params: at,
            work_done_progress_params: Default::default(),
        })
        .await;
    let Some(item) = prepared.ok().flatten().and_then(|items| items.into_iter().next()) else { return Vec::new() };
    let types = if up {
        server
            .request::<TypeHierarchySupertypes>(lsp_types::TypeHierarchySupertypesParams {
                item,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
    } else {
        server
            .request::<TypeHierarchySubtypes>(lsp_types::TypeHierarchySubtypesParams {
                item,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
            .await
    };
    types
        .ok()
        .flatten()
        .unwrap_or_default()
        .into_iter()
        .map(|t| lsp_types::Location { uri: t.uri, range: t.selection_range })
        .collect()
}

pub fn uri_for(path: &Path) -> Option<lsp_types::Uri> {
    // A server's file: `file:///ssh:host:/path`, the same on every system (it isn't one of
    // this computer's paths, for the system to write its way).
    if let Some(remote) = crate::remote::of(path) {
        let mut url = url::Url::parse("file:///").ok()?;
        url.set_path(&format!("/ssh:{}:{}", remote.host, remote.path));
        return url.as_str().parse().ok();
    }
    url::Url::from_file_path(path).ok()?.as_str().parse().ok()
}

pub fn path_for(uri: &lsp_types::Uri) -> Option<PathBuf> {
    let url = url::Url::parse(uri.as_str()).ok()?;
    if url.scheme() == "file" && url.path().starts_with("/ssh:") {
        return Some(PathBuf::from(percent_decoded(url.path())));
    }
    url.to_file_path().ok()
}

/// `%20` and the like as the characters they stand for.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 3;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A server's edit, file by file: its `changes` and its `documentChanges` (the text edits
/// of those; making, renaming or deleting files aren't text edits).
/// The files an edit was made for a given version of (the server says so with
/// `documentChanges`), with that version.
pub fn edit_versions(edit: &lsp_types::WorkspaceEdit) -> Vec<(PathBuf, i32)> {
    let edits: Vec<&lsp_types::TextDocumentEdit> = match &edit.document_changes {
        Some(lsp_types::DocumentChanges::Edits(edits)) => edits.iter().collect(),
        Some(lsp_types::DocumentChanges::Operations(operations)) => operations
            .iter()
            .filter_map(|op| match op {
                lsp_types::DocumentChangeOperation::Edit(edit) => Some(edit),
                lsp_types::DocumentChangeOperation::Op(_) => None,
            })
            .collect(),
        None => Vec::new(),
    };
    edits.iter().filter_map(|e| Some((path_for(&e.text_document.uri)?, e.text_document.version?))).collect()
}

pub fn edits_by_file(edit: lsp_types::WorkspaceEdit) -> Vec<(PathBuf, Vec<lsp_types::TextEdit>)> {
    let mut by_file: Vec<(PathBuf, Vec<lsp_types::TextEdit>)> = Vec::new();
    let mut add = |uri: &lsp_types::Uri, edits: Vec<lsp_types::TextEdit>| {
        let Some(path) = path_for(uri) else { return };
        match by_file.iter_mut().find(|(p, _)| *p == path) {
            Some((_, list)) => list.extend(edits),
            None => by_file.push((path, edits)),
        }
    };
    for (uri, edits) in edit.changes.unwrap_or_default() {
        add(&uri, edits);
    }
    let operations = match edit.document_changes {
        Some(lsp_types::DocumentChanges::Edits(edits)) => edits,
        Some(lsp_types::DocumentChanges::Operations(ops)) => ops
            .into_iter()
            .filter_map(|op| match op {
                lsp_types::DocumentChangeOperation::Edit(edit) => Some(edit),
                lsp_types::DocumentChangeOperation::Op(_) => None,
            })
            .collect(),
        None => Vec::new(),
    };
    for change in operations {
        let edits = change
            .edits
            .into_iter()
            .map(|e| match e {
                lsp_types::OneOf::Left(edit) => edit,
                lsp_types::OneOf::Right(annotated) => annotated.text_edit,
            })
            .collect();
        add(&change.text_document.uri, edits);
    }
    by_file
}

#[cfg(test)]
mod wsl_tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn an_edit_says_which_version_of_each_file_it_was_made_for() {
        let edit: lsp_types::WorkspaceEdit = serde_json::from_value(serde_json::json!({
            "documentChanges": [
                { "textDocument": { "uri": "file:///p/a.rs", "version": 7 }, "edits": [] },
                { "textDocument": { "uri": "file:///p/b.rs", "version": null }, "edits": [] }
            ]
        }))
        .unwrap();
        assert_eq!(edit_versions(&edit), [(PathBuf::from("/p/a.rs"), 7)]);
    }

    #[test]
    fn a_server_over_ssh_reads_its_own_addresses_and_null_gets_its() {
        let file = crate::remote::path("me@box#2222", "/home/me/my app/a.rs");
        let uri = uri_for(&file).unwrap();
        assert_eq!(uri.as_str(), "file:///ssh:me@box%232222:/home/me/my%20app/a.rs");
        assert_eq!(path_for(&uri).as_deref(), Some(file.as_path()));
        let addresses = Addresses::for_server("me@box#2222").unwrap();
        assert_eq!(
            addresses.to_server(&format!(r#"{{"uri":"{}"}}"#, uri.as_str())),
            r#"{"uri":"file:///home/me/my%20app/a.rs"}"#
        );
        let back = addresses.for_null(serde_json::json!({ "uri": "file:///home/me/b.rs" }));
        assert_eq!(back["uri"], "file:///ssh:me@box%232222:/home/me/b.rs");
    }

    #[test]
    fn a_server_in_wsl_reads_linux_addresses_and_null_gets_windows_ones() {
        let addresses = Addresses::for_distro("Ubuntu");
        let out =
            addresses.to_server(r#"{"uri":"file://wsl.localhost/Ubuntu/home/me/a.rs","x":"file://wsl$/Ubuntu/b"}"#);
        assert_eq!(out, r#"{"uri":"file:///home/me/a.rs","x":"file:///b"}"#);
        let back =
            addresses.for_null(serde_json::json!({ "uri": "file:///home/me/a.rs", "std": "file:///usr/lib/x.rs" }));
        assert_eq!(back["uri"], "file://wsl.localhost/Ubuntu/home/me/a.rs");
        assert_eq!(back["std"], "file://wsl.localhost/Ubuntu/usr/lib/x.rs");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_framed_messages() {
        let body = r#"{"jsonrpc":"2.0","method":"x"}"#;
        let input = format!("Content-Length: {}\r\nContent-Type: utf-8\r\n\r\n{body}", body.len());
        let mut reader = io::Cursor::new(input.into_bytes());
        assert_eq!(read_message(&mut reader).unwrap()["method"], "x");
        assert!(read_message(&mut reader).is_none());
    }

    #[test]
    fn converts_paths_and_uris() {
        let path = std::env::temp_dir().join("a b.rs");
        let uri = uri_for(&path).unwrap();
        assert!(uri.as_str().contains("a%20b.rs"));
        assert_eq!(path_for(&uri).unwrap(), path);
    }
}

/// Runs only on request (`cargo test -- --ignored`): needs rust-analyzer installed.
#[cfg(test)]
mod rust_analyzer_tests {
    use super::*;
    use futures::StreamExt;
    use lsp_types::notification::{DidOpenTextDocument, Initialized};
    use lsp_types::request::{HoverRequest, Initialize};
    use lsp_types::*;
    use std::time::{Duration, Instant};

    #[test]
    #[ignore]
    fn reports_problems_and_hovers() {
        let dir = crate::tools::test_dir("ra-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"t\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
            .unwrap();
        let source = "mod missing;\n\n/// Says hi.\nfn greet() {}\n\nfn main() {\n    greet();\n}\n";
        std::fs::write(dir.join("src/main.rs"), source).unwrap();
        let file = dir.join("src/main.rs");

        let program = which("rust-analyzer").expect("rust-analyzer on PATH");
        let (server, mut messages) = LanguageServer::spawn(&program, &[], &dir).unwrap();
        futures::executor::block_on(async {
            #[allow(deprecated)]
            let init = InitializeParams { root_uri: uri_for(&dir), ..Default::default() };
            server.request::<Initialize>(init).await.unwrap();
            server.notify::<Initialized>(InitializedParams {});
            server.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: uri_for(&file).unwrap(),
                    language_id: "rust".into(),
                    version: 0,
                    text: source.into(),
                },
            });

            // Answer what the server asks, and wait for a diagnostic about `mod missing`.
            let deadline = Instant::now() + Duration::from_secs(120);
            let mut found = false;
            while !found && Instant::now() < deadline {
                match messages.next().await {
                    Some(ServerMessage::Request { id, .. }) => server.respond(id, Value::Null),
                    Some(ServerMessage::Notification { method, params })
                        if method == "textDocument/publishDiagnostics" =>
                    {
                        let params: PublishDiagnosticsParams = serde_json::from_value(params).unwrap();
                        found = params.diagnostics.iter().any(|d| d.range.start.line == 0);
                    }
                    Some(_) => {}
                    None => break,
                }
            }
            assert!(found, "expected a diagnostic on `mod missing;`");

            let hover = server
                .request::<HoverRequest>(HoverParams {
                    text_document_position_params: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier { uri: uri_for(&file).unwrap() },
                        position: Position { line: 6, character: 5 },
                    },
                    work_done_progress_params: Default::default(),
                })
                .await
                .unwrap()
                .expect("hover over greet()");
            let text = format!("{:?}", hover.contents);
            assert!(text.contains("fn greet") && text.contains("Says hi"), "{text}");

            let completions = server
                .request::<lsp_types::request::Completion>(CompletionParams {
                    text_document_position: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier { uri: uri_for(&file).unwrap() },
                        position: Position { line: 6, character: 6 },
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                    context: None,
                })
                .await
                .unwrap()
                .expect("completions after `gr`");
            let items = match completions {
                CompletionResponse::Array(items) => items,
                CompletionResponse::List(list) => list.items,
            };
            assert!(items.iter().any(|i| i.label.starts_with("greet")), "no `greet` in completions");
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Show Callers' requests, as rust-analyzer answers them: each call, in its caller.
    #[test]
    #[ignore]
    fn lists_callers() {
        let dir = crate::tools::test_dir("ra-callers");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"t\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
            .unwrap();
        let source = "fn greet() {}\n\nfn main() {\n    greet();\n    other();\n}\n\nfn other() {\n    greet();\n}\n";
        let file = dir.join("src/main.rs");
        std::fs::write(&file, source).unwrap();

        let program = which("rust-analyzer").expect("rust-analyzer on PATH");
        let (server, mut messages) = LanguageServer::spawn(&program, &[], &dir).unwrap();
        futures::executor::block_on(async {
            #[allow(deprecated)]
            let init = InitializeParams { root_uri: uri_for(&dir), ..Default::default() };
            server.request::<Initialize>(init).await.unwrap();
            server.notify::<Initialized>(InitializedParams {});
            server.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: uri_for(&file).unwrap(),
                    language_id: "rust".into(),
                    version: 0,
                    text: source.into(),
                },
            });
            let at = TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri_for(&file).unwrap() },
                position: Position { line: 0, character: 4 },
            };
            // Asked again until the server has read the project, answering what it asks.
            let deadline = Instant::now() + Duration::from_secs(120);
            let mut found = Vec::new();
            while found.len() < 2 && Instant::now() < deadline {
                while let Ok(message) = messages.try_recv() {
                    if let ServerMessage::Request { id, .. } = message {
                        server.respond(id, Value::Null);
                    }
                }
                found = callers(&server, at.clone()).await;
                std::thread::sleep(Duration::from_millis(500));
            }
            let mut lines: Vec<u32> = found.iter().map(|l| l.range.start.line).collect();
            lines.sort();
            assert_eq!(lines, [3, 8], "{found:?}");
            assert!(found.iter().all(|l| l.uri == uri_for(&file).unwrap()));
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Show Callees' requests, as rust-analyzer answers them: each function called, once.
    #[test]
    #[ignore]
    fn lists_callees() {
        let dir = crate::tools::test_dir("ra-callees");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"t\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
            .unwrap();
        let source = "fn greet() {}\n\nfn main() {\n    greet();\n    other();\n    greet();\n}\n\nfn other() {}\n";
        let file = dir.join("src/main.rs");
        std::fs::write(&file, source).unwrap();
        let program = which("rust-analyzer").expect("rust-analyzer on PATH");
        let (server, mut messages) = LanguageServer::spawn(&program, &[], &dir).unwrap();
        futures::executor::block_on(async {
            #[allow(deprecated)]
            let init = InitializeParams { root_uri: uri_for(&dir), ..Default::default() };
            server.request::<Initialize>(init).await.unwrap();
            server.notify::<Initialized>(InitializedParams {});
            server.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri: uri_for(&file).unwrap(),
                    language_id: "rust".into(),
                    version: 0,
                    text: source.into(),
                },
            });
            // `main`, at its name.
            let at = TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri_for(&file).unwrap() },
                position: Position { line: 2, character: 4 },
            };
            let deadline = Instant::now() + Duration::from_secs(120);
            let mut found = Vec::new();
            while found.len() < 2 && Instant::now() < deadline {
                while let Ok(message) = messages.try_recv() {
                    if let ServerMessage::Request { id, .. } = message {
                        server.respond(id, Value::Null);
                    }
                }
                found = callees(&server, at.clone()).await;
                std::thread::sleep(Duration::from_millis(500));
            }
            // `greet` (called twice, listed once) and `other`, where each is defined.
            let mut lines: Vec<u32> = found.iter().map(|l| l.range.start.line).collect();
            lines.sort();
            assert_eq!(lines, [0, 8], "{found:?}");
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    fn which(program: &str) -> Option<PathBuf> {
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(program)).find(|p| p.is_file())
    }
}
