# Your first extension

An extension is a folder with an `extension.json` file in it. This page makes one in two
steps: a theme, then a command. It takes about fifteen minutes. Everything an extension
can bring is in [the full reference](extensions.md).

The finished extension is in [`docs/extensions/my-first`](extensions/my-first).

## 1. A theme

Make a folder called `my-first` with two files in it.

`extension.json` says what the extension brings:

```json
{
  "id": "my-first",
  "name": "My First",
  "version": "0.1.0",
  "themes": { "Ocean": "ocean.json" }
}
```

`ocean.json` is the theme: one of Null's, with the colours you change.

```json
{
  "based_on": "null",
  "colors": {
    "background": "#0b1622",
    "caret": "#5fd7ff",
    "keyword": "#5fd7ff",
    "string": "#9ece6a"
  }
}
```

Then, in Null:

1. Open **Settings → Extensions**, click **From a Folder…** and choose `my-first`.
2. Press ⌘K and run **Ocean Theme**.

Change a colour, then choose the folder again with **From a Folder…** to see it. To get
every colour there is, run **New Theme of Your Own…** from ⌘K: it writes a file with all
of them.

## 2. A command

A command is code that Null runs on the selection: it gets the selected text and gives
text back. This one turns lines into a Markdown list, and back.

Commands are WebAssembly. This one is written in Rust, so you need
[Rust](https://rustup.rs) and its WebAssembly target:

```sh
rustup target add wasm32-unknown-unknown
```

In `my-first`, add a `Cargo.toml`:

```toml
[package]
name = "bullets"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"

[profile.release]
opt-level = "z"
lto = true
strip = true
panic = "abort"
```

And `src/lib.rs`. The top is the command. The part at the bottom is how Null talks to
it: copy it as it is into every extension.

```rust
use serde::Deserialize;
use serde_json::{Value, json};

/// What Null sends: the command's id and the selected text.
#[derive(Deserialize)]
struct Request {
    command: String,
    text: String,
}

/// What the extension does with it.
fn run(request: Request) -> Value {
    match request.command.as_str() {
        "bullets" => json!({ "text": bullets(&request.text) }),
        other => json!({ "error": format!("no command called {other}") }),
    }
}

/// Each line made a "- " item, or back to plain lines if they all are already.
fn bullets(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let all_bullets = lines.iter().filter(|l| !l.trim().is_empty()).all(|l| l.starts_with("- "));
    lines
        .iter()
        .map(|line| match (line.trim().is_empty(), all_bullets) {
            (true, _) => line.to_string(),
            (false, true) => line[2..].to_string(),
            (false, false) => format!("- {line}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------- Null's side of it: copy as it is ----------

#[unsafe(no_mangle)]
pub extern "C" fn null_alloc(len: i32) -> i32 {
    let mut room = Vec::<u8>::with_capacity(len as usize);
    let at = room.as_mut_ptr();
    std::mem::forget(room);
    at as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn null_run(at: i32, len: i32) -> i64 {
    let bytes = unsafe { Vec::from_raw_parts(at as *mut u8, len as usize, len as usize) };
    let answer = match serde_json::from_slice(&bytes) {
        Ok(request) => run(request),
        Err(e) => json!({ "error": e.to_string() }),
    };
    let answer: &'static [u8] = serde_json::to_vec(&answer).unwrap_or_default().leak();
    (answer.as_ptr() as i64) << 32 | answer.len() as i64
}
```

Build it, and put the result next to `extension.json`:

```sh
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/bullets.wasm .
```

Tell `extension.json` about the code and its command:

```json
{
  "id": "my-first",
  "name": "My First",
  "version": "0.1.0",
  "themes": { "Ocean": "ocean.json" },
  "code": "bullets.wasm",
  "commands": [
    { "id": "bullets", "title": "Bullet List", "files": ["md"] }
  ]
}
```

Choose the folder again with **From a Folder…**. Then open a Markdown file, select a few
lines, press ⌘K and run **My First: Bullet List**. Run it again to turn the list back into
lines. ⌘Z undoes it.

The command only sees the text it's given. It can't read files, reach the network or run
programs, and Null stops it if it runs for more than about a second.

## 3. Share it

Put the folder on GitHub, with the built `.wasm` in it. People install it by pasting the
repository's link into **Settings → Extensions**. If the repository has releases, Null
installs the latest one.

To have it listed in the catalog in Settings and on
[null-ide.com/extensions](https://null-ide.com/extensions.html), open an
[issue](https://github.com/ShortPlanet3058/null-ide/issues) with its link.

## Going further

[The full reference](extensions.md) covers everything else an extension can bring:
languages Null doesn't know, language servers, snippets, shortcuts, the interface in
another language, and what a command can answer. Three complete extensions are worth a
look: [Zig](../extensions/zig), [Encode](../extensions/encode) and
[Français](../extensions/french).
