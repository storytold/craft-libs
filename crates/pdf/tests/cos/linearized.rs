//! Linearized full saves (fast web view): the linearization dictionary, both cross-reference tables
//! and the hint tables checked against where each page's objects are and what each page uses (as a
//! linearization checker does), also when the document is encrypted, and qpdf's own check.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::sync::Arc;

use super::testkit::Pdf;
use craft_pdf::cos::{Algorithm, CosError, Document, NewEncryption, ObjRef, Object, SaveOptions, parse_indirect, write_linearized};

/// `n` pages sharing a font, each with its own content stream and thumbnail. `image` puts one image
/// on every page but the first (an object several pages share), and on the first too when
/// `on_first`. `layers` adds two optional content groups used through the pages' properties.
fn fixture(n: usize, image: bool, on_first: bool, layers: bool) -> Vec<u8> {
    // 1 catalog, 2 page tree, 3 font, 4 image, 5 and 6 layers, then per page: page, content, thumb.
    let page = |i: usize| 7 + 3 * i;
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", page(i))).collect();
    let open = if layers { " /OCProperties << /OCGs [5 0 R 6 0 R] /D << /Order [5 0 R 6 0 R] >> >>" } else { "" };
    let mut pdf = Pdf::new()
        .version("1.4")
        .obj(format!("<< /Type /Catalog /Pages 2 0 R{open} >>"))
        .obj(format!("<< /Type /Pages /Kids [{}] /Count {n} /MediaBox [0 0 200 300] >>", kids.join(" ")))
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
        .stream("/Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8", [0u8, 80, 160, 240])
        .obj("<< /Type /OCG /Name (Art) >>")
        .obj("<< /Type /OCG /Name (Notes) >>");
    for i in 0..n {
        let with_image = image && (i > 0 || on_first);
        let xobject = if with_image { " /XObject << /Im 4 0 R >>" } else { "" };
        let draw = if with_image { " q 40 0 0 40 100 100 cm /Im Do Q" } else { "" };
        let properties = if !layers {
            ""
        } else if i == 0 {
            " /Properties << /Art 5 0 R >>"
        } else {
            " /Properties << /Notes 6 0 R >>"
        };
        pdf = pdf
            .obj(format!(
                "<< /Type /Page /Parent 2 0 R /Contents {} 0 R /Thumb {} 0 R /Resources << /Font << /F1 3 0 R >>{xobject}{properties} >> >>",
                page(i) + 1,
                page(i) + 2
            ))
            .stream("", format!("BT /F1 24 Tf 20 150 Td (Page {}) Tj ET{draw}", i + 1))
            .stream("/Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8", [i as u8, 0, 0]);
    }
    let info = pdf.next_obj();
    pdf.obj("<< /Title (Linearized) >>").trailer_entry(&format!("/Info {info} 0 R")).build()
}

fn open(bytes: Vec<u8>) -> Document {
    Document::open(Arc::new(bytes)).unwrap()
}

/// The digits after `key` in `text` from `from` on.
fn int_after(text: &[u8], key: &str, from: usize) -> usize {
    let at = find(text, key.as_bytes(), from).unwrap_or_else(|| panic!("no {key}")) + key.len();
    let digits: String = text[at..].iter().skip_while(|b| b.is_ascii_whitespace()).take_while(|b| b.is_ascii_digit()).map(|b| *b as char).collect();
    digits.parse().unwrap_or_else(|_| panic!("{key} has no number"))
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

/// The objects of the cross-reference tables at `tables`: number → offset.
fn offsets(pdf: &[u8], tables: &[usize]) -> HashMap<u32, usize> {
    let mut out = HashMap::new();
    for &at in tables {
        assert!(pdf[at..].starts_with(b"xref\n"), "a table at {at}");
        let end = find(pdf, b"trailer", at).unwrap();
        let text = std::str::from_utf8(&pdf[at + 5..end]).unwrap();
        let mut words = text.split_ascii_whitespace();
        let mut word = || words.next().unwrap().to_string();
        let (first, count): (u32, u32) = (word().parse().unwrap(), word().parse().unwrap());
        for n in first..first + count {
            let (off, _, kind) = (word(), word(), word());
            if kind == "n" {
                out.insert(n, off.parse().unwrap());
            }
        }
    }
    out
}

fn object_at(pdf: &[u8], at: usize) -> (ObjRef, Object) {
    parse_indirect(pdf, at, &|_| None).unwrap()
}

fn dict(o: &Object) -> &craft_pdf::cos::Dict {
    match o {
        Object::Dict(d) => d,
        Object::Stream(s) => &s.dict,
        _ => panic!("not a dictionary: {o:?}"),
    }
}

fn int(o: &Object, key: &[u8]) -> usize {
    usize::try_from(dict(o).int(key).unwrap_or_else(|| panic!("no {}", String::from_utf8_lossy(key)))).unwrap()
}

/// The numbers `o` refers to.
fn refs(o: &Object) -> Vec<u32> {
    refs_skipping(o, &[])
}

/// The numbers `o` refers to, leaving out its own entries named in `skip`.
fn refs_skipping(o: &Object, skip: &[&[u8]]) -> Vec<u32> {
    fn walk(o: &Object, out: &mut Vec<u32>) {
        match o {
            Object::Ref(r) => out.push(r.num),
            Object::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Object::Dict(d) => d.iter().for_each(|(_, v)| walk(v, out)),
            _ => {}
        }
    }
    let mut out = vec![];
    match o {
        Object::Dict(_) | Object::Stream(_) => dict(o).iter().filter(|(k, _)| !skip.contains(&k.as_slice())).for_each(|(_, v)| walk(v, &mut out)),
        _ => walk(o, &mut out),
    }
    out
}

/// What object `o` of a page's walk leads to: a page's thumbnail and a bead's thread and
/// neighboring beads are not part of what the page uses.
fn uses(o: u32, page: u32, object: &Object) -> Vec<u32> {
    if o == page {
        refs_skipping(object, &[b"Thumb"])
    } else if object.as_dict().is_some_and(|d| d.name(b"Type") == Some(b"Bead")) {
        refs_skipping(object, &[b"T", b"N", b"V"])
    } else {
        refs(object)
    }
}

fn page_tree(objects: &HashMap<u32, Object>, n: u32, pages: &mut Vec<u32>, nodes: &mut HashSet<u32>) {
    let node = dict(&objects[&n]);
    match node.name(b"Type") {
        Some(b"Page") => pages.push(n),
        Some(b"Pages") if nodes.insert(n) => {
            let kids = node.get(b"Kids").unwrap();
            let kids = if let Object::Ref(r) = kids {
                nodes.insert(r.num);
                &objects[&r.num]
            } else {
                kids
            };
            for kid in kids.as_array().unwrap() {
                page_tree(objects, kid.as_ref().unwrap().num, pages, nodes);
            }
        }
        _ => panic!("bad page tree"),
    }
}

/// Bits read most significant first.
struct BitReader<'a> {
    data: &'a [u8],
    at: usize,
}

impl BitReader<'_> {
    fn get(&mut self, bits: u64) -> u64 {
        (0..bits).fold(0, |v, _| {
            let bit = self.data[self.at / 8] >> (7 - self.at % 8) & 1;
            self.at += 1;
            v << 1 | u64::from(bit)
        })
    }

    fn align(&mut self) {
        self.at = self.at.div_ceil(8) * 8;
    }

    /// One item for each of `n` entries, then the padding.
    fn column(&mut self, n: usize, bits: u64) -> Vec<u64> {
        let v = (0..n).map(|_| self.get(bits)).collect();
        self.align();
        v
    }
}

/// What a linearization check finds.
struct Linearized {
    pages: Vec<u32>,
    /// The objects of the first page's cross-reference table.
    first_part: HashSet<u32>,
    encrypt: Option<u32>,
    hint: u32,
}

/// Check `pdf` is linearized as ISO 32000-1 Annex F says: the linearization dictionary, both
/// cross-reference tables and their trailers, and the hint tables against where every page's
/// objects are and what each page uses. `hint_data` is the hint stream's decrypted data for an
/// encrypted file; without it, an encrypted file's hint tables are not read.
fn check_linearized(pdf: &[u8], hint_data: Option<&[u8]>) -> Linearized {
    // The linearization dictionary is the first object.
    let first_obj = find(pdf, b" 0 obj", 0).unwrap();
    let lin_at = pdf[..first_obj].iter().rposition(|b| *b == b'\n').unwrap() + 1;
    let (lin_ref, lin) = object_at(pdf, lin_at);
    assert_eq!(dict(&lin).int(b"Linearized"), Some(1));
    assert_eq!(int(&lin, b"L"), pdf.len(), "/L is the file's length");
    // The first page's table follows it, its trailer points at the main table (/Prev), and the
    // file's last startxref at it.
    let first_table = find(pdf, b"endobj\n", lin_at).unwrap() + 7;
    assert!(pdf[first_table..].starts_with(b"xref"));
    assert_eq!(int_after(pdf, "startxref", rfind(pdf, b"startxref").unwrap()), first_table);
    let trailer_at = find(pdf, b"trailer", first_table).unwrap();
    let main = int_after(pdf, "/Prev", trailer_at);
    let size = int_after(pdf, "/Size", trailer_at) as u32;
    let root = int_after(pdf, "/Root", trailer_at) as u32;
    let trailer_end = find(pdf, b"startxref", trailer_at).unwrap();
    let encrypt = find(&pdf[..trailer_end], b"/Encrypt", trailer_at).map(|_| int_after(pdf, "/Encrypt", trailer_at) as u32);
    let first_part: HashSet<u32> = offsets(pdf, &[first_table]).into_keys().collect();
    let all = offsets(pdf, &[first_table, main]);
    assert_eq!(all.len() as u32, size - 1, "the tables cover every object");
    let first = lin_ref.num;
    assert!(first_part.iter().all(|n| (first..size).contains(n)) && first_part.len() as u32 == size - first);
    // The main table covers 0..first; /T is the white space before its first entry.
    assert!(pdf[main..].starts_with(format!("xref\n0 {first}\n").as_bytes()), "the main table covers 0..{first}");
    assert_eq!(int(&lin, b"T"), main + format!("xref\n0 {first}\n").len() - 1);
    assert_eq!(int_after(pdf, "/Size", find(pdf, b"trailer", main).unwrap()) as u32, first);

    // Every object where its table says.
    let objects: HashMap<u32, Object> = all
        .iter()
        .map(|(n, off)| {
            let (r, o) = object_at(pdf, *off);
            assert_eq!(r.num, *n);
            (*n, o)
        })
        .collect();
    // Each object's span: to the next object, or to the table after it.
    let mut starts: Vec<usize> = all.values().copied().chain([first_table, main]).collect();
    starts.sort_unstable();
    let span = |n: u32| {
        let at = all[&n];
        starts[starts.partition_point(|s| *s <= at)] - at
    };
    let catalog = dict(&objects[&root]);
    let (mut pages, mut nodes) = (vec![], HashSet::new());
    page_tree(&objects, catalog.reference(b"Pages").unwrap().num, &mut pages, &mut nodes);
    assert_eq!(int(&lin, b"N"), pages.len());
    check_inheritance(&objects, &pages, &nodes);
    let tree_pages = pages.clone();
    // The pages in the order they are written: the one /P names (0 when absent) first.
    let p = dict(&lin).int(b"P").map_or(0, |p| p as usize);
    let pages: Vec<u32> = pages.get(p).into_iter().chain(pages.iter().enumerate().filter(|(i, _)| *i != p).map(|(_, n)| n)).copied().collect();
    assert_eq!(int(&lin, b"O") as u32, pages[0], "/O is the first page");
    assert!(first_part.contains(&root), "the catalog is in the first part");
    if let Some(e) = encrypt {
        assert!(first_part.contains(&e), "the encryption dictionary is in the first part");
    }

    // The hint stream: /H gives where it is and how long.
    let h = dict(&lin).get(b"H").and_then(Object::as_array).unwrap();
    let (h_at, h_len) = (h[0].as_int().unwrap() as usize, h[1].as_int().unwrap() as usize);
    let (hint_ref, hint) = object_at(pdf, h_at);
    assert_eq!(h_len, span(hint_ref.num));
    assert_eq!(hint_ref.num, size - 1, "the hint stream has the last number");
    // Offsets in the hint tables leave the hint stream out.
    let adjusted = |n: u32| if all[&n] > h_at { all[&n] - h_len } else { all[&n] };
    // /E: the end of the first page, whose objects are numbered on from its page object.
    let first_page_objects = (pages[0]..).take_while(|n| first_part.contains(n) && *n != hint_ref.num).count() as u32;
    let last = pages[0] + first_page_objects - 1;
    assert_eq!(int(&lin, b"E"), all[&last] + span(last), "/E ends the first page");
    let result = Linearized { pages: tree_pages, first_part: first_part.clone(), encrypt, hint: hint_ref.num };
    let data = match (hint_data, &hint) {
        (Some(d), _) => d,
        (None, _) if encrypt.is_some() => return result,
        (None, Object::Stream(s)) => &s.raw[..],
        _ => panic!("the hint stream isn't a stream"),
    };

    let mut r = BitReader { data, at: 0 };
    // The page offset hints list the pages in page order, the first page at /P.
    let (counts, ids) = check_page_hints(&mut r, &result.pages, p, &objects, &adjusted, &span, first_page_objects);
    let shared = check_shared_hints(data, &hint, pages[0], first_page_objects, &adjusted, &span);
    check_outline_hints(data, &hint, catalog, &adjusted, &span);
    let listed: Vec<HashSet<u32>> = ids.iter().map(|page| page.iter().map(|id| shared[*id as usize]).collect()).collect();
    check_page_references(&result.pages, pages[0], &nodes, &objects, &first_part, &counts, &listed);
    result
}

fn check_inheritance(objects: &HashMap<u32, Object>, pages: &[u32], nodes: &HashSet<u32>) {
    for page in pages {
        let d = dict(&objects[page]);
        assert!(d.contains(b"MediaBox") && d.contains(b"Resources"), "page {page} has what it inherits as its own entries");
    }
    for node in nodes {
        if let Object::Dict(d) = &objects[node] {
            assert!(!d.contains(b"MediaBox") && !d.contains(b"Resources"), "page tree node {node} passes nothing down");
        }
    }
}

fn check_shared_hints(
    data: &[u8],
    hint: &Object,
    first_page: u32,
    first_page_objects: u32,
    adjusted: &impl Fn(u32) -> usize,
    span: &impl Fn(u32) -> usize,
) -> Vec<u32> {
    let mut r = BitReader { data, at: 8 * int(hint, b"S") };
    let (first_shared, first_shared_at, nfirst, ntotal) = (r.get(32) as u32, r.get(32) as usize, r.get(32), r.get(32));
    assert_eq!(r.get(16), 0, "one object a group");
    assert_eq!(nfirst as u32, first_page_objects);
    let shared_object = |id: u64| if id < nfirst { first_page + id as u32 } else { first_shared + (id - nfirst) as u32 };
    if ntotal > nfirst {
        assert_eq!(first_shared_at, adjusted(first_shared), "the shared objects' location");
    }
    let (min_group, group_bits) = (r.get(32), r.get(16));
    for (id, g) in r.column(ntotal as usize, group_bits).iter().enumerate() {
        assert_eq!((g + min_group) as usize, span(shared_object(id as u64)), "shared object {id}'s length");
    }
    assert!(r.column(ntotal as usize, 1).iter().all(|s| *s == 0), "no signatures");
    (0..ntotal).map(shared_object).collect()
}

fn check_outline_hints(data: &[u8], hint: &Object, catalog: &craft_pdf::cos::Dict, adjusted: &impl Fn(u32) -> usize, span: &impl Fn(u32) -> usize) {
    if let Some(o) = dict(hint).int(b"O") {
        let mut r = BitReader { data, at: 8 * o as usize };
        let (first, first_at, count, length) = (r.get(32) as u32, r.get(32) as usize, r.get(32) as u32, r.get(32) as usize);
        assert_eq!(first, catalog.reference(b"Outlines").unwrap().num, "the outlines' first object");
        assert_eq!(first_at, adjusted(first), "the outlines' location");
        assert_eq!((first..first + count).map(span).sum::<usize>(), length, "the outlines' length");
    }
}

/// What each page uses lies in its own objects, the first part or the shared objects it lists.
fn check_page_references(
    pages: &[u32],
    first: u32,
    nodes: &HashSet<u32>,
    objects: &HashMap<u32, Object>,
    first_part: &HashSet<u32>,
    counts: &[u64],
    listed: &[HashSet<u32>],
) {
    let page_set: HashSet<u32> = pages.iter().copied().collect();
    for (i, &page) in pages.iter().enumerate() {
        let own: HashSet<u32> = (page..page + counts[i] as u32).collect();
        let listed = &listed[i];
        let (mut seen, mut queue) = (HashSet::from([page]), vec![page]);
        while let Some(o) = queue.pop() {
            if objects[&o].as_dict().is_some_and(|d| d.name(b"Type") == Some(b"OCG")) {
                assert!(own.contains(&o) || listed.contains(&o), "page {i}'s layer {o} is covered by its hints");
            }
            assert!(
                own.contains(&o) || first_part.contains(&o) && (page == first || o < first || listed.contains(&o)) || listed.contains(&o),
                "page {i} uses object {o}, which isn't among its objects or listed"
            );
            queue.extend(uses(o, page, &objects[&o]).into_iter().filter(|m| !page_set.contains(m) && !nodes.contains(m) && seen.insert(*m)));
        }
        assert!(listed.iter().all(|o| seen.contains(o)), "page {i} lists only objects it uses");
    }
}

fn check_page_hints(
    r: &mut BitReader<'_>,
    pages: &[u32],
    opened: usize,
    objects: &HashMap<u32, Object>,
    adjusted: &impl Fn(u32) -> usize,
    span: &impl Fn(u32) -> usize,
    first_page_objects: u32,
) -> (Vec<u64>, Vec<Vec<u64>>) {
    let (min_objects, first_page_at, objects_bits) = (r.get(32), r.get(32) as usize, r.get(16));
    let (min_len, len_bits) = (r.get(32), r.get(16));
    let (min_content_at, content_at_bits, min_content_len, content_len_bits) = (r.get(32), r.get(16), r.get(32), r.get(16));
    let (nshared_bits, id_bits, numerator_bits, _denominator) = (r.get(16), r.get(16), r.get(16), r.get(16));
    assert_eq!(first_page_at, adjusted(pages[opened]), "the first page's location");
    let n = pages.len();
    let counts: Vec<u64> = r.column(n, objects_bits).iter().map(|c| c + min_objects).collect();
    let lengths: Vec<u64> = r.column(n, len_bits).iter().map(|l| l + min_len).collect();
    let nshared = r.column(n, nshared_bits);
    let ids: Vec<Vec<u64>> = nshared.iter().map(|k| (0..*k).map(|_| r.get(id_bits)).collect()).collect();
    r.align();
    r.column(nshared.iter().sum::<u64>() as usize, numerator_bits);
    let content_at: Vec<u64> = r.column(n, content_at_bits).iter().map(|c| c + min_content_at).collect();
    let content_len: Vec<u64> = r.column(n, content_len_bits).iter().map(|l| l + min_content_len).collect();
    assert_eq!(counts[opened] as u32, first_page_objects, "the first page's object count");
    assert_eq!(nshared[opened], 0, "the first page lists no shared objects");
    let mut at = first_page_at;
    // The pages lie in the file from the first page on, then the others in page order.
    let written = std::iter::once(opened).chain((0..n).filter(|i| *i != opened));
    for i in written {
        let page = pages[i];
        // A page's objects are numbered on from its page object, and lie together from it.
        assert_eq!(adjusted(page), at, "page {i} starts where the pages before it end");
        let len: usize = (page..page + counts[i] as u32).map(span).sum();
        assert_eq!(len as u64, lengths[i], "page {i}'s length");
        check_content_hint(objects, page, counts[i] as u32, len, (content_at[i] as usize, content_len[i] as usize), span);
        at += len;
    }
    (counts, ids)
}

fn check_content_hint(objects: &HashMap<u32, Object>, page: u32, count: u32, length: usize, hint: (usize, usize), span: &impl Fn(u32) -> usize) {
    let contents = dict(&objects[&page]).get(b"Contents").unwrap();
    let contents = match contents {
        Object::Ref(r) if matches!(objects[&r.num], Object::Array(_)) => &objects[&r.num],
        _ => contents,
    };
    let mut seen = HashSet::new();
    let contents: Vec<u32> = refs(contents).into_iter().filter(|c| matches!(objects[c], Object::Stream(_)) && seen.insert(*c)).collect();
    let expected = if contents.iter().all(|c| (page + 1..page + count).contains(c)) {
        assert!(contents.iter().enumerate().all(|(k, c)| *c == page + 1 + k as u32), "page {page}'s content streams follow it");
        (if contents.is_empty() { 0 } else { span(page) }, contents.iter().map(|c| span(*c)).sum())
    } else {
        (0, length)
    };
    assert_eq!(hint, expected, "page {page}'s content hints");
}

/// The text of every page's content stream, in page order.
fn page_texts(doc: &Document) -> Vec<String> {
    let catalog = doc.get(doc.root().unwrap()).as_dict().cloned().unwrap();
    let tree = doc.get(catalog.reference(b"Pages").unwrap()).as_dict().cloned().unwrap();
    let kids = tree.get(b"Kids").and_then(Object::as_array).cloned().unwrap();
    kids.iter()
        .map(|k| {
            let page = doc.resolve(k).as_dict().cloned().unwrap();
            match doc.resolve(page.get(b"Contents").unwrap()).as_ref() {
                Object::Stream(s) => String::from_utf8_lossy(&s.decoded().unwrap()).to_string(),
                _ => panic!("no content stream"),
            }
        })
        .collect()
}

fn hayro_pages(bytes: &[u8]) -> usize {
    hayro_syntax::Pdf::new(Arc::new(bytes.to_vec())).expect("hayro opens").pages().len()
}

#[test]
fn linearized_files_have_hints_that_check() {
    for (pages, image, on_first) in [(1, false, false), (2, false, false), (3, true, false), (4, true, true)] {
        let source = fixture(pages, image, on_first, false);
        let doc = open(source.clone());
        let bytes = write_linearized(&doc, &SaveOptions::default()).unwrap();
        assert!(bytes.starts_with(b"%PDF-1.4"), "{pages} pages");
        let l = check_linearized(&bytes, None);
        assert_eq!(l.pages.len(), pages);
        assert!(l.first_part.contains(&l.pages[0]) && l.encrypt.is_none());
        // The same pages as the source, read by this crate and by hayro.
        let back = open(bytes.clone());
        assert!(back.repair_log().is_empty(), "{:?}", back.repair_log());
        assert_eq!(page_texts(&back), page_texts(&open(source)));
        assert_eq!(hayro_pages(&bytes), pages);
        // The same document saves to the same bytes.
        assert_eq!(write_linearized(&doc, &SaveOptions::default()).unwrap(), bytes);
    }
}

#[test]
fn objects_the_catalog_opens_with_come_first() {
    let doc = open(fixture(3, true, true, true));
    let bytes = write_linearized(&doc, &SaveOptions::default()).unwrap();
    let l = check_linearized(&bytes, None);
    let back = open(bytes);
    let catalog = back.get(back.root().unwrap()).as_dict().cloned().unwrap();
    let properties = back.resolve(catalog.get(b"OCProperties").unwrap()).as_dict().cloned().unwrap();
    let ocgs: Vec<u32> = properties.get(b"OCGs").and_then(Object::as_array).unwrap().iter().map(|o| o.as_ref().unwrap().num).collect();
    assert_eq!(ocgs.len(), 2);
    assert!(l.first_part.contains(&ocgs[0]), "the first page's layer stays with it");
    assert!(!l.first_part.contains(&ocgs[1]), "the later pages' layer stays in their shared objects");
}

/// Three pages, the catalog's `/OpenAction` being `open_action` (object 6 is the third page, and
/// object 10 the destination array `[6 0 R /Fit]`).
fn opening_on(open_action: &str) -> Vec<u8> {
    let mut pdf = Pdf::new()
        .obj(format!("<< /Type /Catalog /Pages 2 0 R /OpenAction {open_action} >>"))
        .obj("<< /Type /Pages /Kids [4 0 R 5 0 R 6 0 R] /Count 3 /MediaBox [0 0 200 300] >>")
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    for i in 0..3 {
        pdf = pdf.obj(format!("<< /Type /Page /Parent 2 0 R /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>", 7 + i));
    }
    for i in 0..3 {
        pdf = pdf.stream("", format!("BT /F1 24 Tf 20 150 Td (Page {}) Tj ET", i + 1));
    }
    pdf.obj("[6 0 R /Fit]").build()
}

#[test]
fn the_page_the_open_action_opens_is_the_first_page() {
    for (action, opened) in [
        ("[6 0 R /Fit]", Some(2)),
        ("<< /S /GoTo /D [5 0 R /XYZ 0 300 0] >>", Some(1)),
        ("10 0 R", Some(2)),
        ("[4 0 R /Fit]", None),
        ("(named)", None),
    ] {
        let source = opening_on(action);
        let doc = open(source.clone());
        let bytes = write_linearized(&doc, &SaveOptions::default()).unwrap();
        let l = check_linearized(&bytes, None);
        let first_obj = find(&bytes, b" 0 obj", 0).unwrap();
        let lin_at = bytes[..first_obj].iter().rposition(|b| *b == b'\n').unwrap() + 1;
        let lin = object_at(&bytes, lin_at).1;
        assert_eq!(dict(&lin).int(b"P").map(|p| p as usize), opened, "{action}: /P");
        let first = l.pages[opened.unwrap_or(0)];
        assert_eq!(int(&lin, b"O") as u32, first, "{action}: /O is the page it opens");
        assert!(l.first_part.contains(&first), "{action}: the page it opens is in the first part");
        assert!(l.pages.iter().filter(|p| **p != first).all(|p| !l.first_part.contains(p)), "{action}: the other pages are not");
        let back = open(bytes.clone());
        assert!(back.repair_log().is_empty(), "{:?}", back.repair_log());
        assert_eq!(page_texts(&back), page_texts(&open(source)));
        assert_eq!(hayro_pages(&bytes), 3);
    }
}

#[test]
fn indirect_optional_content_properties_do_not_collect_the_layers() {
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R /OCProperties 7 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] /Resources << >> >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Resources << /Properties << /Art 8 0 R >> >> >>")
        .stream("", "0 0 m 10 10 l S")
        .stream("", "/OC /Art BDC 0 0 m 20 20 l S EMC")
        .obj("<< /OCGs [8 0 R] /D << /Order [8 0 R] >> >>")
        .obj("<< /Type /OCG /Name (Art) >>")
        .build();
    let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
    let l = check_linearized(&out, None);
    let back = open(out);
    let catalog = back.get(back.root().unwrap());
    let properties = dict(&catalog).reference(b"OCProperties").unwrap();
    assert!(l.first_part.contains(&properties.num));
    let properties = back.get(properties);
    let layer = dict(&properties).get(b"OCGs").and_then(Object::as_array).unwrap()[0].as_ref().unwrap();
    assert!(!l.first_part.contains(&layer.num), "only the properties dictionary opens with the catalog");
}

#[test]
fn a_direct_form_keeps_its_dependencies_with_the_page() {
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [7 0 R] /DR 8 0 R /XFA 9 0 R >> >>")
        .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] /Resources << >> >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents [6 0 R 9 0 R] /Annots [7 0 R] /Resources 8 0 R >>")
        .stream("", "0 0 m 10 10 l S")
        .stream("", "0 0 m 20 20 l S")
        .obj("<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /Rect [0 0 50 20] /P 4 0 R >>")
        .obj("<< /ProcSet [/PDF] >>")
        .stream("", "q Q")
        .build();
    let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
    let l = check_linearized(&out, None);
    let back = open(out);
    let catalog = back.get(back.root().unwrap());
    let form = dict(dict(&catalog).get(b"AcroForm").unwrap());
    for dependency in refs(&Object::Dict(form.clone())) {
        assert!(!l.first_part.contains(&dependency), "form dependency {dependency} stays with the second page");
    }
}

#[test]
fn indirect_kids_arrays_stay_in_the_page_tree() {
    // The first page also refers to the array through a private entry.
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids 7 0 R /Count 2 /MediaBox [0 0 200 300] /Resources << >> >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 5 0 R /TreeKids 7 0 R >>")
        .obj("<< /Type /Page /Parent 8 0 R /Contents 6 0 R >>")
        .stream("", "0 0 m 10 10 l S")
        .stream("", "0 0 m 20 20 l S")
        .obj("[3 0 R 8 0 R]")
        .obj("<< /Type /Pages /Parent 2 0 R /Kids 9 0 R /Count 1 >>")
        .obj("[4 0 R]")
        .build();
    let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
    let l = check_linearized(&out, None);
    assert_eq!(l.pages.len(), 2);
    let back = open(out);
    let catalog = back.get(back.root().unwrap());
    let tree = back.get(dict(&catalog).reference(b"Pages").unwrap());
    let kids = dict(&tree).reference(b"Kids").unwrap();
    assert!(!l.first_part.contains(&kids.num), "the indirect array stays outside the first page section");
}

#[test]
fn shared_content_streams_use_the_whole_page_section_hint() {
    // The first case shares a single stream with the first page. The other cases mix local and
    // shared streams in direct and indirect arrays, with sharing between later pages too.
    for (first_uses_shared, indirect) in [(true, false), (false, false), (false, true)] {
        let (kids, count) = if first_uses_shared { ("3 0 R 4 0 R", 2) } else { ("3 0 R 4 0 R 5 0 R", 3) };
        let first = if first_uses_shared { "9 0 R" } else { "6 0 R" };
        let second = if first_uses_shared {
            "9 0 R"
        } else if indirect {
            "10 0 R"
        } else {
            "[7 0 R 9 0 R]"
        };
        let bytes = Pdf::new()
            .obj("<< /Type /Catalog /Pages 2 0 R >>")
            .obj(format!("<< /Type /Pages /Kids [{kids}] /Count {count} /MediaBox [0 0 200 300] /Resources << >> >>"))
            .obj(format!("<< /Type /Page /Parent 2 0 R /Contents {first} >>"))
            .obj(format!("<< /Type /Page /Parent 2 0 R /Contents {second} >>"))
            .obj("<< /Type /Page /Parent 2 0 R /Contents [8 0 R 9 0 R] >>")
            .stream("", "0 0 m 10 10 l S")
            .stream("", "0 0 m 20 20 l S")
            .stream("", "0 0 m 30 30 l S")
            .stream("", "q Q")
            .obj("[7 0 R 9 0 R]")
            .build();
        let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
        check_linearized(&out, None);
    }
}

fn nested_outlines(mode: &str) -> Vec<u8> {
    outlines_with_parent_count(mode, 2)
}

/// Outlines whose first item, with `count` as its `/Count`, has two children and a sibling.
fn outlines_with_parent_count(mode: &str, count: i32) -> Vec<u8> {
    Pdf::new()
        .obj(format!("<< /Type /Catalog /Pages 2 0 R /PageMode {mode} /Outlines 7 0 R >>"))
        .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] /Resources << >> >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>")
        .stream("", "0 0 m 10 10 l S")
        .stream("", "0 0 m 20 20 l S")
        .obj("<< /Type /Outlines /First 8 0 R /Last 9 0 R /Count 4 >>")
        .obj(format!("<< /Title (Parent) /Parent 7 0 R /First 10 0 R /Last 11 0 R /Next 9 0 R /Count {count} /Dest [3 0 R /Fit] >>"))
        .obj("<< /Title (Sibling) /Parent 7 0 R /Prev 8 0 R /Dest [4 0 R /Fit] >>")
        .obj("<< /Title (Child) /Parent 8 0 R /Next 11 0 R /Dest [3 0 R /Fit] >>")
        .obj("<< /Title (Second child) /Parent 8 0 R /Prev 10 0 R /Dest [4 0 R /Fit] >>")
        .obj("/UseOutlines")
        .build()
}

#[test]
fn an_indirect_page_mode_opens_the_outlines() {
    let out = write_linearized(&open(nested_outlines("12 0 R")), &SaveOptions::default()).unwrap();
    let l = check_linearized(&out, None);
    let back = open(out);
    let catalog = back.get(back.root().unwrap());
    let mode = dict(&catalog).reference(b"PageMode").unwrap().num;
    let outlines = dict(&catalog).reference(b"Outlines").unwrap().num;
    assert!(l.first_part.contains(&mode) && mode < l.pages[0], "the indirect mode opens with the catalog");
    assert!(l.first_part.contains(&outlines), "the resolved mode puts the outlines in the first page section");
}

#[test]
fn nested_outlines_are_written_in_display_order() {
    for mode in ["/UseOutlines", "/UseNone"] {
        let out = write_linearized(&open(nested_outlines(mode)), &SaveOptions::default()).unwrap();
        let l = check_linearized(&out, None);
        let back = open(out);
        let catalog = back.get(back.root().unwrap());
        let root = dict(&catalog).reference(b"Outlines").unwrap();
        let parent = dict(&back.get(root)).reference(b"First").unwrap();
        let sibling = dict(&back.get(parent)).reference(b"Next").unwrap();
        let child = dict(&back.get(parent)).reference(b"First").unwrap();
        let second_child = dict(&back.get(child)).reference(b"Next").unwrap();
        let order = [root.num, parent.num, child.num, second_child.num, sibling.num];
        assert!(order.windows(2).all(|pair| pair[1] == pair[0] + 1), "{mode}: display order {order:?}");
        assert_eq!(l.first_part.contains(&root.num), mode == "/UseOutlines");
        let hint = back.get(ObjRef::new(l.hint, 0));
        let Object::Stream(hint) = hint.as_ref() else { panic!("the hint stream isn't a stream") };
        let mut r = BitReader { data: &hint.raw, at: 8 * hint.dict.int(b"O").unwrap() as usize };
        assert_eq!(r.get(32) as u32, root.num, "{mode}: the outline hint starts at the root");
        r.get(32);
        assert_eq!(r.get(32) as usize, order.len(), "{mode}: the outline hint covers the hierarchy");
    }
}

#[test]
fn encrypted_files_stay_linearized() {
    for algorithm in [Algorithm::Rc4_40, Algorithm::Rc4_128, Algorithm::Aes128, Algorithm::Aes256] {
        let mut doc = open(fixture(3, true, true, false));
        doc.set_encryption_legacy(&NewEncryption {
            algorithm,
            user_password: "open",
            owner_password: "owner",
            permissions: -1,
            encrypt_metadata: true,
            seed: [7; 32],
        })
        .unwrap();
        let bytes = write_linearized(&doc, &SaveOptions::default()).unwrap();
        let l = check_linearized(&bytes, None);
        assert!(l.encrypt.is_some() && l.pages.len() == 3, "{algorithm:?}");
        assert!(find(&bytes, b"(Page 2)", 0).is_none(), "{algorithm:?}: the pages are encrypted");
        assert!(matches!(Document::open(Arc::new(bytes.clone())), Err(CosError::NeedsPassword)), "{algorithm:?}");
        let back = Document::open_with_password(Arc::new(bytes.clone()), Some("open")).unwrap();
        assert!(back.repair_log().is_empty(), "{algorithm:?}: {:?}", back.repair_log());
        assert_eq!(page_texts(&back), page_texts(&open(fixture(3, true, true, false))), "{algorithm:?}");
        // The hint stream is encrypted like any stream: decrypted, its tables check.
        let hint = back.get(ObjRef::new(l.hint, 0));
        let Object::Stream(s) = hint.as_ref() else { panic!("{algorithm:?}: the hint stream") };
        assert!(find(&bytes, &s.raw[..], 0).is_none(), "{algorithm:?}: the hint tables are not in the clear");
        check_linearized(&bytes, Some(&s.raw[..]));
    }
}

#[test]
fn outlines_and_the_form_open_with_the_catalog_and_its_fields_stay_with_their_pages() {
    for mode in ["/UseOutlines", "/UseNone"] {
        // 1 catalog, 2 page tree, 3 and 4 the pages, 5 and 6 their contents, 7 outlines, 8 outline
        // item, 9 the form, 10 a field whose widget, 11, is on the second page. The second page's
        // `/Resources null` is no entry: it inherits the tree's.
        let bytes = Pdf::new()
            .obj(format!("<< /Type /Catalog /Pages 2 0 R /PageMode {mode} /Outlines 7 0 R /AcroForm 9 0 R >>"))
            .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] /Resources << /ProcSet [/PDF] >> >>")
            .obj("<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>")
            .obj("<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Annots [11 0 R] /Resources null >>")
            .stream("", "0 0 m 10 10 l S")
            .stream("", "0 0 m 20 20 l S")
            .obj("<< /Type /Outlines /First 8 0 R /Last 8 0 R /Count 1 >>")
            .obj("<< /Title (Two) /Parent 7 0 R /Dest [4 0 R /Fit] >>")
            .obj("<< /Fields [10 0 R] >>")
            .obj("<< /FT /Tx /T (name) /V (value) /Kids [11 0 R] >>")
            .obj("<< /Type /Annot /Subtype /Widget /Parent 10 0 R /Rect [0 0 50 20] /P 4 0 R >>")
            .build();
        let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
        let l = check_linearized(&out, None);
        let back = open(out);
        assert!(dict(&back.get(ObjRef::new(l.hint, 0))).int(b"O").is_some(), "{mode}: an outline hint table");
        let catalog = back.get(back.root().unwrap()).as_dict().cloned().unwrap();
        let outlines = catalog.reference(b"Outlines").unwrap().num;
        let form = catalog.reference(b"AcroForm").unwrap().num;
        let field = back.get(ObjRef::new(form, 0)).as_dict().unwrap().get(b"Fields").and_then(Object::as_array).unwrap()[0].as_ref().unwrap().num;
        assert!(l.first_part.contains(&form), "{mode}: the form opens with the catalog");
        assert_eq!(l.first_part.contains(&outlines), mode == "/UseOutlines", "{mode}: the outlines go first when the document opens with them");
        assert!(!l.first_part.contains(&field), "{mode}: the second page's field stays with its page");
        let second = back.get(ObjRef::new(l.pages[1], 0)).as_dict().cloned().unwrap();
        assert!(matches!(back.resolve(second.get(b"Resources").unwrap()).as_ref(), Object::Dict(d) if d.contains(b"ProcSet")), "{mode}");
    }
}

#[test]
fn a_new_identifier_from_pinned_entropy_gives_the_same_file() {
    let mut doc = open(fixture(3, true, false, false));
    doc.require_full_save_with_new_id();
    let opts = SaveOptions { id_entropy: Some([4; 16]), ..SaveOptions::default() };
    let first = write_linearized(&doc, &opts).unwrap();
    check_linearized(&first, None);
    for _ in 0..4 {
        assert_eq!(write_linearized(&doc, &opts).unwrap(), first);
    }
}

#[test]
fn a_document_without_pages_is_refused() {
    let bytes = Pdf::new().obj("<< /Type /Catalog /Pages 2 0 R >>").obj("<< /Type /Pages /Kids [] /Count 0 >>").build();
    assert!(matches!(write_linearized(&open(bytes), &SaveOptions::default()), Err(CosError::Syntax { .. })));
}

/// 1,100 pages that all use one array of 8,000 objects: listing what each page uses would count
/// 8.8 million objects, past the limit, so the document is refused instead.
#[test]
fn pages_sharing_a_large_object_graph_are_refused() {
    const SHARED: usize = 8_000;
    const PAGES: usize = 1_100;
    // 1 catalog, 2 page tree, 3 the shared array, then the shared objects, then the pages.
    let first_page = 4 + SHARED;
    let kids: Vec<String> = (0..PAGES).map(|i| format!("{} 0 R", first_page + i)).collect();
    let members: Vec<String> = (0..SHARED).map(|i| format!("{} 0 R", 4 + i)).collect();
    let mut pdf = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj(format!("<< /Type /Pages /Kids [{}] /Count {PAGES} /MediaBox [0 0 200 300] >>", kids.join(" ")))
        .obj(format!("[{}]", members.join(" ")));
    for i in 0..SHARED {
        pdf = pdf.obj(format!("<< /N {i} >>"));
    }
    for _ in 0..PAGES {
        pdf = pdf.obj("<< /Type /Page /Parent 2 0 R /Resources << /Shared 3 0 R >> >>");
    }
    let result = write_linearized(&open(pdf.build()), &SaveOptions::default());
    assert!(matches!(&result, Err(CosError::Syntax { detail, .. }) if detail.contains("too many objects")), "{:?}", result.map(|b| b.len()));
}

/// 1,000 pages that all use one array repeating a single reference 9,000 times: each page uses
/// only three objects, but walking them scans 9 million links, past the limit, so the document is
/// refused instead.
#[test]
fn pages_sharing_a_long_repeated_link_list_are_refused() {
    const LINKS: usize = 9_000;
    const PAGES: usize = 1_000;
    // 1 catalog, 2 page tree, 3 the array, 4 the object it repeats, then the pages.
    let kids: Vec<String> = (0..PAGES).map(|i| format!("{} 0 R", 5 + i)).collect();
    let mut pdf = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj(format!("<< /Type /Pages /Kids [{}] /Count {PAGES} /MediaBox [0 0 200 300] >>", kids.join(" ")))
        .obj(format!("[{}]", vec!["4 0 R"; LINKS].join(" ")))
        .obj("<< /N 0 >>");
    for _ in 0..PAGES {
        pdf = pdf.obj("<< /Type /Page /Parent 2 0 R /Resources << /Shared 3 0 R >> >>");
    }
    let result = write_linearized(&open(pdf.build()), &SaveOptions::default());
    assert!(matches!(&result, Err(CosError::Syntax { detail, .. }) if detail.contains("too many objects")), "{:?}", result.map(|b| b.len()));
}

/// 1,000 pages whose walks scan about 8.2 million links between them, just under the limit, all
/// naming one thumbnail that uses an array of 200,000 links: the thumbnail walk counts against the
/// same limit, so the document is refused. Without the thumbnail it is written.
#[test]
fn a_thumbnail_counts_against_the_limit_the_pages_share() {
    const LINKS: usize = 8_200;
    const THUMB_LINKS: usize = 200_000;
    const PAGES: usize = 1_000;
    let build = |thumb: &str| {
        // 1 catalog, 2 page tree, 3 the pages' array, 4 the object it repeats, 5 the thumbnail,
        // 6 its array, 7 the object that repeats, then the pages.
        let kids: Vec<String> = (0..PAGES).map(|i| format!("{} 0 R", 8 + i)).collect();
        let mut pdf = Pdf::new()
            .obj("<< /Type /Catalog /Pages 2 0 R >>")
            .obj(format!("<< /Type /Pages /Kids [{}] /Count {PAGES} /MediaBox [0 0 200 300] >>", kids.join(" ")))
            .obj(format!("[{}]", vec!["4 0 R"; LINKS].join(" ")))
            .obj("<< /N 0 >>")
            .stream("/Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Extra 6 0 R", [9u8])
            .obj(format!("[{}]", vec!["7 0 R"; THUMB_LINKS].join(" ")))
            .obj("<< /N 1 >>");
        for _ in 0..PAGES {
            pdf = pdf.obj(format!("<< /Type /Page /Parent 2 0 R{thumb} /Resources << /Shared 3 0 R >> >>"));
        }
        write_linearized(&open(pdf.build()), &SaveOptions::default())
    };
    assert!(build("").is_ok(), "the pages alone fit within the limit");
    let result = build(" /Thumb 5 0 R");
    assert!(matches!(&result, Err(CosError::Syntax { detail, .. }) if detail.contains("too many objects")), "{:?}", result.map(|b| b.len()));
}

#[test]
fn an_image_its_xobject_map_names_thumb_stays_with_its_page() {
    // The second page draws an image that its indirect XObject map names /Thumb, and has a
    // thumbnail of its own.
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << >> >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Thumb 9 0 R /Resources << /XObject 7 0 R >> >>")
        .stream("", "0 0 m 10 10 l S")
        .stream("", "q 40 0 0 40 0 0 cm /Thumb Do Q")
        .obj("<< /Thumb 8 0 R >>")
        .stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8", [9u8])
        .stream("/Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8", [1u8, 2, 3])
        .build();
    let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
    // The checker walks the XObject map's /Thumb entry like any other.
    let l = check_linearized(&out, None);
    let back = open(out);
    let page = back.get(ObjRef::new(l.pages[1], 0));
    let thumbnail = dict(&page).reference(b"Thumb").unwrap().num;
    let resources = dict(dict(&page).get(b"Resources").unwrap());
    let map = back.resolve(resources.get(b"XObject").unwrap());
    let image = dict(&map).reference(b"Thumb").unwrap().num;
    assert!(image > l.pages[1] && image < thumbnail, "the image is with its page and the page's thumbnail after it");
}

#[test]
fn a_resource_map_with_bead_entry_names_is_not_a_bead() {
    // The second page's indirect XObject map has the names /N, /V, /P and /R, like a bead.
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 5 0 R /Resources << >> >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 6 0 R /Resources << /XObject 7 0 R >> >>")
        .stream("", "0 0 m 10 10 l S")
        .stream("", "q 40 0 0 40 0 0 cm /N Do Q")
        .obj("<< /N 8 0 R /V 8 0 R /P 9 0 R /R 9 0 R >>")
        .stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8", [9u8])
        .stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8", [7u8])
        .build();
    let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
    // The checker walks every entry of the map.
    check_linearized(&out, None);
}

#[test]
fn nested_closed_outline_items_keep_their_subtrees_in_order() {
    // Two closed siblings; the first holds a closed child with a child of its own.
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R /PageMode /UseNone /Outlines 5 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 300] /Resources << >> >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>")
        .stream("", "0 0 m 10 10 l S")
        .obj("<< /Type /Outlines /First 6 0 R /Last 7 0 R /Count 2 >>")
        .obj("<< /Title (A) /Parent 5 0 R /Next 7 0 R /First 8 0 R /Last 8 0 R /Count -2 >>")
        .obj("<< /Title (B) /Parent 5 0 R /Prev 6 0 R /First 10 0 R /Last 10 0 R /Count -1 >>")
        .obj("<< /Title (A1) /Parent 6 0 R /First 9 0 R /Last 9 0 R /Count -1 >>")
        .obj("<< /Title (A1a) /Parent 8 0 R >>")
        .obj("<< /Title (B1) /Parent 7 0 R >>")
        .build();
    let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
    check_linearized(&out, None);
    let back = open(out);
    let catalog = back.get(back.root().unwrap());
    let root = dict(&catalog).reference(b"Outlines").unwrap();
    let a = dict(&back.get(root)).reference(b"First").unwrap();
    let b = dict(&back.get(a)).reference(b"Next").unwrap();
    let a1 = dict(&back.get(a)).reference(b"First").unwrap();
    let a1a = dict(&back.get(a1)).reference(b"First").unwrap();
    let b1 = dict(&back.get(b)).reference(b"First").unwrap();
    let order = [root.num, a.num, b.num, a1.num, a1a.num, b1.num];
    assert!(order.windows(2).all(|pair| pair[1] == pair[0] + 1), "shown items, then each closed subtree in full: {order:?}");
}

#[test]
fn a_page_listed_twice_is_refused() {
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R 3 0 R] /Count 2 /MediaBox [0 0 200 300] >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>")
        .stream("", "0 0 m 10 10 l S")
        .build();
    let result = write_linearized(&open(bytes), &SaveOptions::default());
    assert!(matches!(&result, Err(CosError::Syntax { detail, .. }) if detail.contains("twice")), "{:?}", result.map(|b| b.len()));
}

#[test]
fn a_page_tree_leaf_of_another_type_is_refused() {
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 300] >>")
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
        .build();
    let result = write_linearized(&open(bytes), &SaveOptions::default());
    assert!(matches!(&result, Err(CosError::Syntax { detail, .. }) if detail.contains("bad page tree")), "{:?}", result.map(|b| b.len()));
}

#[test]
fn thumbnails_are_written_in_page_order() {
    // The first page is under an intermediate node; the second, a direct child of the root, and
    // its thumbnail come first in the source.
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] /Resources << >> >>")
        .obj("<< /Type /Pages /Parent 2 0 R /Kids [5 0 R] /Count 1 >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 7 0 R /Thumb 8 0 R >>")
        .obj("<< /Type /Page /Parent 3 0 R /Contents 6 0 R /Thumb 9 0 R >>")
        .stream("", "0 0 m 10 10 l S")
        .stream("", "0 0 m 20 20 l S")
        .stream("/Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8", [2u8, 0, 0])
        .stream("/Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8", [1u8, 0, 0])
        .build();
    let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
    let l = check_linearized(&out, None);
    let back = open(out);
    let thumbnail = |page: u32| dict(&back.get(ObjRef::new(page, 0))).reference(b"Thumb").unwrap().num;
    assert!(thumbnail(l.pages[0]) < thumbnail(l.pages[1]), "the first page's thumbnail comes first");
}

#[test]
fn closed_outline_items_write_their_descendants_after_the_items_shown() {
    let out = write_linearized(&open(outlines_with_parent_count("/UseNone", -2)), &SaveOptions::default()).unwrap();
    check_linearized(&out, None);
    let back = open(out);
    let catalog = back.get(back.root().unwrap());
    let root = dict(&catalog).reference(b"Outlines").unwrap();
    let parent = dict(&back.get(root)).reference(b"First").unwrap();
    let sibling = dict(&back.get(parent)).reference(b"Next").unwrap();
    let child = dict(&back.get(parent)).reference(b"First").unwrap();
    let second_child = dict(&back.get(child)).reference(b"Next").unwrap();
    let order = [root.num, parent.num, sibling.num, child.num, second_child.num];
    assert!(order.windows(2).all(|pair| pair[1] == pair[0] + 1), "visible items first: {order:?}");
}

#[test]
fn article_beads_stay_with_their_own_pages() {
    // A thread of two beads, one on each page; the second bead has no /T, a null one or one to
    // nothing.
    for t in ["", " /T null", " /T 99 0 R"] {
        article_beads_stay_with_their_own_pages_when(t);
    }
}

fn article_beads_stay_with_their_own_pages_when(second_t: &str) {
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R /Threads [7 0 R] >>")
        .obj("<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 200 300] /Resources << >> >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 5 0 R /B [8 0 R] >>")
        .obj("<< /Type /Page /Parent 2 0 R /Contents 6 0 R /B [9 0 R] >>")
        .stream("", "0 0 m 10 10 l S")
        .stream("", "0 0 m 20 20 l S")
        .obj("<< /Type /Thread /F 8 0 R >>")
        .obj("<< /Type /Bead /T 7 0 R /N 9 0 R /V 9 0 R /P 3 0 R /R [0 0 10 10] >>")
        .obj(format!("<< /Type /Bead{second_t} /N 8 0 R /V 8 0 R /P 4 0 R /R [0 0 10 10] >>"))
        .build();
    let out = write_linearized(&open(bytes), &SaveOptions::default()).unwrap();
    let l = check_linearized(&out, None);
    let back = open(out);
    let first = dict(&back.get(ObjRef::new(l.pages[0], 0))).get(b"B").and_then(Object::as_array).unwrap()[0].as_ref().unwrap();
    let second = dict(&back.get(ObjRef::new(l.pages[1], 0))).get(b"B").and_then(Object::as_array).unwrap()[0].as_ref().unwrap();
    assert!(l.first_part.contains(&first.num), "the first page's bead is with it");
    assert!(!l.first_part.contains(&second.num), "the second page's bead stays with its page");
    let thread = dict(&back.get(first)).reference(b"T").unwrap();
    assert_eq!(dict(&back.get(second)).reference(b"T"), Some(thread), "{second_t:?}: every bead names its thread");
}

/// 1,000 pages that inherit a direct resource dictionary of 10,000 entries: copying it to every
/// page would copy 10 million objects, past the limit, so the document is refused instead.
#[test]
fn pages_inheriting_a_large_direct_dictionary_are_refused() {
    const ENTRIES: usize = 10_000;
    const PAGES: usize = 1_000;
    let entries: Vec<String> = (0..ENTRIES).map(|i| format!("/R{i} {i}")).collect();
    let kids: Vec<String> = (0..PAGES).map(|i| format!("{} 0 R", 3 + i)).collect();
    let mut pdf = Pdf::new().obj("<< /Type /Catalog /Pages 2 0 R >>").obj(format!(
        "<< /Type /Pages /Kids [{}] /Count {PAGES} /MediaBox [0 0 200 300] /Resources << /Extra << {} >> >> >>",
        kids.join(" "),
        entries.join(" ")
    ));
    for _ in 0..PAGES {
        pdf = pdf.obj("<< /Type /Page /Parent 2 0 R >>");
    }
    let result = write_linearized(&open(pdf.build()), &SaveOptions::default());
    assert!(matches!(&result, Err(CosError::Syntax { detail, .. }) if detail.contains("inherit too many")), "{:?}", result.map(|b| b.len()));
}

/// qpdf's own linearization check, plain and encrypted.
#[test]
fn qpdf_checks_the_linearization() {
    let qpdf = super::oracle::or_skip!(super::oracle::qpdf());
    let dir = std::env::temp_dir().join(format!("craft-pdf-linearized-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir(&dir).unwrap();
    let mut encrypted = open(fixture(4, true, false, true));
    encrypted
        .set_encryption(&NewEncryption {
            algorithm: Algorithm::Aes256,
            user_password: "open",
            owner_password: "owner",
            permissions: -1,
            encrypt_metadata: true,
            seed: [3; 32],
        })
        .unwrap();
    for (name, doc) in [("plain", open(fixture(4, true, false, true))), ("encrypted", encrypted)] {
        let path = dir.join(format!("{name}.pdf"));
        std::fs::File::create_new(&path).and_then(|mut f| f.write_all(&write_linearized(&doc, &SaveOptions::default()).unwrap())).unwrap();
        let out = qpdf.command().arg("--password=open").arg("--check-linearization").arg(&path).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("no linearization errors"), "{name}: {text}{}", String::from_utf8_lossy(&out.stderr));
    }
    let _ = std::fs::remove_dir_all(dir);
}
