//! The parts of a PDF besides what its pages paint: the structure tree, the optional content
//! groups (layers), the named destinations, and each page's annotations with the destinations and
//! actions they carry.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Limits, PageRect, PageSpace};
use crate::pdfdoc::pdfdoc_char;
use crate::syntax::Pdf;
use crate::syntax::object::dict::keys::{
    A, AA, ACTUAL_TEXT, ALT, ANNOTS, BASE_STATE, CONTENTS, D, DEST, DESTS, F, H, K, KIDS, LANG, MARK_INFO, MCID, N, NAME, NAMES, NEXT, OBJ, OC, OCGS,
    OCPROPERTIES, OFF, ON, PARENT, PG, RECT, ROLE_MAP, S, STATE, STRUCT_PARENT, STRUCT_TREE_ROOT, SUBTYPE, T, TYPE, UF, URI,
};
use crate::syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Rect as PdfRect, String as PdfString};
use crate::syntax::page::Page;

/// Most structure tree entries (elements and the content they mark) read.
const MAX_STRUCT_NODES: usize = 200_000;
/// Deepest nesting of structure elements read.
const MAX_STRUCT_DEPTH: usize = 256;
/// Most RoleMap steps followed from one structure type.
const MAX_ROLE_STEPS: usize = 32;
/// Most annotations read on one page.
const MAX_ANNOTS: usize = 10_000;
/// Most actions read on one page, counting every event and `/Next` action.
const MAX_ACTIONS: usize = 10_000;
/// Longest `/Next` chain followed from one action.
const MAX_ACTION_DEPTH: usize = 64;
/// Most targets of one action (Hide fields, SetOCGState states and layers).
const MAX_TARGETS: usize = 1_000;
/// Most named destinations read.
const MAX_NAMES: usize = 100_000;
/// Most dictionary entries, tree nodes and key-value pairs inspected for named destinations.
const MAX_NAME_STEPS: usize = MAX_NAMES * 2;
/// Deepest name tree read.
const MAX_NAME_TREE_DEPTH: usize = 32;
/// Most optional content groups read.
const MAX_LAYERS: usize = 10_000;
/// Deepest field hierarchy followed for a field name.
const MAX_FIELD_DEPTH: usize = 32;

/// The fits of an explicit destination (ISO 32000-2 §12.3.2.2).
const FITS: [&str; 8] = ["XYZ", "Fit", "FitH", "FitV", "FitR", "FitB", "FitBH", "FitBV"];

/// The document-wide parts of a PDF.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Document {
    /// The catalog's `/MarkInfo /Marked`: the file says it is tagged.
    pub marked: bool,
    /// The catalog's `/Lang`.
    pub lang: Option<String>,
    /// The structure tree's top elements in order, or `None` when the file has no structure tree.
    pub structure: Option<Vec<StructElement>>,
    /// The optional content groups, in the order `/OCProperties /OCGs` lists them.
    pub layers: Vec<Layer>,
    /// The named destinations (`/Dests` and the `/Names /Dests` tree), by name.
    pub destinations: Vec<NamedDestination>,
    /// Part of the document was not read: a [`Limits`] budget ran out, or it has more structure
    /// entries, nesting, named destinations or layers than the reader follows.
    pub truncated: bool,
}

/// A structure element.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct StructElement {
    /// The structure type as written (`/S`).
    pub role: String,
    /// The standard structure type `role` is, or maps to through the RoleMap; `None` when it maps
    /// to none.
    pub standard: Option<String>,
    pub title: Option<String>,
    pub alt: Option<String>,
    pub actual_text: Option<String>,
    pub lang: Option<String>,
    /// The page (from 0) its content is on: its own `/Pg`, else the nearest ancestor's.
    pub page: Option<usize>,
    /// Its child elements and the content it marks, in order.
    pub kids: Vec<StructKid>,
}

/// One entry of a structure element's `/K`.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[non_exhaustive]
pub enum StructKid {
    Element(StructElement),
    /// The marked content on `page` whose `BDC` gives this MCID ([`super::PathPaint::mcid`]): in
    /// the page's content, or in the content of the XObject `stream` (by object number) when an
    /// MCR names one. Match form-local paint using [`super::PathPaint::mcid_stream`] as well.
    #[non_exhaustive]
    Content {
        page: Option<usize>,
        mcid: i64,
        stream: Option<i32>,
    },
    /// An object: an annotation ([`Annotation::object`]) or an XObject, by object number.
    #[non_exhaustive]
    Object {
        page: Option<usize>,
        object: Option<i32>,
    },
}

/// An optional content group.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Layer {
    pub name: String,
    /// Visible when the file opens, by the default configuration (`/D`).
    pub visible: bool,
    /// Its object number.
    pub object: Option<i32>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct NamedDestination {
    pub name: String,
    /// Whether the file names it with a name object (`/Dests`) or a string (the `/Names /Dests`
    /// tree).
    pub kind: DestinationNameKind,
    pub dest: Destination,
}

/// The kind of object that names a destination (ISO 32000-1:2008 §12.3.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum DestinationNameKind {
    Name,
    String,
}

/// Where a link or action goes.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Destination {
    /// The target page from 0: a page of this file, or for a remote destination the page number
    /// it gives.
    pub page: Option<usize>,
    /// The name of a destination given by name. In this file, `page`, `fit` and `params` are the
    /// named destination's when it exists: the one of the same kind (name or string) and bytes,
    /// else the one of the other kind with the same bytes.
    pub name: Option<String>,
    /// `XYZ`, `Fit`, `FitH`, `FitV`, `FitR`, `FitB`, `FitBH` or `FitBV`.
    pub fit: Option<String>,
    /// The fit's numbers in the target page's PDF user space (`XYZ`: left, top, zoom); `None`
    /// for `null`, which keeps the viewer's value.
    pub params: Vec<Option<f64>>,
}

/// An annotation on a page.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Annotation {
    /// `/Subtype`: `Link`, `Widget`, …
    pub subtype: String,
    /// Its `/Rect` in page points, in the space of the page's other rects.
    pub rect: PageRect,
    /// Its object number, which Hide targets and structure items name; `None` for an annotation
    /// written inside the page's `/Annots`.
    pub object: Option<i32>,
    /// A widget's fully qualified field name: the `/T` of it and its parents, joined with dots.
    pub field: Option<String>,
    /// `/F` (bit 2 hidden, bit 3 print, …).
    pub flags: u32,
    pub contents: Option<String>,
    pub struct_parent: Option<i64>,
    /// The names of the layers its `/OC` names: one group, or the groups of a membership
    /// dictionary.
    pub layers: Vec<String>,
    /// `/Dest`.
    pub dest: Option<Destination>,
    /// `/A`.
    pub action: Option<Action>,
    /// `/AA`, by event key in key order.
    pub events: Vec<Event>,
}

/// An action that runs on an event of an annotation (`/AA`).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Event {
    /// The event key: `E` enter, `X` exit, `D` down, `U` up, `Fo` focus, `Bl` blur, `PO`, `PC`,
    /// `PV`, `PI` page events, …
    pub event: String,
    pub action: Action,
}

/// An action and the actions that follow it.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Action {
    /// `/S`: `GoTo`, `GoToR`, `URI`, `Named`, `Hide`, `SetOCGState`, `JavaScript`, …
    pub kind: String,
    /// The destination of `GoTo`, `GoToR` and `GoToE`.
    pub dest: Option<Destination>,
    /// `/F`: the file, as a string or a file specification's `/UF` or `/F`.
    pub file: Option<String>,
    pub uri: Option<String>,
    /// A `Named` action's name: `NextPage`, `PrevPage`, `FirstPage`, `LastPage`, …
    pub name: Option<String>,
    /// A `Hide` action hides its targets (`true`) or shows them.
    pub hide: Option<bool>,
    /// A `Hide` action's targets.
    pub targets: Vec<Target>,
    /// A `SetOCGState` action's states in order, each with the layers it applies to.
    pub layer_states: Vec<LayerState>,
    /// `/Next`: the actions that run after this one, in order.
    pub next: Vec<Action>,
}

/// An annotation or field an action acts on.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Target {
    /// The object number of a target given by reference.
    pub object: Option<i32>,
    /// The target's fully qualified field name.
    pub field: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LayerState {
    /// `ON`, `OFF` or `Toggle`.
    pub state: String,
    pub layers: Vec<String>,
}

/// The structure tree, layers and named destinations of `pdf`, within `limits` (its
/// `max_objects` and `max_text_bytes`; the others bound page content).
pub fn document(pdf: &Pdf, limits: Limits) -> Document {
    let links = Links::new(pdf, &limits);
    let catalog = links.catalog();
    let mut truncated = false;
    let structure = structure(&links).map(|(elements, cut)| {
        truncated |= cut;
        elements
    });
    let layers = links.layers(&mut truncated);
    Document {
        marked: catalog.get::<Dict<'_>>(MARK_INFO).and_then(|m| m.get::<bool>(b"Marked")).unwrap_or(false),
        lang: links.text_of(&catalog, LANG),
        structure,
        layers,
        destinations: links.named_destinations(),
        truncated: truncated || links.truncated(),
    }
}

/// Decodes a text string: UTF-16BE or UTF-8 after a byte order mark, else UTF-8 when its bytes
/// are, else PDFDocEncoding.
fn decode_text(s: &PdfString<'_>) -> String {
    match s.as_bytes() {
        [0xFE, 0xFF, rest @ ..] => {
            char::decode_utf16(rest.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c))).map(|c| c.unwrap_or('\u{FFFD}')).collect()
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        b => match std::str::from_utf8(b) {
            Ok(utf8) if !b.is_ascii() => utf8.to_owned(),
            _ => b.iter().map(|&c| pdfdoc_char(c)).collect(),
        },
    }
}

/// A name's bytes as text: UTF-8 when they are, else PDFDocEncoding.
fn decode_name(n: &Name<'_>) -> String {
    let bytes: &[u8] = n.as_ref();
    std::str::from_utf8(bytes).map_or_else(|_| bytes.iter().map(|&c| pdfdoc_char(c)).collect(), str::to_owned)
}

/// An object given directly or by reference, with the reference's object.
fn resolve<'p>(pdf: &'p Pdf, item: MaybeRef<Object<'p>>) -> (Option<ObjectIdentifier>, Option<Object<'p>>) {
    match item {
        MaybeRef::Ref(r) => (Some(r.into()), pdf.xref().get::<Object<'p>>(r.into())),
        MaybeRef::NotRef(o) => (None, Some(o)),
    }
}

/// ISO 32000-1 §14.8.4 and ISO 32000-2 §14.8.4 standard structure types (`Hn` for any n).
fn is_standard(role: &str) -> bool {
    const STANDARD: &[&str] = &[
        "Document",
        "DocumentFragment",
        "Part",
        "Art",
        "Sect",
        "Div",
        "BlockQuote",
        "Caption",
        "TOC",
        "TOCI",
        "Index",
        "NonStruct",
        "Private",
        "Aside",
        "Title",
        "FENote",
        "P",
        "H",
        "L",
        "LI",
        "Lbl",
        "LBody",
        "Table",
        "TR",
        "TH",
        "TD",
        "THead",
        "TBody",
        "TFoot",
        "Span",
        "Quote",
        "Note",
        "Reference",
        "BibEntry",
        "Code",
        "Link",
        "Annot",
        "Ruby",
        "RB",
        "RT",
        "RP",
        "Warichu",
        "WT",
        "WP",
        "Figure",
        "Formula",
        "Form",
        "Sub",
        "Em",
        "Strong",
        "Artifact",
    ];
    STANDARD.contains(&role) || role.strip_prefix('H').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n != "0")
}

/// ISO 32000-1:2008 §12.3.2.3: a name object looks in `/Dests`; a byte string looks in the
/// `/Names /Dests` tree. Their bytes are identifiers, not decoded display labels.
type DestinationKey = (DestinationNameKind, Vec<u8>);

/// What resolving destinations and layers needs: the pages by object, and the named
/// destinations.
pub(super) struct Links<'p> {
    pdf: &'p Pdf,
    pages: HashMap<ObjectIdentifier, usize>,
    names: BTreeMap<DestinationKey, NamedDestination>,
    /// Not every named destination was read.
    names_truncated: bool,
    /// Objects the call may still examine.
    objects_left: Cell<usize>,
    objects_cut: Cell<bool>,
    /// Bytes of strings and names the call may still decode.
    text_left: Cell<usize>,
    text_cut: Cell<bool>,
}

impl<'p> Links<'p> {
    pub(super) fn new(pdf: &'p Pdf, limits: &Limits) -> Self {
        let pages = pdf.pages().iter().enumerate().filter_map(|(i, p)| Some((p.raw().obj_id()?, i))).collect();
        let mut links = Self {
            pdf,
            pages,
            names: BTreeMap::new(),
            names_truncated: false,
            objects_left: Cell::new(limits.max_objects),
            objects_cut: Cell::new(false),
            text_left: Cell::new(limits.max_text_bytes),
            text_cut: Cell::new(false),
        };
        links.read_names();
        links
    }

    /// A limit cut what the call read: the named destinations, the examined objects or the
    /// decoded text.
    pub(super) fn truncated(&self) -> bool {
        self.names_truncated || self.objects_cut.get() || self.text_cut.get()
    }

    /// Takes one object from the budget; `false`, and the call is cut, when none is left.
    fn examine(&self) -> bool {
        match self.objects_left.get().checked_sub(1) {
            Some(left) => {
                self.objects_left.set(left);
                true
            }
            None => {
                self.objects_cut.set(true);
                false
            }
        }
    }

    /// `item` resolved, after taking one object from the budget; `None` when none is left.
    fn fetch(&self, item: MaybeRef<Object<'p>>) -> Option<(Option<ObjectIdentifier>, Option<Object<'p>>)> {
        self.examine().then(|| resolve(self.pdf, item))
    }

    /// The object budget ran out.
    fn spent(&self) -> bool {
        self.objects_cut.get()
    }

    /// Takes `len` bytes from the text budget; `false`, and the call is cut, when they don't fit.
    /// Once the call is cut, nothing more is taken, however short.
    fn charge(&self, len: usize) -> bool {
        if self.text_cut.get() {
            return false;
        }
        match self.text_left.get().checked_sub(len) {
            Some(left) => {
                self.text_left.set(left);
                true
            }
            None => {
                self.text_cut.set(true);
                false
            }
        }
    }

    fn text(&self, s: &PdfString<'_>) -> Option<String> {
        self.charge(s.as_bytes().len()).then(|| decode_text(s))
    }

    fn name(&self, n: &Name<'_>) -> Option<String> {
        self.charge(n.len()).then(|| decode_name(n))
    }

    fn named_destinations(&self) -> Vec<NamedDestination> {
        let mut destinations: Vec<_> = self.names.values().cloned().collect();
        destinations.sort_by(|a, b| a.name.cmp(&b.name));
        destinations
    }

    /// A string entry, not looked up at all once the text budget is spent.
    fn text_of(&self, d: &Dict<'_>, key: &[u8]) -> Option<String> {
        if self.text_cut.get() {
            return None;
        }
        d.get::<PdfString<'_>>(key).and_then(|s| self.text(&s))
    }

    fn name_of(&self, d: &Dict<'_>, key: &[u8]) -> Option<String> {
        if self.text_cut.get() {
            return None;
        }
        d.get::<Name<'_>>(key).and_then(|n| self.name(&n))
    }

    /// A field's fully qualified name, from the `/T` of it and its parents; `None`, with `cut`
    /// set, when the parents go deeper than the reader follows or a budget runs out.
    fn field_name(&self, d: &Dict<'_>, cut: &mut bool) -> Option<String> {
        let mut parts = Vec::new();
        let mut node = Some(d.clone());
        for _ in 0..MAX_FIELD_DEPTH {
            let Some(d) = node.take() else { break };
            if self.text_cut.get() || !self.examine() {
                *cut = true;
                return None;
            }
            if let Some(part) = d.get::<PdfString<'_>>(T) {
                let Some(part) = self.text(&part) else {
                    *cut = true;
                    return None;
                };
                parts.push(part);
            }
            node = d.get::<Dict<'_>>(PARENT);
        }
        if node.is_some() {
            *cut = true;
            return None;
        }
        parts.reverse();
        (!parts.is_empty()).then(|| parts.join("."))
    }

    fn catalog(&self) -> Dict<'p> {
        self.pdf.xref().get::<Dict<'p>>(self.pdf.xref().root_id()).unwrap_or_default()
    }

    fn page_of(&self, d: &Dict<'_>) -> Option<usize> {
        d.get_ref(PG).and_then(|r| self.pages.get(&r.into()).copied())
    }

    fn read_names(&mut self) {
        let catalog = self.catalog();
        let mut found = Vec::new();
        let mut steps = MAX_NAME_STEPS;
        // PDF 1.1: a dictionary from names to destinations.
        if let Some(dests) = catalog.get::<Dict<'p>>(DESTS) {
            for (key, value) in dests.entries() {
                if found.len() >= MAX_NAMES || steps == 0 || !self.examine() {
                    self.names_truncated = true;
                    break;
                }
                steps -= 1;
                if let Some(value) = resolve(self.pdf, value).1 {
                    found.extend(self.name(&key).map(|name| ((DestinationNameKind::Name, key.as_ref().to_vec()), name, value)));
                }
            }
        }
        if let Some(tree) = catalog.get::<Dict<'p>>(NAMES).and_then(|n| n.get_raw::<Object<'p>>(DESTS)) {
            self.name_tree(tree, 0, &mut HashSet::new(), &mut found, &mut steps);
        }
        for ((kind, bytes), name, value) in found {
            if let Some(dest) = self.destination(&value, true) {
                self.names.entry((kind, bytes)).or_insert(NamedDestination { name, kind, dest });
            }
        }
    }

    fn name_tree(
        &mut self,
        node: MaybeRef<Object<'p>>,
        depth: usize,
        seen: &mut HashSet<ObjectIdentifier>,
        found: &mut Vec<(DestinationKey, String, Object<'p>)>,
        steps: &mut usize,
    ) {
        if *steps == 0 {
            self.names_truncated = true;
            return;
        }
        *steps -= 1;
        let Some((id, Some(Object::Dict(node)))) = self.fetch(node) else { return };
        if id.is_some_and(|id| !seen.insert(id)) {
            return;
        }
        if depth >= MAX_NAME_TREE_DEPTH {
            self.names_truncated = true;
            return;
        }
        if let Some(names) = node.get::<Array<'p>>(NAMES) {
            let mut items = names.raw_iter();
            while let (Some(key), Some(value)) = (items.next(), items.next()) {
                // No name decodes once the text budget is spent.
                if found.len() >= MAX_NAMES || *steps == 0 || self.text_cut.get() || !self.examine() {
                    self.names_truncated = true;
                    return;
                }
                *steps -= 1;
                if let (Some(Object::String(key)), Some(value)) = (resolve(self.pdf, key).1, resolve(self.pdf, value).1) {
                    found.extend(self.text(&key).map(|name| ((DestinationNameKind::String, key.as_bytes().to_vec()), name, value)));
                }
            }
        }
        // An indirect `/Kids` array is read once, like a node: nodes that share one, given
        // directly, would otherwise make the walk exponential in the tree's depth.
        let kids = match node.get_raw::<Object<'p>>(KIDS) {
            Some(MaybeRef::Ref(r)) if !seen.insert(r.into()) => return,
            Some(kids) => kids,
            None => return,
        };
        let Some((_, Some(Object::Array(kids)))) = self.fetch(kids) else { return };
        for kid in kids.raw_iter() {
            self.name_tree(kid, depth + 1, seen, found, steps);
            if self.names_truncated || self.spent() {
                return;
            }
        }
    }

    /// A destination: an explicit array, a name or string naming one, or a dictionary with `/D`.
    /// `local`: it is in this file, so its page is a page of this file and a name resolves through
    /// this file's named destinations.
    fn destination(&self, obj: &Object<'p>, local: bool) -> Option<Destination> {
        // A file may name a destination with the other kind of object than the one that defines
        // it; the exact kind wins when both exist.
        let named = |bytes: &[u8], name: String, kind: DestinationNameKind, other: DestinationNameKind| {
            let found = || self.names.get(&(kind, bytes.to_vec())).or_else(|| self.names.get(&(other, bytes.to_vec())));
            let mut dest = if local { found().map(|n| n.dest.clone()).unwrap_or_default() } else { Destination::default() };
            dest.name = Some(name);
            dest
        };
        match obj {
            Object::Array(a) => Some(self.explicit(a, local)),
            Object::Name(n) => self.name(n).map(|name| named(n.as_ref(), name, DestinationNameKind::Name, DestinationNameKind::String)),
            Object::String(s) => self.text(s).map(|name| named(s.as_bytes(), name, DestinationNameKind::String, DestinationNameKind::Name)),
            Object::Dict(d) => d.get::<Array<'p>>(D).map(|a| self.explicit(&a, local)),
            _ => None,
        }
    }

    fn explicit(&self, a: &Array<'p>, local: bool) -> Destination {
        let mut items = a.raw_iter();
        let page = match items.next() {
            Some(MaybeRef::Ref(r)) if local => self.pages.get(&r.into()).copied(),
            Some(MaybeRef::NotRef(Object::Number(n))) => usize::try_from(n.as_i64()).ok(),
            _ => None,
        };
        let fit = match items.next() {
            Some(MaybeRef::NotRef(Object::Name(n))) => FITS.iter().find(|f| f.as_bytes() == n.as_ref()).map(|f| (*f).to_owned()),
            _ => None,
        };
        let params = items
            .take(4)
            .map(|item| match item {
                MaybeRef::NotRef(Object::Number(n)) => Some(n.as_f64()),
                _ => None,
            })
            .collect();
        Destination { page, name: None, fit, params }
    }

    fn layers(&self, truncated: &mut bool) -> Vec<Layer> {
        let Some(props) = self.catalog().get::<Dict<'p>>(OCPROPERTIES) else { return Vec::new() };
        let config = props.get::<Dict<'p>>(D).unwrap_or_default();
        let base_off = config.get::<Name<'_>>(BASE_STATE).as_deref() == Some(b"OFF".as_slice());
        let mut listed = |key: &[u8]| -> HashSet<ObjectIdentifier> {
            let mut ids = HashSet::new();
            for item in config.get::<Array<'p>>(key).map(|a| a.raw_iter()).into_iter().flatten() {
                if ids.len() >= MAX_LAYERS || !self.examine() {
                    *truncated = true;
                    break;
                }
                ids.extend(item.as_obj_ref().map(ObjectIdentifier::from));
            }
            ids
        };
        let (on, off) = (listed(ON), listed(OFF));
        let mut out = Vec::new();
        for item in props.get::<Array<'p>>(OCGS).map(|a| a.raw_iter()).into_iter().flatten() {
            if out.len() >= MAX_LAYERS {
                *truncated = true;
                break;
            }
            let Some((id, obj)) = self.fetch(item) else { break };
            let Some(Object::Dict(group)) = obj else { continue };
            let visible = match id {
                Some(id) if off.contains(&id) => false,
                Some(id) if on.contains(&id) => true,
                _ => !base_off,
            };
            out.push(Layer { name: self.text_of(&group, NAME).unwrap_or_default(), visible, object: id.map(|id| id.obj_number) });
        }
        out
    }

    /// The names of the groups an `/OC` entry names: one group, or a membership dictionary's.
    /// Sets `cut` when a membership dictionary names more groups than the reader follows.
    fn oc_layers(&self, oc: Option<Dict<'p>>, cut: &mut bool) -> Vec<String> {
        let Some(oc) = oc else { return Vec::new() };
        if oc.get::<Name<'_>>(TYPE).as_deref() != Some(b"OCMD".as_slice()) {
            return self.text_of(&oc, NAME).into_iter().collect();
        }
        match oc.get::<Object<'p>>(OCGS) {
            Some(Object::Dict(group)) => self.text_of(&group, NAME).into_iter().collect(),
            Some(Object::Array(groups)) => {
                let mut names = Vec::new();
                for (i, item) in groups.raw_iter().enumerate() {
                    if i >= MAX_LAYERS {
                        *cut = true;
                        break;
                    }
                    let Some((_, obj)) = self.fetch(item) else {
                        *cut = true;
                        break;
                    };
                    if let Some(Object::Dict(group)) = obj {
                        names.extend(self.text_of(&group, NAME));
                    }
                }
                names
            }
            _ => Vec::new(),
        }
    }
}

/// One page's annotations, and whether a limit cut them short.
pub(super) fn annotations<'p>(page: &Page<'p>, space: &PageSpace, links: &Links<'p>) -> (Vec<Annotation>, bool) {
    let mut actions = Actions { links, left: MAX_ACTIONS, truncated: false };
    let mut out = Vec::new();
    for item in page.raw().get::<Array<'p>>(ANNOTS).map(|a| a.raw_iter()).into_iter().flatten() {
        if out.len() >= MAX_ANNOTS {
            actions.truncated = true;
            break;
        }
        let Some((id, obj)) = links.fetch(item) else { break };
        let Some(Object::Dict(a)) = obj else { continue };
        let Some(r) = a.get::<PdfRect>(RECT) else { continue };
        let subtype = links.name_of(&a, SUBTYPE).unwrap_or_default();
        let events = actions.events(&a);
        out.push(Annotation {
            rect: space.rect([r.x0.min(r.x1), r.y0.min(r.y1), r.x0.max(r.x1), r.y0.max(r.y1)]),
            object: id.map(|id| id.obj_number),
            // A markup annotation's `/T` is its author, not a field name.
            field: if subtype == "Widget" { links.field_name(&a, &mut actions.truncated) } else { None },
            flags: a.get::<u32>(F).unwrap_or(0),
            contents: links.text_of(&a, CONTENTS),
            struct_parent: a.get::<i64>(STRUCT_PARENT),
            layers: links.oc_layers(a.get::<Dict<'p>>(OC), &mut actions.truncated),
            dest: a.get::<Object<'p>>(DEST).and_then(|d| links.destination(&d, true)),
            action: a.get_raw::<Object<'p>>(A).and_then(|o| actions.action(o, 0, &mut Vec::new())),
            events,
            subtype,
        });
    }
    (out, actions.truncated)
}

/// Reads actions within one page's budget.
struct Actions<'l, 'p> {
    links: &'l Links<'p>,
    left: usize,
    truncated: bool,
}

impl<'p> Actions<'_, 'p> {
    /// An annotation's `/AA` actions, by event key in key order. Each entry counts against the
    /// object budget, and nothing is read once the action, object or text budget is spent.
    fn events(&mut self, a: &Dict<'p>) -> Vec<Event> {
        let links = self.links;
        if !a.contains_key(AA) {
            return Vec::new();
        }
        if self.left == 0 || links.spent() || links.text_cut.get() {
            self.truncated = true;
            return Vec::new();
        }
        let Some(aa) = a.get::<Dict<'p>>(AA) else { return Vec::new() };
        let mut events = Vec::new();
        // `keys()` reads no values; `entries()` would read and sort every entry before the first
        // one is charged.
        for key in aa.keys() {
            if self.left == 0 || !links.examine() {
                self.truncated = true;
                break;
            }
            let Some(value) = aa.get_raw::<Object<'p>>(key.as_ref()) else { continue };
            let Some(event) = links.name(&key) else {
                self.truncated = true;
                break;
            };
            if let Some(action) = self.action(value, 0, &mut Vec::new()) {
                events.push((key, Event { event, action }));
            }
        }
        events.sort_by(|(a, _), (b, _)| a.as_ref().cmp(b.as_ref()));
        events.into_iter().map(|(_, event)| event).collect()
    }

    /// `item` as an action, with the actions that follow it. `chain` holds the objects of the
    /// actions it follows, so a `/Next` loop ends.
    fn action(&mut self, item: MaybeRef<Object<'p>>, depth: usize, chain: &mut Vec<ObjectIdentifier>) -> Option<Action> {
        // Every reference looked at counts, the ones that close a loop or go too deep too, so
        // repeated references can't multiply the work.
        if self.left == 0 || !self.links.examine() {
            self.truncated = true;
            return None;
        }
        self.left -= 1;
        if depth >= MAX_ACTION_DEPTH || item.as_obj_ref().is_some_and(|r| chain.contains(&r.into())) {
            self.truncated = true;
            return None;
        }
        let (id, obj) = resolve(self.links.pdf, item);
        let Some(Object::Dict(d)) = obj else { return None };
        let links = self.links;
        let kind = links.name_of(&d, S).unwrap_or_default();
        let mut action = Action {
            dest: match kind.as_str() {
                "GoTo" => d.get::<Object<'p>>(D).and_then(|o| links.destination(&o, true)),
                "GoToR" | "GoToE" => d.get::<Object<'p>>(D).and_then(|o| links.destination(&o, false)),
                _ => None,
            },
            file: match d.get::<Object<'p>>(F) {
                Some(Object::String(s)) => links.text(&s),
                Some(Object::Dict(spec)) => links.text_of(&spec, UF).or_else(|| links.text_of(&spec, F)),
                _ => None,
            },
            uri: links.text_of(&d, URI),
            name: if kind == "Named" { links.name_of(&d, N) } else { None },
            hide: (kind == "Hide").then(|| d.get::<bool>(H).unwrap_or(true)),
            targets: if kind == "Hide" { self.targets(d.get_raw::<Object<'p>>(T)) } else { Vec::new() },
            layer_states: if kind == "SetOCGState" { self.layer_states(d.get::<Array<'p>>(STATE)) } else { Vec::new() },
            ..Action::default()
        };
        action.kind = kind;
        if let Some(next) = d.get_raw::<Object<'p>>(NEXT) {
            chain.extend(id);
            match links.fetch(next).unwrap_or_default() {
                (_, Some(Object::Array(list))) => {
                    for item in list.raw_iter() {
                        if self.left == 0 || links.spent() {
                            self.truncated = true;
                            break;
                        }
                        action.next.extend(self.action(item, depth + 1, chain));
                    }
                }
                (Some(nid), Some(Object::Dict(_))) => action.next.extend(self.action(MaybeRef::Ref(nid.into()), depth + 1, chain)),
                (None, Some(dict @ Object::Dict(_))) => action.next.extend(self.action(MaybeRef::NotRef(dict), depth + 1, chain)),
                _ => {}
            }
            if id.is_some() {
                chain.pop();
            }
        }
        Some(action)
    }

    fn targets(&mut self, t: Option<MaybeRef<Object<'p>>>) -> Vec<Target> {
        let Some(t) = t else { return Vec::new() };
        let links = self.links;
        let target = |(id, obj): (Option<ObjectIdentifier>, Option<Object<'p>>), cut: &mut bool| match obj {
            Some(Object::String(s)) => links.text(&s).map(|field| Target { object: None, field: Some(field) }),
            Some(Object::Dict(d)) => {
                // A markup annotation's `/T` is its author, not a field name.
                let field = matches!(d.get::<Name<'_>>(SUBTYPE).as_deref(), None | Some(b"Widget"));
                Some(Target { object: id.map(|id| id.obj_number), field: if field { links.field_name(&d, cut) } else { None } })
            }
            _ => None,
        };
        match links.fetch(t) {
            Some((_, Some(Object::Array(list)))) => {
                let mut out = Vec::new();
                for item in list.raw_iter() {
                    let Some(item) = (out.len() < MAX_TARGETS).then(|| links.fetch(item)).flatten() else {
                        self.truncated = true;
                        break;
                    };
                    out.extend(target(item, &mut self.truncated));
                }
                out
            }
            Some(one) => target(one, &mut self.truncated).into_iter().collect(),
            None => Vec::new(),
        }
    }

    fn layer_states(&mut self, state: Option<Array<'p>>) -> Vec<LayerState> {
        let mut out: Vec<LayerState> = Vec::new();
        let mut active_state = false;
        for (i, item) in state.map(|a| a.raw_iter()).into_iter().flatten().enumerate() {
            let Some(item) = (i < MAX_TARGETS).then(|| self.links.fetch(item)).flatten() else {
                self.truncated = true;
                break;
            };
            match item {
                (_, Some(Object::Name(n))) => {
                    let state = self.links.name(&n);
                    active_state = state.is_some();
                    out.extend(state.map(|state| LayerState { state, layers: Vec::new() }));
                }
                (_, Some(Object::Dict(group))) if active_state => {
                    let name = self.links.text_of(&group, NAME);
                    // A state that lost a group's name to the text budget is left out, not listed
                    // with part of its groups.
                    if name.is_none() && self.links.text_cut.get() {
                        out.pop();
                        active_state = false;
                    } else if let Some(last) = out.last_mut() {
                        last.layers.extend(name);
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// The structure tree's top elements, and whether a limit cut it short.
fn structure(links: &Links<'_>) -> Option<(Vec<StructElement>, bool)> {
    let root = links.catalog().get::<Dict<'_>>(STRUCT_TREE_ROOT)?;
    let mut tree = Tree { links, role_map: root.get::<Dict<'_>>(ROLE_MAP).unwrap_or_default(), nodes: 0, seen: HashSet::new(), truncated: false };
    let kids = tree.kids(root.get_raw::<Object<'_>>(K), None, 0);
    let elements = kids
        .into_iter()
        .filter_map(|k| match k {
            StructKid::Element(e) => Some(e),
            _ => None,
        })
        .collect();
    Some((elements, tree.truncated))
}

struct Tree<'l, 'p> {
    links: &'l Links<'p>,
    role_map: Dict<'p>,
    nodes: usize,
    /// Elements read, so an element given twice, or a loop, is read once.
    seen: HashSet<ObjectIdentifier>,
    truncated: bool,
}

impl<'p> Tree<'_, 'p> {
    /// The entries of a `/K`. Each one looked at counts against the object budget, one that does
    /// not resolve too.
    fn kids(&mut self, k: Option<MaybeRef<Object<'p>>>, page: Option<usize>, depth: usize) -> Vec<StructKid> {
        let mut out = Vec::new();
        match k.map(|k| self.fetch(k)) {
            Some(Some((_, Some(Object::Array(list))))) => {
                for item in list.raw_iter() {
                    let Some((id, obj)) = self.fetch(item) else { break };
                    out.extend(obj.and_then(|obj| self.kid(id, obj, page, depth)));
                    if self.truncated {
                        break;
                    }
                }
            }
            Some(Some((id, Some(obj)))) => out.extend(self.kid(id, obj, page, depth)),
            _ => {}
        }
        out
    }

    fn fetch(&mut self, item: MaybeRef<Object<'p>>) -> Option<(Option<ObjectIdentifier>, Option<Object<'p>>)> {
        let fetched = self.links.fetch(item);
        self.truncated |= fetched.is_none();
        fetched
    }

    fn kid(&mut self, id: Option<ObjectIdentifier>, obj: Object<'p>, page: Option<usize>, depth: usize) -> Option<StructKid> {
        if self.nodes >= MAX_STRUCT_NODES {
            self.truncated = true;
            return None;
        }
        self.nodes += 1;
        let d = match obj {
            Object::Number(n) => return Some(StructKid::Content { page, mcid: n.as_i64(), stream: None }),
            Object::Dict(d) => d,
            _ => return None,
        };
        let page = self.links.page_of(&d).or(page);
        match d.get::<Name<'_>>(TYPE).as_deref() {
            Some(b"MCR") => Some(StructKid::Content { page, mcid: d.get::<i64>(MCID)?, stream: d.get_ref(b"Stm").map(|r| r.obj_number) }),
            Some(b"OBJR") => Some(StructKid::Object { page, object: d.get_ref(OBJ).map(|r| r.obj_number) }),
            _ => {
                if id.is_some_and(|id| !self.seen.insert(id)) {
                    return None;
                }
                if depth >= MAX_STRUCT_DEPTH {
                    self.truncated = true;
                    return None;
                }
                // The role is decoded before the subtree, which may spend the text budget.
                let role = d.get::<Name<'p>>(S);
                let role_text = role.as_ref().and_then(|r| self.links.name(r));
                Some(StructKid::Element(StructElement {
                    standard: role.as_ref().zip(role_text.clone()).and_then(|(r, text)| self.standard(r, text)),
                    title: self.links.text_of(&d, T),
                    alt: self.links.text_of(&d, ALT),
                    actual_text: self.links.text_of(&d, ACTUAL_TEXT),
                    lang: self.links.text_of(&d, LANG),
                    page,
                    kids: self.kids(d.get_raw::<Object<'p>>(K), page, depth + 1),
                    role: role_text.unwrap_or_default(),
                }))
            }
        }
    }

    /// The standard type `role` (decoded as `text`) is, or reaches within `MAX_ROLE_STEPS` RoleMap
    /// steps.
    fn standard(&self, role: &Name<'_>, mut text: String) -> Option<String> {
        let mut name = role.clone();
        for step in 0..=MAX_ROLE_STEPS {
            if is_standard(&text) {
                return Some(text);
            }
            if step == MAX_ROLE_STEPS {
                break;
            }
            name = self.role_map.get::<Name<'p>>(name.as_ref())?;
            text = self.links.name(&name)?;
        }
        None
    }
}
