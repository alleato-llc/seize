# CLAUDE.md

seize: a no-frills hex editor. A Cargo workspace of one core and three
frontends. `README.md` is the user-facing description; this is how the code
is arranged and what must stay true.

## Map

- `crates/seize-core`: every rule, no window, no terminal.
  `buffer` (`Buffer`: a piece table over the mapped file; `chunks`,
  `edited`, `insert`, `delete`, `overwrite`), `document` (`Document`: a
  buffer, its path, undo/redo as whole piece-list versions, `Kind` for
  joining typed keys into one step, `write_atomically`), `editor`
  (`Editor`: cursor, selection, `Pane` hex or text, `Mode` overwrite or
  insert, typing, clipboard, go to, find, the inspector at the cursor),
  `search` (`Needle` from hex with `??`, text or UTF-16; found in windows,
  forwards, backwards and round the end), `inspect` (readings at the
  cursor, `Endian`), `expr` (offsets as arithmetic: `0x200 + 4*3`,
  `end - 16`, `+4k` from the cursor), `copy` (`Style`: hex, C, Rust,
  Python, base64, text), `dump` (rows as text, `Class` for colour,
  `offset_digits`), `magic` (kind from signature), `diff` (positional runs),
  `viewport` (`Viewport`: the rows on screen kept round the cursor; the
  window and the terminal both use it), `structure` (a file's fields from
  a Kaitai Struct `.ksy`, interpreted, not compiled: `ksy` loads and
  checks it into a `Spec`, `kexpr` is Kaitai's expression language,
  `parse` walks a `Spec` over a `Buffer` into a `Tree` within `Limits`,
  `tree` answers the field at an offset and the fields on screen;
  `detect` picks a format by signature, then extension; `Formats` holds
  the built-in `.ksy` files of `crates/seize-core/formats` (unchanged
  gallery copies; see its README) and the user's folder, and resolves
  imports by id). `process` (zlib, xor, rol, ror) decodes within
  `Limits::decode` into a second stream; fields read from it carry
  `Node::decoded` and stand for the bytes they came from
  (`Tree::place`). What Kaitai has
  and seize does not handle yet is a `problem` on the field it affects,
  never a refusal of the whole file. `tests/kaitai` is Kaitai's own test
  suite, run by `tests/kaitai.rs`; `EXPECTED` there lists what does not
  pass yet, and must stay true.
- `crates/seize-tui`: the terminal editor, started as `seize tui [FILE]`.
  `App` is plain state (`handle_key`, `handle_paste` in; `ui::render`
  draws it); `run` is the terminal loop, which also sends copies to the
  terminal's clipboard (`osc52`). Shortcuts are Ctrl and a letter; words
  (find, go to, file names) go through the bottom-line `Prompt`. Avoid
  Ctrl+H, I, M and J: terminals send them as Backspace, Tab and Enter.
- `crates/seize-cli`: the `seize` binary. `args` (clap grammar) ->
  `main` (one arm a command). `dump`, `find`, `diff`, `patch`, `inspect`,
  `as`, `info`, `parse` (fields by a `.ksy`), `formats`; `--json` where a
  script would read it. Results on stdout, everything else on stderr; exit 1 means "not found" / "they differ", 2 an
  error.
- `crates/seize-gui`: the `seize-gui [FILE]` window, on rime. `App::step`
  is a pure transition returning `Effect`s; dialogs come through the
  `Dialogs` trait; `view` draws only; `main.rs` runs effects; `keys` turns
  iced's key presses into `Press`es (kept out of `main.rs` so it is
  tested). `grid` is the hex grid, a custom widget that draws the rows it
  is handed and turns the pointer into `GridEvent`s (it reports how
  many rows fit with `Fits`), and shades the field bands it is handed; a
  candidate for rime once a second app wants it. The Fields panel and the
  terminal's ^T column both drive `structure::Outline`, refreshed on
  `Document::changes` (at once for a small tree, once typing pauses for a
  big one: `Outline::refresh_when_idle`, `due`, and the frontends' tick)
  and following the cursor only when it moves; the
  rule for widening a field selection is `Outline::to_select`. `icon` draws `assets/icon.svg`. Built on rime: read
  `../rime/ICED.md` before writing iced code.

- `web`: the landing page, an Astro site like dorado's and katydid's, with
  its own `web/CLAUDE.md`. Its copy stays in step with `README.md`.
  `scripts/site-shots.sh` redraws its pictures from `tests/site.rs` in
  seize-gui and seize-tui: run it when either changes how it looks.
  `.github/workflows/deploy-site.yml` deploys it to `seize.alleato.dev`
  with salpa (`salpa.yaml`).

Sibling path dependency: `../rime/rime`.

## Invariants

- **The open file is never written.** It is mapped; edits live in the
  piece table. Saving writes a temporary beside the target and renames it
  over (`write_atomically`), keeping permissions, so a failed save leaves
  the old file. The old mapping stays valid after the rename, which is why
  undo survives a save. (A file truncated by another program while open is
  the one way to crash: say so, do not paper over it.)
- **Costs follow the edits and the screen, never the file.** Nothing reads
  the whole buffer except saving, searching and diffing, which go through
  it in windows (`chunks`, 1 MiB windows). The GUI reads only the rows on
  screen (`App::rows`), and highlights matches only within them. A test
  opens 10 MiB and checks that 41 rows are read for 40 that fit. A
  structure parse is bounded by `structure::Limits` (fields made, nesting,
  how far a terminator is looked for, bytes `process` decodes) whatever
  the format says, and keeps
  raw bytes as a range and a few bytes to show.
- **Frontends decide nothing.** What a key does, what a selection covers,
  what Overwrite allows, how a paste is read: `Editor`. Validation of
  patterns and offsets: `search`, `expr`. The GUI maps input to `Editor`
  calls and shows `Refusal`s; the CLI maps arguments.
- **Overwrite keeps the length**, except typing past the end, which
  appends. Backspace steps back, Delete and Cut are refused. Insert is
  where bytes come and go.
- **Undo joins typing**: keys of one kind at one moving place are one step
  (`Document::begin`'s join key); moving the cursor seals the run.
- **The inspector reads from where a selection starts** (`inspect_at`),
  and marks a reading wider than the selection (`Reading::beyond`).
- **Copies are bounded**: the clipboard takes at most `CLIPBOARD_LIMIT`
  (16 MiB), refused with a reason before anything is read or cut; the
  CLI's `as` writes up to `OUTPUT_LIMIT` unless given a range.
- **Unsaved changes are asked about before anything replaces them** (New,
  Open, drop, close), and before the Open dialog, not after.

## Gate

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`.github/workflows/ci.yml` runs exactly this on macOS (toolchain 1.99.1,
pinned; bump it on purpose), plus `npm run build` for `web/`.

Each crate has a `tests/edges.rs` beside its main tests: refusals, empty
and exactly-full files, the ends of each number range, saves that fail.
Add to it with every new input or command; a bad input that is not
refused with a reason is a bug.

GUI tests are headless (`rime::testing::Harness`; the scripted session is
`tests/common`): whole sessions with scripted dialogs, plus real pointer
events on the grid (wheel, scroll bar, drag). Move the simulator's pointer
with `point_at` before a press: a raw `CursorMoved` does not move it. Each
`act` builds a fresh widget tree, so state the grid keeps between frames
(trackpad pixels, a drag) must be exercised within one `act`. One test
renders every state the grid paints, so the painter runs on every
`cargo test`.
`SEIZE_SHOTS=<dir> cargo test -p seize-gui --test gui shots` renders the
window light and dark over a made-up file; look at it after changing the
view. Keyboard focus, the native dialogs and the Dock icon need the real
app: `cargo run -p seize-gui -- <file>`.
