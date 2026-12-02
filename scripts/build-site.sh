#!/bin/bash
# Puts Null's website together in OUT (target/site if not given): site/ (its videos come
# from scripts/trailer/render.sh web), the README's pictures, the app's icon and its own
# fonts (served from the site: no font service is contacted). The GitHub workflow
# publishes what this makes; look at it locally with
#   python3 -m http.server --directory target/site
set -euo pipefail
repo="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$repo/target/site}"
case "$out" in site|_site|*/site|*/_site) ;; *) echo "build-site: OUT should end in /site or /_site" >&2; exit 1 ;; esac
rm -rf "$out"
mkdir -p "$out/images" "$out/fonts"
# The extension guide's page, made from docs/extension-guide.md (written once, there).
python3 "$repo/scripts/guide-page.py" > /dev/null
cp -R "$repo/site/." "$out/"
cp "$repo"/docs/images/*.png "$out/images/"
cp "$repo/packaging/null.svg" "$out/icon.svg"
for f in instrument-sans/InstrumentSans-Regular.ttf instrument-sans/InstrumentSans-Medium.ttf \
    instrument-sans/InstrumentSans-SemiBold.ttf geist-mono/GeistMono-Regular.ttf geist-mono/GeistMono-Medium.ttf; do
    cp "$repo/assets/fonts/$f" "$out/fonts/"
done
# Each build's files under addresses of their own (style.css?v=…): a browser or Cloudflare
# that kept the last site's style.css, site.js or videos can't mix them into this one.
version="$(cd "$out" && find . -type f ! -name '*.html' -print0 | sort -z | xargs -0 shasum | shasum | cut -c1-10)"
for page in "$out"/*.html; do
    sed -i.bak -E "s#\"(style\.css|site\.js|media/[A-Za-z0-9_.-]+\.(mp4|jpg))\"#\"\1?v=$version\"#g" "$page"
    rm "$page.bak"
done
# The sitemap search engines read (Google Search Console): every page, the front page as
# the site's own address. Made here, so a new page is in it without anyone remembering.
site_url="https://null-ide.com"
{
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">'
    echo "  <url><loc>$site_url/</loc></url>"
    for page in "$out"/*.html; do
        name="$(basename "$page")"
        [ "$name" = index.html ] || echo "  <url><loc>$site_url/$name</loc></url>"
    done
    echo '</urlset>'
} > "$out/sitemap.xml"
echo "$out"
