//! Tracked changes written (ODF 1.3 §5.5): changed regions, insertions open around the text, and
//! deleted content, paragraph marks included.

use super::{FBlock, FTable, HashMap, Inline, Para, RevMark, Writer, x};

/// One piece of a paragraph being written: an inline, the deleted mark of a paragraph joined to
/// the next one, or a deleted table after one.
pub(in crate::text) enum Item<'a> {
    Inl(&'a Inline),
    Mark(&'a Para),
    Table(&'a FTable),
}

impl Item<'_> {
    /// Its tracked insertion and deletion.
    pub(in crate::text) fn marks(&self) -> (Option<&RevMark>, Option<&RevMark>) {
        match self {
            Item::Inl(Inline::Text(_, f) | Inline::Ruby { fmt: f, .. } | Inline::Field { fmt: f, .. }) => (f.ins.as_ref(), f.del.as_ref()),
            Item::Inl(_) => (None, None),
            Item::Mark(p) => (p.mark_ins.as_deref(), p.mark_del.as_deref()),
            Item::Table(t) => (None, table_del(t)),
        }
    }

    /// What a run of content is written as: deleted content is one region whatever was
    /// inserted inside it, so only its deletion counts.
    pub(in crate::text) fn segment(&self) -> (Option<&RevMark>, Option<&RevMark>) {
        match self.marks() {
            (_, Some(del)) => (None, Some(del)),
            k => k,
        }
    }

    pub(in crate::text) fn inline(&self) -> Option<&Inline> {
        match self {
            Item::Inl(i) => Some(i),
            Item::Mark(_) | Item::Table(_) => None,
        }
    }
}

/// Close the insertion open in `st`.
pub(in crate::text) fn ins_close(st: &mut Option<(RevMark, String)>, out: &mut String) {
    if let Some((_, ct)) = st.take() {
        out.push_str(&format!("<text:change-end text:change-id=\"{ct}\"/>"));
    }
}

/// The blocks after joining at deleted marks, and each joined run's blocks by the index of the
/// paragraph that stands for it.
pub(in crate::text) type JoinedMarks = (Vec<FBlock>, HashMap<usize, Vec<FBlock>>);

/// The tracked deletion of a whole table.
fn table_del(t: &FTable) -> Option<&RevMark> {
    t.extra.as_ref()?.del.as_ref()
}

/// Whether a deletion goes on after `b`, into the next block.
fn joins_next(b: &FBlock) -> bool {
    match b {
        FBlock::Para(p) => p.mark_del.is_some(),
        FBlock::Table(t) => table_del(t).is_some(),
    }
}

/// `blocks` with each run of blocks joined at tracked deletions (ODF keeps such a deletion
/// inside one body paragraph): paragraphs with a deleted mark and deleted tables, up to the
/// paragraph after them. The first paragraph stands for the run, and the whole run is returned by
/// its index. `None` when nothing is joined. A deleted mark or table with no paragraph after it
/// (before another table, at the end) is written as a plain one.
pub(in crate::text) fn join_deleted_marks(blocks: &[FBlock]) -> Option<JoinedMarks> {
    if !blocks.iter().any(joins_next) {
        return None;
    }
    let mut out = Vec::with_capacity(blocks.len());
    let mut chains = HashMap::new();
    let mut rest = blocks;
    while !rest.is_empty() {
        // As far as each block is joined to the next one, and that is a paragraph or a deleted table.
        let joined = rest.windows(2).take_while(|w| matches!(w, [a, b] if joins_next(a) && (matches!(b, FBlock::Para(_)) || joins_next(b)))).count();
        let run = rest.get(..=joined).unwrap_or(rest);
        // It ends with a paragraph, which the text after the deletion goes on in.
        let n = run.iter().rposition(|b| matches!(b, FBlock::Para(_))).map_or(run.len(), |k| k + 1);
        let (run, after) = rest.split_at_checked(n).unwrap_or((rest, &[]));
        match run.iter().find(|b| matches!(b, FBlock::Para(_))) {
            Some(para) if run.len() > 1 => {
                chains.insert(out.len(), run.to_vec());
                out.push(para.clone());
            }
            _ => out.extend(run.iter().cloned()),
        }
        rest = after;
    }
    Some((out, chains))
}

/// A deleted table as the deletion's region holds it, its own text not deleted again. What someone
/// else deleted in it, or at another time, stays a deletion of its own.
fn undeleted(t: &FTable) -> FTable {
    let same = |m: &RevMark, by: &RevMark| (&m.author, &m.date) == (&by.author, &by.date);
    fn text(blocks: &mut [FBlock], by: &dyn Fn(&RevMark) -> bool) {
        for b in blocks {
            match b {
                FBlock::Para(p) => {
                    p.mark_del.take_if(|m| by(m));
                    for i in &mut p.inlines {
                        if let Inline::Text(_, f) | Inline::Ruby { fmt: f, .. } | Inline::Field { fmt: f, .. } = i {
                            f.del.take_if(|m| by(m));
                        }
                    }
                }
                FBlock::Table(t) => table(t, by),
            }
        }
    }
    fn table(t: &mut FTable, by: &dyn Fn(&RevMark) -> bool) {
        t.kept = None;
        if let Some(x) = &mut t.extra {
            x.del.take_if(|m| by(m));
        }
        t.rows.iter_mut().flatten().for_each(|c| text(&mut c.blocks, by));
    }
    let mut t = t.clone();
    if let Some(by) = table_del(&t).cloned() {
        table(&mut t, &|m| same(m, &by));
    }
    t
}

/// Now, as an `xsd:dateTime` (UTC).
pub(in crate::text) fn now_iso() -> String {
    let t = now_unix();
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // Reuse the crate's 400-year-cycle converter (chrono within a cycle, cycles carried in the
    // year) so a clock past chrono's range keeps the proleptic Gregorian date the old hand-rolled
    // code gave, never the epoch. `{y:04}` rather than `%Y`, which writes a `+` before year 10000.
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs / 60 % 60, secs % 60)
}

/// Days since 1970-01-01 to a proleptic Gregorian (year, month, day), exact for any day: chrono
/// converts the day within its 400-year cycle (146,097 days) and whole cycles go back into the
/// year. 1970-01-01 is `num_days_from_ce` 719,163.
fn civil(z: i64) -> (i64, i64, i64) {
    use chrono::Datelike;
    let (cycles, rest) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    match i32::try_from(rest + 719_163).ok().and_then(chrono::NaiveDate::from_num_days_from_ce_opt) {
        Some(d) => {
            let y = i128::from(d.year()) + i128::from(cycles) * 400;
            (i64::try_from(y).unwrap_or(if y < 0 { i64::MIN } else { i64::MAX }), i64::from(d.month()), i64::from(d.day()))
        }
        // `rest + 719_163` is always a valid CE day.
        None => (1970, 1, 1),
    }
}

#[cfg(test)]
#[test]
fn civil_is_exact_beyond_chronos_range() {
    assert_eq!(civil(0), (1970, 1, 1));
    assert_eq!(civil(95_026_602), (262_144, 1, 1));
    assert_eq!(civil(99_000_000), (273_022, 10, 18));
    assert_eq!(civil(-96_465_964), (-262_145, 3, 1));
    assert_eq!(civil(-99_000_000), (-269_083, 3, 17));
    let _ = (civil(i64::MAX), civil(i64::MIN));
}

/// Seconds since the Unix epoch: the system clock, or the browser's on the web.
pub(in crate::text) fn now_unix() -> i64 {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok()).unwrap_or(0)
    }
    // `SystemTime::now()` panics on wasm32-unknown-unknown, so ask the browser's clock.
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        let ms = js_sys::Date::now();
        if ms.is_finite() && ms > 0.0 { (ms / 1000.0) as i64 } else { 0 }
    }
}

impl Writer {
    /// A new `text:changed-region` of `kind` by `m` with `body` after its change info; its id.
    pub(in crate::text) fn region(&mut self, kind: &str, m: &RevMark, body: &str) -> String {
        // (With the writer's prefix: a file's own regions, written as read, keep their ids.)
        let id = format!("{}ct{}", self.prefix, self.regions.len() + 1);
        // `dc:date` is required: a change without a date is dated now.
        let date = if m.date.trim().is_empty() { now_iso() } else { m.date.clone() };
        self.regions.push(format!(
            "<text:changed-region xml:id=\"{id}\" text:id=\"{id}\"><text:{kind}><office:change-info><dc:creator>{}</dc:creator><dc:date>{}</dc:date></office:change-info>{body}</text:{kind}></text:changed-region>",
            x(&m.author),
            x(&date)
        ));
        id
    }

    /// Make `m` the insertion open in `st` (closing another one first).
    pub(in crate::text) fn ins_open(&mut self, st: &mut Option<(RevMark, String)>, m: &RevMark, out: &mut String) {
        if st.as_ref().is_some_and(|(o, _)| o == m) {
            return;
        }
        ins_close(st, out);
        let ct = self.region("insertion", m, "");
        out.push_str(&format!("<text:change-start text:change-id=\"{ct}\"/>"));
        *st = Some((m.clone(), ct));
    }

    pub(in crate::text) fn open_ins(&mut self, m: &RevMark, out: &mut String) {
        let mut st = self.open_ins.take();
        self.ins_open(&mut st, m, out);
        self.open_ins = st;
    }

    pub(in crate::text) fn close_ins(&mut self, out: &mut String) {
        ins_close(&mut self.open_ins, out);
    }

    /// Inlines with their insertions as change ranges kept in `st`.
    pub(in crate::text) fn ins_inlines(&mut self, items: &[Item<'_>], st: &mut Option<(RevMark, String)>, out: &mut String) {
        let mut k = 0;
        while k < items.len() {
            let ins = items.get(k).and_then(|i| i.marks().0);
            let mut j = k + 1;
            while j < items.len() && items.get(j).and_then(|i| i.marks().0) == ins {
                j += 1;
            }
            match ins {
                Some(m) => self.ins_open(st, m, out),
                None => ins_close(st, out),
            }
            let seg: Vec<Inline> = items.get(k..j).unwrap_or(&[]).iter().filter_map(|i| i.inline().cloned()).collect();
            self.plain_inlines(&seg, out);
            k = j;
        }
    }

    /// Deleted content: a region holding it (one paragraph per deleted paragraph mark plus
    /// one, with the deleted tables between them; text inserted before it was deleted as change ranges inside) and a `text:change`
    /// point in the body.
    pub(in crate::text) fn deletion(&mut self, seg: &[Item<'_>], m: &RevMark, out: &mut String) {
        let mut body = String::new();
        let mut st: Option<(RevMark, String)> = None;
        let mut start = 0;
        let mut first = true;
        loop {
            while let Some(Item::Table(t)) = seg.get(start) {
                self.deleted_table(t, &mut body);
                start += 1;
            }
            let end = seg.iter().skip(start).position(|i| matches!(i, Item::Mark(_))).map(|e| start + e);
            if !first {
                self.part += 1;
            }
            first = false;
            let style = self.chain.get(self.part).cloned().unwrap_or_else(|| self.cur_style.clone());
            body.push_str(&format!("<text:p text:style-name=\"{style}\">"));
            self.ins_inlines(seg.get(start..end.unwrap_or(seg.len())).unwrap_or(&[]), &mut st, &mut body);
            // A deleted paragraph mark that had been inserted: the range runs on past it.
            match end.and_then(|e| seg.get(e)).and_then(|i| i.marks().0) {
                Some(ins) => self.ins_open(&mut st, ins, &mut body),
                None => ins_close(&mut st, &mut body),
            }
            body.push_str("</text:p>");
            match end {
                Some(e) => start = e + 1,
                None => break,
            }
        }
        let ct = self.region("deletion", m, &body);
        out.push_str(&format!("<text:change text:change-id=\"{ct}\"/>"));
    }

    /// A deleted table, in the region of its deletion.
    fn deleted_table(&mut self, t: &FTable, body: &mut String) {
        // The paragraph being written, and the insertion open in it, go on after the table.
        let saved = (std::mem::take(&mut self.cur_style), std::mem::take(&mut self.chain), self.part, self.note_parent.take(), self.open_ins.take());
        self.table(&undeleted(t), body, 1);
        self.close_ins(body);
        (self.cur_style, self.chain, self.part, self.note_parent, self.open_ins) = saved;
    }

    /// Paragraph content, with tracked insertions as change ranges and deletions as change points.
    pub(in crate::text) fn items(&mut self, items: &[Item<'_>], out: &mut String) {
        let mut k = 0;
        while k < items.len() {
            let key = items.get(k).map(Item::segment).unwrap_or_default();
            let mut j = k + 1;
            while j < items.len() && items.get(j).map(Item::segment).unwrap_or_default() == key {
                j += 1;
            }
            let seg = items.get(k..j).unwrap_or(&[]);
            match key {
                (_, Some(del)) => self.deletion(seg, del, out),
                (Some(ins), None) => {
                    self.open_ins(ins, out);
                    let inl: Vec<Inline> = seg.iter().filter_map(|i| i.inline().cloned()).collect();
                    self.plain_inlines(&inl, out);
                }
                (None, None) => {
                    self.close_ins(out);
                    let inl: Vec<Inline> = seg.iter().filter_map(|i| i.inline().cloned()).collect();
                    self.plain_inlines(&inl, out);
                }
            }
            k = j;
        }
    }
}
