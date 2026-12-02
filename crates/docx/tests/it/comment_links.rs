//! A comment keeps its resolved state and its place in a thread whatever its body holds.

use std::sync::Arc;

use craft_wordmodel::{Block, Blocks, CharProps, Comment, Document, Paragraph, Part, PartKind, Table, para_block};

fn text(s: &str) -> Arc<Block> {
    para_block(Paragraph::with_text(s, CharProps::default()))
}

fn table() -> Arc<Block> {
    Arc::new(Block::Table(Table::new(1, 1, 100.0)))
}

/// A chain of resolved comments, each a reply to the one before.
fn thread(bodies: Vec<Blocks>) -> Document {
    let mut d = Document::from_text("Commented text.");
    for (id, blocks) in bodies.into_iter().enumerate() {
        let id = id as u32;
        let part = id + 100;
        d.parts.insert(part, Part { kind: PartKind::Comment, blocks, ..Default::default() });
        d.comments.insert(id, Comment { part, parent: id.checked_sub(1), resolved: true, ..Default::default() });
    }
    d
}

/// Each comment's resolved state and the comment it replies to, in order.
fn links(d: &Document) -> Vec<(bool, Option<usize>)> {
    let ids: Vec<u32> = d.comments.keys().copied().collect();
    d.comments.values().map(|c| (c.resolved, c.parent.and_then(|p| ids.iter().position(|i| *i == p)))).collect()
}

#[test]
fn comments_without_a_last_paragraph_keep_their_links() {
    let mut doc = thread(vec![vec![text("plain")], vec![], vec![table()], vec![text("before"), table()], vec![text("last")]]);
    let before = links(&doc);
    assert!(before.iter().all(|(resolved, _)| *resolved) && before.iter().skip(1).all(|(_, parent)| parent.is_some()));
    for save in 1..=2 {
        doc = craft_docx::read(&craft_docx::write(&doc).unwrap()).unwrap();
        assert_eq!(links(&doc), before, "after save {save}");
    }
}
