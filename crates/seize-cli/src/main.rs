//! `seize`: parse the arguments, run the command against seize-core, print.
//! Results go to stdout, errors to stderr.

mod args;

use std::io::{self, BufWriter, IsTerminal, Write};
use std::ops::Range;
use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use serde_json::json;

use args::{Cli, Color, Command};
use seize_core::document::{write_atomically, Kind};
use seize_core::dump::{self, Class};
use seize_core::expr::{self, Context};
use seize_core::inspect::{self, Endian};
use seize_core::search::{self, Needle, Query};
use seize_core::{copy, diff, magic, Buffer, Document};

type Result<T> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli.command) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("seize: {message}");
            ExitCode::from(2)
        }
    }
}

fn open(path: &Path) -> Result<Buffer> {
    Buffer::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))
}

/// An offset or length expression, `end` being `len`.
fn offset(input: &str, len: u64) -> Result<u64> {
    expr::evaluate(input, Context { here: 0, end: len }).map_err(|e| format!("'{input}': {e}"))
}

/// The range `--offset` and `--length` name, cut to the file.
fn range(start: &str, length: Option<&str>, len: u64) -> Result<Range<u64>> {
    let start = offset(start, len)?;
    if start > len {
        return Err(format!("offset {start:#x} is past the end ({len} bytes)"));
    }
    let end = match length {
        Some(n) => start.saturating_add(offset(n, len)?).min(len),
        None => len,
    };
    Ok(start..end)
}

fn run(command: Command) -> Result<ExitCode> {
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());
    let wrote = |e: io::Error| e.to_string();
    match command {
        Command::Dump {
            file,
            offset,
            length,
            width,
            color,
        } => {
            if !(1..=64).contains(&width) {
                return Err("the width is 1 to 64 bytes".into());
            }
            let buffer = open(&file)?;
            let range = range(&offset, length.as_deref(), buffer.len())?;
            let colour = match color {
                Color::Always => true,
                Color::Never => false,
                Color::Auto => io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
            };
            dump_rows(&mut out, &buffer, range, width, colour).map_err(wrote)?;
        }
        Command::Find {
            file,
            pattern,
            text,
            utf16,
            ignore_case,
            limit,
            json,
        } => {
            let query = match (text, utf16) {
                (true, _) => Query::Text,
                (_, true) => Query::Utf16,
                _ => Query::Hex,
            };
            let needle = Needle::parse(query, &pattern, ignore_case).map_err(|e| e.to_string())?;
            let buffer = open(&file)?;
            let (found, more) = search::find_all(&buffer, &needle, 0..buffer.len(), limit);
            if json {
                let value = json!({ "matches": found, "more": more, "length": needle.len() });
                writeln!(out, "{value}").map_err(wrote)?;
            } else {
                let digits = dump::offset_digits(buffer.len());
                for at in &found {
                    writeln!(out, "{at:0digits$x}").map_err(wrote)?;
                }
                if more {
                    eprintln!("seize: stopped at {limit} matches (--limit)");
                }
            }
            out.flush().map_err(wrote)?;
            return Ok(if found.is_empty() {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            });
        }
        Command::Diff { a, b, limit, json } => {
            let (x, y) = (open(&a)?, open(&b)?);
            let d = diff::diff(&x, &y, limit);
            if json {
                let runs: Vec<_> = d
                    .runs
                    .iter()
                    .map(|r| json!({ "offset": r.start, "length": r.end - r.start }))
                    .collect();
                let value = json!({
                    "same": d.same(), "runs": runs, "more": d.more,
                    "lengths": [x.len(), y.len()],
                });
                writeln!(out, "{value}").map_err(wrote)?;
            } else {
                diff_rows(&mut out, &x, &y, &d).map_err(wrote)?;
            }
            out.flush().map_err(wrote)?;
            return Ok(if d.same() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            });
        }
        Command::Patch {
            file,
            offset: at,
            bytes,
            insert,
            delete,
            out: to,
        } => {
            let mut doc = Document::open(&file)
                .map_err(|e| format!("cannot open {}: {e}", file.display()))?;
            let len = doc.len();
            let at = offset(&at, len)?;
            if at > len {
                return Err(format!("offset {at:#x} is past the end ({len} bytes)"));
            }
            let what = if let Some(n) = delete {
                let n = offset(&n, len)?;
                if at + n > len {
                    return Err(format!(
                        "{n} bytes from {at:#x} runs past the end ({len} bytes)"
                    ));
                }
                doc.delete(at..at + n, Kind::Other, at);
                format!("deleted {n} bytes at {at:#x}")
            } else {
                let bytes = search::parse_hex_bytes(bytes.as_deref().unwrap_or_default())
                    .map_err(|e| format!("the bytes: {e}"))?;
                if bytes.is_empty() {
                    return Err("no bytes to write".into());
                }
                if insert {
                    doc.insert(at, &bytes, Kind::Other, at);
                    format!("inserted {} bytes at {at:#x}", bytes.len())
                } else {
                    doc.overwrite(at, &bytes, Kind::Other, at);
                    format!("wrote {} bytes at {at:#x}", bytes.len())
                }
            };
            let target = to.as_deref().unwrap_or(&file);
            write_atomically(target, doc.buffer())
                .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
            eprintln!("seize: {what} ({})", target.display());
        }
        Command::Inspect {
            file,
            offset: at,
            big_endian,
            json,
        } => {
            let buffer = open(&file)?;
            let at = offset(&at, buffer.len())?;
            if at >= buffer.len() {
                return Err(format!("offset {at:#x} is past the last byte"));
            }
            let endian = if big_endian {
                Endian::Big
            } else {
                Endian::Little
            };
            let readings = inspect::inspect(&buffer.slice(at..at + inspect::READS as u64), endian);
            if json {
                let map: serde_json::Map<_, _> = readings
                    .iter()
                    .map(|r| (r.name.to_string(), json!(r.value)))
                    .collect();
                writeln!(out, "{}", serde_json::Value::Object(map)).map_err(wrote)?;
            } else {
                let name_width = readings.iter().map(|r| r.name.len()).max().unwrap_or(0);
                for r in &readings {
                    let value = r.value.as_deref().unwrap_or("-");
                    writeln!(out, "{:name_width$}  {value}", r.name).map_err(wrote)?;
                }
            }
        }
        Command::As {
            style,
            file,
            offset,
            length,
        } => {
            let buffer = open(&file)?;
            let range = range(&offset, length.as_deref(), buffer.len())?;
            if range.end - range.start > copy::OUTPUT_LIMIT {
                return Err("more than 64 MiB: pass --length".into());
            }
            let text = copy::render(&buffer.slice(range), style.core());
            writeln!(out, "{text}").map_err(wrote)?;
        }
        Command::Tui { file } => {
            drop(out);
            seize_tui::run(file.as_deref()).map_err(|e| format!("the terminal: {e}"))?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Info { file, json } => {
            let buffer = open(&file)?;
            let kind = magic::identify(&buffer.slice(0..magic::HEAD as u64));
            if json {
                let value = json!({
                    "size": buffer.len(),
                    "kind": kind.map(|k| k.name),
                    "extension": kind.map(|k| k.extension),
                });
                writeln!(out, "{value}").map_err(wrote)?;
            } else {
                writeln!(out, "{}", file.display()).map_err(wrote)?;
                writeln!(out, "size  {} bytes ({:#x})", buffer.len(), buffer.len())
                    .map_err(wrote)?;
                let kind = kind.map_or("unknown", |k| k.name);
                writeln!(out, "kind  {kind}").map_err(wrote)?;
            }
        }
    }
    out.flush().map_err(wrote)?;
    Ok(ExitCode::SUCCESS)
}

/// The ANSI colour of a byte's class: zeros dim, text cyan, whitespace
/// green, control magenta, high bytes yellow.
fn ansi(class: Class) -> &'static str {
    match class {
        Class::Zero => "\x1b[90m",
        Class::Printable => "\x1b[36m",
        Class::Whitespace => "\x1b[32m",
        Class::Control => "\x1b[35m",
        Class::High => "\x1b[33m",
    }
}

const RESET: &str = "\x1b[0m";

fn dump_rows(
    out: &mut impl Write,
    buffer: &Buffer,
    range: Range<u64>,
    width: usize,
    colour: bool,
) -> io::Result<()> {
    if !colour {
        for line in dump::lines(buffer, range, width) {
            writeln!(out, "{line}")?;
        }
        return Ok(());
    }
    let digits = dump::offset_digits(buffer.len());
    let mut at = range.start;
    while at < range.end {
        let next = (at + width as u64).min(range.end);
        let bytes = buffer.slice(at..next);
        write!(out, "\x1b[90m{at:0digits$x}{RESET}  ")?;
        for i in 0..width {
            if i > 0 && i % 8 == 0 {
                write!(out, " ")?;
            }
            match bytes.get(i) {
                Some(&b) => write!(out, "{}{b:02x}{RESET} ", ansi(Class::of(b)))?,
                None => write!(out, "   ")?,
            }
        }
        write!(out, " \x1b[90m|{RESET}")?;
        for &b in &bytes {
            write!(out, "{}{}{RESET}", ansi(Class::of(b)), dump::glyph(b))?;
        }
        writeln!(out, "\x1b[90m|{RESET}")?;
        at = next;
    }
    Ok(())
}

/// Each run of differing bytes: its offset and length, then both sides'
/// bytes (up to 16 of them).
fn diff_rows(out: &mut impl Write, a: &Buffer, b: &Buffer, d: &diff::Diff) -> io::Result<()> {
    if d.same() {
        return Ok(());
    }
    let digits = dump::offset_digits(a.len().max(b.len()));
    let side = |buffer: &Buffer, r: &Range<u64>| {
        let shown = buffer.slice(r.start..r.end.min(r.start + 16));
        let mut hex = copy::render(&shown, copy::Style::HexSpaced);
        if r.end - r.start > 16 && !shown.is_empty() {
            hex.push_str(" ...");
        }
        if shown.is_empty() {
            "(none)".to_string()
        } else {
            hex
        }
    };
    for r in &d.runs {
        writeln!(out, "{:0digits$x}  {} bytes", r.start, r.end - r.start)?;
        writeln!(out, "  - {}", side(a, r))?;
        writeln!(out, "  + {}", side(b, r))?;
    }
    if d.more {
        writeln!(out, "... and more (--limit)")?;
    }
    if a.len() != b.len() {
        writeln!(out, "lengths differ: {} and {} bytes", a.len(), b.len())?;
    }
    Ok(())
}
