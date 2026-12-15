use crate::lsp::{LanguageServer, ServerMessage, path_for, uri_for};
use futures::{FutureExt, StreamExt};
use gpui::{Context, EventEmitter, Task};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, DidSaveTextDocument, Exit, Initialized,
};
use lsp_types::request::{
    Completion, Formatting, GotoDefinition, HoverRequest, Initialize, References, Rename, Shutdown,
};
use lsp_types::{
    ClientCapabilities, CompletionClientCapabilities, CompletionContext, CompletionItem, CompletionItemCapability,
    CompletionParams, CompletionResponse, CompletionTriggerKind, Diagnostic, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverClientCapabilities, HoverParams, InitializeParams, InitializedParams,
    MarkupKind, Position, PublishDiagnosticsClientCapabilities, PublishDiagnosticsParams,
    TextDocumentClientCapabilities, TextDocumentContentChangeEvent, TextDocumentIdentifier, TextDocumentItem,
    TextDocumentPositionParams, VersionedTextDocumentIdentifier, WindowClientCapabilities, WorkspaceFolder,
};
use ropey::Rope;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

type ServerConfig = crate::lsp::servers::Server;

fn config_for(path: &Path) -> Option<&'static ServerConfig> {
    crate::lsp::servers::for_path(path)
}

/// Work for a server that's still starting up.
type Queued = Vec<Box<dyn FnOnce(&LanguageServer)>>;

enum ServerState {
    /// Waiting for the reply to `initialize`. Messages are queued until then.
    Starting {
        server: Arc<LanguageServer>,
        queued: Queued,
        /// Which start this is (see `starts`).
        start: u64,
    },
    Running {
        server: Arc<LanguageServer>,
    },
    /// Not installed.
    Missing,
    Installing,
    InstallFailed(String),
    /// Installed, but it failed to start.
    Unavailable,
    /// Not started: the folder isn't trusted to run its code (see `trust`).
    Untrusted,
}

/// Whether code intelligence is usable for a file yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Readiness {
    /// The server isn't installed: Null can install it, or says what's needed.
    Missing {
        server: &'static ServerConfig,
    },
    Installing {
        server: &'static ServerConfig,
    },
    InstallFailed {
        server: &'static ServerConfig,
    },
    /// Installed, but it failed to start.
    Unavailable {
        program: &'static str,
    },
    /// Not started: the folder isn't trusted (Safe mode).
    Untrusted,
    Starting,
    /// Reading the project. Hover and go to definition don't answer yet.
    Indexing {
        percent: Option<u64>,
    },
    /// Ready. `checking` while the server compiles to find errors.
    Ready {
        checking: bool,
    },
}

struct Progress {
    server: &'static str,
    title: String,
    percent: Option<u64>,
}

/// What a "go to" asks the server for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Definition,
    TypeDefinition,
    Implementation,
    /// Rust: the `mod` line that brings this file in (rust-analyzer).
    ParentModule,
    /// Rust: the crate's Cargo.toml (rust-analyzer).
    CargoToml,
}

pub enum LspEvent {
    DiagnosticsChanged,
    /// A server asked for edits to files, while running a quick fix's command.
    ApplyEdit(lsp_types::WorkspaceEdit),
    /// A server finished installing (its name), or failed to (why).
    Installed(Result<&'static str, String>),
}

/// rust-analyzer's own request for the web page documenting what's at a position.
pub enum ExternalDocs {}

/// Its answer: the page's address, or (when the client says it reads local docs) both.
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum DocsLink {
    Web(String),
    Both { web: Option<String>, local: Option<String> },
}

impl DocsLink {
    pub fn web(self) -> Option<String> {
        match self {
            DocsLink::Web(url) => Some(url),
            DocsLink::Both { web, .. } => web,
        }
    }
}

impl lsp_types::request::Request for ExternalDocs {
    type Params = TextDocumentPositionParams;
    type Result = Option<DocsLink>;
    const METHOD: &'static str = "experimental/externalDocs";
}

/// rust-analyzer's own request for where a file's module is declared.
pub enum ParentModule {}

impl lsp_types::request::Request for ParentModule {
    type Params = TextDocumentPositionParams;
    type Result = Option<GotoDefinitionResponse>;
    const METHOD: &'static str = "experimental/parentModule";
}

/// rust-analyzer's own request for the crate's Cargo.toml.
pub enum OpenCargoToml {}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenCargoTomlParams {
    pub text_document: TextDocumentIdentifier,
}

impl lsp_types::request::Request for OpenCargoToml {
    type Params = OpenCargoTomlParams;
    type Result = Option<lsp_types::Location>;
    const METHOD: &'static str = "experimental/openCargoToml";
}

/// clangd's own request for a file's counterpart: the header of a source file, or the other
/// way round.
pub enum SwitchSourceHeader {}

impl lsp_types::request::Request for SwitchSourceHeader {
    type Params = TextDocumentIdentifier;
    type Result = Option<lsp_types::Uri>;
    const METHOD: &'static str = "textDocument/switchSourceHeader";
}

/// rust-analyzer's own request for a macro's expansion.
pub enum ExpandMacro {}

impl lsp_types::request::Request for ExpandMacro {
    type Params = TextDocumentPositionParams;
    type Result = Option<ExpandedMacro>;
    const METHOD: &'static str = "rust-analyzer/expandMacro";
}

/// A macro's name and what it expands to.
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExpandedMacro {
    pub name: String,
    pub expansion: String,
}

/// The language servers for one project, and what they've reported.
/// A server running: its name, and the folder it's for (the project's; for Python's, a
/// package with an environment of its own gets one of its own).
type ServerKey = (&'static str, PathBuf);

pub struct LspStore {
    /// The window's folders, the first its primary one: each gets servers of its own.
    roots: Vec<PathBuf>,
    servers: HashMap<ServerKey, ServerState>,
    /// The folder each folder's Python files are served from, worked out once.
    python_roots: std::cell::RefCell<HashMap<PathBuf, PathBuf>>,
    /// Whether each file and server folder is in a trusted folder, as asked once (see `trust`).
    trusted_folders: std::cell::RefCell<HashMap<PathBuf, bool>>,
    /// Servers started so far: a start's answer only counts for that start (a server
    /// restarted meanwhile is another).
    starts: u64,
    /// Open files and their text, to hand to a server installed after they were opened.
    documents: HashMap<PathBuf, Rope>,
    diagnostics: HashMap<PathBuf, Vec<Diagnostic>>,
    /// Goes up whenever any diagnostics change, so views can keep what they derived.
    diagnostics_version: u64,
    /// The version each file's diagnostics last changed at: a file's own problems aren't
    /// worked out again when another file's change.
    diagnostics_versions: HashMap<PathBuf, u64>,
    /// Goes up when a server says what names are has changed (it finished reading the
    /// project): files ask again.
    semantic_refresh: u64,
    /// Work servers report, by progress token.
    progress: HashMap<String, Progress>,
    _tasks: Vec<Task<()>>,
}

impl EventEmitter<LspEvent> for LspStore {}

/// For TypeScript's server in a project without TypeScript of its own (`node_modules`): the
/// TypeScript installed beside the server (as Null installs them), which it can't find by
/// itself.
fn typescript_for(program: &Path, root: &Path) -> Option<String> {
    if root.ancestors().any(|dir| dir.join("node_modules/typescript/lib/tsserver.js").is_file()) {
        return None;
    }
    // `…/node_modules/.bin/typescript-language-server` → `…/node_modules/typescript-language-server/lib/cli.mjs`.
    let real = dunce::canonicalize(program).ok()?;
    let modules = real.ancestors().find(|dir| dir.file_name().is_some_and(|n| n == "node_modules"))?;
    let tsserver = modules.join("typescript/lib/tsserver.js");
    tsserver.is_file().then(|| tsserver.display().to_string())
}

impl LspStore {
    pub fn new(root: PathBuf) -> Self {
        Self {
            roots: vec![root],
            servers: HashMap::new(),
            python_roots: Default::default(),
            trusted_folders: Default::default(),
            starts: 0,
            documents: HashMap::new(),
            diagnostics: HashMap::new(),
            diagnostics_version: 0,
            diagnostics_versions: HashMap::new(),
            semantic_refresh: 0,
            progress: HashMap::new(),
            _tasks: Vec::new(),
        }
    }

    /// The window's folders changed: files of a new one get servers of their own as they
    /// open (those of a folder let go are left to finish with the window).
    pub fn set_roots(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        if roots.is_empty() || roots == self.roots {
            return;
        }
        // Open files whose server changes (their folder came, or went): closed with the one
        // they had, opened with the one they go to now.
        let before: Vec<(PathBuf, Option<ServerKey>)> =
            self.documents.keys().map(|p| (p.clone(), config_for(p).map(|c| self.key_for(c, p)))).collect();
        self.roots = roots;
        self.python_roots.borrow_mut().clear();
        for (path, was) in before {
            let now = config_for(&path).map(|c| self.key_for(c, &path));
            if was == now {
                continue;
            }
            let Some(text) = self.documents.get(&path).cloned() else { continue };
            if let (Some(was), Some(uri)) = (was, uri_for(&path))
                && let Some(ServerState::Running { server }) = self.servers.get(&was)
            {
                server.notify::<DidCloseTextDocument>(DidCloseTextDocumentParams {
                    text_document: TextDocumentIdentifier { uri },
                });
            }
            self.open(&path, text, cx);
        }
        // Servers for a folder the window let go, with nothing of theirs open: stopped.
        let gone: Vec<ServerKey> = self
            .servers
            .keys()
            .filter(|(_, folder)| {
                !self.roots.iter().any(|r| folder.starts_with(r)) && crate::trust::own_folder(folder).is_none()
            })
            .cloned()
            .collect();
        for key in gone {
            if let Some(ServerState::Running { server }) = self.servers.remove(&key) {
                drop(server.request::<Shutdown>(()));
                server.notify::<Exit>(());
            }
        }
    }

    /// The folder `path` is in (the innermost), else Null's own it's in (What's New, your
    /// settings: served there, not by a folder that may not be trusted), else the primary
    /// one: its servers serve it (a library's file reached by Go to Definition).
    fn root_for(&self, path: &Path) -> PathBuf {
        if let Some(root) = self.roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.as_os_str().len()) {
            return root.clone();
        }
        crate::trust::own_folder(path).unwrap_or_else(|| self.roots[0].clone())
    }

    /// When `path`'s own diagnostics last changed (0: never).
    pub fn diagnostics_version_of(&self, path: &Path) -> u64 {
        self.diagnostics_versions.get(path).copied().unwrap_or(0)
    }

    pub fn semantic_refresh(&self) -> u64 {
        self.semantic_refresh
    }

    pub fn diagnostics(&self, path: &Path) -> &[Diagnostic] {
        self.diagnostics.get(path).map_or(&[], Vec::as_slice)
    }

    pub fn language_label(path: &Path) -> Option<&'static str> {
        config_for(path).map(|c| c.label)
    }

    /// The server `path` goes to: its name and the folder it's for. A Python file in a
    /// package with an environment of its own (a monorepo's) goes to a server for that
    /// package, which reads that environment; anything else, to the project's.
    /// (Not one server with a folder per package: pyright checks a file in every folder
    /// holding it, with each folder's Python, and the project's answer wins.)
    fn key_for(&self, config: &'static ServerConfig, path: &Path) -> ServerKey {
        let project = self.root_for(path);
        if !crate::lsp::is_python_server(config.name) {
            return (config.name, project);
        }
        let folder = path.parent().unwrap_or(path).to_path_buf();
        let root = self
            .python_roots
            .borrow_mut()
            .entry(folder.clone())
            .or_insert_with(|| {
                crate::python_env::owner_for(&project, &folder).map_or(project.clone(), |(owner, _)| owner)
            })
            .clone();
        (config.name, root)
    }

    /// The project's server of that name (where installing is noted).
    fn project_key(&self, config: &'static ServerConfig) -> ServerKey {
        (config.name, self.roots[0].clone())
    }

    pub fn readiness(&self, path: &Path) -> Option<Readiness> {
        let config = config_for(path)?;
        if !self.trusted(path) {
            return Some(Readiness::Untrusted);
        }
        let key = self.key_for(config, path);
        // (Installing is noted for the project's: it shows for a package's files too.)
        let project = self.servers.get(&self.project_key(config));
        let installing = project.filter(|s| matches!(s, ServerState::Installing | ServerState::InstallFailed(_)));
        let state = installing.or_else(|| self.servers.get(&key)).or(project);
        Some(match state {
            None | Some(ServerState::Starting { .. }) => Readiness::Starting,
            Some(ServerState::Missing) => Readiness::Missing { server: config },
            Some(ServerState::Installing) => Readiness::Installing { server: config },
            Some(ServerState::InstallFailed(_)) => Readiness::InstallFailed { server: config },
            Some(ServerState::Unavailable) => Readiness::Unavailable { program: config.program },
            Some(ServerState::Untrusted) => Readiness::Untrusted,
            Some(ServerState::Running { .. }) => match self.work_shown(config.name) {
                (Some(percent), _) => Readiness::Indexing { percent },
                (None, checking) => Readiness::Ready { checking },
            },
        })
    }

    /// What a running server's work shows as: indexing (and how far), or checking.
    fn work_shown(&self, server: &str) -> (Option<Option<u64>>, bool) {
        let work: Vec<&Progress> = self.progress.values().filter(|p| p.server == server).collect();
        let is_check = |p: &&Progress| p.title.to_lowercase().contains("check");
        (work.iter().find(|p| !is_check(p)).map(|p| p.percent), work.iter().any(is_check))
    }

    /// Whether a server is being installed, or why its last install failed.
    pub fn install_state(&self, name: &str) -> Option<Result<(), &str>> {
        self.servers.iter().filter(|((n, _), _)| *n == name).find_map(|(_, state)| match state {
            ServerState::Installing => Some(Ok(())),
            ServerState::InstallFailed(message) => Some(Err(message.as_str())),
            _ => None,
        })
    }

    /// Installs the server for `path` in the background, then starts it for every open
    /// file it serves.
    pub fn install(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(config) = config_for(path) {
            self.install_server(config, cx);
        }
    }

    pub fn install_server(&mut self, config: &'static ServerConfig, cx: &mut Context<Self>) {
        if self
            .servers
            .iter()
            .any(|((n, _), s)| *n == config.name && matches!(s, ServerState::Installing | ServerState::Running { .. }))
        {
            return;
        }
        let key = self.project_key(config);
        self.servers.insert(key.clone(), ServerState::Installing);
        cx.notify();
        let root = key.1.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            let result =
                cx.background_executor().spawn(async move { crate::lsp::servers::install_for(config, &root) }).await;
            this.update(cx, |this, cx| {
                cx.emit(LspEvent::Installed(result.clone().map(|()| config.name)));
                match result {
                    Ok(()) => {
                        // (Each folder's server starts again: "missing" was noted for each.)
                        this.servers.retain(|(n, _), _| *n != config.name);
                        let open: Vec<(PathBuf, Rope)> = this
                            .documents
                            .iter()
                            .filter(|(p, _)| config_for(p).is_some_and(|c| c.name == config.name))
                            .map(|(p, t)| (p.clone(), t.clone()))
                            .collect();
                        for (path, text) in open {
                            this.open(&path, text, cx);
                        }
                    }
                    Err(message) => {
                        this.servers.insert(key, ServerState::InstallFailed(message));
                    }
                }
                cx.emit(LspEvent::DiagnosticsChanged);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Whether `path` (a file, or a server's folder) is in a folder trusted to run its code
    /// (asked once for each).
    fn trusted(&self, path: &Path) -> bool {
        *self.trusted_folders.borrow_mut().entry(path.to_path_buf()).or_insert_with(|| crate::trust::is_trusted(path))
    }

    /// After a folder was trusted, or stopped being: servers start (or stop) as it now is,
    /// for every open file.
    pub fn trust_changed(&mut self, cx: &mut Context<Self>) {
        self.trusted_folders.borrow_mut().clear();
        let stale: Vec<ServerKey> = self
            .servers
            .iter()
            .filter(|(key, state)| matches!(state, ServerState::Untrusted) || !self.trusted(&key.1))
            .map(|(key, _)| key.clone())
            .collect();
        if stale.is_empty() {
            return;
        }
        for key in &stale {
            self.servers.remove(key);
        }
        let open: Vec<(PathBuf, Rope)> = self.documents.iter().map(|(p, t)| (p.clone(), t.clone())).collect();
        for (path, text) in open {
            self.open(&path, text, cx);
        }
        cx.emit(LspEvent::DiagnosticsChanged);
        cx.notify();
    }

    pub fn has_server_for(&self, path: &Path) -> bool {
        config_for(path).is_some()
    }

    /// Runs `f` with the server for `path`, starting it if needed. Before the
    /// server has initialized, `f` is queued.
    fn with_server(&mut self, path: &Path, f: impl FnOnce(&LanguageServer) + 'static, cx: &mut Context<Self>) {
        let Some(config) = config_for(path) else { return };
        // (A file in a folder not trusted isn't given to a server, even one running.)
        if !self.trusted(path) {
            return;
        }
        let key = self.key_for(config, path);
        if !self.servers.contains_key(&key) {
            let state = self.start(config, key.1.clone(), cx);
            self.servers.insert(key.clone(), state);
        }
        match self.servers.get_mut(&key) {
            Some(ServerState::Running { server }) => f(server),
            Some(ServerState::Starting { queued, .. }) => queued.push(Box::new(f)),
            _ => {}
        }
    }

    /// Organize Imports as a server's own command, for one that has no code action for it
    /// (pyright's, basedpyright's): None for the others.
    pub fn organize_command(&self, path: &Path) -> Option<lsp_types::Command> {
        let name = config_for(path)?.name;
        let command = match name {
            "pyright" => "pyright.organizeimports",
            "basedpyright" => "basedpyright.organizeimports",
            _ => return None,
        };
        self.server_for(path)?;
        let uri = uri_for(path)?;
        Some(lsp_types::Command {
            title: "Organize Imports".into(),
            command: command.into(),
            arguments: Some(vec![serde_json::Value::String(uri.as_str().to_string())]),
        })
    }

    /// Whether a language server answers for this file now.
    pub fn serves(&self, path: &Path) -> bool {
        self.server_for(path).is_some()
    }

    fn server_for(&self, path: &Path) -> Option<Arc<LanguageServer>> {
        let config = config_for(path)?;
        match self.servers.get(&self.key_for(config, path))? {
            ServerState::Running { server } => Some(server.clone()),
            _ => None,
        }
    }

    /// Starts `config`'s server for the folder `root` (see `key_for`).
    fn start(&mut self, config: &'static ServerConfig, root: PathBuf, cx: &mut Context<Self>) -> ServerState {
        if !self.trusted(&root) {
            return ServerState::Untrusted;
        }
        let Some(program) = crate::lsp::servers::find_for(config, &root) else { return ServerState::Missing };
        crate::lsp::log::append(config.name, &format!("starting {}", program.display()));
        let (server, mut messages) = match LanguageServer::spawn_named(&program, config.args, &root, config.name) {
            Ok(started) => started,
            Err(err) => {
                eprintln!("null: couldn't start {}: {err}", config.name);
                crate::lsp::log::append(config.name, &format!("couldn't start: {err}"));
                return ServerState::Unavailable;
            }
        };
        let server = Arc::new(server);

        let key: ServerKey = (config.name, root.clone());
        let for_messages = key.clone();
        self._tasks.push(cx.spawn(async move |this, cx| {
            while let Some(message) = messages.next().await {
                if this.update(cx, |this, cx| this.handle_message(config, &for_messages, message, cx)).is_err() {
                    break;
                }
            }
        }));

        let root_uri = uri_for(&root);
        // Python's is told its folder's Python (see the answer to workspace/configuration).
        let python = crate::lsp::is_python_server(config.name);
        #[allow(deprecated)] // root_uri is deprecated in favour of workspace folders, but some servers still read it
        let params = InitializeParams {
            // (A server in WSL can't see Windows' processes: it'd take this one as gone.)
            process_id: (!crate::wsl::is_wsl(&root) && !crate::remote::is_remote(&root)).then(std::process::id),
            root_uri: root_uri.clone(),
            workspace_folders: root_uri.map(|uri| {
                vec![WorkspaceFolder {
                    uri,
                    name: root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                }]
            }),
            capabilities: ClientCapabilities {
                text_document: Some(TextDocumentClientCapabilities {
                    hover: Some(HoverClientCapabilities {
                        content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                        ..Default::default()
                    }),
                    // Unused code is faded, deprecated names struck through.
                    publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
                        tag_support: Some(lsp_types::TagSupport {
                            value_set: vec![
                                lsp_types::DiagnosticTag::UNNECESSARY,
                                lsp_types::DiagnosticTag::DEPRECATED,
                            ],
                        }),
                        ..Default::default()
                    }),
                    rename: Some(lsp_types::RenameClientCapabilities::default()),
                    references: Some(Default::default()),
                    type_definition: Some(Default::default()),
                    implementation: Some(Default::default()),
                    document_highlight: Some(Default::default()),
                    inlay_hint: Some(Default::default()),
                    code_lens: Some(lsp_types::CodeLensClientCapabilities::default()),
                    type_hierarchy: Some(Default::default()),
                    semantic_tokens: Some(lsp_types::SemanticTokensClientCapabilities {
                        requests: lsp_types::SemanticTokensClientCapabilitiesRequests {
                            range: Some(false),
                            full: Some(lsp_types::SemanticTokensFullOptions::Bool(true)),
                        },
                        token_types: crate::editor::SEMANTIC_TYPES
                            .iter()
                            .map(|t| lsp_types::SemanticTokenType::new(t))
                            .collect(),
                        token_modifiers: ["declaration", "readonly", "static", "deprecated", "constant"]
                            .into_iter()
                            .map(lsp_types::SemanticTokenModifier::new)
                            .collect(),
                        formats: vec![lsp_types::TokenFormat::RELATIVE],
                        overlapping_token_support: Some(false),
                        multiline_token_support: Some(false),
                        // Its tokens add to the grammar's colours, they don't replace them.
                        augments_syntax_tokens: Some(true),
                        ..Default::default()
                    }),
                    signature_help: Some(lsp_types::SignatureHelpClientCapabilities {
                        signature_information: Some(lsp_types::SignatureInformationSettings {
                            documentation_format: Some(vec![MarkupKind::PlainText]),
                            parameter_information: Some(lsp_types::ParameterInformationSettings {
                                label_offset_support: Some(true),
                            }),
                            active_parameter_support: Some(true),
                        }),
                        ..Default::default()
                    }),
                    formatting: Some(Default::default()),
                    range_formatting: Some(Default::default()),
                    code_action: Some(lsp_types::CodeActionClientCapabilities {
                        code_action_literal_support: Some(lsp_types::CodeActionLiteralSupport {
                            code_action_kind: lsp_types::CodeActionKindLiteralSupport {
                                value_set: ["", "quickfix", "refactor", "refactor.extract", "refactor.inline"]
                                    .into_iter()
                                    .chain(["refactor.rewrite", "source", "source.organizeImports"])
                                    .map(String::from)
                                    .collect(),
                            },
                        }),
                        // Edits are worked out when one is picked, so asking stays quick.
                        resolve_support: Some(lsp_types::CodeActionCapabilityResolveSupport {
                            properties: vec!["edit".into()],
                        }),
                        data_support: Some(true),
                        is_preferred_support: Some(true),
                        disabled_support: Some(true),
                        ..Default::default()
                    }),
                    completion: Some(CompletionClientCapabilities {
                        // Placeholders to fill in with ⇥ (see editor::snippet).
                        completion_item: Some(CompletionItemCapability {
                            snippet_support: Some(true),
                            label_details_support: Some(true),
                            ..Default::default()
                        }),
                        context_support: Some(true),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                window: Some(WindowClientCapabilities { work_done_progress: Some(true), ..Default::default() }),
                // rust-analyzer gives "▶ Run" lenses only to a client that says it runs them.
                experimental: Some(serde_json::json!({
                    "commands": { "commands": ["rust-analyzer.runSingle", "rust-analyzer.showReferences"] }
                })),
                workspace: Some(lsp_types::WorkspaceClientCapabilities {
                    apply_edit: Some(true),
                    // Python's are told which Python the project has (others keep their defaults).
                    configuration: python.then_some(true),
                    semantic_tokens: Some(lsp_types::SemanticTokensWorkspaceClientCapabilities {
                        refresh_support: Some(true),
                    }),
                    // Renaming a file can update the code that names it (`mod parser;`).
                    file_operations: Some(lsp_types::WorkspaceFileOperationsClientCapabilities {
                        will_rename: Some(true),
                        did_rename: Some(true),
                        ..Default::default()
                    }),
                    workspace_edit: Some(lsp_types::WorkspaceEditClientCapabilities {
                        document_changes: Some(true),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
            initialization_options: (config.name == "typescript-language-server")
                .then(|| typescript_for(&program, &root))
                .flatten()
                .map(|tsserver| serde_json::json!({ "tsserver": { "path": tsserver } })),
            ..Default::default()
        };
        let initialize = server.request::<Initialize>(params);
        self.starts += 1;
        let start = self.starts;
        self._tasks.push(cx.spawn(async move |this, cx| {
            let result = initialize.await;
            this.update(cx, |this, _| {
                if !matches!(this.servers.get(&key), Some(ServerState::Starting { start: s, .. }) if *s == start) {
                    return;
                }
                let Some(ServerState::Starting { server, queued, .. }) = this.servers.remove(&key) else { return };
                match result {
                    Ok(result) => {
                        server.set_capabilities(&result.capabilities);
                        server.notify::<Initialized>(InitializedParams {});
                        for f in queued {
                            f(&server);
                        }
                        this.servers.insert(key, ServerState::Running { server });
                    }
                    Err(err) => {
                        eprintln!("null: {} failed to start: {err}", config.name);
                        crate::lsp::log::append(config.name, &format!("failed to start: {err}"));
                        this.servers.insert(key, ServerState::Unavailable);
                    }
                }
            })
            .ok();
        }));
        ServerState::Starting { server, queued: Vec::new(), start }
    }

    fn handle_message(
        &mut self,
        config: &'static ServerConfig,
        key: &ServerKey,
        message: ServerMessage,
        cx: &mut Context<Self>,
    ) {
        match message {
            ServerMessage::Notification { method, params } => match method.as_str() {
                // What it says (rust-analyzer: "failed to load workspace…"): into the log.
                "window/logMessage" | "window/showMessage" => {
                    let kind = match params.get("type").and_then(|t| t.as_u64()) {
                        Some(1) => "error: ",
                        Some(2) => "warning: ",
                        _ => "",
                    };
                    let text = params.get("message").and_then(|m| m.as_str()).unwrap_or_default();
                    crate::lsp::log::append(config.name, &format!("{kind}{text}"));
                }
                "textDocument/publishDiagnostics" => {
                    let Ok(params) = serde_json::from_value::<PublishDiagnosticsParams>(params) else { return };
                    let Some(path) = path_for(&params.uri) else { return };
                    self.diagnostics_version += 1;
                    self.diagnostics_versions.insert(path.clone(), self.diagnostics_version);
                    self.diagnostics.insert(path, params.diagnostics);
                    cx.emit(LspEvent::DiagnosticsChanged);
                    cx.notify();
                }
                "$/progress" => {
                    // Servers report often (every file indexed): only a change to what's shown
                    // draws the window again.
                    let shown = self.work_shown(config.name);
                    let token = params["token"].to_string();
                    let value = &params["value"];
                    match value["kind"].as_str() {
                        Some("begin") => {
                            let title = value["title"].as_str().unwrap_or_default().to_string();
                            let percent = value["percentage"].as_u64();
                            self.progress.insert(token, Progress { server: config.name, title, percent });
                        }
                        Some("report") => {
                            if let Some(progress) = self.progress.get_mut(&token) {
                                progress.percent = value["percentage"].as_u64().or(progress.percent);
                            }
                        }
                        _ => {
                            self.progress.remove(&token);
                        }
                    }
                    if self.work_shown(config.name) != shown {
                        cx.notify();
                    }
                }
                _ => {}
            },
            ServerMessage::Request { id, method, params } => {
                // Answer what servers ask during startup so they don't wait on us.
                let result = match method.as_str() {
                    "workspace/configuration" => {
                        let items = params["items"].as_array().cloned().unwrap_or_default();
                        Value::Array(items.iter().map(|item| self.configuration(config.name, item)).collect())
                    }
                    "workspace/applyEdit" => {
                        let edit = serde_json::from_value::<lsp_types::ApplyWorkspaceEditParams>(params);
                        let applied = edit.is_ok();
                        if let Ok(edit) = edit {
                            cx.emit(LspEvent::ApplyEdit(edit.edit));
                        }
                        serde_json::json!({ "applied": applied })
                    }
                    "workspace/semanticTokens/refresh" => {
                        self.semantic_refresh += 1;
                        cx.notify();
                        Value::Null
                    }
                    _ => Value::Null,
                };
                if let Some(server) = match self.servers.get(key) {
                    Some(ServerState::Running { server } | ServerState::Starting { server, .. }) => Some(server),
                    _ => None,
                } {
                    server.respond(id, result);
                }
            }
        }
    }

    /// A server's setting asked for (workspace/configuration): for Python's, the Python of
    /// the folder asked about (the nearest environment: the project's, as only it is a
    /// folder); nothing else is set, so servers keep their own defaults.
    fn configuration(&self, server: &str, item: &Value) -> Value {
        let python = crate::lsp::is_python_server(server) && item["section"].as_str() == Some("python");
        let scope = item["scopeUri"].as_str().and_then(|uri| uri.parse().ok()).and_then(|uri| path_for(&uri));
        let scope = scope.unwrap_or_else(|| self.roots[0].clone());
        let env = python.then(|| crate::python_env::find_for(&self.root_for(&scope), &scope)).flatten();
        match env {
            // (A path that isn't text, on Linux: not given.)
            // (As the server has it: a WSL or server path in its own form.)
            Some(env) => match crate::python_env::interpreter(&env).to_str() {
                Some(_) => {
                    serde_json::json!({ "pythonPath": crate::shell::path_text(&crate::python_env::interpreter(&env)) })
                }
                None => Value::Null,
            },
            None => Value::Null,
        }
    }

    pub fn open(&mut self, path: &Path, text: Rope, cx: &mut Context<Self>) {
        let (Some(uri), Some(_)) = (uri_for(path), config_for(path)) else { return };
        self.documents.insert(path.to_path_buf(), text.clone());
        let language_id = crate::lsp::servers::language_id(path);
        self.with_server(
            path,
            move |server| {
                let text = text.to_string();
                server.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
                    text_document: TextDocumentItem { uri, language_id: language_id.into(), version: 0, text },
                })
            },
            cx,
        );
    }

    /// Tells the server about a change: just the changed parts (`edits`) when it takes
    /// them, else the whole text. `edits` is None when they aren't known (after an undo).
    pub fn change(
        &mut self,
        path: &Path,
        text: Rope,
        edits: Option<Vec<TextDocumentContentChangeEvent>>,
        version: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(uri) = uri_for(path) else { return };
        if let Some(document) = self.documents.get_mut(path) {
            *document = text.clone();
        }
        self.with_server(
            path,
            move |server| {
                let content_changes = match edits {
                    Some(edits) if server.incremental() => edits,
                    _ => {
                        vec![TextDocumentContentChangeEvent { range: None, range_length: None, text: text.to_string() }]
                    }
                };
                server.notify::<DidChangeTextDocument>(DidChangeTextDocumentParams {
                    text_document: VersionedTextDocumentIdentifier { uri, version },
                    content_changes,
                })
            },
            cx,
        );
    }

    pub fn save(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(uri) = uri_for(path) else { return };
        self.with_server(
            path,
            move |server| {
                server.notify::<DidSaveTextDocument>(DidSaveTextDocumentParams {
                    text_document: TextDocumentIdentifier { uri },
                    text: None,
                })
            },
            cx,
        );
    }

    pub fn close(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(uri) = uri_for(path) else { return };
        self.documents.remove(path);
        self.with_server(
            path,
            move |server| {
                server.notify::<DidCloseTextDocument>(DidCloseTextDocumentParams {
                    text_document: TextDocumentIdentifier { uri },
                })
            },
            cx,
        );
    }

    /// The web page documenting what's at `position`, from rust-analyzer (docs.rs, the
    /// standard library's docs).
    pub fn docs_link(&self, path: &Path, position: Position) -> impl Future<Output = Option<String>> + use<> {
        let request = self
            .server_for(path)
            .zip(Self::position_params(path, position))
            .map(|(server, params)| server.request::<ExternalDocs>(params));
        async move { request?.await.ok().flatten().and_then(DocsLink::web) }
    }

    /// What the macro at `position` expands to, from rust-analyzer: its name and the code.
    pub fn expand_macro(&self, path: &Path, position: Position) -> impl Future<Output = Option<ExpandedMacro>> + use<> {
        let request = self
            .server_for(path)
            .zip(Self::position_params(path, position))
            .map(|(server, params)| server.request::<ExpandMacro>(params));
        async move { request?.await.ok().flatten() }
    }

    fn position_params(path: &Path, position: Position) -> Option<TextDocumentPositionParams> {
        Some(TextDocumentPositionParams { text_document: TextDocumentIdentifier { uri: uri_for(path)? }, position })
    }

    /// The signature of the call around `position`, with the parameter it's at.
    pub fn signature_help(
        &self,
        path: &Path,
        position: Position,
    ) -> impl Future<Output = Option<lsp_types::SignatureHelp>> + use<> {
        let request = self.server_for(path).zip(Self::position_params(path, position)).map(|(server, params)| {
            server.request::<lsp_types::request::SignatureHelpRequest>(lsp_types::SignatureHelpParams {
                context: None,
                text_document_position_params: params,
                work_done_progress_params: Default::default(),
            })
        });
        async move { request?.await.ok().flatten() }
    }

    pub fn hover(&self, path: &Path, position: Position) -> impl Future<Output = Option<Hover>> + use<> {
        let request = self.server_for(path).zip(Self::position_params(path, position)).map(|(server, params)| {
            server.request::<HoverRequest>(HoverParams {
                text_document_position_params: params,
                work_done_progress_params: Default::default(),
            })
        });
        async move { request?.await.ok().flatten() }
    }

    pub fn definition(
        &self,
        path: &Path,
        position: Position,
    ) -> impl Future<Output = Vec<lsp_types::Location>> + use<> {
        self.locations_of(Target::Definition, path, position)
    }

    /// Every place the function at `position` is called from: the call itself, in its caller.
    pub fn callers(&self, path: &Path, position: Position) -> impl Future<Output = Vec<lsp_types::Location>> + use<> {
        let asked = self.server_for(path).zip(Self::position_params(path, position));
        async move {
            match asked {
                Some((server, params)) => crate::lsp::callers(&server, params).await,
                None => Vec::new(),
            }
        }
    }

    /// What the function at `position` calls: each function, where it's defined.
    pub fn callees(&self, path: &Path, position: Position) -> impl Future<Output = Vec<lsp_types::Location>> + use<> {
        let asked = self.server_for(path).zip(Self::position_params(path, position));
        async move {
            match asked {
                Some((server, params)) => crate::lsp::callees(&server, params).await,
                None => Vec::new(),
            }
        }
    }

    /// The types the type at `position` comes from (`up`), or that come from it.
    pub fn types_around(
        &self,
        path: &Path,
        position: Position,
        up: bool,
    ) -> impl Future<Output = Vec<lsp_types::Location>> + use<> {
        let asked = self.server_for(path).zip(Self::position_params(path, position));
        async move {
            match asked {
                Some((server, params)) => crate::lsp::types_around(&server, params, up).await,
                None => Vec::new(),
            }
        }
    }

    /// The header of a source file, or the source of a header, as the server finds it (in
    /// other folders too, like `include/`).
    pub fn counterpart(&self, path: &Path) -> impl Future<Output = Option<PathBuf>> + use<> {
        let request = self
            .server_for(path)
            .zip(uri_for(path))
            .map(|(server, uri)| server.request::<SwitchSourceHeader>(TextDocumentIdentifier { uri }));
        async move { request?.await.ok().flatten().and_then(|uri| path_for(&uri)) }
    }

    /// Where the symbol at `position` is defined, its type is, or it's implemented.
    pub fn locations_of(
        &self,
        target: Target,
        path: &Path,
        position: Position,
    ) -> impl Future<Output = Vec<lsp_types::Location>> + use<> {
        let request = self.server_for(path).zip(Self::position_params(path, position)).map(|(server, params)| {
            let params = GotoDefinitionParams {
                text_document_position_params: params,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            };
            match target {
                Target::Definition => server.request::<GotoDefinition>(params).boxed_local(),
                Target::TypeDefinition => {
                    server.request::<lsp_types::request::GotoTypeDefinition>(params).boxed_local()
                }
                Target::Implementation => {
                    server.request::<lsp_types::request::GotoImplementation>(params).boxed_local()
                }
                Target::ParentModule => {
                    server.request::<ParentModule>(params.text_document_position_params).boxed_local()
                }
                Target::CargoToml => {
                    let params =
                        OpenCargoTomlParams { text_document: params.text_document_position_params.text_document };
                    let request = server.request::<OpenCargoToml>(params);
                    async move { request.await.map(|found| found.map(GotoDefinitionResponse::Scalar)) }.boxed_local()
                }
            }
        });
        async move {
            let Some(request) = request else { return Vec::new() };
            match request.await.ok().flatten() {
                Some(GotoDefinitionResponse::Scalar(location)) => vec![location],
                Some(GotoDefinitionResponse::Array(locations)) => locations,
                Some(GotoDefinitionResponse::Link(links)) => links
                    .into_iter()
                    .map(|l| lsp_types::Location { uri: l.target_uri, range: l.target_selection_range })
                    .collect(),
                None => Vec::new(),
            }
        }
    }

    /// Suggestions at `position`. `trigger` is the character just typed if it was
    /// one the server asked for (like `.`), otherwise the request counts as invoked.
    pub fn completion(
        &self,
        path: &Path,
        position: Position,
        trigger: Option<char>,
    ) -> impl Future<Output = Vec<CompletionItem>> + use<> {
        let request = self.server_for(path).zip(Self::position_params(path, position)).map(|(server, params)| {
            server.request::<Completion>(CompletionParams {
                text_document_position: params,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: Some(CompletionContext {
                    trigger_kind: if trigger.is_some() {
                        CompletionTriggerKind::TRIGGER_CHARACTER
                    } else {
                        CompletionTriggerKind::INVOKED
                    },
                    trigger_character: trigger.map(String::from),
                }),
            })
        });
        async move {
            let Some(request) = request else { return Vec::new() };
            match request.await.ok().flatten() {
                Some(CompletionResponse::Array(items)) => items,
                Some(CompletionResponse::List(list)) => list.items,
                None => Vec::new(),
            }
        }
    }

    /// Every place the symbol at `position` is used, its declaration included.
    pub fn references(
        &self,
        path: &Path,
        position: Position,
    ) -> impl Future<Output = Vec<lsp_types::Location>> + use<> {
        let request = self.server_for(path).zip(Self::position_params(path, position)).map(|(server, params)| {
            server.request::<References>(lsp_types::ReferenceParams {
                text_document_position: params,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
                context: lsp_types::ReferenceContext { include_declaration: true },
            })
        });
        async move {
            let Some(request) = request else { return Vec::new() };
            request.await.ok().flatten().unwrap_or_default()
        }
    }

    /// What each name in a file is (a type, a function…), as the server sees it: its
    /// tokens, and what their numbers stand for. None when it can't say.
    pub fn semantic_tokens(
        &self,
        path: &Path,
    ) -> impl Future<Output = Option<(Vec<lsp_types::SemanticToken>, Arc<crate::lsp::SemanticLegend>)>> + use<> {
        let request = self.server_for(path).zip(uri_for(path)).and_then(|(server, uri)| {
            let legend = server.semantic_legend()?;
            let request =
                server.request::<lsp_types::request::SemanticTokensFullRequest>(lsp_types::SemanticTokensParams {
                    text_document: TextDocumentIdentifier { uri },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                });
            Some((request, legend))
        });
        async move {
            let (request, legend) = request?;
            match request.await.ok().flatten()? {
                lsp_types::SemanticTokensResult::Tokens(tokens) => Some((tokens.data, legend)),
                lsp_types::SemanticTokensResult::Partial(partial) => Some((partial.data, legend)),
            }
        }
    }

    /// The type and parameter hints for `range` of a file.
    pub fn inlay_hints(
        &self,
        path: &Path,
        range: lsp_types::Range,
    ) -> impl Future<Output = Vec<lsp_types::InlayHint>> + use<> {
        let request = self.server_for(path).zip(uri_for(path)).map(|(server, uri)| {
            server.request::<lsp_types::request::InlayHintRequest>(lsp_types::InlayHintParams {
                text_document: TextDocumentIdentifier { uri },
                range,
                work_done_progress_params: Default::default(),
            })
        });
        async move {
            let Some(request) = request else { return Vec::new() };
            request.await.ok().flatten().unwrap_or_default()
        }
    }

    /// The code lenses of a file ("3 references", "▶ Run Test"), maybe without their words.
    pub fn code_lenses(&self, path: &Path) -> impl Future<Output = Vec<lsp_types::CodeLens>> + use<> {
        let request = self.server_for(path).zip(uri_for(path)).map(|(server, uri)| {
            server.request::<lsp_types::request::CodeLensRequest>(lsp_types::CodeLensParams {
                text_document: TextDocumentIdentifier { uri },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
        });
        async move {
            let Some(request) = request else { return Vec::new() };
            request.await.ok().flatten().unwrap_or_default()
        }
    }

    /// A code lens with its words (and what it does), as the server puts them.
    pub fn resolve_code_lens(
        &self,
        path: &Path,
        lens: lsp_types::CodeLens,
    ) -> impl Future<Output = Option<lsp_types::CodeLens>> + use<> {
        let request = self.server_for(path).map(|server| server.request::<lsp_types::request::CodeLensResolve>(lens));
        async move { request?.await.ok() }
    }

    /// The servers that care about renaming `path`: its language's, or for a folder,
    /// every one running (a folder can hold a module).
    fn servers_for_rename(&self, path: &Path) -> Vec<Arc<LanguageServer>> {
        // Every one of its kind (Python's, one per package): code elsewhere may name it.
        if let Some(config) = config_for(path).filter(|_| self.server_for(path).is_some()) {
            return self
                .servers
                .iter()
                .filter(|((name, _), _)| *name == config.name)
                .filter_map(|(_, state)| match state {
                    ServerState::Running { server } => Some(server.clone()),
                    _ => None,
                })
                .collect();
        }
        if path.is_file() {
            return Vec::new();
        }
        self.servers
            .values()
            .filter_map(|state| match state {
                ServerState::Running { server } => Some(server.clone()),
                _ => None,
            })
            .collect()
    }

    fn rename_params(from: &Path, to: &Path) -> Option<lsp_types::RenameFilesParams> {
        let (old, new) = (uri_for(from)?, uri_for(to)?);
        Some(lsp_types::RenameFilesParams {
            files: vec![lsp_types::FileRename { old_uri: old.to_string(), new_uri: new.to_string() }],
        })
    }

    /// The edits to make before renaming `from` to `to`, so the code naming it still does.
    pub fn will_rename(&self, from: &Path, to: &Path) -> impl Future<Output = Vec<lsp_types::WorkspaceEdit>> + use<> {
        let requests: Vec<_> = match Self::rename_params(from, to) {
            Some(params) => self
                .servers_for_rename(from)
                .into_iter()
                .map(|server| server.request::<lsp_types::request::WillRenameFiles>(params.clone()))
                .collect(),
            None => Vec::new(),
        };
        async move {
            let mut edits = Vec::new();
            for request in requests {
                if let Ok(Some(edit)) = request.await {
                    edits.push(edit);
                }
            }
            edits
        }
    }

    /// Tells the servers a file or folder was renamed.
    pub fn did_rename(&self, from: &Path, to: &Path) {
        let Some(params) = Self::rename_params(from, to) else { return };
        // Renamed already: the servers are found from the new path.
        for server in self.servers_for_rename(to) {
            server.notify::<lsp_types::notification::DidRenameFiles>(params.clone());
        }
    }

    /// Where the symbol at `position` is used in this file.
    pub fn document_highlight(
        &self,
        path: &Path,
        position: Position,
    ) -> impl Future<Output = Vec<lsp_types::DocumentHighlight>> + use<> {
        let request = self.server_for(path).zip(Self::position_params(path, position)).map(|(server, params)| {
            server.request::<lsp_types::request::DocumentHighlightRequest>(lsp_types::DocumentHighlightParams {
                text_document_position_params: params,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
        });
        async move {
            let Some(request) = request else { return Vec::new() };
            request.await.ok().flatten().unwrap_or_default()
        }
    }

    /// The edits renaming the symbol at `position` to `new_name` takes, in every file.
    pub fn rename(
        &self,
        path: &Path,
        position: Position,
        new_name: String,
    ) -> impl Future<Output = Result<lsp_types::WorkspaceEdit, String>> + use<> {
        let request = self.server_for(path).zip(Self::position_params(path, position)).map(|(server, params)| {
            server.request::<Rename>(lsp_types::RenameParams {
                text_document_position: params,
                new_name,
                work_done_progress_params: Default::default(),
            })
        });
        async move {
            let Some(request) = request else { return Err("No language server for this file.".into()) };
            match request.await {
                Ok(Some(edit)) => Ok(edit),
                Ok(None) => Err("This can't be renamed.".into()),
                Err(err) => Err(err.to_string()),
            }
        }
    }

    /// The edits that format the whole file.
    pub fn format(
        &self,
        path: &Path,
        tab_size: u32,
        insert_spaces: bool,
    ) -> impl Future<Output = Vec<lsp_types::TextEdit>> + use<> {
        self.format_part(path, None, tab_size, insert_spaces)
    }

    /// Whether the server for `path` can format part of a file.
    pub fn formats_ranges(&self, path: &Path) -> bool {
        self.server_for(path).is_some_and(|s| s.formats_ranges())
    }

    /// The edits that format `range` of the file (the whole of it without one).
    pub fn format_part(
        &self,
        path: &Path,
        range: Option<lsp_types::Range>,
        tab_size: u32,
        insert_spaces: bool,
    ) -> impl Future<Output = Vec<lsp_types::TextEdit>> + use<> {
        let options = lsp_types::FormattingOptions {
            tab_size,
            insert_spaces,
            trim_trailing_whitespace: Some(true),
            insert_final_newline: Some(true),
            trim_final_newlines: Some(true),
            ..Default::default()
        };
        let request = self.server_for(path).zip(uri_for(path)).map(|(server, uri)| {
            let text_document = TextDocumentIdentifier { uri };
            match range {
                None => server
                    .request::<Formatting>(lsp_types::DocumentFormattingParams {
                        text_document,
                        options,
                        work_done_progress_params: Default::default(),
                    })
                    .boxed_local(),
                Some(range) => server
                    .request::<lsp_types::request::RangeFormatting>(lsp_types::DocumentRangeFormattingParams {
                        text_document,
                        range,
                        options,
                        work_done_progress_params: Default::default(),
                    })
                    .boxed_local(),
            }
        });
        async move {
            let Some(request) = request else { return Vec::new() };
            request.await.ok().flatten().unwrap_or_default()
        }
    }

    /// The fixes and refactorings the server offers for `range`, given the problems there.
    pub fn code_actions(
        &self,
        path: &Path,
        range: lsp_types::Range,
        diagnostics: Vec<Diagnostic>,
    ) -> impl Future<Output = Vec<lsp_types::CodeActionOrCommand>> + use<> {
        self.code_actions_of(path, range, diagnostics, None)
    }

    /// The code actions of the kinds in `only` (all when None): `source.organizeImports`…
    pub fn code_actions_of(
        &self,
        path: &Path,
        range: lsp_types::Range,
        diagnostics: Vec<Diagnostic>,
        only: Option<Vec<lsp_types::CodeActionKind>>,
    ) -> impl Future<Output = Vec<lsp_types::CodeActionOrCommand>> + use<> {
        let request = self.server_for(path).zip(uri_for(path)).map(|(server, uri)| {
            server.request::<lsp_types::request::CodeActionRequest>(lsp_types::CodeActionParams {
                text_document: TextDocumentIdentifier { uri },
                range,
                context: lsp_types::CodeActionContext {
                    diagnostics,
                    only,
                    trigger_kind: Some(lsp_types::CodeActionTriggerKind::INVOKED),
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            })
        });
        async move {
            let Some(request) = request else { return Vec::new() };
            request.await.ok().flatten().unwrap_or_default()
        }
    }

    /// Fills in the edit of an action that came without one.
    pub fn resolve_code_action(
        &self,
        path: &Path,
        action: lsp_types::CodeAction,
    ) -> impl Future<Output = Result<lsp_types::CodeAction, String>> + use<> {
        let request =
            self.server_for(path).map(|server| server.request::<lsp_types::request::CodeActionResolveRequest>(action));
        async move {
            match request {
                Some(request) => request.await,
                None => Err("No language server for this file.".into()),
            }
        }
    }

    /// The rest of a completion the server left out of the list (the import it adds, for
    /// typescript-language-server), asked for once it's picked.
    pub fn resolve_completion(
        &self,
        path: &Path,
        item: lsp_types::CompletionItem,
    ) -> impl Future<Output = Result<lsp_types::CompletionItem, String>> + use<> {
        let request =
            self.server_for(path).map(|server| server.request::<lsp_types::request::ResolveCompletionItem>(item));
        async move {
            match request {
                Some(request) => request.await,
                None => Err("No language server for this file.".into()),
            }
        }
    }

    /// Runs a server command (a fix that works through the server, which then sends edits).
    pub fn execute_command(
        &self,
        path: &Path,
        command: lsp_types::Command,
    ) -> impl Future<Output = Result<Option<lsp_types::WorkspaceEdit>, String>> + use<> {
        let request = self.server_for(path).map(|server| {
            server.request::<lsp_types::request::ExecuteCommand>(lsp_types::ExecuteCommandParams {
                command: command.command,
                arguments: command.arguments.unwrap_or_default(),
                work_done_progress_params: Default::default(),
            })
        });
        async move {
            // (Its edits come as workspace/applyEdit, made as they come. An answer carrying the
            // edit too, as pyright's does, is given back to say one is coming, not to make
            // a second time.)
            let edit = |value: Option<serde_json::Value>| {
                value
                    .filter(|v| v.get("changes").is_some() || v.get("documentChanges").is_some())
                    .and_then(|v| serde_json::from_value::<lsp_types::WorkspaceEdit>(v).ok())
            };
            match request {
                Some(request) => request.await.map(edit),
                None => Err("No language server for this file.".into()),
            }
        }
    }

    /// Problems for a file, as a server would publish them.
    #[cfg(test)]
    pub fn set_diagnostics(&mut self, path: PathBuf, diagnostics: Vec<Diagnostic>) {
        self.diagnostics_version += 1;
        self.diagnostics_versions.insert(path.clone(), self.diagnostics_version);
        self.diagnostics.insert(path, diagnostics);
    }

    /// The files the servers report an error in (each looked at once, however many).
    pub fn files_with_errors(&self) -> std::collections::HashSet<PathBuf> {
        self.diagnostics
            .iter()
            .filter(|(_, list)| list.iter().any(|d| d.severity == Some(lsp_types::DiagnosticSeverity::ERROR)))
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Every problem the servers have reported, by file.
    pub fn all_diagnostics(&self) -> impl Iterator<Item = (&PathBuf, &Diagnostic)> {
        self.diagnostics.iter().flat_map(|(path, list)| list.iter().map(move |d| (path, d)))
    }

    /// After a change that can make or remove an environment: if any folder's Python files
    /// would now go to another server (a package's environment made, or gone), Python's
    /// servers start again.
    pub fn python_folders_changed(&mut self, cx: &mut Context<Self>) {
        let moved = self.python_roots.borrow().iter().any(|(folder, served)| {
            let project = self.root_for(folder);
            crate::python_env::owner_for(&project, folder).map_or(project, |(owner, _)| owner) != *served
        });
        if moved {
            self.restart_python(cx);
        }
    }

    /// Stops every server politely.
    /// Python's language server started again (the project's environment changed: it reads
    /// the packages from the new one), its open files handed to it again.
    pub fn restart_python(&mut self, cx: &mut Context<Self>) {
        // (Environments made or gone: which folder serves which file is worked out again.)
        self.python_roots.borrow_mut().clear();
        let running: Vec<ServerKey> =
            self.servers.keys().filter(|(name, _)| crate::lsp::is_python_server(name)).cloned().collect();
        let mut names: Vec<&'static str> = Vec::new();
        for key in running {
            if let Some(ServerState::Running { server }) = self.servers.remove(&key) {
                drop(server.request::<Shutdown>(()));
                server.notify::<Exit>(());
            }
            if !names.contains(&key.0) {
                names.push(key.0);
            }
        }
        for name in names {
            crate::lsp::log::append(name, "restarting: the project's Python environment changed");
            let open: Vec<(PathBuf, Rope)> = self
                .documents
                .iter()
                .filter(|(p, _)| config_for(p).is_some_and(|c| c.name == name))
                .map(|(p, t)| (p.clone(), t.clone()))
                .collect();
            for (path, text) in open {
                self.open(&path, text, cx);
            }
        }
        cx.notify();
    }

    pub fn shutdown(&mut self) {
        for state in self.servers.values() {
            if let ServerState::Running { server } = state {
                drop(server.request::<Shutdown>(()));
                server.notify::<Exit>(());
            }
        }
        self.servers.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A monorepo: package `a` with an environment of its own (holding a module only it
    /// has), package `b` without. Each file is checked once, with its own folder's Python:
    /// `a`'s import is found, `b`'s isn't. Needs pyright on the PATH (tests don't look in
    /// Null's own folder): `PATH="$HOME/Library/Application Support/Null/servers/node_modules/.bin:$PATH"
    /// cargo test each_package_s_python_files_use_its_environment -- --ignored`
    #[gpui::test]
    #[ignore]
    fn each_package_s_python_files_use_its_environment(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        let root = crate::tools::test_dir("lsp-python-packages");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::create_dir_all(root.join("a")).unwrap();
        let made = crate::tools::command("python3").args(["-m", "venv"]).arg(root.join("a/.venv")).status();
        assert!(made.unwrap().success());
        let lib = std::fs::read_dir(root.join("a/.venv/lib")).unwrap().next().unwrap().unwrap().path();
        std::fs::write(lib.join("site-packages/onlya.py"), "VALUE = 1\n").unwrap();
        std::fs::write(root.join("a/x.py"), "import onlya\nprint(onlya.VALUE)\nn: int = 'no'\n").unwrap();
        std::fs::write(root.join("b/y.py"), "import onlya\n").unwrap();
        let store = cx.new(|_| LspStore::new(root.clone()));
        for file in ["a/x.py", "b/y.py"] {
            let path = root.join(file);
            let text = Rope::from_str(&std::fs::read_to_string(&path).unwrap());
            store.update(cx, |s, cx| s.open(&path, text, cx));
        }
        let messages = |cx: &mut gpui::TestAppContext, file: &str| -> Vec<String> {
            store.read_with(cx, |s, _| s.diagnostics(&root.join(file)).iter().map(|d| d.message.clone()).collect())
        };
        let mut checked = false;
        for _ in 0..600 {
            cx.run_until_parked();
            if !messages(cx, "a/x.py").is_empty() && !messages(cx, "b/y.py").is_empty() {
                checked = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let states = store.read_with(cx, |s, _| {
            [s.readiness(&root.join("a/x.py")), s.readiness(&root.join("b/y.py"))].map(|r| format!("{r:?}")).join(" / ")
        });
        assert!(checked, "never checked: {states} {:?} {:?}", messages(cx, "a/x.py"), messages(cx, "b/y.py"));
        // Settled: a's only problem is its own type error, b can't find a's module.
        std::thread::sleep(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        let a = messages(cx, "a/x.py");
        assert!(a.iter().all(|m| !m.contains("onlya")) && a.iter().any(|m| m.contains("int")), "{a:?}");
        assert!(messages(cx, "b/y.py").iter().any(|m| m.contains("onlya")));
        // Two servers: the package's and the project's.
        assert_eq!(store.read_with(cx, |s, _| s.servers.len()), 2);
        store.update(cx, |s, _| s.shutdown());
        std::fs::remove_dir_all(&root).ok();
    }

    /// What's New (in Null's own folder) is served there, not by the window's folder (which
    /// may not be trusted: it showed Safe mode); a library's file, by the window's folder.
    #[test]
    fn null_s_own_files_are_served_in_its_own_folder() {
        let project = crate::tools::test_dir("lsp-own-files");
        let store = LspStore::new(project.clone());
        let own = crate::tools::data_dir().unwrap();
        std::fs::create_dir_all(&own).unwrap();
        let whats_new = own.join("What's New.md");
        std::fs::write(&whats_new, "# new\n").unwrap();
        assert!(crate::trust::own_folder(&whats_new).is_some());
        assert_eq!(store.root_for(&whats_new), own);
        assert_eq!(store.root_for(Path::new("/elsewhere/lib/src/lib.rs")), project);
        assert_eq!(store.root_for(&project.join("src/main.rs")), project);
    }

    /// TypeScript's server is told the TypeScript beside it, unless the project has its own.
    #[test]
    #[cfg(unix)]
    fn typescript_s_server_is_told_its_typescript() {
        let dir = crate::tools::test_dir("lsp-tsserver");
        let _ = std::fs::remove_dir_all(&dir);
        let modules = dir.join("servers/node_modules");
        std::fs::create_dir_all(modules.join(".bin")).unwrap();
        std::fs::create_dir_all(modules.join("typescript-language-server/lib")).unwrap();
        std::fs::create_dir_all(modules.join("typescript/lib")).unwrap();
        std::fs::write(modules.join("typescript-language-server/lib/cli.mjs"), "").unwrap();
        std::fs::write(modules.join("typescript/lib/tsserver.js"), "").unwrap();
        let program = modules.join(".bin/typescript-language-server");
        std::os::unix::fs::symlink("../typescript-language-server/lib/cli.mjs", &program).unwrap();
        let project = dir.join("app");
        std::fs::create_dir_all(&project).unwrap();
        let found = typescript_for(&program, &project).unwrap();
        assert!(found.ends_with("node_modules/typescript/lib/tsserver.js"), "{found}");
        // Its own: the server finds that one.
        std::fs::create_dir_all(project.join("node_modules/typescript/lib")).unwrap();
        std::fs::write(project.join("node_modules/typescript/lib/tsserver.js"), "").unwrap();
        assert_eq!(typescript_for(&program, &project.join("src")), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A type's place among types, from clangd (Xcode's): what `Mid` comes from (`Base`),
    /// what comes from it (`Leaf`). `cargo test types_around_a_type -- --ignored`
    #[gpui::test]
    #[ignore]
    fn types_around_a_type(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        let root = crate::tools::test_dir("lsp-types-around");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = dunce::canonicalize(&root).unwrap();
        let path = root.join("shapes.cpp");
        let text = "struct Base {};\nstruct Mid : Base {};\nstruct Leaf : Mid {};\nint main() { Leaf l; (void)l; }\n";
        std::fs::write(&path, text).unwrap();
        let store = cx.new(|_| LspStore::new(root.clone()));
        store.update(cx, |s, cx| s.open(&path, Rope::from_str(text), cx));
        let ready = |cx: &mut gpui::TestAppContext| {
            store.read_with(cx, |s, _| matches!(s.readiness(&path), Some(Readiness::Ready { .. })))
        };
        for _ in 0..600 {
            cx.run_until_parked();
            if ready(cx) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ready(cx), "clangd never got ready");
        std::thread::sleep(std::time::Duration::from_secs(1));
        // On `Mid` (line 1, column 8).
        let mid = Position::new(1, 8);
        let lines =
            |found: Vec<lsp_types::Location>| -> Vec<u32> { found.iter().map(|l| l.range.start.line).collect() };
        // (Answered by the real server: waited for as it works.)
        let ask = |cx: &mut gpui::TestAppContext, up: bool| -> Vec<lsp_types::Location> {
            let answer = std::sync::Arc::new(std::sync::Mutex::new(None));
            let request = store.read_with(cx, |s, _| s.types_around(&path, mid, up));
            let into = answer.clone();
            cx.background_executor.spawn(async move { *into.lock().unwrap() = Some(request.await) }).detach();
            for _ in 0..200 {
                cx.run_until_parked();
                if let Some(found) = answer.lock().unwrap().take() {
                    return found;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            panic!("no answer");
        };
        assert_eq!(lines(ask(cx, true)), [0], "Base");
        assert_eq!(lines(ask(cx, false)), [2], "Leaf");
        store.update(cx, |s, _| s.shutdown());
        std::fs::remove_dir_all(&root).ok();
    }

    /// Python's server is told each folder's Python: a package's own environment, else the
    /// project's; other servers and settings, nothing (their defaults).
    #[test]
    #[cfg(unix)] // (Environments as Unix lays them out: bin/python.)
    fn python_s_server_is_told_each_folder_s_python() {
        let root = crate::tools::test_dir("lsp-python-config");
        let _ = std::fs::remove_dir_all(&root);
        for env in [".venv", "api/.venv"] {
            std::fs::create_dir_all(root.join(env).join("bin")).unwrap();
            std::fs::write(root.join(env).join("bin/python"), "").unwrap();
        }
        let store = LspStore::new(root.clone());
        let ask = |server: &str, scope: &Path, section: &str| {
            let uri = uri_for(scope).unwrap();
            store.configuration(server, &serde_json::json!({ "scopeUri": uri.as_str(), "section": section }))
        };
        let python = |env: &str| serde_json::json!({ "pythonPath": root.join(env).join("bin/python") });
        assert_eq!(ask("pyright", &root.join("api"), "python"), python("api/.venv"));
        assert_eq!(ask("basedpyright", &root, "python"), python(".venv"));
        assert_eq!(ask("pyright", &root, "python.analysis"), Value::Null);
        assert_eq!(ask("rust-analyzer", &root, "python"), Value::Null);
        std::fs::remove_dir_all(&root).ok();
    }

    /// A file's own problems keep their version when another file's change.
    #[test]
    fn each_file_s_problems_have_their_own_version() {
        let mut store = LspStore::new(PathBuf::from("/p"));
        let (a, b) = (PathBuf::from("/p/a.rs"), PathBuf::from("/p/b.rs"));
        assert_eq!(store.diagnostics_version_of(&a), 0);
        store.set_diagnostics(a.clone(), Vec::new());
        let of_a = store.diagnostics_version_of(&a);
        assert!(of_a > 0);
        store.set_diagnostics(b.clone(), Vec::new());
        assert_eq!(store.diagnostics_version_of(&a), of_a, "b's don't touch a's");
        assert!(store.diagnostics_version_of(&b) > of_a);
    }

    /// rust-analyzer's answer for a macro, as it sends it, and no macro there.
    #[test]
    fn a_macro_expansion_is_read() {
        let answer = serde_json::json!({ "name": "println", "expansion": "{ $crate::io::_print(...); }" });
        let expanded: Option<ExpandedMacro> = serde_json::from_value(answer).unwrap();
        assert_eq!(expanded.map(|e| e.name), Some("println".to_string()));
        let none: Option<ExpandedMacro> = serde_json::from_value(serde_json::Value::Null).unwrap();
        assert_eq!(none, None);
        assert_eq!(<ExpandMacro as lsp_types::request::Request>::METHOD, "rust-analyzer/expandMacro");
        // Cargo.toml and the parent module, asked as rust-analyzer reads them.
        let params = OpenCargoTomlParams {
            text_document: TextDocumentIdentifier { uri: "file:///a/src/main.rs".parse().unwrap() },
        };
        assert_eq!(
            serde_json::to_value(params).unwrap(),
            serde_json::json!({ "textDocument": { "uri": "file:///a/src/main.rs" } })
        );
        assert_eq!(<ParentModule as lsp_types::request::Request>::METHOD, "experimental/parentModule");
        // A docs link, as a plain address or with a local one.
        let plain: Option<DocsLink> = serde_json::from_value(serde_json::json!("https://docs.rs/x")).unwrap();
        assert_eq!(plain.and_then(DocsLink::web).as_deref(), Some("https://docs.rs/x"));
        let both: Option<DocsLink> =
            serde_json::from_value(serde_json::json!({ "web": "https://doc.rust-lang.org/std", "local": null }))
                .unwrap();
        assert_eq!(both.and_then(DocsLink::web).as_deref(), Some("https://doc.rust-lang.org/std"));
    }
}
