#!/bin/bash
# Looks at Null as it is: runs the debug build on PROJECT with the steps in STEPS (see
# src/qa.rs), takes a picture of its window when the steps say `ready`, and quits it.
#
#   scripts/qa/shot.sh STEPS OUT.png [PROJECT] [WAIT_SECONDS]
#
# `shot NAME` steps take more pictures on the way, as NAME.png beside OUT.png.
# PROJECT can be a folder on a server (`ssh://me@box:2222/home/me/app`): opened there as
# it is (no copy), with your ssh (a connection already open, or your keys or agent).
# NULL_QA_SETTINGS='"keymap": "vim", "word_wrap": true' adds settings to its own.
# NULL_QA_THEMES=<folder> puts the theme files in it (`<name>.json`) in its themes folder.
# NULL_QA_EXTENSIONS=<folder> installs the extensions in it (a folder each).
# NULL_QA_UNTRUSTED=1 opens PROJECT as a folder not trusted yet (Safe mode).
# NULL_QA_FAKE_AI=1 gives it an AI: a stand-in on this Mac (fake_ai.py) with set answers.
# NULL_QA_FILE=app.rs:4:2 opens that file (at that place) instead of the project, as
# `null app.rs:4:2` does; NULL_QA_WAIT=1 starts it with --wait (as git's editor).
#
# It keeps to itself: a home of its own (settings, sessions, history, its shell's
# history), only the environment it needs (no API keys, logs or shell setup of yours;
# your tools and installed language servers on its PATH, only used), a clipboard of its
# own, your keychain never read or changed, nothing installed, Rust built into its home
# offline, and a copy of PROJECT (without target/ and node_modules/), or an empty one,
# so nothing it does changes your files. What it can't keep apart is the keyboard: the
# window comes to the front for the few seconds it runs (macOS doesn't redraw a covered
# window), and keys typed then go to it. (NULL_QA_FRONT=0 leaves it behind, showing its
# first frame.) A program run in its terminal is yours to choose: `run pbcopy` would
# reach the Mac's clipboard.
#
# NULL_TRACE=1 has it say how long starting and opening files take (in OUT.png.log).
#
# Needs `cargo build` first (target/debug/null).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
steps="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
out="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
wait_for="${4:-30}"
bin="$repo/target/debug/null"
[ -x "$bin" ] || { echo "no $bin: run cargo build first" >&2; exit 1; }

# The window finder, built once (kept next to the build, which git leaves out).
winid="$repo/target/qa-winid"
if [ ! -x "$winid" ] || [ "$here/winid.swift" -nt "$winid" ]; then
    swiftc -O -o "$winid" "$here/winid.swift"
fi

remote=""
case "${3:-}" in ssh://* | /ssh:*) remote="$3" ;; esac
if [ -n "${3:-}" ] && [ -z "$remote" ] && [ ! -d "$3" ]; then
    echo "no folder $3" >&2
    exit 1
fi
finish() {
    if [ -n "$pid" ]; then
        # All it started (its group: language servers and what they run) and its shell,
        # then it; gone before its home is.
        pkill -TERM -P "$pid" 2>/dev/null || true
        kill -TERM -- "-$pid" 2>/dev/null || kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
        sleep 0.5
    fi
    [ -z "$fake_pid" ] || kill "$fake_pid" 2>/dev/null || true
    rm -rf "$home" 2>/dev/null || { sleep 1; rm -rf "$home"; }
}

home="$(mktemp -d)"
pid=""
fake_pid=""
trap finish EXIT
mkdir -p "$home/.config/null" "$home/tmp" "$home/ack" "$home/project"
# A copy, named as the original (its name shows), so the steps change nothing of yours.
if [ -n "$remote" ]; then
    project="$remote"
elif [ -n "${3:-}" ]; then
    project="$home/project/$(basename "$(cd "$3" && pwd)")"
    rsync -a --exclude target/ --exclude node_modules/ "$(cd "$3" && pwd)/" "$project/"
else
    project="$home/project/project"
    mkdir -p "$project"
fi
# A stand-in AI, answering as Ollama does, on a free port of this Mac only.
settings="${NULL_QA_SETTINGS:-}"
if [ "${NULL_QA_FAKE_AI:-}" = 1 ]; then
    case "$settings" in
        *'"ai"'*) echo "NULL_QA_FAKE_AI sets the AI: leave \"ai\" out of NULL_QA_SETTINGS" >&2; exit 1 ;;
    esac
    port="$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')"
    python3 -I "$here/fake_ai.py" "$port" > /dev/null 2>&1 &
    fake_pid=$!
    ai='"ai": { "enabled": true, "provider": "ollama", "completions": true, "ollama": { "base_url": "http://127.0.0.1:'"$port"'/v1", "model": "fake", "completion_model": "fake" } }'
    settings="${settings:+$settings, }$ai"
fi
# (Welcomed already, unless the settings given say otherwise.)
case "$settings" in
    *'"welcomed"'*) printf '{ %s }\n' "$settings" ;;
    *) printf '{ "welcomed": true%s }\n' "${settings:+, $settings}" ;;
esac > "$home/.config/null/settings.json"
if [ -n "${NULL_QA_THEMES:-}" ]; then
    mkdir -p "$home/.config/null/themes"
    cp "$NULL_QA_THEMES"/*.json "$home/.config/null/themes/"
fi
log="$home/qa.log"
# Its project trusted (see src/trust.rs), unless NULL_QA_UNTRUSTED=1 (to see Safe mode).
mkdir -p "$home/data"
if [ -n "${NULL_QA_EXTENSIONS:-}" ]; then
    mkdir -p "$home/data/extensions"
    cp -R "$NULL_QA_EXTENSIONS"/. "$home/data/extensions/"
fi
if [ -z "$remote" ] && [ "${NULL_QA_UNTRUSTED:-}" != 1 ]; then
    python3 -I -c 'import json, sys; print(json.dumps([sys.argv[1]]))' "$(cd "$project" && pwd -P)" \
        > "$home/data/trusted-folders.json"
fi

# The window's number, or the log and why not.
window_of() {
    local id
    id="$("$winid" "$pid" || true)"
    if [ -z "$id" ]; then
        cat "$log" >&2
        echo "no window of null's to take a picture of" >&2
        exit 1
    fi
    echo "$id"
}

# Your tools and the language servers Null installed for you, to be found (not changed).
real_home="$HOME"
tools="$real_home/.cargo/bin:$real_home/.local/bin:$real_home/go/bin:/opt/homebrew/bin:/usr/local/bin"
servers="$real_home/Library/Application Support/Null/servers"
tools="$tools:$servers/node_modules/.bin:$servers/bin"
# (A server's folder: started from its home.)
if [ -n "$remote" ]; then cd "$home"; else cd "$project"; fi
# (Its own process group, so all it starts goes with it.)
set -m
env -i \
    PATH="$PATH:$tools" USER="${USER:-}" LOGNAME="${LOGNAME:-}" SHELL="${SHELL:-/bin/zsh}" \
    LANG="${LANG:-en_US.UTF-8}" TERM=xterm-256color TMPDIR="$home/tmp/" \
    HOME="$home" CFFIXED_USER_HOME="$home" \
    RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
    CARGO_TARGET_DIR="$home/target" CARGO_NET_OFFLINE=true \
    NULL_DATA_DIR="$home/data" NULL_QA="$steps" NULL_QA_FRONT="${NULL_QA_FRONT:-1}" NULL_QA_ACK="$home/ack" \
    ${NULL_TRACE:+NULL_TRACE="$NULL_TRACE"} \
    "$bin" ${NULL_QA_WAIT:+--wait} "$project${NULL_QA_FILE:+/$NULL_QA_FILE}" > "$log" 2>&1 &
pid=$!
set +m

# `shot <name>` steps: a picture each, beside OUT.png, as they come.
taken=0
take_shots() {
    local names
    names="$( (grep '^NULL_QA_SHOT ' "$log" || true) | sed 's/^NULL_QA_SHOT //' | tail -n +$((taken + 1)))"
    [ -z "$names" ] && return 0
    while IFS= read -r name; do
        local id file
        # A plain name, beside OUT.png (not a path, not hidden).
        file="$(printf '%s' "$name" | tr -c 'A-Za-z0-9._-' '_' | sed 's/^[._]*//')"
        file="${file:-shot}"
        id="$(window_of)"
        screencapture -x -o -l "$id" "$(dirname "$out")/$file.png"
        echo "$(dirname "$out")/$file.png"
        taken=$((taken + 1))
        # Taken: the steps go on.
        touch "$home/ack/$taken.done"
    done <<< "$names"
}
deadline=$((SECONDS + wait_for))
while [ "$SECONDS" -lt "$deadline" ]; do
    take_shots
    grep -q NULL_QA_READY "$log" && break
    kill -0 "$pid" 2>/dev/null || { cat "$log" >&2; echo "null quit before it was ready" >&2; exit 1; }
    sleep 0.1
done
take_shots
grep -q NULL_QA_READY "$log" || { cat "$log" >&2; echo "not ready after ${wait_for}s" >&2; exit 1; }
sleep 0.3
id="$(window_of)"
screencapture -x -o -l "$id" "$out"
cp "$log" "$out.log"
echo "$out"
