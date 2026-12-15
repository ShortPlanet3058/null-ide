//! Extensions' code: commands written in any language that compiles to WebAssembly, run
//! by an interpreter inside Null with nothing of the computer in reach. A command is given
//! text (the selection, or the file) and gives text back, or a message: it can't read
//! files, reach the network, run programs or see anything else. Its module is checked
//! before it runs, gets a fresh memory each time (at most `MEMORY`), and is stopped after
//! `FUEL` steps of work, so a command that never ends can't hold Null up.
//!
//! What a module has to export (see docs/extensions.md):
//!
//! - `memory`,
//! - `null_alloc(len: i32) -> i32`: room for `len` bytes, where Null writes the request,
//! - `null_run(ptr: i32, len: i32) -> i64`: runs the request (JSON, UTF-8) and returns
//!   where its answer is (JSON too), as `ptr << 32 | len`.
//!
//! It may import nothing: a module asking for something (a WASI function, say) is refused
//! before it runs, with what it asked for.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

/// How much work a command may do (a second or two's worth), then it's stopped.
pub const FUEL: u64 = 1_000_000_000;
/// The most memory a command may have.
pub const MEMORY: usize = 256 << 20;
/// The largest text a command may give back.
const LARGEST_ANSWER: usize = 64 << 20;

/// The version of what a command is sent and answers (`"api"` in each request). Version 1
/// keeps working as it is: anything new comes as a new field, which code that doesn't know
/// it leaves alone. A change that couldn't be made that way would be version 2, sent only to
/// code that says it reads it.
pub const API: u32 = 1;

/// What a command is asked: the text it works on, and about the file.
#[derive(Serialize)]
pub struct Request<'a> {
    /// The command's id, as the manifest names it.
    pub command: &'a str,
    pub text: &'a str,
    /// Whether `text` is the selection (else it's the whole file).
    pub selection: bool,
    /// The file's name (`notes.md`), when it has one.
    pub file: Option<&'a str>,
    /// Its language, as Null names it ("Markdown", "Plain Text").
    pub language: &'a str,
}

/// What a command answers.
#[derive(Deserialize, Debug, Default, PartialEq)]
pub struct Answer {
    /// The text in place of the one given.
    #[serde(default)]
    pub text: Option<String>,
    /// Something to tell the person.
    #[serde(default)]
    pub message: Option<String>,
    /// Why it couldn't do it.
    #[serde(default)]
    pub error: Option<String>,
}

/// One engine for every extension: it counts the work each command does.
fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::default();
        config.consume_fuel(true);
        Engine::new(&config)
    })
}

/// An extension's module, checked and ready to run. (Read once, on first use.)
pub struct Code {
    module: Result<Module, String>,
}

impl Code {
    /// The module in `bytes`, checked: a module that isn't valid WebAssembly, or that asks
    /// for anything, isn't run.
    pub fn new(bytes: &[u8]) -> Self {
        Self { module: compile(bytes) }
    }

    pub fn read(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => Self::new(&bytes),
            Err(e) => Self { module: Err(format!("its code can't be read: {e}")) },
        }
    }

    /// Why it can't run, if it can't.
    pub fn problem(&self) -> Option<&str> {
        self.module.as_ref().err().map(String::as_str)
    }

    /// Runs `request`: the command's answer, or why there's none, said for people.
    pub fn run(&self, request: &Request) -> Result<Answer, String> {
        self.run_with(request, FUEL)
    }

    fn run_with(&self, request: &Request, fuel: u64) -> Result<Answer, String> {
        let module = self.module.as_ref().map_err(Clone::clone)?;
        run(module, request, fuel)
    }
}

/// What a command is sent, as JSON: the request, with the version of the whole (`"api"`).
fn sent(request: &Request) -> Result<Vec<u8>, String> {
    #[derive(Serialize)]
    struct Sent<'a> {
        api: u32,
        #[serde(flatten)]
        request: &'a Request<'a>,
    }
    serde_json::to_vec(&Sent { api: API, request }).map_err(|e| e.to_string())
}

fn compile(bytes: &[u8]) -> Result<Module, String> {
    let module = Module::new(engine(), bytes).map_err(|e| format!("its code isn't WebAssembly Null can run: {e}"))?;
    if let Some(import) = module.imports().next() {
        return Err(format!(
            "its code asks for {}.{}, and extensions' code is given nothing of the computer",
            import.module(),
            import.name()
        ));
    }
    for (name, wanted) in [("memory", "a memory"), ("null_alloc", "a function"), ("null_run", "a function")] {
        if module.get_export(name).is_none() {
            return Err(format!("its code has no {name} ({wanted} it must export)"));
        }
    }
    Ok(module)
}

/// Why a run stopped, said for people.
fn stopped(e: wasmi::Error) -> String {
    match e.as_trap_code() {
        Some(wasmi::TrapCode::OutOfFuel) => "it took too long and was stopped".into(),
        Some(wasmi::TrapCode::GrowthOperationLimited) => "it wanted too much memory and was stopped".into(),
        Some(code) => format!("it stopped with an error ({code})"),
        None => format!("it stopped with an error ({e})"),
    }
}

fn run(module: &Module, request: &Request, fuel: u64) -> Result<Answer, String> {
    let limits = StoreLimitsBuilder::new()
        .memory_size(MEMORY)
        .memories(1)
        .tables(4)
        .table_elements(100_000)
        .instances(1)
        .trap_on_grow_failure(true)
        .build();
    let mut store: Store<StoreLimits> = Store::new(engine(), limits);
    store.limiter(|limits| limits);
    store.set_fuel(fuel).map_err(|e| e.to_string())?;
    let linker = Linker::<StoreLimits>::new(engine());
    let instance = linker.instantiate_and_start(&mut store, module).map_err(stopped)?;
    let memory = instance.get_memory(&store, "memory").ok_or("its code exports no memory")?;
    let alloc = instance
        .get_typed_func::<i32, i32>(&store, "null_alloc")
        .map_err(|_| "its null_alloc isn't (i32) -> i32".to_string())?;
    let run = instance
        .get_typed_func::<(i32, i32), i64>(&store, "null_run")
        .map_err(|_| "its null_run isn't (i32, i32) -> i64".to_string())?;

    let request = sent(request)?;
    let len = i32::try_from(request.len()).map_err(|_| "the text is too large for it".to_string())?;
    let at = alloc.call(&mut store, len).map_err(stopped)?;
    memory
        .write(&mut store, at as u32 as usize, &request)
        .map_err(|_| "its null_alloc gave room outside its memory".to_string())?;
    let answer = run.call(&mut store, (at, len)).map_err(stopped)?;
    let (at, len) = ((answer as u64 >> 32) as usize, (answer as u64 & 0xffff_ffff) as usize);
    if len > LARGEST_ANSWER {
        return Err("its answer is too large".into());
    }
    let mut bytes = vec![0; len];
    memory.read(&store, at, &mut bytes).map_err(|_| "its answer is outside its memory".to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| format!("its answer can't be read: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each request says the version of what's sent (`"api": 1`), beside what it was.
    #[test]
    fn a_request_says_its_version() {
        let request = Request { command: "c", text: "t", selection: true, file: Some("a.md"), language: "Markdown" };
        let sent: serde_json::Value = serde_json::from_slice(&sent(&request).unwrap()).unwrap();
        assert_eq!(sent["api"], 1);
        assert_eq!(
            (sent["command"].as_str(), sent["text"].as_str(), sent["selection"].as_bool()),
            (Some("c"), Some("t"), Some(true))
        );
    }

    fn request(text: &str) -> Request<'_> {
        Request { command: "go", text, selection: true, file: Some("a.md"), language: "Markdown" }
    }

    /// A module answering `answer` (JSON) whatever it's asked; `work` runs before it.
    fn module(answer: &str, work: &str) -> Vec<u8> {
        let escaped: String = answer.bytes().map(|b| format!("\\{b:02x}")).collect();
        wat(&format!(
            r#"(module
                (memory (export "memory") 1)
                (data (i32.const 0) "{escaped}")
                (func (export "null_alloc") (param i32) (result i32) (i32.const 4096))
                (func (export "null_run") (param i32 i32) (result i64)
                  {work}
                  (i64.const {len})))"#,
            len = answer.len()
        ))
    }

    fn wat(text: &str) -> Vec<u8> {
        // (wasmi reads the text format with its "wat" feature, on for tests.)
        text.as_bytes().to_vec()
    }

    #[test]
    fn a_command_answers_with_text() {
        let code = Code::new(&module(r#"{"text":"done"}"#, ""));
        assert_eq!(code.problem(), None);
        let answer = code.run(&request("x")).unwrap();
        assert_eq!(answer, Answer { text: Some("done".into()), ..Answer::default() });
    }

    #[test]
    fn the_request_arrives_in_its_memory() {
        // Answers with the request it was given: what Null wrote, where it was asked to.
        let code = Code::new(&wat(r#"(module
                (memory (export "memory") 1)
                (func (export "null_alloc") (param i32) (result i32) (i32.const 1024))
                (func (export "null_run") (param $at i32) (param $len i32) (result i64)
                  ;; {"text": <the request> } is too much for a test: the request is a JSON
                  ;; object, and so is an answer, so its keys are read as the answer's.
                  (i64.or (i64.shl (i64.extend_i32_u (local.get $at)) (i64.const 32))
                          (i64.extend_i32_u (local.get $len)))))"#));
        // The request's own "text" comes back as the answer's.
        let answer = code.run(&request("hello")).unwrap();
        assert_eq!(answer.text.as_deref(), Some("hello"));
    }

    #[test]
    fn a_command_that_never_ends_is_stopped() {
        let code = Code::new(&module(r#"{}"#, "(loop $forever (br $forever))"));
        // (Less than in use: a test build runs slowly.)
        let error = code.run_with(&request("x"), 10_000_000).unwrap_err();
        assert!(error.contains("took too long"), "{error}");
    }

    #[test]
    fn a_command_wanting_too_much_memory_is_stopped() {
        // 64 KiB pages: 8192 of them is 512 MiB.
        let code = Code::new(&module(r#"{}"#, "(drop (memory.grow (i32.const 8192)))"));
        let error = code.run(&request("x")).unwrap_err();
        assert!(error.contains("too much memory"), "{error}");
    }

    #[test]
    fn a_module_starting_with_too_much_memory_is_stopped() {
        // 20 000 pages of 64 KiB: 1.25 GB asked for up front, not grown into.
        let code = Code::new(
            br#"(module
                (memory (export "memory") 20000)
                (func (export "null_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "null_run") (param i32 i32) (result i64) (i64.const 0)))"#,
        );
        let error = code.run(&request("x")).unwrap_err();
        assert!(error.contains("memory"), "{error}");
    }

    #[test]
    fn endless_recursion_stops_the_command_not_null() {
        let code = Code::new(
            br#"(module
                (memory (export "memory") 1)
                (func $deeper (call $deeper))
                (func (export "null_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "null_run") (param i32 i32) (result i64) (call $deeper) (i64.const 0)))"#,
        );
        let error = code.run(&request("x")).unwrap_err();
        assert!(error.contains("stopped with an error"), "{error}");
    }

    #[test]
    fn code_asking_for_anything_is_refused() {
        let code = Code::new(&wat(r#"(module
                (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "null_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "null_run") (param i32 i32) (result i64) (i64.const 0)))"#));
        let problem = code.problem().unwrap();
        assert!(problem.contains("wasi_snapshot_preview1.fd_write"), "{problem}");
    }

    #[test]
    fn code_missing_what_it_must_export_is_said() {
        let code = Code::new(&wat(r#"(module (memory (export "memory") 1))"#));
        assert!(code.problem().unwrap().contains("null_alloc"));
        assert!(Code::new(b"not wasm").problem().unwrap().contains("isn't WebAssembly"));
    }

    #[test]
    fn an_answer_outside_its_memory_is_refused() {
        let code = Code::new(&wat(r#"(module
                (memory (export "memory") 1)
                (func (export "null_alloc") (param i32) (result i32) (i32.const 0))
                (func (export "null_run") (param i32 i32) (result i64) (i64.const 0x0000fff000001000)))"#));
        let error = code.run(&request("x")).unwrap_err();
        assert!(error.contains("outside its memory"), "{error}");
    }

    #[test]
    fn each_run_starts_afresh() {
        // A global counting runs: always 1, as nothing is kept from one run to the next.
        let code = Code::new(&wat(r#"(module
                (memory (export "memory") 1)
                (global $runs (mut i32) (i32.const 0))
                (data (i32.const 0) "{\"text\":\"0\"}")
                (func (export "null_alloc") (param i32) (result i32) (i32.const 4096))
                (func (export "null_run") (param i32 i32) (result i64)
                  (global.set $runs (i32.add (global.get $runs) (i32.const 1)))
                  (i32.store8 (i32.const 9) (i32.add (i32.const 48) (global.get $runs)))
                  (i64.const 12)))"#));
        for _ in 0..3 {
            assert_eq!(code.run(&request("x")).unwrap().text.as_deref(), Some("1"));
        }
    }
}
