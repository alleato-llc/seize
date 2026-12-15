//! The formats seize knows: those it ships with (`formats/`, built in),
//! and `.ksy` files of your own in a folder or named one at a time. A
//! format of your own takes the place of a built-in one with the same id.

use std::path::{Path, PathBuf};

use super::ksy::{load, Spec};
use super::parse::{parse_with, Limits};
use super::tree::Tree;
use super::{detect, imports};
use crate::{magic, Buffer};

/// Where a format came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Builtin,
    File(PathBuf),
}

macro_rules! builtin {
    ($($id:literal),* $(,)?) => {
        /// The formats built in, by id: `formats/<id>.ksy`.
        pub const BUILTIN: &[(&str, &str)] = &[
            $(($id, include_str!(concat!("../../formats/", $id, ".ksy"))),)*
        ];
    };
}

builtin!(
    "asn1_der",
    "au",
    "bmp",
    "cpio_old_le",
    "dbf",
    "dos_datetime",
    "elf",
    "exif",
    "gif",
    "gzip",
    "icc_4",
    "ico",
    "java_class",
    "mach_o",
    "microsoft_pe",
    "png",
    "riff",
    "sqlite3",
    "tga",
    "vlq_base128_be",
    "vlq_base128_le",
    "zip",
);

/// Formats whose files start with no fixed bytes a `.ksy` can say, found
/// by [`magic`]'s kind instead: (the kind's extension, the format's id).
const BY_KIND: &[(&str, &str)] = &[("macho", "mach_o"), ("class", "java_class")];

/// The environment variable naming the folder of your own formats.
pub const FOLDER_VAR: &str = "SEIZE_FORMATS";

/// Formats by id.
#[derive(Clone, Debug, Default)]
pub struct Formats {
    specs: Vec<Spec>,
    sources: Vec<Source>,
}

impl Formats {
    /// No formats.
    pub fn new() -> Formats {
        Formats::default()
    }

    /// The formats seize ships with.
    pub fn builtin() -> Formats {
        let mut formats = Formats::new();
        for (id, text) in BUILTIN {
            // Each is checked to load by the tests.
            if let Ok(spec) = load(text) {
                debug_assert_eq!(&spec.id, id);
                formats.insert(spec, Source::Builtin);
            }
        }
        formats
    }

    /// The built-in formats and those in the folder of your own formats
    /// ([`Formats::folder`]); with why each of yours that was refused was.
    pub fn standard() -> (Formats, Vec<String>) {
        let mut formats = Formats::builtin();
        let problems = match Formats::folder() {
            Some(dir) => formats.load_dir(&dir),
            None => Vec::new(),
        };
        (formats, problems)
    }

    /// The folder of your own formats: `$SEIZE_FORMATS`, else
    /// `$XDG_CONFIG_HOME/seize/formats`, else `~/.config/seize/formats`.
    pub fn folder() -> Option<PathBuf> {
        if let Some(dir) = std::env::var_os(FOLDER_VAR).filter(|d| !d.is_empty()) {
            return Some(PathBuf::from(dir));
        }
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))?;
        Some(config.join("seize").join("formats"))
    }

    fn insert(&mut self, spec: Spec, source: Source) -> usize {
        match self.specs.iter().position(|s| s.id == spec.id) {
            Some(i) => {
                self.specs[i] = spec;
                self.sources[i] = source;
                i
            }
            None => {
                self.specs.push(spec);
                self.sources.push(source);
                self.specs.len() - 1
            }
        }
    }

    /// Add the `.ksy` at `path`, in place of any format with its id.
    pub fn load_file(&mut self, path: &Path) -> Result<&Spec, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let spec = load(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let i = self.insert(spec, Source::File(path.to_owned()));
        Ok(&self.specs[i])
    }

    /// Add every `.ksy` in `dir` (a folder that is not there has none);
    /// with why each that was refused was.
    pub fn load_dir(&mut self, dir: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "ksy"))
            .collect();
        paths.sort();
        paths
            .iter()
            .filter_map(|p| self.load_file(p).err())
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<&Spec> {
        self.specs.iter().find(|s| s.id == id)
    }

    /// Every format with where it came from, by id.
    pub fn list(&self) -> Vec<(&Spec, &Source)> {
        let mut all: Vec<_> = self.specs.iter().zip(&self.sources).collect();
        all.sort_by(|a, b| a.0.id.cmp(&b.0.id));
        all
    }

    pub fn len(&self) -> usize {
        self.specs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    /// The format `buffer` is in: by the bytes it starts with, then by the
    /// kind [`magic`] finds, then by `extension`.
    pub fn detect(&self, buffer: &Buffer, extension: Option<&str>) -> Option<&Spec> {
        if let Some(spec) = detect(&self.specs, buffer, None) {
            return Some(spec);
        }
        let kind = magic::identify(&buffer.slice(0..magic::HEAD as u64));
        let by_kind = kind.and_then(|k| {
            BY_KIND
                .iter()
                .find(|(ext, _)| *ext == k.extension)
                .and_then(|(_, id)| self.get(id))
        });
        by_kind.or_else(|| detect(&self.specs, buffer, extension))
    }

    /// Parse `buffer` as `spec`, with the formats it imports from here.
    pub fn parse(&self, spec: &Spec, buffer: &Buffer, limits: Limits) -> Tree {
        let (found, _missing) = imports(spec, &self.specs);
        parse_with(spec, &found, buffer, limits)
    }
}
