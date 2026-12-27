//! The install-time policy gate from `ABI.md` section 2. It reads the package bytes with
//! `wasmparser` only. No guest code runs. Every violation is listed, not just the first. The one
//! exception is a package over `MAX_PACKAGE_BYTES`, which gets `PackageTooLarge` alone.

use std::fmt;

use wasmparser::{CompositeInnerType, ExternalKind, FuncType, Parser, Payload, TypeRef, ValType, Validator, WasmFeatures};

use crate::manifest::{Feature, Manifest, ManifestError};
use crate::ops::Op;

pub const MAX_PACKAGE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_FUNCTIONS: usize = 10_000;
pub const MAX_TABLES: usize = 4;
pub const MAX_TABLE_ELEMENTS: u64 = 100_000;
pub const MANIFEST_SECTION: &str = "craft.manifest";

/// What this host and engine can offer. Defaults match `ABI.md` section 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostPolicy {
    /// Largest declared memory maximum accepted, in MiB.
    pub memory_cap_mb: u32,
    /// True when the engine reports `SIMD128`. Off until the engine passes its conformance tests.
    pub simd128: bool,
    /// The legacy v1 ABIs this host accepts. Empty by default: an app that never shipped legacy
    /// plugins refuses them. A legacy module still has to pass the resource, feature and import rules.
    pub legacy: &'static [LegacyAbi],
}

impl HostPolicy {
    pub const fn native() -> HostPolicy {
        HostPolicy { memory_cap_mb: 1024, simd128: false, legacy: &[] }
    }

    /// The same policy, accepting these legacy ABIs.
    pub const fn with_legacy(self, legacy: &'static [LegacyAbi]) -> HostPolicy {
        HostPolicy { legacy, ..self }
    }

    pub const fn web() -> HostPolicy {
        HostPolicy { memory_cap_mb: 256, simd128: false, legacy: &[] }
    }
}

impl Default for HostPolicy {
    fn default() -> Self {
        HostPolicy::native()
    }
}

/// A v1 plugin ABI that loads through a shim. It meets the size, feature and import rules but has no manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LegacyAbi {
    Effectcraft,
    Photocraft,
    Vectorcraft,
}

impl LegacyAbi {
    pub fn export_prefix(self) -> &'static str {
        match self {
            LegacyAbi::Effectcraft => "ec_",
            LegacyAbi::Photocraft => "pc_",
            LegacyAbi::Vectorcraft => "vc_",
        }
    }

    const ALL: [LegacyAbi; 3] = [LegacyAbi::Effectcraft, LegacyAbi::Photocraft, LegacyAbi::Vectorcraft];
}

/// A proposal the gate refuses to let through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForbiddenFeature {
    RelaxedSimd,
    Threads,
    Memory64,
    Gc,
    Exceptions,
    TailCall,
    MultiMemory,
    /// SIMD that the manifest did not request or the host cannot run.
    Simd128,
}

/// One broken rule.
#[derive(Clone, Debug, PartialEq)]
pub enum Violation {
    PackageTooLarge {
        bytes: usize,
    },
    /// The bytes do not parse as a core module.
    Malformed(String),
    /// The module parses but fails validation for a reason the gate cannot name.
    InvalidModule(String),
    Feature(ForbiddenFeature),
    ManifestMissing,
    ManifestDuplicate,
    ManifestInvalid(ManifestError),
    UnknownOp(String),
    /// The manifest asks for `simd128` and this engine does not report it.
    Simd128Unsupported,
    MemoryCount {
        count: usize,
    },
    MemoryNotExported,
    MemoryMaxMissing,
    MemoryMaxTooLarge {
        max_bytes: u128,
        limit_bytes: u128,
    },
    TooManyTables {
        count: usize,
    },
    /// A table declares no maximum, so `table.grow` could take it past the cap.
    TableMaxMissing {
        index: usize,
    },
    TableTooLarge {
        index: usize,
        elements: u64,
    },
    TooManyFunctions {
        count: usize,
    },
    StartFunction,
    ExtraImport {
        module: String,
        name: String,
    },
    WrongImportSignature {
        found: String,
    },
    MissingExport {
        name: &'static str,
    },
    WrongExportKind {
        name: &'static str,
    },
    WrongExportSignature {
        name: &'static str,
        found: String,
        expected: String,
    },
    /// Exports from more than one legacy family (`ec_`, `pc_`, `vc_`).
    MixedLegacyPrefixes,
    /// The module uses a legacy ABI and this host does not accept it.
    LegacyNotAllowed(LegacyAbi),
}

impl Violation {
    /// The message before cleaning. Import names, op names and serde text come from the package.
    fn raw_message(&self) -> String {
        use std::fmt::Write as _;
        let mut f = String::new();
        let _ = match self {
            Violation::PackageTooLarge { bytes } => write!(f, "package is {bytes} bytes, cap is {MAX_PACKAGE_BYTES}"),
            Violation::Malformed(m) => write!(f, "malformed module: {m}"),
            Violation::InvalidModule(m) => write!(f, "invalid module: {m}"),
            Violation::Feature(x) => write!(f, "module uses a rejected feature: {x:?}"),
            Violation::ManifestMissing => write!(f, "custom section {MANIFEST_SECTION} is missing"),
            Violation::ManifestDuplicate => write!(f, "custom section {MANIFEST_SECTION} appears more than once"),
            Violation::ManifestInvalid(e) => write!(f, "{e}"),
            Violation::UnknownOp(n) => write!(f, "requires.ops names unknown op {n:?}"),
            Violation::Simd128Unsupported => f.write_str("manifest requires simd128 and this engine does not report it"),
            Violation::MemoryCount { count } => write!(f, "module has {count} memories, exactly 1 is required"),
            Violation::MemoryNotExported => f.write_str("the memory is not exported as \"memory\""),
            Violation::MemoryMaxMissing => f.write_str("memory has no declared maximum"),
            Violation::MemoryMaxTooLarge { max_bytes, limit_bytes } => {
                write!(f, "memory maximum {max_bytes} bytes exceeds the limit {limit_bytes} bytes")
            }
            Violation::TooManyTables { count } => write!(f, "module has {count} tables, at most {MAX_TABLES} allowed"),
            Violation::TableMaxMissing { index } => {
                write!(f, "table {index} has no declared maximum, so table.grow could pass the {MAX_TABLE_ELEMENTS} element cap")
            }
            Violation::TableTooLarge { index, elements } => write!(f, "table {index} has {elements} elements, at most {MAX_TABLE_ELEMENTS} allowed"),
            Violation::TooManyFunctions { count } => write!(f, "module has {count} functions, at most {MAX_FUNCTIONS} allowed"),
            Violation::StartFunction => f.write_str("module has a start function"),
            Violation::ExtraImport { module, name } => write!(f, "import {module}.{name} is not allowed"),
            Violation::WrongImportSignature { found } => write!(f, "craft_host.call has signature {found}, expected (i32 i32 i32 i32 i32) -> i64"),
            Violation::MissingExport { name } => write!(f, "required export {name} is missing"),
            Violation::WrongExportKind { name } => write!(f, "export {name} has the wrong kind"),
            Violation::WrongExportSignature { name, found, expected } => write!(f, "export {name} has signature {found}, expected {expected}"),
            Violation::MixedLegacyPrefixes => f.write_str("exports mix ec_, pc_ and vc_ prefixes"),
            Violation::LegacyNotAllowed(abi) => {
                write!(f, "exports use the legacy {} prefix and this host does not accept legacy plugins", abi.export_prefix())
            }
        };
        f
    }
}

impl fmt::Display for Violation {
    /// Plugin bytes reach these messages, so they get the same rule as manifest text: no control,
    /// bidi or zero-width character, one line, bounded length.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::text::clean_notice(&self.raw_message()))
    }
}

/// The gate result. `violations` is empty exactly when the package may load.
#[derive(Clone, Debug, PartialEq)]
pub struct PolicyReport {
    pub violations: Vec<Violation>,
    /// Set when the exports carry a legacy prefix and the host accepts that ABI. The package then
    /// skips the export and manifest checks, but still meets the import rule (no imports), the
    /// size, memory count, table and function caps and the feature allow list.
    pub legacy: Option<LegacyAbi>,
    /// Set when the manifest parsed and validated.
    pub manifest: Option<Manifest>,
}

impl PolicyReport {
    pub fn is_accepted(&self) -> bool {
        self.violations.is_empty()
    }
}

/// Signature as text, for violation messages.
fn sig_text(params: &[ValType], results: &[ValType]) -> String {
    let list = |v: &[ValType]| v.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(" ");
    format!("({}) -> ({})", list(params), list(results))
}

fn ft_text(f: &FuncType) -> String {
    sig_text(f.params(), f.results())
}

struct ExpectedExport {
    name: &'static str,
    params: &'static [ValType],
    results: &'static [ValType],
}

const I32: ValType = ValType::I32;
const I64: ValType = ValType::I64;

const CRAFT_ABI: ExpectedExport = ExpectedExport { name: "craft_abi", params: &[], results: &[I32] };
const CRAFT_ALLOC: ExpectedExport = ExpectedExport { name: "craft_alloc", params: &[I32, I32], results: &[I32] };
const CRAFT_FREE: ExpectedExport = ExpectedExport { name: "craft_free", params: &[I32, I32, I32], results: &[] };
const CRAFT_INVOKE: ExpectedExport = ExpectedExport { name: "craft_invoke", params: &[I32, I32, I32, I32, I32], results: &[I64] };
const CRAFT_PROCESS: ExpectedExport = ExpectedExport { name: "craft_process", params: &[I32, I32], results: &[I32] };
const CRAFT_STATE_SAVE: ExpectedExport = ExpectedExport { name: "craft_state_save", params: &[I32], results: &[I32] };
const CRAFT_STATE_LOAD: ExpectedExport = ExpectedExport { name: "craft_state_load", params: &[I32, I32, I32, I32], results: &[I32] };

/// Facts gathered in one pass over the module sections.
#[derive(Default)]
struct Facts<'a> {
    types: Vec<Option<FuncType>>,
    /// Type index of every function in index space order (imports first).
    func_types: Vec<u32>,
    imports: Vec<(&'a str, &'a str, TypeRef)>,
    memories: Vec<wasmparser::MemoryType>,
    tables: Vec<wasmparser::TableType>,
    exports: Vec<(&'a str, ExternalKind, u32)>,
    has_start: bool,
    manifests: Vec<&'a [u8]>,
}

fn gather<'a>(bytes: &'a [u8]) -> Result<Facts<'a>, String> {
    let mut facts = Facts::default();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(|e| e.to_string())? {
            Payload::TypeSection(reader) => {
                for group in reader {
                    for ty in group.map_err(|e| e.to_string())?.into_types() {
                        facts.types.push(match ty.composite_type.inner {
                            CompositeInnerType::Func(f) => Some(f),
                            _ => None,
                        });
                    }
                }
            }
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import.map_err(|e| e.to_string())?;
                    match import.ty {
                        TypeRef::Func(t) | TypeRef::FuncExact(t) => facts.func_types.push(t),
                        TypeRef::Memory(m) => facts.memories.push(m),
                        TypeRef::Table(t) => facts.tables.push(t),
                        _ => {}
                    }
                    facts.imports.push((import.module, import.name, import.ty));
                }
            }
            Payload::FunctionSection(reader) => {
                for t in reader {
                    facts.func_types.push(t.map_err(|e| e.to_string())?);
                }
            }
            Payload::TableSection(reader) => {
                for t in reader {
                    facts.tables.push(t.map_err(|e| e.to_string())?.ty);
                }
            }
            Payload::MemorySection(reader) => {
                for m in reader {
                    facts.memories.push(m.map_err(|e| e.to_string())?);
                }
            }
            Payload::ExportSection(reader) => {
                for e in reader {
                    let e = e.map_err(|e| e.to_string())?;
                    facts.exports.push((e.name, e.kind, e.index));
                }
            }
            Payload::StartSection { .. } => facts.has_start = true,
            Payload::CustomSection(reader) if reader.name() == MANIFEST_SECTION => facts.manifests.push(reader.data()),
            _ => {}
        }
    }
    Ok(facts)
}

fn legacy_of(facts: &Facts<'_>) -> Result<Option<LegacyAbi>, ()> {
    let mut found: Option<LegacyAbi> = None;
    for (name, _, _) in &facts.exports {
        if let Some(abi) = LegacyAbi::ALL.into_iter().find(|a| name.starts_with(a.export_prefix())) {
            match found {
                Some(prev) if prev != abi => return Err(()),
                _ => found = Some(abi),
            }
        }
    }
    Ok(found)
}

fn func_type<'a>(facts: &'a Facts<'_>, func_index: u32) -> Option<&'a FuncType> {
    let ty = *facts.func_types.get(func_index as usize)?;
    facts.types.get(ty as usize)?.as_ref()
}

fn check_export(facts: &Facts<'_>, want: &ExpectedExport, required: bool, out: &mut Vec<Violation>) {
    let Some((_, kind, index)) = facts.exports.iter().find(|(n, _, _)| *n == want.name) else {
        if required {
            out.push(Violation::MissingExport { name: want.name });
        }
        return;
    };
    if *kind != ExternalKind::Func {
        out.push(Violation::WrongExportKind { name: want.name });
        return;
    }
    let expected = sig_text(want.params, want.results);
    match func_type(facts, *index) {
        Some(f) if f.params() == want.params && f.results() == want.results => {}
        Some(f) => out.push(Violation::WrongExportSignature { name: want.name, found: ft_text(f), expected }),
        None => out.push(Violation::WrongExportSignature { name: want.name, found: "unresolvable".to_owned(), expected }),
    }
}

/// The caps every package meets, legacy or not: tables, function count, and (legacy only here, the
/// craft-abi 1 path checks memory itself) the memory count.
fn check_resource_caps(facts: &Facts<'_>, legacy: bool, out: &mut Vec<Violation>) {
    if legacy && facts.memories.len() > 1 {
        out.push(Violation::MemoryCount { count: facts.memories.len() });
    }
    if facts.tables.len() > MAX_TABLES {
        out.push(Violation::TooManyTables { count: facts.tables.len() });
    }
    for (index, t) in facts.tables.iter().enumerate() {
        // `table.grow` is allowed, so a table with no maximum has no bound. Memory has the same rule.
        let Some(maximum) = t.maximum else {
            out.push(Violation::TableMaxMissing { index });
            continue;
        };
        let elements = maximum.max(t.initial);
        if elements > MAX_TABLE_ELEMENTS {
            out.push(Violation::TableTooLarge { index, elements });
        }
    }
    if facts.func_types.len() > MAX_FUNCTIONS {
        out.push(Violation::TooManyFunctions { count: facts.func_types.len() });
    }
}

fn check_structure(facts: &Facts<'_>, manifest: Option<&Manifest>, host: &HostPolicy, out: &mut Vec<Violation>) {
    // Memory: exactly one, exported as `memory`, bounded maximum.
    if facts.memories.len() != 1 {
        out.push(Violation::MemoryCount { count: facts.memories.len() });
    }
    match facts.exports.iter().find(|(n, _, _)| *n == "memory") {
        Some((_, ExternalKind::Memory, _)) => {}
        _ => out.push(Violation::MemoryNotExported),
    }
    let mut limit_mb = u64::from(host.memory_cap_mb);
    if let Some(m) = manifest.and_then(|m| m.limits.as_ref()).and_then(|l| l.memory_mb) {
        limit_mb = limit_mb.min(u64::from(m));
    }
    let limit_bytes = u128::from(limit_mb) * 1024 * 1024;
    for mem in &facts.memories {
        match mem.maximum {
            None => out.push(Violation::MemoryMaxMissing),
            Some(max_pages) => {
                // The reader limits the exponent today. The gate does not rely on that: a shift or a
                // product that does not fit `u128` counts as larger than any cap.
                let page = 1u128.checked_shl(mem.page_size_log2.unwrap_or(16)).unwrap_or(u128::MAX);
                let max_bytes = u128::from(max_pages).saturating_mul(page);
                if max_bytes > limit_bytes {
                    out.push(Violation::MemoryMaxTooLarge { max_bytes, limit_bytes });
                }
            }
        }
    }

    check_resource_caps(facts, false, out);
    if facts.has_start {
        out.push(Violation::StartFunction);
    }

    // Imports: exactly craft_host.call (i32 x5) -> i64, or none.
    let want_import = FuncType::new([I32, I32, I32, I32, I32], [I64]);
    for (module, name, ty) in &facts.imports {
        if *module != "craft_host" || *name != "call" {
            out.push(Violation::ExtraImport { module: (*module).to_owned(), name: (*name).to_owned() });
            continue;
        }
        match ty {
            TypeRef::Func(t) | TypeRef::FuncExact(t) => match facts.types.get(*t as usize).and_then(Option::as_ref) {
                Some(f) if *f == want_import => {}
                Some(f) => out.push(Violation::WrongImportSignature { found: ft_text(f) }),
                None => out.push(Violation::WrongImportSignature { found: "unresolvable".to_owned() }),
            },
            _ => out.push(Violation::ExtraImport { module: (*module).to_owned(), name: (*name).to_owned() }),
        }
    }

    // Exports: section 3.
    let (control, data) = manifest.map_or((false, false), |m| {
        (m.contributions.iter().any(|c| c.kind.is_control_plane()), m.contributions.iter().any(|c| c.kind.is_data_plane()))
    });
    for want in [&CRAFT_ABI, &CRAFT_ALLOC, &CRAFT_FREE] {
        check_export(facts, want, true, out);
    }
    check_export(facts, &CRAFT_INVOKE, control, out);
    check_export(facts, &CRAFT_PROCESS, data, out);
    check_export(facts, &CRAFT_STATE_SAVE, false, out);
    check_export(facts, &CRAFT_STATE_LOAD, false, out);
}

fn check_manifest(facts: &Facts<'_>, host: &HostPolicy, out: &mut Vec<Violation>) -> Option<Manifest> {
    let data = match facts.manifests.as_slice() {
        [] => {
            out.push(Violation::ManifestMissing);
            return None;
        }
        [one] => *one,
        [first, ..] => {
            out.push(Violation::ManifestDuplicate);
            first
        }
    };
    let manifest = match Manifest::parse(data) {
        Ok(m) => m,
        Err(e) => {
            out.push(Violation::ManifestInvalid(e));
            return None;
        }
    };
    if let Some(req) = &manifest.requires {
        for name in &req.ops {
            if Op::from_name(name).is_none() {
                out.push(Violation::UnknownOp(name.clone()));
            }
        }
        if req.features.contains(&Feature::Simd128) && !host.simd128 {
            out.push(Violation::Simd128Unsupported);
        }
    }
    Some(manifest)
}

fn allowed_features(manifest: Option<&Manifest>, host: &HostPolicy) -> WasmFeatures {
    let mut f = WasmFeatures::MUTABLE_GLOBAL
        | WasmFeatures::SATURATING_FLOAT_TO_INT
        | WasmFeatures::SIGN_EXTENSION
        | WasmFeatures::REFERENCE_TYPES
        // wasmparser asks for this flag to accept `externref`. Struct and array types and the
        // instructions that use them stay behind `GC`, which is not allowed.
        | WasmFeatures::GC_TYPES
        | WasmFeatures::MULTI_VALUE
        | WasmFeatures::BULK_MEMORY
        | WasmFeatures::FLOATS;
    let wants_simd = manifest.and_then(|m| m.requires.as_ref()).is_some_and(|r| r.features.contains(&Feature::Simd128));
    if wants_simd && host.simd128 {
        f |= WasmFeatures::SIMD;
    }
    f
}

/// Every feature the gate refuses, as the wasmparser flags that switch it on. `Simd128` also lists
/// `RELAXED_SIMD`, because relaxed SIMD does not validate without plain SIMD.
const FORBIDDEN: [(ForbiddenFeature, WasmFeatures); 8] = [
    (ForbiddenFeature::Simd128, WasmFeatures::SIMD.union(WasmFeatures::RELAXED_SIMD)),
    (ForbiddenFeature::RelaxedSimd, WasmFeatures::RELAXED_SIMD),
    (ForbiddenFeature::Threads, WasmFeatures::THREADS),
    (ForbiddenFeature::Memory64, WasmFeatures::MEMORY64),
    (ForbiddenFeature::Gc, WasmFeatures::GC.union(WasmFeatures::FUNCTION_REFERENCES)),
    (ForbiddenFeature::Exceptions, WasmFeatures::EXCEPTIONS),
    (ForbiddenFeature::TailCall, WasmFeatures::TAIL_CALL),
    (ForbiddenFeature::MultiMemory, WasmFeatures::MULTI_MEMORY),
];

/// Validate with the allowed features. On failure, name every refused feature the module uses.
///
/// First the module is validated with all refused features switched on. If that fails, the module
/// is broken for another reason (`InvalidModule`). If it passes, each feature is switched off in
/// turn, with the rest left on, and the module uses that feature when it then fails. One probe per
/// feature, so a module that uses two reports both.
fn check_features(bytes: &[u8], allowed: WasmFeatures, out: &mut Vec<Violation>) {
    let first = match Validator::new_with_features(allowed).validate_all(bytes) {
        Ok(_) => return,
        Err(e) => e,
    };
    let everything = FORBIDDEN.iter().fold(allowed, |all, (_, flags)| all | *flags);
    if Validator::new_with_features(everything).validate_all(bytes).is_err() {
        out.push(Violation::InvalidModule(first.to_string()));
        return;
    }
    let uses = |flags: WasmFeatures| Validator::new_with_features((everything & !flags) | allowed).validate_all(bytes).is_err();
    let relaxed = uses(WasmFeatures::RELAXED_SIMD);
    let before = out.len();
    for (feature, flags) in FORBIDDEN {
        let used = match feature {
            // Relaxed SIMD instructions need plain SIMD enabled, so a module that has only relaxed
            // ones also fails with plain SIMD off. Name that module by the relaxed feature alone.
            ForbiddenFeature::Simd128 => !relaxed && uses(flags),
            ForbiddenFeature::RelaxedSimd => relaxed,
            _ => uses(flags),
        };
        if used {
            out.push(Violation::Feature(feature));
        }
    }
    if out.len() == before {
        // Valid with everything on and with each feature off, so only a combination of features
        // needs them. Refuse it under its first error.
        out.push(Violation::InvalidModule(first.to_string()));
    }
}

/// The checks a legacy-shaped module gets, whether its host accepts the ABI or not: the import
/// rule (a legacy module has no imports, and `is_accepted` means the same here as on the native
/// path), the resource caps, and the feature allow list. A legacy module has no manifest to ask for
/// `simd128`, so it gets the base set.
fn legacy_common_checks(facts: &Facts, bytes: &[u8], host: &HostPolicy, out: &mut Vec<Violation>) {
    for (module, name, _) in &facts.imports {
        out.push(Violation::ExtraImport { module: (*module).to_owned(), name: (*name).to_owned() });
    }
    check_resource_caps(facts, true, out);
    check_features(bytes, allowed_features(None, host), out);
}

/// Run the gate on a package. Always returns a report. Never panics on hostile input.
///
/// The report lists every violation, with one exception. A package over `MAX_PACKAGE_BYTES` is
/// refused with `PackageTooLarge` alone, before any parsing or validation.
pub fn check_package(bytes: &[u8], host: &HostPolicy) -> PolicyReport {
    let mut report = PolicyReport { violations: Vec::new(), legacy: None, manifest: None };
    if bytes.len() > MAX_PACKAGE_BYTES {
        report.violations.push(Violation::PackageTooLarge { bytes: bytes.len() });
        return report;
    }
    let facts = match gather(bytes) {
        Ok(f) => f,
        Err(m) => {
            report.violations.push(Violation::Malformed(m));
            return report;
        }
    };
    match legacy_of(&facts) {
        Ok(Some(abi)) => {
            if !host.legacy.contains(&abi) {
                // The refusal is one violation. The rules that hold for any module run too, so the
                // report is complete.
                report.violations.push(Violation::LegacyNotAllowed(abi));
                legacy_common_checks(&facts, bytes, host, &mut report.violations);
                return report;
            }
            // A legacy prefix changes the export names the shim wants, not the resource caps, the
            // feature allow list or the import rule. A legacy module has no imports: the shim
            // refuses them, and `is_accepted` means the same on this path as on the native one. A
            // start function runs under the shim's fuel and wall clock.
            report.legacy = Some(abi);
            legacy_common_checks(&facts, bytes, host, &mut report.violations);
            return report;
        }
        Ok(None) => {}
        Err(()) => {
            report.violations.push(Violation::MixedLegacyPrefixes);
            // The prefix mix is one violation. The rules that hold for any module run too, so the
            // author hears about an import, a table or a feature in the same report.
            legacy_common_checks(&facts, bytes, host, &mut report.violations);
            return report;
        }
    }
    report.manifest = check_manifest(&facts, host, &mut report.violations);
    check_structure(&facts, report.manifest.as_ref(), host, &mut report.violations);
    check_features(bytes, allowed_features(report.manifest.as_ref(), host), &mut report.violations);
    report
}
