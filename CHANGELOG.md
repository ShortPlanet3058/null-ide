# Changelog

## Unreleased

- ⌘N asks for the new file's name right away, in its tab, next to the file you're in:
  the language follows as you type it (colours, snippets, language server), Return names
  it (written when you save, with no dialog; folders in the name are made then), Esc takes
  it back. A name already there is said at once. Double-click the tab of one not saved yet
  to name it again.
- Rename a file from its tab: double-click its name (or Rename… in its menu), type, Return.
  It's renamed on disk, and what names it follows, as a rename in the files does;
  "folder/name" moves it there. Esc leaves it as it was. (A tab still only previewed is
  kept by a double-click, as before.)
- Duplicate (a tab's menu, ⌘K "Duplicate File…"): a copy of the file, unsaved edits too, in
  a new tab beside it, its name asked for ("main copy.rs" to type over). In the files,
  Duplicate asks for the copy's name at once too.
- ⌘P makes files: type a name no file has (`src/parser/lexer.rs`) and "Create" is the last
  row: the file opens named, in its language, written when you save.
- ⌘P reads places pasted from a terminal as each tool prints them: `./a.rs:12`,
  `a.c:12:5: error: …`, `--> src/main.rs:42:9`, `File "a.py", line 88`, `A.cs(14,7)`,
  `at f (src/App.tsx:31:12)`, and whole paths inside the project.
- Saving automatically "when leaving the file" (Settings → Editor, off unless you turn it
  on) counts going into the terminal as leaving: what you run there sees the file as
  shown. New files named with ⌘N save that way too once typed in (an empty one isn't
  written), and never by asking.
- For extension makers: `"needs": "0.4"` in extension.json says the oldest Null an
  extension works with (an older one doesn't install it, and says so), and each request to
  an extension's code carries `"api": 1`, the version of what it's sent (docs/extensions.md).
- Inside: the code is laid out by topic (the window, the editor, Settings, the palette and
  extensions in folders of their own; the AI, Markdown, terminal, Git, language server and
  debugger files grouped), and extensions read again no longer take more memory.
- A quote that closes a string opened right after a letter (Python's f"…", r"…") is typed
  alone, no longer with a second one.

## 0.3.1

- Null in French, further: questions in dialogs and their buttons, error messages (the
  reason given inside them too), downloads, Git, GitHub, the debugger, PDFs, extensions
  and the status bar. Install the new pack from Settings → Extensions (Update).
- The catalog offers Update only for a newer version, and says an installed extension's
  name ("Installed Français."), in the interface's language.
- In French, indenting with tabs is "Tabulations", no longer the tabs at the top.
- An AI task's steps each get their tick as soon as they're done, with a line under them
  while it goes on.
- Tried on Linux for real: the .deb, the AppImage and the .tar.gz on Ubuntu's desktop.
- Inside: the window's and the editor's code split by topic, for safer changes to come.

## 0.3.0

- Extensions: themes, languages, language servers, snippets, shortcuts and commands
  made by others, in Settings → Extensions (⌘K, "Extensions…"). Install from the
  catalog, a GitHub link, a .zip's address or a folder; turn each off or remove it
  there. An extension's commands are WebAssembly, listed in ⌘K: each one is given the
  selection or the file and gives text back, with nothing else of the computer in reach
  (no files, no network, no programs), and is stopped if it runs too long. How to make
  one: docs/extensions.md.
- Null in French: install the Français language pack (Settings → Extensions) and the
  menus, ⌘K, Settings and panels are in French (Settings → Appearance → Interface
  language switches back). ⌘K still finds commands by their English names. Other
  languages can be made the same way.

- Finding what Null does:
  - Markdown, SVG and web pages say they have a preview, top right: Preview (Edit in
    it), To the Side; a web page opens in your browser and loads again on every save
    (served on this computer only).
  - ⌘K with nothing typed lists what the open file can do, then Everything Null Can
    Do…: every feature, grouped, with its keys, Return to do it (also in Help).
- The Markdown preview reads the HTML READMEs are written with, pictures keep their
  shape, table cells wrap, and the keys scroll it. A list item that wraps no longer
  runs into what follows the list, and a heading right under a list is a heading again,
  not part of its last item.
- PDF files open as their pages, zoomable.
- Terminals: their +, split and close always in sight; ⌘T, ⌘W, ⌘⇧[ ] in one.
- Tabs: a highlight that slides to the tab shown, closed ones shrinking away, a list of
  every open tab when they don't fit, ⌘⌥⇧← → to move one, the one used before shown
  when one closes, and ⌃Tab changing the file only when ⌃ is let go.
- The sidebar can be made wider or narrower by its edge.
- Everything by keys: the files (⌘⇧E, Esc back), the other side (⌘\), the Git panel,
  the tab's and the text's menus (Shift+F10), Settings and the welcome, the Tests and
  Debug panels, branches, commits and pull requests, and more in ⌘K. The Tests list
  goes by arrows (Return to a test, Space runs it), and the Markdown preview's links
  by Tab (Return follows one).
- AI: models that are gone or busy give way to another of the provider's that answers,
  and say so; the suggested models are ones that answer today.
- AI, redone around how it's used:
  - ⌘I: Change or Ask (⇧⇥ switches; a question asks on its own), what goes with the
    request and the model under the field (a click for the next one); an answer goes
    on in AI's bubble when there's more to say.
  - AI's bubble (⌥⌘I), in the bottom right corner, never a panel: folded, a pill
    saying what AI is at; open, a card as big as what it holds (bigger on demand), its
    scrolling its own: Markdown, code with Apply and Copy, @ for files, what an agent
    looked at on the way. A question changes nothing: when it wanted to, Do It as a
    Task.
  - Tasks: their steps, the commands they run shown as commands, what they ask before
    acting (the command, or the change line by line; ⌘↵ allows), then every change,
    line by line, in the files themselves: as it works in the files open (only to
    watch: the caret stays, nothing's decided yet), then to decide (old struck through over new, ⇥ keeps the
    change at the caret, Esc undoes it, then on to the next file), and in the bubble for
    files not open, each kept or undone there, as git stages them.
  - Commands in a sandbox: Claude Code's (macOS, Linux) and Codex's run without asking
    while they stay in the project; Antigravity works on its own and asks before
    anything it can't take back; with an API, each command is asked about first.
  - Antigravity (its agy command) and any agent speaking ACP (the Agent Client Protocol) as
    where answers come from: your own program, signed in there, its model and thinking
    chosen in Settings. Antigravity says Google's terms where it's chosen.

## 0.2.4

- Linux: an AppImage, `null-linux-x86_64.AppImage`: one file to make executable and open,
  for distributions without .deb. It updates itself like the others, a second launch
  opens in the Null running, and Install Shell Command points at it.
- `null --report` prints what to send when something's wrong (Null's version and how it's
  installed, the system; on Linux the session, the graphics cards, their drivers and
  Vulkan's), with the last crash: it works when Null can't open a window at all, and
  that message now says so. Copy Problem Report (⌘K) copies the same. Nothing of yours
  is in it (no files, settings or keys; your home folder is `~`).
- Never left waiting:
  - A server that answers but whose shell never starts (a login file waiting for
    something, a home folder on a disk that doesn't answer) is given up on after 30
    seconds, saying so, instead of being waited for forever. Time spent answering a
    password question doesn't count.
  - `null ssh://box/~/app` opens the window at once and reaches the server beside it (the
    home folder was asked first, before any window).
  - A project, or a folder you trust, on a disk that doesn't answer (a network disk that's
    gone, a WSL that doesn't start) no longer holds Null's start: it's looked at for three
    seconds at most, or beside the window.
- What's New and your settings' file have their language support in Null's own folder: in
  a window on a folder not trusted yet they showed "Safe mode".
- Windows: `null` in a Command Prompt or PowerShell waits for what it says (`null.com`,
  beside `null.exe`): `null --version` came after the next prompt, an option it didn't
  know said nothing, and `null --wait` returned at once.
- Spelling: a line in a language the system has no dictionary for (English on a French
  Windows with only French's) is no longer underlined word by word.

## 0.2.3

- Linux: Null opens on a computer whose graphics card won't draw through Vulkan (an NVIDIA
  driver installed without its Vulkan part, or too old) instead of stopping with "Unable
  to init GPU context": it draws with Mesa's software Vulkan, slower, and says why and how
  to put it right; with no software Vulkan either, it says so, in a dialog when started
  from the desktop.
- More that kept Null from opening, fixed:
  - Linux packages run on Ubuntu 20.04, Debian 11, RHEL 9 and newer (glibc 2.30; they needed
    2.35, Ubuntu 22.04's, and stopped at "GLIBC_2.35 not found").
  - A first window that can't be made (the graphics card's surface, its renderer) is said
    in a dialog, or on Linux drawn without the card, not a Null that quits unseen.
  - Linux: a `WAYLAND_DISPLAY` left from another session, its socket gone, no longer
    stops Null where X is there; a Wayland compositor Null can't use is tried through X.
  - A file whose name isn't UTF-8 (opened from the desktop's files) no longer stops Null
    before it starts.
  - Watching a huge folder for changes (a home folder, a link to `/`) no longer holds the
    window back before its first frame: it's set up beside it.
  - The message saying Null can't draw doesn't keep a Null running behind it (later
    launches handed it their folders, and nothing opened).
- Unsaved work brought back after a crash (or kept on quitting) into a very big file, or
  any file in a folder on a server, is no longer lost as the file finishes loading.
- The Mac and Windows first-run steps are said right: macOS 15's Open Anyway in Privacy &
  Security, Windows' More info → Run anyway.
- Settings → Folders you trust lists the folders whose code runs (their language servers,
  Python environments, project settings), each with Stop Trusting; every window opened on
  one goes back to Safe mode at once. A trusted folder since deleted is let go.
- What's New, the Scratch folder's files and your settings' folder never open in Safe mode.
- Git's Changes tab with thousands of changed files: they show in seconds (the last
  commit's side of each read by one git, not one each), and only the rows in sight are
  drawn; "Show more" is gone.
- SSH: a terminal on a server whose login shell is fish opens (it was given a line only sh
  and its like read).
- Windows: `null --version` and `null --help` print in a Command Prompt.
- Updates are read only over HTTPS (or, to try one out, from this computer).

## 0.2.2

Null opens a folder it hasn't seen in Safe mode, is black all the way round, writes and
explains terminal commands with AI, has a High Contrast theme, and fixes what a security
audit and the rest of the outside audit found.

- Folders you trust: a folder Null hasn't seen before opens in Safe mode, its language
  servers off (they run a project's own code: its `.venv`'s programs, its TypeScript,
  Rust build scripts), its `.venv` not activated in the terminal, its settings file only
  setting how text is edited. Trust Folder in the status bar turns it all on, once. The
  folders you'd opened before are trusted.
- Null's own theme is black all the way round: the tab bar, sidebar, title and status bars
  are as black as the code, set apart by thin lines, so an OLED screen keeps those pixels off.
- The terminal, with AI on: `# what you want` then Tab writes the command for it on the line
  (not run); after a command that went wrong, "Explain what went wrong" in the corner says
  why, with the command that puts it right to put on the line.
- A new High Contrast theme: black, white text, comments you can read and edges that stand
  out (⌘K, Settings, or the Theme menu).
- A click on who last changed the line (at its end, with Show Who Changed the Line on)
  opens that commit.
- Settings → AI with Ollama lists the models it has installed, first, to pick with a click.
- Files that hold secrets (`.env`, private keys, `.npmrc`…) are never sent to AI: ⌘I says so
  there, suggestions stay quiet, and Review and commit drafts leave them out.
- Debugging: a variable or watch whose value changed since the last stop shows in amber.
- Expand and Shrink Selection (⌥↑ ⌥↓) work on every cursor, each by its own syntax.
- Fixes from a security audit:
  - A project's `.null/settings.json` can't choose your AI (where your code and API key
    go), your shortcuts or updates.
  - git run by Null never runs the command a repository's own config names for `status`
    (`core.fsmonitor`): opening a folder someone sent ran it. In Safe mode, its filters
    don't run either.
  - AI tasks don't read files that hold secrets, and don't write into `.git`, `.null`,
    `.claude`, `.cargo`, `.venv` or `node_modules`.
  - The terminal: a file whose name holds control characters, dropped in, can't press
    keys (its name is written as codes); pasted text keeps only tabs and line breaks; a
    program setting the clipboard (OSC 52) is said.
  - SVGs read the images they name only from their own folder, and a packed one only to a
    size; Markdown and pasted HTML nested thousands deep, or a huge paragraph, no longer
    crash or freeze Null; Export as HTML keeps out `javascript:` links however written.
  - SSH: a password typed for one server is never given to another asking the same words.
  - Linux: a `.deb` update is checked again as it's installed, as root; Null takes its
    lock before handing files to an older one's address.
  - Stopping an AI task stops what its CLI started too (Codex's node on Windows).
  - Terminal AI: the command isn't written if the line changed meanwhile (a paste); it's
    told which PowerShell it writes for; a reasoning model's thinking is left out.
  - TLS libraries updated (rustls, webpki) for their advisories.
  - Also: a click on who changed the line finds the commit in the file's own repository;
    changed values in the debugger are compared stop to stop, not when another call is
    looked at; a notebook keeps its unedited cells exactly as written.
- More from the outside audit:
  - The commit message's body field takes several lines and keeps them (Undo Last Commit
    gave back a body flattened onto one line).
  - ⌘K: typing a group's name (`git`) lists its commands before others whose name only has
    its letters strewn across it ("Go to Last Edit").
  - SSH: a mistyped password is asked again, not tried three times over (a server can lock
    you out for that); a new file on a server is made only if none has that name by then.
  - An AI task's review takes in a file that grew past 1 MB or became ignored while it ran.
  - The debugger ends a program it started before letting go of the adapter, and pressing
    Stop while it read where the program stopped no longer leaves it "stopped" with nothing.
  - Language servers, debuggers and AI tasks stopped are waited for (no leftover
    processes); closing a window saves its session as it is and stops its servers.
  - Notebooks: a Markdown cell ending in a line break shows no extra empty line.
  - Unsaved work kept for after a crash: an older background write can't replace a newer
    one, and the last run's backups are removed only once kept in this run's.
  - Switching branch with changes that can't be put back on the other says they're set
    aside (Bring Back Changes); Revert on a server keeps the file's history.
  - Linux's install.sh writes the menu entry right for a home folder with a space or `&`.
- Windows: Ctrl+- makes text smaller again on keyboards with their own - key (a French
  AZERTY's), where it went to tab 6.

## 0.2.1

Null tells you what's new after it updates itself, picks what ⌘I changes from the code's
structure, takes several lines in its AI fields, helps with merge conflicts, checks
spelling on Windows and Linux too, and fixes what an outside audit found.

- What's new: after an update, a notice says which version is installed, and a click on it
  shows the changes since the version before (What's New in ⌘K, any time).
- ⌘I without a selection changes the function, class, CSS rule or HTML element the cursor is
  in, in every language with one (it was only Rust's; elsewhere the lines up to a blank one,
  so a whole HTML page), and never more than 40 lines: in a bigger one, the part the cursor
  is in.
- AI fields take several lines: ⇧↵ starts one in ⌘I, a follow-up question and an AI task
  (⌥⌘I), and pasted text keeps its lines; the field grows up to 8 rows, then scrolls.
- Merge conflicts: ✦ Resolve with AI (⌘. in a conflict, with AI on) writes one version
  keeping what each side changed, shown as a change to keep (⇥) or undo (Esc).
- The same change elsewhere: a word typed over (a name renamed by hand) marks the other
  places in the file the old word stands; ⇥ from the word changes them one by one, Esc
  lets them be.
- Spelling on Windows and Linux: Windows' own speller, and on Linux the Hunspell
  dictionaries installed, in your language and English, each line in the one it reads best
  in (it was the Mac's only).
- Moving files to the Trash asks in the window, with "Don't ask again" (space ticks it);
  Settings → Window → Ask before moving to the Trash brings the question back.
- Fixes from an outside audit:
  - Markdown no longer crashes on a list line starting with a wide space (Japanese text),
    or on ⇥ in a table row holding a lone backtick.
  - The cursor can't end up past the end of the file (after a review's last change was
    undone, or a late completion), which crashed Run Test at Cursor.
  - ⌘I's adjust asks about the lines first changed again, not as many as the change made
    (it reached the code below a change that had grown).
  - A rename or quick fix from a language server isn't applied if the file was typed into
    while it was worked out (its places had moved): Null says to try again.
  - An AI task's change undone in review is undone on disk too; a file it added, undone
    entirely, goes to the Trash.
  - Delete Line on the last line of a Windows (CRLF) file takes its whole line break.
  - Over SSH, a save that fails (full disk) never leaves the file half written, and a
    read-only file isn't written over. In a WSL folder, renaming a file to another one's
    name in other case no longer replaces it.
  - Unsaved changes brought back after a crash remember that the file changed on disk
    meanwhile, so saving still asks first.
  - The crash log, trimmed past 1 MB, could crash Null again while writing it.
  - New File and New Folder in Project from ⌘K open the name field in the files (they did
    nothing); a named pipe, socket or device isn't opened (a pipe hung the window).
  - Opening another project in the window (Open Recent) takes its settings at once, closes
    the last one's terminals (asking first if a command runs there), and stops what ran
    for it (the debugger, an AI task).
  - Command line: every file opens (`null a.rs b.rs`), options anywhere (`null a.rs
    --wait`), `--` before a file named with a `-`, and an unknown option is said instead
    of opened as a file. A file asked from your home folder or `/` opens its repository,
    not the whole folder. On Linux, a display that's gone (a stale DISPLAY) is said in the
    terminal instead of crashing.
  - Folders on servers: ⌘P opens the file picked (it looked for it on this computer and
    took it off the list instead), accented file names (`café.rs`) open from ⌘P and search, a folder
    named with `&` lists its files, a new file opens once made, pasting copied files works,
    ⌘⇧B finds the project's tasks, and the GitHub tab (which runs here) isn't offered.
    Merge conflicts on servers and in WSL can be finished from Null.
  - Vim: `.` after a line started with `}` types it again (it typed from the wrong place),
    and `dd` on a new empty last line takes that line, not the one above.
  - Null's data folder (backups of unsaved work, sessions, history) is its owner's only;
    the SSH connection folder in /tmp is used only if it's yours; a lock file no longer
    piles up each time Null runs; settings that can't be read no longer bring the welcome
    back at every start.

## 0.2.0

Null updates itself, opens folders inside WSL and on servers over SSH, installs language
servers on a computer with nothing else installed, and asks AI for less.

- Folders on servers: File History keeps a server file's earlier versions (from what Null
  last read or saved of it, no extra trip to the server), and pictures open from there.
  F5 follows a server project's .vscode/launch.json (it wasn't read there), with lldb-dap
  on the server.
- Relative line numbers (Settings → Editor): lines counted from the cursor's, as a count
  before a move goes (Vim's 5j); a fold counts as one line.
- Update: a newer version out shows as "Null 0.2.0 is out · Update" in the status bar; a
  click downloads it, checks it's the release (signed details, and the package's SHA-256),
  then Restart to Update puts it in place and starts Null again (or it's installed when Null
  quits). Windows' installer, the Mac app, Linux's binary or .deb; elsewhere null-ide.com.
- Windows: AltGr and dead keys type in the terminal (an AZERTY's ~ # \\ { [ ê), and no
  shortcut takes a key AltGr types with (Ctrl+Alt+0 and Ctrl+Alt+= kept @ and } from
  being typed on an AZERTY; Reset Zoom and Zoom In stay in the View menu there).
- Opening a server's folder from Open Recent connects first instead of freezing, and Open
  Recent lists each folder once.
- The sidebar is quieter: Files, Tests and Git. Search is a field above the files (⌘⇧F),
  its results in their place; the outline opens under the open file, from the arrow at the
  end of its row or Show Outline.
- SSH: passwords, passphrases and trusting a new server asked in the window (Windows too);
  git through the open connection; a server's folder reopened at launch once reachable;
  Python environments, the Tests panel and the debugger on servers.
- Tests: results read where the terminal can't see its programs (servers, WSL, Windows);
  unittest run on a `tests/` folder that isn't a package finds its tests.
- Files show their language's logo where they had a dot (the files, ⌘P) and in their tabs,
  in the dot's one colour.
- Open to the Side: ⌥-click a file, or its menu, opens it in the other half of the window.
- Typing in the files also finds a file inside a closed folder, and opens the folders to it.
- Smooth caret and scrolling can be turned off (View menu, ⌘K, Settings → Cursor).
- Language servers install without npm's update check.
- Folders on servers over SSH: Open SSH Folder… (a server, then a folder from its home), or
  `null ssh://me@box/path`. With your own ssh, keys and config, nothing installed there:
  files through one connection, the terminal, git and language servers run on the server,
  saves are whole, Move to Trash uses the server's Trash, changes there show within seconds,
  search narrows files on the server first.
- CI runs once a pull request is ready, not on drafts or after merges; packages are built
  when a new version reaches main, or on demand, per platform.
- Folders inside WSL (Windows): Open WSL Folder…, or `null .` in a WSL shell. Files are read
  through Windows' WSL share; the terminal, git and language servers run inside Linux, in the
  folder's Linux path, and servers install there (Node.js along when the distribution has
  none). Changes made there are looked for every couple of seconds. On WSL 1, servers built
  on Node.js say they need WSL 2 (Node.js doesn't start there).
- Windows: while a question is open ("Save changes?"), the window behind it takes no keys or
  clicks; `null --version` and `null --help` print in the console they're typed in.
- "Tell me when a new version is out" (off until turned on, on the welcome's last step or in
  Settings): once a day Null asks GitHub for its latest release, and says so in the status
  bar when there's a newer one. "Check for Updates" in ⌘K asks now.
- Notes on code: ⌥⌘N (Ctrl+Alt+N) writes a note under the cursor's line; it moves with its
  line and is kept privately in Null's folder, never in the project. Notes… lists them.
- An answer from ⌘I can be asked about further (each follow-up goes with the questions
  before it) and kept as a note on the code.
- Review in the Git panel: AI reads the changes about to be committed and leaves a note on
  each line it has doubts about, never a change. Explain Test Failure (⌘K) explains the last
  failed test from what its run said.
- AI reads less and pays less: ⌘I sends a long file's lines around the code with an outline
  of the rest instead of the whole file, the definitions the code uses from elsewhere in the
  project, and the project's AGENTS.md or CLAUDE.md; the field says what goes and about how
  many tokens. What stays the same is sent first and cached (Anthropic's cache is asked
  for; AI tasks cache their conversation as it grows).
- Tokens are counted: Settings → AI → AI usage, "AI Usage" in ⌘K, and an optional monthly
  limit.
- Language servers install on a computer with nothing else installed: the ones that need
  Node.js bring their own (downloaded into Null's folder, used only for them), and
  rust-analyzer, clangd (on Windows and Linux), Markdown's and Lua's are downloaded as
  programs. Every download is checked against the checksum Null was built with.
- New languages: Markdown, Lua, PHP, Svelte, Dockerfile, C# and Dart.
- Java, C#, Ruby, PHP and Lua are coloured by their real grammars (they had only basic
  colours); SCSS and LESS take CSS's.
- Language servers start with Null's own search path (Homebrew's Node, nvm's…), even when
  Null is opened from the Dock; uppercase extensions (`MAIN.CPP`) find their server.
- Suggestions while typing work with Claude Code and Codex: they come from a fast model of
  their own (Settings → AI → Suggestions come from), since the command line tools take
  seconds to answer. Null asks once where they should come from.
- Null is now proprietary software (All Rights Reserved): free to use as distributed by
  the author, its code public for transparency, but not to be redistributed, resold or
  reused (see LICENSE). 0.1.1 and earlier keep the license they were published under.
- A release lists each package once, under a name that stays the same from version to
  version.

## 0.1.1

What testing on fresh Windows, Ubuntu and Mac machines found, installers and uninstalling
everywhere, several folders in one window, and a new license.

**Windows, from its first tests**

- The window's minimise, maximise and close buttons work, and so do dragging, double-clicking
  and snap layouts.
- Ctrl+O opens a folder; File › Close Folder (also in Ctrl+K) leaves the window empty.
- Started from a shortcut, Null opens the last project; a file opened from the terminal goes
  to the window that holds it.
- Git, Node, Python and other tools are found in their usual Windows folders, and a missing
  Git is said as such, not as "not a repository".
- The welcome asks where AI answers come from on a step of its own, once AI is wanted.
- Shortcuts work on every keyboard: on digits and symbols they follow the key's place on
  the keyboard (on a French AZERTY: Ctrl+ù terminal, Ctrl+: comment, Ctrl+& first tab), and
  Ctrl+J shows and hides the terminal (Join Lines moves to Ctrl+Shift+J). On Linux an
  AZERTY's digit row works without Shift.

**Everywhere**

- **Several folders in one window**: Add Folder to Window…, folders dropped on the files, or
  `null api web`. Each folder is a heading in the files; ⌘P, search, symbols and git's marks
  cover them all; each gets its own language servers; git follows the file you're in, with a
  picker of the folders' repositories in the Git panel. The window remembers its folders.
- Null is now under the GNU General Public License 3.0 (0.1.0 stays MIT or Apache 2.0).
- Quick settings: − + and ← → are buttons; the ≡ button lists every command.
- Committing a file ends the changes shown in it.

**From testing on fresh Windows and Ubuntu machines**

- Windows: Null starts on a fresh Windows (it needed Microsoft's Visual C++ runtime,
  VCRUNTIME140.dll, which only comes with other software).
- Linux: with no file dialog on the system (no desktop portal, as on a bare window manager),
  Open, Open Folder and Add Folder let you type the path, listing what's in each folder.
- `null --version` and `null --help` answer in the terminal; on Linux without a display,
  Null says so instead of waiting.
- Typing `cart` in Ctrl+P finds cart.rs before Cargo.toml: letters typed together come
  first.
- Ctrl+P puts a source file before what's built from it: test_cart.py before
  __pycache__/test_cart.cpython-312.pyc.
- Running the test at the cursor (and a file's, or all of them) uses unittest, which comes
  with Python, when the project shows no sign of pytest; each test's result is read from it.
- Windows and Linux: Ctrl+Shift shortcuts (Ctrl+Shift+G the changes, Ctrl+Shift+P commands)
  work from the terminal too; plain Ctrl keys stay the shell's.
- Ctrl+K: a theme typed by its name ("paper") is offered as itself, not the row that steps
  through themes.
- Go to Line leaves the keys in the code, even when a list (the Git panel's branches) had
  them before.
- With no folder open, the status bar doesn't show Null's own scratch folder.
- Linux: keys the desktop doesn't take for itself. The test at the cursor is
  Ctrl+Shift+F10 (Ctrl+Alt+T opened a terminal), a cursor above or below Ctrl+Shift+↑/↓
  (Ctrl+Alt+↑/↓ switched workspaces).
- Windows and Linux: Ctrl+P and Ctrl+N in the search results and the suggestion list are
  Go to File and a new file again (they moved through the list, as on the Mac).
- The welcome keeps the keys while it shows: typing could reach a file reopened behind it.
- Linux: a project's window reopened at start is drawn at once (over remote desktop on
  GNOME it stayed blank until a key was pressed).
- Ctrl+K offers to install the file's missing language server ("Install Python Language
  Server"), as the status bar does.
- The Windows installer doesn't ask about an existing folder when installing again.
- After Close Folder the title and the files say no folder is open.
- AI is off until you turn it on: the welcome's AI step starts on Off (if you already use
  AI, it stays on).
- Linux: an API key is saved even where the system has no keyring yet (as after an xrdp
  login): Null asks for one to be made. The key can also come from its environment
  variable, as `NVIDIA_API_KEY`.
- A hosted AI service that hasn't started answering after a minute is said as such (with a
  hint to try another model), instead of "Writing…" forever: NVIDIA's free models can keep a
  request waiting for minutes.
- NVIDIA: the suggested models are ones its free tier answers today: Nemotron 3 Super, Nemotron
  3.5 Lightning (also for suggestions while typing) and GLM 5.3. DeepSeek V4.1 Flash never
  answered and the code models were gone; a saved one gives way to the default.

**Installers**

- Windows: an installer, for you alone (no administrator): the Start menu, `null` on the
  PATH, "Open with Null" on folders and files, an uninstaller. The .zip stays.
- Ubuntu and Debian: a .deb, `null` in /usr/bin for every terminal at once.
- Linux's install.sh adds ~/.local/bin to your shell's PATH when it isn't there (zsh never
  had it).
- Uninstalling, everywhere: the Windows uninstaller and Linux's new uninstall.sh (kept in
  ~/.local/share/null) ask whether your settings, saved API keys, history and language
  servers go too; on the Mac, ⌘K › Uninstall Null… quits, moves Null to the Trash and removes
  the `null` command. The guide has a section on it.

## 0.1.0

The first release of Null: a calm, fast code editor where the screen belongs to your code,
with AI hidden until you call it (and nowhere at all when it's off).

**What's in it**

- An editor made for long days: six themes (OLED black with an amber cursor by default),
  bars that fade while you type, multiple cursors, folding, sticky scroll, Vim mode, and the
  keys of VS Code, JetBrains, Sublime Text or Zed if your hands know them.
- Language servers found or installed for you (Rust, Python, TypeScript, Go, C/C++ and
  more): completion, go to definition, references, rename, quick fixes, inlay hints.
- Syntax highlighting for fourteen languages, and basic colouring for a dozen more.
- ⌘P / Ctrl+P to any file, ⌘K / Ctrl+K for quick settings and every command, project-wide
  search and replace, an outline, a terminal, tasks, tests found and run from the code, and
  a debugger (lldb-dap).
- Git in one panel: changes to commit (whole files or parts), history with its graph,
  branches, merges and rebases with conflicts resolved in place, and GitHub's pull requests
  and issues.
- Markdown written well: a live preview, tables, footnotes, formulas and Mermaid diagrams,
  smart quotes, spelling (on the Mac).
- Big files open at once; a 42,000-file project lists in a quarter of a second.
- AI, optional and off by default: ⌘I / Ctrl+I to change code shown as a diff to keep or
  undo, questions about a file, commit messages, and bigger tasks for Claude Code or Codex,
  reviewed change by change. With your Claude or ChatGPT plan, an API key (several free
  tiers), or Ollama on your own computer.

**Downloads**

- **macOS** (Intel and Apple silicon, macOS 11 or later): `Null-0.1.0.dmg`. Drag Null to
  Applications. This build isn't notarised by Apple yet: the first time, right-click Null
  and choose Open.
- **Windows** (10 and 11, x86-64): `null-0.1.0-windows-x86_64.zip`. Unzip it anywhere and
  run `null.exe`; in Null, "Install Shell Command" adds `null` for your terminals.
- **Linux** (x86-64, X11 or Wayland): `null-0.1.0-linux-x86_64.tar.gz`. Unpack it and run
  `./install.sh`, which puts Null in `~/.local/bin` and in your applications menu.

**Known limits**

- Windows and Linux are new: Null is built and tested on both by CI, but has been used
  every day only on the Mac so far. Please report what you find.
- Spell checking and the colour picker use the Mac's own; on Windows and Linux they aren't
  there yet.
- Debugging needs lldb-dap (with Xcode on the Mac, LLVM on Windows, LLDB on Linux).
