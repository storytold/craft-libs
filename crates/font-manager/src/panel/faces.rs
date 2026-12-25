//! Drawing text in a font face itself: each face shown is a document face of craft-ui's registry, which loads them
//! in the background, keeps the ones drawn lately and wakes the UI when one lands. A face of a large file is a cut
//! of it for the sample's text ([`WHOLE_FILE_MAX`]), and draws from its last ready cut while a new sample's loads
//! ([`Lasts`]).

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use craft_i18n::{Direction, base_direction};
use craft_theme::Srgba;
use craft_ui::fonts::{FaceBytes, FontRef};
use craft_ui::primitives::{ContentPainterCx, DocRun, DocText, FacesCx, TextLayout};
use craft_ui::style::DataColor;
use egui::{Color32, Pos2, Rect};

use crate::panel::subsets::SubsetFont;
use crate::{Catalog, FaceInfo};

#[cfg(all(feature = "subset", not(target_arch = "wasm32")))]
mod cut;
#[cfg(not(all(feature = "subset", not(target_arch = "wasm32"))))]
mod none;
#[cfg(feature = "suite")]
pub(crate) mod tests;

#[cfg(all(feature = "subset", not(target_arch = "wasm32")))]
use cut::Cut;
#[cfg(not(all(feature = "subset", not(target_arch = "wasm32"))))]
use none::Cut;

/// The largest font file a face is drawn from whole, in bytes. A face of a larger file (a CJK collection can be
/// hundreds of megabytes) is drawn from a cut of it that holds only the sample's characters.
pub(crate) const WHOLE_FILE_MAX: u64 = 8 << 20;

/// Where there are no cuts (the web, and builds without the `subset` feature), the largest font file a face is drawn
/// from whole, in bytes; a face of a larger file is not drawn there, and its sample shows that its preview is
/// unavailable.
pub(crate) const UNCUT_FILE_MAX: u64 = 48 << 20;

/// Whose catalog a face belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Owner {
    /// The installed fonts.
    Installed,
    /// Files downloaded for a preview.
    Preview,
}

/// A face as the registry has it: ready to draw, still loading, or not drawable.
pub(crate) use craft_ui::fonts::FaceState as Shown;

/// The registry key of `face` drawn whole: one family per file, its revision, index and variation setting, and the
/// bytes revision of a byte-backed face. A file saved again gets new keys once the catalog has read it again, so its
/// faces are not drawn from the old file; byte-backed faces added from different bytes get different keys.
fn key(owner: Owner, face: &FaceInfo) -> String {
    let file = match &face.path {
        Some(path) => format!("{}@{:x}", path.display(), face.file_revision().unwrap_or_default()),
        None => face.postscript_name.clone().or_else(|| face.full_name.clone()).unwrap_or_else(|| face.family.clone()),
    };
    let coords: String = face.variations.iter().map(|(tag, v)| format!(" {}={v}", String::from_utf8_lossy(tag))).collect();
    let bytes = face.bytes_revision().map(|rev| format!(" @{rev:x}")).unwrap_or_default();
    format!("face:{owner:?}:{file}#{}{coords}{bytes}", face.index)
}

/// The registry key of a face drawn from `cut`: the whole face's key `whole` and the cut's characters.
fn cut_key(whole: &str, cut: &Cut) -> String {
    format!("{whole} cut:{}", cut.key())
}

/// How a face is drawn: from its whole file, from a cut of the file for the sample, or not at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Whole,
    Cut,
    Unavailable,
}

impl Way {
    /// How a face of a file of `file_bytes` bytes is drawn: whole up to `whole_file_max`, from a cut above it where
    /// `cuts` are made, and where they are not, whole up to [`UNCUT_FILE_MAX`] and not at all above it. A face with no
    /// file of its own (`None`) is drawn whole.
    fn of(file_bytes: Option<u64>, cuts: bool, whole_file_max: u64) -> Way {
        match file_bytes {
            Some(bytes) if bytes > whole_file_max && cuts => Way::Cut,
            Some(bytes) if bytes > whole_file_max.max(UNCUT_FILE_MAX) => Way::Unavailable,
            _ => Way::Whole,
        }
    }
}

/// How `face` is drawn with `text` ([`Way`]).
enum Drawn {
    Whole,
    Cut(Cut),
    Unavailable,
}

impl Drawn {
    fn of(face: &FaceInfo, text: &str, whole_file_max: u64) -> Drawn {
        match Way::of(face.file_bytes.filter(|_| face.path.is_some()), Cut::MADE, whole_file_max) {
            Way::Whole => Drawn::Whole,
            Way::Cut => Cut::of(text).map_or(Drawn::Unavailable, Drawn::Cut),
            Way::Unavailable => Drawn::Unavailable,
        }
    }
}

/// The most bytes a face of a file is drawn whole from ([`Way::of`]): the file may have been replaced since the catalog
/// read its size, so the load itself refuses more.
fn whole_max(whole_file_max: u64) -> u64 {
    if Cut::MADE { whole_file_max } else { whole_file_max.max(UNCUT_FILE_MAX) }
}

/// The bytes of `face` from `catalog`, at most `max` of them; `None`, logged, when there are more or they can't be read.
fn load(catalog: &Catalog, face: &FaceInfo, max: u64) -> Option<FaceBytes> {
    let data = catalog.load_within(face, max).inspect_err(|e| log::debug!("face {:?}#{}: {e}", face.path, face.index)).ok()?;
    Some(FaceBytes::new(data.bytes, data.index).coords(face.variations.iter().map(|(tag, v)| (*tag, *v))))
}

/// The most faces whose last ready cut a context remembers ([`Lasts`]): more than a window shows at once.
#[cfg(all(feature = "subset", not(target_arch = "wasm32")))]
const LASTS_MAX: usize = 256;

/// A face's last cut that was ready, and the last text drawn from it.
struct Last {
    cut: Cut,
    /// The cut's registry key.
    key: String,
    text: String,
    /// When it was last drawn from, in [`Lasts::clock`] ticks.
    used: u64,
}

/// The last ready cut of each face drawn from cuts, by the face's whole key ([`key`]), kept in the context
/// ([`FacesCx::faces_state`]) for at most `LASTS_MAX` faces, those drawn from longest ago going first. A new sample
/// whose characters that cut holds is drawn from it at once; while the cut for any other sample loads, the face draws
/// the text it last drew from it, so typing a sample never leaves the face blank.
#[derive(Default)]
struct Lasts {
    faces: HashMap<String, Last>,
    clock: u64,
}

impl Lasts {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// `text` is drawn from the last cut of the face `whole`, which has the registry key `key`.
    fn drew(&mut self, whole: &str, key: &str, text: &str) {
        let used = self.tick();
        if let Some(last) = self.faces.get_mut(whole).filter(|last| last.key == key) {
            last.used = used;
            if last.text != text {
                text.clone_into(&mut last.text);
            }
        }
    }

    /// Without the subsetter no cut is ever ready.
    #[cfg(not(all(feature = "subset", not(target_arch = "wasm32"))))]
    fn ready(&mut self, _: &str, _: &str, cut: &Cut, _: &str) {
        match *cut {}
    }

    /// `cut`, with the registry key `key`, is ready and draws `text` in the face `whole`.
    #[cfg(all(feature = "subset", not(target_arch = "wasm32")))]
    fn ready(&mut self, whole: &str, key: &str, cut: &Cut, text: &str) {
        if self.faces.get(whole).is_some_and(|last| last.key == key) {
            self.drew(whole, key, text);
            return;
        }
        let used = self.tick();
        self.faces.insert(whole.to_owned(), Last { cut: cut.clone(), key: key.to_owned(), text: text.to_owned(), used });
        if self.faces.len() > LASTS_MAX
            && let Some(oldest) = self.faces.iter().min_by_key(|(_, last)| last.used).map(|(whole, _)| whole.clone())
        {
            self.faces.remove(&oldest);
        }
    }
}

/// The most whole-file loads a context keeps a scan marker for ([`WholeLoads`]): more than a window shows at once.
const WHOLE_LOADS_MAX: usize = 256;

/// Only outstanding or failed whole-file loads need a scan marker. Reuse the original
/// registry key when retrying so repeated scans cannot accumulate failed registrations.
///
/// The registry cancels a load nobody asks for again without telling us, so a marker is kept for at most
/// [`WHOLE_LOADS_MAX`] keys, those asked for longest ago going first. A dropped marker leaves only the newest scan any
/// dropped marker held: a failed key asked for again without a marker retries once if a scan completed since then, so
/// a restored file shows after one rescan, and never retries under the scan its marker was dropped in.
#[derive(Default)]
struct WholeLoads {
    /// The catalog and completed scan a whole key was last asked under, and when, in `clock` ticks.
    asked: HashMap<String, ((u64, u64), u64)>,
    /// The newest scan of a dropped marker, for the catalog that dropped one last.
    dropped: Option<(u64, u64)>,
    clock: u64,
}

impl WholeLoads {
    /// `whole`, not ready, is asked for under `scan`, and is `unavailable` or still loading. Whether a failed load may
    /// be retried: a scan completed since the marker's. A loading key keeps the scan it was submitted under, since a
    /// scan can finish before its failure is seen. Only making a fresh job resets that scan while loading.
    fn asked(&mut self, whole: &str, scan: (u64, u64), unavailable: bool, submitted: bool) -> bool {
        self.clock += 1;
        let used = self.clock;
        if let Some((asked, at)) = self.asked.get_mut(whole) {
            *at = used;
            if submitted {
                *asked = scan;
                return false;
            }
            return unavailable && std::mem::replace(asked, scan) != scan;
        }
        // No marker: if one was dropped, it held at most the newest dropped scan.
        let retry = unavailable && !submitted && self.dropped.is_some_and(|dropped| dropped.0 == scan.0 && dropped.1 < scan.1);
        self.asked.insert(whole.to_owned(), (scan, used));
        if self.asked.len() > WHOLE_LOADS_MAX
            && let Some(oldest) = self.asked.iter().min_by_key(|(_, (_, at))| *at).map(|(whole, _)| whole.clone())
            && let Some((gone, _)) = self.asked.remove(&oldest)
        {
            self.dropped = Some(match self.dropped {
                Some(dropped) if dropped.0 == gone.0 => dropped.max(gone),
                _ => gone,
            });
        }
        retry
    }

    /// A fresh job for `whole` was submitted under `scan` after its marker was last asked: the marker keeps that scan.
    fn submitted(&mut self, whole: &str, scan: (u64, u64)) {
        if let Some((asked, _)) = self.asked.get_mut(whole) {
            *asked = scan;
        }
    }

    /// `whole` is ready: it needs no marker.
    fn ready(&mut self, whole: &str) {
        self.asked.remove(whole);
    }
}

/// The face's last ready cut as [`found`] reads it: its key, whether it holds the new sample's characters, and the text
/// last drawn from it.
struct Held {
    key: String,
    holds: bool,
    text: String,
}

/// What a face is asked for: a sample to draw, which [`Lasts`] remembers and which shows the text last drawn while its
/// own cut loads, or a text to read the face's tables for, which a face's last cut answers only where it holds the
/// text's characters.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Draw,
    Read,
}

/// Where a face draws a text from: the registry key, the face's state there, and the text drawn.
struct Found<'t> {
    key: String,
    shown: Shown,
    /// The text asked for, or, while its cut loads, the text last drawn from the face's last ready cut.
    text: Cow<'t, str>,
    /// Whether `key` names a cut.
    cut: bool,
}

/// Where `face` draws `text`, with files up to `whole_file_max` drawn whole, asked for as `ask`; `None` when the face
/// can't be drawn.
fn found<'t>(
    at: &impl FacesCx,
    catalog: &Arc<Catalog>,
    owner: Owner,
    face: &FaceInfo,
    text: &'t str,
    whole_file_max: u64,
    ask: Ask,
) -> Option<Found<'t>> {
    let whole = key(owner, face);
    match Drawn::of(face, text, whole_file_max) {
        Drawn::Whole => {
            let ask = |key: &str| {
                let mut submitted = false;
                let shown = at.document_face(key, || {
                    // The registry calls the factory only for a new job. Loading alone could
                    // also mean a previous request survived, even if the catalog rescanned.
                    submitted = true;
                    // A face with no file of its own is drawn whole at any size ([`Drawn::of`]).
                    let max = if face.path.is_some() { whole_max(whole_file_max) } else { u64::MAX };
                    let (catalog, info) = (Arc::clone(catalog), face.clone());
                    move || load(&catalog, &info, max)
                });
                (shown, submitted)
            };
            // A scan can finish between submitting a load and observing its failure.
            let scan = face.path.as_ref().map(|_| (catalog.id(), catalog.completed_scans()));
            let (mut shown, submitted) = ask(&whole);
            if let Some(scan) = scan {
                let retry = at.faces_state(|loads: &mut WholeLoads| {
                    if matches!(shown, Shown::Ready(_)) {
                        loads.ready(&whole);
                        return false;
                    }
                    loads.asked(&whole, scan, matches!(shown, Shown::Unavailable), submitted)
                });
                if retry {
                    at.retry_failed_document_face(&whole);
                    // A scan can also complete between the first ask and this one: the new job is tracked under the
                    // scan it was submitted after, so that scan cannot qualify its failure for another retry.
                    let resubmitted = (catalog.id(), catalog.completed_scans());
                    let (again, submitted) = ask(&whole);
                    if submitted && !matches!(again, Shown::Ready(_)) {
                        at.faces_state(|loads: &mut WholeLoads| loads.submitted(&whole, resubmitted));
                    }
                    shown = again;
                }
            }
            // A view that shows the failure may replay: this ask retries it whenever the view runs.
            if matches!(shown, Shown::Unavailable) {
                at.settle_failed_document_face(&whole);
            }
            Some(Found { key: whole, shown, text: Cow::Borrowed(text), cut: false })
        }
        Drawn::Cut(cut) => Some(found_cut(at, catalog, face, &whole, (text, &cut), ask)),
        Drawn::Unavailable => None,
    }
}

/// [`found`] for `face`, whose whole key is `whole`, drawn from cuts: `cut` is the cut for `text`.
fn found_cut<'t>(at: &impl FacesCx, catalog: &Arc<Catalog>, face: &FaceInfo, whole: &str, (text, cut): (&'t str, &Cut), ask: Ask) -> Found<'t> {
    let held = at.faces_state(|lasts: &mut Lasts| {
        lasts.faces.get(whole).map(|last| Held { key: last.key.clone(), holds: cut.within(&last.cut), text: last.text.clone() })
    });
    // Only a cut the registry still keeps stands in: asking for one it took out would load it again.
    let held = held.filter(|held| at.document_face_bytes(&held.key).is_some());
    let last_job = || {
        let last = at.faces_state(|lasts: &mut Lasts| lasts.faces.get(whole).map(|last| last.cut.clone()));
        let (catalog, info) = (Arc::clone(catalog), face.clone());
        move || last?.load(&catalog, &info)
    };
    if let Some(held) = held.as_ref().filter(|held| held.holds) {
        let shown = at.document_face(&held.key, last_job);
        if matches!(shown, Shown::Ready(_)) {
            if ask == Ask::Draw {
                at.faces_state(|lasts: &mut Lasts| lasts.drew(whole, &held.key, text));
            }
            return Found { key: held.key.clone(), shown, text: Cow::Borrowed(text), cut: true };
        }
    }
    let key = cut_key(whole, cut);
    let shown = at.document_face(&key, || {
        let (catalog, info, cut) = (Arc::clone(catalog), face.clone(), cut.clone());
        move || cut.load(&catalog, &info)
    });
    match (&shown, held) {
        (Shown::Ready(_), _) if ask == Ask::Draw => at.faces_state(|lasts: &mut Lasts| lasts.ready(whole, &key, cut, text)),
        (Shown::Loading, Some(held)) if ask == Ask::Draw => {
            let last = at.document_face(&held.key, last_job);
            if matches!(last, Shown::Ready(_)) {
                return Found { key: held.key, shown: last, text: Cow::Owned(held.text), cut: true };
            }
        }
        _ => {}
    }
    // A cut that failed stays failed, so a view that shows it may replay.
    if matches!(shown, Shown::Unavailable) {
        at.settle_failed_document_face(&key);
    }
    Found { key, shown, text: Cow::Borrowed(text), cut: true }
}

/// The font that draws `text` in `face`, once the registry has loaded it in the background, and the text it draws.
/// `at` is the context the caller draws or measures in. Where cuts are made, a face whose file is larger than
/// [`WHOLE_FILE_MAX`] is a cut that holds the characters of `text`, so another text gets a font of its own ([`Lasts`]
/// covers the wait for it); a face drawn whole draws any text.
pub(crate) fn shown<'t>(at: &impl FacesCx, catalog: &Arc<Catalog>, owner: Owner, face: &FaceInfo, text: &'t str) -> (Shown, Cow<'t, str>) {
    shown_within(at, catalog, owner, face, text, WHOLE_FILE_MAX)
}

/// [`shown`], with files up to `whole_file_max` drawn whole.
fn shown_within<'t>(
    at: &impl FacesCx,
    catalog: &Arc<Catalog>,
    owner: Owner,
    face: &FaceInfo,
    text: &'t str,
    whole_file_max: u64,
) -> (Shown, Cow<'t, str>) {
    found(at, catalog, owner, face, text, whole_file_max, Ask::Draw)
        .map_or((Shown::Unavailable, Cow::Borrowed(text)), |found| (found.shown, found.text))
}

/// The font that draws a subset of the preview service, once the registry has taken it.
pub(crate) fn subset(at: &impl FacesCx, subset: &SubsetFont) -> Shown {
    at.document_face(&format!("subset:{}", subset.key), || {
        let face = subset.face();
        move || Some(face)
    })
}

/// What `face` shows where `text` is asked for and `choose` picks the text from what the face draws, once the faces it
/// takes are ready. `choose` gives `text` itself whenever the face draws all of it; `by` names everything else it
/// depends on. The choice is the whole face's: a face drawn whole is read as [`shown`] loads it, and a cut that holds
/// the characters of `text` (its own, or the face's last ready cut where that holds them) draws `text` exactly when the
/// whole face does, so it answers when it does. Otherwise a background job reads the whole face and cuts it for its
/// choice. `None` while a face loads or when it can't be drawn.
pub(crate) fn chosen<C>(
    at: &impl FacesCx,
    catalog: &Arc<Catalog>,
    owner: Owner,
    face: &FaceInfo,
    (text, by): (&str, &str),
    choose: C,
) -> Option<String>
where
    C: Fn(&FaceBytes) -> String + Clone + Send + 'static,
{
    chosen_within(at, catalog, owner, face, (text, by), choose, WHOLE_FILE_MAX)
}

/// [`chosen`], with files up to `whole_file_max` drawn whole.
fn chosen_within<C>(
    at: &impl FacesCx,
    catalog: &Arc<Catalog>,
    owner: Owner,
    face: &FaceInfo,
    (text, by): (&str, &str),
    choose: C,
    whole_file_max: u64,
) -> Option<String>
where
    C: Fn(&FaceBytes) -> String + Clone + Send + 'static,
{
    // Read, not drawn: the choice may be another text, so `text` is not what the face's sample last drew.
    let found = found(at, catalog, owner, face, text, whole_file_max, Ask::Read)?;
    if !matches!(found.shown, Shown::Ready(_)) {
        return None;
    }
    let drawn = choose(&at.document_face_bytes(&found.key)?);
    if drawn == text || !found.cut {
        return Some(drawn);
    }
    let key = choice_key(owner, face, text, by);
    let job = || {
        let (catalog, info, choose) = (Arc::clone(catalog), face.clone(), choose.clone());
        move || Cut::chosen(&catalog, &info, choose)
    };
    if !matches!(at.document_face(&key, job), Shown::Ready(_)) {
        return None;
    }
    // The cut holds the characters of the whole face's choice, and the whole face maps every character the cut maps, so
    // `choose` picks the same text from the cut: each text it prefers to the choice is one the whole face does not draw.
    at.document_face_bytes(&key).map(|cut| choose(&cut))
}

/// The registry key of `face` cut for what [`chosen`] picks where `text` is asked for, by `by`.
fn choice_key(owner: Owner, face: &FaceInfo, text: &str, by: &str) -> String {
    let mut hasher = DefaultHasher::new();
    (text, by).hash(&mut hasher);
    format!("{} choice:{:016x}", key(owner, face), hasher.finish())
}

/// The layout of a sample's `runs`: one row, cut with an ellipsis where `room` does not fit it. Measure and paint both
/// lay the sample out with this, so the measured size is the painted size.
pub(crate) fn sample_text<'a>(runs: &'a [DocRun<'a>], room: Option<f32>) -> DocText<'a> {
    DocText { wrap: room, ..DocText::new(runs) }.elide()
}

/// The text the interface face's line is laid out with for a band's baseline: any letter gives the face's line.
const BASELINE_PROBE: &str = "x";

/// The most times a sample is laid out smaller to fit its band. A glyph's ink covers whole device pixels, so a face
/// scaled by the ratio its ink crossed by can still cross by a pixel; the next step settles it.
const FIT_STEPS: usize = 3;

/// How far a sample may run past its room and still count as fitting, in points.
const ROUNDING: f32 = 0.5;

/// A sample laid out for its band: the layout and the baseline it sits on, below the band's top.
pub(crate) struct SampleLine {
    /// The sample at the size it is drawn at.
    pub(crate) layout: TextLayout,
    /// The band's baseline, from its top.
    pub(crate) baseline: f32,
}

/// A sample's text and the face, size and colour it is drawn in.
#[derive(Clone, Copy)]
pub(crate) struct Sample<'a> {
    pub(crate) text: &'a str,
    pub(crate) font: &'a FontRef,
    /// The variation coordinates (axis tag, value) the face is drawn at; empty for the face as registered.
    pub(crate) coords: &'a [([u8; 4], f32)],
    pub(crate) points: f32,
    pub(crate) color: DataColor,
    /// A sample wider than its room runs on to the cut edge and fades out there ([`FADE`]), instead of ending in an
    /// ellipsis.
    pub(crate) fades: bool,
}

impl<'a> Sample<'a> {
    /// `text` in `font` as it is registered, at `points` in `color`.
    pub(crate) fn new(text: &'a str, font: &'a FontRef, points: f32, color: DataColor) -> Self {
        Sample { text, font, coords: &[], points, color, fades: false }
    }

    /// The sample fading out at the edge it is cut at when `fades`.
    pub(crate) fn fades(self, fades: bool) -> Self {
        Sample { fades, ..self }
    }

    /// The sample drawn at the coordinates `coords` of its face.
    pub(crate) fn at(self, coords: &'a [([u8; 4], f32)]) -> Self {
        Sample { coords, ..self }
    }
}

/// `sample` for a band `band` high, laid out by `layout` (a measure's or a painter's) and cut to `room` as
/// [`sample_text`] cuts it, or whole where the sample fades ([`Sample::fades`]). Every face sits on one baseline: that of the interface face's line at `points` centred in
/// the band, as a control's line sets its texts. The sample is laid out at `points`, or, where its ink (what the
/// layout draws, as `Galley::mesh_bounds` holds it) would cross the band's top or bottom from that baseline, at the
/// largest size whose ink stays inside the band. It is cut only where it does not fit `room` at the size it is drawn at.
pub(crate) fn sample_line(layout: impl Fn(&DocText<'_>) -> TextLayout, sample: Sample<'_>, band: f32, room: Option<f32>) -> SampleLine {
    let Sample { text, font, coords, points, color, fades } = sample;
    let probe = [DocRun::new(BASELINE_PROBE, FontRef::proportional(), points, color)];
    let line = layout(&DocText::new(&probe));
    let baseline = (band - line.size().y) / 2.0 + line.first_baseline;
    let at = |size: f32, room: Option<f32>| {
        let runs = [DocRun::new(text, font.clone(), size, color).coords(coords)];
        layout(&if fades { DocText::new(&runs) } else { sample_text(&runs, room) })
    };
    // The factor that brings a layout's ink inside the band; 1 where it is inside.
    let shrink = |laid: &TextLayout| {
        let ink = laid.galley.mesh_bounds;
        if !ink.is_positive() {
            return 1.0;
        }
        let above = laid.first_baseline - ink.top();
        let below = ink.bottom() - laid.first_baseline;
        let fit = share(baseline, above).min(share(band - baseline, below));
        if fit > 0.0 { fit } else { 1.0 }
    };
    let fitted = |room: Option<f32>| {
        let mut size = points;
        let mut laid = at(size, room);
        for _ in 0..FIT_STEPS {
            let fit = shrink(&laid);
            if fit >= 1.0 {
                break;
            }
            size *= fit;
            laid = at(size, room);
        }
        (laid, size)
    };
    let (whole, least) = fitted(None);
    // A sample measured without a room is painted in a rect of its own width, which rounding can leave a hair short.
    if fades || room.is_none_or(|room| whole.size().x <= room + ROUNDING) {
        return SampleLine { layout: whole, baseline };
    }
    // One that is cut is sized by the ink of the part that shows. A smaller size shows more of it, which can reach
    // further: at the whole text's size every part stays inside.
    let (cut, _) = fitted(room);
    SampleLine { layout: if shrink(&cut) < 1.0 { at(least, room) } else { cut }, baseline }
}

/// The share of `ink` that `room` holds, at most all of it.
fn share(room: f32, ink: f32) -> f32 {
    if ink > room { room / ink } else { 1.0 }
}

/// The ink of a sample over `rect`: black on a white paper it fills, in every theme, when `on_white`; else `ink`.
pub(crate) fn sample_ink(painter: &ContentPainterCx<'_>, rect: Rect, on_white: bool, ink: Color32) -> DataColor {
    if !on_white {
        return DataColor::new(ink);
    }
    painter.painter.rect_filled(rect, 0.0, Color32::from(Srgba::WHITE));
    DataColor::new(Color32::from(Srgba::BLACK))
}

/// The stretch at the cut edge of a sample over which it fades out, in points.
const FADE: f32 = 28.0;

/// The strips of `rect` a sample that runs past its cut edge is painted in, with the opacity of each: the whole of it up
/// to the last [`FADE`] points (at most half of `rect`), then strips about a point wide down to nothing at the edge. The
/// strips are whole pixels wide and end on whole pixels at `pixels` to a point, so no two of them share a pixel. The cut
/// edge is the left one for a right-to-left sample.
fn faded_strips(rect: Rect, rtl: bool, pixels: f32) -> Vec<(Rect, f32)> {
    let rect = Rect::from_x_y_ranges((rect.left() * pixels).round() / pixels..=(rect.right() * pixels).round() / pixels, rect.y_range());
    let strip = pixels.round().max(1.0) / pixels;
    let count = (FADE.min(rect.width() / 2.0) / strip).floor().max(0.0);
    let fade = count * strip;
    // `near` and `far` are distances from the reading start.
    let slice = |near: f32, far: f32| {
        let x = if rtl { (rect.right() - far)..=(rect.right() - near) } else { (rect.left() + near)..=(rect.left() + far) };
        Rect::from_x_y_ranges(x, rect.y_range())
    };
    let whole = rect.width() - fade;
    let strips = (0..count as usize).map(|at| {
        let near = whole + strip * at as f32;
        (slice(near, near + strip), 1.0 - (at + 1) as f32 / (count + 1.0))
    });
    std::iter::once((slice(0.0, whole), 1.0)).chain(strips).collect()
}

/// `sample` on one line in the band `rect` ([`sample_line`]), at the reading start of `rect`, clipped to `rect`. A
/// sample that fades ([`Sample::fades`]) and does not fit runs on to the cut edge and fades out there. The sample keeps
/// its own direction whatever the interface's.
pub(crate) fn paint_sample(painter: &ContentPainterCx<'_>, rect: Rect, sample: Sample<'_>) {
    let line = sample_line(|doc| painter.layout(doc), sample, rect.height(), Some(rect.width()));
    let size = line.layout.size();
    let rtl = base_direction(sample.text) == Some(Direction::Rtl);
    let x = if rtl { rect.right() - size.x } else { rect.left() };
    let at = Pos2::new(x, rect.top() + line.baseline - line.layout.first_baseline);
    let strips = if sample.fades && size.x > rect.width() { faded_strips(rect, rtl, painter.painter.pixels_per_point()) } else { vec![(rect, 1.0)] };
    for (strip, share) in strips {
        let galley = Arc::clone(&line.layout.galley);
        painter.faded(share, |painter| {
            painter.clipped(strip, |painter| {
                painter.painter.galley(at, galley, Color32::PLACEHOLDER);
            });
        });
    }
}
