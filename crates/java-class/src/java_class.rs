//! Java `.class` files (JVMS): the magic and version, the constant pool (every tag including
//! `MethodHandle`/`MethodType`/`Dynamic`/`InvokeDynamic`/`Module`/`Package`), access flags, the
//! this/super class and interfaces, fields and methods with their attributes (`Code` with its
//! exception table and line numbers, `ConstantValue`, `Exceptions`, `Signature`), and the
//! class-level `SourceFile`, `InnerClasses` and annotation attributes (type names, best-effort).
//!
//! Counts and lengths are checked against the file size, strings are decoded from modified UTF-8,
//! and every read is bounds-checked, so hostile input yields warnings, not panics.

use crate::bytes::Reader;
use crate::java_ops::{self, Insn};
use crate::{FormatError, descriptor as dex};
use serde::Serialize;
use std::collections::HashMap;

/// Most constant-pool entries, fields, methods, attributes or interfaces we read from one file.
const MAX_ITEMS: usize = 1 << 20;
/// Most attributes per element.
const MAX_ATTRS: usize = 64 * 1024;
/// Deepest annotation/element-value nesting we walk.
const MAX_ANNO_DEPTH: usize = 32;
/// Most bytes of constant-pool text copied into one parsed class. Many entries can name the same
/// long `Utf8`; once the limit is reached, further names are kept as pool-index placeholders.
pub(crate) const MAX_COPIED_TEXT: usize = 64 << 20;

/// One constant-pool entry. Index 0 and the slot after a `Long`/`Double` are `Unusable`.
#[derive(Debug, Clone, PartialEq)]
pub enum Const {
    Unusable,
    Utf8(String),
    Integer(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    /// `name_index` → a Utf8 internal name.
    Class(u16),
    /// `string_index` → a Utf8.
    String(u16),
    /// `class_index`, `name_and_type_index`.
    FieldRef(u16, u16),
    MethodRef(u16, u16),
    InterfaceMethodRef(u16, u16),
    /// `name_index`, `descriptor_index`.
    NameAndType(u16, u16),
    /// `reference_kind`, `reference_index`.
    MethodHandle(u8, u16),
    /// `descriptor_index`.
    MethodType(u16),
    /// `bootstrap_method_attr_index`, `name_and_type_index`.
    Dynamic(u16, u16),
    InvokeDynamic(u16, u16),
    Module(u16),
    Package(u16),
}

/// The class-file version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
}

impl Version {
    /// A friendly Java platform label (`Java 8`, `Java 17`, `Java 1.3`).
    pub fn java_label(self) -> String {
        match self.major {
            45..=48 => format!("Java 1.{}", self.major - 44),
            m if m >= 49 => format!("Java {}", m - 44),
            m => format!("pre-standard (major {m})"),
        }
    }
}

/// An exception-table row of a `Code` attribute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExceptionEntry {
    pub start_pc: u16,
    pub end_pc: u16,
    pub handler_pc: u16,
    /// Dotted caught type; `None` is catch-all (a `finally` or `catch (Throwable)` with index 0).
    pub catch_type: Option<String>,
}

/// A parsed `Code` attribute.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Code {
    pub max_stack: u16,
    pub max_locals: u16,
    pub bytecode: Vec<u8>,
    pub exceptions: Vec<ExceptionEntry>,
    /// `(start_pc, line)` from the `LineNumberTable`.
    pub line_numbers: Vec<(u16, u16)>,
}

/// A field or method.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Member {
    pub access: u16,
    pub name: String,
    pub descriptor: String,
    /// The generic `Signature` attribute, if present.
    pub signature: Option<String>,
    /// A field's `ConstantValue`, rendered to text.
    pub constant_value: Option<String>,
    /// A method's declared `throws` types (dotted).
    pub exceptions: Vec<String>,
    /// A method's code.
    pub code: Option<Code>,
    pub deprecated: bool,
    /// The `Synthetic` attribute (separate from the access flag).
    pub synthetic_attr: bool,
}

/// An `InnerClasses` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InnerClass {
    pub inner: Option<String>,
    pub outer: Option<String>,
    /// Simple name; `None` for an anonymous class.
    pub name: Option<String>,
    pub access: u16,
}

/// A parsed class file.
#[derive(Debug, Clone)]
pub struct ClassFile {
    pub version: Version,
    pub access: u16,
    /// Internal name of this class (`com/example/Main`).
    pub this_class: String,
    /// Internal name of the superclass; `None` only for `java/lang/Object` and modules.
    pub super_class: Option<String>,
    /// Internal names of the implemented interfaces.
    pub interfaces: Vec<String>,
    pub fields: Vec<Member>,
    pub methods: Vec<Member>,
    pub source_file: Option<String>,
    pub signature: Option<String>,
    pub inner_classes: Vec<InnerClass>,
    /// Class-level annotation types (dotted), with `(runtime)`/`(class)` visibility.
    pub annotations: Vec<String>,
    /// Bootstrap method handle and static arguments, indexed by dynamic pool constants.
    pub bootstrap_methods: Vec<(u16, Vec<u16>)>,
    pub deprecated: bool,
    /// The `Synthetic` attribute (separate from the access flag).
    pub synthetic_attr: bool,
    pub pool: Vec<Const>,
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// Names, descriptors and access flags

/// `java/lang/String` → `java.lang.String`; `[Ljava/lang/String;` → `java.lang.String[]`.
pub fn internal_to_dotted(name: &str) -> String {
    if name.starts_with('[') { dex::java_name(name) } else { name.replace('/', ".") }
}

/// A field descriptor (`Ljava/lang/String;`, `[I`, `I`) as a Java type.
pub fn field_type(desc: &str) -> String {
    dex::java_name(desc)
}

/// Read parameter descriptors up to the closing parenthesis and return the remaining return descriptor.
fn split_types(s: &str) -> Option<(Vec<String>, &str)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() && out.len() < MAX_ITEMS {
        if b.get(i) == Some(&b')') {
            return Some((out, s.get(i + 1..)?));
        }
        let start = i;
        while b.get(i) == Some(&b'[') {
            i += 1;
        }
        match b.get(i) {
            Some(b'L') => match s.get(i..).and_then(|r| r.find(';')) {
                Some(semi) => i = i + semi + 1,
                None => i = b.len(),
            },
            Some(_) => i += 1,
            None => break,
        }
        match s.get(start..i) {
            Some(t) if !t.is_empty() => out.push(t.to_string()),
            _ => break,
        }
    }
    None
}

/// Parameter types and return type of a method descriptor (`(Ljava/lang/String;I)V`).
pub fn method_params(desc: &str) -> (Vec<String>, String) {
    let Some(rest) = desc.strip_prefix('(') else { return (Vec::new(), "?".into()) };
    let Some((params, ret)) = split_types(rest) else { return (Vec::new(), "?".into()) };
    (params.iter().map(|t| field_type(t)).collect(), field_type(ret))
}

/// What a set of access flags belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessKind {
    Class,
    Field,
    Method,
    InnerClass,
}

/// Human names of the set access flags.
pub fn access_flags(flags: u16, kind: AccessKind) -> Vec<&'static str> {
    let mut v = Vec::new();
    let common: &[(u16, &str)] = &[(0x0001, "public"), (0x0002, "private"), (0x0004, "protected"), (0x0008, "static"), (0x0010, "final")];
    for (bit, name) in common {
        if flags & bit != 0 {
            v.push(*name);
        }
    }
    match kind {
        AccessKind::Method => {
            for (bit, name) in [
                (0x0020u16, "synchronized"),
                (0x0040, "bridge"),
                (0x0080, "varargs"),
                (0x0100, "native"),
                (0x0400, "abstract"),
                (0x0800, "strictfp"),
                (0x1000, "synthetic"),
            ] {
                if flags & bit != 0 {
                    v.push(name);
                }
            }
        }
        AccessKind::Field => {
            for (bit, name) in [(0x0040u16, "volatile"), (0x0080, "transient"), (0x1000, "synthetic"), (0x4000, "enum")] {
                if flags & bit != 0 {
                    v.push(name);
                }
            }
        }
        AccessKind::Class | AccessKind::InnerClass => {
            let class_flags = [
                (0x0020u16, "super"),
                (0x0200, "interface"),
                (0x0400, "abstract"),
                (0x1000, "synthetic"),
                (0x2000, "annotation"),
                (0x4000, "enum"),
                (0x8000, "module"),
            ];
            // Bits with a class name; unmapped bits (such as 0x0040) are not flags of note.
            let named = common.iter().chain(class_flags.iter()).fold(0u16, |m, (bit, _)| m | bit);
            for (bit, name) in class_flags {
                if flags & bit != 0 {
                    // "super" is an internal marker on classes; hide it unless it is the only flag of note.
                    if name == "super" && kind == AccessKind::Class && flags & named != 0x0020 {
                        continue;
                    }
                    v.push(name);
                }
            }
        }
    }
    v
}

/// A resolved reference to a field or method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ref {
    /// Internal owner name (`java/lang/System`).
    pub owner: String,
    pub name: String,
    pub descriptor: String,
}

impl Ref {
    /// `java.lang.System.out:java.io.PrintStream` style display. A field descriptor is shown as a
    /// Java type; a method descriptor is left in its raw `(args)ret` form.
    pub fn display(&self) -> String {
        let ty = if self.descriptor.starts_with('(') { self.descriptor.clone() } else { field_type(&self.descriptor) };
        format!("{}.{}:{}", internal_to_dotted(&self.owner), self.name, ty)
    }
}

// ---------------------------------------------------------------------------------------------
// Modified UTF-8

/// Decode a modified-UTF-8 byte run (class-file `Utf8` content) to a String.
fn decode_mutf8(bytes: &[u8]) -> String {
    let mut units: Vec<u16> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let (unit, consumed) = crate::bytes::mutf8_unit(bytes.get(i..).unwrap_or_default());
        units.push(unit);
        i += consumed;
    }
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------------------------------------
// Cursor

struct Cursor<'a> {
    r: Reader<'a>,
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Cursor { r: Reader::new(data), pos: 0 }
    }
    fn u8(&mut self) -> Option<u8> {
        let v = self.r.u8(self.pos)?;
        self.pos += 1;
        Some(v)
    }
    fn u16(&mut self) -> Option<u16> {
        let v = self.r.u16_be(self.pos)?;
        self.pos += 2;
        Some(v)
    }
    fn u32(&mut self) -> Option<u32> {
        let v = self.r.u32_be(self.pos)?;
        self.pos += 4;
        Some(v)
    }
    fn u64(&mut self) -> Option<u64> {
        let v = self.r.u64_be(self.pos)?;
        self.pos += 8;
        Some(v)
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.r.slice(self.pos, n)?;
        self.pos += n;
        Some(s)
    }
}

// ---------------------------------------------------------------------------------------------
// Parsing

/// True when the bytes begin a Java class file (0xCAFEBABE and a plausible major version).
/// A big-endian Mach-O fat binary shares the magic but has a small arch count where the version
/// is, so it fails the major-version check.
pub fn is_class(data: &[u8]) -> bool {
    if !data.starts_with(&[0xca, 0xfe, 0xba, 0xbe]) {
        return false;
    }
    let r = Reader::new(data);
    matches!(r.u16_be(6), Some(major) if (45..=255).contains(&major))
}

fn utf8_of(pool: &[Const], idx: u16) -> &str {
    match pool.get(idx as usize) {
        Some(Const::Utf8(s)) => s.as_str(),
        _ => "",
    }
}

/// Copies constant-pool text into the parse result within `MAX_COPIED_TEXT` bytes in total.
pub(crate) struct Names<'p> {
    pool: &'p [Const],
    left: usize,
    exhausted: bool,
    /// The length of each text `keep` has built, by kind and pool index.
    built: HashMap<(&'static str, u16), usize>,
}

impl<'p> Names<'p> {
    pub(crate) fn new(pool: &'p [Const]) -> Self {
        Names { pool, left: MAX_COPIED_TEXT, exhausted: false, built: HashMap::new() }
    }

    /// Charge `len` bytes; false once the budget cannot cover them.
    fn admit(&mut self, len: usize) -> bool {
        match self.left.checked_sub(len) {
            Some(left) => {
                self.left = left;
                true
            }
            None => {
                self.exhausted = true;
                false
            }
        }
    }

    /// `render(pool, idx)` when the budget covers it, otherwise the placeholder `<kind#idx>`.
    /// The length of each rendered text is kept by kind and index, so a text over the budget is
    /// built at most once however many entries name it.
    pub(crate) fn keep(&mut self, kind: &'static str, idx: u16, render: fn(&[Const], u16) -> String) -> String {
        self.keep_as((kind, idx), kind, idx, render)
    }

    /// Like `keep` for a loadable constant. Constants that copy the same Utf8 the same way share
    /// one kept length, so many `String` entries over one long Utf8 build its text at most once
    /// past the budget. A `MethodHandle` joins several Utf8s, which any number of distinct keys
    /// can share, so once the budget has refused a text no more handle text is built.
    pub(crate) fn constant(&mut self, idx: u16, render: fn(&[Const], u16) -> String) -> String {
        if self.exhausted && matches!(self.pool.get(idx as usize), Some(Const::MethodHandle(..))) {
            return format!("<const#{idx}>");
        }
        let key = const_text_key(self.pool, idx);
        self.keep_as(key, "const", idx, render)
    }

    fn keep_as(&mut self, key: (&'static str, u16), kind: &'static str, idx: u16, render: fn(&[Const], u16) -> String) -> String {
        if let Some(&len) = self.built.get(&key) {
            return if self.admit(len) { render(self.pool, idx) } else { format!("<{kind}#{idx}>") };
        }
        let text = render(self.pool, idx);
        self.built.insert(key, text.len());
        if self.admit(text.len()) { text } else { format!("<{kind}#{idx}>") }
    }

    /// The Utf8 at `idx` (empty when it is not a Utf8), or `<utf8#idx>` once the budget is spent.
    fn utf8(&mut self, idx: u16) -> String {
        let text = utf8_of(self.pool, idx);
        if self.admit(text.len()) { text.to_string() } else { format!("<utf8#{idx}>") }
    }

    /// Like `class_name_at`, or `<class#idx>` once the budget is spent.
    fn class(&mut self, idx: u16) -> String {
        match self.pool.get(idx as usize) {
            Some(Const::Class(name_idx)) => {
                let text = utf8_of(self.pool, *name_idx);
                if self.admit(text.len()) { text.to_string() } else { format!("<class#{idx}>") }
            }
            _ => format!("<class#{idx}>"),
        }
    }
}

/// Parse a class file.
pub fn parse(data: &[u8]) -> Result<ClassFile, FormatError> {
    if !data.starts_with(&[0xca, 0xfe, 0xba, 0xbe]) {
        return Err(FormatError::Malformed("not a Java class file (no 0xCAFEBABE magic)".into()));
    }
    let mut c = Cursor::new(data);
    let mut warnings = Vec::new();
    let _magic = c.u32();
    let minor = c.u16().ok_or_else(|| FormatError::Truncated("version".into()))?;
    let major = c.u16().ok_or_else(|| FormatError::Truncated("version".into()))?;
    if major < 45 {
        return Err(FormatError::Unsupported(format!("class major version {major} is below 45 (not a standard class file)")));
    }
    let version = Version { major, minor };
    let cp_count = c.u16().ok_or_else(|| FormatError::Truncated("constant pool count".into()))?;
    if cp_count == 0 {
        return Err(FormatError::Malformed("constant pool count is zero".into()));
    }
    let pool = parse_pool(&mut c, cp_count, &mut warnings)?;
    let access = c.u16().ok_or_else(|| FormatError::Truncated("access flags".into()))?;
    let this_idx = c.u16().ok_or_else(|| FormatError::Truncated("this_class".into()))?;
    let super_idx = c.u16().ok_or_else(|| FormatError::Truncated("super_class".into()))?;
    let mut names = Names::new(&pool);
    let this_class = names.class(this_idx);
    let super_class = if super_idx == 0 { None } else { Some(names.class(super_idx)) };
    // Interfaces
    let n_iface = c.u16().ok_or_else(|| FormatError::Truncated("interfaces count".into()))? as usize;
    let mut interfaces = Vec::new();
    for _ in 0..n_iface.min(MAX_ITEMS) {
        let Some(i) = c.u16() else {
            warnings.push("interface list ended early".into());
            break;
        };
        interfaces.push(names.class(i));
    }
    // Fields
    let fields = parse_members(&mut c, &mut names, &mut warnings, "field")?;
    // Methods
    let methods = parse_members(&mut c, &mut names, &mut warnings, "method")?;
    // Class attributes
    let (attrs, complete) = read_attrs(&mut c, &pool);
    if !complete {
        warnings.push("class attribute table ended early".into());
    }
    let mut source_file = None;
    let mut signature = None;
    let mut inner_classes = Vec::new();
    let mut annotations = Vec::new();
    let mut bootstrap_methods = Vec::new();
    let mut deprecated = false;
    let mut synthetic_attr = false;
    for a in &attrs {
        match a.name {
            "SourceFile" => {
                if let Some(i) = Reader::new(a.info).u16_be(0) {
                    source_file = Some(names.utf8(i));
                }
            }
            "Signature" => {
                if let Some(i) = Reader::new(a.info).u16_be(0) {
                    signature = Some(names.utf8(i));
                }
            }
            "BootstrapMethods" => match bootstrap_table(a.info) {
                Some(table) => bootstrap_methods = table,
                None => warnings.push("invalid BootstrapMethods table".into()),
            },
            "InnerClasses" => inner_classes = parse_inner_classes(a.info, &mut names),
            "RuntimeVisibleAnnotations" => annotations.extend(parse_annotation_types(a.info, &mut names, "runtime")),
            "RuntimeInvisibleAnnotations" => annotations.extend(parse_annotation_types(a.info, &mut names, "class")),
            "Deprecated" => deprecated = true,
            "Synthetic" => synthetic_attr = true,
            _ => {}
        }
    }
    if names.exhausted {
        warnings.push(format!("names exceed {} MiB of copied text; later ones are shown as pool indices", MAX_COPIED_TEXT >> 20));
    }
    Ok(ClassFile {
        version,
        access,
        this_class,
        super_class,
        interfaces,
        fields,
        methods,
        source_file,
        signature,
        inner_classes,
        annotations,
        bootstrap_methods,
        deprecated,
        synthetic_attr,
        pool,
        warnings,
    })
}

fn parse_pool(c: &mut Cursor<'_>, cp_count: u16, warnings: &mut Vec<String>) -> Result<Vec<Const>, FormatError> {
    let mut pool = vec![Const::Unusable]; // index 0
    let mut i = 1u16;
    while i < cp_count {
        let tag = c.u8().ok_or_else(|| FormatError::Truncated("constant pool entry".into()))?;
        let entry = match tag {
            1 => {
                let len = c.u16().ok_or_else(|| FormatError::Truncated("Utf8 length".into()))? as usize;
                let bytes = c.take(len).ok_or_else(|| FormatError::Truncated("Utf8 bytes".into()))?;
                Const::Utf8(decode_mutf8(bytes))
            }
            3 => Const::Integer(c.u32().ok_or_else(|| trunc("Integer"))? as i32),
            4 => Const::Float(f32::from_bits(c.u32().ok_or_else(|| trunc("Float"))?)),
            5 => Const::Long(c.u64().ok_or_else(|| trunc("Long"))? as i64),
            6 => Const::Double(f64::from_bits(c.u64().ok_or_else(|| trunc("Double"))?)),
            7 => Const::Class(c.u16().ok_or_else(|| trunc("Class"))?),
            8 => Const::String(c.u16().ok_or_else(|| trunc("String"))?),
            9 => Const::FieldRef(c.u16().ok_or_else(|| trunc("Fieldref"))?, c.u16().ok_or_else(|| trunc("Fieldref"))?),
            10 => Const::MethodRef(c.u16().ok_or_else(|| trunc("Methodref"))?, c.u16().ok_or_else(|| trunc("Methodref"))?),
            11 => Const::InterfaceMethodRef(c.u16().ok_or_else(|| trunc("InterfaceMethodref"))?, c.u16().ok_or_else(|| trunc("InterfaceMethodref"))?),
            12 => Const::NameAndType(c.u16().ok_or_else(|| trunc("NameAndType"))?, c.u16().ok_or_else(|| trunc("NameAndType"))?),
            15 => Const::MethodHandle(c.u8().ok_or_else(|| trunc("MethodHandle"))?, c.u16().ok_or_else(|| trunc("MethodHandle"))?),
            16 => Const::MethodType(c.u16().ok_or_else(|| trunc("MethodType"))?),
            17 => Const::Dynamic(c.u16().ok_or_else(|| trunc("Dynamic"))?, c.u16().ok_or_else(|| trunc("Dynamic"))?),
            18 => Const::InvokeDynamic(c.u16().ok_or_else(|| trunc("InvokeDynamic"))?, c.u16().ok_or_else(|| trunc("InvokeDynamic"))?),
            19 => Const::Module(c.u16().ok_or_else(|| trunc("Module"))?),
            20 => Const::Package(c.u16().ok_or_else(|| trunc("Package"))?),
            other => {
                return Err(FormatError::Malformed(format!("unknown constant pool tag {other} at index {i}")));
            }
        };
        let wide = matches!(entry, Const::Long(_) | Const::Double(_));
        let next = i
            .checked_add(if wide { 2 } else { 1 })
            .filter(|next| *next <= cp_count)
            .ok_or_else(|| FormatError::Malformed(format!("constant pool entry {i} has no reserved second slot")))?;
        pool.push(entry);
        if wide {
            pool.push(Const::Unusable);
        }
        i = next;
    }
    if pool.len() > MAX_ITEMS {
        warnings.push("constant pool is unusually large".into());
    }
    Ok(pool)
}

fn trunc(what: &str) -> FormatError {
    FormatError::Truncated(format!("constant pool {what}"))
}

struct RawAttr<'a, 'p> {
    // Many attributes can reference one long constant-pool name. The pool
    // already owns it for the entire parse; a per-attribute copy amplifies it.
    name: &'p str,
    info: &'a [u8],
}

/// Return the complete attributes in the readable prefix and whether the whole table was read.
fn read_attrs<'a, 'p>(c: &mut Cursor<'a>, pool: &'p [Const]) -> (Vec<RawAttr<'a, 'p>>, bool) {
    let mut out = Vec::new();
    let Some(n) = c.u16().map(usize::from) else { return (out, false) };
    for _ in 0..n.min(MAX_ATTRS) {
        let (Some(ni), Some(len)) = (c.u16(), c.u32()) else { return (out, false) };
        let Some(info) = c.take(len as usize) else { return (out, false) };
        out.push(RawAttr { name: utf8_of(pool, ni), info });
    }
    (out, n <= MAX_ATTRS)
}

fn bootstrap_table(data: &[u8]) -> Option<Vec<(u16, Vec<u16>)>> {
    let mut cursor = Cursor::new(data);
    let mut table = Vec::new();
    for _ in 0..cursor.u16()? {
        let handle = cursor.u16()?;
        let count = usize::from(cursor.u16()?);
        let args = cursor.take(count * 2)?.as_chunks::<2>().0.iter().map(|b| u16::from_be_bytes(*b)).collect();
        table.push((handle, args));
    }
    (cursor.pos == data.len()).then_some(table)
}

fn parse_members(c: &mut Cursor<'_>, names: &mut Names<'_>, warnings: &mut Vec<String>, what: &str) -> Result<Vec<Member>, FormatError> {
    let pool = names.pool;
    let n = c.u16().ok_or_else(|| FormatError::Truncated(format!("{what} count")))? as usize;
    let mut out = Vec::new();
    for _ in 0..n.min(MAX_ITEMS) {
        let (Some(access), Some(name_idx), Some(desc_idx)) = (c.u16(), c.u16(), c.u16()) else {
            warnings.push(format!("{what} table ended early"));
            break;
        };
        let mut m = Member { access, name: names.utf8(name_idx), descriptor: names.utf8(desc_idx), ..Default::default() };
        let (attrs, complete) = read_attrs(c, pool);
        if !complete {
            warnings.push(format!("{what} attribute table ended early"));
        }
        for a in attrs {
            match a.name {
                "Code" => m.code = parse_code(a.info, names, warnings),
                "ConstantValue" => {
                    if let Some(i) = Reader::new(a.info).u16_be(0) {
                        m.constant_value = Some(names.constant(i, const_display));
                    }
                }
                "Exceptions" => m.exceptions = parse_exceptions_attr(a.info, names),
                "Signature" => {
                    if let Some(i) = Reader::new(a.info).u16_be(0) {
                        m.signature = Some(names.utf8(i));
                    }
                }
                "Deprecated" => m.deprecated = true,
                "Synthetic" => m.synthetic_attr = true,
                _ => {}
            }
        }
        out.push(m);
    }
    Ok(out)
}

fn parse_code(info: &[u8], names: &mut Names<'_>, warnings: &mut Vec<String>) -> Option<Code> {
    let pool = names.pool;
    let mut c = Cursor::new(info);
    let max_stack = c.u16()?;
    let max_locals = c.u16()?;
    let code_len = c.u32()? as usize;
    let bytecode = c.take(code_len)?.to_vec();
    let n_exc = c.u16()? as usize;
    let mut exceptions = Vec::new();
    for _ in 0..n_exc.min(MAX_ITEMS) {
        let (Some(start_pc), Some(end_pc), Some(handler_pc), Some(catch)) = (c.u16(), c.u16(), c.u16(), c.u16()) else { break };
        exceptions.push(ExceptionEntry { start_pc, end_pc, handler_pc, catch_type: (catch != 0).then(|| names.class(catch)) });
    }
    let mut line_numbers = Vec::new();
    let (attrs, complete) = read_attrs(&mut c, pool);
    if !complete {
        warnings.push("Code attribute table ended early".into());
    }
    for a in attrs {
        if a.name == "LineNumberTable" {
            let mut lc = Cursor::new(a.info);
            let n = lc.u16().unwrap_or(0) as usize;
            for _ in 0..n.min(MAX_ITEMS) {
                let (Some(pc), Some(line)) = (lc.u16(), lc.u16()) else { break };
                line_numbers.push((pc, line));
            }
        }
    }
    Some(Code { max_stack, max_locals, bytecode, exceptions, line_numbers })
}

fn parse_exceptions_attr(info: &[u8], names: &mut Names<'_>) -> Vec<String> {
    let mut c = Cursor::new(info);
    let n = c.u16().unwrap_or(0) as usize;
    let mut out = Vec::new();
    for _ in 0..n.min(MAX_ITEMS) {
        let Some(i) = c.u16() else { break };
        out.push(names.class(i));
    }
    out
}

fn parse_inner_classes(info: &[u8], names: &mut Names<'_>) -> Vec<InnerClass> {
    let mut c = Cursor::new(info);
    let n = c.u16().unwrap_or(0) as usize;
    let mut out = Vec::new();
    for _ in 0..n.min(MAX_ITEMS) {
        let (Some(inner), Some(outer), Some(name), Some(access)) = (c.u16(), c.u16(), c.u16(), c.u16()) else { break };
        out.push(InnerClass {
            inner: (inner != 0).then(|| names.class(inner)),
            outer: (outer != 0).then(|| names.class(outer)),
            name: (name != 0).then(|| names.utf8(name)),
            access,
        });
    }
    out
}

/// Extract annotation type names (dotted) from a `Runtime*Annotations` attribute, best-effort.
fn parse_annotation_types(info: &[u8], names: &mut Names<'_>, visibility: &str) -> Vec<String> {
    let mut c = Cursor::new(info);
    let n = c.u16().unwrap_or(0) as usize;
    let mut out = Vec::new();
    for _ in 0..n.min(MAX_ITEMS) {
        match read_annotation(&mut c, names.pool, 0) {
            Some(idx) => {
                let t = names.keep("utf8", idx, |pool, idx| field_type(utf8_of(pool, idx)));
                out.push(format!("{t} ({visibility})"));
            }
            None => break,
        }
    }
    out
}

/// Read one `annotation` structure, returning the pool index of its type descriptor; advances past
/// its values.
fn read_annotation(c: &mut Cursor<'_>, pool: &[Const], depth: usize) -> Option<u16> {
    if depth > MAX_ANNO_DEPTH {
        return None;
    }
    let type_idx = c.u16()?;
    let n_pairs = c.u16()? as usize;
    for _ in 0..n_pairs.min(MAX_ITEMS) {
        let _name_idx = c.u16()?;
        skip_element_value(c, pool, depth + 1)?;
    }
    Some(type_idx)
}

fn skip_element_value(c: &mut Cursor<'_>, pool: &[Const], depth: usize) -> Option<()> {
    if depth > MAX_ANNO_DEPTH {
        return None;
    }
    let tag = c.u8()?;
    match tag {
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' | b's' | b'c' => {
            c.u16()?;
        }
        b'e' => {
            c.u16()?;
            c.u16()?;
        }
        b'@' => {
            read_annotation(c, pool, depth + 1)?;
        }
        b'[' => {
            let n = c.u16()? as usize;
            for _ in 0..n.min(MAX_ITEMS) {
                skip_element_value(c, pool, depth + 1)?;
            }
        }
        _ => return None,
    }
    Some(())
}

/// Internal class name at a `Class` constant index (`java/lang/String` or `[I`).
fn class_name_at(pool: &[Const], idx: u16) -> String {
    match pool.get(idx as usize) {
        Some(Const::Class(name_idx)) => utf8_of(pool, *name_idx).to_string(),
        _ => format!("<class#{idx}>"),
    }
}

/// Owner, name and descriptor of a method handle's field/method reference, only when the owner is a
/// `Class` and the owner name, member name and descriptor are all `Utf8` entries.
fn method_handle_target(pool: &[Const], target: u16) -> Option<(&str, &str, &str)> {
    let utf8 = |idx: u16| match pool.get(idx as usize) {
        Some(Const::Utf8(s)) => Some(s.as_str()),
        _ => None,
    };
    let (class_idx, nat_idx) = match pool.get(target as usize)? {
        Const::FieldRef(c, n) | Const::MethodRef(c, n) | Const::InterfaceMethodRef(c, n) => (*c, *n),
        _ => return None,
    };
    let Const::Class(owner_idx) = pool.get(class_idx as usize)? else { return None };
    let Const::NameAndType(name_idx, desc_idx) = pool.get(nat_idx as usize)? else { return None };
    Some((utf8(*owner_idx)?, utf8(*name_idx)?, utf8(*desc_idx)?))
}

/// Render a loadable constant (for `ldc`/`ConstantValue`) to text.
fn const_display(pool: &[Const], idx: u16) -> String {
    match pool.get(idx as usize) {
        Some(Const::Integer(v)) => v.to_string(),
        Some(Const::Float(v)) => format!("{v}f"),
        Some(Const::Long(v)) => format!("{v}L"),
        Some(Const::Double(v)) => v.to_string(),
        Some(Const::String(s)) => format!("{:?}", utf8_of(pool, *s)),
        Some(Const::Class(n)) => format!("{}.class", internal_to_dotted(utf8_of(pool, *n))),
        Some(Const::MethodHandle(k, target)) => {
            let kind_name = match k {
                1 => "REF_getField",
                2 => "REF_getStatic",
                3 => "REF_putField",
                4 => "REF_putStatic",
                5 => "REF_invokeVirtual",
                6 => "REF_invokeStatic",
                7 => "REF_invokeSpecial",
                8 => "REF_newInvokeSpecial",
                9 => "REF_invokeInterface",
                _ => return format!("MethodHandle(kind {k})"),
            };
            match method_handle_target(pool, *target) {
                Some((owner, name, desc)) => {
                    let owner = internal_to_dotted(owner);
                    let ty = if desc.starts_with('(') { desc.to_string() } else { field_type(desc) };
                    format!("MethodHandle({kind_name} {owner}.{name}:{ty})")
                }
                None => format!("MethodHandle(kind {k})"),
            }
        }
        Some(Const::MethodType(d)) => format!("MethodType({})", utf8_of(pool, *d)),
        _ => format!("#{idx}"),
    }
}

/// The key under which `Names` keeps the length of `const_display(pool, idx)`: the Utf8 a
/// `String`, `Class` or `MethodType` constant copies, the kind and member reference a
/// `MethodHandle` constant resolves, otherwise the constant itself.
fn const_text_key(pool: &[Const], idx: u16) -> (&'static str, u16) {
    match pool.get(idx as usize) {
        Some(Const::String(s)) => ("const-string", *s),
        Some(Const::Class(n)) => ("const-class", *n),
        Some(Const::MethodType(d)) => ("const-method-type", *d),
        // A resolved handle's text depends only on its kind and the member reference it names.
        Some(Const::MethodHandle(k, target)) => match k {
            1 => ("const-mh-1", *target),
            2 => ("const-mh-2", *target),
            3 => ("const-mh-3", *target),
            4 => ("const-mh-4", *target),
            5 => ("const-mh-5", *target),
            6 => ("const-mh-6", *target),
            7 => ("const-mh-7", *target),
            8 => ("const-mh-8", *target),
            9 => ("const-mh-9", *target),
            _ => ("const", idx),
        },
        _ => ("const", idx),
    }
}

// ---------------------------------------------------------------------------------------------
// Resolution and formatting on a parsed class

impl ClassFile {
    /// The Utf8 at `idx`, or an empty string.
    pub fn utf8(&self, idx: u16) -> &str {
        utf8_of(&self.pool, idx)
    }

    /// The dotted name of this class.
    pub fn name_dotted(&self) -> String {
        internal_to_dotted(&self.this_class)
    }

    /// Resolve a `Fieldref`/`Methodref`/`InterfaceMethodref` index to owner, name and descriptor.
    pub fn resolve_ref(&self, idx: u16) -> Option<Ref> {
        let (class_idx, nat_idx) = match self.pool.get(idx as usize)? {
            Const::FieldRef(c, n) | Const::MethodRef(c, n) | Const::InterfaceMethodRef(c, n) => (*c, *n),
            _ => return None,
        };
        let owner = class_name_at(&self.pool, class_idx);
        let (name, descriptor) = self.name_and_type(nat_idx);
        Some(Ref { owner, name, descriptor })
    }

    /// Resolve a `NameAndType` index to (name, descriptor).
    pub fn name_and_type(&self, idx: u16) -> (String, String) {
        match self.pool.get(idx as usize) {
            Some(Const::NameAndType(n, d)) => (self.utf8(*n).to_string(), self.utf8(*d).to_string()),
            _ => (format!("<nat#{idx}>"), String::new()),
        }
    }

    /// The (name, descriptor) of an `InvokeDynamic` (or `Dynamic`) constant's `NameAndType`.
    pub fn name_and_type_of_indy(&self, idx: u16) -> Option<(String, String)> {
        match self.pool.get(idx as usize)? {
            Const::InvokeDynamic(_, nat) | Const::Dynamic(_, nat) => Some(self.name_and_type(*nat)),
            _ => None,
        }
    }

    /// Dotted class name at a `Class` constant index.
    pub fn class_dotted(&self, idx: u16) -> String {
        internal_to_dotted(&class_name_at(&self.pool, idx))
    }

    /// A Java-style method signature (`public static void log(java.lang.String)`).
    pub fn method_signature(&self, m: &Member) -> String {
        let (params, ret) = method_params(&m.descriptor);
        let flags = access_flags(m.access, AccessKind::Method).join(" ");
        let params = params.join(", ");
        if m.name == "<init>" || m.name == "<clinit>" {
            format!("{}{}{}({params})", flags, if flags.is_empty() { "" } else { " " }, m.name).trim().to_string()
        } else {
            format!("{}{}{} {}({params})", flags, if flags.is_empty() { "" } else { " " }, ret, m.name).trim().to_string()
        }
    }

    /// Render one decoded instruction with its constant-pool reference resolved.
    pub fn format_insn(&self, i: &Insn) -> String {
        let mut operand = String::new();
        if let Some(cp) = i.cp_index {
            operand = match i.opcode {
                0x12..=0x14 => const_display(&self.pool, cp),
                0xb2..=0xb5 => self.resolve_ref(cp).map(|r| r.display()).unwrap_or_else(|| format!("#{cp}")),
                0xb6..=0xb9 => self
                    .resolve_ref(cp)
                    .map(|r| format!("{}.{}{}", internal_to_dotted(&r.owner), r.name, r.descriptor))
                    .unwrap_or_else(|| format!("#{cp}")),
                0xba => {
                    // invokedynamic: show the bootstrap name:descriptor
                    match self.pool.get(cp as usize) {
                        Some(Const::InvokeDynamic(_, nat)) => {
                            let (n, d) = self.name_and_type(*nat);
                            format!("{n}{d}")
                        }
                        _ => format!("#{cp}"),
                    }
                }
                0xbb | 0xbd | 0xc0 | 0xc1 | 0xc5 => self.class_dotted(cp),
                _ => format!("#{cp}"),
            };
        } else if i.opcode == 0xbc {
            // newarray
            operand = java_ops::array_type(i.int.unwrap_or(0)).to_string();
        } else if i.opcode == 0x84 {
            // iinc local, const
            operand = format!("{}, {}", i.local.unwrap_or(0), i.int.unwrap_or(0));
        } else if let Some(l) = i.local {
            operand = l.to_string();
        } else if let Some(v) = i.int {
            operand = v.to_string();
        } else if let Some(b) = i.branch {
            operand = format!("{b}");
        }
        if i.opcode == 0xc5 {
            // multianewarray class, dims
            operand = format!("{}, {}", operand, i.int.unwrap_or(0));
        }
        // `wide` is a prefix in the bytes but part of the mnemonic when shown, as in javap.
        let mnemonic = if i.wide { format!("{}_w", i.name) } else { i.name.to_string() };
        let mut s = if operand.is_empty() { mnemonic } else { format!("{mnemonic} {operand}") };
        if let Some(sw) = &i.switch {
            let cases: Vec<String> = sw.pairs.iter().take(32).map(|(k, t)| format!("{k} -> {t}")).collect();
            s.push_str(&format!("  # default -> {}; {}", sw.default, cases.join(", ")));
        }
        s
    }
}

// ---------------------------------------------------------------------------------------------
// References

/// One place a method's bytecode refers to a class, method or field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reference {
    /// The calling method, `owner.name:descriptor`.
    pub caller: String,
    /// Byte offset in the caller's code.
    pub pc: u32,
    pub instruction: &'static str,
    /// Direct member/type use or a method handle, method type or bootstrap linkage.
    pub kind: &'static str,
    pub target: String,
}

fn class_component(name: &str) -> Option<&str> {
    if name.starts_with('[') { name.trim_start_matches('[').strip_prefix('L')?.strip_suffix(';') } else { Some(name) }
}

fn descriptor_mentions(mut descriptor: &str, owner: &str) -> bool {
    while let Some((_, rest)) = descriptor.split_once('L') {
        let Some((class, tail)) = rest.split_once(';') else { return false };
        if class == owner {
            return true;
        }
        descriptor = tail;
    }
    false
}

/// Resolve a loadable constant to its named dependency, retaining the linkage role.
fn constant_dependency(cf: &ClassFile, idx: u16, owner: &str, method: Option<&str>, bootstrap: bool) -> Option<(&'static str, String)> {
    match cf.pool.get(usize::from(idx))? {
        Const::Class(utf) if method.is_none() => {
            let name = cf.utf8(*utf);
            (class_component(name) == Some(owner)).then(|| ("type", internal_to_dotted(name)))
        }
        Const::MethodType(utf) if method.is_none() => {
            let desc = cf.utf8(*utf);
            descriptor_mentions(desc, owner).then(|| ("method-type", desc.to_owned()))
        }
        Const::MethodHandle(kind, target) => {
            let member = cf.pool.get(usize::from(*target))?;
            let valid = matches!(
                (kind, member),
                (1..=4, Const::FieldRef(..))
                    | (5 | 8, Const::MethodRef(..))
                    | (6 | 7, Const::MethodRef(..) | Const::InterfaceMethodRef(..))
                    | (9, Const::InterfaceMethodRef(..))
            );
            let target = cf.resolve_ref(*target)?;
            (valid && (!bootstrap || matches!(*kind, 6 | 8)) && target.owner == owner && method.is_none_or(|m| *kind >= 5 && target.name == m))
                .then(|| (if bootstrap { "bootstrap-method" } else { "method-handle" }, target.display()))
        }
        _ => None,
    }
}

/// Every instruction in `cf` that refers to the internal class `owner` (optionally only calls to
/// its methods named `method`). The bool is true when decoding or the reference limit stops a scan early.
pub fn references(cf: &ClassFile, owner: &str, method: Option<&str>, max: usize) -> (Vec<Reference>, bool) {
    let mut out = Vec::new();
    let mut incomplete = false;
    // A single bootstrap record may be referenced by every instruction in a class.
    let mut linkage_budget = 200_000usize;
    for m in &cf.methods {
        let Some(code) = &m.code else { continue };
        let caller = Ref { owner: cf.this_class.clone(), name: m.name.clone(), descriptor: m.descriptor.clone() }.display();
        let (insns, complete) = java_ops::decode(&code.bytecode, 200_000);
        incomplete |= !complete;
        for i in &insns {
            let Some(cp) = i.cp_index else { continue };
            if matches!(i.opcode, 0x12..=0x14 | 0xba) {
                let link = match (cf.pool.get(usize::from(cp)), i.opcode) {
                    (Some(Const::Dynamic(n, _)), 0x12..=0x14) | (Some(Const::InvokeDynamic(n, _)), 0xba) => Some(*n),
                    (Some(Const::Class(_) | Const::MethodType(_) | Const::MethodHandle(..)), 0x12 | 0x13) => None,
                    _ => continue,
                };
                let record = link.and_then(|idx| cf.bootstrap_methods.get(usize::from(idx)));
                let (handle, args): (u16, &[u16]) = record.map_or((cp, &[][..]), |(h, a)| (*h, a));
                let mut seen = std::collections::BTreeSet::new();
                for (index, &operand) in std::iter::once(&handle).chain(args).enumerate() {
                    let Some(left) = linkage_budget.checked_sub(1) else { return (out, true) };
                    linkage_budget = left;
                    let is_bootstrap = index == 0 && record.is_some();
                    if seen.insert((operand, is_bootstrap))
                        && let Some((kind, target)) = constant_dependency(cf, operand, owner, method, is_bootstrap)
                    {
                        if out.len() >= max {
                            return (out, true);
                        }
                        out.push(Reference { caller: caller.clone(), pc: i.pc, instruction: i.name, kind, target });
                    }
                }
                continue;
            }
            let hit = match i.opcode {
                0xb6..=0xb9 => {
                    cf.resolve_ref(cp).and_then(|r| (r.owner == owner && method.is_none_or(|n| r.name == n)).then(|| ("method", r.display())))
                }
                0xb2..=0xb5 if method.is_none() => cf.resolve_ref(cp).and_then(|r| (r.owner == owner).then(|| ("field", r.display()))),
                0xbb | 0xbd | 0xc0 | 0xc1 | 0xc5 if method.is_none() => {
                    let name = class_name_at(&cf.pool, cp);
                    (class_component(&name) == Some(owner)).then_some(("type", internal_to_dotted(&name)))
                }
                _ => None,
            };
            if let Some((kind, target)) = hit {
                if out.len() >= max {
                    return (out, true);
                }
                out.push(Reference { caller: caller.clone(), pc: i.pc, instruction: i.name, kind, target });
            }
        }
    }
    (out, incomplete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::java as fx;

    /// Two valid static methods: a one-dimensional allocation and a two-dimensional one.
    fn array_reference_class(component: &str, array: &str) -> ClassFile {
        let utf8 = |s: &str| {
            let mut bytes = vec![1];
            bytes.extend_from_slice(&(s.len() as u16).to_be_bytes());
            bytes.extend_from_slice(s.as_bytes());
            bytes
        };
        let pool = [
            utf8("sample/ArrayUses"),
            vec![7, 0, 1],
            utf8("java/lang/Object"),
            vec![7, 0, 3],
            utf8("Code"),
            utf8("row"),
            utf8(&format!("()[L{component};")),
            utf8("grid"),
            utf8(&format!("(){array}")),
            utf8(component),
            vec![7, 0, 10],
            utf8(array),
            vec![7, 0, 12],
        ];
        let mut bytes = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52, 0, 14];
        bytes.extend(pool.into_iter().flatten());
        // public/super, this, super, no interfaces or fields, two methods.
        bytes.extend_from_slice(&[0, 0x21, 0, 2, 0, 4, 0, 0, 0, 0, 0, 2]);
        for (name, descriptor, code) in [(6u16, 7u16, vec![4, 0xbd, 0, 11, 0xb0]), (8, 9, vec![4, 4, 0xc5, 0, 13, 2, 0xb0])] {
            for word in [9u16, name, descriptor, 1, 5] {
                bytes.extend_from_slice(&word.to_be_bytes());
            }
            bytes.extend_from_slice(&(12u32 + code.len() as u32).to_be_bytes());
            bytes.extend_from_slice(&[0, 2, 0, 0]); // max_stack, max_locals
            bytes.extend_from_slice(&(code.len() as u32).to_be_bytes());
            bytes.extend_from_slice(&code);
            bytes.extend_from_slice(&[0, 0, 0, 0]); // exception table and nested attributes
        }
        bytes.extend_from_slice(&[0, 0]); // class attributes
        let cf = parse(&bytes).unwrap();
        assert!(cf.warnings.is_empty(), "{:?}", cf.warnings);
        cf
    }

    /// A minimal class with one `static void w()` whose code is made only of `wide` forms.
    fn wide_class() -> ClassFile {
        let utf8 = |s: &str| {
            let mut bytes = vec![1];
            bytes.extend_from_slice(&(s.len() as u16).to_be_bytes());
            bytes.extend_from_slice(s.as_bytes());
            bytes
        };
        let pool = [utf8("sample/Wide"), vec![7, 0, 1], utf8("java/lang/Object"), vec![7, 0, 3], utf8("w"), utf8("()V"), utf8("Code")];
        // wide iload 300; wide iinc 300, 1; return
        let code = [0xc4, 0x15, 0x01, 0x2c, 0xc4, 0x84, 0x01, 0x2c, 0x00, 0x01, 0xb1];
        let mut bytes = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52, 0, 8];
        bytes.extend(pool.into_iter().flatten());
        // public/super, this, super, no interfaces or fields, one method.
        bytes.extend_from_slice(&[0, 0x21, 0, 2, 0, 4, 0, 0, 0, 0, 0, 1]);
        for word in [9u16, 5, 6, 1, 7] {
            bytes.extend_from_slice(&word.to_be_bytes());
        }
        bytes.extend_from_slice(&(12u32 + code.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&[0, 1, 1, 0x2d]); // max_stack 1, max_locals 301
        bytes.extend_from_slice(&(code.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&code);
        bytes.extend_from_slice(&[0, 0, 0, 0]); // exception table and nested attributes
        bytes.extend_from_slice(&[0, 0]); // class attributes
        let cf = parse(&bytes).unwrap();
        assert!(cf.warnings.is_empty(), "{:?}", cf.warnings);
        cf
    }

    #[test]
    fn formatted_text_tells_a_wide_instruction_from_its_narrow_form() {
        let cf = wide_class();
        let code = &cf.methods[0].code.as_ref().unwrap().bytecode;
        let (ins, complete) = java_ops::decode(code, 100);
        assert!(complete, "{ins:?}");
        assert_eq!((ins.len(), ins.iter().filter(|i| i.wide).count()), (3, 2), "{ins:?}");
        let text: Vec<String> = ins.iter().map(|i| cf.format_insn(i)).collect();
        // The operand is kept, and the mnemonic names the widened form javap prints.
        assert!(text[0].contains("iload_w") && text[0].ends_with("300"), "{text:?}");
        assert!(text[1].contains("iinc_w") && text[1].ends_with("300, 1"), "{text:?}");
        // A narrow instruction with the same local must not render the same way.
        let narrow_iload = cf.format_insn(&java_ops::decode_one(&[0x15, 0x01], 0).unwrap());
        let narrow_iinc = cf.format_insn(&java_ops::decode_one(&[0x84, 0x01, 0x01], 0).unwrap());
        assert_ne!(text[0], narrow_iload, "wide and narrow iload render alike");
        assert_ne!(text[1], narrow_iinc, "wide and narrow iinc render alike");
    }

    #[test]
    fn parentheses_in_reference_types_are_part_of_the_class_name() {
        let (params, result) = method_params("(Lpkg/A)B;[Lpkg/C(D;J)Lpkg/R)S;");
        assert_eq!(params, ["pkg.A)B", "pkg.C(D[]", "long"]);
        assert_eq!(result, "pkg.R)S");
    }

    #[test]
    fn object_arrays_reference_the_component_class() {
        let cf = array_reference_class("java/lang/String", "[[Ljava/lang/String;");
        let (refs, more) = references(&cf, "java/lang/String", None, 10);
        assert!(!more);
        assert_eq!(refs.len(), 2, "{refs:?}");
        assert_eq!((refs[0].instruction, refs[0].pc), ("anewarray", 1));
        assert_eq!((refs[1].instruction, refs[1].pc), ("multianewarray", 2));
        assert_eq!(refs[1].target, "java.lang.String[][]");
        let (limited, more) = references(&cf, "java/lang/String", None, 1);
        assert_eq!(limited, refs[..1]);
        assert!(more);
        assert_eq!(references(&cf, "java/lang/String", Some("grid"), 10), (Vec::new(), false));
        assert_eq!(references(&cf, "java/lang/Integer", None, 10), (Vec::new(), false));
    }

    #[test]
    fn array_components_keep_class_names_beginning_with_l() {
        for component in ["Leaf", "LLeaf"] {
            let cf = array_reference_class(component, &format!("[[L{component};"));
            let (refs, more) = references(&cf, component, None, 10);
            assert_eq!(refs.len(), 2, "{component}: {refs:?}");
            assert!(!more);
        }
    }

    #[test]
    fn primitive_arrays_do_not_reference_a_class_named_after_the_descriptor() {
        let cf = array_reference_class("I", "[[I");
        let (refs, more) = references(&cf, "I", None, 10);
        assert!(!more);
        assert_eq!(refs.len(), 1, "{refs:?}");
        assert_eq!(refs[0].instruction, "anewarray");
    }

    #[test]
    fn parses_fixture() {
        let data = fx::hello_class();
        let cf = parse(&data).unwrap();
        assert!(cf.warnings.is_empty(), "{:?}", cf.warnings);
        assert_eq!(cf.this_class, "com/example/Hello");
        assert_eq!(cf.super_class.as_deref(), Some("java/lang/Object"));
        assert_eq!(cf.interfaces, vec!["java/lang/Runnable"]);
        assert_eq!(cf.source_file.as_deref(), Some("Hello.java"));
        assert!(cf.version.major >= 45);
        // field
        let f = cf.fields.iter().find(|f| f.name == "count").unwrap();
        assert_eq!(field_type(&f.descriptor), "int");
        // run() loads a string and calls println
        let run = cf.methods.iter().find(|m| m.name == "run").unwrap();
        assert_eq!(cf.method_signature(run), "public void run()");
        let code = run.code.as_ref().unwrap();
        let (ins, complete) = java_ops::decode(&code.bytecode, 1000);
        assert!(complete, "{ins:?}");
        let text: Vec<String> = ins.iter().map(|i| cf.format_insn(i)).collect();
        assert!(text.iter().any(|t| t == "getstatic java.lang.System.out:java.io.PrintStream"), "{text:?}");
        assert!(text.iter().any(|t| t.starts_with("ldc \"Hello")), "{text:?}");
        assert!(text.iter().any(|t| t == "invokevirtual java.io.PrintStream.println(Ljava/lang/String;)V"), "{text:?}");
        // references to System from this class
        let (refs, more) = references(&cf, "java/lang/System", None, 100);
        assert!(!more);
        assert!(refs.iter().any(|r| r.kind == "field" && r.target.contains("out")), "{refs:?}");
    }

    #[test]
    fn helpers() {
        assert_eq!(internal_to_dotted("java/lang/String"), "java.lang.String");
        assert_eq!(internal_to_dotted("[Ljava/lang/String;"), "java.lang.String[]");
        assert_eq!(method_params("(Ljava/lang/String;I)V"), (vec!["java.lang.String".to_string(), "int".to_string()], "void".to_string()));
        assert_eq!(method_params("()I"), (Vec::new(), "int".to_string()));
        assert_eq!(Version { major: 52, minor: 0 }.java_label(), "Java 8");
        assert_eq!(Version { major: 65, minor: 0 }.java_label(), "Java 21");
        assert_eq!(decode_mutf8(&[0xc0, 0x80, 0x41]), "\0A");
    }

    #[test]
    fn acc_super_is_reported_when_it_is_the_only_class_flag() {
        // JVMS: 0x0020 (ACC_SUPER) alone is still a class flag, and javap prints
        // `flags: (0x0020) ACC_SUPER` for a package-private class with no others.
        let lone = access_flags(0x0020, AccessKind::Class);
        assert!(lone.contains(&"super"), "{lone:?}");
        // A normal class (0x0021 = public|super) keeps ACC_SUPER hidden, reporting only public.
        let normal = access_flags(0x0021, AccessKind::Class);
        assert!(normal.contains(&"public"), "{normal:?}");
        assert!(!normal.contains(&"super"), "{normal:?}");
    }

    #[test]
    fn acc_super_ignores_unmapped_class_bits() {
        // 0x0040 has no class meaning, so 0x0060 still has ACC_SUPER as its only flag of note.
        assert_eq!(access_flags(0x0060, AccessKind::Class), ["super"]);
        assert_eq!(access_flags(0x0120, AccessKind::Class), ["super"]);
        // A mapped flag alongside it still hides ACC_SUPER.
        assert_eq!(access_flags(0x0061, AccessKind::Class), ["public"]);
    }

    #[test]
    fn hostile() {
        let data = fx::hello_class();
        let walk = |cf: &ClassFile| {
            let _ = cf.name_dotted();
            for m in cf.methods.iter().chain(&cf.fields) {
                let _ = cf.method_signature(m);
                if let Some(code) = &m.code {
                    let (ins, _) = java_ops::decode(&code.bytecode, 10_000);
                    for i in &ins {
                        let _ = cf.format_insn(i);
                    }
                }
            }
            let _ = references(cf, "java/lang/System", None, 100);
        };
        for m in crate::test_support::mutations(&data) {
            if let Ok(cf) = parse(&m) {
                walk(&cf);
            }
        }
        for len in 0..data.len() {
            if let Ok(cf) = parse(&data[..len]) {
                walk(&cf);
            }
        }
        for seed in 0..64 {
            let mut n = crate::test_support::noise(seed, 2048);
            n[..4].copy_from_slice(&[0xca, 0xfe, 0xba, 0xbe]);
            n[6] = 0;
            n[7] = 52;
            if let Ok(cf) = parse(&n) {
                walk(&cf);
            }
        }
    }
    #[test]
    fn methodhandle_constant_resolves_target() {
        let hex = "cafebabe00000037000c010007702f4d484d696e0700010100106a6176612f6c616e672f4f626a656374070003010006746172676574010003282956010001680c000500060a000200080f060009010004436f64650021000200040000000000020009000500060001000b0000000d0000000000000001b1000000000009000700060001000b000000100001000000000004120a57b1000000000000";
        let mut bytes = Vec::with_capacity(hex.len() / 2);
        for i in (0..hex.len()).step_by(2) {
            bytes.push(u8::from_str_radix(&hex[i..i + 2], 16).unwrap());
        }
        let cf = parse(&bytes).unwrap();
        assert!(cf.warnings.is_empty(), "{:?}", cf.warnings);
        let h = cf.methods.iter().find(|m| m.name == "h").unwrap();
        let code = h.code.as_ref().unwrap();
        let (ins, complete) = java_ops::decode(&code.bytecode, 1000);
        assert!(complete, "{ins:?}");
        let text: Vec<String> = ins.iter().map(|i| cf.format_insn(i)).collect();
        assert!(text.iter().any(|t| t.contains("MethodHandle(REF_invokeStatic") && t.contains("p.MHMin.target:()V")), "{text:?}");
    }

    #[test]
    fn methodhandle_with_unresolvable_target_parts_uses_kind_fallback() {
        use Const::*;
        // #1 owner name, #2 Class(#1), #3 member name, #4 descriptor, #5 NameAndType(#3, #4),
        // #6 Integer, #7 Class(#6), #8 NameAndType(#6, #4), #9 NameAndType(#3, #6).
        let base = vec![
            Unusable,
            Utf8("p/Owner".into()),
            Class(1),
            Utf8("target".into()),
            Utf8("()V".into()),
            NameAndType(3, 4),
            Integer(7),
            Class(6),
            NameAndType(6, 4),
            NameAndType(3, 6),
        ];
        let show = |target: Const| {
            let mut pool = base.clone();
            pool.push(target); // #10
            pool.push(MethodHandle(6, 10)); // #11
            const_display(&pool, 11)
        };
        // A valid target keeps the detailed form.
        assert_eq!(show(MethodRef(2, 5)), "MethodHandle(REF_invokeStatic p.Owner.target:()V)");
        // Owner is not a Class, owner Class name is not Utf8, member name or descriptor is not Utf8.
        for target in [MethodRef(6, 5), MethodRef(7, 5), MethodRef(2, 8), MethodRef(2, 9), MethodRef(99, 5)] {
            assert_eq!(show(target.clone()), "MethodHandle(kind 6)", "{target:?}");
        }
    }
}
