#!/usr/bin/env python3
"""Makes site/extensions-guide.html from docs/extension-guide.md (the guide is written
once, in the repository; the site shows the same words). Run it after changing the guide:
    python3 scripts/guide-page.py
"""
import html, re, pathlib

root = pathlib.Path(__file__).resolve().parent.parent
md = (root / "docs/extension-guide.md").read_text()
BLOB = "https://github.com/ShortPlanet3058/null-ide/blob/dev/docs/"
TREE = "https://github.com/ShortPlanet3058/null-ide/tree/dev/"

def link(target):
    if target.startswith("http"):
        return target
    if target == "extensions.md":
        return BLOB + "extensions.md"
    if target.startswith("../"):
        return TREE + target[3:]
    return TREE + "docs/" + target

def inline(text):
    text = html.escape(text, quote=False)
    text = re.sub(r"`([^`]+)`", r"<code>\1</code>", text)
    text = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", text)
    return re.sub(r"\[([^\]]+)\]\(([^)]+)\)", lambda m: f'<a href="{link(m.group(2))}">{m.group(1)}</a>', text)

out, para, items, lines = [], [], [], md.split("\n")
def flush():
    global para, items
    if para:
        out.append(f"<p>{inline(' '.join(para))}</p>")
        para = []
    if items:
        out.append("<ol>" + "".join(f"<li>{inline(i)}</li>" for i in items) + "</ol>")
        items = []
i = 0
title = None
while i < len(lines):
    line = lines[i]
    if line.startswith("```"):
        flush()
        code = []
        i += 1
        while not lines[i].startswith("```"):
            code.append(lines[i])
            i += 1
        out.append(f'<pre class="code"><code>{html.escape(chr(10).join(code), quote=False)}</code></pre>')
    elif line.startswith("# "):
        title = line[2:]
    elif line.startswith("## "):
        flush()
        out.append(f"<h2>{inline(line[3:])}</h2>")
    elif re.match(r"\d+\. ", line):
        if para:
            flush()
        items.append(line.split(". ", 1)[1])
    elif line.strip() == "":
        flush()
    elif items:
        items[-1] += " " + line.strip()
    else:
        para.append(line.strip())
    i += 1
flush()

page = f"""<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{title} · Null</title>
  <meta name="description" content="Make an extension for Null in fifteen minutes: a theme, then a command.">
  <link rel="icon" href="icon.svg" type="image/svg+xml">
  <link rel="stylesheet" href="style.css">
</head>
<body>
  <!-- Made from docs/extension-guide.md by scripts/guide-page.py: change the guide there. -->
  <header class="nav solid">
    <a class="mark" href="./">Null<span class="caret"></span></a>
    <nav><a class="hide-s" href="./#features">Features</a><a href="extensions.html">Extensions</a><a class="hide-s" href="https://github.com/ShortPlanet3058/null-ide">GitHub</a><a class="nav-cta" href="./#download">Download</a></nav>
  </header>
  <main class="page guide">
    <p class="back"><a href="extensions.html">← Extensions</a></p>
    <h1>{title}</h1>
    {chr(10).join('    ' + x for x in out).strip()}
  </main>
  <footer class="foot">
    <div class="foot-row">
      <a class="mark" href="./">Null<span class="caret"></span></a>
      <span class="foot-links"><a href="./">Home</a><a href="https://github.com/ShortPlanet3058/null-ide">GitHub</a><a href="extensions.html">Extensions</a><a href="privacy.html">Privacy</a><a href="code-signing.html">Code signing</a></span>
    </div>
    <p class="foot-legal">Null is free to use; its code is public, all rights reserved (<a href="https://github.com/ShortPlanet3058/null-ide/blob/main/LICENSE">license</a>).</p>
  </footer>
</body>
</html>
"""
(root / "site/extensions-guide.html").write_text(page)
print("site/extensions-guide.html")
