//! Tracked insertions and deletions: the revision-mark sprms of a run's CHPX (`sprmCFRMarkIns`
//! and `sprmCFRMarkDel`, each with its author index into `SttbfRMark` and its `DTTM`)
//! ([MS-DOC] §2.6.1, §2.9.290), as model revisions.

use std::cell::RefCell;
use std::collections::HashMap;

use craft_wordmodel::props::CharProps;
use craft_wordmodel::{Revision, RevisionKind};

use crate::fib::Fib;
use crate::piece::PrmRef;
use crate::sprm;

const C_RMARK_DEL: u16 = 0x0800;
const C_RMARK_INS: u16 = 0x0801;
const C_IBST_RMARK: u16 = 0x4804;
const C_DTTM_RMARK: u16 = 0x6805;
const C_IBST_RMARK_DEL: u16 = 0x4863;
const C_DTTM_RMARK_DEL: u16 = 0x6864;
/// Property revision mark and "wall" sprms ([MS-DOC] §2.6.1–§2.6.4, §2.9.218).
pub(crate) const C_PROP_RMARK90: u16 = 0xCA57;
pub(crate) const C_PROP_RMARK: u16 = 0xCA89;
pub(crate) const C_WALL: u16 = 0x2A83;
pub(crate) const P_PROP_RMARK: u16 = 0xC63F;
pub(crate) const P_PROP_RMARK_90: u16 = 0xC66F;
pub(crate) const P_WALL: u16 = 0x2664;
pub(crate) const T_PROP_RMARK: u16 = 0xD667;
pub(crate) const T_WALL: u16 = 0x3668;
pub(crate) const S_PROP_RMARK: u16 = 0xD227;
pub(crate) const S_PROP_RMARK_90: u16 = 0xD243;
pub(crate) const S_WALL: u16 = 0x3239;
/// `fcSttbfRMark`: the revision authors.
const STTBF_RMARK: usize = 51;
/// Most distinct revisions (author, time and kind) one document gets.
const MAX_REVISIONS: usize = 100_000;
/// Longest author name kept.
const MAX_AUTHOR: usize = 255;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum RevKindKey {
    Insert,
    Delete,
    Format,
}

/// The document's revisions, made as the walk meets their marks: runs with the same author,
/// time and kind share one.
pub(crate) struct Revisions {
    authors: Vec<String>,
    list: RefCell<Vec<Revision>>,
    index: RefCell<HashMap<(RevKindKey, u16, u32), u32>>,
    /// The marks of each Prc a piece's Prm1 names, by its index (at most 32,768 of them): a Prc
    /// grpprl of up to 64 KB is scanned once, not at every run, paragraph mark and object anchor
    /// of its pieces.
    prcs: RefCell<HashMap<u16, Marks>>,
}

impl Revisions {
    /// No revision authors: a file whose revision marks are not read (Word 6.0/95, whose
    /// revision sprms differ). Marks are still never set, as none of its sprms are Word 97's.
    pub(crate) fn none() -> Self {
        Self { authors: Vec::new(), list: RefCell::default(), index: RefCell::default(), prcs: RefCell::default() }
    }

    pub(crate) fn new(table: &[u8], fib: &Fib) -> Self {
        let authors = fib
            .pair(STTBF_RMARK)
            .filter(|(_, lcb)| *lcb > 0)
            .and_then(|(fc, lcb)| crate::notes::sttb_strings_max(table, fc, lcb, MAX_AUTHOR))
            .unwrap_or_default();
        Revisions { authors, list: RefCell::new(Vec::new()), index: RefCell::new(HashMap::new()), prcs: RefCell::new(HashMap::new()) }
    }

    /// Set `props.ins` / `props.del` from the revision marks of a run: those in its CHPX
    /// `grpprl`, then those of its piece's `prm`, which apply after the CHPX's.
    pub(crate) fn mark(&self, props: &mut CharProps, grpprl: &[u8], prm: PrmRef<'_>) {
        let mut m = Marks::of(grpprl);
        match prm {
            PrmRef::Sprm0 { isprm, val } => {
                if let Some(op) = sprm::from_prm0(isprm) {
                    m.apply(op, &[val]);
                }
            }
            PrmRef::Grpprl { index, grpprl: Some(g) } => {
                let prc = *self.prcs.borrow_mut().entry(index).or_insert_with(|| Marks::of(g));
                m = m.then(prc);
            }
            PrmRef::Grpprl { grpprl: None, .. } | PrmRef::None => {}
        }
        if m.ins == Some(true) {
            props.ins = self.id(RevKindKey::Insert, m.ibst_ins.unwrap_or(0), m.dttm_ins.unwrap_or(0));
        }
        if m.del == Some(true) {
            props.del = self.id(RevKindKey::Delete, m.ibst_del.unwrap_or(0), m.dttm_del.unwrap_or(0));
        }
    }

    /// The index of a formatting revision for `ibst` and `dttm`, made on first use.
    pub(crate) fn format_id(&self, ibst: u16, dttm: u32) -> Option<u32> {
        self.id(RevKindKey::Format, ibst, dttm)
    }

    /// The index of the revision of this kind, author and time, made on first use.
    fn id(&self, kind_key: RevKindKey, ibst: u16, dttm: u32) -> Option<u32> {
        let key = (kind_key, ibst, dttm);
        if let Some(&i) = self.index.borrow().get(&key) {
            return Some(i);
        }
        let mut list = self.list.borrow_mut();
        if list.len() >= MAX_REVISIONS {
            return None;
        }
        let author = self.authors.get(usize::from(ibst)).cloned().unwrap_or_else(|| "Unknown".to_string());
        let kind = match kind_key {
            RevKindKey::Insert => RevisionKind::Insert,
            RevKindKey::Delete => RevisionKind::Delete,
            RevKindKey::Format => RevisionKind::Format,
        };
        list.push(Revision::new(kind, author, dttm_iso(dttm)));
        let i = u32::try_from(list.len() - 1).ok()?;
        self.index.borrow_mut().insert(key, i);
        Some(i)
    }

    pub(crate) fn take(self) -> Vec<Revision> {
        self.list.into_inner()
    }
}

/// Decoded state of a `*PropRMark` sprm (`PropRMarkOperand`, [MS-DOC] §2.9.218).
#[derive(Clone, Copy, Default)]
pub(crate) enum PropRMark {
    #[default]
    Unset,
    Off,
    On {
        ibst: u16,
        dttm: u32,
    },
}

impl PropRMark {
    /// Update from a `PropRMarkOperand` (`cb == 7`, `fPropRMark`, `ibst`, `dttm`).
    pub(crate) fn apply(&mut self, operand: &[u8]) {
        let Some(&cb) = operand.first() else { return };
        if cb != 7 || operand.len() < 8 {
            return;
        }
        match operand[1] {
            0 => *self = Self::Off,
            1 => {
                let ibst = u16::from_le_bytes([operand[2], operand[3]]);
                let dttm = u32::from_le_bytes([operand[4], operand[5], operand[6], operand[7]]);
                *self = Self::On { ibst, dttm };
            }
            _ => {}
        }
    }

    /// Resolve a `RevisionKind::Format` index if the mark is active.
    pub(crate) fn revision(self, revs: &Revisions) -> Option<u32> {
        match self {
            Self::On { ibst, dttm } => revs.format_id(ibst, dttm),
            Self::Unset | Self::Off => None,
        }
    }
}

/// Whether a `*Wall` sprm (`Bool8`) turns old-property preservation on.
pub(crate) fn wall_on(operand: &[u8]) -> bool {
    operand.first().copied().unwrap_or(0) != 0
}

/// The revision-mark sprms seen so far for one run, a later one replacing an earlier one; each
/// is `None` until one is seen.
#[derive(Clone, Copy, Default)]
struct Marks {
    ins: Option<bool>,
    del: Option<bool>,
    ibst_ins: Option<u16>,
    dttm_ins: Option<u32>,
    ibst_del: Option<u16>,
    dttm_del: Option<u32>,
}

impl Marks {
    /// The marks of one grpprl.
    fn of(grpprl: &[u8]) -> Self {
        let mut m = Marks::default();
        for prl in sprm::iter(grpprl) {
            #[cfg(test)]
            SCANNED.with(|n| n.set(n.get() + 1));
            m.apply(prl.op, prl.operand);
        }
        m
    }

    /// These marks with `later`'s applied after them, as if its sprms came next.
    fn then(self, later: Marks) -> Self {
        Marks {
            ins: later.ins.or(self.ins),
            del: later.del.or(self.del),
            ibst_ins: later.ibst_ins.or(self.ibst_ins),
            dttm_ins: later.dttm_ins.or(self.dttm_ins),
            ibst_del: later.ibst_del.or(self.ibst_del),
            dttm_del: later.dttm_del.or(self.dttm_del),
        }
    }

    fn apply(&mut self, op: u16, operand: &[u8]) {
        let u16v = || operand.get(..2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        let u32v = || operand.get(..4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        match op {
            C_RMARK_INS => self.ins = Some(operand.first().is_some_and(|&v| v == 1 || v == 0x81)),
            C_RMARK_DEL => self.del = Some(operand.first().is_some_and(|&v| v == 1 || v == 0x81)),
            C_IBST_RMARK => self.ibst_ins = Some(u16v()),
            C_DTTM_RMARK => self.dttm_ins = Some(u32v()),
            C_IBST_RMARK_DEL => self.ibst_del = Some(u16v()),
            C_DTTM_RMARK_DEL => self.dttm_del = Some(u32v()),
            _ => {}
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The sprms scanned for revision marks on this thread: the work a trial can bound where wall
    /// time would depend on the machine's load.
    pub(crate) static SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A `DTTM` ([MS-DOC] §2.9.75) as an ISO 8601 UTC time; empty for 0 or an impossible date.
pub(crate) fn dttm_iso(d: u32) -> String {
    if d == 0 {
        return String::new();
    }
    let minute = (d & 0x3F) as i8;
    let hour = ((d >> 6) & 0x1F) as i8;
    let day = ((d >> 11) & 0x1F) as i8;
    let month = ((d >> 16) & 0xF) as i8;
    let year = 1900 + ((d >> 20) & 0x1FF) as i16;
    if jiff::civil::DateTime::new(year, month, day, hour, minute, 0, 0).is_err() {
        return String::new();
    }
    format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:00Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revisions() -> Revisions {
        Revisions {
            authors: vec!["Ada".into(), "Grace".into()],
            list: RefCell::new(Vec::new()),
            index: RefCell::new(HashMap::new()),
            prcs: RefCell::new(HashMap::new()),
        }
    }

    fn marked(chpx: &[u8], prm: PrmRef<'_>) -> (CharProps, Vec<Revision>) {
        let r = revisions();
        let mut props = CharProps::default();
        r.mark(&mut props, chpx, prm);
        (props, r.take())
    }

    const INS: [u8; 3] = [0x01, 0x08, 1];
    const NOT_INS: [u8; 3] = [0x01, 0x08, 0];
    /// sprmCFRMarkDel on, by the author at index 1.
    const DEL_BY_GRACE: [u8; 7] = [0x00, 0x08, 1, 0x63, 0x48, 1, 0];

    /// A `DTTM` without its day of the week.
    fn dttm(year: u32, month: u32, day: u32, hour: u32, minute: u32) -> u32 {
        minute | (hour << 6) | (day << 11) | (month << 16) | ((year - 1900) << 20)
    }

    #[test]
    fn a_dttm_reads_as_utc_text() {
        for (d, iso) in [
            (dttm(1900, 1, 1, 0, 0), "1900-01-01T00:00:00Z"),
            (dttm(2000, 2, 29, 9, 5), "2000-02-29T09:05:00Z"),
            (dttm(2024, 12, 31, 23, 59), "2024-12-31T23:59:00Z"),
            // The last year the nine bits hold.
            (dttm(2411, 12, 31, 23, 59), "2411-12-31T23:59:00Z"),
            // The day of the week does not count: 5 March 2024 is a Tuesday, not a Saturday.
            (dttm(2024, 3, 5, 12, 33) | (6 << 29), "2024-03-05T12:33:00Z"),
        ] {
            assert_eq!(dttm_iso(d), iso, "{d:#x}");
        }
    }

    #[test]
    fn an_impossible_dttm_reads_as_no_date() {
        for d in [
            0,
            1,
            u32::MAX,
            dttm(1900, 2, 29, 0, 0),
            dttm(2023, 2, 29, 0, 0),
            dttm(2024, 4, 31, 0, 0),
            dttm(2024, 0, 5, 0, 0),
            dttm(2024, 13, 5, 0, 0),
            dttm(2024, 3, 0, 0, 0),
            dttm(2024, 3, 5, 24, 0),
            dttm(2024, 3, 5, 0, 60),
        ] {
            assert_eq!(dttm_iso(d), "", "{d:#x}");
        }
    }

    #[test]
    fn a_piece_prm_marks_a_run() {
        // Prm1: a grpprl from the piece table's Prc.
        let (p, revs) = marked(&[], PrmRef::Grpprl { index: 0, grpprl: Some(&DEL_BY_GRACE) });
        assert_eq!(p.del, Some(0));
        assert_eq!((revs[0].kind, revs[0].author.as_str()), (RevisionKind::Delete, "Grace"));
        // Prm0: sprmCFRMarkIns by its isprm.
        let (p, revs) = marked(&[], PrmRef::Sprm0 { isprm: 0x42, val: 1 });
        assert_eq!(p.ins, Some(0));
        assert_eq!((revs[0].kind, revs[0].author.as_str()), (RevisionKind::Insert, "Ada"));
    }

    #[test]
    fn the_piece_prm_applies_after_the_chpx() {
        let (p, _) = marked(&INS, PrmRef::Grpprl { index: 0, grpprl: Some(&NOT_INS) });
        assert_eq!(p.ins, None, "the Prm turns the CHPX's insertion off");
        let (p, _) = marked(&NOT_INS, PrmRef::Sprm0 { isprm: 0x42, val: 1 });
        assert_eq!(p.ins, Some(0));
        let (p, _) = marked(&INS, PrmRef::None);
        assert_eq!(p.ins, Some(0));
    }

    #[test]
    fn a_prcs_marks_apply_after_the_chpx_one_by_one_and_are_scanned_once() {
        let r = revisions();
        // The CHPX inserts, by Grace; the Prc only sets the time, so the author stays Grace's.
        let chpx = [INS.as_slice(), &[0x04, 0x48, 1, 0]].concat();
        let prc = [0x05u8, 0x68, 0x21, 0x2B, 0xC3, 0x07];
        let mut p = CharProps::default();
        r.mark(&mut p, &chpx, PrmRef::Grpprl { index: 3, grpprl: Some(&prc) });
        assert_eq!(p.ins, Some(0));
        // The marks of Prc 3 are kept: the same index finds them without its grpprl's bytes.
        let mut again = CharProps::default();
        r.mark(&mut again, &INS, PrmRef::Grpprl { index: 3, grpprl: Some(&[]) });
        assert_eq!(again.ins, Some(1), "Ada's insertion at the Prc's time");
        let revs = r.take();
        assert_eq!((revs[0].author.as_str(), revs[0].date.as_str()), ("Grace", "2024-03-05T12:33:00Z"));
        assert_eq!((revs[1].author.as_str(), revs[1].date.as_str()), ("Ada", "2024-03-05T12:33:00Z"));
    }

    #[test]
    fn prop_rmark_decodes_and_deduplicates_format_revisions() {
        let r = revisions();
        let mut pm = PropRMark::default();
        // cb=7, fPropRMark=1, ibst=1 ("Grace"), dttm=0x07C32B21 (2024-03-05T12:33:00Z)
        pm.apply(&[7, 1, 1, 0, 0x21, 0x2B, 0xC3, 0x07]);
        let rev0 = pm.revision(&r);
        let rev1 = pm.revision(&r);
        assert_eq!(rev0, Some(0));
        assert_eq!(rev1, Some(0));
        // Oversized cb=8 operand must not clear the active mark; valid cb=7 with fPropRMark=0 must.
        pm.apply(&[8, 0, 1, 0, 0x21, 0x2B, 0xC3, 0x07]);
        assert_eq!(pm.revision(&r), Some(0));
        pm.apply(&[7, 0, 1, 0, 0x21, 0x2B, 0xC3, 0x07]);
        assert_eq!(pm.revision(&r), None);
        let revs = r.take();
        assert_eq!(revs.len(), 1);
        assert_eq!((revs[0].kind, revs[0].author.as_str(), revs[0].date.as_str()), (RevisionKind::Format, "Grace", "2024-03-05T12:33:00Z"));
    }
}
