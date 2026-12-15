# Formats seize ships with

Kaitai Struct formats (`.ksy`), copied unchanged from the Kaitai Struct
format gallery, <https://github.com/kaitai-io/kaitai_struct_formats>, at
commit `cc15df2d7239c58ae6439dbfc8ad3e2b174d0263` (fetched 2026-12-15).
Each file keeps its own licence, given in its `meta.license`; only formats
under CC0-1.0 or MIT are here. The MIT terms are in `LICENSE-MIT`.

seize builds these into its binaries (`seize_core::structure::Formats`).
A format of your own with the same id, in your formats folder, takes the
place of the one here.

To update one: fetch the file again at a newer commit, replace it, change
the commit above, and run `cargo test -p seize-core --test formats`.

| File | Title | In the gallery | Licence |
|---|---|---|---|
| `asn1_der.ksy` | ASN.1 DER (Abstract Syntax Notation One, Distinguished Encoding Rules) | `serialization/asn1/asn1_der.ksy` | CC0-1.0 |
| `au.ksy` | AU audio format | `media/au.ksy` | CC0-1.0 |
| `bmp.ksy` |  | `image/bmp.ksy` | CC0-1.0 |
| `cpio_old_le.ksy` | cpio archive, old binary variant, little-endian | `archive/cpio_old_le.ksy` | CC0-1.0 |
| `dbf.ksy` |  | `database/dbf.ksy` | CC0-1.0 |
| `dos_datetime.ksy` | MS-DOS datetime | `common/dos_datetime.ksy` | CC0-1.0 |
| `elf.ksy` | Executable and Linkable Format | `executable/elf.ksy` | CC0-1.0 |
| `exif.ksy` | Exchangeable image file format (Exif) | `image/exif.ksy` | CC0-1.0 |
| `gif.ksy` | GIF (Graphics Interchange Format) image file | `image/gif.ksy` | CC0-1.0 |
| `gzip.ksy` |  | `archive/gzip.ksy` | CC0-1.0 |
| `icc_4.ksy` | ICC profile, version 4 | `image/icc_4.ksy` | CC0-1.0 |
| `ico.ksy` | Microsoft Windows icon file | `image/ico.ksy` | CC0-1.0 |
| `java_class.ksy` |  | `executable/java_class.ksy` | CC0-1.0 |
| `mach_o.ksy` |  | `executable/mach_o.ksy` | MIT |
| `microsoft_pe.ksy` | Microsoft PE (Portable Executable) file format | `executable/microsoft_pe.ksy` | CC0-1.0 |
| `png.ksy` | PNG (Portable Network Graphics) file | `image/png.ksy` | CC0-1.0 |
| `riff.ksy` | Resource Interchange File Format (RIFF) | `common/riff.ksy` | CC0-1.0 |
| `sqlite3.ksy` | SQLite3 database file | `database/sqlite3.ksy` | CC0-1.0 |
| `tga.ksy` | TGA (AKA Truevision TGA, AKA TARGA) raster image file format | `image/tga.ksy` | CC0-1.0 |
| `vlq_base128_be.ksy` | Variable length quantity, unsigned integer, base128, big-endian | `common/vlq_base128_be.ksy` | CC0-1.0 |
| `vlq_base128_le.ksy` | Variable length quantity, unsigned/signed integer, base128, little-endian | `common/vlq_base128_le.ksy` | CC0-1.0 |
| `zip.ksy` | ZIP archive file | `archive/zip.ksy` | CC0-1.0 |
