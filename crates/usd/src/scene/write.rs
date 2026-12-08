//! Writers for neutral [`UsdLayer`] scenes: `.usda` text and `.usdc` Crate binary (0.8.0).

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::codec::{self, ty};
use crate::compress;
use crate::integers::{self, Width};
use crate::scene::{MAX_DECODED_BYTES, Result, SceneError, Specifier, UsdArc, UsdAttr, UsdLayer, UsdPrim, UsdValue, UsdVariantSet};

const VERSION: [u8; 3] = [0, 8, 0];
const SPEC_ATTRIBUTE: i64 = 1;
const SPEC_PRIM: i64 = 6;
const SPEC_PSEUDO_ROOT: i64 = 7;
const SPEC_RELATIONSHIP: i64 = 8;
const SPEC_VARIANT: i64 = 10;
const SPEC_VARIANT_SET: i64 = 11;
/// List-op header bits.
const LIST_EXPLICIT: u8 = 0b11;
const LIST_PREPENDED: u8 = 1 << 5;

fn rep(t: u8, flags: u64, payload: u64) -> u64 {
    (u64::from(t) << 48) | flags | (payload & codec::PAYLOAD_MASK)
}

fn compress_block(input: &[u8]) -> Result<Vec<u8>> {
    compress::compress(input, MAX_DECODED_BYTES).map_err(|e| SceneError::Malformed(e.to_string()))
}

fn encode_ints(values: &[i64]) -> Result<Vec<u8>> {
    integers::encode(values, Width::I32, MAX_DECODED_BYTES).map_err(|e| SceneError::Malformed(e.to_string()))
}

/// Text of a value as `.usda` writes it.
fn usda_value(s: &mut String, v: &UsdValue) {
    let tuple = |s: &mut String, c: &[f32]| {
        s.push('(');
        for (i, x) in c.iter().enumerate() {
            let _ = write!(s, "{}{x}", if i > 0 { ", " } else { "" });
        }
        s.push(')');
    };
    let list = |s: &mut String, n: usize, item: &mut dyn FnMut(&mut String, usize)| {
        s.push('[');
        for i in 0..n {
            if i > 0 {
                s.push_str(", ");
            }
            item(s, i);
        }
        s.push(']');
    };
    match v {
        UsdValue::Token(t) | UsdValue::Str(t) => {
            let _ = write!(s, "\"{t}\"");
        }
        UsdValue::Int(i) => {
            let _ = write!(s, "{i}");
        }
        UsdValue::Double(d) => {
            let _ = write!(s, "{d}");
        }
        UsdValue::Asset(a) => s.push_str(&asset_text(a)),
        UsdValue::Target(p) => {
            let _ = write!(s, "<{p}>");
        }
        UsdValue::Float4(c) => tuple(s, c),
        UsdValue::Ints(v) => list(s, v.len(), &mut |s, i| {
            let _ = write!(s, "{}", v.get(i).copied().unwrap_or_default());
        }),
        UsdValue::Vec2fs(v) => list(s, v.len(), &mut |s, i| tuple(s, v.get(i).map_or(&[][..], |x| &x[..]))),
        UsdValue::Vec3fs(v) => list(s, v.len(), &mut |s, i| tuple(s, v.get(i).map_or(&[][..], |x| &x[..]))),
        UsdValue::Bool(b) => {
            let _ = write!(s, "{b}");
        }
        UsdValue::Float(x) => {
            let _ = write!(s, "{x}");
        }
        UsdValue::Vec3d(v) => double_tuple(s, v),
        UsdValue::Quatf(q) => tuple(s, q),
        UsdValue::Matrix4d(m) => {
            s.push_str("( ");
            for (i, row) in m.iter().enumerate() {
                if i > 0 {
                    s.push_str(", ");
                }
                double_tuple(s, row);
            }
            s.push_str(" )");
        }
    }
}

fn double_tuple(s: &mut String, c: &[f64]) {
    s.push('(');
    for (i, x) in c.iter().enumerate() {
        let _ = write!(s, "{}{x}", if i > 0 { ", " } else { "" });
    }
    s.push(')');
}

fn specifier_word(s: Specifier) -> &'static str {
    match s {
        Specifier::Def => "def",
        Specifier::Over => "over",
        Specifier::Class => "class",
    }
}

/// `@asset@`, or `@@@asset@@@` (with `@@@` escaped as `\@@@`) when the asset contains `@`.
fn asset_text(asset: &str) -> String {
    if asset.contains('@') { format!("@@@{}@@@", asset.replace("@@@", "\\@@@")) } else { format!("@{asset}@") }
}

/// `@asset@` or `@asset@</Prim>`.
fn arc_text(a: &UsdArc) -> String {
    match &a.prim {
        Some(p) => format!("{}<{p}>", asset_text(&a.asset)),
        None => asset_text(&a.asset),
    }
}

/// A list op's text: one item bare, several in brackets.
fn arc_list(arcs: &[UsdArc]) -> String {
    match arcs {
        [one] => arc_text(one),
        many => format!("[{}]", many.iter().map(arc_text).collect::<Vec<_>>().join(", ")),
    }
}

/// An attribute or relationship line (and an attribute's `timeSamples` line) at `pad`.
fn usda_attr(s: &mut String, a: &UsdAttr, pad: &str) {
    let rel = a.type_name == "rel";
    let decl = if rel {
        format!("rel {}", a.name)
    } else {
        format!("{}{} {}", if a.uniform { "uniform " } else { "" }, a.type_name, a.name)
    };
    // A relationship cannot carry time samples: they are left out, as the `.usdc` writer does.
    let samples: &[(f64, UsdValue)] = if rel { &[] } else { &a.samples };
    // A samples-only attribute still gets a declaration (with no default) for its metadata.
    let has_default = a.connect.is_some() || a.value.is_some() || samples.is_empty() || a.interpolation.is_some();
    if has_default {
        s.push_str(pad);
        s.push_str(&decl);
        if let Some(c) = &a.connect {
            let _ = write!(s, ".connect = <{c}>");
        } else if let Some(v) = &a.value {
            s.push_str(" = ");
            usda_value(s, v);
        }
        if let Some(i) = &a.interpolation {
            let _ = write!(s, " (\n{pad}    interpolation = \"{i}\"\n{pad})");
        }
        s.push('\n');
    }
    if !samples.is_empty() {
        let _ = writeln!(s, "{pad}{decl}.timeSamples = {{");
        for (t, v) in samples {
            let _ = write!(s, "{pad}    {t}: ");
            usda_value(s, v);
            s.push_str(",\n");
        }
        let _ = writeln!(s, "{pad}}}");
    }
}

fn usda_variant_set(s: &mut String, set: &UsdVariantSet, depth: usize) {
    let pad = "    ".repeat(depth);
    let _ = writeln!(s, "{pad}variantSet \"{}\" = {{", set.name);
    for v in &set.variants {
        let _ = writeln!(s, "{pad}    \"{}\" {{", v.name);
        for a in &v.attrs {
            usda_attr(s, a, &"    ".repeat(depth + 2));
        }
        for c in &v.children {
            usda_prim(s, c, depth + 2);
        }
        let _ = writeln!(s, "{pad}    }}");
    }
    let _ = writeln!(s, "{pad}}}");
}

fn usda_prim(s: &mut String, p: &UsdPrim, depth: usize) {
    let pad = "    ".repeat(depth);
    let word = specifier_word(p.specifier);
    if p.type_name.is_empty() {
        let _ = write!(s, "\n{pad}{word} \"{}\"", p.name);
    } else {
        let _ = write!(s, "\n{pad}{word} {} \"{}\"", p.type_name, p.name);
    }
    let mut meta: Vec<String> = Vec::new();
    if p.binding_api {
        meta.push("prepend apiSchemas = [\"MaterialBindingAPI\"]".into());
    }
    if !p.references.is_empty() {
        meta.push(format!("prepend references = {}", arc_list(&p.references)));
    }
    if !p.payloads.is_empty() {
        meta.push(format!("prepend payload = {}", arc_list(&p.payloads)));
    }
    let selected: Vec<String> =
        p.variant_sets.iter().filter_map(|v| v.selection.as_ref().map(|sel| format!("string {} = \"{sel}\"", v.name))).collect();
    if !selected.is_empty() {
        meta.push(format!("variants = {{\n{}\n{pad}    }}", selected.iter().map(|l| format!("{pad}        {l}")).collect::<Vec<_>>().join("\n")));
    }
    if !p.variant_sets.is_empty() {
        let names: Vec<String> = p.variant_sets.iter().map(|v| format!("\"{}\"", v.name)).collect();
        meta.push(format!("prepend variantSets = [{}]", names.join(", ")));
    }
    if !meta.is_empty() {
        let _ = write!(s, " (\n{}\n{pad})", meta.iter().map(|m| format!("{pad}    {m}")).collect::<Vec<_>>().join("\n"));
    }
    let _ = writeln!(s, "\n{pad}{{");
    let inner = "    ".repeat(depth + 1);
    for a in &p.attrs {
        usda_attr(s, a, &inner);
    }
    for c in &p.children {
        usda_prim(s, c, depth + 1);
    }
    for set in &p.variant_sets {
        usda_variant_set(s, set, depth + 1);
    }
    let _ = writeln!(s, "{pad}}}");
}

/// Format `layer` as `.usda` text.
pub fn usda(layer: &UsdLayer) -> String {
    let mut s = format!("#usda 1.0\n(\n    defaultPrim = \"{}\"\n", layer.root.name);
    if let Some(doc) = &layer.doc {
        let _ = writeln!(s, "    doc = \"{doc}\"");
    }
    let _ = writeln!(s, "    metersPerUnit = {}", layer.meters_per_unit);
    for (key, v) in
        [("startTimeCode", layer.start_time_code), ("endTimeCode", layer.end_time_code), ("timeCodesPerSecond", layer.time_codes_per_second)]
    {
        if let Some(v) = v {
            let _ = writeln!(s, "    {key} = {v}");
        }
    }
    let _ = writeln!(s, "    upAxis = \"{}\"\n)", layer.up_axis);
    usda_prim(&mut s, &layer.root, 0);
    s
}

struct Node {
    token: u32,
    prop: bool,
    children: Vec<usize>,
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    tokens: Vec<String>,
    token_ids: HashMap<String, u32>,
    /// String table: token index per string.
    strings: Vec<u32>,
    fields: Vec<(u32, u64)>,
    field_ids: HashMap<(u32, u64), u32>,
    fieldsets: Vec<i64>,
    fieldset_ids: HashMap<Vec<u32>, u32>,
    /// Path tree (index 0 is the root).
    paths: Vec<Node>,
    path_ids: HashMap<String, usize>,
    /// The index of the empty path (an arc to a layer's default prim names no prim). It is
    /// counted in the path table but not stored in its tree.
    empty_path: Option<u32>,
    specs: Vec<[i64; 3]>,
}

impl Writer {
    /// The bootstrap header and the root path; values follow.
    fn new() -> Writer {
        let mut w = Writer::default();
        // Token 0 must never name a property (properties store their token negated).
        w.token("Xform");
        w.paths.push(Node { token: 0, prop: false, children: Vec::new() });
        w.path_ids.insert("/".into(), 0);
        w.out.extend_from_slice(codec::MAGIC);
        w.out.extend_from_slice(&VERSION);
        w.out.resize(codec::BOOTSTRAP_LEN, 0);
        w
    }

    fn token(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.token_ids.get(s) {
            return i;
        }
        let i = self.tokens.len() as u32;
        self.tokens.push(s.into());
        self.token_ids.insert(s.into(), i);
        i
    }

    /// Index of `s` in the string table (which holds token indices).
    fn string(&mut self, s: &str) -> u32 {
        let t = self.token(s);
        match self.strings.iter().position(|x| *x == t) {
            Some(i) => i as u32,
            None => {
                self.strings.push(t);
                (self.strings.len() - 1) as u32
            }
        }
    }

    fn add_path(&mut self, parent: usize, parent_text: &str, name: &str, prop: bool) -> (usize, String) {
        let text = match (prop, parent_text) {
            (true, _) => format!("{parent_text}.{name}"),
            // A variant selection (`{set=variant}`) follows its prim without a separator.
            (false, _) if name.starts_with('{') => format!("{parent_text}{name}"),
            (false, "/") => format!("/{name}"),
            _ => format!("{parent_text}/{name}"),
        };
        if let Some(&id) = self.path_ids.get(&text) {
            return (id, text);
        }
        let id = self.paths.len();
        let token = self.token(name);
        self.paths.push(Node { token, prop, children: Vec::new() });
        if let Some(p) = self.paths.get_mut(parent) {
            p.children.push(id);
        }
        self.path_ids.insert(text.clone(), id);
        (id, text)
    }

    /// Pre-order path nodes of `p` (attributes before child prims).
    fn add_prim_paths(&mut self, parent: usize, parent_text: &str, p: &UsdPrim) {
        let (id, text) = self.add_path(parent, parent_text, &p.name, false);
        for a in &p.attrs {
            self.add_path(id, &text, &a.name, true);
        }
        for c in &p.children {
            self.add_prim_paths(id, &text, c);
        }
        // Variant sets and their variants are paths beside the prim's children.
        for set in &p.variant_sets {
            self.add_path(id, &text, &format!("{{{}=}}", set.name), false);
            for v in &set.variants {
                let (vid, vtext) = self.add_path(id, &text, &format!("{{{}={}}}", set.name, v.name), false);
                for a in &v.attrs {
                    self.add_path(vid, &vtext, &a.name, true);
                }
                for c in &v.children {
                    self.add_prim_paths(vid, &vtext, c);
                }
            }
        }
    }

    /// An absolute prim path in another layer (an arc's target), added to the path table.
    fn arc_path(&mut self, text: &str) -> Result<u32> {
        if !text.starts_with('/') || text.contains(['{', '.', '[']) {
            return Err(SceneError::Invalid(format!("USD export: an arc targets {text:?}, which is not an absolute prim path")));
        }
        let (mut id, mut at) = (0usize, String::from("/"));
        for part in text.split('/').filter(|s| !s.is_empty()) {
            (id, at) = self.add_path(id, &at, part, false);
        }
        Ok(id as u32)
    }

    /// Add every arc's target prim to the path table, then give the empty path (arcs to a
    /// default prim) the index after them all.
    fn prepare_arcs(&mut self, root: &UsdPrim) -> Result<()> {
        let mut stack = vec![root];
        let mut any_default = false;
        while let Some(p) = stack.pop() {
            for a in p.references.iter().chain(&p.payloads) {
                match &a.prim {
                    Some(t) => {
                        self.arc_path(t)?;
                    }
                    None => any_default = true,
                }
            }
            stack.extend(&p.children);
            stack.extend(p.variant_sets.iter().flat_map(|s| s.variants.iter().flat_map(|v| v.children.iter())));
        }
        if any_default {
            self.empty_path = Some(self.paths.len() as u32);
        }
        Ok(())
    }

    /// References (with an empty custom-data dictionary each) or payloads, prepended.
    fn arcs(&mut self, arcs: &[UsdArc], payload: bool) -> Result<u64> {
        let mut items = Vec::with_capacity(arcs.len());
        for a in arcs {
            let asset = self.string(&a.asset);
            let prim = match &a.prim {
                Some(p) => self.arc_path(p)?,
                None => self.empty_path.ok_or_else(|| SceneError::Invalid("USD export: an arc's empty path was not prepared".into()))?,
            };
            items.push((asset, prim));
        }
        let at = self.offset();
        self.out.push(LIST_PREPENDED);
        self.u64(items.len());
        for (asset, prim) in items {
            self.u32s([asset, prim].into_iter());
            // Layer offset 0, scale 1.
            self.out.extend_from_slice(&0.0f64.to_le_bytes());
            self.out.extend_from_slice(&1.0f64.to_le_bytes());
            if !payload {
                self.u64(0);
            }
        }
        Ok(rep(if payload { ty::PAYLOAD_LIST_OP } else { ty::REFERENCE_LIST_OP }, 0, at))
    }

    fn path_id(&self, path: &str) -> Result<u32> {
        self.path_ids.get(path).map(|&i| i as u32).ok_or_else(|| SceneError::Invalid(format!("USD export: unknown path {path}")))
    }

    fn offset(&self) -> u64 {
        self.out.len() as u64
    }

    fn u32s(&mut self, v: impl Iterator<Item = u32>) {
        for x in v {
            self.out.extend_from_slice(&x.to_le_bytes());
        }
    }

    fn list_op(&mut self, t: u8, header: u8, items: &[u32]) -> u64 {
        let at = self.offset();
        self.out.push(header);
        self.out.extend_from_slice(&(items.len() as u64).to_le_bytes());
        self.u32s(items.iter().copied());
        rep(t, 0, at)
    }

    fn token_vector(&mut self, names: &[&str]) -> u64 {
        let ids: Vec<u32> = names.iter().map(|n| self.token(n)).collect();
        let at = self.offset();
        self.out.extend_from_slice(&(ids.len() as u64).to_le_bytes());
        self.u32s(ids.into_iter());
        rep(ty::TOKEN_VECTOR, 0, at)
    }

    /// An array of `n` elements whose little-endian bytes are `bytes`.
    fn raw_array(&mut self, t: u8, n: usize, bytes: impl Iterator<Item = u8>) -> u64 {
        let at = self.offset();
        self.out.extend_from_slice(&(n as u64).to_le_bytes());
        self.out.extend(bytes);
        rep(t, codec::IS_ARRAY, at)
    }

    fn value(&mut self, v: &UsdValue) -> Result<u64> {
        let floats = |v: &mut dyn Iterator<Item = f32>| v.flat_map(f32::to_le_bytes).collect::<Vec<u8>>();
        Ok(match v {
            UsdValue::Token(t) => rep(ty::TOKEN, codec::IS_INLINED, u64::from(self.token(t))),
            UsdValue::Asset(a) => rep(ty::ASSET_PATH, codec::IS_INLINED, u64::from(self.token(a))),
            UsdValue::Str(s) => rep(ty::STRING, codec::IS_INLINED, u64::from(self.string(s))),
            UsdValue::Int(i) => rep(ty::INT, codec::IS_INLINED, u64::from(*i as u32)),
            UsdValue::Double(d) => {
                let at = self.offset();
                self.out.extend_from_slice(&d.to_le_bytes());
                rep(ty::DOUBLE, 0, at)
            }
            UsdValue::Float4(c) => {
                let at = self.offset();
                self.out.extend(floats(&mut c.iter().copied()));
                rep(ty::VEC4F, 0, at)
            }
            UsdValue::Ints(v) if v.len() >= codec::MIN_COMPRESSED_ARRAY => {
                let at = self.offset();
                self.out.extend_from_slice(&(v.len() as u64).to_le_bytes());
                self.ints(&v.iter().map(|&i| i64::from(i)).collect::<Vec<_>>())?;
                rep(ty::INT, codec::IS_ARRAY | codec::IS_COMPRESSED, at)
            }
            UsdValue::Ints(v) => self.raw_array(ty::INT, v.len(), v.iter().flat_map(|i| i.to_le_bytes())),
            UsdValue::Vec2fs(v) => {
                let bytes = floats(&mut v.iter().flatten().copied());
                self.raw_array(ty::VEC2F, v.len(), bytes.into_iter())
            }
            UsdValue::Vec3fs(v) => {
                let bytes = floats(&mut v.iter().flatten().copied());
                self.raw_array(ty::VEC3F, v.len(), bytes.into_iter())
            }
            UsdValue::Target(p) => {
                let id = self.path_id(p)?;
                self.list_op(ty::PATH_LIST_OP, LIST_EXPLICIT, &[id])
            }
            UsdValue::Bool(b) => rep(ty::BOOL, codec::IS_INLINED, u64::from(*b)),
            UsdValue::Float(x) => rep(ty::FLOAT, codec::IS_INLINED, u64::from(x.to_bits())),
            UsdValue::Vec3d(v) => self.doubles(ty::VEC2D + 4, v),
            // Stored imaginary part first.
            UsdValue::Quatf([w, x, y, z]) => {
                let at = self.offset();
                self.out.extend(floats(&mut [*x, *y, *z, *w].into_iter()));
                rep(ty::QUATF, 0, at)
            }
            UsdValue::Matrix4d(m) => self.doubles(ty::MATRIX4D, m.as_flattened()),
        })
    }

    /// A value of `t` held as these little-endian doubles at an offset.
    fn doubles(&mut self, t: u8, v: &[f64]) -> u64 {
        let at = self.offset();
        for x in v {
            self.out.extend_from_slice(&x.to_le_bytes());
        }
        rep(t, 0, at)
    }

    /// Time samples: the times as a double vector, then each value; the rep points at
    /// `[offset to the times][times][offset to the values][count][value reps]`, the offsets
    /// relative to where each is stored.
    fn time_samples(&mut self, samples: &[(f64, UsdValue)]) -> Result<u64> {
        let times_at = self.offset();
        self.u64(samples.len());
        for (t, _) in samples {
            self.out.extend_from_slice(&t.to_le_bytes());
        }
        let times = rep(ty::DOUBLE_VECTOR, 0, times_at);
        let values: Vec<u64> = samples.iter().map(|(_, v)| self.value(v)).collect::<Result<_>>()?;
        let at = self.offset();
        self.out.extend_from_slice(&8i64.to_le_bytes());
        self.out.extend_from_slice(&times.to_le_bytes());
        self.out.extend_from_slice(&8i64.to_le_bytes());
        self.u64(values.len());
        for v in values {
            self.out.extend_from_slice(&v.to_le_bytes());
        }
        Ok(rep(ty::TIME_SAMPLES, 0, at))
    }

    /// Compressed integers: their compressed size, then the LZ4-framed coding.
    fn ints(&mut self, v: &[i64]) -> Result<()> {
        let comp = compress_block(&encode_ints(v)?)?;
        self.out.extend_from_slice(&(comp.len() as u64).to_le_bytes());
        self.out.extend_from_slice(&comp);
        Ok(())
    }

    fn spec(&mut self, path: usize, kind: i64, fields: Vec<(&str, u64)>) {
        let ids: Vec<u32> = fields
            .into_iter()
            .map(|(name, value)| {
                let key = (self.token(name), value);
                let next = self.fields.len() as u32;
                *self.field_ids.entry(key).or_insert_with(|| {
                    self.fields.push(key);
                    next
                })
            })
            .collect();
        let set = match self.fieldset_ids.get(&ids) {
            Some(&s) => s,
            None => {
                let s = self.fieldsets.len() as u32;
                self.fieldsets.extend(ids.iter().map(|&i| i64::from(i)));
                self.fieldsets.push(i64::from(u32::MAX));
                self.fieldset_ids.insert(ids, s);
                s
            }
        };
        self.specs.push([path as i64, i64::from(set), kind]);
    }

    fn prim_specs(&mut self, text: &str, p: &UsdPrim) -> Result<()> {
        let id = *self.path_ids.get(text).ok_or_else(|| SceneError::Invalid(format!("USD export: unknown path {text}")))?;
        let specifier = match p.specifier {
            Specifier::Def => 0,
            Specifier::Over => 1,
            Specifier::Class => 2,
        };
        let mut fields = vec![("specifier", rep(ty::SPECIFIER, codec::IS_INLINED, specifier))];
        if !p.type_name.is_empty() {
            fields.push(("typeName", rep(ty::TOKEN, codec::IS_INLINED, u64::from(self.token(&p.type_name)))));
        }
        if p.binding_api {
            let api = self.token("MaterialBindingAPI");
            fields.push(("apiSchemas", self.list_op(ty::TOKEN_LIST_OP, LIST_PREPENDED, &[api])));
        }
        if !p.attrs.is_empty() {
            let names: Vec<&str> = p.attrs.iter().map(|a| a.name.as_str()).collect();
            fields.push(("properties", self.token_vector(&names)));
        }
        if !p.references.is_empty() {
            fields.push(("references", self.arcs(&p.references, false)?));
        }
        if !p.payloads.is_empty() {
            fields.push(("payload", self.arcs(&p.payloads, true)?));
        }
        if !p.variant_sets.is_empty() {
            let names: Vec<u32> = p.variant_sets.iter().map(|v| self.string(&v.name)).collect();
            fields.push(("variantSetNames", self.list_op(ty::STRING_LIST_OP, LIST_PREPENDED, &names)));
            let selected: Vec<(u32, u32)> = p
                .variant_sets
                .iter()
                .filter_map(|v| v.selection.as_ref().map(|s| (v.name.as_str(), s.as_str())))
                .map(|(n, s)| (self.string(n), self.string(s)))
                .collect();
            if !selected.is_empty() {
                let at = self.offset();
                self.u64(selected.len());
                self.u32s(selected.into_iter().flat_map(|(n, s)| [n, s]));
                fields.push(("variantSelection", rep(ty::VARIANT_SELECTION_MAP, 0, at)));
            }
            let sets: Vec<&str> = p.variant_sets.iter().map(|v| v.name.as_str()).collect();
            fields.push(("variantSetChildren", self.token_vector(&sets)));
        }
        if !p.children.is_empty() {
            let names: Vec<&str> = p.children.iter().map(|c| c.name.as_str()).collect();
            fields.push(("primChildren", self.token_vector(&names)));
        }
        self.spec(id, SPEC_PRIM, fields);
        for a in &p.attrs {
            self.attr_spec(&format!("{text}.{}", a.name), a)?;
        }
        for c in &p.children {
            self.prim_specs(&format!("{text}/{}", c.name), c)?;
        }
        for set in &p.variant_sets {
            let set_path = format!("{text}{{{}=}}", set.name);
            let names: Vec<&str> = set.variants.iter().map(|v| v.name.as_str()).collect();
            let children = self.token_vector(&names);
            let set_id = self.path_id(&set_path)? as usize;
            self.spec(set_id, SPEC_VARIANT_SET, vec![("variantChildren", children)]);
            for v in &set.variants {
                let vtext = format!("{text}{{{}={}}}", set.name, v.name);
                let mut fields = Vec::new();
                if !v.attrs.is_empty() {
                    let names: Vec<&str> = v.attrs.iter().map(|a| a.name.as_str()).collect();
                    fields.push(("properties", self.token_vector(&names)));
                }
                if !v.children.is_empty() {
                    let names: Vec<&str> = v.children.iter().map(|c| c.name.as_str()).collect();
                    fields.push(("primChildren", self.token_vector(&names)));
                }
                let vid = self.path_id(&vtext)? as usize;
                self.spec(vid, SPEC_VARIANT, fields);
                for a in &v.attrs {
                    self.attr_spec(&format!("{vtext}.{}", a.name), a)?;
                }
                for c in &v.children {
                    self.prim_specs(&format!("{vtext}/{}", c.name), c)?;
                }
            }
        }
        Ok(())
    }

    fn attr_spec(&mut self, text: &str, a: &UsdAttr) -> Result<()> {
        let id = *self.path_ids.get(text).ok_or_else(|| SceneError::Invalid(format!("USD export: unknown path {text}")))?;
        let rel = a.type_name == "rel";
        let mut fields = vec![
            ("custom", rep(ty::BOOL, codec::IS_INLINED, 0)),
            ("variability", rep(ty::VARIABILITY, codec::IS_INLINED, u64::from(rel || a.uniform))),
        ];
        if !rel {
            fields.push(("typeName", rep(ty::TOKEN, codec::IS_INLINED, u64::from(self.token(&a.type_name)))));
        }
        if let Some(c) = &a.connect {
            let id = self.path_id(c)?;
            fields.push(("connectionPaths", self.list_op(ty::PATH_LIST_OP, LIST_EXPLICIT, &[id])));
        }
        if let Some(v) = &a.value {
            fields.push((if rel { "targetPaths" } else { "default" }, self.value(v)?));
        }
        if !rel && !a.samples.is_empty() {
            fields.push(("timeSamples", self.time_samples(&a.samples)?));
        }
        if let Some(i) = &a.interpolation {
            fields.push(("interpolation", rep(ty::TOKEN, codec::IS_INLINED, u64::from(self.token(i)))));
        }
        self.spec(id, if rel { SPEC_RELATIONSHIP } else { SPEC_ATTRIBUTE }, fields);
        Ok(())
    }

    /// (path index, element token, jump) per node, in pre-order.
    fn path_table(&self) -> [Vec<i64>; 3] {
        let n = self.paths.len();
        let mut order = Vec::with_capacity(n);
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            order.push(i);
            stack.extend(self.paths.get(i).into_iter().flat_map(|p| p.children.iter().rev()));
        }
        // Subtree sizes: the next sibling follows a node's whole subtree.
        let mut size = vec![1i64; n];
        for &i in order.iter().rev() {
            let s: i64 = self.paths.get(i).map_or(0, |p| p.children.iter().filter_map(|c| size.get(*c)).sum());
            if let Some(x) = size.get_mut(i) {
                *x += s;
            }
        }
        let mut has_sibling = vec![false; n];
        for p in &self.paths {
            for w in p.children.windows(2) {
                if let Some(s) = w.first().and_then(|&c| has_sibling.get_mut(c)) {
                    *s = true;
                }
            }
        }
        let mut table = [Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n)];
        for i in order {
            let Some(p) = self.paths.get(i) else { continue };
            let jump = match (!p.children.is_empty(), has_sibling.get(i).copied().unwrap_or(false)) {
                (true, true) => size.get(i).copied().unwrap_or(1),
                (true, false) => -1,
                (false, true) => 0,
                (false, false) => -2,
            };
            let token = i64::from(p.token);
            table[0].push(i as i64);
            table[1].push(if p.prop { -token } else { token });
            table[2].push(jump);
        }
        table
    }

    fn section(&mut self, toc: &mut Vec<(&'static str, u64, u64)>, name: &'static str, start: u64) {
        toc.push((name, start, self.offset() - start));
    }

    fn u64(&mut self, v: usize) {
        self.out.extend_from_slice(&(v as u64).to_le_bytes());
    }

    fn sections(&mut self) -> Result<()> {
        let mut toc = Vec::new();
        let start = self.offset();
        let mut raw = Vec::new();
        for t in &self.tokens {
            raw.extend_from_slice(t.as_bytes());
            raw.push(0);
        }
        let comp = compress_block(&raw)?;
        self.u64(self.tokens.len());
        self.u64(raw.len());
        self.u64(comp.len());
        self.out.extend_from_slice(&comp);
        self.section(&mut toc, "TOKENS", start);

        let start = self.offset();
        let strings = std::mem::take(&mut self.strings);
        self.u64(strings.len());
        self.u32s(strings.into_iter());
        self.section(&mut toc, "STRINGS", start);

        let start = self.offset();
        let fields = std::mem::take(&mut self.fields);
        self.u64(fields.len());
        self.ints(&fields.iter().map(|f| i64::from(f.0)).collect::<Vec<_>>())?;
        let reps: Vec<u8> = fields.iter().flat_map(|f| f.1.to_le_bytes()).collect();
        let comp = compress_block(&reps)?;
        self.u64(comp.len());
        self.out.extend_from_slice(&comp);
        self.section(&mut toc, "FIELDS", start);

        let start = self.offset();
        let sets = std::mem::take(&mut self.fieldsets);
        self.u64(sets.len());
        self.ints(&sets)?;
        self.section(&mut toc, "FIELDSETS", start);

        let start = self.offset();
        let table = self.path_table();
        // The empty path, when an arc needs it, takes the index after the stored paths.
        self.u64(self.paths.len() + usize::from(self.empty_path.is_some()));
        self.u64(self.paths.len());
        for column in &table {
            self.ints(column)?;
        }
        self.section(&mut toc, "PATHS", start);

        let start = self.offset();
        let specs = std::mem::take(&mut self.specs);
        self.u64(specs.len());
        for k in 0..3 {
            self.ints(&specs.iter().map(|s| s.get(k).copied().unwrap_or_default()).collect::<Vec<_>>())?;
        }
        self.section(&mut toc, "SPECS", start);

        let toc_at = self.offset();
        self.u64(toc.len());
        for (name, start, size) in toc {
            let mut n = [0u8; 16];
            for (d, s) in n.iter_mut().zip(name.bytes()) {
                *d = s;
            }
            self.out.extend_from_slice(&n);
            self.out.extend_from_slice(&start.to_le_bytes());
            self.out.extend_from_slice(&size.to_le_bytes());
        }
        if let Some(slot) = self.out.get_mut(16..24) {
            slot.copy_from_slice(&toc_at.to_le_bytes());
        }
        Ok(())
    }

    fn root_spec(&mut self, layer: &UsdLayer) -> Result<()> {
        let default_prim = layer.root.name.as_str();
        let mut fields = vec![
            ("defaultPrim", rep(ty::TOKEN, codec::IS_INLINED, u64::from(self.token(default_prim)))),
            ("metersPerUnit", self.value(&UsdValue::Double(layer.meters_per_unit))?),
            ("upAxis", rep(ty::TOKEN, codec::IS_INLINED, u64::from(self.token(&layer.up_axis)))),
        ];
        for (key, v) in
            [("startTimeCode", layer.start_time_code), ("endTimeCode", layer.end_time_code), ("timeCodesPerSecond", layer.time_codes_per_second)]
        {
            if let Some(v) = v {
                fields.push((key, self.value(&UsdValue::Double(v))?));
            }
        }
        fields.push(("primChildren", self.token_vector(&[default_prim])));
        self.spec(0, SPEC_PSEUDO_ROOT, fields);
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<u8>> {
        self.sections()?;
        Ok(self.out)
    }
}

/// Encode `layer` as a `.usdc` Crate binary.
pub fn usdc(layer: &UsdLayer) -> Result<Vec<u8>> {
    let mut w = Writer::new();
    let root = &layer.root;
    w.add_prim_paths(0, "/", root);
    w.prepare_arcs(root)?;
    w.root_spec(layer)?;
    w.prim_specs(&format!("/{}", root.name), root)?;
    w.finish()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{SPEC_ATTRIBUTE, SPEC_PRIM, Writer, rep, usda, usdc};
    use crate::codec::{self, ty};
    use crate::scene::{Specifier, UsdArc, UsdAttr, UsdLayer, UsdPrim, UsdValue, UsdVariant, UsdVariantSet, Val, read_layer};

    impl Writer {
        fn raw(&mut self, bytes: &[u8]) -> u64 {
            let at = self.offset();
            self.out.extend_from_slice(bytes);
            at
        }

        fn prop_path(&mut self, parent: (usize, &str), name: &str) -> usize {
            self.add_path(parent.0, parent.1, name, true).0
        }
    }

    fn le(values: &[f64]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn usda_and_usdc_round_trip_neutral_layer() {
        let mut root = UsdPrim::new("World", "Xform");
        let mut mesh = UsdPrim::new("Tri", "Mesh");
        mesh.binding_api = true;
        mesh.attrs = vec![
            UsdAttr::new("points", "point3f[]", Some(UsdValue::Vec3fs(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]))),
            UsdAttr::new("faceVertexCounts", "int[]", Some(UsdValue::Ints(vec![3]))),
            UsdAttr::new("faceVertexIndices", "int[]", Some(UsdValue::Ints(vec![0, 1, 2]))),
            UsdAttr::new("primvars:st", "texCoord2f[]", Some(UsdValue::Vec2fs(vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]])))
                .with_interpolation("vertex"),
            UsdAttr::rel("material:binding", "/World/Mat".into()),
        ];
        root.children.push(mesh);
        let mut mat = UsdPrim::new("Mat", "Material");
        mat.attrs.push(UsdAttr::connected("outputs:surface", "token", "/World/Mat/PBR.outputs:surface".into()));
        let mut pbr = UsdPrim::new("PBR", "Shader");
        pbr.attrs.push(UsdAttr::new("outputs:surface", "token", None));
        mat.children.push(pbr);
        root.children.push(mat);

        let mut layer = UsdLayer::new(root);
        layer.doc = Some("Test doc".into());
        layer.meters_per_unit = 0.01;
        layer.up_axis = "Z".into();

        let text = usda(&layer);
        assert!(text.contains("doc = \"Test doc\""));
        assert!(text.contains("metersPerUnit = 0.01"));
        assert!(text.contains("upAxis = \"Z\""));

        for bytes in [text.as_bytes(), &usdc(&layer).unwrap()] {
            let parsed = read_layer(bytes).unwrap();
            assert_eq!(parsed.meters_per_unit, Some(0.01));
            assert_eq!(parsed.up_axis.as_deref(), Some("Z"));
            let tri = parsed.prims.iter().find(|p| p.path == "/World/Tri").unwrap();
            assert_eq!(tri.type_name, "Mesh");
            assert_eq!(tri.specifier, Specifier::Def);
            assert_eq!(tri.props.get("primvars:st").and_then(|p| p.interpolation.as_deref()), Some("vertex"));
            assert_eq!(tri.props.get("material:binding").and_then(|p| p.value.as_ref()), Some(&Val::Path(vec!["/World/Mat".into()])));
        }
    }

    /// A Crate file assembled spec by spec with a class prim referenced by a def prim
    /// (with customData on the reference), a time-sampled out-of-line double3 translate,
    /// a token[] xformOpOrder, and an inlined diagonal matrix.
    #[test]
    fn crafted_crate_with_references_time_samples_and_inlined_values() {
        let mut w = Writer::new();
        let (wp, wt) = w.add_path(0, "/", "W", false);
        let (pp, pt) = w.add_path(0, "/", "P", false);
        let (mp, mt) = w.add_path(pp, &pt, "M", false);
        let ops = ["xformOp:translate", "xformOp:transform", "xformOpOrder"].map(|n| w.prop_path((wp, &wt), n));
        let attrs = ["points", "faceVertexCounts", "faceVertexIndices"].map(|n| w.prop_path((mp, &mt), n));
        w.root_spec(&UsdLayer::new(UsdPrim::new("W", "Xform"))).unwrap();
        let empty = w.token("");
        let key = w.token("note");
        w.strings = vec![empty, key];
        let def = |t: &str, w: &mut Writer| {
            vec![("specifier", rep(ty::SPECIFIER, codec::IS_INLINED, 0)), ("typeName", rep(ty::TOKEN, codec::IS_INLINED, u64::from(w.token(t))))]
        };

        // /W: def Xform (prepend references = </P> with customData = {note: 7}).
        let mut fields = def("Xform", &mut w);
        let mut r = vec![1u8 << 5];
        r.extend_from_slice(&1u64.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        r.extend_from_slice(&(pp as u32).to_le_bytes());
        r.extend(le(&[0.0, 1.0]));
        r.extend_from_slice(&1u64.to_le_bytes());
        r.extend_from_slice(&1u32.to_le_bytes());
        r.extend_from_slice(&8i64.to_le_bytes());
        r.extend_from_slice(&rep(ty::INT, codec::IS_INLINED, 7).to_le_bytes());
        fields.push(("references", rep(ty::REFERENCE_LIST_OP, 0, w.raw(&r))));
        w.spec(wp, SPEC_PRIM, fields);

        // translate.timeSamples = {0: (1, 0, 0), 10: (5, 0, 0)}, out-of-line double3 values.
        let at = w.offset();
        let mut t = 32i64.to_le_bytes().to_vec();
        t.extend_from_slice(&2u64.to_le_bytes());
        t.extend(le(&[0.0, 10.0]));
        t.extend_from_slice(&rep(ty::DOUBLE_VECTOR, 0, at + 8).to_le_bytes());
        let values_at = at + 40 + 8;
        t.extend_from_slice(&56i64.to_le_bytes());
        t.extend(le(&[1.0, 0.0, 0.0, 5.0, 0.0, 0.0]));
        t.extend_from_slice(&2u64.to_le_bytes());
        t.extend_from_slice(&rep(23, 0, values_at).to_le_bytes());
        t.extend_from_slice(&rep(23, 0, values_at + 24).to_le_bytes());
        let samples = rep(ty::TIME_SAMPLES, 0, w.raw(&t));
        let double3 = rep(ty::TOKEN, codec::IS_INLINED, u64::from(w.token("double3")));
        w.spec(ops[0], SPEC_ATTRIBUTE, vec![("typeName", double3), ("timeSamples", samples)]);
        // transform: diag(2, 2, 2, 1), inlined.
        w.spec(ops[1], SPEC_ATTRIBUTE, vec![("default", rep(ty::MATRIX4D, codec::IS_INLINED, 0x0102_0202))]);
        let order: Vec<u32> = ["xformOp:translate", "xformOp:transform"].iter().map(|n| w.token(n)).collect();
        let mut o = 2u64.to_le_bytes().to_vec();
        o.extend(order.iter().flat_map(|t| t.to_le_bytes()));
        let order = rep(ty::TOKEN, codec::IS_ARRAY, w.raw(&o));
        w.spec(ops[2], SPEC_ATTRIBUTE, vec![("default", order)]);

        // /P: class Xform holding def Mesh M.
        let mut fields = def("Xform", &mut w);
        fields[0].1 = rep(ty::SPECIFIER, codec::IS_INLINED, 2);
        w.spec(pp, SPEC_PRIM, fields);
        let fields = def("Mesh", &mut w);
        w.spec(mp, SPEC_PRIM, fields);
        let points = w.value(&UsdValue::Vec3fs(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])).unwrap();
        let counts = w.value(&UsdValue::Ints(vec![3])).unwrap();
        let indices = w.value(&UsdValue::Ints(vec![0, 1, 2])).unwrap();
        for (path, value) in attrs.into_iter().zip([points, counts, indices]) {
            w.spec(path, SPEC_ATTRIBUTE, vec![("default", value)]);
        }
        let bytes = w.finish().unwrap();

        let layer = read_layer(&bytes).unwrap();
        let w_prim = layer.prims.iter().find(|p| p.path == "/W").unwrap();
        assert_eq!(w_prim.references, vec!["/P"]);
        assert_eq!(w_prim.props.get("xformOp:translate").and_then(|p| p.value.as_ref()), Some(&Val::Num(vec![1.0, 0.0, 0.0])));
        assert_eq!(
            w_prim.props.get("xformOp:transform").and_then(|p| p.value.as_ref()),
            Some(&Val::Num(vec![2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0]))
        );
        let p_prim = layer.prims.iter().find(|p| p.path == "/P").unwrap();
        assert_eq!(p_prim.specifier, Specifier::Class);
    }

    /// A layer with a moving, turning `Xform` and the newer value types, in both formats.
    fn animated_layer() -> UsdLayer {
        let mut root = UsdPrim::new("World", "Xform");
        let mut ball = UsdPrim::new("Ball", "Xform");
        ball.attrs = vec![
            UsdAttr::new("xformOp:translate", "double3", None)
                .with_samples(vec![(10.0, UsdValue::Vec3d([2.0, 0.5, -1.0])), (1.0, UsdValue::Vec3d([0.0, 0.0, 0.0]))]),
            UsdAttr::new("xformOp:orient", "quatf", Some(UsdValue::Quatf([0.5, 0.5, 0.5, 0.5]))),
            UsdAttr::new(
                "xformOp:transform",
                "matrix4d",
                Some(UsdValue::Matrix4d([[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [1.0, 2.0, 3.0, 1.0]])),
            ),
            UsdAttr::new("visible", "bool", Some(UsdValue::Bool(true))),
            UsdAttr::new("radius", "float", Some(UsdValue::Float(0.25)))
                .with_samples(vec![(1.0, UsdValue::Float(0.25)), (5.0, UsdValue::Float(1.5))]),
        ];
        root.children.push(ball);
        let mut layer = UsdLayer::new(root);
        layer.start_time_code = Some(1.0);
        layer.end_time_code = Some(10.0);
        layer.time_codes_per_second = Some(24.0);
        layer
    }

    fn ball(bytes: &[u8]) -> crate::scene::PrimSpec {
        read_layer(bytes).unwrap().prims.into_iter().find(|p| p.path == "/World/Ball").unwrap()
    }

    #[test]
    fn values_and_every_time_sample_read_back_from_both_formats() {
        let layer = animated_layer();
        let text = usda(&layer);
        assert!(text.contains("double3 xformOp:translate.timeSamples = {"), "{text}");
        assert!(text.contains("startTimeCode = 1") && text.contains("timeCodesPerSecond = 24"), "{text}");
        let binary = usdc(&layer).unwrap();
        for prim in [ball(text.as_bytes()), ball(&binary)] {
            let prop = |n: &str| prim.props.get(n).unwrap().clone();
            let translate = prop("xformOp:translate");
            assert_eq!(translate.samples, vec![(1.0, Val::Num(vec![0.0, 0.0, 0.0])), (10.0, Val::Num(vec![2.0, 0.5, -1.0]))], "sorted by time");
            assert_eq!(translate.value, Some(Val::Num(vec![0.0, 0.0, 0.0])), "the first sample stands in for a missing default");
            assert_eq!(prop("xformOp:orient").value, Some(Val::Num(vec![0.5, 0.5, 0.5, 0.5])));
            let m = prop("xformOp:transform").value;
            assert_eq!(m, Some(Val::Num(vec![2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 1.0, 2.0, 3.0, 1.0])), "rows in order");
            assert_eq!(prop("visible").value, Some(Val::Num(vec![1.0])));
            let radius = prop("radius");
            assert_eq!(radius.value, Some(Val::Num(vec![0.25])), "the default beside the samples");
            assert_eq!(radius.samples, vec![(1.0, Val::Num(vec![0.25])), (5.0, Val::Num(vec![1.5]))]);
        }
    }

    #[test]
    fn a_quaternion_keeps_its_real_part_first() {
        let mut root = UsdPrim::new("World", "Xform");
        root.attrs.push(UsdAttr::new("q", "quatf", Some(UsdValue::Quatf([1.0, 2.0, 3.0, 4.0]))));
        let bytes = usdc(&UsdLayer::new(root)).unwrap();
        let layer = read_layer(&bytes).unwrap();
        let world = layer.prims.iter().find(|p| p.path == "/World").unwrap();
        assert_eq!(world.props.get("q").unwrap().value, Some(Val::Num(vec![1.0, 2.0, 3.0, 4.0])));
    }

    #[test]
    fn references_payloads_variants_and_overs_are_written_as_text() {
        let mut root = UsdPrim::new("World", "Xform");
        let mut set = UsdPrim::new("Set", "Xform");
        set.references = vec![UsdArc::to("props/table.usda"), UsdArc { asset: "lib.usdc".into(), prim: Some("/Chair".into()) }];
        set.payloads = vec![UsdArc::to("heavy/forest.usdz")];
        let mut red = UsdVariant::new("red");
        let mut cloth = UsdPrim::over("Cloth");
        cloth.attrs.push(UsdAttr::new("primvars:displayColor", "color3f[]", Some(UsdValue::Vec3fs(vec![[1.0, 0.0, 0.0]]))));
        red.children.push(cloth);
        let mut tall = UsdVariant::new("tall");
        tall.attrs.push(UsdAttr::new("extent", "float3[]", Some(UsdValue::Vec3fs(vec![[1.0, 2.0, 1.0]]))));
        set.variant_sets = vec![
            UsdVariantSet { name: "look".into(), selection: Some("red".into()), variants: vec![red, UsdVariant::new("plain")] },
            UsdVariantSet { name: "size".into(), selection: None, variants: vec![tall] },
        ];
        root.children.push(set);
        let layer = UsdLayer::new(root);
        let text = usda(&layer);
        for want in [
            "prepend references = [@props/table.usda@, @lib.usdc@</Chair>]",
            "prepend payload = @heavy/forest.usdz@",
            "string look = \"red\"",
            "prepend variantSets = [\"look\", \"size\"]",
            "variantSet \"look\" = {",
            "\"red\" {",
            "over \"Cloth\"",
            "\"plain\" {",
            "float3[] extent = [(1, 2, 1)]",
        ] {
            assert!(text.contains(want), "missing {want:?} in\n{text}");
        }
        assert!(!text.contains("string size"), "a set without a selection selects nothing");
        // The text parses: the reader reports what it does not compose.
        let back = read_layer(text.as_bytes()).unwrap();
        assert!(back.prims.iter().any(|p| p.path == "/World/Set"));
        assert!(back.warnings.iter().any(|w| w.contains("variant")), "{:?}", back.warnings);
        // The binary form holds them too (checked against another USD reader); this crate's own
        // reader reports what it does not compose.
        let back = read_layer(&usdc(&layer).unwrap()).unwrap();
        assert!(back.prims.iter().any(|p| p.path == "/World/Set"));
        assert!(back.warnings.iter().any(|w| w.contains("payloads")), "{:?}", back.warnings);
        assert!(back.warnings.iter().any(|w| w.contains("variant")), "{:?}", back.warnings);
    }

    #[test]
    fn asset_paths_with_at_signs_read_back() {
        // The forms another USD writer uses: `@@@...@@@`, `\@@@` inside, a trailing `@` before the closing `@@@`.
        let assets = ["models/a@b.usda", "x@@@y", "a@", "plain"];
        let mut root = UsdPrim::new("World", "Xform");
        let mut set = UsdPrim::new("Set", "Xform");
        set.references = vec![UsdArc { asset: "m@x.usda".into(), prim: Some("/R".into()) }];
        for (i, a) in assets.iter().enumerate() {
            set.attrs.push(UsdAttr::new(&format!("a{i}"), "asset", Some(UsdValue::Asset((*a).into()))));
        }
        set.children.push(UsdPrim::new("After", "Xform"));
        root.children.push(set);
        let text = usda(&UsdLayer::new(root));
        for want in ["@@@m@x.usda@@@</R>", "@@@models/a@b.usda@@@", "@@@x\\@@@y@@@", "@@@a@@@@", "@plain@"] {
            assert!(text.contains(want), "missing {want:?} in\n{text}");
        }
        let back = read_layer(text.as_bytes()).unwrap();
        let set = back.prims.iter().find(|p| p.path == "/World/Set").unwrap();
        for (i, a) in assets.iter().enumerate() {
            assert_eq!(set.props.get(&format!("a{i}")).unwrap().value, Some(Val::Tok(vec![(*a).into()])), "{a}");
        }
        assert!(back.prims.iter().any(|p| p.path == "/World/Set/After"));
    }

    #[test]
    fn a_samples_only_attribute_keeps_its_interpolation() {
        let mut root = UsdPrim::new("World", "Xform");
        root.attrs.push(
            UsdAttr::new("primvars:c", "float3[]", None)
                .with_interpolation("vertex")
                .with_samples(vec![(1.0, UsdValue::Vec3fs(vec![[1.0, 2.0, 3.0]]))]),
        );
        let layer = UsdLayer::new(root);
        let text = usda(&layer);
        assert!(text.contains("float3[] primvars:c (\n"), "a declaration without a default carries the metadata:\n{text}");
        assert!(!text.contains("primvars:c ="), "no default is authored:\n{text}");
        for bytes in [text.as_bytes(), &usdc(&layer).unwrap()] {
            let back = read_layer(bytes).unwrap();
            let prop = back.prims.iter().find(|p| p.path == "/World").unwrap().props.get("primvars:c").unwrap().clone();
            assert_eq!(prop.interpolation.as_deref(), Some("vertex"));
            assert_eq!(prop.samples, vec![(1.0, Val::Num(vec![1.0, 2.0, 3.0]))]);
        }
    }

    /// A Crate file whose time samples open with a value block (type 51).
    #[test]
    fn a_blocked_first_sample_leaves_the_next_one_as_the_value() {
        let mut w = Writer::new();
        let (wp, wt) = w.add_path(0, "/", "W", false);
        let d = w.prop_path((wp, &wt), "d");
        w.root_spec(&UsdLayer::new(UsdPrim::new("W", "Xform"))).unwrap();
        let xform = rep(ty::TOKEN, codec::IS_INLINED, u64::from(w.token("Xform")));
        w.spec(wp, SPEC_PRIM, vec![("specifier", rep(ty::SPECIFIER, codec::IS_INLINED, 0)), ("typeName", xform)]);
        let mut times = 2u64.to_le_bytes().to_vec();
        times.extend(le(&[0.0, 10.0]));
        let times = rep(ty::DOUBLE_VECTOR, 0, w.raw(&times));
        let five = w.value(&UsdValue::Double(5.0)).unwrap();
        let block = rep(51, codec::IS_INLINED, 0);
        let mut t = 8i64.to_le_bytes().to_vec();
        t.extend_from_slice(&times.to_le_bytes());
        t.extend_from_slice(&8i64.to_le_bytes());
        t.extend_from_slice(&2u64.to_le_bytes());
        t.extend_from_slice(&block.to_le_bytes());
        t.extend_from_slice(&five.to_le_bytes());
        let samples = rep(ty::TIME_SAMPLES, 0, w.raw(&t));
        let double = rep(ty::TOKEN, codec::IS_INLINED, u64::from(w.token("double")));
        w.spec(d, SPEC_ATTRIBUTE, vec![("typeName", double), ("timeSamples", samples)]);
        let bytes = w.finish().unwrap();

        let layer = read_layer(&bytes).unwrap();
        let prop = layer.prims.iter().find(|p| p.path == "/W").unwrap().props.get("d").unwrap().clone();
        assert_eq!(prop.samples, vec![(10.0, Val::Num(vec![5.0]))]);
        assert_eq!(prop.value, Some(Val::Num(vec![5.0])), "the first retained sample, as in .usda");
        let text = "#usda 1.0\ndef Xform \"W\"\n{\n    double d.timeSamples = {\n        0: None,\n        10: 5,\n    }\n}\n";
        let from_text = read_layer(text.as_bytes()).unwrap();
        assert_eq!(from_text.prims.iter().find(|p| p.path == "/W").unwrap().props.get("d").unwrap().value, prop.value);
    }
}
