# Making an extension for Null

An extension adds themes, languages, language servers, snippets or shortcuts to Null
without Null being rebuilt. For now extensions are **packs**: data only. Nothing in an
extension runs inside Null. A language server it names runs as its own program, the same
way Null's built-in servers do.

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

[`docs/extensions/zig`](extensions/zig) is a complete example. To try your own while you
make it, use **From a Folder…** in Settings → Extensions, and choose the folder again
after each change.

## extension.json

You can write comments in it (`//`), as in Null's settings file.

| Key | | |
|---|---|---|
| `id` | required | Lowercase letters, digits, `-` and `.` (`zig`, `acme.solarized`). It is also the folder's name once installed. Installing an extension with the same id replaces the old one. |
| `name`, `version` | required | Shown in Settings. |
| `description`, `author`, `repository` | | Shown in Settings. `repository` is the page that the **Page** button opens. |
| `themes` | | Each theme's name and its file: `{ "Zig Night": "themes/zig-night.json" }`. |
| `snippets` | | Snippet files in VS Code's format: `<language>.json` for one language, or `*.code-snippets` with a `scope`. |
| `languages` | | Languages Null has no grammar for. See below. |
| `servers` | | Language servers. See below. |
| `keys` | | Shortcuts, written as `"keys"` in settings: `{ "cmd-k z": "toggle focus mode" }`. A person's own shortcuts override them. |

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

## Publishing

Put the folder in a GitHub repository. Releases help: Null installs a repository's latest
release (its `.zip` asset, or else the release's source), or the main branch when there
are no releases. People can then install it by pasting the repository's link.

To have it listed in the catalog in Settings, ask for it to be added to
`null-ide.com/extensions/index.json`. Each entry gives the archive to download and its
SHA-256, so what people install is exactly what was listed.
