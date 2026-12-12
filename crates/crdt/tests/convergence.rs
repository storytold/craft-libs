use craft_crdt::{CrdtText, CrdtTexts};
use craft_live::{DocumentId, ElementId, ReplicaId, RgaEngine, TextEngine, TextError, TextId, TextOp, Texts};

fn element(replica: u64, counter: u64) -> ElementId {
    ElementId { replica: ReplicaId(replica), counter }
}

fn insert(id: ElementId, after: Option<ElementId>, text: char) -> TextOp {
    TextOp::Insert { id, after, text }
}

#[test]
fn inserts_follow_their_parent() {
    let (a, b, c) = (element(1, 1), element(1, 2), element(1, 3));
    let mut text = CrdtText::new();
    text.apply(&insert(c, Some(b), 'c')).expect("c");
    text.apply(&insert(a, None, 'a')).expect("a");
    text.apply(&insert(b, Some(a), 'b')).expect("b");
    assert_eq!(text.text(), "abc");
}

#[test]
fn the_same_operations_in_another_order_converge() {
    let (a, b, c) = (element(1, 1), element(2, 1), element(3, 1));
    let ops = [insert(a, None, 'a'), insert(b, Some(a), 'b'), insert(c, Some(a), 'c')];
    let mut forwards = CrdtText::new();
    let mut backwards = CrdtText::new();
    for op in &ops {
        forwards.apply(op).expect("forward");
    }
    for op in ops.iter().rev() {
        backwards.apply(op).expect("backward");
    }
    assert_eq!(forwards.text(), backwards.text());
}

#[test]
fn a_resend_is_a_no_op() {
    let id = element(1, 1);
    let mut text = CrdtText::new();
    text.apply(&insert(id, None, 'x')).expect("insert");
    text.apply(&insert(id, None, 'x')).expect("resend");
    text.apply(&TextOp::Delete { id }).expect("delete");
    text.apply(&TextOp::Delete { id }).expect("delete resend");
    assert_eq!(text.len(), 2);
    assert_eq!(text.text(), "");
}

#[test]
fn a_second_insert_under_an_id_is_rejected() {
    let id = element(1, 1);
    let mut text = CrdtText::new();
    text.apply(&insert(id, None, 'x')).expect("insert");
    assert_eq!(text.apply(&insert(id, None, 'y')), Err(TextError::Invalid));
    assert_eq!(text.apply(&insert(id, Some(element(2, 1)), 'x')), Err(TextError::Invalid));
    assert_eq!(text.text(), "x");
}

#[test]
fn a_delete_that_arrives_first_still_wins() {
    let id = element(1, 1);
    let mut text = CrdtText::new();
    text.apply(&TextOp::Delete { id }).expect("delete");
    text.apply(&insert(id, None, 'x')).expect("insert");
    assert_eq!(text.text(), "");
    assert_eq!(text.len(), 2);
}

#[test]
fn concurrent_siblings_are_ordered_by_element_id() {
    let (low, high) = (element(1, 1), element(2, 1));
    let mut text = CrdtText::new();
    text.apply(&insert(high, None, 'b')).expect("high");
    text.apply(&insert(low, None, 'a')).expect("low");
    assert_eq!(text.text(), "ab");
}

#[test]
fn the_store_creates_applies_and_reads_text() {
    let store = CrdtTexts::new();
    let document = DocumentId::new("deck:file-1");
    let body = TextId::new("body:shape-1");
    assert_eq!(store.text(&document, &body), Err(TextError::Unknown));

    let empty = store.create(&document, &body).expect("create");
    assert_eq!(store.create(&document, &body).expect("create again"), empty);

    let op = insert(element(1, 1), None, 'a');
    let state = store.apply(&document, &body, &op).expect("apply");
    assert_eq!(store.text(&document, &body).expect("text"), "a");
    assert_eq!(RgaEngine.text(&state), "a");
    assert_eq!(store.state(&document, &body).expect("state"), state);

    let other = DocumentId::new("deck:file-2");
    assert_eq!(store.text(&other, &body), Err(TextError::Unknown));
    store.create(&other, &body).expect("other create");
    assert_eq!(store.text(&other, &body).expect("other text"), "");
}

#[test]
fn the_engine_renders_a_deep_chain_without_recursion() {
    let mut text = CrdtText::new();
    let mut previous = None;
    for counter in 0..100_000u64 {
        let id = element(1, counter);
        text.apply(&insert(id, previous, 'x')).expect("insert");
        previous = Some(id);
    }
    assert_eq!(text.text().len(), 100_000);
}

#[test]
fn a_long_trace_matches_the_reference_engine() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let token = RgaEngine;
    let mut reference = token.empty();
    let mut text = CrdtText::new();
    let mut authored: Vec<ElementId> = Vec::new();
    let mut counters = [0u64; 3];

    for _ in 0..240 {
        let replica = (rng.next() % 3) as usize;
        counters[replica] += 1;
        let id = element(replica as u64 + 1, counters[replica]);
        let op = if !authored.is_empty() && rng.next().is_multiple_of(4) {
            TextOp::Delete { id: authored[(rng.next() as usize) % authored.len()] }
        } else {
            let after =
                if authored.is_empty() || rng.next().is_multiple_of(3) { None } else { Some(authored[(rng.next() as usize) % authored.len()]) };
            authored.push(id);
            insert(id, after, char::from(b'a' + (rng.next() % 26) as u8))
        };
        text.apply(&op).expect("apply");
        reference = token.apply(&reference, &op);
        assert_eq!(text.text(), token.text(&reference));
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}
