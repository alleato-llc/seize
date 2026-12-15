//! Bytes written out for pasting elsewhere: as hex, as an array literal in
//! a few languages, as base64 or as text. What Copy as and the CLI's `as`
//! give.

use base64::Engine as _;

/// A way to write bytes out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    /// `deadbeef`
    #[default]
    Hex,
    /// `de ad be ef`
    HexSpaced,
    /// `{ 0xde, 0xad, 0xbe, 0xef }`
    C,
    /// `[0xde, 0xad, 0xbe, 0xef]`
    Rust,
    /// `b"\xde\xad\xbe\xef"`
    Python,
    /// `3q2+7w==`
    Base64,
    /// The bytes as UTF-8, with anything invalid as U+FFFD.
    Text,
}

impl Style {
    pub const ALL: [Style; 7] = [
        Style::Hex,
        Style::HexSpaced,
        Style::C,
        Style::Rust,
        Style::Python,
        Style::Base64,
        Style::Text,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Style::Hex => "Hex",
            Style::HexSpaced => "Hex, spaced",
            Style::C => "C array",
            Style::Rust => "Rust array",
            Style::Python => "Python bytes",
            Style::Base64 => "Base64",
            Style::Text => "Text",
        }
    }

    /// The word the CLI takes for it.
    pub fn key(self) -> &'static str {
        match self {
            Style::Hex => "hex",
            Style::HexSpaced => "spaced",
            Style::C => "c",
            Style::Rust => "rust",
            Style::Python => "python",
            Style::Base64 => "base64",
            Style::Text => "text",
        }
    }

    pub fn from_key(key: &str) -> Option<Style> {
        Style::ALL.into_iter().find(|s| s.key() == key)
    }
}

impl std::fmt::Display for Style {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// The most bytes the window copies to the clipboard at once (16 MiB: as a
/// C array, about 100 MB of text).
pub const CLIPBOARD_LIMIT: u64 = 16 << 20;

/// The most bytes the command line writes out at once without being asked
/// for a range.
pub const OUTPUT_LIMIT: u64 = 64 << 20;

/// How many bytes an array literal puts on a line.
const PER_LINE: usize = 12;

/// `bytes` written in `style`.
pub fn render(bytes: &[u8], style: Style) -> String {
    match style {
        Style::Hex => bytes.iter().map(|b| format!("{b:02x}")).collect(),
        Style::HexSpaced => bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" "),
        Style::C => array(bytes, "{", "}"),
        Style::Rust => array(bytes, "[", "]"),
        Style::Python => {
            let mut out = String::from("b\"");
            for &b in bytes {
                match b {
                    b'"' | b'\\' => {
                        out.push('\\');
                        out.push(b as char);
                    }
                    b'\n' => out.push_str("\\n"),
                    b'\r' => out.push_str("\\r"),
                    b'\t' => out.push_str("\\t"),
                    0x20..=0x7e => out.push(b as char),
                    _ => out.push_str(&format!("\\x{b:02x}")),
                }
            }
            out.push('"');
            out
        }
        Style::Base64 => base64::engine::general_purpose::STANDARD.encode(bytes),
        Style::Text => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// An array literal: on one line when short, else `PER_LINE` a line.
fn array(bytes: &[u8], open: &str, close: &str) -> String {
    let items: Vec<String> = bytes.iter().map(|b| format!("0x{b:02x}")).collect();
    if items.is_empty() {
        return format!("{open}{close}");
    }
    if items.len() <= PER_LINE {
        let inner = items.join(", ");
        return if open == "{" {
            format!("{{ {inner} }}")
        } else {
            format!("{open}{inner}{close}")
        };
    }
    let lines: Vec<String> = items
        .chunks(PER_LINE)
        .map(|chunk| format!("    {},", chunk.join(", ")))
        .collect();
    format!("{open}\n{}\n{close}", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEAD: &[u8] = &[0xde, 0xad, 0xbe, 0xef];

    #[test]
    fn each_style() {
        assert_eq!(render(DEAD, Style::Hex), "deadbeef");
        assert_eq!(render(DEAD, Style::HexSpaced), "de ad be ef");
        assert_eq!(render(DEAD, Style::C), "{ 0xde, 0xad, 0xbe, 0xef }");
        assert_eq!(render(DEAD, Style::Rust), "[0xde, 0xad, 0xbe, 0xef]");
        assert_eq!(render(b"a\"\n\xff", Style::Python), r#"b"a\"\n\xff""#);
        assert_eq!(render(DEAD, Style::Base64), "3q2+7w==");
        assert_eq!(render(b"hi\xff", Style::Text), "hi\u{fffd}");
    }

    #[test]
    fn long_arrays_wrap() {
        let bytes: Vec<u8> = (0..13).collect();
        let c = render(&bytes, Style::C);
        assert!(c.starts_with("{\n    0x00, 0x01,"), "{c}");
        assert!(c.ends_with("    0x0c,\n}"), "{c}");
    }

    #[test]
    fn keys_round_trip() {
        for style in Style::ALL {
            assert_eq!(Style::from_key(style.key()), Some(style));
        }
    }
}
