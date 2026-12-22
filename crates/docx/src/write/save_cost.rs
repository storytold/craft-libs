//! What saving a document with many comments or many content controls costs, counted in the
//! steps the writer takes rather than timed.
//!
//! Each test saves two documents of the same shape, the bigger one a fixed number of times the
//! size of the smaller one. The step counts grow by about that factor for linear or `n log n`
//! work and by its square for quadratic work. The tests require non-zero counts for each path
//! the fixture exercises.

use std::cell::Cell;
use std::thread::LocalKey;

use craft_wordmodel::control::{ContentControl, ControlKind};
use craft_wordmodel::para::InlineObject;
use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Comment, Document, Paragraph, Part, PartKind, para_block};

thread_local! {
    /// Comments compared on this thread while finding a comment's paragraph id (its own or its
    /// parent's) for `commentsExtended.xml`.
    pub(super) static PARA_ID_STEPS: Cell<usize> = const { Cell::new(0) };
    /// Counts lookups in the set of durable IDs already assigned to comments on this thread.
    pub(super) static DURABLE_ID_USED_STEPS: Cell<usize> = const { Cell::new(0) };
    /// Counts lookups on this thread in the set of durable IDs read from the file.
    pub(super) static DURABLE_ID_RESERVED_STEPS: Cell<usize> = const { Cell::new(0) };
    /// Lookups of a paragraph's inline marker bucket on this thread.
    pub(super) static INLINE_BUCKET_STEPS: Cell<usize> = const { Cell::new(0) };
    /// Counts control ranges visited on this thread while building the per-block clash tables.
    pub(super) static CLASH_TABLE_BUILD_STEPS: Cell<usize> = const { Cell::new(0) };
    /// Counts candidate lookups on this thread in the per-block clash tables.
    pub(super) static CLASH_CANDIDATE_STEPS: Cell<usize> = const { Cell::new(0) };
}

type Counter = &'static LocalKey<Cell<usize>>;

/// Adds one to a step counter.
pub(super) fn step(counter: Counter) {
    counter.with(|n| n.set(n.get() + 1));
}

/// The steps each of `counters` records while `doc` is saved.
fn steps<const N: usize>(counters: [Counter; N], doc: &Document) -> [usize; N] {
    for c in counters {
        c.with(|n| n.set(0));
    }
    super::write(doc).expect("write");
    counters.map(|c| c.with(|n| n.get()))
}

/// `n` comments, each with a paragraph, every one but the last a reply to the next one. With
/// `imported_every` set, every comment whose index it divides gets a durable id, as one read from
/// a file has.
fn comments(n: u32, imported_every: Option<u32>) -> Document {
    let mut d = Document::from_text("Original comment save fixture.");
    for i in 0..n {
        // Sparse IDs and replies to a later comment also exercise paragraph-ID lookup order.
        let id = i * 3 + 7;
        let imported = imported_every.is_some_and(|stride| i.is_multiple_of(stride));
        d.parts.insert(id, Part { kind: PartKind::Comment, blocks: vec![para_block(Paragraph::new())], ..Default::default() });
        d.comments.insert(
            id,
            Comment { part: id, parent: (i + 1 < n).then_some(id + 3), durable_id: imported.then(|| format!("{:08X}", i + 1)), ..Default::default() },
        );
    }
    d
}

/// Saving eight times the comments takes about eight times the ID lookups (binary searches add
/// a log factor), not sixty-four times: no emitted ID searches every comment.
#[test]
fn many_comments_save_without_quadratic_id_searches() {
    for (fixture, imported_every) in [("imported", Some(1)), ("generated", None), ("mixed", Some(2))] {
        let counters = [&PARA_ID_STEPS, &DURABLE_ID_USED_STEPS, &DURABLE_ID_RESERVED_STEPS];
        let small = steps(counters, &comments(1_000, imported_every));
        let big = steps(counters, &comments(8_000, imported_every));
        let expected_lookups = [("paragraph-ID", true), ("used durable-ID", true), ("reserved durable-ID", imported_every != Some(1))];
        for ((what, expected), (s, b)) in expected_lookups.into_iter().zip(small.into_iter().zip(big)) {
            eprintln!("{fixture} comments: {s} -> {b} {what} lookups");
            if !expected {
                assert_eq!((s, b), (0, 0), "{fixture} comments: expected zero {what} lookups at both sizes");
                continue;
            }
            assert!(s > 0 && b > 0, "{fixture} comments: expected non-zero {what} lookups at both sizes");
            assert!(b < 16 * s, "{fixture} comments: 8x comments took {b} {what} lookups against {s}: repeated ID searches");
        }
    }
}

/// One paragraph per control, the control inline in it.
fn inline_controls(n: usize) -> Document {
    let mut doc = Document::new();
    doc.body.clear();
    let props = CharProps::default();
    for _ in 0..n {
        let mut p = Paragraph::with_text("value: ", props.clone());
        let off = p.len();
        p.insert_object(off, InlineObject::ControlStart { control: Box::new(ContentControl::new(ControlKind::RichText)) }, &props)
            .expect("insert the start marker");
        let off = p.len();
        p.insert_object(off, InlineObject::ControlEnd, &props).expect("insert the end marker");
        doc.body.push(para_block(p));
    }
    doc
}

/// Two paragraphs per control, the control written around both of them.
fn block_controls(n: usize) -> Document {
    let mut doc = Document::new();
    doc.body.clear();
    let props = CharProps::default();
    for _ in 0..n {
        let mut open = Paragraph::new();
        let off = open.len();
        open.insert_object(off, InlineObject::ControlStart { control: Box::new(ContentControl::new(ControlKind::RichText)) }, &props)
            .expect("insert the start marker");
        doc.body.push(para_block(open));
        let mut close = Paragraph::with_text("value", props.clone());
        let off = close.len();
        close.insert_object(off, InlineObject::ControlEnd, &props).expect("insert the end marker");
        doc.body.push(para_block(close));
    }
    doc
}

/// A document with many inline content controls saves in lookups linear in the controls: the
/// writer looked for each paragraph's markers in the whole set of markers, once per paragraph
/// (#13).
#[test]
fn a_document_with_many_inline_content_controls_saves_in_linear_steps() {
    let [small] = steps([&INLINE_BUCKET_STEPS], &inline_controls(2_000));
    let [big] = steps([&INLINE_BUCKET_STEPS], &inline_controls(2_000 * 4));
    eprintln!("inline controls: {small} -> {big} bucket lookups");
    assert!(small > 0, "the bucket lookups are counted");
    assert!(big < 8 * small, "four times the controls took {big} bucket lookups against {small}: not linear");
}

/// The clash table build and candidate lookups each grow linearly with the number of block
/// content controls.
#[test]
fn a_document_with_many_block_content_controls_saves_in_linear_steps() {
    let counters = [&CLASH_TABLE_BUILD_STEPS, &CLASH_CANDIDATE_STEPS];
    let small = steps(counters, &block_controls(2_000));
    let big = steps(counters, &block_controls(2_000 * 4));
    for (what, (s, b)) in ["clash table build steps", "clash candidate lookups"].into_iter().zip(small.into_iter().zip(big)) {
        eprintln!("block controls: {s} -> {b} {what}");
        assert!(s > 0 && b > 0, "block controls: expected non-zero {what} at both sizes");
        assert!(b < 8 * s, "block controls: 4x controls took {b} {what} against {s}, exceeding the linear growth bound");
    }
}
