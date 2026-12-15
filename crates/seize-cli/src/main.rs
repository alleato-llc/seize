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
use seize_core::structure::{Formats, Limits, Source, Tree, Value};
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
        Command::Parse {
            file,
            format,
            field,
            depth,
            json,
        } => {
            let mut formats = formats();
            let buffer = open(&file)?;
            let spec = match &format {
                Some(name) if name.ends_with(".ksy") || Path::new(name).is_file() => {
                    formats.load_file(Path::new(name))?.clone()
                }
                Some(id) => formats
                    .get(id)
                    .ok_or_else(|| format!("no format '{id}' (seize formats lists them)"))?
                    .clone(),
                None => match formats.detect(&buffer, extension(&file).as_deref()) {
                    Some(spec) => spec.clone(),
                    None => {
                        eprintln!(
                            "seize: no format fits {}; name one with --format (seize formats lists them)",
                            file.display()
                        );
                        return Ok(ExitCode::from(1));
                    }
                },
            };
            let tree = formats.parse(&spec, &buffer, Limits::default());
            let from = match &field {
                Some(path) => tree
                    .find(path)
                    .ok_or_else(|| format!("no field '{path}' in this file"))?,
                None => 0,
            };
            if json {
                let value = json!({
                    "format": tree.format,
                    "stopped": tree.stopped,
                    "fields": node_json(&tree, from, depth),
                });
                writeln!(out, "{value}").map_err(wrote)?;
            } else {
                let digits = dump::offset_digits(buffer.len());
                print_tree(&mut out, &tree, from, 0, depth, digits).map_err(wrote)?;
                let problems = tree.problems().count();
                if problems > 0 {
                    let fields = if problems == 1 {
                        "field has a problem"
                    } else {
                        "fields have problems"
                    };
                    eprintln!("seize: {problems} {fields} (marked !)");
                }
            }
            if let Some(why) = &tree.stopped {
                eprintln!("seize: {why}; the rest is not read");
            }
        }
        Command::Formats { json } => {
            let formats = formats();
            let list = formats.list();
            if json {
                let items: Vec<_> = list
                    .iter()
                    .map(|(spec, source)| {
                        json!({
                            "id": spec.id,
                            "title": spec.title,
                            "extensions": spec.extensions,
                            "license": spec.license,
                            "source": match source {
                                Source::Builtin => "built-in".to_string(),
                                Source::File(path) => path.display().to_string(),
                            },
                        })
                    })
                    .collect();
                writeln!(out, "{}", json!(items)).map_err(wrote)?;
            } else {
                let width = list.iter().map(|(s, _)| s.id.len()).max().unwrap_or(0);
                for (spec, source) in &list {
                    let from = match source {
                        Source::Builtin => "built-in".to_string(),
                        Source::File(path) => path.display().to_string(),
                    };
                    let mut about: Vec<String> = spec.title.iter().cloned().collect();
                    if !spec.extensions.is_empty() {
                        about.push(format!("(.{})", spec.extensions.join(", .")));
                    }
                    about.push(format!("[{from}]"));
                    writeln!(out, "{:width$}  {}", spec.id, about.join(" ")).map_err(wrote)?;
                }
                if let Some(dir) = Formats::folder() {
                    eprintln!("seize: your own formats go in {}", dir.display());
                }
            }
        }
        Command::Info { file, json } => {
            let buffer = open(&file)?;
            let kind = magic::identify(&buffer.slice(0..magic::HEAD as u64));
            let formats = formats();
            let format = formats
                .detect(&buffer, extension(&file).as_deref())
                .map(|s| s.id.clone());
            if json {
                let value = json!({
                    "size": buffer.len(),
                    "kind": kind.map(|k| k.name),
                    "extension": kind.map(|k| k.extension),
                    "format": format,
                });
                writeln!(out, "{value}").map_err(wrote)?;
            } else {
                writeln!(out, "{}", file.display()).map_err(wrote)?;
                writeln!(out, "size  {} bytes ({:#x})", buffer.len(), buffer.len())
                    .map_err(wrote)?;
                let kind = kind.map_or("unknown", |k| k.name);
                writeln!(out, "kind  {kind}").map_err(wrote)?;
                if let Some(format) = format {
                    writeln!(out, "format  {format} (seize parse reads its fields)")
                        .map_err(wrote)?;
                }
            }
        }
    }
    out.flush().map_err(wrote)?;
    Ok(ExitCode::SUCCESS)
}

/// The built-in formats and the user's own, saying why any of theirs was
/// refused.
fn formats() -> Formats {
    let (formats, problems) = Formats::standard();
    for problem in problems {
        eprintln!("seize: skipping a format: {problem}");
    }
    formats
}

/// A file's extension, for finding its format.
fn extension(path: &Path) -> Option<String> {
    path.extension().map(|e| e.to_string_lossy().into_owned())
}

/// A field's size for the listing: bytes, or bits for a bit field, or `=`
/// for a value worked out rather than read.
fn size_text(tree: &Tree, index: usize) -> String {
    let node = &tree.nodes[index];
    match &node.bits {
        Some(bits) => format!("{}b", bits.end - bits.start),
        None if node.ty == "value" => "=".into(),
        None => (node.range.end - node.range.start).to_string(),
    }
}

/// The fields from `index` down, one a line: offset, size, then
/// `name: type = value` indented by depth.
fn print_tree(
    out: &mut impl Write,
    tree: &Tree,
    index: usize,
    level: usize,
    depth: Option<usize>,
    digits: usize,
) -> io::Result<()> {
    let node = &tree.nodes[index];
    // A field read from decoded bytes has no offset in the file: `+` and
    // where it is in those bytes.
    let offset = match node.decoded {
        Some(_) => format!("{:>digits$}", format!("+{:x}", node.range.start)),
        None => format!("{:0digits$x}", node.range.start),
    };
    let mut line = format!(
        "{offset}  {:>8}  {}{}: {}",
        size_text(tree, index),
        "  ".repeat(level),
        node.name,
        node.ty
    );
    let value = tree.show(index);
    if !value.is_empty() {
        line.push_str(" = ");
        line.push_str(&value);
    }
    if let Some(problem) = &node.problem {
        line.push_str("  ! ");
        line.push_str(problem);
    }
    writeln!(out, "{line}")?;
    if depth.is_some_and(|d| level >= d) {
        return Ok(());
    }
    for &child in &node.children {
        print_tree(out, tree, child, level + 1, depth, digits)?;
    }
    Ok(())
}

/// A field and those in it, for `--json`.
fn node_json(tree: &Tree, index: usize, depth: Option<usize>) -> serde_json::Value {
    let node = &tree.nodes[index];
    let mut o = json!({
        "name": node.name,
        "path": tree.path(index),
        "type": node.ty,
        "offset": node.range.start,
        "size": node.range.end - node.range.start,
        "text": tree.show(index),
    });
    if let Some(bits) = &node.bits {
        o["bits"] = json!([bits.start, bits.end]);
    }
    if let Some(owner) = node.decoded {
        o["decoded_from"] = json!(tree.path(owner));
    }
    let number = |n: i128| match (i64::try_from(n), u64::try_from(n)) {
        (Ok(n), _) => json!(n),
        (_, Ok(n)) => json!(n),
        _ => json!(n.to_string()),
    };
    match &node.value {
        Value::Int(n) => o["value"] = number(*n),
        Value::Float(f) => o["value"] = json!(f),
        Value::Bool(b) => o["value"] = json!(b),
        Value::Str { text, whole } => {
            o["value"] = json!(text);
            if !whole {
                o["cut"] = json!(true);
            }
        }
        Value::Enum { value, name } => {
            o["value"] = number(*value);
            o["enum"] = json!(name);
        }
        Value::Bytes { head, len, .. } => {
            let hex: String = head.iter().map(|b| format!("{b:02x}")).collect();
            o["value"] = json!(hex);
            if head.len() as u64 != *len {
                o["cut"] = json!(true);
            }
        }
        Value::Array(n) => o["items"] = json!(n),
        Value::Text(text) => o["value"] = json!(text),
        Value::Struct | Value::Missing => {}
    }
    if let Some(doc) = &node.doc {
        o["doc"] = json!(doc.trim());
    }
    if let Some(problem) = &node.problem {
        o["problem"] = json!(problem);
    }
    if !node.children.is_empty() && depth.is_none_or(|d| d > 0) {
        let deeper = depth.map(|d| d - 1);
        o["fields"] = node
            .children
            .iter()
            .map(|&c| node_json(tree, c, deeper))
            .collect();
    }
    o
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
