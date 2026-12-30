//! Linearized full saves (fast web view, ISO 32000-1 Annex F): a reader that fetches the file in
//! ranges can show the first page before the rest arrives.
//!
//! The objects are the ones [`super::write_full`] writes (everything reachable from the trailer),
//! renumbered for the linearized order. Each page gets the attributes it inherits from the page
//! tree (`/Resources`, `/MediaBox`, `/CropBox`, `/Rotate`) as its own entries. The first part holds,
//! with the highest numbers: the linearization dictionary, the catalog part, the first page (its
//! page object, its content streams, then every other object it uses) and the hint stream, which
//! has the last number. The catalog part is the catalog, the objects reached from its
//! `/ViewerPreferences` and `/OpenAction` entries, the indirect `/PageMode` object, the indirect
//! `/OCProperties` and `/AcroForm` dictionaries, the `/Threads` dictionaries themselves (without
//! following their layers, fields or beads), and the encryption dictionary with what it refers
//! to. The outline hierarchy ends the first page's part when
//! `/PageMode` is `/UseOutlines`. The second part, numbered from 1, holds each other page laid out
//! like the first, the objects several of those pages share, and everything else (the outlines
//! first, then the thumbnails in page order, then the page tree, document information and
//! metadata). Each article bead goes with its own page, and every bead gets a `/T` entry naming
//! its thread. A page tree that lists a page twice, or whose leaf is a dictionary of another type,
//! is refused. The file ends with the
//! main cross-reference table; the first page's table comes right after the linearization
//! dictionary. The hint stream, written before the first page, carries the page offset, shared
//! object and outline hint tables, encrypted like any other stream when the document is. It has no
//! thumbnail hint table. The first page part holds the page that `/OpenAction` opens (an explicit
//! destination or a `/GoTo` action with one), named in the linearization dictionary's `/P`, and the
//! document's first page otherwise. The other pages follow in page order, and the page offset hint
//! table lists every page in page order, the first page included.
//!
//! Content hints give the exact range when all of a page's content streams follow its page object
//! in its section. Otherwise they give offset 0 and the whole page section's length; content
//! outside that section is covered by the page's shared object hints. Outlines are written in
//! display order, depth first through `/First` and `/Next`, the descendants of closed items after
//! the items shown, followed by their other dependencies.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::cos::CosError;
use crate::cos::document::Document;
use crate::cos::object::{Dict, ObjRef, Object, Stream};
use crate::cos::security::each_ef;
use crate::cos::writer::{
    SaveOptions, collect_refs, defines_unsupported, each_trailer_ef, full_save_order, full_save_trailer, keyless_check, keyless_stream_check,
    prepared, renumber, stamp_mod_date, unsupported_stream, write_dict, write_indirect, written_object,
};

/// Catalog entries whose objects opening the document needs, followed in full: they go with the
/// catalog.
const OPEN_KEYS: [&[u8]; 2] = [b"ViewerPreferences", b"OpenAction"];
/// Page attributes a page inherits from the page tree (ISO 32000-1 Table 30).
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
/// The page entry whose object is not part of what the page uses: its thumbnail (shown without the
/// page). A page's `/Parent` leads to the page tree, which the walks of a page do not enter.
const NOT_USED: &[u8] = b"Thumb";
/// A bead's entries leading to its thread and to the beads of other pages, which the walks of a
/// page do not follow: each bead goes with its own page.
const BEAD_LINKS: [&[u8]; 3] = [b"T", b"N", b"V"];
/// Deepest page tree read.
const MAX_TREE_DEPTH: usize = 64;
/// Most objects and links counted over the walks of every page: each page walks all it uses, so
/// pages that share a large set of objects or long link lists cost pages × (objects + links). The
/// direct objects the pages and page tree nodes inherit are counted against the same limit, once
/// for each copy.
const MAX_PAGE_USES: usize = 1 << 23;
/// Width of the numbers filled in once the layout is known.
const WIDTH: usize = 10;
/// Files must stay below this many bytes for their offsets to fit [`WIDTH`] digits.
const MAX_FILE: u64 = 10_000_000_000;

fn failed(why: &str) -> CosError {
    CosError::Syntax { offset: 0, detail: format!("can't linearize the document: {why}") }
}

/// The linearized order of the objects, by part, as output numbers.
struct Plan {
    /// The linearization dictionary: the first object of the first page's cross-reference table.
    first: u32,
    /// The hint stream: the last object.
    hint: u32,
    /// The page number (from 0) of the first page, the one the document opens showing.
    opened: usize,
    /// One more than the highest number.
    size: u32,
    /// The catalog part.
    open: Vec<u32>,
    /// The first page: its page object, its content streams, then every other object it uses.
    first_page: Vec<u32>,
    /// Each other page: its page object, its content streams, then the objects only it uses.
    pages: Vec<Vec<u32>>,
    /// How many content streams follow each page's page object, or `None` if some lie elsewhere.
    contents: Vec<Option<usize>>,
    /// The objects several pages (not the first) use.
    shared: Vec<u32>,
    /// The rest.
    other: Vec<u32>,
    /// The outline hierarchy, which lies together at the end of the first page or at the start of
    /// the rest.
    outlines: Vec<u32>,
    /// For each page but the first, the shared object hint table entries of the objects it uses
    /// from the first page and from [`Self::shared`].
    shared_ids: Vec<Vec<u32>>,
}

/// Write `doc` in full as a linearized file with classic cross-reference tables.
///
/// The objects written are the ones [`super::write_full`] writes, and the document's security
/// applies to them in the same way; the hint stream is encrypted too. [`SaveOptions::object_streams`]
/// is not used: a linearized file here never packs objects into object streams. A document whose
/// catalog has no page tree, or whose page tree has no pages or is not a tree of `/Kids` arrays of
/// references, is refused, as is a file of 10 GB or more.
pub fn write_linearized(doc: &Document, opts: &SaveOptions) -> Result<Vec<u8>, CosError> {
    if doc.stream_limited() {
        return Err(CosError::ReadOnlyLimit);
    }
    keyless_check(doc)?;
    if doc.security().is_some_and(|h| !h.has_key() && !h.survives_renumbering()) {
        return Err(CosError::Security(
            "the embedded files are encrypted and the document was opened without their password: open it with the password to save it in full"
                .into(),
        ));
    }
    let mut reader = doc.object_reader();
    stamp_mod_date(&mut reader.document, opts);
    let trailer_in = reader.document.trailer().clone();
    let (map, order, mut kept) = full_save_order(&mut reader, &trailer_in, true)?;
    let mut objects: Vec<Arc<Object>> = Vec::with_capacity(order.len());
    for (i, (r, is_stream)) in order.iter().enumerate() {
        let o = written_object(&mut reader, *r, *is_stream, kept.get_mut(i).and_then(Option::take))?;
        let document = &reader.document;
        if let Object::Stream(s) = &*o
            && document.security().is_some_and(|h| h.has_key() && defines_unsupported(h))
            && document.reads_as_stored(s)
        {
            return Err(unsupported_stream());
        }
        objects.push(o);
    }
    // Objects by index into `order`; `map` gives each reference its index plus one.
    let index = |r: ObjRef| map.get(&r).map(|n| *n as usize - 1);
    let tree = Graph { objects: &objects, index: &index, pages: &HashSet::new(), beads: &HashSet::new() }.pages(&trailer_in)?;
    // Each page gets what it inherits as its own entries, so the page and what it uses suffice to
    // show it, and the page tree's nodes keep none (ISO 32000-1 F.3.7).
    for (page, inherited) in &tree.inherited {
        if let Some(Object::Dict(d)) = objects.get(*page).map(|o| &**o) {
            let mut d = d.clone();
            for (key, value) in inherited.iter() {
                d.set(key.clone(), value.clone());
            }
            objects[*page] = Arc::new(Object::Dict(d));
        }
    }
    for node in &tree.nodes {
        if let Some(Object::Dict(d)) = objects.get(*node).map(|o| &**o)
            && INHERITED.iter().any(|k| d.contains(k))
        {
            let mut d = d.clone();
            for key in INHERITED {
                d.remove(key);
            }
            objects[*node] = Arc::new(Object::Dict(d));
        }
    }
    let beads = fill_bead_threads(&mut objects, &index, tree.root);
    // An `/EF` in what a page tree node lost is written only if a page inherits it, so the embedded files are found again.
    if reader.document.output_handler().is_some_and(crate::crypt::SecurityHandler::embedded_files_differ) {
        let files = embedded_files(&objects, &index, &trailer_in);
        reader.document.set_written_embedded_files(files.into_iter().map(|i| order[i].0.num).filter(|n| *n != u32::MAX).collect());
    }
    for ((r, _), o) in order.iter().zip(&objects) {
        if let Object::Stream(s) = &**o {
            keyless_stream_check(&reader.document, r.num, s)?;
        }
    }
    let page_set: HashSet<usize> = tree.pages.iter().copied().collect();
    let graph = Graph { objects: &objects, index: &index, pages: &page_set, beads: &beads };
    let (plan, number) = plan(&graph, &trailer_in, &tree)?;

    // Each object serialized under its new number, encrypted when the document is.
    let new_map: HashMap<ObjRef, u32> = map.iter().map(|(r, n)| (*r, number[*n as usize - 1])).collect();
    let mut bytes: HashMap<u32, Vec<u8>> = HashMap::with_capacity(objects.len());
    for (i, o) in objects.iter().enumerate() {
        let num = number[i];
        let o = renumber(&prepared(&reader.document, order[i].0.num, num, 0, o), &new_map);
        let mut out = Vec::new();
        write_indirect(num, 0, &o, &mut out);
        bytes.insert(num, out);
    }
    drop(objects);
    let version = reader.document.version().chars().take(3).collect::<String>();
    let version = if version.as_str() < "1.2" { "1.2".to_string() } else { version };
    let mut head = format!("%PDF-{version}\n").into_bytes();
    head.extend_from_slice(&[b'%', 0xE2, 0xE3, 0xCF, 0xD3, b'\n']);
    // A new identifier hashes the objects' bytes, in the order they are written.
    let body: Vec<u8> =
        if reader.document.new_id_required() { written_order(&plan).filter_map(|n| bytes.get(n)).flatten().copied().collect() } else { Vec::new() };
    let mut trailer = full_save_trailer(&reader.document, &trailer_in, &new_map, opts, &body);
    trailer.set(b"Size".to_vec(), Object::Int(i64::from(plan.size)));
    trailer.remove(b"Prev");
    lay_out(&reader.document, &plan, &bytes, &head, &trailer)
}

/// The indices of the objects an `/EF` in `objects` or directly in the trailer refers to.
fn embedded_files(objects: &[Arc<Object>], index: &dyn Fn(ObjRef) -> Option<usize>, trailer: &Dict) -> HashSet<usize> {
    let (mut files, mut scanned) = (HashSet::new(), HashSet::new());
    let mut on_ef = |ef: &Object| {
        let ef = match ef {
            Object::Ref(r) => index(*r).filter(|i| scanned.insert(*i)).and_then(|i| objects.get(i)).map(|o| &**o),
            _ => Some(ef),
        };
        if let Some(Object::Dict(ef)) = ef {
            files.extend(ef.iter().filter_map(|(_, v)| if let Object::Ref(r) = v { index(*r) } else { None }));
        }
    };
    each_trailer_ef(trailer, &mut on_ef);
    for o in objects {
        each_ef(o, &mut on_ef);
    }
    files
}

/// The objects in the order they are written, the linearization dictionary and the hint stream
/// left out.
fn written_order(plan: &Plan) -> impl Iterator<Item = &u32> {
    plan.open.iter().chain(&plan.first_page).chain(plan.pages.iter().flatten()).chain(&plan.shared).chain(&plan.other)
}

/// The page tree read from the catalog.
struct Tree {
    root: usize,
    /// The pages, in order.
    pages: Vec<usize>,
    /// The page tree's nodes.
    nodes: HashSet<usize>,
    /// For each page that inherits attributes it doesn't have, the entries to give it.
    inherited: Vec<(usize, Dict)>,
}

/// The objects to write and how a reference finds one of them.
struct Graph<'a> {
    objects: &'a [Arc<Object>],
    index: &'a dyn Fn(ObjRef) -> Option<usize>,
    /// The page objects, whose thumbnails their walks leave out.
    pages: &'a HashSet<usize>,
    /// The beads of the catalog's threads, whose walks leave out their thread and neighbors.
    beads: &'a HashSet<usize>,
}

impl Graph<'_> {
    fn dict(&self, i: usize) -> Option<&Dict> {
        match self.objects.get(i).map(|o| &**o) {
            Some(Object::Dict(d)) => Some(d),
            Some(Object::Stream(s)) => Some(&s.dict),
            _ => None,
        }
    }

    fn resolve<'a>(&'a self, o: &'a Object) -> Option<&'a Object> {
        match o {
            Object::Ref(r) => self.objects.get((self.index)(*r)?).map(|o| &**o),
            _ => Some(o),
        }
    }

    /// The objects `o` refers to.
    fn refs(&self, o: &Object, out: &mut Vec<usize>) {
        collect_refs(o, &mut |r| out.extend((self.index)(r)));
    }

    /// The objects `i` refers to, leaving out a page's thumbnail ([`NOT_USED`]) and a bead's thread
    /// and neighbors ([`BEAD_LINKS`]).
    fn links(&self, i: usize, out: &mut Vec<usize>) {
        let skip: &[&[u8]] = if self.pages.contains(&i) { &[NOT_USED] } else { &[] };
        match self.objects.get(i).map(|o| &**o) {
            Some(Object::Dict(d)) => {
                let skip = if self.beads.contains(&i) { &BEAD_LINKS[..] } else { skip };
                d.iter().filter(|(k, _)| !skip.contains(&k.as_slice())).for_each(|(_, v)| self.refs(v, out));
            }
            Some(Object::Stream(s)) => s.dict.iter().filter(|(k, _)| !skip.contains(&k.as_slice())).for_each(|(_, v)| self.refs(v, out)),
            Some(o) => self.refs(o, out),
            None => {}
        }
    }

    /// Whether `v` is an entry's value: present, not null and not a reference to nothing.
    fn present(&self, v: Option<&Object>) -> bool {
        match v {
            None | Some(Object::Null) => false,
            Some(Object::Ref(r)) => (self.index)(*r).is_some(),
            Some(_) => true,
        }
    }

    /// The catalog's page tree.
    fn pages(&self, trailer: &Dict) -> Result<Tree, CosError> {
        let root = trailer.reference(b"Root").and_then(|r| (self.index)(r)).ok_or_else(|| failed("no catalog"))?;
        let catalog = self.dict(root).ok_or_else(|| failed("no catalog"))?;
        let top = catalog.reference(b"Pages").and_then(|r| (self.index)(r)).ok_or_else(|| failed("no pages"))?;
        let mut tree = Tree { root, pages: vec![], nodes: HashSet::new(), inherited: vec![] };
        let mut seen = HashSet::new();
        let mut budget = MAX_PAGE_USES;
        self.page_tree(top, 0, &Dict::new(), &mut tree, &mut seen, &mut budget)?;
        if tree.pages.is_empty() {
            return Err(failed("no pages"));
        }
        Ok(tree)
    }

    /// The pages under page tree node `n`, which inherits `inherited`. Each copy of an inherited
    /// value is counted against `budget`.
    fn page_tree(
        &self,
        n: usize,
        depth: usize,
        inherited: &Dict,
        tree: &mut Tree,
        seen: &mut HashSet<usize>,
        budget: &mut usize,
    ) -> Result<(), CosError> {
        let too_much = || failed("the pages inherit too many objects between them");
        let node = self.dict(n).ok_or_else(|| failed("a page tree entry isn't a dictionary"))?;
        let kids = node.get(b"Kids");
        if let Some(Object::Ref(r)) = kids {
            tree.nodes.extend((self.index)(*r));
        }
        match kids.and_then(|v| self.resolve(v)) {
            None if kids.is_none() && matches!(node.name(b"Type"), None | Some(b"Page")) => {
                if !seen.insert(n) {
                    return Err(failed("a page is listed twice"));
                }
                tree.pages.push(n);
                let mut missing = Dict::new();
                for (key, value) in inherited.iter().filter(|(k, _)| !self.present(node.get(k))) {
                    charge(value, budget).ok_or_else(too_much)?;
                    missing.set(key.clone(), value.clone());
                }
                if !missing.is_empty() {
                    tree.inherited.push((n, missing));
                }
            }
            Some(Object::Array(kids)) if depth < MAX_TREE_DEPTH && tree.nodes.insert(n) => {
                inherited.iter().try_for_each(|(_, v)| charge(v, budget)).ok_or_else(too_much)?;
                let mut passed = inherited.clone();
                for key in INHERITED {
                    if let Some(v) = node.get(key).filter(|v| self.present(Some(v))) {
                        passed.set(key.to_vec(), v.clone());
                    }
                }
                for kid in kids {
                    let Object::Ref(k) = kid else { return Err(failed("a page tree kid isn't a reference")) };
                    let k = (self.index)(*k).ok_or_else(|| failed("a page is missing"))?;
                    self.page_tree(k, depth + 1, &passed, tree, seen, budget)?;
                }
            }
            _ => return Err(failed("bad page tree")),
        }
        Ok(())
    }

    /// The objects reached from `starts` (themselves included), breadth first, not entering those
    /// `stop` names.
    fn reach(&self, starts: &[usize], stop: impl Fn(usize) -> bool) -> Vec<usize> {
        let mut unlimited = usize::MAX;
        self.reach_within(starts, stop, &mut unlimited).unwrap_or_default()
    }

    /// [`Self::reach`], taking one from `budget` for each object listed and for each link scanned
    /// (repeated links and links to stopped objects included). `None` when the budget runs out.
    fn reach_within(&self, starts: &[usize], stop: impl Fn(usize) -> bool, budget: &mut usize) -> Option<Vec<usize>> {
        let mut seen = HashSet::new();
        let mut queue: VecDeque<usize> = starts.iter().copied().filter(|n| *n < self.objects.len() && seen.insert(*n)).collect();
        let mut out = vec![];
        let mut links = vec![];
        while let Some(n) = queue.pop_front() {
            out.push(n);
            links.clear();
            self.links(n, &mut links);
            *budget = budget.checked_sub(1 + links.len())?;
            for &m in &links {
                if !stop(m) && seen.insert(m) {
                    queue.push_back(m);
                }
            }
        }
        Some(out)
    }

    /// The outline hierarchy in display order, the descendants of closed items (negative `/Count`)
    /// after the items shown, then its other dependencies.
    fn outlines(&self, starts: &[usize], stop: impl Fn(usize) -> bool) -> Vec<usize> {
        let mut stack: Vec<usize> = starts.iter().rev().copied().collect();
        let mut closed = vec![];
        // After the items shown, each closed item's subtree in full.
        let mut deferring = true;
        let mut seen = HashSet::new();
        let mut order = vec![];
        loop {
            while let Some(n) = stack.pop() {
                if stop(n) || !seen.insert(n) {
                    continue;
                }
                order.push(n);
                if let Some(d) = self.dict(n) {
                    if let Some(i) = d.reference(b"Next").and_then(|r| (self.index)(r)) {
                        stack.push(i);
                    }
                    if let Some(i) = d.reference(b"First").and_then(|r| (self.index)(r)) {
                        if deferring && d.int(b"Count").is_some_and(|c| c < 0) { closed.push(i) } else { stack.push(i) }
                    }
                }
            }
            if closed.is_empty() {
                break;
            }
            deferring = false;
            stack.extend(closed.drain(..).rev());
        }
        self.reach(&order, stop)
    }

    /// `part` (page `page` first) with its own content streams moved right after it. The count is
    /// absent when any content stream lies outside the part.
    fn contents_first(&self, page: usize, part: Vec<usize>) -> (Vec<usize>, Option<usize>) {
        let mut contents = vec![];
        if let Some(c) = self.dict(page).and_then(|d| d.get(b"Contents")) {
            let direct = match c {
                Object::Ref(r) => (self.index)(*r).and_then(|i| self.objects.get(i)).filter(|o| matches!(***o, Object::Array(_))).map(|o| &**o),
                other => Some(other),
            };
            self.refs(direct.unwrap_or(c), &mut contents);
        }
        let in_part: HashSet<usize> = part.iter().skip(1).copied().collect();
        let mut seen = HashSet::new();
        let streams: Vec<usize> =
            contents.into_iter().filter(|n| matches!(self.objects.get(*n).map(|o| &**o), Some(Object::Stream(_))) && seen.insert(*n)).collect();
        let count = streams.iter().all(|n| in_part.contains(n)).then_some(streams.len());
        let ordered = part
            .first()
            .copied()
            .into_iter()
            .chain(streams.into_iter().filter(|n| in_part.contains(n)))
            .chain(part.into_iter().skip(1).filter(|n| !seen.contains(n)))
            .collect();
        (ordered, count)
    }
}

/// The parts of the file and each object's output number (by index).
fn plan(g: &Graph<'_>, trailer: &Dict, tree: &Tree) -> Result<(Plan, Vec<u32>), CosError> {
    let Tree { root, pages, nodes, .. } = tree;
    let root = *root;
    let catalog = g.dict(root).ok_or_else(|| failed("no catalog"))?;
    if pages.is_empty() {
        return Err(failed("no pages"));
    }
    let page_set: HashSet<usize> = pages.iter().copied().collect();
    // The first page is the one the document opens showing (F.3.7), then the others in page order.
    let opened = open_page(g, catalog, pages);
    let page_order: Vec<usize> =
        pages.get(opened).into_iter().chain(pages.iter().enumerate().filter(|(i, _)| *i != opened).map(|(_, p)| p)).copied().collect();
    let pages = &page_order;
    let Some(&first_page_object) = pages.first() else { return Err(failed("no pages")) };

    // The encryption dictionary and what it refers to: readers need them before anything else.
    let mut encryption = vec![];
    if let Some(encrypt) = trailer.get(b"Encrypt") {
        let mut starts = vec![];
        g.refs(encrypt, &mut starts);
        let mut seen = HashSet::new();
        while let Some(n) = starts.pop() {
            if seen.insert(n) {
                encryption.push(n);
                if let Some(o) = g.objects.get(n) {
                    g.refs(o, &mut starts);
                }
            }
        }
    }
    let encryption_set: HashSet<usize> = encryption.iter().copied().collect();
    let stop = |n: usize| n == root || page_set.contains(&n) || nodes.contains(&n) || encryption_set.contains(&n);

    // The catalog and what opening the document needs.
    let mut starts = vec![];
    for key in OPEN_KEYS {
        if let Some(v) = catalog.get(key) {
            g.refs(v, &mut starts);
        }
    }
    starts.retain(|n| !stop(*n));
    // Indirect catalog values themselves, without following their references (F.3.5).
    let mut tops = vec![];
    for key in [b"AcroForm".as_slice(), b"OCProperties".as_slice(), b"PageMode".as_slice()] {
        if let Some(r) = catalog.reference(key) {
            tops.extend((g.index)(r));
        }
    }
    if let Some(v) = catalog.get(b"Threads") {
        let mut threads = vec![];
        g.refs(v, &mut threads);
        for t in threads {
            tops.push(t);
            if let Some(o @ Object::Array(_)) = g.objects.get(t).map(|o| &**o) {
                g.refs(o, &mut tops);
            }
        }
    }
    let reached = g.reach(&starts, stop);
    let mut open_seen: HashSet<usize> = HashSet::from([root]);
    let mut open = vec![root];
    for n in reached.into_iter().chain(tops.into_iter().filter(|n| !stop(*n))).chain(encryption.iter().copied()) {
        if open_seen.insert(n) {
            open.push(n);
        }
    }
    let mut taken: HashSet<usize> = open.iter().copied().collect();
    // What each page uses (pages don't enter other pages).
    let mut budget = MAX_PAGE_USES;
    let mut uses: Vec<Vec<usize>> = Vec::with_capacity(pages.len());
    for &p in pages {
        let used = g.reach_within(&[p], |n| n != p && stop(n), &mut budget).ok_or_else(|| failed("the pages use too many objects between them"))?;
        uses.push(used);
    }
    let first_page: Vec<usize> = uses.first().map_or(&[][..], Vec::as_slice).iter().copied().filter(|n| !taken.contains(n)).collect();
    if first_page.first() != Some(&first_page_object) {
        return Err(failed("a page object is used by something else"));
    }
    let (mut first_page, first_contents) = g.contents_first(first_page_object, first_page);
    taken.extend(&first_page);
    // The outline hierarchy: at the end of the first page's part when the document opens showing
    // it (F.3.7), else first among the rest; together either way, for its hint table.
    let mut outline_starts = vec![];
    if let Some(v) = catalog.get(b"Outlines") {
        g.refs(v, &mut outline_starts);
    }
    outline_starts.retain(|n| !stop(*n));
    let outlines_first = catalog.get(b"PageMode").and_then(|v| g.resolve(v)).and_then(Object::as_name) == Some(b"UseOutlines");
    let mut outlines = vec![];
    if outlines_first {
        outlines = g.outlines(&outline_starts, stop).into_iter().filter(|n| !taken.contains(n)).collect();
        taken.extend(&outlines);
        first_page.extend(&outlines);
    }
    let rest = uses.get(1..).unwrap_or_default();
    let mut users: HashMap<usize, usize> = HashMap::new();
    for n in rest.iter().flatten().filter(|n| !taken.contains(n)) {
        *users.entry(*n).or_default() += 1;
    }
    let own: Vec<Vec<usize>> = rest.iter().map(|u| u.iter().copied().filter(|n| users.get(n) == Some(&1)).collect()).collect();
    if own.iter().zip(pages.iter().skip(1)).any(|(p, page)| p.first() != Some(page)) {
        return Err(failed("a page object is used by something else"));
    }
    let mut contents = vec![first_contents];
    let own: Vec<Vec<usize>> = own
        .into_iter()
        .zip(pages.iter().skip(1))
        .map(|(part, &page)| {
            let (part, count) = g.contents_first(page, part);
            contents.push(count);
            part
        })
        .collect();
    let mut shared = vec![];
    let mut shared_seen = HashSet::new();
    for &n in rest.iter().flatten() {
        if users.get(&n).is_some_and(|c| *c > 1) && shared_seen.insert(n) {
            shared.push(n);
        }
    }
    taken.extend(own.iter().flatten().chain(&shared));
    if !outlines_first {
        outlines = g.outlines(&outline_starts, stop).into_iter().filter(|n| !taken.contains(n)).collect();
        taken.extend(&outlines);
    }
    // The thumbnails in page order, each with what it uses that nothing before it does (F.3.10),
    // then the rest. Their walks count against the pages' budget.
    let mut thumbnails = vec![];
    for &p in &tree.pages {
        if let Some(t) = g.dict(p).and_then(|d| d.reference(NOT_USED)).and_then(|r| (g.index)(r)).filter(|t| !stop(*t) && !taken.contains(t)) {
            let used = g
                .reach_within(&[t], |n| stop(n) || taken.contains(&n), &mut budget)
                .ok_or_else(|| failed("the pages and their thumbnails use too many objects between them"))?;
            for n in used {
                if !stop(n) && taken.insert(n) {
                    thumbnails.push(n);
                }
            }
        }
    }
    let other: Vec<usize> = if outlines_first { vec![] } else { outlines.clone() }
        .into_iter()
        .chain(thumbnails)
        .chain((0..g.objects.len()).filter(|n| !taken.contains(n)))
        .collect();

    // Their shared object hint table entries: the first page's objects, then the shared ones.
    let entry: HashMap<usize, u32> = first_page.iter().chain(&shared).enumerate().map(|(i, n)| (*n, i as u32)).collect();
    let shared_ids: Vec<Vec<u32>> =
        rest.iter().map(|u| u.iter().filter(|n| users.get(n) != Some(&1)).filter_map(|n| entry.get(n).copied()).collect()).collect();

    // Numbers: the second part from 1, then the first part, the hint stream last (F.3.6).
    let mut numbers = Numbers { next: 1, of: vec![0; g.objects.len()] };
    let pages_new: Vec<Vec<u32>> = own.iter().map(|p| numbers.assign(p)).collect::<Result<_, _>>()?;
    let shared_new = numbers.assign(&shared)?;
    let other_new = numbers.assign(&other)?;
    let first = numbers.fresh()?;
    let open_new = numbers.assign(&open)?;
    let first_page_new = numbers.assign(&first_page)?;
    let hint = numbers.fresh()?;
    if numbers.of.contains(&0) {
        return Err(failed("objects were left out"));
    }
    let outlines = outlines.iter().filter_map(|n| numbers.of.get(*n).copied()).collect();
    let plan = Plan {
        outlines,
        opened,
        first,
        hint,
        size: numbers.next,
        open: open_new,
        first_page: first_page_new,
        pages: pages_new,
        contents,
        shared: shared_new,
        other: other_new,
        shared_ids,
    };
    Ok((plan, numbers.of))
}

/// The position in `pages` of the page the catalog's `/OpenAction` opens: an explicit destination,
/// or a `/GoTo` action with one, whose page is a page of the tree. 0 otherwise (named destinations
/// included).
fn open_page(g: &Graph<'_>, catalog: &Dict, pages: &[usize]) -> usize {
    let destination = |o: &Object| -> Option<usize> {
        let Some(Object::Array(d)) = g.resolve(o) else { return None };
        let Some(Object::Ref(r)) = d.first() else { return None };
        let page = (g.index)(*r)?;
        pages.iter().position(|p| *p == page)
    };
    let Some(action) = catalog.get(b"OpenAction").and_then(|v| g.resolve(v)) else { return 0 };
    match action {
        Object::Array(_) => destination(action),
        Object::Dict(d) if d.name(b"S") == Some(b"GoTo") => d.get(b"D").and_then(destination),
        _ => None,
    }
    .unwrap_or(0)
}

/// Take one from `budget` for `o` and for each object within it; `None` when the budget runs out.
fn charge(o: &Object, budget: &mut usize) -> Option<()> {
    *budget = budget.checked_sub(1)?;
    match o {
        Object::Array(a) => a.iter().try_for_each(|v| charge(v, budget)),
        Object::Dict(d) => d.iter().try_for_each(|(_, v)| charge(v, budget)),
        _ => Some(()),
    }
}

/// Give each bead of the catalog's threads a `/T` entry naming its thread, which outside a
/// linearized file only a thread's first bead needs (ISO 32000-1 F.3.7), and return the beads. A
/// bead is walked once: one reached again, from another thread too, ends that thread's walk.
fn fill_bead_threads(objects: &mut [Arc<Object>], index: &dyn Fn(ObjRef) -> Option<usize>, root: usize) -> HashSet<usize> {
    let mut beads = HashSet::new();
    let dict_at = |objects: &[Arc<Object>], i: usize| {
        objects.get(i).and_then(|o| match &**o {
            Object::Dict(d) => Some(d.clone()),
            _ => None,
        })
    };
    let Some(catalog) = dict_at(objects, root) else { return beads };
    let list = match catalog.get(b"Threads") {
        Some(Object::Ref(r)) => index(*r).and_then(|i| objects.get(i)).map(|o| (**o).clone()),
        other => other.cloned(),
    };
    let Some(Object::Array(list)) = list else { return beads };
    for thread in list.iter().filter_map(|t| if let Object::Ref(r) = t { Some(*r) } else { None }) {
        let first = index(thread).and_then(|t| match objects.get(t).map(|o| &**o) {
            Some(Object::Dict(d)) => d.reference(b"F"),
            _ => None,
        });
        let Some(mut bead) = first.and_then(index) else { continue };
        while beads.insert(bead) {
            let (next, has_thread) = match objects.get(bead).map(|o| &**o) {
                Some(Object::Dict(d)) => (d.reference(b"N").and_then(index), d.reference(b"T").and_then(index).is_some()),
                _ => break,
            };
            if !has_thread && let Some(mut d) = dict_at(objects, bead) {
                d.set(b"T".to_vec(), Object::Ref(thread));
                objects[bead] = Arc::new(Object::Dict(d));
            }
            match next {
                Some(n) => bead = n,
                None => break,
            }
        }
    }
    beads
}

/// New object numbers, given in turn.
struct Numbers {
    next: u32,
    /// Index → new number (0 until assigned).
    of: Vec<u32>,
}

impl Numbers {
    /// A number for a new object.
    fn fresh(&mut self) -> Result<u32, CosError> {
        let n = self.next;
        self.next = n.checked_add(1).ok_or_else(|| failed("too many objects"))?;
        Ok(n)
    }

    /// Numbers for the objects `list` names, in its order.
    fn assign(&mut self, list: &[usize]) -> Result<Vec<u32>, CosError> {
        list.iter()
            .map(|n| {
                let new = self.fresh()?;
                if let Some(slot) = self.of.get_mut(*n) {
                    *slot = new;
                }
                Ok(new)
            })
            .collect()
    }
}

/// Bits written most significant first; [`Self::align`] pads to a byte.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    byte: u8,
    used: u32,
}

impl Bits {
    fn put(&mut self, value: u64, bits: u32) {
        for i in (0..bits).rev() {
            self.byte = self.byte << 1 | u8::from(value >> i & 1 == 1);
            self.used += 1;
            if self.used == 8 {
                self.out.push(self.byte);
                (self.byte, self.used) = (0, 0);
            }
        }
    }

    fn align(&mut self) {
        if self.used > 0 {
            self.put(0, 8 - self.used);
        }
    }

    /// One item of every entry, then the padding to a byte (each item of a hint table starts on
    /// one).
    fn column(&mut self, values: impl IntoIterator<Item = u64>, bits: u32) {
        for v in values {
            self.put(v, bits);
        }
        self.align();
    }
}

/// Bits needed to write `v`.
fn bits(v: u64) -> u32 {
    64 - v.leading_zeros()
}

/// A 32-bit hint table value.
fn u32_of(v: usize) -> Result<u64, CosError> {
    u32::try_from(v).map(u64::from).map_err(|_| failed("the file is too large"))
}

/// The least of `v` and the bits the differences from it need.
fn span(v: &[u64]) -> (u64, u32) {
    let (min, max) = (v.iter().copied().min().unwrap_or(0), v.iter().copied().max().unwrap_or(0));
    (min, bits(max - min))
}

/// The page offset, shared object and outline hint tables (ISO 32000-1 F.4), from where each object
/// starts and how long it is, the hint stream left out.
fn hint_tables(plan: &Plan, at: &HashMap<u32, (usize, usize)>) -> Result<HintTables, CosError> {
    let len = |n: &u32| at.get(n).map_or(0, |a| a.1);
    // The entries are in page order (the first page's at `opened`), not in the order the pages are
    // written: written index for each page number.
    let written: Vec<usize> = (0..=plan.pages.len())
        .map(|i| match i.cmp(&plan.opened) {
            std::cmp::Ordering::Less => i + 1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => i,
        })
        .collect();
    let in_file: Vec<&[u32]> = std::iter::once(plan.first_page.as_slice()).chain(plan.pages.iter().map(Vec::as_slice)).collect();
    let ids_in_file: Vec<&[u32]> = std::iter::once(&[][..]).chain(plan.shared_ids.iter().map(Vec::as_slice)).collect();
    let pages: Vec<&[u32]> = written.iter().map(|w| in_file[*w]).collect();
    let contents: Vec<Option<usize>> = written.iter().map(|w| plan.contents.get(*w).copied().flatten()).collect();
    let shared_ids: Vec<&[u32]> = written.iter().map(|w| ids_in_file[*w]).collect();
    let counts: Vec<u64> = pages.iter().map(|p| p.len() as u64).collect();
    let lengths = pages.iter().map(|p| u32_of(p.iter().map(len).sum())).collect::<Result<Vec<u64>, _>>()?;
    // Content outside the page's section uses the whole section and the shared object hints.
    let content_at = pages
        .iter()
        .zip(&contents)
        .map(|(p, c)| u32_of(if c.is_some_and(|c| c > 0) { p.first().map_or(0, len) } else { 0 }))
        .collect::<Result<Vec<u64>, _>>()?;
    let content_len = pages
        .iter()
        .zip(&contents)
        .map(|(p, c)| u32_of(c.map_or_else(|| p.iter().map(len).sum(), |c| p.iter().skip(1).take(c).map(len).sum())))
        .collect::<Result<Vec<u64>, _>>()?;
    let nshared: Vec<u64> = shared_ids.iter().map(|s| s.len() as u64).collect();
    let ((min_count, count_bits), (min_len, len_bits)) = (span(&counts), span(&lengths));
    let ((min_content_at, content_at_bits), (min_content_len, content_len_bits)) = (span(&content_at), span(&content_len));
    let entries = plan.first_page.len() + plan.shared.len();
    let id_bits = bits(entries.saturating_sub(1) as u64);
    let nshared_bits = bits(nshared.iter().copied().max().unwrap_or(0));
    let first_at = plan.first_page.first().and_then(|n| at.get(n)).map_or(0, |a| a.0);
    let mut b = Bits::default();
    // The page offset hint table: its header, then each item for every page.
    b.put(min_count, 32);
    b.put(u32_of(first_at)?, 32);
    b.put(u64::from(count_bits), 16);
    b.put(min_len, 32);
    b.put(u64::from(len_bits), 16);
    b.put(min_content_at, 32);
    b.put(u64::from(content_at_bits), 16);
    b.put(min_content_len, 32);
    b.put(u64::from(content_len_bits), 16);
    b.put(u64::from(nshared_bits), 16);
    b.put(u64::from(id_bits), 16);
    // No fractional positions of shared objects.
    b.put(0, 16);
    b.put(1, 16);
    b.column(counts.iter().map(|c| c - min_count), count_bits);
    b.column(lengths.iter().map(|l| l - min_len), len_bits);
    b.column(nshared.iter().copied(), nshared_bits);
    b.column(shared_ids.iter().copied().flatten().map(|i| u64::from(*i)), id_bits);
    b.column(content_at.iter().map(|c| c - min_content_at), content_at_bits);
    b.column(content_len.iter().map(|l| l - min_content_len), content_len_bits);
    // The shared object hint table: one object a group, the first page's objects first.
    let shared_at = b.out.len();
    let groups = plan.first_page.iter().chain(&plan.shared).map(|n| u32_of(len(n))).collect::<Result<Vec<u64>, _>>()?;
    let (min_group, group_bits) = span(&groups);
    let first_shared = plan.shared.first().and_then(|n| Some((*n, at.get(n)?.0))).unwrap_or((0, 0));
    b.put(u64::from(first_shared.0), 32);
    b.put(u32_of(first_shared.1)?, 32);
    b.put(plan.first_page.len() as u64, 32);
    b.put(entries as u64, 32);
    b.put(0, 16);
    b.put(min_group, 32);
    b.put(u64::from(group_bits), 16);
    b.column(groups.iter().map(|g| g - min_group), group_bits);
    // No MD5 signatures.
    b.column(groups.iter().map(|_| 0), 1);
    // The outline hint table, a generic hint table (F.4.3): the group's first object, where it
    // starts, how many objects it has and how long it is.
    let outline_at = match plan.outlines.first() {
        Some(o) => {
            let start = b.out.len();
            b.put(u64::from(*o), 32);
            b.put(u32_of(at.get(o).map_or(0, |a| a.0))?, 32);
            b.put(plan.outlines.len() as u64, 32);
            b.put(u32_of(plan.outlines.iter().map(len).sum())?, 32);
            Some(start)
        }
        None => None,
    };
    Ok(HintTables { data: b.out, shared_at, outline_at })
}

/// The hint stream's data and where its tables start in it.
struct HintTables {
    data: Vec<u8>,
    /// The shared object hint table (`/S`).
    shared_at: usize,
    /// The outline hint table (`/O`), when the document has outlines.
    outline_at: Option<usize>,
}

/// A number padded with spaces to [`WIDTH`].
fn padded(v: usize) -> String {
    format!("{v:<WIDTH$}")
}

/// The linearization dictionary object, its numbers ([file length, hint stream offset and length,
/// end of the first page, offset of the white space before the main table's first entry]) padded
/// to a fixed width.
fn linearization(plan: &Plan, [l, h, h_len, e, t]: [usize; 5]) -> Vec<u8> {
    let o = plan.first_page.first().copied().unwrap_or_default();
    let n = 1 + plan.pages.len();
    let p = if plan.opened == 0 { String::new() } else { format!("/P {}", plan.opened) };
    format!(
        "{} 0 obj\n<</Linearized 1/L {}/H[{} {}]/O {o}/E {}/N {n}/T {}{p}>>\nendobj\n",
        plan.first,
        padded(l),
        padded(h),
        padded(h_len),
        padded(e),
        padded(t)
    )
    .into_bytes()
}

/// The file: `head`, the linearization dictionary, the first page's table and `trailer`, the
/// catalog part, the hint stream, the first page, the rest and the main table.
fn lay_out(doc: &Document, plan: &Plan, bytes: &HashMap<u32, Vec<u8>>, head: &[u8], trailer: &Dict) -> Result<Vec<u8>, CosError> {
    let rest: Vec<u32> = plan.pages.iter().flatten().chain(&plan.shared).chain(&plan.other).copied().collect();
    let len = |n: &u32| bytes.get(n).map_or(0, Vec::len);

    // The layout without the hint stream (where its tables place the objects).
    let lin_len = linearization(plan, [0; 5]).len();
    let mut dict = Vec::new();
    write_dict(trailer, &mut dict);
    dict.truncate(dict.len().saturating_sub(2));
    let first_table = |prev: usize, at: &dyn Fn(u32) -> usize| {
        let mut t = format!("xref\n{} {}\n", plan.first, plan.size - plan.first).into_bytes();
        for n in plan.first..plan.size {
            t.extend_from_slice(format!("{:010} 00000 n\r\n", at(n)).as_bytes());
        }
        t.extend_from_slice(b"trailer\n");
        t.extend_from_slice(&dict);
        t.extend_from_slice(format!("/Prev {}>>\nstartxref\n0\n%%EOF\n", padded(prev)).as_bytes());
        t
    };
    let table_len = first_table(0, &|_| 0).len();
    let mut at: HashMap<u32, (usize, usize)> = HashMap::with_capacity(bytes.len() + 2);
    let mut pos = head.len() + lin_len + table_len;
    let mut place = |list: &mut dyn Iterator<Item = &u32>, pos: &mut usize| {
        for n in list {
            at.insert(*n, (*pos, len(n)));
            *pos += len(n);
        }
    };
    place(&mut plan.open.iter(), &mut pos);
    let hint_at = pos;
    place(&mut plan.first_page.iter(), &mut pos);
    let first_end = pos;
    place(&mut rest.iter(), &mut pos);
    let main_at = pos;

    // The hint stream, and every offset after it moved by its length.
    let tables = hint_tables(plan, &at)?;
    let mut d = Dict::new();
    d.set(b"S".to_vec(), Object::Int(tables.shared_at as i64));
    if let Some(o) = tables.outline_at {
        d.set(b"O".to_vec(), Object::Int(o as i64));
    }
    let stream = Object::Stream(Stream::from_raw(d, tables.data));
    let mut hint = Vec::new();
    write_indirect(plan.hint, 0, &prepared(doc, u32::MAX, plan.hint, 0, &stream), &mut hint);
    let shift = |off: usize| if off >= hint_at { off + hint.len() } else { off };
    let offset = |n: u32| match n {
        n if n == plan.first => head.len(),
        n if n == plan.hint => hint_at,
        n => at.get(&n).map_or(0, |a| shift(a.0)),
    };
    let main = {
        let mut t = format!("xref\n0 {}\n0000000000 65535 f\r\n", plan.first).into_bytes();
        for n in 1..plan.first {
            t.extend_from_slice(format!("{:010} 00000 n\r\n", offset(n)).as_bytes());
        }
        t
    };
    let main_at = shift(main_at);
    let entries_at = main_at + format!("xref\n0 {}\n", plan.first).len();
    let tail = format!("trailer\n<</Size {}>>\nstartxref\n{}\n%%EOF\n", plan.first, head.len() + lin_len);
    let total = main_at + main.len() + tail.len();
    if total as u64 >= MAX_FILE {
        return Err(failed("the file is too large"));
    }
    let lin = linearization(plan, [total, hint_at, hint.len(), shift(first_end), entries_at - 1]);
    let table = first_table(main_at, &offset);
    if lin.len() != lin_len || table.len() != table_len {
        return Err(failed("the layout moved"));
    }

    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(head);
    out.extend_from_slice(&lin);
    out.extend_from_slice(&table);
    let copy = |list: &mut dyn Iterator<Item = &u32>, out: &mut Vec<u8>| {
        for n in list {
            out.extend_from_slice(bytes.get(n).map_or(&[][..], Vec::as_slice));
        }
    };
    copy(&mut plan.open.iter(), &mut out);
    out.extend_from_slice(&hint);
    copy(&mut plan.first_page.iter(), &mut out);
    copy(&mut rest.iter(), &mut out);
    out.extend_from_slice(&main);
    out.extend_from_slice(tail.as_bytes());
    if out.len() != total {
        return Err(failed("the layout moved"));
    }
    Ok(out)
}
