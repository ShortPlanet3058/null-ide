# Making an extension for Null

New to it? [Your first extension](extension-guide.md) makes one step by step, in about
fifteen minutes. This page is the reference: everything an extension can bring.

An extension adds themes, languages, language servers, snippets, shortcuts, commands or
the interface in another language to Null without Null being rebuilt. Most of it is data. Commands are code, as WebAssembly,
run inside Null with nothing of the computer in reach: a command is given the selection
or the file, and gives text back. A language server an extension names runs as its own
program, the same way Null's built-in servers do.

People install extensions from **Settings → Extensions** (⌘K, then "Extensions…"). They
can install one from the catalog, from a GitHub repository, from a `.zip` file's web
address, or from a folder. Each extension can be turned off or removed there.

## The folder

An extension is a folder with an `extension.json` file in it, plus the files that file
names:

```
zig/
  extension.json
  themes/zig-night.json
  snippets/zig.code-snippets
```

[`extensions/zig`](../extensions/zig) is a complete example, and
[`extensions/encode`](../extensions/encode) one with commands. To try your own while you
make it, use **From a Folder…** in Settings → Extensions, and choose the folder again
after each change.

## extension.json

You can write comments in it (`//`), as in Null's settings file.

| Key | | |
|---|---|---|
| `id` | required | Lowercase letters, digits, `-` and `.` (`zig`, `acme.solarized`). It is also the folder's name once installed. Installing an extension with the same id replaces the old one. |
| `name`, `version` | required | Shown in Settings. |
| `description`, `author`, `repository` | | Shown in Settings. `repository` is the page that the **Page** button opens. |
| `needs` | | The oldest Null it works with: `"0.4"`. An older Null doesn't install it, and says which version it needs. Leave it out if any Null with extensions will do. |
| `themes` | | Each theme's name and its file: `{ "Zig Night": "themes/zig-night.json" }`. |
| `snippets` | | Snippet files in VS Code's format: `<language>.json` for one language, or `*.code-snippets` with a `scope`. |
| `languages` | | Languages Null has no grammar for. See below. |
| `servers` | | Language servers. See below. |
| `keys` | | Shortcuts, written as `"keys"` in settings: `{ "cmd-k z": "toggle focus mode" }`. A person's own shortcuts override them. |
| `translations` | | The interface in other languages. See below. |
| `code`, `commands` | | A WebAssembly file, and the commands it runs. See below. |

Files must be inside the extension's folder. A path that leads outside it (`../`) isn't used.
Settings → Extensions lists anything in the file that Null can't use, next to the
extension.

### Themes

A theme file uses the same format as a theme of your own: a theme it's based on, and the
colours it changes.

```json
{ "based_on": "null", "colors": { "caret": "#f7a41d", "keyword": "#f7a41d" } }
```

To get every colour there is to change, run **New Theme of Your Own…** from ⌘K. It writes
a starter file with all of them.

### Languages

These are languages Null has no grammar for. Null colours their comments, strings,
keywords and numbers, plus names followed by `(` and names starting with a capital letter.

```json
{
  "name": "Zig",
  "extensions": ["zig", "zon"],
  "file_names": [],
  "line_comment": ["//"],
  "block_comment": ["/*", "*/"],
  "quotes": "\"'",
  "long_string": ["\"\"\"", "\"\"\""],
  "escapes": true,
  "keywords": ["const", "var", "fn"],
  "any_case": false,
  "capital_types": true
}
```

Only `name`, and `extensions` or `file_names`, are required.
- `quotes` lists the characters that open a string ending on the same line.
- `long_string` is the opening and closing marks of a string that can span lines.
- `any_case` makes keywords match in any case, as in SQL.

### Language servers

```json
{
  "name": "zls",
  "label": "Zig",
  "extensions": ["zig"],
  "language_id": "zig",
  "program": "zls",
  "args": [],
  "install": { "yours": "brew install zls" }
}
```

`install` says how to get the server. Null installs it into its own folder, never onto the
system, and only when the person clicks **Install** in Settings → Language servers:

- `{ "npm": ["package", "other-package"] }`: npm packages. Null brings Node.js along if
  the computer has none.
- `{ "go": "golang.org/x/tools/gopls" }`: a Go module (needs Go).
- `{ "download": { "version": "0.13.0", "program": "zls", "assets": [ … ] } }`: a
  program of its own, one download per system. Each asset has a `target` (`mac-arm`,
  `mac-x64`, `linux-arm`, `linux-x64`, `windows-arm` or `windows-x64`), a `url`
  (https), its `sha256`, and how it's `packed` (`plain`, `gz`, `tar.gz` or `zip`). A
  download whose checksum differs isn't installed.
- `{ "yours": "how to install it" }`: the person installs it themselves. Null finds it
  on the PATH and shows your text until then.

A server from an extension comes first for the files it serves, ahead of Null's own.

### Interface languages

Null is written in English. A language pack shows its menus, ⌘K, Settings and panels in
another language:

```json
"translations": [
  { "language": "fr", "name": "Français", "file": "fr.json" }
]
```

`language` is the language's code (`fr`, `de`, `pt-br`), and `name` is what Settings →
Appearance → Interface language lists, in the language itself. Installing a pack switches
the interface to it.

The file maps Null's English words to the translation:

```json
{
  "Open Folder…": "Ouvrir un dossier…",
  "Installed {id}.": "{id} installée.",
  "Wrap Lines": ""
}
```

- The English must be exactly as Null writes it. What a pack doesn't translate, or leaves
  empty, stays in English, so a pack can grow a piece at a time.
- `{id}`, `{n}` and the like are parts Null fills in. Keep them, anywhere in the sentence.
- ⌘K finds commands by their English names too.

[`extensions/french`](../extensions/french) is Null's own French pack. Its `fr.json`
lists every piece of text that can be translated so far, so it's the best place to start
another language.

### Commands

```json
"code": "encode.wasm",
"commands": [
  { "id": "base64-encode", "title": "Base64 Encode" },
  { "id": "sort-imports", "title": "Sort Imports", "takes": "file", "files": ["py"] }
]
```

Each command is listed in ⌘K as the extension's name and its title ("Encode: Base64
Encode"), and can be given a shortcut by that name (`"cmd-k b": "Encode: Base64 Encode"`).

- `takes`: `"selection"` (the default) gives the command the selection, or the whole
  file when nothing is selected. `"file"` always gives it the whole file.
- `files`: the file extensions it's for. It's listed for every file when there are none.

What the command gives back replaces the text it was given, as one change that ⌘Z
undoes. A file edited while the command runs is left as it is.

#### What the code is given, and what it isn't

The code runs in an interpreter inside Null, checked before it runs. Each time a
command runs, its module starts afresh: nothing is kept from one run to the next. It
may **import nothing**. It can't read or write files, reach the network, run programs or
know anything about the computer, and a module that asks for any of that (WASI, say)
isn't run. It's stopped after about a second's worth of work, or if it wants more than
256 MB of memory.

#### What the module exports

- `memory`.
- `null_alloc(len: i32) -> i32`: the address of room for `len` bytes. Null writes the
  request there.
- `null_run(at: i32, len: i32) -> i64`: runs the request (`len` bytes of JSON at `at`)
  and returns where its answer is, as `address << 32 | length`.

The request:

```json
{ "api": 1, "command": "base64-encode", "text": "hello", "selection": true,
  "file": "notes.md", "language": "Markdown" }
```

`selection` says whether `text` is the selection or the whole file. `file` is the
file's name, without its folder (`null` for a file never saved).

`api` is the version of the request and the answer. Version 1 keeps working: anything Null
adds later comes as a new field, so read the fields you use and ignore the others. A
change that couldn't be made that way would be a version 2, sent only to code that says
it reads it.

The answer has any of these:

```json
{ "text": "aGVsbG8=", "message": "Shown by the caret", "error": "Why it couldn't" }
```

#### In Rust

[`extensions/encode`](../extensions/encode) is a whole extension in Rust. Its
`src/lib.rs` ends with the part every extension needs, to copy as it is. Build it with:

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/encode.wasm .
```

Any language that builds a WebAssembly module without imports works the same way, for
example Zig (`-target wasm32-freestanding`), C with clang (`--target=wasm32
-nostdlib`), or AssemblyScript.

## Publishing

Put the folder in a GitHub repository. Releases help: Null installs a repository's latest
release (its `.zip` asset, or else the release's source), or the main branch when there
are no releases. People can then install it by pasting the repository's link.

To have it listed in the catalog in Settings, ask for it to be added to
`null-ide.com/extensions/index.json`. Each entry gives the archive to download and its
SHA-256, so what people install is exactly what was listed.
