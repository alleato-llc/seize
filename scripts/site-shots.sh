#!/bin/sh
# Regenerate what the landing page shows of seize: the window's screenshots
# (light and dark), the terminal editor as coloured text, and the PNG icon.
# Run it when the window or the terminal editor changes how it looks.
#
# Everything is drawn headless by tests/site.rs in seize-gui and seize-tui.
# `cwebp` (brew install webp) shrinks the screenshots.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
shots="$root/web/public/screenshots"
command -v cwebp >/dev/null || { echo "site-shots: needs cwebp" >&2; exit 1; }

cd "$root"
mkdir -p "$shots" web/src/generated
export SEIZE_SITE="$root/web"
cargo test --quiet -p seize-gui --test site
cargo test --quiet -p seize-tui --test site

for shot in "$shots"/*.png; do
    cwebp -quiet -lossless -resize 1920 0 "$shot" -o "${shot%.png}.webp"
    rm "$shot"
done
ls -l "$shots"
