# seize

A no-frills hex editor, for developers. *Seize* is sixteen in French.

- **Opens anything at once.** The file is mapped, not read; edits sit on top
  of it in a piece table, so a 4 GB file opens and edits as fast as a 4 KB
  one. Saving is atomic: a crash mid-save leaves the old file whole.
- **Overwrite or Insert.** Overwrite keeps every byte where it is (the safe
  mode for patching a binary); Insert adds and removes. Undo takes back a
  run of typing at a time.
- **A data inspector** beside the grid: the bytes at the cursor as u8 to
  i64, f32, f64, LEB128, UTF-8, Unix timestamps and a GUID, little- or
  big-endian.
- **Find** hex with `??` wildcards (`4d 5a ?? 00`), text (either case) or
  UTF-16; matches are highlighted, and Find next goes round the end.
- **Go to** takes arithmetic: `0x200 + 4*3`, `end - 16`, `+4k` from the
  cursor.
- **Copy as** hex, a C, Rust or Python literal, base64 or text. Paste hex
  in the hex column, text in the text column. Up to 16 MiB at a time; past
  that, `seize as` writes any range out.
- **Select a value, read a value.** The inspector reads from where a
  selection starts, and fades any reading wider than what is selected.
- **Bytes coloured by kind** (zero, text, whitespace, control, high) so
  structure shows before you read it; edited bytes are underlined; the
  file's kind is named from its signature.

## The window

```sh
cargo run --release -p seize-gui -- path/to/file
```

| Keys | |
|---|---|
| Tab | hex or text column |
| ⌘I, Insert | Overwrite or Insert |
| ⌘F, ⌘G, ⇧⌘G | find, next, previous |
| ⌘L | go to |
| ⌘C, ⇧⌘C, ⌘X, ⌘V | copy (as the column), copy as, cut, paste |
| ⌘Z, ⇧⌘Z | undo, redo |
| ⌘O, ⌘S, ⇧⌘S, ⌘N | open, save, save as, new |
| Shift + arrows, click, drag | select |

## The terminal

```sh
seize tui path/to/file        # or no file, for a new one
```

The same grid, inspector, find and go to, for when there is no window
(over SSH, say). Keys are Ctrl and a letter, listed on the bottom line:
^S save, ^Q quit, ^F find, ^N/^P next/previous, ^G go to, Tab hex or text,
^R Overwrite or Insert, ^C copy, ^K copy as, ^V paste, ^Z/^Y undo/redo,
^W bytes a row, ^E byte order. Copies also go to your terminal's clipboard
(OSC 52), and pasting into the terminal pastes into the file.

## The command line

```sh
cargo install --path crates/seize-cli
seize dump  file.bin -s 0x200 -n 64      # coloured, like hexyl; --color never for xxd-like
seize find  file.bin '4d 5a ?? 00'       # offsets; --text, --utf16, -i, --json
seize diff  a.bin b.bin                  # runs of differing bytes; exits 1 if any
seize patch file.bin 0x10 'de ad be ef'  # --insert, --delete N, --out other.bin
seize inspect file.bin 0x40 -b           # the inspector, big-endian; --json
seize as rust file.bin -n 16             # hex, spaced, c, rust, python, base64, text
seize info  file.bin                     # size and kind
seize tui   file.bin                     # edit it in the terminal
```

Offsets and lengths take the same expressions as Go to.

## Building

Rust 1.85 or newer. The window needs [rime](../rime) checked out beside
this repository.

## License

MIT
