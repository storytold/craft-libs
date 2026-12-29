//! Tracked changes (ODF 1.3 §5.5): the changed regions, deleted content and the insertions open
//! around the text.

use super::{Attrs, Body, FBlock, HashMap, Inline, MAX_OPEN_INSERTIONS, MAX_REGIONS, Para, RevMark, RevisionKind, get, local};

/// A `text:changed-region` read from `text:tracked-changes`.
#[derive(Default)]
pub(in crate::text) struct Region {
    pub(in crate::text) kind: Option<RevisionKind>,
    /// Sequence number: tells regions by the same author at the same time apart.
    pub(in crate::text) id: u32,
    pub(in crate::text) author: String,
    pub(in crate::text) date: String,
    /// A deletion's deleted paragraphs.
    pub(in crate::text) blocks: Vec<FBlock>,
}

impl Region {
    pub(in crate::text) fn mark(&self) -> RevMark {
        RevMark { author: self.author.trim().to_string(), date: self.date.trim().to_string(), id: Some(self.id) }
    }
}

/// Reader state saved while a deletion's content is read into its own container.
pub(in crate::text) struct DelState {
    pub(in crate::text) containers: usize,
    pub(in crate::text) tables: usize,
    pub(in crate::text) cells: usize,
    pub(in crate::text) lists_saved: usize,
    pub(in crate::text) fmt: usize,
    pub(in crate::text) lists: Vec<(Option<String>, bool)>,
    pub(in crate::text) item_used: Vec<bool>,
    /// Insertions open inside the deleted content (text inserted, then deleted).
    pub(in crate::text) ins: Vec<(String, RevMark)>,
}

/// A `text:change-start` (`start`) or `text:change-end` (attributes `a`) among the changes of
/// `kind` open (insertions, or format changes): unknown ids, other kinds' marks, ends without a
/// start and starts past [`MAX_OPEN_INSERTIONS`] are ignored.
pub(in crate::text) fn change_mark(regions: &HashMap<String, Region>, open: &mut Vec<(String, RevMark)>, kind: RevisionKind, start: bool, a: &Attrs) {
    let Some(id) = get(a, "text:change-id") else { return };
    if !start {
        if let Some(k) = open.iter().position(|(o, _)| o == id) {
            open.remove(k);
        }
        return;
    }
    if let Some(r) = regions.get(id).filter(|r| r.kind == Some(kind))
        && open.len() < MAX_OPEN_INSERTIONS
        && !open.iter().any(|(o, _)| o == id)
    {
        open.push((id.to_string(), r.mark()));
    }
}

impl Body<'_> {
    /// An element inside `text:tracked-changes`, outside deleted content.
    pub(in crate::text) fn tracked_start(&mut self, q: &str, a: &Attrs) {
        match local(q) {
            "changed-region" if self.region.is_none() && self.region_count < MAX_REGIONS => {
                // ODF 1.3 names it by `xml:id`; `text:id` is the older name, kept beside it.
                let id = get(a, "text:id").or_else(|| get(a, "xml:id")).unwrap_or_default().to_string();
                let r = Region { id: self.region_count as u32, ..Default::default() };
                self.region_count += 1;
                self.region = Some((id, r));
            }
            "insertion" | "deletion" | "format-change" if self.region.as_ref().is_some_and(|(_, r)| r.kind.is_none()) => {
                let kind = match local(q) {
                    "insertion" => RevisionKind::Insert,
                    "deletion" => RevisionKind::Delete,
                    _ => RevisionKind::Format,
                };
                if let Some((_, r)) = &mut self.region {
                    r.kind = Some(kind);
                }
                if kind == RevisionKind::Delete {
                    self.containers.push(Vec::new());
                    self.del = Some(DelState {
                        containers: self.containers.len(),
                        tables: self.tables.len(),
                        cells: self.cells.len(),
                        lists_saved: self.lists_saved.len(),
                        fmt: self.fmt.len(),
                        lists: std::mem::take(&mut self.lists),
                        item_used: std::mem::take(&mut self.item_used),
                        ins: Vec::new(),
                    });
                }
            }
            "change-info" if self.region.is_some() => self.info_at = Some(self.depth),
            _ => self.skip = 1,
        }
    }

    /// End a deletion's content: its paragraphs and tables go to the region being read.
    pub(in crate::text) fn close_deletion(&mut self) {
        if self.del.is_none() {
            return;
        }
        self.end_para();
        let Some(d) = self.del.take() else { return };
        let base = d.containers.saturating_sub(1).min(self.containers.len());
        let blocks: Vec<FBlock> = self.containers.split_off(base).into_iter().flatten().collect();
        if self.containers.is_empty() {
            self.containers.push(Vec::new());
        }
        self.tables.truncate(d.tables);
        self.cells.truncate(d.cells);
        self.cell_repeat.truncate(d.cells);
        self.cell_styled.truncate(d.cells);
        self.cell_behind.truncate(d.cells);
        self.formulas.truncate(d.cells);
        self.cell_tops.truncate(d.cells);
        self.lists_saved.truncate(d.lists_saved);
        self.fmt.truncate(d.fmt);
        self.lists = d.lists;
        self.item_used = d.item_used;
        self.frame = None;
        self.in_desc = false;
        self.para_cont = false;
        if let Some((_, r)) = &mut self.region {
            r.blocks = blocks;
        }
    }

    /// Put a deletion's content back at a `text:change` point, as deleted text. Inside a
    /// paragraph, each deleted paragraph mark splits it; between paragraphs, each deleted
    /// paragraph stands alone with its mark deleted. A table stands between them, deleted whole.
    pub(in crate::text) fn place_deletion(&mut self, mut blocks: Vec<FBlock>, mark: RevMark) {
        delete_blocks(&mut blocks, &mark);
        let append = |dst: &mut Para, src: Vec<Inline>| {
            for i in src {
                match i {
                    Inline::Text(t, f) => dst.push_text(&t, &f),
                    other => dst.inlines.push(other),
                }
            }
        };
        let Some(mut cur) = self.para.take() else {
            self.para_cont = false;
            self.deleted_blocks(blocks, &mark);
            return;
        };
        // A table that begins it stands before the rest of the host paragraph: what that has by
        // now, a bookmark apart, is a paragraph before the table.
        let text = blocks.split_off(blocks.iter().take_while(|b| matches!(b, FBlock::Table(_))).count());
        if !blocks.is_empty() {
            if !cur.inlines.iter().all(|i| matches!(i, Inline::Anchor(_))) {
                let rest = Para {
                    kind: cur.kind,
                    list: cur.list,
                    align: cur.align,
                    rtl: cur.rtl,
                    keep_next: cur.keep_next,
                    spacing: cur.spacing,
                    borders: cur.borders,
                    extra: cur.extra.clone(),
                    item: cur.item,
                    ..Default::default()
                };
                self.finish_para(std::mem::replace(&mut cur, rest));
            }
            self.deleted_blocks(blocks, &mark);
        }
        let n = text.len();
        let mut it = text.into_iter();
        let (mut first_mark_ins, mut first_mark_del) = (None, None);
        if let Some(FBlock::Para(first)) = it.next() {
            (first_mark_ins, first_mark_del) = (first.mark_ins, first.mark_del);
            append(&mut cur, first.inlines);
        }
        if n < 2 {
            self.para = Some(cur);
            return;
        }
        let mut rest = Para { kind: cur.kind, list: cur.list, align: cur.align, ..Default::default() };
        // The host paragraph now ends at the first deleted paragraph's mark.
        cur.mark_del = first_mark_del.or_else(|| Some(Box::new(mark.clone())));
        cur.mark_ins = first_mark_ins;
        self.finish_para(cur);
        for (k, b) in it.enumerate() {
            match b {
                // The last deleted paragraph runs on into the rest of the body paragraph.
                FBlock::Para(p) if k + 2 == n => {
                    rest.kind = p.kind;
                    rest.align = p.align.or(rest.align);
                    append(&mut rest, p.inlines);
                }
                b => self.deleted_blocks(vec![b], &mark),
            }
        }
        self.para = Some(rest);
    }

    /// A `text:change` (attributes `a`): the content of the deletion it names, once.
    pub(in crate::text) fn change_point(&mut self, a: &Attrs) {
        if let Some(id) = get(a, "text:change-id")
            && self.regions.get(id).is_some_and(|r| r.kind == Some(RevisionKind::Delete))
            && let Some(r) = self.regions.remove(id)
        {
            let mark = r.mark();
            self.place_deletion(r.blocks, mark);
        }
    }

    /// Deleted paragraphs, their marks deleted too, and tables of their own.
    fn deleted_blocks(&mut self, blocks: Vec<FBlock>, mark: &RevMark) {
        for b in blocks {
            match b {
                FBlock::Para(mut p) => {
                    p.mark_del.get_or_insert_with(|| Box::new(mark.clone()));
                    self.finish_para(p);
                }
                table => self.container().push(table),
            }
        }
    }

    pub(in crate::text) fn tracked_context(&mut self, q: &str, a: &Attrs) -> bool {
        if !self.in_tc {
            return false;
        }
        if self.del.is_none() {
            self.tracked_start(q, a);
            return true;
        }
        // Inside deleted content: insertions (text inserted, then deleted) nest, and deletions read
        // before (text of a table deleted later).
        if matches!(local(q), "change-start" | "change-end") {
            let regions = &self.regions;
            if let Some(d) = &mut self.del {
                change_mark(regions, &mut d.ins, RevisionKind::Insert, local(q) == "change-start", a);
            }
            return true;
        }
        if local(q) == "change" {
            self.change_point(a);
            return true;
        }
        if matches!(local(q), "tracked-changes" | "changed-region" | "insertion" | "deletion" | "format-change") {
            self.skip = 1;
            return true;
        }
        if local(q) == "change-info" && self.region.is_some() {
            self.info_at = Some(self.depth);
            return true;
        }
        false
    }
}

/// Mark the content of a deletion as deleted: its text, and its tables whole. What another
/// deletion in it deleted already stays that one's.
fn delete_blocks(blocks: &mut [FBlock], mark: &RevMark) {
    for b in blocks {
        match b {
            FBlock::Para(p) => {
                // Pictures and other objects carry no revision mark: leave them out.
                p.inlines.retain(|i| matches!(i, Inline::Text(..) | Inline::Anchor(_)));
                for i in &mut p.inlines {
                    if let Inline::Text(_, f) = i {
                        f.del.get_or_insert_with(|| mark.clone());
                    }
                }
            }
            FBlock::Table(t) => {
                t.kept = None;
                t.extra.get_or_insert_with(Default::default).del.get_or_insert_with(|| mark.clone());
                for c in t.rows.iter_mut().flatten() {
                    delete_blocks(&mut c.blocks, mark);
                }
            }
        }
    }
}
