# Kaitai Struct's tests

The language-neutral tests of
[kaitai_struct_tests](https://github.com/kaitai-io/kaitai_struct_tests),
copied unchanged at commit 8c9dc3dca19b865ab2be69e26decebd7cb693be1
(2026-11-25), under its MIT licence (`LICENSE`):

- `spec/ks/*.kst`: which format reads which file, and what must come out.
- `formats/`: the formats.
- `src/`: the files they read.

`tests/kaitai.rs` runs every one against seize's interpreter.
`EXPECTED` lists those seize does not pass yet, and why; the test fails
when another fails, or when one listed starts to pass.

To run a newer checkout instead (it prints the results rather than
comparing them to `EXPECTED`):

```sh
KAITAI_TESTS=/path/to/kaitai_struct_tests cargo test -p seize-core --test kaitai -- --nocapture
```
