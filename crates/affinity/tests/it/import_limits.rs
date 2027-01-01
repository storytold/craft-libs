//! Crafted documents can't make the reader allocate or work without bound: tables, shared
//! stories, paragraphs and embedded documents stay within the whole read's budget, however often
//! a file links or embeds the same content. Original synthetic documents in the reader's
//! accepted schema; no Affinity software or files were used.

use std::io;
use std::sync::Mutex;

use crate::text_fixture::*;
use craft_affinity::{
    ByteSource, Document, Error, Limits,
    model::{Kind, Node},
    read, read_from,
    synth::{self, F, Method, tag},
};

type Field = (craft_affinity::stream::Tag, F);

/// A document of one spread holding `nodes`, plus these other archive entries.
fn file(nodes: Vec<F>, entries: &[(&str, &[u8])]) -> Vec<u8> {
    let spread = F::Obj(tag(b"Sprd"), vec![(tag(b"SprB"), F::F64s(vec![0.0, 0.0, 400.0, 300.0])), (tag(b"Chld"), F::Shared(nodes))]);
    let mut root = vec![(tag(b"DocR"), F::Obj(tag(b"DocN"), vec![(tag(b"Chld"), F::Shared(vec![spread]))]))];
    let mut next_id = 1000;
    for (_, value) in &mut root {
        shared_objects(value, &mut next_id);
    }
    let data = synth::stream(&root);
    let mut all = vec![("doc.dat", data.as_slice(), Method::Zlib)];
    all.extend(entries.iter().map(|(name, bytes)| (*name, *bytes, Method::Stored)));
    synth::container(&all, None)
}

fn open(nodes: Vec<F>) -> Document {
    read(&file(nodes, &[]), Limits::default()).unwrap()
}

fn all(nodes: &[Node]) -> Vec<&Node> {
    let mut out = Vec::new();
    for n in nodes {
        out.push(n);
        out.extend(all(&n.children));
    }
    out
}

fn warned(d: &Document, needle: &str) -> bool {
    d.warnings.iter().any(|w| w.contains(needle))
}

fn story(text: &str) -> F {
    F::Obj(tag(b"Stry"), vec![(tag(b"Blok"), F::Shared(vec![block(utf8(text), vec![run(text.chars().count() as i32, None)], &[])]))])
}

fn artistic(story: F) -> F {
    F::Obj(
        tag(b"TxtA"),
        vec![
            (tag(b"StSt"), story),
            (tag(b"TxtH"), F::Obj(tag(b"ArFr"), vec![(tag(b"FrmB"), F::F64s(vec![0.0, 0.0, 100.0, 20.0])), (tag(b"ArtV"), F::F64(16.0))])),
        ],
    )
}

/// A table frame (`TbFr`) with a grid of `cols` × `rows` cells and no cell objects or lines.
fn grid(cols: usize, rows: usize) -> Vec<Field> {
    let pos = |n: usize| {
        let v: Vec<f64> = (0..=n).map(|i| i as f64).collect();
        F::Obj(tag(b"TPos"), vec![(tag(b"Posn"), array_f64(b"Posn", &v))])
    };
    let table = F::Obj(tag(b"Tabl"), vec![(tag(b"CPos"), pos(cols)), (tag(b"RPos"), pos(rows))]);
    vec![(tag(b"FrmB"), F::F64s(vec![0.0, 0.0, cols as f64, rows as f64])), (tag(b"Tabl"), table)]
}

fn table(frame: F) -> F {
    F::Obj(tag(b"TxtT"), vec![(tag(b"StSt"), story("A")), (tag(b"TxtH"), frame)])
}

fn tables(d: &Document) -> Vec<&craft_affinity::model::Table> {
    all(&d.spreads[0].nodes).into_iter().filter_map(|n| if let Kind::Table(t) = &n.kind { Some(t) } else { None }).collect()
}

#[test]
fn a_table_of_more_than_65536_cells_is_left_out_before_its_cells_are_made() {
    // 4096 × 4096 is within each dimension's limit but 16.7 million cells.
    let d = open(vec![table(F::Obj(tag(b"TbFr"), grid(4096, 4096))), table(F::Obj(tag(b"TbFr"), grid(256, 256)))]);
    let t = tables(&d);
    assert_eq!(t.len(), 1);
    assert_eq!((t[0].cells.len(), t[0].vertical.len(), t[0].horizontal.len()), (65536, 0, 0), "no lines when they don't match");
    assert!(warned(&d, "tables with more than 65536 cells"), "{:?}", d.warnings);
}

#[test]
fn tables_sharing_one_grid_stay_within_the_cells_of_one_document() {
    // One 65536-cell grid linked from five tables: four fill the document's 262144 cells.
    let shared = F::Def(2_000_000, vec![tag(b"TbFr")], grid(256, 256));
    let d = open((0..5).map(|i| table(if i == 0 { shared.clone() } else { F::Ref(2_000_000) })).collect());
    assert_eq!(tables(&d).len(), 4);
    assert!(warned(&d, "tables beyond the cells one document may hold"), "{:?}", d.warnings);
}

#[test]
fn a_shared_story_is_read_within_the_characters_of_one_document() {
    // A story of a million characters linked from twenty text layers: 16 million in all.
    let text = "x".repeat(1 << 20);
    let shared = F::Def(2_000_000, vec![tag(b"Stry")], vec![(tag(b"Blok"), F::Shared(vec![block(utf8(&text), vec![run(1 << 20, None)], &[])]))]);
    let d = open((0..20).map(|i| artistic(if i == 0 { shared.clone() } else { F::Ref(2_000_000) })).collect());
    let chars: usize = all(&d.spreads[0].nodes)
        .into_iter()
        .filter_map(|n| if let Kind::Text(t) = &n.kind { Some(t.runs.iter().map(|r| r.text.len()).sum::<usize>()) } else { None })
        .sum();
    assert_eq!(chars, 16 << 20);
    assert!(warned(&d, "text beyond the characters one document may hold"), "{:?}", d.warnings);
}

#[test]
fn many_paragraphs_and_runs_are_matched_in_about_linear_time() {
    // `n` paragraphs, each with its own run and format, and how many paragraph ends matching
    // them looks up.
    let lookups = |n: usize| {
        let text = "a\u{2029}".repeat(n);
        let fmt = |end: usize| {
            vec![(tag(b"Indx"), F::I32(end as i32)), (tag(b"Item"), F::Obj(tag(b"PAtt"), vec![(tag(b"Ints"), array_i32(b"Ints", &[1]))]))]
        };
        let blk = F::Obj(
            tag(b"StBl"),
            vec![
                (tag(b"Glyp"), utf8(&text)),
                (tag(b"GAtt"), F::Obj(tag(b"GlAS"), vec![(tag(b"Runs"), F::Objs(tag(b"GlAR"), (1..=n).map(|i| run(2 * i as i32, None)).collect()))])),
                (tag(b"PAtt"), F::Obj(tag(b"PaAS"), vec![(tag(b"Runs"), F::Objs(tag(b"PaAR"), (1..=n).map(|i| fmt(2 * i)).collect()))])),
            ],
        );
        let story = artistic(F::Obj(tag(b"Stry"), vec![(tag(b"Blok"), F::Shared(vec![blk]))]));
        let (d, lookups) = synth::count_paragraph_lookups(|| open(vec![story]));
        let Kind::Text(t) = &d.spreads[0].nodes[0].kind else { panic!("text") };
        assert_eq!(t.runs.len(), n);
        lookups
    };
    // Four times the paragraphs and runs: a few binary searches each, so about four times the
    // lookups (a little more for the longer searches), where matching each run against every
    // paragraph is sixteen times.
    let (quarter, full) = (lookups(50_000), lookups(200_000));
    assert!(full <= 5 * quarter, "{quarter} lookups for 50,000 paragraphs, {full} for 200,000");
}

/// A shape node of `size` px.
fn rect(size: f64) -> F {
    F::Obj(tag(b"ShpN"), vec![(tag(b"ShpB"), F::F64s(vec![0.0, 0.0, size, size])), (tag(b"Shpe"), F::Obj(tag(b"ShNR"), vec![]))])
}

/// An instance of the embedded document in archive entry `edc/1`, with `children` of its own.
fn embedded(children: Vec<F>) -> F {
    let content = F::Obj(tag(b"EmbC"), vec![(tag(b"EmbC"), F::Entry("edc/1".into()))]);
    let mut fields = vec![(tag(b"Bitm"), F::Obj(tag(b"EmbR"), vec![(tag(b"EmCn"), content)]))];
    if !children.is_empty() {
        fields.push((tag(b"Chld"), F::Shared(children)));
    }
    F::Obj(tag(b"EmbN"), fields)
}

fn embedding(inner: &[u8], nodes: Vec<F>) -> Vec<u8> {
    let mut entry = b"EmDc\0\0\0\0".to_vec();
    entry.extend_from_slice(inner);
    file(nodes, &[("edc/1", &entry)])
}

#[test]
fn an_embedded_documents_content_stays_with_its_node() {
    // Read before the node's own children, which must not take it.
    let inner = file(vec![rect(10.0), rect(20.0)], &[]);
    let d = read(&embedding(&inner, vec![embedded(vec![rect(5.0)])]), Limits::default()).unwrap();
    let node = &d.spreads[0].nodes[0];
    assert_eq!(node.children.len(), 3, "its own child and the embedded document's two shapes");
    assert!(node.children.iter().all(|c| c.children.is_empty()));
}

#[test]
fn an_unreadable_embedded_entry_fails_the_range_read() {
    struct BrokenEntry<'a> {
        bytes: &'a [u8],
        at: u64,
    }

    impl ByteSource for BrokenEntry<'_> {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
            if (offset..offset + buf.len() as u64).contains(&self.at) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            self.bytes.read_at(offset, buf)
        }
    }

    let inner = file(vec![rect(10.0)], &[]);
    let outer = embedding(&inner, vec![embedded(Vec::new())]);
    let marker = b"#FilEmDc\0\0\0\0";
    let at = outer.windows(marker.len()).position(|part| part == marker).unwrap() + marker.len();
    let limits = Limits::default();
    assert_eq!(read_from(&outer, limits).unwrap().spreads[0].nodes[0].children.len(), 1);
    let broken = BrokenEntry { bytes: &outer, at: at as u64 };
    assert_eq!(read_from(&broken, limits).unwrap_err(), Error::Io(io::ErrorKind::PermissionDenied));
}

/// The embedded document has a pixel layer, which takes more memory than the rest of the file.
#[test]
fn memory_refused_for_an_embedded_document_ends_the_read() {
    const PLANE: usize = 1 << 20;
    const RGBA: usize = 4 * PLANE;

    struct Memory<'a> {
        bytes: &'a [u8],
        most: usize,
        refuse_rgba: Option<usize>,
        asked: Mutex<Vec<usize>>,
    }

    impl ByteSource for Memory<'_> {
        fn len(&self) -> u64 {
            self.bytes.len() as u64
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
            self.bytes.read_at(offset, buf)
        }

        fn check_memory(&self, bytes: usize) -> io::Result<()> {
            let mut asked = self.asked.lock().unwrap();
            let rgba_requests = asked.iter().filter(|&&n| n == RGBA).count();
            asked.push(bytes);
            if bytes > self.most || (bytes == RGBA && self.refuse_rgba == Some(rgba_requests)) {
                return Err(io::ErrorKind::QuotaExceeded.into());
            }
            Ok(())
        }
    }

    let bitmap = vec![(tag(b"Frmt"), F::Enum(6, 0)), (tag(b"BmpW"), F::I32(1024)), (tag(b"BmpH"), F::I32(1024))];
    let inner = file(vec![F::Obj(tag(b"Rstr"), vec![(tag(b"Bitm"), F::Obj(tag(b"DyBm"), bitmap))])], &[]);
    let cache = F::Obj(tag(b"DyBm"), vec![(tag(b"Frmt"), F::Enum(6, 0)), (tag(b"BmpW"), F::I32(2)), (tag(b"BmpH"), F::I32(2))]);
    let content = F::Obj(tag(b"EmbC"), vec![(tag(b"EmbC"), F::Entry("edc/1".into()))]);
    let bitmap = F::Obj(tag(b"EmbR"), vec![(tag(b"EmCn"), content), (tag(b"Cach"), cache), (tag(b"ChBB"), F::F64s(vec![0.0, 0.0, 2.0, 2.0]))]);
    let embed = F::Obj(tag(b"EmbN"), vec![(tag(b"Bitm"), bitmap)]);
    let cached = read(&file(vec![embed.clone()], &[]), Limits::default()).unwrap();
    assert!(matches!(cached.spreads[0].nodes[0].kind, Kind::Image(_)));
    let outer = embedding(&inner, vec![embed]);
    let open = |most, refuse_rgba| {
        let source = Memory { bytes: &outer, most, refuse_rgba, asked: Mutex::default() };
        let result = read_from(&source, Limits::default());
        (result, source.asked.into_inner().unwrap())
    };
    let d = open(RGBA, None).0.unwrap();
    assert!(matches!(d.spreads[0].nodes[0].children[0].kind, Kind::Image(_)), "{:?}", d.warnings);
    for (most, refuse_rgba, rgba_requests) in [(RGBA - 1, None, 1), (RGBA, Some(1), 2)] {
        let (result, asked) = open(most, refuse_rgba);
        assert_eq!(result.unwrap_err(), Error::Io(io::ErrorKind::QuotaExceeded));
        assert_eq!(asked.iter().filter(|&&n| n == RGBA).count(), rgba_requests);
        assert!(asked.ends_with(&[PLANE, RGBA]), "{asked:?}");
    }
}

#[test]
fn damaged_or_missing_embedded_entries_give_no_limit_warning() {
    let inner = file(vec![rect(10.0)], &[]);
    let mut damaged = embedding(&inner, vec![embedded(Vec::new())]);
    let marker = b"#FilEmDc\0\0\0\0";
    let at = damaged.windows(marker.len()).position(|part| part == marker).unwrap() + marker.len();
    damaged[at] ^= 1; // The stored entry no longer matches its CRC.
    let missing = file(vec![embedded(Vec::new())], &[]);
    for bytes in [damaged, missing] {
        let d = read(&bytes, Limits::default()).unwrap();
        assert!(d.spreads[0].nodes[0].children.is_empty());
        assert!(!warned(&d, "safety limit"), "{:?}", d.warnings);
        assert!(!warned(&d, "embedded documents that could not be read"), "{:?}", d.warnings);
    }
}

#[test]
fn embedding_one_document_many_times_shares_one_budget() {
    // 2000 shapes, embedded 300 times and read twice each: 1.2 million nodes, past the 500 000
    // a whole read may take (each embedding used to have an allowance of its own).
    let inner = file((0..2000).map(|_| rect(10.0)).collect(), &[]);
    let outer = embedding(&inner, (0..300).map(|_| embedded(Vec::new())).collect());
    assert!(matches!(read(&outer, Limits::default()), Err(Error::Limit(_))));
    // Embedded fewer times, it opens.
    let d = read(&embedding(&inner, (0..50).map(|_| embedded(Vec::new())).collect()), Limits::default()).unwrap();
    assert_eq!(all(&d.spreads[0].nodes).len(), 50 + 50 * 2000);
}

#[test]
fn layers_and_work_are_held_to_the_callers_limits_in_embedded_documents_too() {
    let nodes = file((0..3).map(|_| rect(10.0)).collect(), &[]);
    let layers = |max_layers| read(&nodes, Limits { max_layers, ..Limits::default() }).map(|d| d.spreads[0].nodes.len());
    assert_eq!(layers(3), Ok(3));
    assert_eq!(layers(2), Err(Error::Limit("too many layers")));
    let work = |max_work| read(&nodes, Limits { max_work, ..Limits::default() }).map(|d| d.spreads[0].nodes.len());
    assert_eq!(work(100), Ok(3));
    assert_eq!(work(2), Err(Error::Limit("too much shared geometry or page data")));

    // The three layers of the embedded document are read twice, after the one that shows it.
    let outer = embedding(&nodes, vec![embedded(Vec::new())]);
    let shown = |max_layers| {
        let d = read(&outer, Limits { max_layers, ..Limits::default() }).unwrap();
        (d.spreads[0].nodes[0].children.len(), warned(&d, "too many layers"))
    };
    assert_eq!(shown(7), (3, false));
    assert_eq!(shown(6), (0, true), "the second reading is refused");
    assert_eq!(shown(3), (0, true), "the first reading is refused");
    // The entry of the embedded document is the largest one.
    let d = read(&outer, Limits { max_entry: nodes.len() + 7, ..Limits::default() }).unwrap();
    assert!(d.spreads[0].nodes[0].children.is_empty() && warned(&d, "archive entry too large"), "{:?}", d.warnings);
}

#[test]
fn the_second_reading_of_an_embedded_document_can_exhaust_the_work_limit() {
    let inner = file(vec![F::Obj(tag(b"Grup"), vec![])], &[]);
    let outer = embedding(&inner, vec![embedded(Vec::new())]);
    let shown = |max_work| {
        let d = read(&outer, Limits { max_work, ..Limits::default() }).unwrap();
        (d.spreads[0].nodes[0].children.len(), warned(&d, "too much shared geometry or page data"))
    };
    // The outer document and each reading of the inner one cost one spread and one child slot.
    assert_eq!(shown(6), (1, false));
    assert_eq!(shown(4), (0, true));
}

#[test]
fn both_document_readers_enforce_stream_object_and_value_limits() {
    let bytes = file(vec![F::Obj(tag(b"Grup"), vec![])], &[]);
    // Root, document, spread and group: four fields and two array elements.
    let exact = Limits { max_objects: 4, max_values: 6, ..Limits::default() };
    let layers = |limits| {
        let memory = read(&bytes, limits).map(|d| d.spreads[0].nodes.len());
        let ranges = read_from(&bytes, limits).map(|d| d.spreads[0].nodes.len());
        assert_eq!(memory, ranges);
        memory
    };
    assert_eq!(layers(exact), Ok(1));
    assert_eq!(layers(Limits { max_objects: 3, ..exact }), Err(Error::Limit("too many objects")));
    assert_eq!(layers(Limits { max_values: 5, ..exact }), Err(Error::Limit("too many values in the document stream")));
}

#[test]
fn text_and_table_cells_are_held_to_the_callers_limits() {
    let words = file(vec![artistic(story("abcd")), artistic(story("efgh"))], &[]);
    let text = |max_chars| {
        let d = read(&words, Limits { max_chars, ..Limits::default() }).unwrap();
        let text: String = all(&d.spreads[0].nodes)
            .into_iter()
            .filter_map(|n| if let Kind::Text(t) = &n.kind { Some(t.runs.iter().map(|r| r.text.as_str()).collect::<String>()) } else { None })
            .collect();
        assert!(!warned(&d, "invalid text attribute range"), "{:?}", d.warnings);
        (text, warned(&d, "text beyond the characters one document may hold"))
    };
    assert_eq!(text(8), ("abcdefgh".into(), false));
    assert_eq!(text(6), ("abcdef".into(), true));

    let grids = file((0..2).map(|_| table(F::Obj(tag(b"TbFr"), grid(2, 2)))).collect(), &[]);
    let cells = |max_cells| {
        let d = read(&grids, Limits { max_cells, ..Limits::default() }).unwrap();
        (tables(&d).len(), warned(&d, "tables beyond the cells one document may hold"))
    };
    assert_eq!(cells(8), (2, false));
    assert_eq!(cells(7), (1, true));
}

#[test]
fn truncated_text_still_warns_about_decreasing_run_ends() {
    let invalid = |ends: [i32; 2]| {
        let blk = block(utf8("abcdef"), ends.into_iter().map(|end| run(end, None)).collect(), &[]);
        let story = F::Obj(tag(b"Stry"), vec![(tag(b"Blok"), F::Shared(vec![blk]))]);
        let bytes = file(vec![artistic(story)], &[]);
        let d = read(&bytes, Limits { max_chars: 3, ..Limits::default() }).unwrap();
        assert!(warned(&d, "text beyond the characters one document may hold"), "{:?}", d.warnings);
        warned(&d, "invalid text attribute range")
    };
    assert!(invalid([6, 5]));
    assert!(!invalid([5, 6]));
}

#[test]
fn truncated_text_still_warns_about_run_ends_past_the_whole_text() {
    // Whether the text is cut, and whether the end of its run is reported.
    let warnings = |glyphs: F, end: i32, max_work: usize| {
        let blk = block(glyphs, vec![run(end, None)], &[]);
        let story = F::Obj(tag(b"Stry"), vec![(tag(b"Blok"), F::Shared(vec![blk]))]);
        let limits = Limits { max_chars: 3, max_work, ..Limits::default() };
        read(&file(vec![artistic(story)], &[]), limits)
            .map(|d| (warned(&d, "text beyond the characters one document may hold"), warned(&d, "invalid text attribute range")))
    };
    let invalid = |glyphs: F, end: i32| {
        let (cut, invalid) = warnings(glyphs, end, Limits::default().max_work).unwrap();
        assert!(cut);
        invalid
    };
    // Two segments, the first with an inline field before its characters.
    let mixed = || {
        let field = F::Shared(vec![F::Obj(tag(b"FldN"), vec![])]);
        let segments = vec![vec![(tag(b"Glys"), field), (tag(b"Utf8"), F::Str("é😀".into()))], vec![(tag(b"Utf8"), F::Str("尾本b".into()))]];
        F::Obj(tag(b"GStr"), vec![(tag(b"Mixd"), F::Objs(tag(b"MixS"), segments))])
    };
    for end in [3, 6] {
        assert!(!invalid(utf8("é😀cdef"), end) && !invalid(mixed(), end), "{end}");
    }
    assert!(invalid(utf8("é😀cdef"), 7));
    assert!(invalid(mixed(), 7));
    // The lists of the two segments and of the field are scanned only within the work left. The least work reads the
    // text without the list of the field: 1 more reads that too, and 3 more scan the segments and the field.
    let least = (0..100).find(|&work| warnings(mixed(), 3, work) == Ok((true, false))).unwrap();
    assert_eq!(warnings(mixed(), 7, least), Ok((true, false)));
    assert_eq!(warnings(mixed(), 7, least + 3), Ok((true, false)));
    assert_eq!(warnings(mixed(), 7, least + 4), Ok((true, true)));
}

/// Curve records of 18 bytes: x, y, a kind and a role (0 is an anchor).
fn anchors(points: &[(f64, f64)]) -> F {
    let record = |&(x, y): &(f64, f64)| [x.to_le_bytes().as_slice(), &y.to_le_bytes(), &[0, 0]].concat();
    F::Records(18, points.iter().map(record).collect())
}

#[test]
fn the_nodes_of_a_curve_are_held_to_the_callers_limit() {
    let data = F::Pos(vec![F::U8(0), F::U32(1), F::Bool(false), anchors(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)])]);
    let curve = F::Obj(tag(b"PCrv"), vec![(tag(b"Crvs"), F::Obj(tag(b"PCvD"), vec![(tag(b"Data"), data)]))]);
    let bytes = file(vec![curve], &[]);
    let shape = |max_outline_nodes| {
        let d = read(&bytes, Limits { max_outline_nodes, ..Limits::default() }).unwrap();
        (matches!(d.spreads[0].nodes[0].kind, Kind::Shape { .. }), d)
    };
    let (read, d) = shape(100);
    assert!(read && d.warnings.is_empty(), "{:?}", d.warnings);
    let (read, d) = shape(3);
    assert!(!read && warned(&d, "curves with more nodes than one outline may have"), "{:?}", d.warnings);
    // The nodes fit, and the segments made of them don't.
    let (read, d) = shape(6);
    assert!(!read && warned(&d, "compound outlines exceeding the geometry work limit"), "{:?}", d.warnings);
}

#[test]
fn the_points_of_pressure_curves_are_held_to_the_callers_limit() {
    let stroked = || {
        let black = F::Struct([0.0f32, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect());
        let pen = F::Obj(tag(b"FilS"), vec![(tag(b"Colr"), F::Obj(tag(b"RGBA"), vec![(tag(b"_col"), black)]))]);
        let pressure = F::Obj(tag(b"CrvD"), vec![(tag(b"Data"), F::Pos(vec![F::U8(0), anchors(&[(0.0, 0.5), (1.0, 0.5)])]))]);
        let line = F::Obj(tag(b"LSty"), vec![(tag(b"Wght"), F::F64(2.0))]);
        let F::Obj(class, mut fields) = rect(10.0) else { panic!("a shape") };
        fields.push((tag(b"PFil"), pen));
        fields.push((tag(b"LSty"), F::Obj(tag(b"LDsc"), vec![(tag(b"LDeL"), line), (tag(b"LDeP"), pressure)])));
        F::Obj(class, fields)
    };
    let bytes = file(vec![stroked(), stroked()], &[]);
    let points = |max_pressure_points| {
        let d = read(&bytes, Limits { max_pressure_points, ..Limits::default() }).unwrap();
        let points: Vec<Option<usize>> = all(&d.spreads[0].nodes)
            .into_iter()
            .filter_map(|n| if let Kind::Shape { strokes, .. } = &n.kind { Some(strokes[0].profile.as_ref().map(Vec::len)) } else { None })
            .collect();
        (points, warned(&d, "pressure strokes beyond the pressure points one document may hold"))
    };
    let (read, warned) = points(Limits::default().max_pressure_points);
    let one = read[0].unwrap();
    assert_eq!((read, warned), (vec![Some(one); 2], false));
    assert_eq!(points(2 * one), (vec![Some(one); 2], false));
    assert_eq!(points(2 * one - 1), (vec![Some(one), None], true));
}

#[test]
fn a_caller_can_raise_a_limit_past_its_default() {
    // One layer with a name of 1024 characters, linked a few times more than the default keeps.
    let default = Limits::default().max_layer_name_chars;
    let links = default / 1024 + 4;
    let named = F::Def(2_000_000, vec![tag(b"Grup")], vec![(tag(b"Desc"), F::Str("n".repeat(1024)))]);
    let bytes = file((0..links).map(|i| if i == 0 { named.clone() } else { F::Ref(2_000_000) }).collect(), &[]);
    let kept = |limits| {
        let d = read(&bytes, limits).unwrap();
        let names: usize = all(&d.spreads[0].nodes).iter().map(|n| n.name.len()).sum();
        (names, warned(&d, "layer names beyond the characters one document may hold"))
    };
    assert_eq!(kept(Limits::default()), (default, true));
    assert_eq!(kept(Limits { max_layer_name_chars: 2 * default, ..Limits::default() }), (links * 1024, false));
}

#[test]
fn a_long_layer_name_is_cut_without_a_document_limit_warning() {
    let d = open(vec![F::Obj(tag(b"Grup"), vec![(tag(b"Desc"), F::Str("é".repeat(1025)))])]);
    assert_eq!(d.spreads[0].nodes[0].name.chars().count(), 1024);
    assert!(!warned(&d, "layer names beyond the characters one document may hold"), "{:?}", d.warnings);
}
