<h1 align="center">Null</h1>

<p align="center"><strong>A calm, fast code editor where nothing gets in your way.</strong></p>

<p align="center">
  <a href="https://null-ide.com">Website</a> ·
  <a href="https://github.com/ShortPlanet3058/null-ide/releases/latest">Download</a> ·
  <a href="docs/guide.md">Guide</a> ·
  <a href="CHANGELOG.md">What's new</a>
</p>

![Null with a Rust file open: the files on the left, the code on true black](docs/images/editor.png)

Null is an editor built around one idea: the screen belongs to your code. No panels
competing for space, no badges asking for attention: the bars fade while you type and come
back when you look for them. Everything an IDE should do is there (language servers, git,
a terminal, tests, a debugger), a keystroke away and out of sight until then.

AI is a tool, not a co-pilot: hidden until you call it, never changing your code without
showing you the change, and nowhere at all when it's off.

## Why Null

- **Your code first.** One quiet window, a true-black theme that's easy on the eyes all day
  (and six others, light ones too), type set with care.
- **Fast.** Native and drawn on the GPU: it opens at once, big files included, and keeps up
  with your typing on a project of tens of thousands of files.
- **Everything, one keystroke away.** ⌘P goes to any file; ⌘K changes a setting or runs
  any command; menus and hints always name your keys.
- **AI when you ask.** Ask, or hand it a task; every change is shown in the file, line by
  line, to keep or undo. Your Claude, ChatGPT or Google AI plan, an API key (several are
  free), or a model on your own computer, or none at all.
- **Your hands already know it.** Keys from VS Code, JetBrains, Sublime Text or Zed, or Vim.

## What it does

<table>
<tr>
<td width="50%"><img src="docs/images/ai.png" alt="An AI change written into the code: the old lines struck through above the new ones"></td>
<td width="50%"><img src="docs/images/git.png" alt="The Git panel: the files changed, a message, Commit"></td>
</tr>
<tr>
<td><strong>⌘I changes code where it is.</strong> Describe a change; it's written in as a diff
to keep with ⇥ or undo with Esc. Ask about a line and the answer sits under it.</td>
<td><strong>Git in one panel.</strong> Commit whole files or parts of them, see the history,
switch branches, resolve conflicts in place, review pull requests.</td>
</tr>
</table>

- **Code intelligence** for Rust, Python, TypeScript, Go, C and C++, Swift and more: the
  language server is found, or installed for you in one click.
- **Writing** that thinks ahead: multiple cursors, folding, rename everywhere, quick fixes,
  snippets, Emmet, and Markdown with a live preview, tables, formulas and diagrams.
- **Run, test and debug** without leaving the code: tasks, the test at the cursor, a
  terminal whose errors join the problems list, breakpoints with values shown in the code.
- **Never lose work**: unsaved changes survive a crash, every save is kept for a month, and
  files changed on disk are never silently written over.
- **Folders anywhere**: inside WSL on Windows, or on a server over SSH with your own keys;
  the terminal, git, language servers and the debugger run where the files are.
- **Extensions**: themes, languages, language servers, snippets, sandboxed commands, and
  Null in French, from Settings → Extensions. [Make your own](docs/extension-guide.md).
- **Up to date in one click**: Null says when a new version is out (if you ask it to) and
  installs it when you click Update, checked against its signed release.

![⌘K: the theme, text size, wrapping and more, changed right in the list](docs/images/palette.png)

## Download

Get the latest version from the [releases page](https://github.com/ShortPlanet3058/null-ide/releases/latest).

| | |
|---|---|
| **macOS** 11 or later, Intel and Apple silicon | Open the `.dmg` and drag Null to Applications. The first time, macOS stops it (Null isn't notarized by Apple yet): open **System Settings → Privacy & Security** and click **Open Anyway**. |
| **Windows** 10 and 11 | Run the installer (`…-setup.exe`, no administrator needed): Null in the Start menu, `null` in your terminals, "Open with Null" on folders. Or unzip the `.zip` anywhere and run `null.exe`. If Windows says it protected your PC, click **More info → Run anyway** (Null isn't signed yet; with Smart App Control on, Windows doesn't offer that). |
| **Linux** x86-64, X11 or Wayland; Ubuntu 20.04, Debian 11, Fedora 32, RHEL 9 or newer (glibc 2.30) | Ubuntu and Debian: `sudo apt install ./null-linux-amd64.deb`. Elsewhere, the `.AppImage` (one file: make it executable and open it), or unpack the `.tar.gz` and run `./install.sh` (Null in `~/.local/bin` and your applications menu). |

From a terminal, `null .` opens the folder you're in, `null src/main.rs:42` a file at a line,
and `null --wait` makes Null git's editor (on the Mac, and with the `.zip`, **Install Shell
Command** in ⌘K adds `null` first).

To remove Null, see [Uninstalling](docs/guide.md#uninstalling).

Null is young: used every day on the Mac, new on Windows and Linux. If something's wrong,
please [open an issue](https://github.com/ShortPlanet3058/null-ide/issues).

## First steps

| Mac | Windows / Linux | |
|---|---|---|
| ⌘P | Ctrl+P | Go to a file |
| ⌘K | Ctrl+K | Quick settings, and every command |
| ⌘⇧F | Ctrl+Shift+F | Search the project |
| ⌘I | Ctrl+I | Ask AI to change the code here (when it's on) |
| ⌥⌘I | Ctrl+Alt+I | The AI bubble: ask, or hand it a task |
| ⌃⇧G | Ctrl+Shift+G | The changes to commit |
| ⌘, | Ctrl+, | All settings |

The [guide](docs/guide.md) has everything else.

## Building it yourself

Null is written in Rust with [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui).
With [Rust](https://rustup.rs) installed (and Xcode on the Mac), `cargo run` opens the folder
you're in. [CONTRIBUTING.md](CONTRIBUTING.md) has the rest: Linux's libraries, packages,
tests and how releases are made.

## License

Null is free to use as distributed by the author, but it is proprietary software (All Rights
Reserved). The source code is public for transparency, but redistribution, reselling, or
commercial reuse of this codebase is not permitted. See [LICENSE](LICENSE).

Copyright © 2026 ShortPlanet3058. Its fonts are under the SIL Open Font License (see
`assets/fonts`).
