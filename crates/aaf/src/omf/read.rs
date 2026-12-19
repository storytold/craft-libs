//! OMF 2.0 objects (Bento) → composition model.

use std::collections::{HashMap, HashSet};

use craft_timeline::{FrameRate, Tick};

use super::bento::{Container, resolve_key};
use crate::model::{CClip, CItem, CKind, CTrack, CTransition, Composition, Document, Gain, Source, units_to_ticks};
use crate::{Error, Report, Result};

type Uid = [u8; 12];

const MAX_REFERENCE_VISITS: usize = 65_536;

// Dense automation can expand one stored point list many times. Keep that work
// separate from discovery, with one allowance shared by all compositions.
const MAX_EXPANSION_VISITS: usize = 1_048_576;
const DISCOVERY_LIMIT: &str = "reference discovery budget exceeded (65,536 visits)";
const EXPANSION_LIMIT: &str = "composition/automation expansion budget exceeded (1,048,576 visits)";
const MAX_SEGMENT_DEPTH: usize = 32;

fn traversal_error(message: &str, object: impl std::fmt::Display) -> Error {
    Error::Parse { format: "OMF", message: format!("{message} at object {object}") }
}

fn ref_keys(value: &[u8]) -> impl ExactSizeIterator<Item = &[u8; 4]> {
    let count = value.get(..2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize).unwrap_or(0);
    value.get(2..).unwrap_or_default().as_chunks::<4>().0.iter().take(count)
}

// Only recovery mode can treat an unreadable property as absent or fall
// back to interpreting a reference key as the object ID.
fn reference_data<T: Default>(value: std::result::Result<T, String>, strict: bool, object: u32, property: &str) -> Result<T> {
    match value {
        Ok(value) => Ok(value),
        Err(reason) if strict => Err(traversal_error(&format!("cannot decode {property}: {reason}"), object)),
        Err(_) => Ok(T::default()),
    }
}

fn refs(c: &Container<'_>, o: u32, p: &str, strict: bool, budget: Option<(&mut usize, &str)>) -> Result<Vec<u32>> {
    let Some(v) = reference_data(c.try_get(o, p), strict, o, p)? else { return Ok(Vec::new()) };
    let keys = ref_keys(&v);
    // Resolving one key can scan a whole Bento table. Reserve every complete
    // entry before resolving any key, even for lists with a first-match lookup.
    // A nested list must not spend work already reserved for its siblings.
    if let Some((remaining, reason)) = budget {
        *remaining = remaining.checked_sub(keys.len()).ok_or_else(|| traversal_error(reason, o))?;
    }
    if keys.len() == 0 {
        return Ok(Vec::new());
    }
    let table = reference_data(c.reference_table(o), strict, o, "reference table")?;
    Ok(keys.map(|key| resolve_key(&table, u32::from_be_bytes(*key))).collect())
}

fn check_path(seg: u32, path: &[u32]) -> Result<()> {
    if path.contains(&seg) {
        return Err(traversal_error("cycle in segment references", seg));
    }
    if path.len() > MAX_SEGMENT_DEPTH {
        return Err(traversal_error("segment nesting exceeds depth limit (32 edges)", seg));
    }
    Ok(())
}

/// A source-clip search stopped at its work limit.
#[derive(Clone, Copy)]
struct SearchLimit;

#[derive(Clone, Copy)]
struct ClipSearch {
    result: std::result::Result<Option<u32>, SearchLimit>,
    /// Cached searches still count their logical work in strict mode.
    expansion_cost: usize,
}

struct R<'a, 'b> {
    c: &'b Container<'a>,
    report: &'b mut Report,
    /// big-endian values ("MM"); "II" files are little-endian
    be: bool,
    mobs: HashMap<Uid, u32>,
    media: HashMap<Uid, Vec<u8>>,
    doc: Document,
    sources: HashMap<(Uid, u32, String), usize>,
    /// Strict import fails on incomplete traversal. The default reader recovers with gaps.
    strict: bool,
    /// Component visits left for [`R::segment`] over the whole document.
    budget: usize,
    /// Outcome of the source-clip search under each segment: deterministic, so it is made once.
    clip_search: HashMap<u32, ClipSearch>,
    /// Visits and queued references left for source-clip searches over the whole document:
    /// distinct roots over one shared graph would otherwise each search it in full.
    search_budget: usize,
}

/// Components one document may expand into timeline items; a small file can reference the same
/// sequence from many places and would otherwise multiply without bound.
const MAX_COMPONENT_VISITS: usize = 1_000_000;

/// Reported when the shared component budget runs out.
const BUDGET_WARNING: &str = "OMF composition is too large to import completely (the remaining components are dropped)";
/// Most visited components, and most queued references, one source-clip search may spend.
const MAX_CLIP_SEARCH_VISITS: usize = 100_000;
const MAX_CLIP_SEARCH_PENDING: usize = 1_000_000;
/// Work all source-clip searches in one document may spend together.
const MAX_DOCUMENT_SEARCH_WORK: usize = 2_000_000;

pub(crate) fn read(bytes: &[u8], report: &mut Report) -> Result<Document> {
    read_with_budget(bytes, report, MAX_COMPONENT_VISITS, false)
}

pub(super) fn read_strict(bytes: &[u8], report: &mut Report) -> Result<Document> {
    read_with_budget(bytes, report, MAX_EXPANSION_VISITS, true)
}

fn read_with_budget(bytes: &[u8], report: &mut Report, budget: usize, strict: bool) -> Result<Document> {
    let perr = |m: String| Error::Parse { format: "OMF", message: m };
    let c = Container::open(bytes).map_err(perr)?;
    let class_of = |o: u32| c.get(o, "OMFI:OOBJ:ObjClass").and_then(|v| v.get(..4).map(|b| [b[0], b[1], b[2], b[3]]));
    let head = c.objects.keys().copied().find(|&o| class_of(o) == Some(*b"HEAD")).ok_or_else(|| perr("no OMF header object".into()))?;
    let be = c.get(head, "OMFI:HEAD:ByteOrder").is_none_or(|v| v.first() != Some(&0x49));
    let mut r = R {
        c: &c,
        report,
        be,
        mobs: HashMap::new(),
        media: HashMap::new(),
        doc: Document::default(),
        sources: HashMap::new(),
        strict,
        budget,
        clip_search: HashMap::new(),
        search_budget: MAX_DOCUMENT_SEARCH_WORK,
    };
    let mob_list = refs(&c, head, "OMFI:HEAD:Mobs", strict, None)?;
    let mob_list = if mob_list.is_empty() {
        c.objects.keys().copied().filter(|&o| matches!(class_of(o).as_ref(), Some(b"CMOB" | b"MMOB" | b"SMOB"))).collect()
    } else {
        mob_list
    };
    for &m in &mob_list {
        if let Some(id) = r.uid(m, "OMFI:MOBJ:MobID") {
            r.mobs.insert(id, m);
        }
    }
    let md = refs(&c, head, "OMFI:HEAD:MediaData", strict, None)?;
    let md =
        if md.is_empty() { c.objects.keys().copied().filter(|&o| matches!(class_of(o).as_ref(), Some(b"WAVE" | b"AIFC"))).collect() } else { md };
    for m in md {
        let Some(id) = r.uid(m, "OMFI:MDAT:MobID") else { continue };
        if let Some(d) = c.get(m, "OMFI:WAVE:Data") {
            r.media.insert(id, d);
        } else if let Some(d) = c.get(m, "OMFI:AIFC:Data") {
            r.media.insert(id, d);
        }
    }
    let cmobs: Vec<u32> = mob_list.iter().copied().filter(|&m| class_of(m) == Some(*b"CMOB")).collect();
    let mut referenced = HashSet::new();
    let mut visited = HashSet::new();
    let mut remaining = MAX_REFERENCE_VISITS;
    for &m in &cmobs {
        r.collect_refs(m, &mut referenced, &mut visited, &mut remaining, 0)?;
    }
    // The set is for membership only. Both the explicit primary list and the
    // fallback below must retain file order and repeated compositions.
    let composition_ids: HashSet<_> = cmobs.iter().copied().collect();
    let primary: Vec<u32> = refs(&c, head, "OMFI:HEAD:PrimaryMobs", strict, None)?.into_iter().filter(|m| composition_ids.contains(m)).collect();
    let top: Vec<u32> = if !primary.is_empty() {
        primary
    } else {
        cmobs.iter().copied().filter(|m| r.uid(*m, "OMFI:MOBJ:MobID").is_none_or(|id| !referenced.contains(&id))).collect()
    };
    for m in top {
        // every composition spends from the budget too: a list of up to 65,535 repeated entries must not yield that many
        if !strict && r.budget == 0 && !r.doc.compositions.is_empty() {
            r.report.warn(BUDGET_WARNING);
            break;
        }
        let comp = r.composition(m)?;
        r.doc.compositions.push(comp);
        if !strict {
            r.budget = r.budget.saturating_sub(1);
        }
    }
    if r.doc.compositions.is_empty() {
        return Err(Error::Empty);
    }
    Ok(r.doc)
}

impl R<'_, '_> {
    fn class(&self, o: u32) -> [u8; 4] {
        self.c.get(o, "OMFI:OOBJ:ObjClass").and_then(|v| v.get(..4).map(|b| [b[0], b[1], b[2], b[3]])).unwrap_or(*b"????")
    }
    fn u32_of(&self, b: &[u8]) -> Option<u32> {
        let a: [u8; 4] = b.get(..4)?.try_into().ok()?;
        Some(if self.be { u32::from_be_bytes(a) } else { u32::from_le_bytes(a) })
    }
    fn i32(&self, o: u32, p: &str) -> Option<i64> {
        self.c.get(o, p).and_then(|v| self.u32_of(&v)).map(|x| x as i32 as i64)
    }
    fn u32(&self, o: u32, p: &str) -> Option<u32> {
        self.c.get(o, p).and_then(|v| self.u32_of(&v))
    }
    fn u16(&self, o: u32, p: &str) -> Option<u16> {
        let v = self.c.get(o, p)?;
        let a: [u8; 2] = v.get(..2)?.try_into().ok()?;
        Some(if self.be { u16::from_be_bytes(a) } else { u16::from_le_bytes(a) })
    }
    fn rational(&self, o: u32, p: &str) -> Option<(i64, i64)> {
        let v = self.c.get(o, p)?;
        self.rational_of(&v)
    }
    fn rational_of(&self, v: &[u8]) -> Option<(i64, i64)> {
        Some((self.u32_of(v)? as i32 as i64, self.u32_of(v.get(4..)?)? as i32 as i64))
    }
    fn string(&self, o: u32, p: &str) -> Option<String> {
        self.c.get(o, p).map(|v| String::from_utf8_lossy(&v).trim_end_matches('\0').to_string())
    }
    fn uid(&self, o: u32, p: &str) -> Option<Uid> {
        self.c.get(o, p).and_then(|v| v.get(..12).and_then(|b| b.try_into().ok()))
    }
    fn r#ref(&self, o: u32, p: &str) -> Result<Option<u32>> {
        let Some(v) = reference_data(self.c.try_get(o, p), self.strict, o, p)? else { return Ok(None) };
        let Some(&key) = v.first_chunk::<4>() else { return Ok(None) };
        let table = reference_data(self.c.reference_table(o), self.strict, o, "reference table")?;
        Ok(Some(resolve_key(&table, u32::from_be_bytes(key))))
    }

    fn expansion_refs(&mut self, o: u32, p: &str) -> Result<Vec<u32>> {
        refs(self.c, o, p, self.strict, self.strict.then_some((&mut self.budget, EXPANSION_LIMIT)))
    }

    fn visit(&mut self, object: u32) -> Result<()> {
        self.budget = self.budget.checked_sub(1).ok_or_else(|| traversal_error(EXPANSION_LIMIT, object))?;
        Ok(())
    }

    fn data_kind(&self, o: u32) -> Result<String> {
        Ok(self.r#ref(o, "OMFI:CPNT:DataKind")?.and_then(|d| self.string(d, "OMFI:DDEF:DataKindID")).unwrap_or_default())
    }
    fn len(&self, o: u32) -> i64 {
        self.i32(o, "OMFI:CPNT:Length").unwrap_or(0).max(0)
    }

    fn collect_refs(&self, o: u32, out: &mut HashSet<Uid>, visited: &mut HashSet<u32>, remaining: &mut usize, depth: usize) -> Result<()> {
        if self.strict {
            // A repeated edge is work even when its target has already been discovered.
            *remaining = remaining.checked_sub(1).ok_or_else(|| traversal_error(DISCOVERY_LIMIT, o))?;
        }
        self.discover(o, out, visited, remaining, depth)
    }

    // Roots and single references pay in collect_refs, list children in refs.
    fn discover(&self, o: u32, out: &mut HashSet<Uid>, visited: &mut HashSet<u32>, remaining: &mut usize, depth: usize) -> Result<()> {
        if self.strict {
            if depth > 64 {
                return Err(traversal_error("reference nesting exceeds depth limit (64 edges)", o));
            }
            if !visited.insert(o) {
                return Ok(());
            }
        } else {
            if depth > 64 || *remaining == 0 || !visited.insert(o) {
                return Ok(());
            }
            *remaining -= 1;
        }
        if self.class(o) == *b"SCLP"
            && let Some(id) = self.uid(o, "OMFI:SCLP:SourceID")
        {
            out.insert(id);
        }
        for p in ["OMFI:MOBJ:Slots", "OMFI:SEQU:Components", "OMFI:EFFE:EffectSlots"] {
            for c in refs(self.c, o, p, self.strict, self.strict.then_some((remaining, DISCOVERY_LIMIT)))? {
                self.discover(c, out, visited, remaining, depth + 1)?;
            }
        }
        for p in ["OMFI:MSLT:Segment", "OMFI:ESLT:ArgValue"] {
            if let Some(c) = self.r#ref(o, p)? {
                self.collect_refs(c, out, visited, remaining, depth + 1)?;
            }
        }
        Ok(())
    }

    fn composition(&mut self, m: u32) -> Result<Composition> {
        if self.strict {
            self.visit(m)?;
        }
        let name = self.string(m, "OMFI:MOBJ:Name").unwrap_or_else(|| "Sequence".into());
        let mut comp = Composition {
            name,
            aaf_mob_id: None,
            rate: FrameRate::FPS_25,
            sample_rate: 48_000,
            width: 1920,
            height: 1080,
            start_tc: 0,
            drop: false,
            tracks: Vec::new(),
            markers: Vec::new(),
        };
        let slots = self.expansion_refs(m, "OMFI:MOBJ:Slots")?;
        let mut na = 0;
        for s in slots {
            if !self.strict {
                if self.budget == 0 {
                    self.report.warn(BUDGET_WARNING);
                    break;
                }
                // Skipped slots still cost work on every repeated composition.
                self.budget -= 1;
            }
            let Some(seg) = self.r#ref(s, "OMFI:MSLT:Segment")? else { continue };
            let rate = self.rational(s, "OMFI:MSLT:EditRate").filter(|r| r.0 > 0 && r.1 > 0).unwrap_or((25, 1));
            let kind = self.data_kind(seg)?;
            if self.class(seg) == *b"TCCP" || kind == "omfi:data:Timecode" {
                comp.rate = FrameRate::new(rate.0, rate.1);
                if self.class(seg) == *b"TCCP" {
                    comp.start_tc = self.i32(seg, "OMFI:TCCP:Start").unwrap_or(0);
                    comp.drop = self.c.get(seg, "OMFI:TCCP:Drop").and_then(|v| v.first().copied()).unwrap_or(0) != 0;
                }
                continue;
            }
            let ckind = match kind.as_str() {
                "omfi:data:Sound" => CKind::Sound,
                "omfi:data:Picture" | "omfi:data:PictureWithMatte" => CKind::Picture,
                _ => {
                    self.report.info("an OMF slot of an unsupported data kind was skipped");
                    continue;
                }
            };
            if ckind == CKind::Picture {
                self.report.info("OMF picture slots are not imported (audio only)");
                continue;
            }
            if rate.1 == 1 && rate.0 >= 8000 {
                comp.sample_rate = rate.0 as u32;
            }
            let items = self.segment(seg, rate, &mut Vec::new())?;
            na += 1;
            let td = self.r#ref(s, "OMFI:MSLT:TrackDesc")?;
            let tname = td.and_then(|t| self.string(t, "OMFI:TRKD:TrackName")).unwrap_or_else(|| format!("A{na}"));
            let number = td.and_then(|t| self.u32(t, "OMFI:TRKD:PhysicalTrack")).unwrap_or(na);
            let channels = items
                .iter()
                .filter_map(|i| match i {
                    CItem::Clip(c) => self.doc.sources.get(c.source).map(|s| s.channels),
                    _ => None,
                })
                .max()
                .unwrap_or(1)
                .min(6);
            comp.tracks.push(CTrack { kind: CKind::Sound, name: tname, number, channels, items });
        }
        Ok(comp)
    }

    fn segment(&mut self, seg: u32, rate: (i64, i64), path: &mut Vec<u32>) -> Result<Vec<CItem>> {
        if self.strict {
            self.visit(seg)?;
        }
        self.expand(seg, rate, path)
    }

    fn expand(&mut self, seg: u32, rate: (i64, i64), path: &mut Vec<u32>) -> Result<Vec<CItem>> {
        let len = units_to_ticks(self.len(seg), rate.0, rate.1);
        if self.strict {
            check_path(seg, path)?;
        } else {
            // Depth-limited visits still cost work, even when replaced with gaps.
            if self.budget == 0 {
                self.report.warn(BUDGET_WARNING);
                return Ok(vec![CItem::Filler(len)]);
            }
            self.budget -= 1;
            if path.len() > MAX_SEGMENT_DEPTH {
                return Ok(vec![CItem::Filler(len)]);
            }
        }
        path.push(seg);
        let items = match &self.class(seg) {
            b"SEQU" => {
                let mut out = Vec::new();
                let mut expanded = 0i64;
                for c in self.expansion_refs(seg, "OMFI:SEQU:Components")? {
                    if !self.strict {
                        if self.budget == 0 {
                            // Preserve the remaining duration as one gap, not a gap per reference.
                            self.report.warn(BUDGET_WARNING);
                            let rest = self.len(seg).saturating_sub(expanded);
                            if rest > 0 {
                                out.push(CItem::Filler(units_to_ticks(rest, rate.0, rate.1)));
                            }
                            break;
                        }
                        expanded = expanded.saturating_add(self.len(c));
                    }
                    // Strict mode reserved this child with its siblings above.
                    out.extend(self.expand(c, rate, path)?);
                }
                out
            }
            b"FILL" => vec![CItem::Filler(len)],
            b"SCLP" => vec![self.clip(seg, rate)?],
            b"TRAN" => {
                let cut = units_to_ticks(self.i32(seg, "OMFI:TRAN:CutPoint").unwrap_or(0), rate.0, rate.1);
                let effect = self
                    .r#ref(seg, "OMFI:TRAN:Effect")?
                    .and_then(|e| self.string(e, "FilmCraft:EFFE:EffectID"))
                    .unwrap_or_else(|| "constant_power".into());
                vec![CItem::Transition(CTransition { len, cut: cut.clamp(Tick::ZERO, len), effect })]
            }
            b"EFFE" => {
                let kind = self.r#ref(seg, "OMFI:EFFE:EffectKind")?.and_then(|k| self.string(k, "OMFI:EDEF:EffectID")).unwrap_or_default();
                let slots = self.expansion_refs(seg, "OMFI:EFFE:EffectSlots")?;
                let arg = |id: i64| {
                    let Some(&slot) = slots.iter().find(|&&s| self.i32(s, "OMFI:ESLT:ArgID") == Some(id)) else { return Ok(None) };
                    self.r#ref(slot, "OMFI:ESLT:ArgValue")
                };
                let input = match arg(-1)? {
                    None if kind != "omfi:effect:MonoAudioGain" => arg(1)?,
                    input => input,
                };
                let Some(input) = input else {
                    path.pop();
                    return Ok(vec![CItem::Filler(len)]);
                };
                let gain = if kind == "omfi:effect:MonoAudioGain" {
                    arg(1)?.map(|v| self.gain(v, len)).transpose()?.flatten()
                } else {
                    self.report.warn("OMF effects other than audio gain are not imported (their input is used)");
                    None
                };
                let mut items = self.segment(input, rate, path)?;
                if let (Some(g), [CItem::Clip(c)]) = (gain, items.as_mut_slice()) {
                    c.gain = Some(g);
                }
                items
            }
            _ => {
                self.report.info("an unsupported OMF component was imported as a gap");
                vec![CItem::Filler(len)]
            }
        };
        path.pop();
        Ok(items)
    }

    fn amp(&self, v: &[u8]) -> Option<f64> {
        self.rational_of(v).filter(|r| r.1 != 0).map(|(n, d)| n as f64 / d as f64)
    }

    fn gain(&mut self, v: u32, len: Tick) -> Result<Option<Gain>> {
        Ok(match &self.class(v) {
            b"CVAL" => self.c.get(v, "OMFI:CVAL:Value").and_then(|d| self.amp(&d)).map(Gain::Constant),
            b"VVAL" => {
                let linear = self.u16(v, "OMFI:VVAL:Interpolation") != Some(1);
                let refs = self.expansion_refs(v, "OMFI:VVAL:PointList")?;
                let points: Vec<(Tick, f64)> = refs
                    .into_iter()
                    .filter_map(|p| {
                        let (n, d) = self.rational(p, "OMFI:CTLP:Time").filter(|r| r.1 != 0)?;
                        let a = self.c.get(p, "OMFI:CTLP:Value").and_then(|d| self.amp(&d))?;
                        Some((Tick((len.0 as i128 * n as i128 / d as i128).clamp(-(1i128 << 56), 1i128 << 56) as i64), a))
                    })
                    .collect();
                (!points.is_empty()).then_some(Gain::Varying { linear, points })
            }
            _ => None,
        })
    }

    fn clip(&mut self, c: u32, rate: (i64, i64)) -> Result<CItem> {
        let len = units_to_ticks(self.len(c), rate.0, rate.1);
        let start = units_to_ticks(self.i32(c, "OMFI:SCLP:StartTime").unwrap_or(0), rate.0, rate.1);
        let name = self.string(c, "FilmCraft:SCLP:ClipName").unwrap_or_default();
        let (Some(id), Some(track)) = (self.uid(c, "OMFI:SCLP:SourceID"), self.u32(c, "OMFI:SCLP:SourceTrackID")) else {
            return Ok(CItem::Filler(len));
        };
        if id == [0; 12] {
            return Ok(CItem::Filler(len));
        }
        Ok(match self.resolve(id, track, start, None, 0)? {
            Some((source, t)) => CItem::Clip(CClip { len, source, start: t, gain: None, name }),
            None => CItem::Filler(len),
        })
    }

    fn slot_of(&mut self, mob: u32, track: u32) -> Result<Option<u32>> {
        let slots = self.expansion_refs(mob, "OMFI:MOBJ:Slots")?;
        for s in slots {
            if self.r#ref(s, "OMFI:MSLT:TrackDesc")?.and_then(|t| self.u32(t, "OMFI:TRKD:TrackID")) == Some(track) {
                return Ok(Some(s));
            }
        }
        Ok(None)
    }

    /// A root always yields the same first clip. Cache its result, including
    /// the strict cost so repeated edits cannot bypass the document budget.
    fn first_clip(&mut self, seg: u32) -> Result<ClipSearch> {
        if let Some(&cached) = self.clip_search.get(&seg) {
            self.budget = self.budget.checked_sub(cached.expansion_cost).ok_or_else(|| traversal_error(EXPANSION_LIMIT, seg))?;
            return Ok(cached);
        }
        let before = self.budget;
        let result = if self.strict {
            Ok(self.strict_clip(seg, &mut Vec::new())?)
        } else if self.search_budget == 0 {
            Err(SearchLimit)
        } else {
            let visits = MAX_CLIP_SEARCH_VISITS.min(self.search_budget);
            let pending = MAX_CLIP_SEARCH_PENDING.min(self.search_budget);
            let mut spent = 0;
            let found = self.first_clip_within(seg, visits, pending, &mut spent);
            self.search_budget = self.search_budget.saturating_sub(spent);
            found
        };
        let found = ClipSearch { result, expansion_cost: before.saturating_sub(self.budget) };
        self.clip_search.insert(seg, found);
        Ok(found)
    }

    /// `spent` receives the visits plus queued references the search used.
    fn first_clip_within(&self, seg: u32, max_visits: usize, max_pending: usize, spent: &mut usize) -> std::result::Result<Option<u32>, SearchLimit> {
        let mut visited = HashSet::new();
        let mut todo = vec![seg];
        let mut queued = 1usize;
        let found = Self::search_from(self, &mut visited, &mut todo, &mut queued, max_visits, max_pending);
        *spent = visited.len().saturating_add(queued);
        found
    }

    fn search_from(
        &self,
        visited: &mut HashSet<u32>,
        todo: &mut Vec<u32>,
        queued: &mut usize,
        max_visits: usize,
        max_pending: usize,
    ) -> std::result::Result<Option<u32>, SearchLimit> {
        while let Some(seg) = todo.pop() {
            if !visited.insert(seg) {
                continue;
            }
            if visited.len() > max_visits {
                return Err(SearchLimit);
            }
            match &self.class(seg) {
                b"SCLP" => return Ok(Some(seg)),
                b"SEQU" => {
                    let mut remaining = max_pending.saturating_sub(*queued);
                    let comps =
                        refs(self.c, seg, "OMFI:SEQU:Components", self.strict, Some((&mut remaining, "clip search limit"))).map_err(|_| {
                            // A rejected queue must still exhaust this search's allowance.
                            *queued = max_pending;
                            SearchLimit
                        })?;
                    // sequences may share one component list, so queued references grow with expansions, not visits
                    *queued = queued.saturating_add(comps.len());
                    todo.extend(comps.into_iter().rev());
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn source_clip(&mut self, seg: u32, master: bool) -> Result<Option<u32>> {
        match self.first_clip(seg)?.result {
            Ok(clip) => Ok(clip),
            Err(SearchLimit) => {
                if master {
                    self.report.warn("a master mob is too large to search for its source clip (imported as a gap)");
                }
                Ok(None)
            }
        }
    }

    // Strict traversal counts every occurrence, including paths shared by
    // several parents. A visited set would hide cycles and repeated work.
    fn strict_clip(&mut self, seg: u32, path: &mut Vec<u32>) -> Result<Option<u32>> {
        self.visit(seg)?;
        check_path(seg, path)?;
        path.push(seg);
        let mut clip = None;
        match &self.class(seg) {
            b"SCLP" => clip = Some(seg),
            b"SEQU" => {
                let components = self.expansion_refs(seg, "OMFI:SEQU:Components")?;
                for c in components {
                    clip = self.strict_clip(c, path)?;
                    if clip.is_some() {
                        break;
                    }
                }
            }
            _ => {}
        }
        path.pop();
        Ok(clip)
    }

    fn source_timecode(&mut self, seg: u32, rate: (i64, i64)) -> Result<Option<(i64, FrameRate)>> {
        let Some(clip) = self.source_clip(seg, false)? else { return Ok(None) };
        let Some(tape) = self.uid(clip, "OMFI:SCLP:SourceID").and_then(|id| self.mobs.get(&id)).copied() else { return Ok(None) };
        let slots = self.expansion_refs(tape, "OMFI:MOBJ:Slots")?;
        for s in slots {
            let Some(g) = self.r#ref(s, "OMFI:MSLT:Segment")? else { continue };
            if self.class(g) != *b"TCCP" {
                continue;
            }
            let start_tc = self.i32(g, "OMFI:TCCP:Start").unwrap_or(0);
            let fps = self.u16(g, "OMFI:TCCP:FPS").unwrap_or(25);
            let tcr = self
                .rational(s, "OMFI:MSLT:EditRate")
                .filter(|r| r.0 > 0 && r.1 > 0)
                .map(|r| FrameRate::new(r.0, r.1))
                .unwrap_or_else(|| FrameRate::new(fps.max(1) as i64, 1));
            let off = units_to_ticks(self.i32(clip, "OMFI:SCLP:StartTime").unwrap_or(0), rate.0, rate.1);
            return Ok(Some((start_tc.saturating_add(tcr.frame_at(off)), tcr)));
        }
        Ok(None)
    }

    fn resolve(&mut self, id: Uid, track: u32, start: Tick, master: Option<String>, depth: usize) -> Result<Option<(usize, Tick)>> {
        if depth > 16 {
            if !self.strict {
                return Ok(None);
            }
            let object = self.mobs.get(&id).map(u32::to_string).unwrap_or_else(|| format!("UID {id:02x?}"));
            return Err(traversal_error("source chain exceeds depth limit (16 edges)", object));
        }
        let Some(&mob) = self.mobs.get(&id) else {
            self.report.warn("a clip references a mob that is not in the file (imported as a gap)");
            return Ok(None);
        };
        let Some(slot) = self.slot_of(mob, track)? else { return Ok(None) };
        let rate = self.rational(slot, "OMFI:MSLT:EditRate").filter(|r| r.0 > 0 && r.1 > 0).unwrap_or((48_000, 1));
        let Some(seg) = self.r#ref(slot, "OMFI:MSLT:Segment")? else { return Ok(None) };
        match &self.class(mob) {
            b"MMOB" => {
                let key = master.unwrap_or_else(|| id.iter().map(|b| format!("{b:02x}")).collect());
                let Some(clip) = self.source_clip(seg, true)? else { return Ok(None) };
                let inner = units_to_ticks(self.i32(clip, "OMFI:SCLP:StartTime").unwrap_or(0), rate.0, rate.1);
                let Some(next) = self.uid(clip, "OMFI:SCLP:SourceID") else { return Ok(None) };
                let Some(next_track) = self.u32(clip, "OMFI:SCLP:SourceTrackID") else { return Ok(None) };
                let name = self.string(mob, "OMFI:MOBJ:Name");
                let Some(r) = self.resolve(next, next_track, start + inner, Some(key), depth + 1)? else { return Ok(None) };
                if let Some(n) = name
                    && let Some(source) = self.doc.sources.get_mut(r.0)
                {
                    source.name = n;
                }
                Ok(Some(r))
            }
            b"SMOB" => {
                let Some(desc) = self.r#ref(mob, "OMFI:SMOB:MediaDescription")? else { return Ok(None) };
                let sr = self.rational(desc, "OMFI:MDFL:SampleRate");
                if sr.is_none() && !self.media.contains_key(&id) {
                    return Ok(None); // a tape / physical source
                }
                let key = master.unwrap_or_else(|| id.iter().map(|b| format!("{b:02x}")).collect());
                let skey = (id, track, key.clone());
                if let Some(&i) = self.sources.get(&skey) {
                    return Ok(Some((i, start)));
                }
                let file_rate = sr.filter(|r| r.0 > 0 && r.1 > 0).unwrap_or(rate);
                let length = units_to_ticks(self.i32(desc, "OMFI:MDFL:Length").unwrap_or(0), file_rate.0, file_rate.1);
                let summary = self.c.get(desc, "OMFI:WAVD:Summary").or_else(|| self.c.get(desc, "OMFI:AIFD:Summary")).unwrap_or_default();
                let fmt = craft_audio::essence_pcm::parse_wav(&summary)
                    .or_else(|| craft_audio::essence_pcm::parse_aiff(&summary))
                    .map(|(_, ch, sr, bits)| (ch as u32, sr, bits));
                let mut path = None;
                for l in self.expansion_refs(desc, "OMFI:MDES:Locator")? {
                    let p = match &self.class(l) {
                        b"UNXL" => self.string(l, "OMFI:UNXL:PathName"),
                        b"DOSL" => self.string(l, "OMFI:DOSL:PathName"),
                        b"MACL" => self.string(l, "OMFI:MACL:PathName"),
                        b"TXTL" => self.string(l, "OMFI:TXTL:Name"),
                        b"NETL" => self.string(l, "OMFI:NETL:URLString").map(|u| craft_timeline::path::file_url_to_path(&u)),
                        _ => None,
                    };
                    if p.is_some() {
                        path = p;
                        break;
                    }
                }
                let sound_slots = self.expansion_refs(mob, "OMFI:MOBJ:Slots")?.len();
                let (file_channels, sample_rate, bits) = fmt.unwrap_or((1, file_rate.0 as u32, 16));
                let channel = (file_channels > 1 && sound_slots > 1).then(|| track.saturating_sub(1).min(file_channels - 1));
                // timecode of the physical source
                let tc = self.source_timecode(seg, rate)?;
                let mut s = Source {
                    key,
                    name: self.string(mob, "OMFI:MOBJ:Name").unwrap_or_default(),
                    kind: CKind::Sound,
                    path,
                    channel,
                    channels: if channel.is_some() { 1 } else { file_channels },
                    file_channels,
                    width: 0,
                    height: 0,
                    frame_rate: FrameRate::FPS_25,
                    sample_rate,
                    bits,
                    length,
                    offset: Tick::ZERO,
                    start_tc: tc.map(|t| t.0),
                    tc_rate: tc.map(|t| t.1).unwrap_or(FrameRate::FPS_25),
                    embedded: None,
                    markers: Vec::new(),
                    nested: None,
                };
                if let Some(d) = self.media.get(&id) {
                    if let Some((pcm, ch, sr, b)) = craft_audio::essence_pcm::parse_wav(d).or_else(|| craft_audio::essence_pcm::parse_aiff(d)) {
                        s.embedded = Some(pcm);
                        s.file_channels = ch as u32;
                        s.channels = if s.channel.is_some() { 1 } else { ch as u32 };
                        s.sample_rate = sr;
                        s.bits = b;
                    } else {
                        self.report.warn("embedded OMF audio in an unsupported format was skipped");
                    }
                }
                let i = self.doc.sources.len();
                self.doc.sources.push(s);
                self.sources.insert(skey, i);
                Ok(Some((i, start)))
            }
            _ => {
                self.report.warn("nested OMF compositions are not supported (imported as gaps)");
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod strict_tests;

#[cfg(test)]
mod tests {
    use super::super::bento::Writer;
    use super::*;

    fn obj(w: &mut Writer, class: &[u8; 4]) -> u32 {
        let id = w.new_object();
        w.set(id, "OMFI:OOBJ:ObjClass", "omfi:ClassID", class);
        id
    }
    fn list(w: &mut Writer, o: u32, p: &str, targets: &[u32]) {
        let mut v = (targets.len() as u16).to_be_bytes().to_vec();
        for t in targets {
            v.extend_from_slice(&t.to_be_bytes());
        }
        w.set(o, p, "omfi:ObjRefArray", &v);
    }

    fn search(max_visits: usize, max_pending: usize, build: impl FnOnce(&mut Writer) -> u32) -> std::result::Result<Option<u32>, SearchLimit> {
        let mut w = Writer::new();
        let root = build(&mut w);
        let bytes = w.finish();
        let c = Container::open(&bytes).unwrap();
        let mut report = Report::default();
        let r = R {
            c: &c,
            report: &mut report,
            be: true,
            mobs: HashMap::new(),
            media: HashMap::new(),
            doc: Document::default(),
            sources: HashMap::new(),
            strict: false,
            budget: 0,
            clip_search: HashMap::new(),
            search_budget: MAX_DOCUMENT_SEARCH_WORK,
        };
        r.first_clip_within(root, max_visits, max_pending, &mut 0)
    }

    #[test]
    fn clip_search_reports_its_limits() {
        // found within the limits
        assert!(matches!(
            search(10, 10, |w| {
                let (s, c) = (obj(w, b"SEQU"), obj(w, b"SCLP"));
                list(w, s, "OMFI:SEQU:Components", &[c]);
                s
            }),
            Ok(Some(_))
        ));
        // too many distinct components before any clip
        assert!(
            search(5, 1000, |w| {
                let (s, f) = (obj(w, b"SEQU"), (0..20).map(|_| obj(w, b"FILL")).collect::<Vec<_>>());
                list(w, s, "OMFI:SEQU:Components", &f);
                s
            })
            .is_err()
        );
        // few visits, but sequences that each queue a long list of references
        assert!(
            search(1000, 500, |w| {
                let f = obj(w, b"FILL");
                let inner: Vec<u32> = (0..20).map(|_| obj(w, b"SEQU")).collect();
                for &i in &inner {
                    list(w, i, "OMFI:SEQU:Components", &[f; 100]);
                }
                let s = obj(w, b"SEQU");
                list(w, s, "OMFI:SEQU:Components", &inner);
                s
            })
            .is_err()
        );
        // a search that ends without a clip is not a limit
        assert!(matches!(search(10, 10, |w| obj(w, b"FILL")), Ok(None)));
    }

    #[test]
    fn skipped_slots_spend_the_budget() {
        let mut w = Writer::new();
        let head = obj(&mut w, b"HEAD");
        let cm = obj(&mut w, b"CMOB");
        let slot = obj(&mut w, b"MSLT");
        list(&mut w, cm, "OMFI:MOBJ:Slots", &[slot; 200]);
        list(&mut w, head, "OMFI:HEAD:Mobs", &[cm]);
        list(&mut w, head, "OMFI:HEAD:PrimaryMobs", &[cm]);
        let bytes = w.finish();
        let mut report = Report::default();
        read_with_budget(&bytes, &mut report, 50, false).unwrap();
        assert!(report.mentions(BUDGET_WARNING), "slots with no segment cost nothing before");
    }

    #[test]
    fn a_source_clip_search_is_made_once_per_segment() {
        let mut w = Writer::new();
        let (s, c) = (obj(&mut w, b"SEQU"), obj(&mut w, b"SCLP"));
        list(&mut w, s, "OMFI:SEQU:Components", &[c]);
        let bytes = w.finish();
        let c = Container::open(&bytes).unwrap();
        let mut report = Report::default();
        let mut r = R {
            c: &c,
            report: &mut report,
            be: true,
            mobs: HashMap::new(),
            media: HashMap::new(),
            doc: Document::default(),
            sources: HashMap::new(),
            strict: false,
            budget: 0,
            clip_search: HashMap::new(),
            search_budget: MAX_DOCUMENT_SEARCH_WORK,
        };
        let first = r.first_clip(s).unwrap().result.ok();
        assert!(matches!(first, Some(Some(_))));
        assert_eq!(r.clip_search.len(), 1);
        assert_eq!(r.first_clip(s).unwrap().result.ok(), first);
        assert_eq!(r.clip_search.len(), 1);
    }

    #[test]
    fn repeated_slots_and_compositions_spend_the_budget() {
        let mut w = Writer::new();
        let head = obj(&mut w, b"HEAD");
        let cm = obj(&mut w, b"CMOB");
        let dd = obj(&mut w, b"DDEF");
        w.set(dd, "OMFI:DDEF:DataKindID", "omfi:UniqueName", b"omfi:data:Sound\0");
        let fill = obj(&mut w, b"FILL");
        w.set(fill, "OMFI:CPNT:DataKind", "omfi:ObjRef", &dd.to_be_bytes());
        let slot = obj(&mut w, b"MSLT");
        w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &fill.to_be_bytes());
        list(&mut w, cm, "OMFI:MOBJ:Slots", &[slot; 200]);
        list(&mut w, head, "OMFI:HEAD:Mobs", &[cm]);
        list(&mut w, head, "OMFI:HEAD:PrimaryMobs", &[cm; 200]);
        let bytes = w.finish();
        let mut report = Report::default();
        let doc = read_with_budget(&bytes, &mut report, 50, false).unwrap();
        let tracks: usize = doc.compositions.iter().map(|c| c.tracks.len()).sum();
        assert!(tracks <= 50, "{tracks} tracks from a budget of 50");
        assert!(doc.compositions.len() <= 2, "{} compositions", doc.compositions.len());
        assert!(report.has_warnings());
    }

    pub(super) fn with_reader<T>(bytes: &[u8], budget: usize, search_budget: usize, f: impl FnOnce(&mut R) -> T) -> (T, Report) {
        let c = Container::open(bytes).unwrap();
        let mut report = Report::default();
        let mut r = R {
            c: &c,
            report: &mut report,
            be: true,
            mobs: HashMap::new(),
            media: HashMap::new(),
            doc: Document::default(),
            sources: HashMap::new(),
            strict: false,
            budget,
            clip_search: HashMap::new(),
            search_budget,
        };
        let out = f(&mut r);
        (out, report)
    }

    #[test]
    fn depth_limited_components_spend_the_budget() {
        // a chain 33 sequences deep whose last one repeats a depth-limited sequence many times
        let mut w = Writer::new();
        let deep = obj(&mut w, b"SEQU");
        let chain: Vec<u32> = (0..33).map(|_| obj(&mut w, b"SEQU")).collect();
        for pair in chain.windows(2) {
            list(&mut w, pair[0], "OMFI:SEQU:Components", &[pair[1]]);
        }
        list(&mut w, chain[32], "OMFI:SEQU:Components", &[deep; 1000]);
        let bytes = w.finish();
        let (items, report) = with_reader(&bytes, 100, MAX_DOCUMENT_SEARCH_WORK, |r| r.segment(chain[0], (48_000, 1), &mut Vec::new()).unwrap());
        assert!(items.len() <= 100, "{} items from a budget of 100", items.len());
        assert!(report.mentions(BUDGET_WARNING));
    }

    #[test]
    fn source_clip_searches_share_a_document_budget() {
        // distinct roots over one shared clip-free graph
        let mut w = Writer::new();
        let fills: Vec<u32> = (0..50).map(|_| obj(&mut w, b"FILL")).collect();
        let shared = obj(&mut w, b"SEQU");
        list(&mut w, shared, "OMFI:SEQU:Components", &fills);
        let roots: Vec<u32> = (0..30).map(|_| obj(&mut w, b"SEQU")).collect();
        for &root in &roots {
            list(&mut w, root, "OMFI:SEQU:Components", &[shared]);
        }
        let bytes = w.finish();
        let (results, _) = with_reader(&bytes, 0, 500, |r| roots.iter().map(|&root| r.first_clip(root).unwrap().result).collect::<Vec<_>>());
        assert!(matches!(results[0], Ok(None)), "the first search fits");
        assert!(results.iter().any(|r| r.is_err()), "later searches run out of the shared budget");
        let (results, _) =
            with_reader(&bytes, 0, MAX_DOCUMENT_SEARCH_WORK, |r| roots.iter().map(|&root| r.first_clip(root).unwrap().result).collect::<Vec<_>>());
        assert!(results.iter().all(|r| matches!(r, Ok(None))));
    }
}
