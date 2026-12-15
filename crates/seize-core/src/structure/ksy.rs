//! A Kaitai Struct `.ksy` file read into a [`Spec`]: checked once, so the
//! parser meets no surprises. Every refusal names where it is
//! (`types.header.seq[2].type`).
//!
//! Keys beginning with `-` are the compiler's own and are skipped. A key
//! Kaitai has and seize does not handle yet is kept, so the field it is on
//! can show why it was not read; a key Kaitai does not have is refused.

use std::collections::BTreeMap;

use thiserror::Error;
use yaml_rust2::{Yaml, YamlLoader};

use super::kexpr::{self, Expr};
use crate::inspect::Endian;

/// Why a `.ksy` was refused, and where in it.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{}{message}", if path.is_empty() { String::new() } else { format!("{path}: ") })]
pub struct KsyError {
    pub path: String,
    pub message: String,
}

type Result<T> = std::result::Result<T, KsyError>;

fn refuse<T>(path: &str, message: impl Into<String>) -> Result<T> {
    Err(KsyError {
        path: path.to_owned(),
        message: message.into(),
    })
}

/// A whole format.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub id: String,
    pub title: Option<String>,
    /// `meta.file-extension`, lower case.
    pub extensions: Vec<String>,
    pub license: Option<String>,
    /// `meta.imports`: not followed yet.
    pub imports: Vec<String>,
    pub root: TypeSpec,
}

/// A type's `meta`: what its fields default to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub endian: Option<EndianSpec>,
    pub bit_endian: Option<Endian>,
    pub encoding: Option<String>,
}

/// `meta.endian`.
#[derive(Clone, Debug, PartialEq)]
pub enum EndianSpec {
    Fixed(Endian),
    /// `endian: {switch-on: ..., cases: ...}`: worked out as each struct
    /// of the type starts.
    Switch {
        on: Expr,
        cases: Vec<(Case, Endian)>,
    },
}

/// A type: the root, or one under `types`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeSpec {
    pub meta: Meta,
    pub doc: Option<String>,
    /// The ids of its `params`, in order.
    pub params: Vec<String>,
    pub seq: Vec<Attr>,
    pub instances: Vec<Instance>,
    pub types: Vec<(String, TypeSpec)>,
    pub enums: Vec<(String, EnumSpec)>,
}

impl TypeSpec {
    pub fn get_type(&self, name: &str) -> Option<&TypeSpec> {
        self.types.iter().find(|(n, _)| n == name).map(|(_, t)| t)
    }

    pub fn get_enum(&self, name: &str) -> Option<&EnumSpec> {
        self.enums.iter().find(|(n, _)| n == name).map(|(_, e)| e)
    }
}

/// An enum: numbers to names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnumSpec {
    pub values: BTreeMap<i128, EnumValue>,
}

impl EnumSpec {
    pub fn by_name(&self, name: &str) -> Option<i128> {
        self.values
            .iter()
            .find(|(_, v)| v.id == name)
            .map(|(&k, _)| k)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumValue {
    pub id: String,
    pub doc: Option<String>,
}

/// An entry under `instances`.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub id: String,
    pub doc: Option<String>,
    pub kind: InstanceKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InstanceKind {
    /// `value:`: worked out from other fields.
    Value {
        value: Expr,
        enum_ref: Option<String>,
        cond: Option<Expr>,
    },
    /// Read when first used: at `pos` in `io` (the struct's own stream by
    /// default), or where the struct ends.
    Parse {
        attr: Box<Attr>,
        pos: Option<Expr>,
        io: Option<Expr>,
    },
}

/// What an attribute reads as.
#[derive(Clone, Debug, PartialEq)]
pub enum TypeRef {
    /// No `type`: raw bytes.
    Bytes,
    Int {
        signed: bool,
        width: u8,
        endian: Option<Endian>,
    },
    Float {
        width: u8,
        endian: Option<Endian>,
    },
    /// `b1` to `b64`; `b1` reads as true or false.
    Bits {
        width: u8,
        endian: Option<Endian>,
    },
    Str,
    Strz,
    /// A type under `types` (possibly `outer::inner`), or an imported
    /// format's id; with the arguments for its params.
    User {
        name: String,
        args: Vec<Expr>,
    },
    Switch {
        on: Expr,
        cases: Vec<(Case, TypeRef)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Case {
    Value(Expr),
    /// `_`.
    Default,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Repeat {
    #[default]
    No,
    Expr(Expr),
    Eos,
    Until(Expr),
}

/// `valid:` written out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Valid {
    pub eq: Option<Expr>,
    pub min: Option<Expr>,
    pub max: Option<Expr>,
    pub any_of: Option<Vec<Expr>>,
    pub expr: Option<Expr>,
    /// `in-enum: true`: the value must be one the enum names.
    pub in_enum: bool,
}

/// An entry of `seq`.
#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub id: String,
    pub doc: Option<String>,
    pub ty: TypeRef,
    pub size: Option<Expr>,
    pub size_eos: bool,
    pub contents: Option<Vec<u8>>,
    pub enum_ref: Option<String>,
    pub cond: Option<Expr>,
    pub repeat: Repeat,
    pub encoding: Option<String>,
    pub terminator: Option<u8>,
    pub include: bool,
    pub consume: bool,
    pub eos_error: bool,
    pub pad_right: Option<u8>,
    pub valid: Option<Valid>,
    /// `process:`: how the bytes are decoded before they are read.
    pub process: Option<Process>,
    /// `parent:`: the struct a type read here takes as its `_parent`.
    pub parent: Option<Expr>,
}

/// What `process:` names: how a field's bytes are decoded before they are
/// read.
#[derive(Clone, Debug, PartialEq)]
pub enum Process {
    /// `zlib`: inflated.
    Zlib,
    /// `xor(key)`: each byte xored with an int key, or with a bytes key
    /// over and over.
    Xor(Expr),
    /// `rol(n)`: each byte's bits rotated left by n.
    Rol(Expr),
    /// `ror(n)`: each byte's bits rotated right by n.
    Ror(Expr),
    /// Any other name: a processor written for Kaitai's compiled parsers,
    /// which an interpreter cannot run.
    Other(String),
}

impl Process {
    /// Its name as written: `zlib`, `xor`.
    pub fn name(&self) -> &str {
        match self {
            Process::Zlib => "zlib",
            Process::Xor(_) => "xor",
            Process::Rol(_) => "rol",
            Process::Ror(_) => "ror",
            Process::Other(name) => name,
        }
    }
}

/// A `process:` value.
fn process(s: &str, path: &str) -> Result<Process> {
    let (name, args) = match s.find('(') {
        Some(open) => {
            let Some(inner) = s[open + 1..].trim_end().strip_suffix(')') else {
                return refuse(path, format!("'{s}': a '(' is not closed"));
            };
            let args = match kexpr::parse(&format!("[{inner}]")) {
                Ok(Expr::Array(args)) => args,
                Ok(_) => return refuse(path, format!("'{s}': the arguments are not a list")),
                Err(e) => return refuse(path, format!("'{s}': {e}")),
            };
            (s[..open].trim(), args)
        }
        None => (s.trim(), Vec::new()),
    };
    if !name.split('.').all(is_ident) {
        return refuse(path, format!("'{name}' is not a processor"));
    }
    let one = |args: Vec<Expr>| match <[Expr; 1]>::try_from(args) {
        Ok([arg]) => Ok(arg),
        Err(args) => refuse(
            path,
            format!("{name} takes 1 argument, but was given {}", args.len()),
        ),
    };
    Ok(match name {
        "zlib" if args.is_empty() => Process::Zlib,
        "zlib" => return refuse(path, "zlib takes no arguments"),
        "xor" => Process::Xor(one(args)?),
        "rol" => Process::Rol(one(args)?),
        "ror" => Process::Ror(one(args)?),
        _ => Process::Other(name.to_owned()),
    })
}

/// Read a `.ksy` document.
pub fn load(text: &str) -> Result<Spec> {
    let docs = match YamlLoader::load_from_str(text) {
        Ok(docs) => docs,
        Err(e) => return refuse("", format!("not YAML: {e}")),
    };
    let Some(doc) = docs.into_iter().next() else {
        return refuse("", "the file is empty");
    };
    let Yaml::Hash(top) = &doc else {
        return refuse("", "a .ksy is a map of keys");
    };
    let meta = top.get(&key("meta"));
    let Some(Yaml::Hash(meta_map)) = meta else {
        return refuse("meta", "a format needs meta with an id");
    };
    let id = match meta_map.get(&key("id")) {
        Some(Yaml::String(id)) if is_ident(id) => id.clone(),
        Some(other) => return refuse("meta.id", format!("'{}' is not an id", plain(other))),
        None => return refuse("meta.id", "a format needs an id"),
    };
    let title = opt_string(meta_map.get(&key("title")), "meta.title")?;
    let license = opt_string(meta_map.get(&key("license")), "meta.license")?;
    let extensions = match meta_map.get(&key("file-extension")) {
        None => vec![],
        Some(Yaml::String(s)) => vec![s.to_lowercase()],
        Some(Yaml::Array(items)) => items
            .iter()
            .map(|i| string(i, "meta.file-extension").map(|s| s.to_lowercase()))
            .collect::<Result<_>>()?,
        Some(_) => return refuse("meta.file-extension", "expected a name or a list"),
    };
    let imports = match meta_map.get(&key("imports")) {
        None => vec![],
        Some(Yaml::Array(items)) => items
            .iter()
            .map(|i| string(i, "meta.imports"))
            .collect::<Result<_>>()?,
        Some(_) => return refuse("meta.imports", "expected a list"),
    };
    let root = type_spec(&doc, "")?;
    Ok(Spec {
        id,
        title,
        extensions,
        license,
        imports,
        root,
    })
}

fn key(name: &str) -> Yaml {
    Yaml::String(name.to_owned())
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn join(path: &str, part: &str) -> String {
    if path.is_empty() {
        part.to_owned()
    } else {
        format!("{path}.{part}")
    }
}

/// A scalar as text, for messages.
fn plain(y: &Yaml) -> String {
    match y {
        Yaml::String(s) | Yaml::Real(s) => s.clone(),
        Yaml::Integer(n) => n.to_string(),
        Yaml::Boolean(b) => b.to_string(),
        Yaml::Null => "nothing".into(),
        Yaml::Array(_) => "a list".into(),
        Yaml::Hash(_) => "a map".into(),
        _ => "that".into(),
    }
}

fn string(y: &Yaml, path: &str) -> Result<String> {
    match y {
        Yaml::String(s) => Ok(s.clone()),
        Yaml::Integer(n) => Ok(n.to_string()),
        Yaml::Real(s) => Ok(s.clone()),
        other => refuse(path, format!("expected text, found {}", plain(other))),
    }
}

fn opt_string(y: Option<&Yaml>, path: &str) -> Result<Option<String>> {
    y.map(|y| string(y, path)).transpose()
}

fn boolean(y: &Yaml, path: &str) -> Result<bool> {
    match y {
        Yaml::Boolean(b) => Ok(*b),
        other => refuse(
            path,
            format!("expected true or false, found {}", plain(other)),
        ),
    }
}

/// A key that should be an integer: written as one, or as text the YAML
/// reader could not fit (`0xffffffffffffffff`).
fn integer(y: &Yaml, path: &str) -> Result<i128> {
    match y {
        Yaml::Integer(n) => Ok(*n as i128),
        // Past i64, the YAML reader takes digits for a float.
        Yaml::String(s) | Yaml::Real(s) => match kexpr::parse_int(s) {
            Some(n) => Ok(n),
            None => refuse(path, format!("'{s}' is not a number")),
        },
        other => refuse(path, format!("expected a number, found {}", plain(other))),
    }
}

fn byte(y: &Yaml, path: &str) -> Result<u8> {
    let n = integer(y, path)?;
    u8::try_from(n).or_else(|_| refuse(path, format!("{n} is not a byte (0 to 255)")))
}

/// An expression: written as a number, true or false, or text.
fn expr(y: &Yaml, path: &str) -> Result<Expr> {
    match y {
        Yaml::Integer(n) => Ok(Expr::Int(*n as i128)),
        Yaml::Boolean(b) => Ok(Expr::Bool(*b)),
        Yaml::String(s) | Yaml::Real(s) => {
            kexpr::parse(s).or_else(|e| refuse(path, format!("'{s}': {e}")))
        }
        other => refuse(
            path,
            format!("expected an expression, found {}", plain(other)),
        ),
    }
}

fn endian_word(s: &str) -> Option<Endian> {
    match s {
        "le" => Some(Endian::Little),
        "be" => Some(Endian::Big),
        _ => None,
    }
}

fn check_keys(map: &yaml_rust2::yaml::Hash, allowed: &[&str], path: &str) -> Result<()> {
    for k in map.keys() {
        let Yaml::String(k) = k else {
            return refuse(path, format!("'{}' is not a key here", plain(k)));
        };
        if !k.starts_with('-') && !allowed.contains(&k.as_str()) {
            return refuse(&join(path, k), "is not a key Kaitai has here");
        }
    }
    Ok(())
}

const TYPE_KEYS: &[&str] = &[
    "meta",
    "doc",
    "doc-ref",
    "params",
    "seq",
    "instances",
    "types",
    "enums",
    "to-string",
];

const META_KEYS: &[&str] = &[
    "id",
    "title",
    "application",
    "file-extension",
    "xref",
    "license",
    "ks-version",
    "ks-debug",
    "ks-opaque-types",
    "imports",
    "encoding",
    "endian",
    "bit-endian",
    "tags",
];

const ATTR_KEYS: &[&str] = &[
    "id",
    "doc",
    "doc-ref",
    "type",
    "size",
    "size-eos",
    "contents",
    "enum",
    "if",
    "repeat",
    "repeat-expr",
    "repeat-until",
    "encoding",
    "terminator",
    "include",
    "consume",
    "eos-error",
    "pad-right",
    "valid",
    "process",
    "parent",
];

fn type_spec(y: &Yaml, path: &str) -> Result<TypeSpec> {
    let Yaml::Hash(map) = y else {
        return refuse(path, "a type is a map of keys");
    };
    check_keys(map, TYPE_KEYS, path)?;
    let mut spec = TypeSpec {
        doc: opt_string(map.get(&key("doc")), &join(path, "doc"))?,
        ..TypeSpec::default()
    };
    if let Some(params) = map.get(&key("params")) {
        let p = join(path, "params");
        let Yaml::Array(items) = params else {
            return refuse(&p, "params is a list");
        };
        for (i, item) in items.iter().enumerate() {
            let ip = format!("{p}[{i}]");
            match item {
                Yaml::Hash(param) => match param.get(&key("id")) {
                    Some(id) => spec.params.push(string(id, &join(&ip, "id"))?),
                    None => return refuse(&ip, "a param needs an id"),
                },
                _ => return refuse(&ip, "a param is a map with an id"),
            }
        }
    }
    if let Some(meta) = map.get(&key("meta")) {
        let meta_path = join(path, "meta");
        let Yaml::Hash(meta) = meta else {
            return refuse(&meta_path, "meta is a map of keys");
        };
        check_keys(meta, META_KEYS, &meta_path)?;
        spec.meta.encoding = opt_string(meta.get(&key("encoding")), &join(&meta_path, "encoding"))?;
        spec.meta.endian = match meta.get(&key("endian")) {
            None => None,
            Some(Yaml::String(s)) => match endian_word(s) {
                Some(e) => Some(EndianSpec::Fixed(e)),
                None => {
                    return refuse(
                        &join(&meta_path, "endian"),
                        format!("'{s}' is not le or be"),
                    )
                }
            },
            Some(Yaml::Hash(switch)) => {
                let p = join(&meta_path, "endian");
                check_keys(switch, &["switch-on", "cases"], &p)?;
                let on = match switch.get(&key("switch-on")) {
                    Some(on) => expr(on, &join(&p, "switch-on"))?,
                    None => return refuse(&p, "a switch needs switch-on"),
                };
                let Some(Yaml::Hash(cases_map)) = switch.get(&key("cases")) else {
                    return refuse(&join(&p, "cases"), "a switch needs cases");
                };
                let mut cases = Vec::new();
                for (k, v) in cases_map {
                    let cp = join(&p, "cases");
                    let case = match k {
                        Yaml::String(s) if s == "_" => Case::Default,
                        k => Case::Value(expr(k, &cp)?),
                    };
                    let word = string(v, &cp)?;
                    let Some(e) = endian_word(&word) else {
                        return refuse(&cp, format!("'{word}' is not le or be"));
                    };
                    cases.push((case, e));
                }
                Some(EndianSpec::Switch { on, cases })
            }
            Some(other) => {
                return refuse(
                    &join(&meta_path, "endian"),
                    format!("'{}' is not le or be", plain(other)),
                )
            }
        };
        spec.meta.bit_endian = match meta.get(&key("bit-endian")) {
            None => None,
            Some(y) => {
                let p = join(&meta_path, "bit-endian");
                let s = string(y, &p)?;
                match endian_word(&s) {
                    Some(e) => Some(e),
                    None => return refuse(&p, format!("'{s}' is not le or be")),
                }
            }
        };
    }
    if let Some(types) = map.get(&key("types")) {
        let p = join(path, "types");
        let Yaml::Hash(types) = types else {
            return refuse(&p, "types is a map of names to types");
        };
        for (name, t) in types {
            let name = string(name, &p)?;
            if !is_ident(&name) {
                return refuse(&p, format!("'{name}' is not a type name"));
            }
            let t = type_spec(t, &join(&p, &name))?;
            spec.types.push((name, t));
        }
    }
    if let Some(enums) = map.get(&key("enums")) {
        let p = join(path, "enums");
        let Yaml::Hash(enums) = enums else {
            return refuse(&p, "enums is a map of names to enums");
        };
        for (name, e) in enums {
            let name = string(name, &p)?;
            let e = enum_spec(e, &join(&p, &name))?;
            spec.enums.push((name, e));
        }
    }
    if let Some(seq) = map.get(&key("seq")) {
        let p = join(path, "seq");
        let Yaml::Array(items) = seq else {
            return refuse(&p, "seq is a list of fields");
        };
        for (i, item) in items.iter().enumerate() {
            spec.seq.push(attr(item, &format!("{p}[{i}]"), i)?);
        }
    }
    if let Some(instances) = map.get(&key("instances")) {
        let p = join(path, "instances");
        let Yaml::Hash(instances) = instances else {
            return refuse(&p, "instances is a map of names to fields");
        };
        for (name, item) in instances {
            let name = string(name, &p)?;
            spec.instances
                .push(instance(&name, item, &join(&p, &name))?);
        }
    }
    Ok(spec)
}

fn enum_spec(y: &Yaml, path: &str) -> Result<EnumSpec> {
    let Yaml::Hash(map) = y else {
        return refuse(path, "an enum is a map of numbers to names");
    };
    let mut spec = EnumSpec::default();
    for (k, v) in map {
        let n = integer(k, path)?;
        let p = format!("{path}[{n}]");
        let value = match v {
            Yaml::Hash(fields) => EnumValue {
                id: match fields.get(&key("id")) {
                    Some(id) => string(id, &join(&p, "id"))?,
                    None => return refuse(&p, "needs an id"),
                },
                doc: opt_string(fields.get(&key("doc")), &join(&p, "doc"))?,
            },
            other => EnumValue {
                id: match other {
                    Yaml::Boolean(b) => b.to_string(),
                    other => string(other, &p)?,
                },
                doc: None,
            },
        };
        spec.values.insert(n, value);
    }
    Ok(spec)
}

fn instance(name: &str, y: &Yaml, path: &str) -> Result<Instance> {
    let Yaml::Hash(map) = y else {
        return refuse(path, "an instance is a map of keys");
    };
    let doc = opt_string(map.get(&key("doc")), &join(path, "doc"))?;
    let kind = match map.get(&key("value")) {
        Some(value) => {
            // `type` here is a cast; values carry their own type.
            let allowed = ["value", "doc", "doc-ref", "enum", "if", "type"];
            check_keys(map, &allowed, path)?;
            InstanceKind::Value {
                value: expr(value, &join(path, "value"))?,
                enum_ref: opt_string(map.get(&key("enum")), &join(path, "enum"))?,
                cond: map
                    .get(&key("if"))
                    .map(|c| expr(c, &join(path, "if")))
                    .transpose()?,
            }
        }
        None => {
            let mut attr = attr_with(y, path, 0, &["pos", "io"])?;
            attr.id = name.to_owned();
            InstanceKind::Parse {
                attr: Box::new(attr),
                pos: map
                    .get(&key("pos"))
                    .map(|e| expr(e, &join(path, "pos")))
                    .transpose()?,
                io: map
                    .get(&key("io"))
                    .map(|e| expr(e, &join(path, "io")))
                    .transpose()?,
            }
        }
    };
    Ok(Instance {
        id: name.to_owned(),
        doc,
        kind,
    })
}

/// A type name as written after `type:`.
pub fn type_ref(s: &str, path: &str) -> Result<TypeRef> {
    let (base, endian) = match s.len().checked_sub(2).map(|n| s.split_at(n)) {
        Some((base, tail)) if !base.is_empty() && endian_word(tail).is_some() => {
            (base, endian_word(tail))
        }
        _ => (s, None),
    };
    let number = |digits: &str| digits.parse::<u8>().ok();
    let mut chars = base.chars();
    let first = chars.next();
    let rest = chars.as_str();
    match (first, number(rest)) {
        (Some('u' | 's'), Some(w)) if [1, 2, 4, 8].contains(&w) => {
            return Ok(TypeRef::Int {
                signed: first == Some('s'),
                width: w,
                endian,
            })
        }
        (Some('f'), Some(w)) if [4, 8].contains(&w) => {
            return Ok(TypeRef::Float { width: w, endian })
        }
        (Some('b'), Some(w)) if (1..=64).contains(&w) => {
            return Ok(TypeRef::Bits { width: w, endian })
        }
        (Some('u' | 's' | 'f' | 'b'), Some(_)) => {
            return refuse(path, format!("'{s}' is not a size Kaitai has"))
        }
        _ => {}
    }
    match s {
        "str" => return Ok(TypeRef::Str),
        "strz" => return Ok(TypeRef::Strz),
        _ => {}
    }
    if let Some(open) = s.find('(') {
        let name = s[..open].trim();
        let Some(inner) = s[open + 1..].trim_end().strip_suffix(')') else {
            return refuse(path, format!("'{s}': a '(' is not closed"));
        };
        if !name.split("::").all(is_ident) {
            return refuse(path, format!("'{name}' is not a type"));
        }
        let args = match kexpr::parse(&format!("[{inner}]")) {
            Ok(Expr::Array(args)) => args,
            Ok(_) => return refuse(path, format!("'{s}': the arguments are not a list")),
            Err(e) => return refuse(path, format!("'{s}': {e}")),
        };
        return Ok(TypeRef::User {
            name: name.to_owned(),
            args,
        });
    }
    if s.split("::").all(is_ident) {
        return Ok(TypeRef::User {
            name: s.to_owned(),
            args: Vec::new(),
        });
    }
    refuse(path, format!("'{s}' is not a type"))
}

fn attr(y: &Yaml, path: &str, index: usize) -> Result<Attr> {
    attr_with(y, path, index, &[])
}

/// An attribute, allowing `extra` keys besides a seq field's.
fn attr_with(y: &Yaml, path: &str, index: usize, extra: &[&str]) -> Result<Attr> {
    let Yaml::Hash(map) = y else {
        return refuse(path, "a field is a map of keys");
    };
    let mut allowed = ATTR_KEYS.to_vec();
    allowed.extend_from_slice(extra);
    check_keys(map, &allowed, path)?;
    let get = |k: &str| map.get(&key(k));
    let at = |k: &str| join(path, k);
    let id = match get("id") {
        Some(id) => {
            let id = string(id, &at("id"))?;
            if !is_ident(&id) {
                return refuse(&at("id"), format!("'{id}' is not an id"));
            }
            id
        }
        None => format!("_unnamed{index}"),
    };
    let ty = match get("type") {
        None => TypeRef::Bytes,
        Some(Yaml::String(s)) => type_ref(s, &at("type"))?,
        Some(Yaml::Hash(switch)) => {
            let p = at("type");
            check_keys(switch, &["switch-on", "cases"], &p)?;
            let on = match switch.get(&key("switch-on")) {
                Some(on) => expr(on, &join(&p, "switch-on"))?,
                None => return refuse(&p, "a switch needs switch-on"),
            };
            let Some(Yaml::Hash(cases_map)) = switch.get(&key("cases")) else {
                return refuse(&join(&p, "cases"), "a switch needs cases");
            };
            let mut cases = Vec::new();
            for (k, v) in cases_map {
                let cp = join(&p, "cases");
                let case = match k {
                    Yaml::String(s) if s == "_" => Case::Default,
                    k => Case::Value(expr(k, &cp)?),
                };
                let target = string(v, &cp)?;
                cases.push((case, type_ref(&target, &cp)?));
            }
            TypeRef::Switch { on, cases }
        }
        Some(other) => return refuse(&at("type"), format!("'{}' is not a type", plain(other))),
    };
    let contents = match get("contents") {
        None => None,
        Some(Yaml::String(s)) => Some(s.as_bytes().to_vec()),
        Some(Yaml::Array(items)) => {
            let mut bytes = Vec::new();
            for item in items {
                match item {
                    Yaml::String(s) => bytes.extend_from_slice(s.as_bytes()),
                    other => bytes.push(byte(other, &at("contents"))?),
                }
            }
            Some(bytes)
        }
        Some(other) => Some(vec![byte(other, &at("contents"))?]),
    };
    let repeat = match get("repeat") {
        None => Repeat::No,
        Some(y) => match string(y, &at("repeat"))?.as_str() {
            "expr" => match get("repeat-expr") {
                Some(e) => Repeat::Expr(expr(e, &at("repeat-expr"))?),
                None => return refuse(&at("repeat"), "repeat: expr needs repeat-expr"),
            },
            "eos" => Repeat::Eos,
            "until" => match get("repeat-until") {
                Some(e) => Repeat::Until(expr(e, &at("repeat-until"))?),
                None => return refuse(&at("repeat"), "repeat: until needs repeat-until"),
            },
            other => {
                return refuse(
                    &at("repeat"),
                    format!("'{other}' is not expr, eos or until"),
                )
            }
        },
    };
    let valid = match get("valid") {
        None => None,
        Some(Yaml::Hash(v)) => {
            let p = at("valid");
            check_keys(v, &["eq", "min", "max", "any-of", "expr", "in-enum"], &p)?;
            let one = |k: &str| v.get(&key(k)).map(|e| expr(e, &join(&p, k))).transpose();
            Some(Valid {
                eq: one("eq")?,
                min: one("min")?,
                max: one("max")?,
                any_of: match v.get(&key("any-of")) {
                    None => None,
                    Some(Yaml::Array(items)) => Some(
                        items
                            .iter()
                            .map(|i| expr(i, &join(&p, "any-of")))
                            .collect::<Result<_>>()?,
                    ),
                    Some(_) => return refuse(&join(&p, "any-of"), "expected a list"),
                },
                expr: one("expr")?,
                in_enum: match v.get(&key("in-enum")) {
                    Some(b) => boolean(b, &join(&p, "in-enum"))?,
                    None => false,
                },
            })
        }
        Some(e) => Some(Valid {
            eq: Some(expr(e, &at("valid"))?),
            ..Valid::default()
        }),
    };
    let size = get("size").map(|s| expr(s, &at("size"))).transpose()?;
    let size_eos = get("size-eos")
        .map(|b| boolean(b, &at("size-eos")))
        .transpose()?
        .unwrap_or(false);
    if size.is_some() && size_eos {
        return refuse(path, "size and size-eos cannot both be given");
    }
    let terminator = get("terminator")
        .map(|t| byte(t, &at("terminator")))
        .transpose()?;
    let flag = |k: &str, default: bool| {
        get(k)
            .map(|b| boolean(b, &at(k)))
            .transpose()
            .map(|b| b.unwrap_or(default))
    };
    let attr = Attr {
        id,
        doc: opt_string(get("doc"), &at("doc"))?,
        size,
        size_eos,
        contents,
        enum_ref: opt_string(get("enum"), &at("enum"))?,
        cond: get("if").map(|c| expr(c, &at("if"))).transpose()?,
        repeat,
        encoding: opt_string(get("encoding"), &at("encoding"))?,
        terminator,
        include: flag("include", false)?,
        consume: flag("consume", true)?,
        eos_error: flag("eos-error", true)?,
        pad_right: get("pad-right")
            .map(|t| byte(t, &at("pad-right")))
            .transpose()?,
        valid,
        parent: get("parent").map(|e| expr(e, &at("parent"))).transpose()?,
        process: opt_string(get("process"), &at("process"))?
            .map(|p| process(&p, &at("process")))
            .transpose()?,
        ty,
    };
    check_attr(&attr, path)?;
    Ok(attr)
}

/// What Kaitai's compiler would refuse in one attribute.
fn check_attr(a: &Attr, path: &str) -> Result<()> {
    let sized = a.size.is_some() || a.size_eos;
    match &a.ty {
        TypeRef::Int { .. } | TypeRef::Float { .. } | TypeRef::Bits { .. } if sized => {
            refuse(path, "a number has its own size: drop size")
        }
        TypeRef::Str if !sized && a.terminator.is_none() => refuse(
            path,
            "a str needs size, size-eos or terminator (or use strz)",
        ),
        TypeRef::Bytes if !sized && a.terminator.is_none() && a.contents.is_none() => refuse(
            path,
            "raw bytes need size, size-eos, terminator or contents",
        ),
        _ if a.contents.is_some() && a.ty != TypeRef::Bytes => {
            refuse(path, "contents cannot have a type")
        }
        _ if a.process.is_some() && !sized && a.terminator.is_none() => {
            refuse(path, "process needs size, size-eos or terminator")
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names() {
        let t = |s| type_ref(s, "t").unwrap();
        assert_eq!(
            t("u4le"),
            TypeRef::Int {
                signed: false,
                width: 4,
                endian: Some(Endian::Little)
            }
        );
        assert_eq!(
            t("s1"),
            TypeRef::Int {
                signed: true,
                width: 1,
                endian: None
            }
        );
        assert_eq!(
            t("b12be"),
            TypeRef::Bits {
                width: 12,
                endian: Some(Endian::Big)
            }
        );
        assert_eq!(
            t("f8"),
            TypeRef::Float {
                width: 8,
                endian: None
            }
        );
        assert_eq!(t("strz"), TypeRef::Strz);
        let user = |name: &str, args: Vec<Expr>| TypeRef::User {
            name: name.into(),
            args,
        };
        assert_eq!(t("outer::inner"), user("outer::inner", vec![]));
        assert_eq!(
            t("blob(4, a.b)"),
            user(
                "blob",
                vec![
                    Expr::Int(4),
                    Expr::Member(Box::new(Expr::Name("a".into())), "b".into())
                ]
            )
        );
        // A type of our own that happens to end in le.
        assert_eq!(t("table"), user("table", vec![]));
        assert!(type_ref("blob(4", "t").is_err());
        assert!(type_ref("u3", "t").is_err());
        assert!(type_ref("b65", "t").is_err());
        assert!(type_ref("Bad", "t").is_err());
    }

    #[test]
    fn errors_name_their_place() {
        let e = load("meta:\n  id: x\nseq:\n  - id: a\n    type: u9\n").unwrap_err();
        assert_eq!(e.to_string(), "seq[0].type: 'u9' is not a size Kaitai has");
        let e = load("meta:\n  id: x\nseq:\n  - id: a\n    typo: u1\n").unwrap_err();
        assert_eq!(e.path, "seq[0].typo");
        let e = load("seq: []").unwrap_err();
        assert_eq!(e.path, "meta");
        let e = load("meta: {id: x}\nseq:\n  - id: s\n    type: str\n").unwrap_err();
        assert!(e.message.contains("needs size"), "{e}");
    }
}
