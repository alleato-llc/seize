//! The interpreter: a [`Spec`] walked over a [`Buffer`] into a [`Tree`].
//!
//! Kaitai's generated parsers throw at the first thing that goes wrong;
//! a viewer should show as much as it can. So a field that cannot be read
//! keeps a `problem` saying why, and reading stops only as far up as it
//! must: a type read from a sized window (`size:`) stops inside that
//! window and the type around it carries on after it, because where the
//! window ends is known. Without a size, nothing after the failure has a
//! known place, so the types around it stop too.
//!
//! Costs are bounded whatever the file: [`Limits`] caps the fields made,
//! how deep types nest, and how far a terminator is looked for. Raw bytes
//! are kept as a range and a few bytes to show, never copied whole.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use super::kexpr::{Binary, Expr, Unary};
use super::ksy::{
    Attr, Case, EndianSpec, EnumSpec, InstanceKind, Repeat, Spec, TypeRef, TypeSpec, Valid,
};
use super::tree::{Node, Tree, Value, SHOWN};
use crate::inspect::Endian;
use crate::Buffer;

/// What one parse may cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Fields made, arrays' items included.
    pub fields: usize,
    /// Types inside types.
    pub depth: usize,
    /// Bytes looked through for one terminator.
    pub scan: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            fields: 100_000,
            depth: 64,
            scan: 1 << 20,
        }
    }
}

/// The most bytes of one field an expression may use.
pub const EXPR_BYTES: u64 = 1 << 20;

/// The most bytes of one string decoded.
pub const STR_KEEP: u64 = 4096;

/// A stream: a window of the buffer, and where reading is in it. `bits`
/// is where a run of bit fields has got to, counted in bits from the
/// start of the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Io {
    start: u64,
    end: u64,
    pos: u64,
    bits: Option<u64>,
}

impl Io {
    fn left(&self) -> u64 {
        self.end.saturating_sub(self.pos)
    }
}

/// Why reading stopped.
enum Stop {
    /// Something could not be read; it says why on its field.
    Failed,
    /// A limit was reached; the tree says so.
    Capped,
}

/// A value in an expression.
#[derive(Clone, Debug, PartialEq)]
enum Val {
    Int(i128),
    Float(f64),
    Bool(bool),
    Str(String),
    Bytes(Vec<u8>),
    Array(Vec<Val>),
    Struct(usize),
    Enum(i128, Option<String>),
    Io(Io),
}

/// A type: which format it is in (0 is the one being read, then its
/// imports), and its path of names from that format's root.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TyPath {
    spec: usize,
    path: Vec<String>,
}

/// What is known of a struct as it is read and after.
#[derive(Clone, Debug)]
struct Frame {
    ty: TyPath,
    /// The stream it is read from.
    io: Io,
    /// Its byte order, once worked out.
    endian: Option<Endian>,
    /// Its params' values, by id.
    params: Vec<(String, Val)>,
    /// Its seq has been read (or reading it stopped).
    done: bool,
}

/// Where an expression is evaluated: in which struct (and its type), at
/// which place in its stream, at which item of a repeat.
#[derive(Clone)]
struct Scope {
    node: usize,
    ty: TyPath,
    io: Io,
    index: Option<i128>,
    it: Option<Val>,
}

/// What a switch with no matching case reads, given a size: raw bytes.
static RAW: TypeRef = TypeRef::Bytes;

/// Parse `buffer` as `spec`, with no imports, within the default
/// [`Limits`].
pub fn parse(spec: &Spec, buffer: &Buffer) -> Tree {
    parse_with(spec, &[], buffer, Limits::default())
}

/// Parse `buffer` as `spec`, with the formats it imports, within `limits`.
pub fn parse_with(spec: &Spec, imports: &[&Spec], buffer: &Buffer, limits: Limits) -> Tree {
    let mut specs = vec![spec];
    specs.extend_from_slice(imports);
    let mut parser = Parser {
        specs,
        buffer,
        limits,
        nodes: Vec::new(),
        info: Vec::new(),
        cache: HashMap::new(),
        busy: HashSet::new(),
        pending: VecDeque::new(),
        stopped: None,
    };
    let mut io = Io {
        start: 0,
        end: buffer.len(),
        pos: 0,
        bits: None,
    };
    let root = Node {
        name: spec.id.clone(),
        ty: spec.id.clone(),
        range: 0..0,
        bits: None,
        value: Value::Struct,
        doc: spec.root.doc.clone(),
        problem: None,
        parent: None,
        children: Vec::new(),
        depth: 0,
    };
    if let Ok(root) = parser.push(root) {
        let ty = TyPath {
            spec: 0,
            path: Vec::new(),
        };
        let _ = parser.fill(root, ty, &mut io, Vec::new());
        parser.instances();
    }
    Tree::new(spec.id.clone(), parser.nodes, parser.stopped)
}

struct Parser<'a> {
    /// The format being read, then the formats it imports.
    specs: Vec<&'a Spec>,
    buffer: &'a Buffer,
    limits: Limits,
    nodes: Vec<Node>,
    /// For each struct, its [`Frame`].
    info: Vec<Option<Frame>>,
    /// Instances worked out so far, by struct and name.
    cache: HashMap<(usize, String), Result<Option<Val>, String>>,
    /// Instances being worked out: a second visit is a loop.
    busy: HashSet<(usize, String)>,
    /// Structs whose instances are still to be shown. Kaitai reads
    /// instances only when asked, so they may use fields read after the
    /// struct; they are shown once everything else is read.
    pending: VecDeque<usize>,
    stopped: Option<String>,
}

fn eof(need: u64, left: u64) -> String {
    let unit = if need == 1 { "byte" } else { "bytes" };
    format!("needs {need} {unit}, but only {left} left")
}

fn hex(bytes: &[u8]) -> String {
    let shown: Vec<String> = bytes
        .iter()
        .take(SHOWN)
        .map(|b| format!("{b:02x}"))
        .collect();
    let more = if bytes.len() > SHOWN { " …" } else { "" };
    format!("{}{more}", shown.join(" "))
}

fn endian_suffix(e: Endian) -> &'static str {
    match e {
        Endian::Little => "le",
        Endian::Big => "be",
    }
}

/// A type as the tree names it.
fn type_text(t: &TypeRef) -> String {
    match t {
        TypeRef::Bytes => "bytes".into(),
        TypeRef::Int {
            signed,
            width,
            endian,
        } => format!(
            "{}{width}{}",
            if *signed { 's' } else { 'u' },
            endian.map(endian_suffix).unwrap_or("")
        ),
        TypeRef::Float { width, endian } => {
            format!("f{width}{}", endian.map(endian_suffix).unwrap_or(""))
        }
        TypeRef::Bits { width, endian } => {
            format!("b{width}{}", endian.map(endian_suffix).unwrap_or(""))
        }
        TypeRef::Str => "str".into(),
        TypeRef::Strz => "strz".into(),
        TypeRef::User { name, .. } => name.clone(),
        TypeRef::Switch { .. } => "switch".into(),
    }
}

impl<'a> Parser<'a> {
    fn push(&mut self, node: Node) -> Result<usize, Stop> {
        if self.nodes.len() >= self.limits.fields {
            let fields = self.limits.fields;
            self.stopped
                .get_or_insert_with(|| format!("stopped after {fields} fields"));
            return Err(Stop::Capped);
        }
        let index = self.nodes.len();
        if let Some(parent) = node.parent {
            self.nodes[parent].children.push(index);
        }
        self.nodes.push(node);
        self.info.push(None);
        Ok(index)
    }

    /// Push `node` with `problem`, and stop.
    fn fail<T>(&mut self, mut node: Node, problem: impl Into<String>) -> Result<T, Stop> {
        node.problem = Some(problem.into());
        self.push(node)?;
        Err(Stop::Failed)
    }

    fn blank(&self, name: String, ty: String, at: u64, parent: usize, doc: Option<String>) -> Node {
        Node {
            name,
            ty,
            range: at..at,
            bits: None,
            value: Value::Missing,
            doc,
            problem: None,
            parent: Some(parent),
            children: Vec::new(),
            depth: self.nodes[parent].depth + 1,
        }
    }

    fn child(&self, index: usize, name: &str) -> Option<usize> {
        self.nodes[index]
            .children
            .iter()
            .copied()
            .find(|&c| self.nodes[c].name == name)
    }

    fn type_at(&self, ty: &TyPath) -> &'a TypeSpec {
        let mut t = &self.specs[ty.spec].root;
        for name in &ty.path {
            if let Some(inner) = t.get_type(name) {
                t = inner;
            }
        }
        t
    }

    /// The format a type name starts with, if it names one: its own id, or
    /// an import's.
    fn spec_named(&self, name: &str) -> Option<usize> {
        self.specs.iter().position(|s| s.id == name)
    }

    /// The type `name` as seen from the type `from`: its own types first,
    /// then each enclosing type's, then a format by id.
    fn resolve_type(&self, from: &TyPath, name: &str) -> Option<TyPath> {
        let parts: Vec<&str> = name.split("::").collect();
        let lexical = (0..=from.path.len()).rev().find_map(|k| {
            let base = TyPath {
                spec: from.spec,
                path: from.path[..k].to_vec(),
            };
            let mut t = self.type_at(&base);
            for part in &parts {
                t = t.get_type(part)?;
            }
            let mut path = base.path;
            path.extend(parts.iter().map(|p| p.to_string()));
            Some(TyPath {
                spec: from.spec,
                path,
            })
        });
        lexical.or_else(|| {
            let spec = self.spec_named(parts[0])?;
            let mut t = &self.specs[spec].root;
            for part in &parts[1..] {
                t = t.get_type(part)?;
            }
            Some(TyPath {
                spec,
                path: parts[1..].iter().map(|p| p.to_string()).collect(),
            })
        })
    }

    fn resolve_enum(&self, from: &TyPath, name: &str) -> Option<&'a EnumSpec> {
        let mut parts: Vec<&str> = name.split("::").collect();
        let last = parts.pop()?;
        let lexical = (0..=from.path.len()).rev().find_map(|k| {
            let base = TyPath {
                spec: from.spec,
                path: from.path[..k].to_vec(),
            };
            let mut t = self.type_at(&base);
            for part in &parts {
                t = t.get_type(part)?;
            }
            t.get_enum(last)
        });
        lexical.or_else(|| {
            let spec = self.spec_named(parts.first()?)?;
            let mut t = &self.specs[spec].root;
            for part in &parts[1..] {
                t = t.get_type(part)?;
            }
            t.get_enum(last)
        })
    }

    /// The bit order and encoding in force in a type: its own, else the
    /// nearest enclosing type's.
    fn meta(&self, ty: &TyPath) -> (Option<Endian>, Option<&'a str>) {
        let mut t = &self.specs[ty.spec].root;
        let mut bits = t.meta.bit_endian;
        let mut encoding = t.meta.encoding.as_deref();
        for name in &ty.path {
            let Some(inner) = t.get_type(name) else { break };
            t = inner;
            bits = t.meta.bit_endian.or(bits);
            encoding = t.meta.encoding.as_deref().or(encoding);
        }
        (bits, encoding)
    }

    /// The byte order a type declares, its own or an enclosing type's, and
    /// whether it is its own.
    fn declared_endian(&self, ty: &TyPath) -> Option<(&'a EndianSpec, bool)> {
        (0..=ty.path.len()).rev().find_map(|k| {
            let t = self.type_at(&TyPath {
                spec: ty.spec,
                path: ty.path[..k].to_vec(),
            });
            t.meta.endian.as_ref().map(|e| (e, k == ty.path.len()))
        })
    }

    fn scope_of(&self, node: usize) -> Scope {
        let (ty, mut io) = match &self.info[node] {
            Some(frame) => (frame.ty.clone(), frame.io),
            None => (
                TyPath {
                    spec: 0,
                    path: Vec::new(),
                },
                Io {
                    start: 0,
                    end: 0,
                    pos: 0,
                    bits: None,
                },
            ),
        };
        io.pos = self.nodes[node].range.end.max(io.start);
        Scope {
            node,
            ty,
            io,
            index: None,
            it: None,
        }
    }

    /// Read the type `ty` into the struct `index`, from `io`.
    fn fill(
        &mut self,
        index: usize,
        ty: TyPath,
        io: &mut Io,
        params: Vec<(String, Val)>,
    ) -> Result<(), Stop> {
        let spec = self.type_at(&ty);
        let parent_endian = self
            .parent_struct(index)
            .and_then(|p| self.info[p].as_ref())
            .and_then(|f| f.endian);
        let given = params.len();
        self.info[index] = Some(Frame {
            ty: ty.clone(),
            io: *io,
            endian: None,
            params,
            done: false,
        });
        let start = io.pos;
        self.nodes[index].range = start..start;
        let outcome = self.fill_seq(index, spec, &ty, io, given, parent_endian);
        self.nodes[index].range = start..io.pos.max(start);
        if let Some(frame) = &mut self.info[index] {
            frame.done = true;
        }
        outcome?;
        if !spec.instances.is_empty() {
            self.pending.push_back(index);
        }
        Ok(())
    }

    fn fill_seq(
        &mut self,
        index: usize,
        spec: &'a TypeSpec,
        ty: &TyPath,
        io: &mut Io,
        given: usize,
        parent_endian: Option<Endian>,
    ) -> Result<(), Stop> {
        let problem = |p: &mut Self, why: String| {
            p.nodes[index].problem = Some(why);
            Err(Stop::Failed)
        };
        if self.nodes[index].depth > self.limits.depth {
            let depth = self.limits.depth;
            return problem(self, format!("nested more than {depth} deep"));
        }
        if spec.params.len() != given {
            let want = spec.params.len();
            return problem(self, format!("takes {want} params, but was given {given}"));
        }
        let endian = match self.declared_endian(ty) {
            Some((EndianSpec::Fixed(e), _)) => Some(*e),
            Some((EndianSpec::Switch { on, cases }, true)) => {
                let scope = self.scope_of(index);
                match self.endian_switch(on, cases, &scope) {
                    Ok(e) => Some(e),
                    Err(e) => return problem(self, format!("endian: {e}")),
                }
            }
            // Worked out for an enclosing type: as the struct around this
            // one found it.
            Some((EndianSpec::Switch { .. }, false)) => parent_endian,
            None => None,
        };
        if let Some(frame) = &mut self.info[index] {
            frame.endian = endian;
        }
        for attr in &spec.seq {
            self.read_attr(attr, index, ty, io)?;
        }
        Ok(())
    }

    fn endian_switch(
        &mut self,
        on: &Expr,
        cases: &[(Case, Endian)],
        scope: &Scope,
    ) -> Result<Endian, String> {
        let value = self.eval(on, scope)?;
        let mut default = None;
        for (case, endian) in cases {
            match case {
                Case::Default => default = Some(*endian),
                Case::Value(e) => {
                    if equal(&value, &self.eval(e, scope)?) {
                        return Ok(*endian);
                    }
                }
            }
        }
        default.ok_or_else(|| format!("no case for {}", val_text(&value)))
    }

    /// Show the instances of the structs read, including those of structs
    /// read by instances.
    fn instances(&mut self) {
        while let Some(index) = self.pending.pop_front() {
            if self.show_instances(index).is_err() {
                return;
            }
        }
    }

    fn show_instances(&mut self, index: usize) -> Result<(), Stop> {
        let Some(frame) = &self.info[index] else {
            return Ok(());
        };
        let spec = self.type_at(&frame.ty.clone());
        for instance in &spec.instances {
            if self.stopped.is_some() {
                return Err(Stop::Capped);
            }
            if self.child(index, &instance.id).is_some() {
                continue;
            }
            let result = self.instance_value(index, &instance.id);
            // An instance read from the file makes its own field.
            if self.child(index, &instance.id).is_some() {
                continue;
            }
            let at = self.nodes[index].range.end;
            let ty = match &instance.kind {
                InstanceKind::Value { .. } => "value".into(),
                InstanceKind::Parse { attr, .. } => type_text(&attr.ty),
            };
            let mut node = self.blank(instance.id.clone(), ty, at, index, instance.doc.clone());
            match result {
                Ok(None) => continue,
                Ok(Some(v)) => node.value = to_value(&v),
                Err(e) => node.problem = Some(e),
            }
            self.push(node)?;
        }
        Ok(())
    }

    /// An instance of the struct `index`: `None` when its `if` is false.
    fn instance_value(&mut self, index: usize, name: &str) -> Result<Option<Val>, String> {
        let key = (index, name.to_owned());
        if let Some(found) = self.cache.get(&key) {
            return found.clone();
        }
        let Some(frame) = self.info[index].clone() else {
            return Err(format!("there is no field '{name}'"));
        };
        let spec = self.type_at(&frame.ty);
        let Some(instance) = spec.instances.iter().find(|i| i.id == name) else {
            return Err(format!("there is no field '{name}'"));
        };
        if !self.busy.insert(key.clone()) {
            return Err(format!("'{name}' depends on itself"));
        }
        let scope = self.scope_of(index);
        let result = match &instance.kind {
            InstanceKind::Value {
                value,
                enum_ref,
                cond,
            } => {
                let present = match cond {
                    Some(c) => self.eval_bool(c, &scope).map_err(|e| format!("if: {e}")),
                    None => Ok(true),
                };
                let result = match present {
                    Ok(true) => self.eval(value, &scope).map(Some),
                    Ok(false) => Ok(None),
                    Err(e) => Err(e),
                };
                match (result, enum_ref) {
                    (Ok(Some(Val::Int(n))), Some(e)) => match self.resolve_enum(&frame.ty, e) {
                        Some(spec) => Ok(Some(Val::Enum(
                            n,
                            spec.values.get(&n).map(|v| v.id.clone()),
                        ))),
                        None => Err(format!("there is no enum '{e}'")),
                    },
                    (result, _) => result,
                }
            }
            InstanceKind::Parse { attr, pos, io } => {
                self.read_instance(index, &frame, attr, pos.as_ref(), io.as_ref(), &scope)
            }
        };
        self.busy.remove(&key);
        self.cache.insert(key, result.clone());
        result
    }

    /// Read an instance from the file, as a field of the struct `index`.
    fn read_instance(
        &mut self,
        index: usize,
        frame: &Frame,
        attr: &'a Attr,
        pos: Option<&Expr>,
        io: Option<&Expr>,
        scope: &Scope,
    ) -> Result<Option<Val>, String> {
        if let Some(cond) = &attr.cond {
            if !self
                .eval_bool(cond, scope)
                .map_err(|e| format!("if: {e}"))?
            {
                return Ok(None);
            }
        }
        let mut stream = match io {
            Some(e) => match self.eval(e, scope).map_err(|e| format!("io: {e}"))? {
                Val::Io(io) => io,
                other => return Err(format!("io: needs a stream, not {}", kind(&other))),
            },
            None => frame.io,
        };
        match pos {
            Some(e) => {
                let p = self
                    .eval(e, scope)
                    .and_then(|v| int(&v))
                    .map_err(|e| format!("pos: {e}"))?;
                let size = stream.end - stream.start;
                let p = u64::try_from(p)
                    .ok()
                    .filter(|&p| p <= size)
                    .ok_or_else(|| format!("pos {p} is outside its stream of {size} bytes"))?;
                stream.pos = stream.start + p;
            }
            None if io.is_none() => stream.pos = self.nodes[index].range.end,
            None => {}
        }
        stream.bits = None;
        let before = self.nodes[index].children.len();
        let outcome = self.read_attr(attr, index, &frame.ty, &mut stream);
        let made = self.nodes[index].children[before..]
            .iter()
            .copied()
            .find(|&c| self.nodes[c].name == attr.id);
        match (outcome, made) {
            (Err(Stop::Capped), _) => Err("not read: the field limit was reached".into()),
            (Err(Stop::Failed), _) => Err(format!("'{}' could not be read", attr.id)),
            (Ok(()), None) => Ok(None),
            (Ok(()), Some(c)) => self.node_val(c).map(Some),
        }
    }

    fn read_attr(
        &mut self,
        attr: &'a Attr,
        sidx: usize,
        ty: &TyPath,
        io: &mut Io,
    ) -> Result<(), Stop> {
        let mut scope = Scope {
            node: sidx,
            ty: ty.clone(),
            io: *io,
            index: None,
            it: None,
        };
        if let Some(cond) = &attr.cond {
            match self.eval_bool(cond, &scope) {
                Ok(true) => {}
                Ok(false) => return Ok(()),
                Err(e) => {
                    let node = self.blank(
                        attr.id.clone(),
                        type_text(&attr.ty),
                        io.pos,
                        sidx,
                        attr.doc.clone(),
                    );
                    return self.fail(node, format!("if: {e}"));
                }
            }
        }
        if attr.repeat == Repeat::No {
            return self
                .read_one(attr, attr.id.clone(), sidx, &scope, io)
                .map(|_| ());
        }
        let mut array = self.blank(
            attr.id.clone(),
            format!("{}[]", type_text(&attr.ty)),
            io.pos,
            sidx,
            attr.doc.clone(),
        );
        array.value = Value::Array(0);
        let array = self.push(array)?;
        let start = io.pos;
        let outcome = self.repeat(attr, array, io, &mut scope);
        let count = self.nodes[array].children.len();
        self.nodes[array].range = start..io.pos.max(start);
        self.nodes[array].value = Value::Array(count);
        outcome
    }

    fn repeat(
        &mut self,
        attr: &'a Attr,
        array: usize,
        io: &mut Io,
        scope: &mut Scope,
    ) -> Result<(), Stop> {
        match &attr.repeat {
            Repeat::No => Ok(()),
            Repeat::Expr(e) => {
                let count = match self.eval(e, scope).and_then(|v| int(&v)) {
                    Ok(n) if n >= 0 => n,
                    Ok(n) => {
                        return self.stop_array(
                            array,
                            format!("repeat-expr is {n}: a count cannot be negative"),
                        )
                    }
                    Err(e) => return self.stop_array(array, format!("repeat-expr: {e}")),
                };
                for i in 0..count {
                    scope.index = Some(i);
                    scope.io = *io;
                    self.read_one(attr, format!("[{i}]"), array, scope, io)?;
                }
                Ok(())
            }
            Repeat::Eos => {
                let mut i = 0;
                while io.pos < io.end {
                    let before = (io.pos, io.bits);
                    scope.index = Some(i);
                    scope.io = *io;
                    self.read_one(attr, format!("[{i}]"), array, scope, io)?;
                    if (io.pos, io.bits) == before {
                        return self.stop_array(
                            array,
                            "an item read nothing, so repeating would never end".into(),
                        );
                    }
                    i += 1;
                }
                Ok(())
            }
            Repeat::Until(e) => {
                let mut i = 0;
                loop {
                    scope.index = Some(i);
                    scope.io = *io;
                    scope.it = None;
                    let item = self.read_one(attr, format!("[{i}]"), array, scope, io)?;
                    let it = match self.node_val(item) {
                        Ok(v) => v,
                        Err(e) => return self.stop_array(array, format!("repeat-until: {e}")),
                    };
                    scope.io = *io;
                    scope.it = Some(it);
                    match self.eval_bool(e, scope) {
                        Ok(true) => return Ok(()),
                        Ok(false) => {}
                        Err(e) => return self.stop_array(array, format!("repeat-until: {e}")),
                    }
                    i += 1;
                }
            }
        }
    }

    fn stop_array(&mut self, array: usize, why: String) -> Result<(), Stop> {
        self.nodes[array].problem = Some(why);
        Err(Stop::Failed)
    }

    /// Raw bytes at `at` as a field's value.
    fn raw(&self, at: u64, len: u64) -> Value {
        Value::Bytes {
            at: Some(at),
            len,
            head: self.buffer.slice(at..at + len.min(SHOWN as u64)),
        }
    }

    /// Read one field (or one item of a repeat) as `name` under `parent`;
    /// `scope` is the struct it belongs to.
    fn read_one(
        &mut self,
        attr: &'a Attr,
        name: String,
        parent: usize,
        scope: &Scope,
        io: &mut Io,
    ) -> Result<usize, Stop> {
        let mut node = self.blank(name, type_text(&attr.ty), io.pos, parent, attr.doc.clone());
        let tref: &'a TypeRef = match &attr.ty {
            TypeRef::Switch { on, cases } => match self.switch(on, cases, scope) {
                Ok(Some(t)) => t,
                Ok(None) if attr.size.is_some() || attr.size_eos => &RAW,
                // No case and no size: nothing is read, as in Kaitai.
                Ok(None) => return self.push(node),
                Err(e) => return self.fail(node, format!("switch-on: {e}")),
            },
            t => t,
        };
        node.ty = type_text(tref);
        let size = match (&attr.size, attr.size_eos, &attr.contents) {
            (Some(e), _, _) => match self.eval(e, scope).and_then(|v| int(&v)) {
                Ok(n) => match u64::try_from(n) {
                    Ok(n) => Some(n),
                    Err(_) => {
                        return self.fail(node, format!("size is {n}: a size cannot be negative"))
                    }
                },
                Err(e) => return self.fail(node, format!("size: {e}")),
            },
            (None, true, _) => Some(io.left()),
            (None, false, Some(c)) => Some(c.len() as u64),
            _ => None,
        };
        let index = match tref {
            TypeRef::Int {
                signed,
                width,
                endian,
            } => self.read_int(node, attr, scope, io, *signed, *width, *endian)?,
            TypeRef::Float { width, endian } => {
                self.read_float(node, scope, io, *width, *endian)?
            }
            TypeRef::Bits { width, endian } => {
                self.read_bits(node, attr, scope, io, *width, *endian)?
            }
            TypeRef::Bytes | TypeRef::Str | TypeRef::Strz => {
                self.read_bytes(node, attr, tref, size, scope, io)?
            }
            TypeRef::User { name, args } => {
                self.read_user(node, attr, name, args, size, scope, io)?
            }
            TypeRef::Switch { .. } => {
                self.read_opaque(node, size, io, "a switch inside a switch".into())?
            }
        };
        if let Some(valid) = &attr.valid {
            self.check_valid(index, valid, scope)?;
        }
        Ok(index)
    }

    /// The case `on` picks, or `None` when none does and there is no
    /// default.
    fn switch(
        &mut self,
        on: &Expr,
        cases: &'a [(Case, TypeRef)],
        scope: &Scope,
    ) -> Result<Option<&'a TypeRef>, String> {
        let value = self.eval(on, scope)?;
        let mut default = None;
        for (case, target) in cases {
            match case {
                Case::Default => default = Some(target),
                Case::Value(e) => {
                    if equal(&value, &self.eval(e, scope)?) {
                        return Ok(Some(target));
                    }
                }
            }
        }
        Ok(default)
    }

    /// Bytes not read as their type: kept raw, with `why`, when their size
    /// is known; otherwise reading stops.
    fn read_opaque(
        &mut self,
        mut node: Node,
        size: Option<u64>,
        io: &mut Io,
        why: String,
    ) -> Result<usize, Stop> {
        io.bits = None;
        match size {
            Some(n) if n <= io.left() => {
                let start = io.pos;
                node.range = start..start + n;
                node.value = self.raw(start, n);
                node.problem = Some(why);
                io.pos += n;
                self.push(node)
            }
            Some(n) => {
                node.range = io.pos..io.end;
                let left = io.left();
                self.fail(node, format!("{why}; and it {}", eof(n, left)))
            }
            None => self.fail(node, why),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn read_user(
        &mut self,
        mut node: Node,
        attr: &Attr,
        name: &str,
        args: &[Expr],
        size: Option<u64>,
        scope: &Scope,
        io: &mut Io,
    ) -> Result<usize, Stop> {
        if let Some(p) = &attr.process {
            return self.read_opaque(
                node,
                size,
                io,
                format!("not decoded: process '{p}' is not supported yet"),
            );
        }
        let Some(path) = self.resolve_type(&scope.ty, name) else {
            let imports = &self.specs[scope.ty.spec].imports;
            let mut why = format!("there is no type '{name}'");
            if !imports.is_empty() {
                why.push_str(&format!(
                    " (it may be in an import not found: {})",
                    imports.join(", ")
                ));
            }
            return self.read_opaque(node, size, io, why);
        };
        let target = self.type_at(&path);
        if args.len() != target.params.len() {
            let why = format!(
                "'{name}' takes {} params, but was given {}",
                target.params.len(),
                args.len()
            );
            return self.read_opaque(node, size, io, why);
        }
        let mut params = Vec::new();
        for (id, arg) in target.params.iter().zip(args) {
            match self.eval(arg, scope) {
                Ok(v) => params.push((id.clone(), v)),
                Err(e) => return self.fail(node, format!("param {id}: {e}")),
            }
        }
        node.value = Value::Struct;
        io.bits = None;
        match size {
            Some(n) if n > io.left() => {
                node.range = io.pos..io.end;
                let left = io.left();
                self.fail(node, eof(n, left))
            }
            Some(n) => {
                let index = self.push(node)?;
                let mut window = Io {
                    start: io.pos,
                    end: io.pos + n,
                    pos: io.pos,
                    bits: None,
                };
                io.pos += n;
                let outcome = self.fill(index, path, &mut window, params);
                self.nodes[index].range = window.start..window.end;
                match outcome {
                    Err(Stop::Capped) => Err(Stop::Capped),
                    _ => Ok(index),
                }
            }
            None => {
                let index = self.push(node)?;
                self.fill(index, path, io, params)?;
                Ok(index)
            }
        }
    }

    /// The byte order of a `width`-byte number in the struct `sidx`.
    fn byte_order(
        &self,
        width: u8,
        explicit: Option<Endian>,
        scope: &Scope,
    ) -> Result<Endian, String> {
        if width == 1 {
            return Ok(Endian::Little);
        }
        if let Some(e) = explicit {
            return Ok(e);
        }
        if let Some(e) = self.info[scope.node].as_ref().and_then(|f| f.endian) {
            return Ok(e);
        }
        match self.declared_endian(&scope.ty) {
            Some(_) => Err("the byte order could not be worked out".into()),
            None => Err("a number of more than one byte needs a byte order: write le or be after it, or set meta endian".into()),
        }
    }

    /// Take `n` whole bytes at the stream's place.
    fn take(&self, io: &mut Io, n: u64, node: &mut Node) -> Option<Vec<u8>> {
        io.bits = None;
        if n > io.left() {
            node.range = io.pos..io.end;
            node.problem = Some(eof(n, io.left()));
            return None;
        }
        let bytes = self.buffer.slice(io.pos..io.pos + n);
        node.range = io.pos..io.pos + n;
        io.pos += n;
        Some(bytes)
    }

    fn enumed(&self, value: i128, attr: &Attr, ty: &TyPath, node: &mut Node) -> Value {
        let Some(name) = &attr.enum_ref else {
            return Value::Int(value);
        };
        match self.resolve_enum(ty, name) {
            Some(spec) => Value::Enum {
                value,
                name: spec.values.get(&value).map(|v| v.id.clone()),
            },
            None => {
                node.problem = Some(format!("there is no enum '{name}'"));
                Value::Int(value)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn read_int(
        &mut self,
        mut node: Node,
        attr: &Attr,
        scope: &Scope,
        io: &mut Io,
        signed: bool,
        width: u8,
        endian: Option<Endian>,
    ) -> Result<usize, Stop> {
        let order = match self.byte_order(width, endian, scope) {
            Ok(e) => e,
            Err(why) => return self.fail(node, why),
        };
        let suffix = if width == 1 { "" } else { endian_suffix(order) };
        node.ty = format!("{}{width}{suffix}", if signed { 's' } else { 'u' });
        let Some(bytes) = self.take(io, width as u64, &mut node) else {
            self.push(node)?;
            return Err(Stop::Failed);
        };
        let raw = fold(&bytes, order);
        let value = if signed {
            sign_extend(raw, width as u32 * 8)
        } else {
            raw as i128
        };
        node.value = self.enumed(value, attr, &scope.ty, &mut node);
        self.push(node)
    }

    fn read_float(
        &mut self,
        mut node: Node,
        scope: &Scope,
        io: &mut Io,
        width: u8,
        endian: Option<Endian>,
    ) -> Result<usize, Stop> {
        let order = match self.byte_order(width, endian, scope) {
            Ok(e) => e,
            Err(why) => return self.fail(node, why),
        };
        node.ty = format!("f{width}{}", endian_suffix(order));
        let Some(bytes) = self.take(io, width as u64, &mut node) else {
            self.push(node)?;
            return Err(Stop::Failed);
        };
        let raw = fold(&bytes, order);
        node.value = Value::Float(if width == 4 {
            f32::from_bits(raw as u32) as f64
        } else {
            f64::from_bits(raw as u64)
        });
        self.push(node)
    }

    fn read_bits(
        &mut self,
        mut node: Node,
        attr: &Attr,
        scope: &Scope,
        io: &mut Io,
        width: u8,
        endian: Option<Endian>,
    ) -> Result<usize, Stop> {
        let order = endian.or(self.meta(&scope.ty).0).unwrap_or(Endian::Big);
        let first = io.bits.unwrap_or(io.pos * 8);
        let last = first + width as u64;
        if last > io.end * 8 {
            node.range = first / 8..io.end;
            let left = (io.end * 8).saturating_sub(first);
            let unit = if width == 1 { "bit" } else { "bits" };
            return self.fail(node, format!("needs {width} {unit}, but only {left} left"));
        }
        let from = first / 8;
        let bytes = self.buffer.slice(from..last.div_ceil(8));
        let mut value: u128 = 0;
        for k in 0..width as u64 {
            let bit = first + k;
            let byte = bytes[(bit / 8 - from) as usize];
            match order {
                Endian::Big => value = (value << 1) | ((byte >> (7 - bit % 8)) & 1) as u128,
                Endian::Little => value |= (((byte >> (bit % 8)) & 1) as u128) << k,
            }
        }
        io.bits = Some(last);
        io.pos = last.div_ceil(8);
        node.range = from..last.div_ceil(8);
        node.bits = Some(first..last);
        node.value = if width == 1 && attr.enum_ref.is_none() {
            Value::Bool(value == 1)
        } else {
            self.enumed(value as i128, attr, &scope.ty, &mut node)
        };
        self.push(node)
    }

    /// The node an expression names, for `_sizeof`.
    fn node_of(&self, e: &Expr, s: &Scope) -> Option<usize> {
        match e {
            Expr::Name(n) if n == "_root" => Some(0),
            Expr::Name(n) if n == "_parent" => self.parent_struct(s.node),
            Expr::Name(n) => self.child(s.node, n),
            Expr::Member(inner, n) => {
                let of = self.node_of(inner, s)?;
                match n.as_str() {
                    "_parent" => self.parent_struct(of),
                    "_root" => Some(0),
                    _ => self.child(of, n),
                }
            }
            _ => None,
        }
    }

    /// `_sizeof` of a node: the bytes it covers, or for a struct still
    /// being read, the size its type fixes.
    fn size_of(&self, index: usize) -> Result<Val, String> {
        match &self.info[index] {
            Some(frame) if !frame.done => static_size(self, &frame.ty, 0)
                .map(|n| Val::Int(n as i128))
                .ok_or_else(|| {
                    format!(
                        "the size of '{}' is not known until it is read",
                        self.nodes[index].name
                    )
                }),
            _ => {
                let r = &self.nodes[index].range;
                Ok(Val::Int((r.end - r.start) as i128))
            }
        }
    }

    /// Where `byte` first is in `range`.
    fn scan(&self, range: Range<u64>, byte: u8) -> Option<u64> {
        let mut at = range.start;
        for chunk in self.buffer.chunks(range) {
            if let Some(i) = memchr::memchr(byte, chunk) {
                return Some(at + i as u64);
            }
            at += chunk.len() as u64;
        }
        None
    }

    /// `range` without the `pad` bytes at its end (looking back at most
    /// [`Limits::scan`] bytes).
    fn strip_right(&self, range: Range<u64>, pad: u8) -> u64 {
        let from = range.end.saturating_sub(self.limits.scan).max(range.start);
        let tail = self.buffer.slice(from..range.end);
        let kept = tail.iter().rposition(|&b| b != pad).map_or(0, |i| i + 1);
        from + kept as u64
    }

    fn read_bytes(
        &mut self,
        mut node: Node,
        attr: &Attr,
        tref: &TypeRef,
        size: Option<u64>,
        scope: &Scope,
        io: &mut Io,
    ) -> Result<usize, Stop> {
        io.bits = None;
        let start = io.pos;
        let terminator = match tref {
            TypeRef::Strz => Some(attr.terminator.unwrap_or(0)),
            _ => attr.terminator,
        };
        let (value, end) = match size {
            Some(n) if n > io.left() => {
                node.range = start..io.end;
                let left = io.left();
                return self.fail(node, eof(n, left));
            }
            Some(n) => {
                let mut value = start..start + n;
                if let Some(pad) = attr.pad_right {
                    value.end = self.strip_right(value.clone(), pad);
                }
                if let Some(t) = terminator {
                    let within =
                        value.start..value.end.min(value.start.saturating_add(self.limits.scan));
                    if let Some(at) = self.scan(within, t) {
                        value.end = if attr.include { at + 1 } else { at };
                    }
                }
                (value, start + n)
            }
            None => {
                let Some(t) = terminator else {
                    return self.fail(node, "nothing says how long it is: no case of the switch matched, and it has no size");
                };
                let limit = io.end.min(start.saturating_add(self.limits.scan));
                match self.scan(start..limit, t) {
                    Some(at) => (
                        start..if attr.include { at + 1 } else { at },
                        if attr.consume { at + 1 } else { at },
                    ),
                    None if limit == io.end && !attr.eos_error => (start..io.end, io.end),
                    None if limit == io.end => {
                        node.range = start..io.end;
                        return self.fail(node, format!("no terminator 0x{t:02x} before the end"));
                    }
                    None => {
                        node.range = start..limit;
                        let scan = self.limits.scan;
                        return self.fail(
                            node,
                            format!("no terminator 0x{t:02x} in the first {scan} bytes"),
                        );
                    }
                }
            }
        };
        io.pos = end;
        node.range = start..end;
        let len = value.end - value.start;
        node.value = match tref {
            TypeRef::Str | TypeRef::Strz => {
                let bytes = self
                    .buffer
                    .slice(value.start..value.start + len.min(STR_KEEP));
                match attr.encoding.as_deref().or(self.meta(&scope.ty).1) {
                    None => {
                        node.problem =
                            Some("a str needs an encoding: set encoding on it or in meta".into());
                        self.raw(value.start, len)
                    }
                    Some(encoding) => match decode(&bytes, encoding) {
                        Ok(text) => Value::Str {
                            text,
                            whole: len <= STR_KEEP,
                        },
                        Err(why) => {
                            node.problem = Some(why);
                            self.raw(value.start, len)
                        }
                    },
                }
            }
            _ => self.raw(value.start, len),
        };
        if let Some(p) = &attr.process {
            node.problem
                .get_or_insert(format!("not decoded: process '{p}' is not supported yet"));
        }
        if let Some(expected) = &attr.contents {
            let found = self.buffer.slice(value.clone());
            if &found != expected {
                let why = format!("expected {}, found {}", hex(expected), hex(&found));
                return self.fail(node, why);
            }
        }
        self.push(node)
    }

    fn check_valid(&mut self, index: usize, valid: &Valid, scope: &Scope) -> Result<(), Stop> {
        let Ok(value) = self.node_val(index) else {
            return Ok(());
        };
        let mut scope = scope.clone();
        scope.it = Some(value.clone());
        let verdict = (|| -> Result<Option<String>, String> {
            if let Some(e) = &valid.eq {
                let want = self.eval(e, &scope)?;
                if !equal(&value, &want) {
                    return Ok(Some(format!("expected {}", val_text(&want))));
                }
            }
            if let Some(e) = &valid.min {
                let min = self.eval(e, &scope)?;
                if compare(&value, &min)? == Ordering::Less {
                    return Ok(Some(format!("below the least allowed, {}", val_text(&min))));
                }
            }
            if let Some(e) = &valid.max {
                let max = self.eval(e, &scope)?;
                if compare(&value, &max)? == Ordering::Greater {
                    return Ok(Some(format!("above the most allowed, {}", val_text(&max))));
                }
            }
            if let Some(options) = &valid.any_of {
                let mut any = false;
                for e in options {
                    any |= equal(&value, &self.eval(e, &scope)?);
                }
                if !any {
                    return Ok(Some("not one of the values allowed".into()));
                }
            }
            if valid.in_enum && matches!(value, Val::Enum(_, None)) {
                return Ok(Some("not a value its enum names".into()));
            }
            if let Some(e) = &valid.expr {
                if !self.eval_bool(e, &scope)? {
                    return Ok(Some("fails its valid expression".into()));
                }
            }
            Ok(None)
        })();
        let why = match verdict {
            Ok(None) => return Ok(()),
            Ok(Some(why)) => why,
            Err(e) => format!("valid: {e}"),
        };
        self.nodes[index].problem = Some(format!("not valid: {why}"));
        Err(Stop::Failed)
    }

    /// The struct a struct is inside, past any array.
    fn parent_struct(&self, index: usize) -> Option<usize> {
        let mut at = self.nodes[index].parent;
        while let Some(i) = at {
            if self.info[i].is_some() {
                return Some(i);
            }
            at = self.nodes[i].parent;
        }
        None
    }

    fn node_val(&self, index: usize) -> Result<Val, String> {
        let node = &self.nodes[index];
        Ok(match &node.value {
            Value::Int(n) => Val::Int(*n),
            Value::Float(f) => Val::Float(*f),
            Value::Bool(b) => Val::Bool(*b),
            Value::Str { text, whole: true } => Val::Str(text.clone()),
            Value::Str { whole: false, .. } => {
                return Err(format!(
                    "'{}' is too long to use in an expression",
                    node.name
                ))
            }
            Value::Bytes {
                at: Some(at), len, ..
            } => {
                if *len > EXPR_BYTES {
                    return Err(format!(
                        "'{}' is too long to use in an expression",
                        node.name
                    ));
                }
                Val::Bytes(self.buffer.slice(*at..at + len))
            }
            Value::Bytes { at: None, head, .. } => Val::Bytes(head.clone()),
            Value::Enum { value, name } => Val::Enum(*value, name.clone()),
            Value::Struct => Val::Struct(index),
            Value::Array(_) => Val::Array(
                node.children
                    .iter()
                    .map(|&c| self.node_val(c))
                    .collect::<Result<_, _>>()?,
            ),
            Value::Text(_) | Value::Missing => return Err(format!("'{}' has no value", node.name)),
        })
    }

    fn eval_bool(&mut self, e: &Expr, scope: &Scope) -> Result<bool, String> {
        truth(&self.eval(e, scope)?)
    }

    fn eval(&mut self, e: &Expr, s: &Scope) -> Result<Val, String> {
        Ok(match e {
            Expr::Int(n) => Val::Int(*n),
            Expr::Float(f) => Val::Float(*f),
            Expr::Str(text) => Val::Str(text.clone()),
            Expr::Bool(b) => Val::Bool(*b),
            Expr::Array(items) => Val::Array(
                items
                    .iter()
                    .map(|i| self.eval(i, s))
                    .collect::<Result<_, _>>()?,
            ),
            Expr::Name(name) => match name.as_str() {
                "_root" => Val::Struct(0),
                "_parent" => Val::Struct(
                    self.parent_struct(s.node)
                        .ok_or("the root has no _parent")?,
                ),
                "_io" => Val::Io(s.io),
                "_index" => Val::Int(s.index.ok_or("_index is only inside a repeat")?),
                "_" => {
                    s.it.clone()
                        .ok_or("_ is only inside repeat-until and valid")?
                }
                "_sizeof" => self.size_of(s.node)?,
                _ => self.member(Val::Struct(s.node), name)?,
            },
            Expr::EnumValue { path, value } => {
                let name = path.join("::");
                let spec = self
                    .resolve_enum(&s.ty, &name)
                    .ok_or_else(|| format!("there is no enum '{name}'"))?;
                let n = spec
                    .by_name(value)
                    .ok_or_else(|| format!("the enum '{name}' has no '{value}'"))?;
                Val::Enum(n, Some(value.clone()))
            }
            Expr::Unary(op, x) => unary(*op, self.eval(x, s)?)?,
            Expr::Binary(Binary::And, a, b) => {
                Val::Bool(self.eval_bool(a, s)? && self.eval_bool(b, s)?)
            }
            Expr::Binary(Binary::Or, a, b) => {
                Val::Bool(self.eval_bool(a, s)? || self.eval_bool(b, s)?)
            }
            Expr::Binary(op, a, b) => {
                let a = self.eval(a, s)?;
                let b = self.eval(b, s)?;
                binary(*op, a, b)?
            }
            Expr::Ternary(c, yes, no) => {
                if self.eval_bool(c, s)? {
                    self.eval(yes, s)?
                } else {
                    self.eval(no, s)?
                }
            }
            Expr::Member(x, name) if name == "_sizeof" => match self.node_of(x, s) {
                Some(n) => self.size_of(n)?,
                None => return Err("_sizeof needs a field".into()),
            },
            Expr::Member(x, name) => {
                let v = self.eval(x, s)?;
                self.member(v, name)?
            }
            Expr::Call(x, name, args) => {
                let v = self.eval(x, s)?;
                let args = args
                    .iter()
                    .map(|a| self.eval(a, s))
                    .collect::<Result<Vec<_>, _>>()?;
                method(v, name, &args)?
            }
            Expr::Index(x, i) => {
                let v = self.eval(x, s)?;
                let i = int(&self.eval(i, s)?)?;
                index(v, i)?
            }
        })
    }

    fn member(&mut self, v: Val, name: &str) -> Result<Val, String> {
        match v {
            Val::Struct(i) => match name {
                "_root" => Ok(Val::Struct(0)),
                "_parent" => self
                    .parent_struct(i)
                    .map(Val::Struct)
                    .ok_or_else(|| "the root has no _parent".into()),
                "_io" => Ok(Val::Io(self.scope_of(i).io)),
                _ => {
                    let Some(frame) = &self.info[i] else {
                        return Err(format!("there is no field '{name}'"));
                    };
                    let spec = self.type_at(&frame.ty);
                    // An instance's value, not the field that shows it.
                    let instance = spec.instances.iter().any(|inst| inst.id == name);
                    if !instance {
                        if let Some(c) = self.child(i, name) {
                            return self.node_val(c);
                        }
                    }
                    if let Some((_, v)) = frame.params.iter().find(|(id, _)| id == name) {
                        return Ok(v.clone());
                    }
                    if instance {
                        return match self.instance_value(i, name)? {
                            Some(v) => Ok(v),
                            None => Err(format!("'{name}' is not present (its if is false)")),
                        };
                    }
                    if spec.seq.iter().any(|a| a.id == name) {
                        Err(format!(
                            "'{name}' was not read: its if was false, or it comes later"
                        ))
                    } else {
                        Err(format!("there is no field '{name}'"))
                    }
                }
            },
            Val::Io(io) => match name {
                "size" => Ok(Val::Int((io.end - io.start) as i128)),
                "pos" => Ok(Val::Int((io.pos - io.start) as i128)),
                "eof" => Ok(Val::Bool(io.pos >= io.end)),
                _ => Err(format!("_io has no '{name}'")),
            },
            other => method(other, name, &[]),
        }
    }
}

/// The bytes a type always takes, if its fields fix them: numbers,
/// fixed sizes and counts, and types of such fields.
fn static_size(p: &Parser, ty: &TyPath, depth: usize) -> Option<u64> {
    if depth > 16 {
        return None;
    }
    let mut bits: u64 = 0;
    for attr in &p.type_at(ty).seq {
        let count = match &attr.repeat {
            Repeat::No => 1,
            Repeat::Expr(Expr::Int(n)) => u64::try_from(*n).ok()?,
            _ => return None,
        };
        let fixed = match &attr.size {
            Some(Expr::Int(n)) => Some(u64::try_from(*n).ok()?),
            Some(_) => return None,
            None => attr.contents.as_ref().map(|c| c.len() as u64),
        };
        let one = match &attr.ty {
            TypeRef::Bits { width, .. } => {
                bits += count * *width as u64;
                continue;
            }
            TypeRef::Int { width, .. } | TypeRef::Float { width, .. } => *width as u64,
            TypeRef::User { name, .. } => match fixed {
                Some(n) => n,
                None => static_size(p, &p.resolve_type(ty, name)?, depth + 1)?,
            },
            _ => fixed?,
        };
        // Present or not, a field of no bytes leaves the size as it is.
        if attr.cond.is_some() && count * one != 0 {
            return None;
        }
        bits = bits.div_ceil(8) * 8 + count * one * 8;
    }
    Some(bits.div_ceil(8))
}

/// Bytes as a number in `order`.
fn fold(bytes: &[u8], order: Endian) -> u128 {
    match order {
        Endian::Little => bytes.iter().rev().fold(0, |n, &b| (n << 8) | b as u128),
        Endian::Big => bytes.iter().fold(0, |n, &b| (n << 8) | b as u128),
    }
}

fn sign_extend(raw: u128, bits: u32) -> i128 {
    let shift = 128 - bits;
    ((raw << shift) as i128) >> shift
}

/// Text in `encoding`; refused for an encoding seize does not know.
fn decode(bytes: &[u8], encoding: &str) -> Result<String, String> {
    let name: String = encoding
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    let utf16 = |big: bool| {
        let units = bytes.as_chunks::<2>().0.iter().map(|&pair| {
            if big {
                u16::from_be_bytes(pair)
            } else {
                u16::from_le_bytes(pair)
            }
        });
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match name.as_str() {
        "UTF8" => Ok(String::from_utf8_lossy(bytes).into_owned()),
        "ASCII" | "USASCII" => Ok(bytes
            .iter()
            .map(|&b| {
                if b < 0x80 {
                    b as char
                } else {
                    char::REPLACEMENT_CHARACTER
                }
            })
            .collect()),
        "ISO88591" | "LATIN1" => Ok(bytes.iter().map(|&b| b as char).collect()),
        "UTF16LE" => Ok(utf16(false)),
        "UTF16BE" => Ok(utf16(true)),
        _ => Err(format!(
            "the encoding {encoding} is not supported yet; shown as bytes"
        )),
    }
}

/// A computed value as a field shows it.
fn to_value(v: &Val) -> Value {
    match v {
        Val::Int(n) => Value::Int(*n),
        Val::Float(f) => Value::Float(*f),
        Val::Bool(b) => Value::Bool(*b),
        Val::Str(text) => Value::Str {
            text: text.clone(),
            whole: true,
        },
        Val::Bytes(bytes) => Value::Bytes {
            at: None,
            len: bytes.len() as u64,
            head: bytes.clone(),
        },
        Val::Enum(value, name) => Value::Enum {
            value: *value,
            name: name.clone(),
        },
        other => Value::Text(val_text(other)),
    }
}

/// A value for a message.
fn val_text(v: &Val) -> String {
    match v {
        Val::Int(n) => super::tree::show_value(&Value::Int(*n)),
        Val::Float(f) => f.to_string(),
        Val::Bool(b) => b.to_string(),
        Val::Str(s) => format!("{s:?}"),
        Val::Bytes(b) => hex(b),
        Val::Enum(n, Some(name)) => format!("{name} ({n})"),
        Val::Enum(n, None) => n.to_string(),
        Val::Array(items) => {
            let shown: Vec<String> = items.iter().take(SHOWN).map(val_text).collect();
            let more = if items.len() > SHOWN { ", …" } else { "" };
            format!("[{}{more}]", shown.join(", "))
        }
        Val::Struct(_) => "a struct".into(),
        Val::Io(_) => "a stream".into(),
    }
}

fn kind(v: &Val) -> &'static str {
    match v {
        Val::Int(_) => "a number",
        Val::Float(_) => "a float",
        Val::Bool(_) => "true or false",
        Val::Str(_) => "text",
        Val::Bytes(_) => "bytes",
        Val::Array(_) => "a list",
        Val::Struct(_) => "a struct",
        Val::Enum(..) => "an enum value",
        Val::Io(_) => "a stream",
    }
}

fn truth(v: &Val) -> Result<bool, String> {
    match v {
        Val::Bool(b) => Ok(*b),
        other => Err(format!("needs true or false, not {}", kind(other))),
    }
}

fn int(v: &Val) -> Result<i128, String> {
    match v {
        Val::Int(n) => Ok(*n),
        other => Err(format!("needs a number, not {}", kind(other))),
    }
}

fn float(v: &Val) -> Option<f64> {
    match v {
        Val::Float(f) => Some(*f),
        Val::Int(n) => Some(*n as f64),
        _ => None,
    }
}

fn unary(op: Unary, v: Val) -> Result<Val, String> {
    match (op, v) {
        (Unary::Neg, Val::Int(n)) => n
            .checked_neg()
            .map(Val::Int)
            .ok_or_else(|| "the number is too large".into()),
        (Unary::Neg, Val::Float(f)) => Ok(Val::Float(-f)),
        (Unary::BitNot, Val::Int(n)) => Ok(Val::Int(!n)),
        (Unary::Not, Val::Bool(b)) => Ok(Val::Bool(!b)),
        (op, v) => Err(format!("{op:?} does not apply to {}", kind(&v))),
    }
}

fn as_bytes(v: &Val) -> Option<Vec<u8>> {
    match v {
        Val::Bytes(b) => Some(b.clone()),
        Val::Array(items) => items
            .iter()
            .map(|i| match i {
                Val::Int(n) => u8::try_from(*n).ok(),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn compare(a: &Val, b: &Val) -> Result<Ordering, String> {
    let order = match (a, b) {
        (Val::Int(x), Val::Int(y)) => Some(x.cmp(y)),
        (Val::Enum(x, _), Val::Enum(y, _))
        | (Val::Enum(x, _), Val::Int(y))
        | (Val::Int(x), Val::Enum(y, _)) => Some(x.cmp(y)),
        (Val::Str(x), Val::Str(y)) => Some(x.cmp(y)),
        (Val::Bool(x), Val::Bool(y)) => Some(x.cmp(y)),
        (Val::Float(_), _) | (_, Val::Float(_)) => match (float(a), float(b)) {
            (Some(x), Some(y)) => x.partial_cmp(&y),
            _ => None,
        },
        (Val::Bytes(_) | Val::Array(_), Val::Bytes(_) | Val::Array(_)) => {
            match (as_bytes(a), as_bytes(b)) {
                (Some(x), Some(y)) => Some(x.cmp(&y)),
                _ => None,
            }
        }
        _ => None,
    };
    order.ok_or_else(|| format!("{} and {} cannot be compared", kind(a), kind(b)))
}

fn equal(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Struct(x), Val::Struct(y)) => x == y,
        (Val::Array(x), Val::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| equal(p, q))
        }
        _ => compare(a, b) == Ok(Ordering::Equal),
    }
}

fn binary(op: Binary, a: Val, b: Val) -> Result<Val, String> {
    use Binary::*;
    let too_large = || "the number is too large".to_string();
    match op {
        Eq => return Ok(Val::Bool(equal(&a, &b))),
        Ne => return Ok(Val::Bool(!equal(&a, &b))),
        Lt => return Ok(Val::Bool(compare(&a, &b)? == Ordering::Less)),
        Le => return Ok(Val::Bool(compare(&a, &b)? != Ordering::Greater)),
        Gt => return Ok(Val::Bool(compare(&a, &b)? == Ordering::Greater)),
        Ge => return Ok(Val::Bool(compare(&a, &b)? != Ordering::Less)),
        _ => {}
    }
    match (&a, &b) {
        (Val::Int(x), Val::Int(y)) => {
            let (x, y) = (*x, *y);
            let n = match op {
                Add => x.checked_add(y).ok_or_else(too_large)?,
                Sub => x.checked_sub(y).ok_or_else(too_large)?,
                Mul => x.checked_mul(y).ok_or_else(too_large)?,
                Div | Rem if y == 0 => return Err("division by zero".into()),
                Div => {
                    let q = x / y;
                    if x % y != 0 && ((x < 0) != (y < 0)) {
                        q - 1
                    } else {
                        q
                    }
                }
                Rem => x.rem_euclid(y),
                Shl | Shr if !(0..128).contains(&y) => {
                    return Err(format!("a shift of {y} is out of range"))
                }
                Shl => x.checked_shl(y as u32).ok_or_else(too_large)?,
                Shr => x >> y,
                BitAnd => x & y,
                BitOr => x | y,
                BitXor => x ^ y,
                _ => unreachable!("comparisons and logic are handled above"),
            };
            Ok(Val::Int(n))
        }
        (Val::Bool(x), Val::Bool(y)) if matches!(op, BitAnd | BitOr | BitXor) => {
            Ok(Val::Bool(match op {
                BitAnd => x & y,
                BitOr => x | y,
                _ => x ^ y,
            }))
        }
        (Val::Str(x), Val::Str(y)) if op == Add => Ok(Val::Str(format!("{x}{y}"))),
        _ => match (float(&a), float(&b)) {
            (Some(x), Some(y)) if matches!(op, Add | Sub | Mul | Div) => Ok(Val::Float(match op {
                Add => x + y,
                Sub => x - y,
                Mul => x * y,
                _ => x / y,
            })),
            _ => Err(format!(
                "{op:?} does not apply to {} and {}",
                kind(&a),
                kind(&b)
            )),
        },
    }
}

fn method(v: Val, name: &str, args: &[Val]) -> Result<Val, String> {
    let count = |n: usize| -> Result<Val, String> { Ok(Val::Int(n as i128)) };
    let empty = || format!("'{name}' of an empty list");
    match (&v, name, args) {
        (Val::Int(n), "to_s", []) => Ok(Val::Str(n.to_string())),
        (Val::Int(n), "to_i", []) => Ok(Val::Int(*n)),
        (Val::Float(f), "to_i", []) => Ok(Val::Int(f.trunc() as i128)),
        (Val::Bool(b), "to_i", []) => Ok(Val::Int(*b as i128)),
        (Val::Enum(n, _), "to_i", []) => Ok(Val::Int(*n)),
        (Val::Str(s), "length", []) => count(s.chars().count()),
        (Val::Str(s), "reverse", []) => Ok(Val::Str(s.chars().rev().collect())),
        (Val::Str(s), "to_i", []) => s
            .trim()
            .parse::<i128>()
            .map(Val::Int)
            .map_err(|_| format!("{s:?} is not a number")),
        (Val::Str(s), "to_i", [radix]) => {
            let radix = int(radix)?;
            let radix = u32::try_from(radix)
                .ok()
                .filter(|r| (2..=36).contains(r))
                .ok_or_else(|| format!("{radix} is not a radix"))?;
            i128::from_str_radix(s.trim(), radix)
                .map(Val::Int)
                .map_err(|_| format!("{s:?} is not a number in base {radix}"))
        }
        (Val::Str(s), "substring", [from, to]) => {
            let (from, to) = (int(from)?, int(to)?);
            let chars: Vec<char> = s.chars().collect();
            let ok = 0 <= from && from <= to && to as usize <= chars.len();
            if !ok {
                return Err(format!("substring({from}, {to}) is outside {s:?}"));
            }
            Ok(Val::Str(chars[from as usize..to as usize].iter().collect()))
        }
        (Val::Bytes(b), "length" | "size", []) => count(b.len()),
        (Val::Bytes(b), "first", []) => b.first().map(|&x| Val::Int(x as i128)).ok_or_else(empty),
        (Val::Bytes(b), "last", []) => b.last().map(|&x| Val::Int(x as i128)).ok_or_else(empty),
        (Val::Bytes(b), "min", []) => b
            .iter()
            .min()
            .map(|&x| Val::Int(x as i128))
            .ok_or_else(empty),
        (Val::Bytes(b), "max", []) => b
            .iter()
            .max()
            .map(|&x| Val::Int(x as i128))
            .ok_or_else(empty),
        (Val::Bytes(b), "to_s", [Val::Str(encoding)]) => decode(b, encoding).map(Val::Str),
        (Val::Array(a), "length" | "size", []) => count(a.len()),
        (Val::Array(a), "first", []) => a.first().cloned().ok_or_else(empty),
        (Val::Array(a), "last", []) => a.last().cloned().ok_or_else(empty),
        (Val::Array(a), "min" | "max", []) => {
            let mut best = a.first().cloned().ok_or_else(empty)?;
            for item in &a[1..] {
                let order = compare(item, &best)?;
                if (name == "min" && order == Ordering::Less)
                    || (name == "max" && order == Ordering::Greater)
                {
                    best = item.clone();
                }
            }
            Ok(best)
        }
        _ => Err(format!("{} has no '{name}'", kind(&v))),
    }
}

fn index(v: Val, i: i128) -> Result<Val, String> {
    let at = usize::try_from(i).map_err(|_| format!("[{i}] is before the start"))?;
    match v {
        Val::Array(items) => items
            .get(at)
            .cloned()
            .ok_or_else(|| format!("[{i}] is past the end of {} items", items.len())),
        Val::Bytes(bytes) => bytes
            .get(at)
            .map(|&b| Val::Int(b as i128))
            .ok_or_else(|| format!("[{i}] is past the end of {} bytes", bytes.len())),
        other => Err(format!("{} cannot be indexed", kind(&other))),
    }
}
