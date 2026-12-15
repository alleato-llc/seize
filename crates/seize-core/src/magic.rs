//! What kind of file it is, from its first bytes: the hint beside the file's
//! name, and `seize info`.

/// How many bytes [`identify`] needs to see every signature (tar's is at
/// 257).
pub const HEAD: usize = 512;

/// A file type a signature names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    pub name: &'static str,
    /// Its usual extension.
    pub extension: &'static str,
}

/// A signature: bytes at an offset.
struct Signature {
    at: usize,
    bytes: &'static [u8],
    kind: Kind,
}

const fn sig(
    at: usize,
    bytes: &'static [u8],
    name: &'static str,
    extension: &'static str,
) -> Signature {
    Signature {
        at,
        bytes,
        kind: Kind { name, extension },
    }
}

/// Longer and more particular signatures first, so a WebP is not just a
/// RIFF.
const SIGNATURES: &[Signature] = &[
    sig(0, b"\x89PNG\r\n\x1a\n", "PNG image", "png"),
    sig(0, b"\xff\xd8\xff", "JPEG image", "jpg"),
    sig(0, b"GIF87a", "GIF image", "gif"),
    sig(0, b"GIF89a", "GIF image", "gif"),
    sig(8, b"WEBP", "WebP image", "webp"),
    sig(8, b"WAVE", "WAV audio", "wav"),
    sig(8, b"AVI ", "AVI video", "avi"),
    sig(4, b"ftypavif", "AVIF image", "avif"),
    sig(4, b"ftypheic", "HEIC image", "heic"),
    sig(4, b"ftypqt", "QuickTime video", "mov"),
    sig(4, b"ftyp", "MP4 / ISO media", "mp4"),
    sig(0, b"II*\0", "TIFF image", "tif"),
    sig(0, b"MM\0*", "TIFF image", "tif"),
    sig(0, b"BM", "BMP image", "bmp"),
    sig(0, b"\0\0\x01\0", "Windows icon", "ico"),
    sig(0, b"%PDF-", "PDF document", "pdf"),
    sig(
        0,
        b"PK\x03\x04",
        "ZIP archive (or docx, jar, apk...)",
        "zip",
    ),
    sig(0, b"PK\x05\x06", "ZIP archive (empty)", "zip"),
    sig(0, b"\x1f\x8b", "gzip", "gz"),
    sig(0, b"BZh", "bzip2", "bz2"),
    sig(0, b"\xfd7zXZ\0", "xz", "xz"),
    sig(0, b"\x28\xb5\x2f\xfd", "Zstandard", "zst"),
    sig(0, b"7z\xbc\xaf\x27\x1c", "7-Zip archive", "7z"),
    sig(0, b"Rar!\x1a\x07", "RAR archive", "rar"),
    sig(257, b"ustar", "tar archive", "tar"),
    sig(0, b"\x7fELF", "ELF executable", "elf"),
    sig(0, b"\xcf\xfa\xed\xfe", "Mach-O 64-bit", "macho"),
    sig(0, b"\xce\xfa\xed\xfe", "Mach-O 32-bit", "macho"),
    sig(
        0,
        b"\xca\xfe\xba\xbe",
        "Mach-O universal or Java class",
        "class",
    ),
    sig(0, b"MZ", "Windows executable (PE)", "exe"),
    sig(0, b"\0asm", "WebAssembly", "wasm"),
    sig(0, b"SQLite format 3\0", "SQLite database", "sqlite"),
    sig(0, b"OggS", "Ogg", "ogg"),
    sig(0, b"fLaC", "FLAC audio", "flac"),
    sig(0, b"ID3", "MP3 audio", "mp3"),
    sig(0, b"\x1aE\xdf\xa3", "Matroska / WebM", "mkv"),
    sig(0, b"wOFF", "WOFF font", "woff"),
    sig(0, b"wOF2", "WOFF2 font", "woff2"),
    sig(0, b"\0\x01\0\0", "TrueType font", "ttf"),
    sig(0, b"OTTO", "OpenType font", "otf"),
    sig(0, b"bplist00", "binary property list", "plist"),
    sig(0, b"\xef\xbb\xbf", "UTF-8 text (with BOM)", "txt"),
    sig(0, b"\xff\xfe", "UTF-16 LE text", "txt"),
    sig(0, b"\xfe\xff", "UTF-16 BE text", "txt"),
];

/// The kind of file whose first bytes are `head` (pass at least [`HEAD`]
/// of them where there are that many).
pub fn identify(head: &[u8]) -> Option<Kind> {
    SIGNATURES
        .iter()
        .find(|s| head.get(s.at..s.at + s.bytes.len()) == Some(s.bytes))
        .map(|s| s.kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_kinds() {
        assert_eq!(identify(b"\x89PNG\r\n\x1a\n....").unwrap().extension, "png");
        assert_eq!(identify(b"RIFF\0\0\0\0WEBPVP8 ").unwrap().extension, "webp");
        assert_eq!(identify(b"\x7fELF\x02").unwrap().extension, "elf");
        let mut tar = vec![0u8; 512];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(identify(&tar).unwrap().extension, "tar");
        assert_eq!(identify(b"hello"), None);
        assert_eq!(identify(b""), None);
    }

    #[test]
    fn every_signature_is_reachable() {
        // Each kind is named for a file that is its signature alone: none
        // is hidden behind an earlier, shorter one.
        for s in SIGNATURES {
            let mut head = vec![b'#'; s.at];
            head.extend_from_slice(s.bytes);
            assert_eq!(identify(&head), Some(s.kind), "{}", s.kind.name);
        }
    }

    #[test]
    fn a_signature_cut_short_is_not_one() {
        assert_eq!(identify(b"\x89PNG\r\n\x1a"), None);
        assert_eq!(
            identify(&[0u8; 260]),
            None,
            "tar's is not where it would be"
        );
    }
}
