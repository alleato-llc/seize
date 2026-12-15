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
- **The file's fields**, from a [Kaitai Struct](https://kaitai.io) format:
  a PNG's chunks, an ELF's headers, a ZIP's entries, each a name over its
  bytes, following the cursor and read again as you edit. See
  [File structure](#file-structure).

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
| ⌘T | the file's fields or the inspector |
| ⌥↑, ⌥↓ | previous, next field |
| ⌘E | select the field (again: the field around it) |

The Fields panel lists the file's fields round the one at the cursor;
click one to select its bytes, or its arrow to open it. The grid shades
each field's bytes, the picked one in the accent colour. Choose the format
above the list, or open a `.ksy` of your own.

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

^T shows the file's fields in place of the inspector: the field at the
cursor is picked, its bytes shaded, and what it is said below. Alt+↑/↓ go
to the previous or next field, ^L selects the field (again: the field
around it), and ^D names the format to read by (an id or a `.ksy` file;
empty to find it from the file again).

## The command line

```sh
cargo install --path crates/seize-cli
seize dump  file.bin -s 0x200 -n 64      # coloured, like hexyl; --color never for xxd-like
seize find  file.bin '4d 5a ?? 00'       # offsets; --text, --utf16, -i, --json
seize diff  a.bin b.bin                  # runs of differing bytes; exits 1 if any
seize patch file.bin 0x10 'de ad be ef'  # --insert, --delete N, --out other.bin
seize inspect file.bin 0x40 -b           # the inspector, big-endian; --json
seize as rust file.bin -n 16             # hex, spaced, c, rust, python, base64, text
seize info  file.bin                     # size, kind and format
seize parse file.png                     # its fields: --field ihdr, -d 2, --json
seize formats                            # the formats parse knows
seize tui   file.bin                     # edit it in the terminal
```

Offsets and lengths take the same expressions as Go to.

## File structure

`seize parse` reads a file's fields from a
[Kaitai Struct](https://kaitai.io) format (`.ksy`): its header, its chunks,
its tables, each a name over a range of bytes with what it reads as.

```
$ seize parse image.png -d 2
00000000    183551  png: png
00000000         8    magic: bytes = 89 50 4e 47 0d 0a 1a 0a (8 bytes)
00000008         4    ihdr_len: u4be = 13 (0xd)
0000000c         4    ihdr_type: bytes = 49 48 44 52 (4 bytes)
00000010        13    ihdr: ihdr_chunk
00000010         4      width: u4be = 548 (0x224)
00000014         4      height: u4be = 547 (0x223)
...
```

The format is found from the file's first bytes, or named with
`--format png` or `--format my.ksy`. seize ships with formats from the
[Kaitai format gallery](https://github.com/kaitai-io/kaitai_struct_formats):
BMP, GIF, PNG, TGA, ICO, EXIF, ICC, gzip, ZIP, cpio, ELF, Mach-O, PE, Java
class, SQLite, dBase, AU and RIFF (`crates/seize-core/formats`). Your own go
in `~/.config/seize/formats` (or `$SEIZE_FORMATS`); one with the id of a
built-in format takes its place.

seize reads the `.ksy` itself rather than compiling it, and passes 307 of
the 320 tests in Kaitai's own suite (`crates/seize-core/tests/kaitai`; the
rest, and why, are in its `EXPECTED`). What it does not handle (processors
and types written for Kaitai's compiled parsers, text in Shift_JIS) is
marked on the field it affects, and the rest of the file is still read; a
field that cannot be read says why (`! needs 4 bytes, but only 1 left`). A
parse stops after 100,000 fields.

Fields a format compresses or scrambles (`process: zlib`, `xor`, `rol`,
`ror`) are decoded, at most 16 MiB in one parse, and read from what they
decode to: a PNG's compressed text is shown as text. Their offsets count
in the decoded bytes, marked `+`:

```
00000079        15          text_zlib: international_text (zlib)
      +0         7            value: str = "Grüße"
```

While you edit, the fields are read again after each change; a file of more
than 5,000 fields is read again once typing pauses.

## Building

Rust 1.85 or newer. The window needs [rime](../rime) checked out beside
this repository.

## License

MIT
