//! The command line's grammar.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

/// seize: a no-frills hex editor. This is its command line; `seize-gui`
/// is the window.
///
/// Offsets and lengths are expressions: `0x200`, `4k`, `0x200 + 4*3`,
/// `end - 16`.
#[derive(Debug, Parser)]
#[command(name = "seize", version, about, max_term_width = 100)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Print a file as hex and characters, coloured by kind of byte.
    Dump {
        file: PathBuf,
        /// Where to start.
        #[arg(short = 's', long, default_value = "0", allow_hyphen_values = true)]
        offset: String,
        /// How many bytes (to the end if not given).
        #[arg(short = 'n', long, allow_hyphen_values = true)]
        length: Option<String>,
        /// Bytes a row.
        #[arg(short, long, default_value_t = 16)]
        width: usize,
        #[arg(long, value_enum, default_value_t = Color::Auto)]
        color: Color,
    },
    /// Find bytes: hex with `??` for any byte (the default), text or UTF-16.
    Find {
        file: PathBuf,
        pattern: String,
        /// Read the pattern as text (UTF-8).
        #[arg(short, long, conflicts_with = "utf16")]
        text: bool,
        /// Read the pattern as text in UTF-16 (little-endian).
        #[arg(short, long)]
        utf16: bool,
        /// Letters match either case (text and UTF-16).
        #[arg(short, long)]
        ignore_case: bool,
        /// At most this many matches.
        #[arg(short, long, default_value_t = 1000)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Where two files differ, byte for byte at the same offsets. Exits 1 if
    /// they differ.
    Diff {
        a: PathBuf,
        b: PathBuf,
        /// At most this many runs of differing bytes.
        #[arg(short, long, default_value_t = 100)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Write bytes over a file's (or insert them, or delete), saving
    /// atomically.
    Patch {
        file: PathBuf,
        /// Where.
        #[arg(allow_hyphen_values = true)]
        offset: String,
        /// The bytes, in hex: `deadbeef`, `de ad be ef`, `0xde,0xad`.
        #[arg(required_unless_present = "delete")]
        bytes: Option<String>,
        /// Insert the bytes rather than write over.
        #[arg(short, long, conflicts_with = "delete")]
        insert: bool,
        /// Delete this many bytes instead.
        #[arg(short, long, allow_hyphen_values = true)]
        delete: Option<String>,
        /// Write the result here rather than over the file.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// What the bytes at an offset read as: integers, floats, LEB128,
    /// timestamps, a GUID.
    Inspect {
        file: PathBuf,
        /// Where.
        #[arg(allow_hyphen_values = true)]
        offset: String,
        /// Read multi-byte values big-endian.
        #[arg(short, long)]
        big_endian: bool,
        #[arg(long)]
        json: bool,
    },
    /// Write bytes out as hex, a C, Rust or Python literal, base64 or text.
    As {
        #[arg(value_enum)]
        style: Style,
        file: PathBuf,
        #[arg(short = 's', long, default_value = "0", allow_hyphen_values = true)]
        offset: String,
        #[arg(short = 'n', long, allow_hyphen_values = true)]
        length: Option<String>,
    },
    /// Edit a file in the terminal (a new one if none is given).
    Tui { file: Option<PathBuf> },
    /// A file's fields, read by a Kaitai Struct format (.ksy): the one its
    /// first bytes fit, or the one named. Exits 1 if no format fits.
    Parse {
        file: PathBuf,
        /// A format's id (`seize formats` lists them) or a .ksy file.
        #[arg(short, long)]
        format: Option<String>,
        /// Only this field and what is in it: `header`, `chunks[2].len`.
        #[arg(long)]
        field: Option<String>,
        /// Show fields at most this many levels in.
        #[arg(short, long)]
        depth: Option<usize>,
        #[arg(long)]
        json: bool,
    },
    /// The formats `seize parse` knows: those built in, and your own .ksy
    /// files in $SEIZE_FORMATS (else ~/.config/seize/formats).
    Formats {
        #[arg(long)]
        json: bool,
    },
    /// The file's size, kind and format.
    Info {
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Color {
    Auto,
    Always,
    Never,
}

/// The styles of [`seize_core::copy::Style`], by their keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Style {
    Hex,
    Spaced,
    C,
    Rust,
    Python,
    Base64,
    Text,
}

impl Style {
    pub fn core(self) -> seize_core::copy::Style {
        use seize_core::copy::Style as S;
        match self {
            Style::Hex => S::Hex,
            Style::Spaced => S::HexSpaced,
            Style::C => S::C,
            Style::Rust => S::Rust,
            Style::Python => S::Python,
            Style::Base64 => S::Base64,
            Style::Text => S::Text,
        }
    }
}
