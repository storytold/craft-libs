//! What the picker knows about the installed families: names in the interface language, classes and
//! traits read from the faces' tables, the filtered list and its order, and the sample text of a row.

use std::cell::{Cell, OnceCell};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use craft_font_catalog::{Catalog, FaceData, FaceInfo, LocalizedName, Outlines, ShaperRules, cluster_characters, is_hidden};
use craft_font_cmap::CharacterMap;
use craft_font_info::authored_names::{published_language, record_language};
use craft_font_instructions::{FaceOutlines, WorkLimit};
use craft_host::Wake;
use craft_host::queue::{JobQueue, Priority, QueueOptions};
use craft_host::target::Runtime;
use craft_i18n::matcher::{Matcher, Rank};
use craft_i18n::{Collator, Folder, Han, Script};
use craft_ui::contract::Cx;
use craft_ui::fonts::FaceBytes;
use skrifa::MetadataProvider as _;
use skrifa::instance::Size;
use skrifa::outline::OutlinePen;
use skrifa::raw::{FontRef, TableProvider};
use skrifa::{GlyphId, Tag};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{
    FamilyRow, FamilySet, FontCase, FontClass, FontFigures, FontFilters, FontFormat, FontPicker, FontPickerSettings, FontProperties, FontScript,
    Grade, HostFontGroup, HostFontKind, SIMILAR_COUNT,
};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the catalog says about a family, read once per catalog generation.
#[derive(Clone)]
pub(super) struct Info {
    pub(super) localized: Vec<LocalizedName>,
    /// Variable when any face of the family is; else the outlines of the regular face.
    pub(super) format: FontFormat,
    /// The number of faces of the family, named instances included.
    pub(super) styles: usize,
    /// The upright face nearest weight 400: the one that stands for the family.
    pub(super) regular: FaceInfo,
    /// The weight grades of the family's faces, by [`Grade`] order.
    pub(super) weights: [bool; 3],
    /// The width grades of the family's faces, by [`Grade`] order.
    pub(super) widths: [bool; 3],
}

/// The weight grade of a face: light below 350, regular below 550, heavy from 550.
fn weight_grade(weight: f32) -> Grade {
    grade(weight, 350.0, 550.0)
}

/// The width grade of a face: narrow below 97.5% of normal, wide above 102.5%, normal between.
fn width_grade(width: f32) -> Grade {
    if width < 97.5 {
        Grade::Low
    } else if width > 102.5 {
        Grade::High
    } else {
        Grade::Medium
    }
}

/// `value`'s grade: low below `medium`, medium below `high`, high from `high`.
fn grade(value: f32, medium: f32, high: f32) -> Grade {
    if value < medium {
        Grade::Low
    } else if value < high {
        Grade::Medium
    } else {
        Grade::High
    }
}

/// Which grades `faces` hold, by [`Grade`] order.
fn grades(faces: &[FaceInfo], of: impl Fn(&FaceInfo) -> Grade) -> [bool; 3] {
    let mut held = [false; 3];
    for face in faces {
        held[grade_index(of(face))] = true;
    }
    held
}

/// `grade`'s place in [`grades`]' array. The match is exhaustive inside this crate, so a new [`Grade`] variant fails to
/// compile here instead of indexing past the array.
fn grade_index(grade: Grade) -> usize {
    match grade {
        Grade::Low => 0,
        Grade::Medium => 1,
        Grade::High => 2,
    }
}

/// What the outlines of a family's regular face show, for the Appearance filter: `None` where it cannot be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) height: Option<Grade>,
    pub(super) contrast: Option<Grade>,
    pub(super) case: Option<FontCase>,
    pub(super) figures: Option<FontFigures>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ReadKind {
    Shape,
    Scripts,
}

enum FontRead {
    Shape(Shape),
    Scripts(Vec<FontScript>),
}

impl ReadKind {
    fn empty(self) -> FontRead {
        match self {
            Self::Shape => FontRead::Shape(Shape::default()),
            Self::Scripts => FontRead::Scripts(Vec::new()),
        }
    }

    fn read(self, catalog: &Catalog, face: &FaceInfo) -> FontRead {
        match self {
            Self::Shape => FontRead::Shape(read_shape(catalog, face, &mut |_| {}).unwrap_or_default()),
            Self::Scripts => FontRead::Scripts(read_scripts(catalog, face, &mut |_| {}).unwrap_or_default()),
        }
    }
}

/// How long a pass waits before retrying outline reads that no lane is running.
const READ_RETRY: std::time::Duration = std::time::Duration::from_millis(250);

/// What a finished read calls: a repaint of the viewport whose pass is waiting on reads.
type Waker = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

/// How many new reads one pass submits; the passes that follow submit the rest. Each submit scans the queue's waiting
/// jobs, so the cap bounds that work per pass.
const READS_PER_PASS: usize = 64;

struct Reads {
    jobs: Arc<dyn craft_host::Jobs>,
    queue: JobQueue<(String, ReadKind), FontRead>,
    waiting: HashSet<(String, ReadKind)>,
    needed: HashSet<(String, ReadKind)>,
    inline_frame: Option<u64>,
    /// The frame of the last pass that listed with reads, which a closed popup's pass leaves its repaint to.
    listed_frame: Option<u64>,
    /// How many reads this pass submitted, up to [`READS_PER_PASS`].
    submitted: usize,
    /// Set by each pass while reads are waiting and cleared once none are, so the queue holds the context only
    /// while it has reads to report.
    waker: Waker,
}

impl Reads {
    /// The reads in `slot`, replaced with new ones on `jobs` when they run on another jobs provider. The replaced reads
    /// are dropped here.
    fn follow(slot: &mut Option<Reads>, jobs: Arc<dyn craft_host::Jobs>) -> Option<&mut Reads> {
        if slot.as_ref().is_none_or(|reads| !Arc::ptr_eq(&reads.jobs, &jobs)) {
            let waker: Waker = Arc::new(Mutex::new(None));
            let calls = Arc::clone(&waker);
            let wake = Wake::new(move || {
                // The first completion takes the repaint, so the queue drops the context; the pass it starts sets
                // the repaint again while reads still wait.
                let wake = lock(&calls).take();
                if let Some(wake) = wake {
                    wake();
                }
            });
            *slot = Some(Reads {
                jobs: Arc::clone(&jobs),
                queue: JobQueue::new(jobs, wake, QueueOptions { name: "font-properties", ..QueueOptions::default() }),
                waiting: HashSet::new(),
                needed: HashSet::new(),
                inline_frame: None,
                listed_frame: None,
                submitted: 0,
                waker,
            });
        }
        slot.as_mut()
    }
}

impl Drop for Reads {
    /// Clears the repaint, so a lane the old jobs provider never runs does not keep the context through the queue's wake.
    fn drop(&mut self) {
        *lock(&self.waker) = None;
    }
}

/// What a face's tables say about its family, as the class filter and similar fonts read them.
#[derive(Clone, Debug)]
pub(super) struct Traits {
    pub(super) class: Option<FontClass>,
    pub(super) panose: [u8; 10],
    pub(super) weight: u16,
}

impl Traits {
    /// How unlike `other` is to `self`: 0 for the same traits, larger the more they differ. The
    /// class matters most, then the PANOSE digits both fonts state, then the weight.
    fn difference(&self, other: &Traits) -> f32 {
        let mut d = 0.0;
        if self.class != other.class {
            d += 20.0;
        }
        // Digits 1..=9; 0 and 1 mean "any"/"no fit", so only stated digits count.
        for (x, y) in self.panose.iter().zip(other.panose.iter()).skip(1) {
            if *x > 1 && *y > 1 {
                d += f32::from(x.abs_diff(*y)).min(6.0);
            }
        }
        d + f32::from(self.weight.abs_diff(other.weight)) / 100.0
    }
}

/// The families of one catalog generation with their scripts and sample texts, filled on first use. Built by
/// [`FamilyInfos::of`] and held by the one that lists with it: the picker keeps it in a derived value keyed by the
/// catalog's generation, and an app that calls [`family_rows`](super::family_rows) keeps its own while the catalog is unchanged.
pub struct FamilyInfos {
    pub(super) families: HashMap<String, Info>,
    scripts: Mutex<HashMap<String, Vec<FontScript>>>,
    shapes: Mutex<HashMap<String, Shape>>,
    samples: Mutex<HashMap<(String, String), String>>,
    fallback_jobs: Arc<dyn craft_host::Jobs>,
    reads: Mutex<Option<Reads>>,
    /// The ranked candidates of the last lists and what they were ranked for, which passes reuse while only the reads
    /// and filters change. It holds [`RANKINGS_HELD`] entries, so the closed field's stops and the open list each keep one.
    ranked: Mutex<Vec<(RankKey, RankedRows)>>,
}

/// How many rankings [`FamilyInfos`] keeps.
const RANKINGS_HELD: usize = 2;

/// Matching faces by family, shared by the cached ranking and the result rows.
pub(super) type StyleMatches = HashMap<String, Vec<Arc<FaceInfo>>>;

#[derive(Clone)]
pub(super) struct RankedRows {
    pub(super) families: Vec<FamilyRow>,
    /// Present for a style search, even when only a host-provided family without faces matched.
    pub(super) styles: Option<Arc<StyleMatches>>,
}

/// What the ranked candidates depend on: the catalog, the query, the name language and the stars and served families.
#[derive(PartialEq)]
struct RankKey {
    /// The catalog's id and generation: a reallocated catalog at the same address never matches.
    catalog: (u64, u64),
    query: String,
    search_styles: bool,
    language: String,
    english: bool,
    favorites: Vec<String>,
    served: Vec<String>,
}

impl FamilyInfos {
    /// The family data of `catalog` as it is now; build it again when the catalog's generation moves.
    pub fn of(catalog: &Catalog) -> FamilyInfos {
        // Grouped ignoring ASCII case as the catalog groups families. Each spelling of the family's faces finds the
        // family's data; the first face's spelling is the catalog's ([`Catalog::families`]).
        let mut groups: HashMap<String, Vec<FaceInfo>> = HashMap::new();
        for face in catalog.faces().iter() {
            groups.entry(face.family.to_ascii_lowercase()).or_default().push(face.clone());
        }
        let mut families: HashMap<String, Info> = HashMap::new();
        for mut faces in groups.into_values() {
            let mut spellings: Vec<String> = Vec::new();
            for face in &faces {
                if !spellings.contains(&face.family) {
                    spellings.push(face.family.clone());
                }
            }
            // A family with listed faces shows only those; a hidden family (a document's) keeps all of its faces.
            if faces.iter().any(|f| !f.is_hidden()) {
                faces.retain(|f| !f.is_hidden());
            }
            let Some(regular) = regular_face(&faces).cloned() else { continue };
            // Every face of the family repeats its names.
            let mut listed = HashSet::new();
            let names = faces.iter().flat_map(|f| &f.localized_families);
            let localized = names.filter(|n| listed.insert((n.language.as_deref(), n.name.as_str()))).cloned().collect();
            let format = if faces.iter().any(|f| f.variable) {
                FontFormat::Variable
            } else if regular.outlines == Outlines::TrueType {
                FontFormat::TrueType
            } else {
                FontFormat::OpenType
            };
            let weights = grades(&faces, |face| weight_grade(face.weight));
            let widths = grades(&faces, |face| width_grade(face.width));
            let info = Info { localized, format, styles: faces.len(), regular, weights, widths };
            for spelling in spellings {
                families.insert(spelling, info.clone());
            }
        }
        FamilyInfos {
            families,
            scripts: Mutex::new(HashMap::new()),
            shapes: Mutex::new(HashMap::new()),
            samples: Mutex::new(HashMap::new()),
            fallback_jobs: craft_host::default_jobs(),
            reads: Mutex::new(None),
            ranked: Mutex::new(Vec::new()),
        }
    }

    /// The candidates for `listing`, the best match first and ties in the interface language's order, and whether this
    /// call ranked them; a call for the same catalog, query, names, stars and served families reuses the last ranking.
    fn ranked(&self, catalog: &Arc<Catalog>, listing: &Listing<'_>, language: &Language<'_>, english: bool) -> (RankedRows, bool) {
        let settings = listing.settings;
        let key = RankKey {
            catalog: (catalog.id(), catalog.generation()),
            query: listing.query.to_owned(),
            search_styles: listing.search_styles,
            language: listing.language.to_owned(),
            english,
            favorites: settings.map(|s| s.favorites.clone()).unwrap_or_default(),
            served: listing.served.to_vec(),
        };
        let mut cache = lock(&self.ranked);
        if let Some((_, rows)) = cache.iter().find(|(held, _)| *held == key) {
            return (rows.clone(), false);
        }
        let favorites: HashSet<&str> = key.favorites.iter().map(String::as_str).collect();
        let matcher = Matcher::new(language.folder, listing.query);
        let style_search = listing.search_styles && !matcher.is_empty();
        let mut styles = style_search.then(StyleMatches::new);
        let words: Vec<String> = if style_search {
            listing.query.split_whitespace().map(|word| language.folder.key(word)).filter(|word| !word.is_empty()).collect()
        } else {
            Vec::new()
        };
        let name_language = NameLanguage::new(listing.language);
        let mut ranked: Vec<(Rank, FamilyRow)> = catalog
            .listed_families()
            .iter()
            .filter_map(|family| {
                let info = self.families.get(family)?;
                let shown = shown_name(info, family, &name_language, english);
                let own = family.as_str();
                let localized = || info.localized.iter().map(|n| n.name.as_str()).filter(move |name| !name.eq_ignore_ascii_case(own));
                let names = || [own, shown.as_str()].into_iter().chain(localized());
                let family_rank = names().filter_map(|name| matcher.score(name)).map(|m| m.rank).min();
                let rank = if let Some(styles) = &mut styles {
                    let faces = matching_styles(catalog, family, language.folder, &words, names());
                    if faces.is_empty() {
                        return None;
                    }
                    styles.insert(family.clone(), faces);
                    // Keep the previous order of matching family names, then group the style-only matches by name.
                    family_rank.unwrap_or(Rank::AllWords)
                } else {
                    family_rank?
                };
                let row = FamilyRow {
                    family: family.clone(),
                    starred: favorites.contains(family.as_str()),
                    class: self.traits(family).and_then(|t| t.class),
                    format: Some(info.format),
                    styles: info.styles,
                    recent: false,
                    language_group: false,
                    emoji: false,
                    shown,
                };
                Some((rank, row))
            })
            .collect();
        let mut served = HashSet::new();
        for name in listing.served {
            if self.families.contains_key(name) || !served.insert(name.as_str()) {
                continue;
            }
            if let Some(found) = matcher.score(name) {
                let starred = favorites.contains(name.as_str());
                let row = FamilyRow {
                    family: name.clone(),
                    shown: name.clone(),
                    starred,
                    class: None,
                    format: None,
                    styles: 0,
                    recent: false,
                    language_group: false,
                    emoji: false,
                };
                ranked.push((found.rank, row));
            }
        }
        // In the browse list the name-language preference changes the caption, not the family's place.
        let browse = matcher.is_empty();
        ranked.sort_by(|(a_rank, a), (b_rank, b)| {
            let (a_name, b_name) = if browse { (&a.family, &b.family) } else { (&a.shown, &b.shown) };
            a_rank.cmp(b_rank).then_with(|| language.collator.compare(a_name, b_name))
        });
        let rows = RankedRows { families: ranked.into_iter().map(|(_, row)| row).collect(), styles: styles.map(Arc::new) };
        if cache.len() >= RANKINGS_HELD {
            cache.remove(0);
        }
        cache.push((key, rows.clone()));
        (rows, true)
    }

    fn collect_reads(&self, cx: &Cx<'_, FontPicker<'_>>) {
        let mut reads = lock(&self.reads);
        let jobs = cx.env.host().map_or_else(|| Arc::clone(&self.fallback_jobs), |host| host.jobs_shared().clone());
        let Some(reads) = Reads::follow(&mut reads, jobs) else { return };
        reads.needed.clear();
        reads.submitted = 0;
        reads.listed_frame = Some(cx.response.ctx.cumulative_frame_nr());
        // The repaint is in place before this pass submits or resumes reads; the pass's end clears it when none wait.
        let ctx = cx.response.ctx.clone();
        let viewport = ctx.viewport_id();
        *lock(&reads.waker) = Some(Box::new(move || ctx.request_repaint_of(viewport)));
        reads.queue.resume();
        while let Some(finished) = reads.queue.try_recv() {
            reads.waiting.remove(&finished.key);
            let (family, _) = finished.key;
            match finished.result {
                FontRead::Shape(shape) => {
                    lock(&self.shapes).insert(family, shape);
                }
                FontRead::Scripts(scripts) => {
                    lock(&self.scripts).insert(family, scripts);
                }
            }
        }
    }

    /// The read already held for `family`: the empty read for a family the catalog does not hold, nothing while unread.
    fn cached_read(&self, family: &str, kind: ReadKind) -> Option<FontRead> {
        if !self.families.contains_key(family) {
            return Some(kind.empty());
        }
        match kind {
            ReadKind::Shape => lock(&self.shapes).get(family).copied().map(FontRead::Shape),
            ReadKind::Scripts => lock(&self.scripts).get(family).cloned().map(FontRead::Scripts),
        }
    }

    fn queued_read(&self, catalog: &Arc<Catalog>, family: &str, kind: ReadKind) -> Option<FontRead> {
        match kind {
            ReadKind::Shape => {
                if let Some(shape) = lock(&self.shapes).get(family).copied() {
                    return Some(FontRead::Shape(shape));
                }
            }
            ReadKind::Scripts => {
                if let Some(scripts) = lock(&self.scripts).get(family).cloned() {
                    return Some(FontRead::Scripts(scripts));
                }
            }
        }
        let Some(info) = self.families.get(family) else { return Some(kind.empty()) };
        let mut reads = lock(&self.reads);
        let reads = reads.as_mut()?;
        let key = (family.to_owned(), kind);
        reads.needed.insert(key.clone());
        if !reads.waiting.contains(&key) && reads.submitted < READS_PER_PASS {
            reads.submitted += 1;
            reads.waiting.insert(key.clone());
            let (catalog, face) = (Arc::clone(catalog), info.regular.clone());
            reads.queue.submit(key, Priority::BACKGROUND, move |cancel| {
                if cancel.is_cancelled() {
                    return kind.empty();
                }
                // This wrapper is kept on purpose. The job queue contains a panic on its lane but drops the job's result, so
                // a read that panicked would stay in `waiting` for ever and the list would stay on "Font information is
                // loading." until the next input. The wrapper turns it into the empty read (the family counts as
                // unreadable) so the key leaves `waiting` like any other. The panic itself is not hidden: the panic hook
                // still reports it. On WebAssembly a panic aborts, and no wrapper changes that.
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kind.read(&catalog, &face))).unwrap_or_else(|_| kind.empty())
            });
        }
        None
    }

    /// While the list waits on reads (`waits`: its rows, or only the language's group), keeps the repaint for finished
    /// reads, runs the web build's inline read and asks for the retry.
    fn advance_reads(&self, cx: &Cx<'_, FontPicker<'_>>, waits: bool) {
        if let Some(reads) = lock(&self.reads).as_ref() {
            reads.queue.reprioritize(|key, _| Some(if reads.needed.contains(key) { Priority::VISIBLE } else { Priority::BACKGROUND }));
        }
        if waits
            && Runtime::current() == Runtime::Web
            && let Some(reads) = lock(&self.reads).as_mut()
        {
            let frame = cx.response.ctx.cumulative_frame_nr();
            if reads.inline_frame != Some(frame) {
                reads.inline_frame = Some(frame);
                reads.queue.run_inline(1);
            }
        }
        // A host that drops a lane unrun, when it is given or later, sends no wake, so while this pass's list waits on
        // reads and none is running, the pass asks for a later one, whose `resume` tries again. Reads a cleared filter
        // left behind ask for nothing.
        // A list that needs no reads holds no repaint, so the queue does not keep the context.
        if let Some(reads) = lock(&self.reads).as_ref()
            && (!waits || reads.waiting.is_empty())
        {
            *lock(&reads.waker) = None;
        }
        if waits && lock(&self.reads).as_ref().is_some_and(|reads| !reads.waiting.is_empty() && reads.queue.counts().running == 0) {
            craft_ui::runtime::frame::request_repaint_after(&cx.response.ctx, READ_RETRY.as_secs_f64());
        }
    }

    /// What the family's regular face's outlines show, read on first use (here, on the calling thread: the headless
    /// listing); nothing when the face can't be read, which stays cached for this catalog generation.
    pub(super) fn shape(&self, catalog: &Catalog, family: &str) -> Shape {
        if let Some(shape) = lock(&self.shapes).get(family) {
            return *shape;
        }
        let shape = self.families.get(family).and_then(|i| read_shape(catalog, &i.regular, &mut |_| {})).unwrap_or_default();
        lock(&self.shapes).insert(family.to_owned(), shape);
        shape
    }

    /// Whether the family has the weight and width `properties` chooses, from the scan's records alone.
    fn has_scanned(&self, family: &str, properties: &FontProperties) -> bool {
        let Some(info) = self.families.get(family) else { return false };
        let held = |grades: &[bool; 3], chosen: Option<Grade>| chosen.is_none_or(|grade| grades[grade_index(grade)]);
        held(&info.weights, properties.weight) && held(&info.widths, properties.width)
    }

    /// Whether the family has every property `properties` chooses.
    fn has(&self, family: &str, properties: &FontProperties, read: &impl Fn(&str, ReadKind) -> Option<FontRead>) -> bool {
        if !self.has_scanned(family, properties) {
            return false;
        }
        let FontProperties { height, contrast, case, figures, .. } = *properties;
        if height.is_none() && contrast.is_none() && case.is_none() && figures.is_none() {
            return true;
        }
        let Some(FontRead::Shape(shape)) = read(family, ReadKind::Shape) else { return false };
        let fits = |chosen: Option<Grade>, read: Option<Grade>| chosen.is_none_or(|grade| read == Some(grade));
        fits(height, shape.height)
            && fits(contrast, shape.contrast)
            && case.is_none_or(|case| shape.case == Some(case))
            && figures.is_none_or(|figures| shape.figures == Some(figures))
    }

    /// The family's traits, from its regular face's record.
    pub(super) fn traits(&self, family: &str) -> Option<Traits> {
        self.families.get(family).map(|i| read_traits(&i.regular))
    }

    /// How many of `families` the script reads held now show to cover `script`.
    pub(super) fn held_covering<'f>(&self, families: impl IntoIterator<Item = &'f String>, script: FontScript) -> usize {
        let scripts = lock(&self.scripts);
        families.into_iter().filter(|family| scripts.get(*family).is_some_and(|held| held.contains(&script))).count()
    }

    /// The scripts the family's regular face covers, read from its `cmap` on first use; none when the face can't be read.
    pub(super) fn scripts(&self, catalog: &Catalog, family: &str) -> Vec<FontScript> {
        if let Some(scripts) = lock(&self.scripts).get(family) {
            return scripts.clone();
        }
        let scripts = self.families.get(family).and_then(|i| read_scripts(catalog, &i.regular, &mut |_| {})).unwrap_or_default();
        lock(&self.scripts).insert(family.to_owned(), scripts.clone());
        scripts
    }

    /// What a family's sample says, in its row and in the banner, once `choose` has it ([`sample_choice`] of the
    /// family's regular face): kept per family and sample.
    pub(super) fn sample_text(&self, family: &str, sample: &str, choose: impl FnOnce() -> Option<String>) -> Option<String> {
        let key = (family.to_owned(), sample.to_owned());
        if let Some(text) = lock(&self.samples).get(&key) {
            return Some(text.clone());
        }
        let text = choose()?;
        lock(&self.samples).insert(key, text.clone());
        Some(text)
    }
}

/// The first face of each style name, without the hidden styles of a family with listed ones.
pub(super) fn style_faces(catalog: &Catalog, family: &str) -> Vec<FaceInfo> {
    let mut styles = catalog.styles(family);
    if styles.iter().any(|face| !face.is_hidden()) {
        styles.retain(|face| !face.is_hidden());
    }
    let mut seen = HashSet::new();
    styles.retain(|face| seen.insert(face.style.clone()));
    styles
}

/// Every query word must occur in the name of the same face. A name can be the canonical family or a localized
/// spelling, but a query cannot combine words from different spellings of the family.
fn matching_styles<'a>(
    catalog: &Catalog,
    family: &str,
    folder: &Folder,
    words: &[String],
    names: impl Iterator<Item = &'a str>,
) -> Vec<Arc<FaceInfo>> {
    let names: Vec<_> = names.map(|name| folder.key(name)).collect();
    style_faces(catalog, family)
        .into_iter()
        .filter(|face| {
            let style = folder.key(&face.style);
            names.iter().any(|name| words.iter().all(|word| name.contains(word) || style.contains(word)))
        })
        .map(Arc::new)
        .collect()
}

/// Letters of scripts a face may draw without Latin letters, sampled when it draws neither the sample nor its name, so
/// its row shows its own script rather than the punctuation its `cmap` maps first. Each is the first letters of its
/// script in alphabetical order.
const SCRIPT_SAMPLES: [&str; 2] = [
    // Hebrew: "אבגד הוז", alef to zayin.
    "\u{5D0}\u{5D1}\u{5D2}\u{5D3} \u{5D4}\u{5D5}\u{5D6}",
    // Arabic: "أبجد هوز", the first words of the abjad order.
    "\u{623}\u{628}\u{62C}\u{62F} \u{647}\u{648}\u{632}",
];

/// What a face's sample says where `sample` is asked for in a family shown as `shown`: `sample` when the face draws
/// it, else its name, else the first of [`SCRIPT_SAMPLES`] it draws, else the first glyphs the face has (a symbol face,
/// or a face without the sample's script); nothing when the face can't be read.
pub(crate) fn sample_choice(sample: &str, shown: &str) -> impl Fn(&FaceBytes) -> String + Clone + Send + 'static {
    let (sample, shown) = (sample.to_owned(), shown.to_owned());
    move |face| draws(face, &sample, &shown).unwrap_or_default()
}

/// The fourth Mongolian variation selector. The shaper of the sample painter (epaint) shows it, unlike the catalog's.
const FOURTH_SELECTOR: char = '\u{180F}';

/// Does the sample painter hide `c` in a face without a glyph for it?
fn painter_hides(c: char) -> bool {
    c != FOURTH_SELECTOR && is_hidden(c)
}

/// The characters that show something in a cluster the face can draw.
pub(crate) fn shown_characters(cluster: &str, has: impl Fn(char) -> bool) -> Option<Vec<char>> {
    // In a face without a space the shaper takes these characters out.
    if cluster.chars().all(painter_hides) {
        return Some(Vec::new());
    }
    if cluster.contains(FOURTH_SELECTOR) && !has(FOURTH_SELECTOR) {
        return None;
    }
    // The painter shapes several scripts in one run, without rules specific to one script or font.
    let drawn = cluster_characters(cluster, ShaperRules::default(), |c| painter_hides(c) || has(c))?;
    let shown: Vec<_> = drawn.into_iter().filter(|c| !c.is_whitespace() && !painter_hides(*c)).collect();
    // The painter picks the face by the first character, even if the shaper draws another one.
    (shown.is_empty() || cluster.chars().next().is_some_and(has)).then_some(shown)
}

fn draws(face: &FaceBytes, sample: &str, shown: &str) -> Option<String> {
    let font = FontRef::from_index(&face.bytes, face.index).ok()?;
    // The sample painter (epaint) looks characters up in its own `Charmap`, which has no Mac Roman support. A
    // `CharacterMap` here would choose letters that it cannot find in the face.
    let map = font.charmap();
    let inked = inked(&font);
    let glyph = |c: char| map.map(c).filter(|glyph| *glyph != GlyphId::NOTDEF);
    let shows = |cluster: &str| {
        let shown = shown_characters(cluster, |c| glyph(c).is_some())?;
        shown.iter().all(|&c| glyph(c).is_some_and(&inked)).then_some(!shown.is_empty())
    };
    let drawn = |text: &str| {
        let clusters = || text.graphemes(true).filter(|cluster| !cluster.chars().all(char::is_whitespace));
        // Each cluster is drawn, and one of them shows something, unless the text is all white space.
        clusters().try_fold(false, |any, cluster| Some(shows(cluster)? || any)).is_some_and(|any| any || clusters().next().is_none())
    };
    if drawn(sample) {
        return Some(sample.to_owned());
    }
    if drawn(shown) {
        return Some(shown.to_owned());
    }
    for text in SCRIPT_SAMPLES {
        if drawn(text) {
            return Some(text.to_owned());
        }
    }
    let first = map
        .mappings()
        .filter(|(_, glyph)| inked(*glyph))
        .filter_map(|(cp, _)| char::from_u32(cp))
        .filter(|c| !c.is_whitespace() && !c.is_control() && !painter_hides(*c))
        .take(6)
        .collect();
    Some(first)
}

/// Whether a glyph of `font` has an outline, which is all the sample painter draws: a TrueType glyph with contours, or
/// any glyph of a CFF face. A colour bitmap face (sbix, CBDT) maps its characters to glyphs without outlines.
fn inked<'a>(font: &FontRef<'a>) -> impl Fn(GlyphId) -> bool + 'a {
    let truetype = font.loca(None).ok().zip(font.glyf().ok());
    let cff = font.cff().is_ok() || font.cff2().is_ok();
    move |glyph| match &truetype {
        Some((loca, glyf)) => loca.get_glyf(glyph, glyf).ok().flatten().is_some(),
        None => cff,
    }
}

/// The upright face nearest weight 400.
pub(super) fn regular_face(faces: &[FaceInfo]) -> Option<&FaceInfo> {
    faces.iter().min_by_key(|f| (f.italic, (f.weight - 400.0).abs() as u32))
}

/// The interface language that the families' names are looked up in, or the language of a name.
pub(super) struct NameLanguage<'a> {
    tag: &'a str,
    record_tag: OnceCell<Option<&'static str>>,
}

impl<'a> NameLanguage<'a> {
    /// `tag` is a language tag or a glibc locale, whose character set (`es_ES.UTF-8`) says nothing about the language.
    pub(super) fn new(tag: &'a str) -> Self {
        let without_set = tag.split_once('.').filter(|(_, rest)| !rest.contains('@')).map_or(tag, |(locale, _)| locale);
        Self { tag: without_set, record_tag: OnceCell::new() }
    }

    /// The tag under whose Windows ID fonts store a name in this language: `es-ES` for `es`, `mn-Mong-CN` for `mn-CN`,
    /// and `sr-Latn-RS` for `sr_RS@latin`.
    fn record_tag(&self) -> Option<&'static str> {
        *self.record_tag.get_or_init(|| {
            let mut parts = subtags(self.tag);
            let language = parts.next()?;
            record_language(&[language].into_iter().chain(modifier_script(self.tag)).chain(parts).collect::<Vec<_>>().join("-"))
        })
    }

    /// The region of the tag, else the main one of its language and script.
    fn region(&self) -> Option<&'a str> {
        region(self.tag).or_else(|| region(self.record_tag()?))
    }

    /// The tag to read the script of the language from: its own when it names a script, else the one of
    /// [`Self::record_tag`], in which the region can decide it (`mn-Mong-CN` for `mn-CN`).
    fn script_tag(&self) -> &'a str {
        if modifier_script(self.tag).is_some() || script_subtag(self.tag).is_some() {
            return self.tag;
        }
        self.record_tag().unwrap_or(self.tag)
    }
}

/// The name shown for a family: its record nearest the interface language ([`language_distance`]), else the family name.
/// Of the records in the interface's script, one with a name of its own goes before one that repeats the family name.
pub(super) fn shown_name(info: &Info, family: &str, language: &NameLanguage<'_>, english: bool) -> String {
    if english || language_distance("en", language).is_some() {
        return family.to_owned();
    }
    let near = |n: &LocalizedName| {
        let distance = language_distance(n.language.as_deref()?, language)?;
        Some((distance == OTHER_SCRIPT, n.name.eq_ignore_ascii_case(family), distance))
    };
    let nearest = info.localized.iter().filter_map(|n| Some((near(n)?, n))).min_by_key(|(near, _)| *near);
    let own_name = nearest.filter(|((_, repeated, _), _)| !repeated);
    own_name.map_or_else(|| family.to_owned(), |(_, n)| n.name.clone())
}

/// The [`language_distance`] of a name in the interface language but in another script: Simplified Chinese for
/// Traditional, Cyrillic Serbian for Latin.
const OTHER_SCRIPT: u8 = 5;

/// How far a name's language tag is from the interface language, or `None` for another language: 0 the same tag, 1 the
/// tag under whose Windows ID fonts store a name in that language ([`NameLanguage::record_tag`]), 2 the same language,
/// script and region (`es-ES_tradnl`), 3 the same language in the same script, 4 Traditional Chinese with the forms of
/// the other region (`zh-HK` for `zh-TW`), [`OTHER_SCRIPT`]. `zh-Hant` names no region and is also the tag of a font's
/// Hong Kong record, so it is 3 for every other Traditional Chinese interface. A name under a Windows language ID can
/// have another language subtag ([`published_language`]), so `no` counts as `nb`, and `nn` is a language of its own.
fn language_distance(tag: &str, language: &NameLanguage<'_>) -> Option<u8> {
    fn primary_language(tag: &str) -> Option<&str> {
        subtags(tag).next().map(published_language)
    }
    fn same_tag(a: &str, b: &str) -> bool {
        a.len() == b.len() && a.split(['-', '_']).zip(b.split(['-', '_'])).all(|(a, b)| a.eq_ignore_ascii_case(b))
    }
    let wanted = language.tag;
    if !primary_language(tag)?.eq_ignore_ascii_case(primary_language(wanted)?) {
        return None;
    }
    if same_tag(tag, wanted) {
        return Some(0);
    }
    if language.record_tag().is_some_and(|record_tag| same_tag(tag, record_tag)) {
        return Some(1);
    }
    // The catalog gives the name under the Windows ID of `zh-CN` as `zh-Hans`.
    let name_region = if tag.eq_ignore_ascii_case("zh-Hans") { Some("CN") } else { region(tag) };
    let same_region = name_region.is_some_and(|region| language.region().is_some_and(|wanted| region.eq_ignore_ascii_case(wanted)));
    let same_script_distance = if same_region { 2 } else { 3 };
    let (name_script, wanted_script) = (NameLanguage::new(tag).script_tag(), language.script_tag());
    match (unread_script(name_script), unread_script(wanted_script)) {
        (None, None) => {}
        (a, b) => return Some(if a == b { same_script_distance } else { OTHER_SCRIPT }),
    }
    // `han` gives Latin Chinese (`zh-Latn`) forms too, so the scripts are compared first.
    let wanted_scripts = craft_i18n::scripts(wanted_script);
    if !craft_i18n::scripts(name_script).iter().any(|script| wanted_scripts.contains(script)) {
        return Some(OTHER_SCRIPT);
    }
    Some(match (craft_i18n::han(name_script), craft_i18n::han(wanted_script)) {
        (Some(a), Some(b)) if a != b => match (a, b) {
            (Han::Simplified, _) | (_, Han::Simplified) => OTHER_SCRIPT,
            _ if tag.eq_ignore_ascii_case("zh-Hant") => 3,
            _ => 4,
        },
        _ => same_script_distance,
    })
}

/// The subtags of a language tag before its first extension or private use, which starts with a one-letter subtag. The
/// character set and the modifier of a glibc locale (`sr_RS.UTF-8@latin`) are left out.
fn subtags(tag: &str) -> impl Iterator<Item = &str> {
    tag.split(['.', '@']).take(1).flat_map(|tag| tag.split(['-', '_'])).take_while(|s| s.len() != 1)
}

/// The script that the modifier of a glibc locale names (`sr_RS.UTF-8@latin`).
fn modifier_script(tag: &str) -> Option<&'static str> {
    let (_, modifier) = tag.split_once('@')?;
    [("latin", "Latn"), ("cyrillic", "Cyrl")].into_iter().find_map(|(name, script)| modifier.eq_ignore_ascii_case(name).then_some(script))
}

/// The script subtag of a language tag. An extension or a private use names none.
fn script_subtag(tag: &str) -> Option<&str> {
    subtags(tag).skip(1).find(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// The region subtag of a language tag. An extension or a private use names none.
fn region(tag: &str) -> Option<&str> {
    subtags(tag).skip(1).find(|s| match s.len() {
        2 => s.bytes().all(|b| b.is_ascii_alphabetic()),
        3 => s.bytes().all(|b| b.is_ascii_digit()),
        _ => false,
    })
}

/// The script subtag of a tag in a script that `craft_i18n::scripts` does not read, in lower case: `cans` for
/// `iu-Cans-CA`, which it takes to be in Latin letters, and `mtei` for `mni-Mtei`, which it takes to be in Bengali
/// ones. Of the languages usually written in such a script, those a Windows language ID names have it without a subtag
/// too, as in the font catalog.
fn unread_script(tag: &str) -> Option<String> {
    // A glibc locale (`iu_CA.UTF-8@latin`): `scripts` reads these modifiers before a subtag.
    if modifier_script(tag).is_some() {
        return None;
    }
    let language = subtags(tag).next()?.to_ascii_lowercase();
    let script = script_subtag(tag).map(str::to_ascii_lowercase).or_else(|| match language.as_str() {
        "iu" => Some("cans".to_owned()),
        "ii" => Some("yiii".to_owned()),
        "chr" => Some("cher".to_owned()),
        _ => None,
    })?;
    // Kana, Bopomofo and Jamo stand beside their language's usual scripts (`ja-Hrkt`), which `scripts` gives for them.
    // Any other script that is not read is apart from those too (`zh-Phag`).
    let beside_han = matches!(script.as_str(), "hira" | "kana" | "hrkt" | "bopo" | "hanb" | "jamo");
    if beside_han && craft_i18n::scripts(tag).iter().any(|s| s.cjk()) {
        return None;
    }
    // `Zinh`, `Zyyy` and `Zzzz` name no script, and the others are styles of Arabic, Cyrillic, Georgian, Latin and
    // Syriac letters.
    let usual = matches!(script.as_str(), "latn" | "zinh" | "zyyy" | "zzzz" | "aran" | "cyrs" | "geok" | "latf" | "latg" | "syre" | "syrj" | "syrn");
    // `und` has no script of its own, so Latin is the answer for a subtag that is not read.
    (!usual && craft_i18n::scripts(&format!("und-{script}")) == [Script::Latn]).then_some(script)
}

/// Whether a family name of the face is in any of `languages` (primary subtags, case-insensitive). A font can repeat
/// its English family name for a language it has no letters of, so that name does not count.
fn has_localized_language(face: &FaceInfo, languages: &[&str]) -> bool {
    face.localized_families.iter().filter(|n| !n.name.eq_ignore_ascii_case(&face.family)).any(|n| {
        n.language.as_deref().and_then(|l| l.split(['-', '_']).next()).is_some_and(|l| languages.iter().any(|wanted| l.eq_ignore_ascii_case(wanted)))
    })
}

/// Whether a family name of the face is in Japanese.
fn japanese_name(face: &FaceInfo) -> bool {
    has_localized_language(face, &["ja"])
}

/// Whether a family name of the face is in an East Asian language (`ja`, `zh`, or `ko`).
fn east_asian_name(face: &FaceInfo) -> bool {
    has_localized_language(face, &["ja", "zh", "ko"])
}

/// A face's class, PANOSE and weight from its `OS/2` and `post` tables, as the catalog's scan recorded them.
fn read_traits(face: &FaceInfo) -> Traits {
    let weight = face.weight_class.unwrap_or(400).clamp(1, 1000);
    Traits { class: classify(&face.family, face.family_class, face.panose, face.fixed_pitch), panose: face.panose, weight }
}

/// The JIS/Japan bit of `ulCodePageRange1`.
const JIS_CODE_PAGE: u32 = 1 << 17;
/// The five East Asian Windows code pages of `ulCodePageRange1`: JIS/Japan (17),
/// Simplified Chinese (18), Korean Wansung (19), Traditional Chinese (20), Korean Johab (21).
const EAST_ASIAN_CODE_PAGES: u32 = 0b1_1111 << 17;
/// The Hiragana (49), Katakana (50) and CJK Unified Ideographs (59) bits of `ulUnicodeRange2`, which holds bits 32 to 63.
const JAPANESE_RANGES: u32 = (1 << (49 - 32)) | (1 << (50 - 32)) | (1 << (59 - 32));
/// Hangul Syllables (56) plus [`JAPANESE_RANGES`].
const EAST_ASIAN_RANGES: u32 = JAPANESE_RANGES | (1 << (56 - 32));

/// The Indic scripts and the first code point of their Unicode block. Every block has its letter KA and vowel sign AA
/// at the same offsets.
const INDIC_BLOCKS: [(FontScript, u32); 9] = [
    (FontScript::Devanagari, 0x0900),
    (FontScript::Bengali, 0x0980),
    (FontScript::Gurmukhi, 0x0A00),
    (FontScript::Gujarati, 0x0A80),
    (FontScript::Odia, 0x0B00),
    (FontScript::Tamil, 0x0B80),
    (FontScript::Telugu, 0x0C00),
    (FontScript::Kannada, 0x0C80),
    (FontScript::Malayalam, 0x0D00),
];
const INDIC_KA: u32 = 0x15;
const INDIC_AA: u32 = 0x3E;

/// The data of `face` for reading its tables: a face the app carries in its binary is read in place, without a copy.
/// `seen` gets the bytes the read uses.
fn face_data(catalog: &Catalog, face: &FaceInfo, seen: &mut dyn FnMut(&[u8])) -> Option<FaceData> {
    let data = catalog.face_data(face).ok()?;
    seen(data.bytes());
    Some(data)
}

/// The scripts a face covers: Latin, the basic Latin letters in its `cmap`; East Asian, its East Asian Windows code
/// pages, CJK/kana/Hangul Unicode ranges, CJK ideographs in `cmap`, or a CJK localized name; Japanese, the JIS code
/// page, the kana or CJK Unicode ranges of its `OS/2` table, or a Japanese family name; Thai, ก and า in its `cmap`;
/// an Indic script, its letter KA and vowel sign AA in its `cmap` (no code page covers these scripts). `seen` gets the
/// bytes the read uses.
fn read_scripts(catalog: &Catalog, face: &FaceInfo, seen: &mut dyn FnMut(&[u8])) -> Option<Vec<FontScript>> {
    let data = face_data(catalog, face, seen)?;
    let font = FontRef::from_index(data.bytes(), data.index()).ok()?;
    let map = CharacterMap::new(&font);
    let mapped = |c: char| map.map(c).is_some();
    let latin = ('A'..='Z').chain('a'..='z').all(&mapped);
    let os2 = font.os2().ok();
    let ranges = os2.as_ref().map_or(0, |t| t.ul_unicode_range_2());
    let code_page_1 = os2.as_ref().and_then(|t| t.ul_code_page_range_1()).filter(|&p| p != 0).unwrap_or(face.code_pages[0]);
    let cjk_glyphs = ['中', '国', '日'].into_iter().all(&mapped);
    let east_asian = code_page_1 & EAST_ASIAN_CODE_PAGES != 0 || ranges & EAST_ASIAN_RANGES != 0 || cjk_glyphs || east_asian_name(face);
    let japanese = face.code_pages[0] & JIS_CODE_PAGE != 0 || ranges & JAPANESE_RANGES != 0 || japanese_name(face);
    let thai = ['\u{0E01}', '\u{0E32}'].into_iter().all(&mapped);
    let scripts = [(FontScript::Latin, latin), (FontScript::EastAsian, east_asian), (FontScript::Japanese, japanese), (FontScript::Thai, thai)];
    let indic = INDIC_BLOCKS.into_iter().map(|(script, block)| {
        let at = |offset: u32| char::from_u32(block + offset).is_some_and(mapped);
        (script, at(INDIC_KA) && at(INDIC_AA))
    });
    Some(scripts.into_iter().chain(indic).filter_map(|(script, covered)| covered.then_some(script)).collect())
}

/// A box in font units: left, bottom, right, top.
type Box2 = [f32; 4];

/// The box of each contour of an outline: its on-curve points and the extremes of its curves.
#[derive(Default)]
struct ContourBoxes {
    boxes: Vec<Box2>,
    at: (f32, f32),
}

impl ContourBoxes {
    fn add(&mut self, (x, y): (f32, f32)) {
        if let Some(b) = self.boxes.last_mut() {
            *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
    }

    /// Adds the points of the curve from the current point through `controls` to `to` where either coordinate turns.
    fn add_curve(&mut self, controls: &[(f32, f32)], to: (f32, f32)) {
        let mut points = vec![self.at];
        points.extend_from_slice(controls);
        points.push(to);
        let axis = |pick: fn(&(f32, f32)) -> f32| points.iter().map(pick).collect::<Vec<f32>>();
        let (xs, ys) = (axis(|p| p.0), axis(|p| p.1));
        for t in turns(&xs).into_iter().chain(turns(&ys)) {
            self.add((bezier(&xs, t), bezier(&ys, t)));
        }
        self.add(to);
        self.at = to;
    }
}

/// The value at `t` of the Bézier curve with the coordinates `c` (three for a quadratic, four for a cubic).
fn bezier(c: &[f32], t: f32) -> f32 {
    let u = 1.0 - t;
    match c {
        [a, b, d] => u * u * a + 2.0 * u * t * b + t * t * d,
        [a, b, d, e] => u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * d + t * t * t * e,
        _ => 0.0,
    }
}

/// The parameters inside (0, 1) where the Bézier coordinate `c` stops rising or falling.
fn turns(c: &[f32]) -> Vec<f32> {
    let inside = |t: &f32| *t > 0.0 && *t < 1.0;
    match c {
        [a, b, d] => {
            let denominator = a - 2.0 * b + d;
            if denominator == 0.0 { Vec::new() } else { [(a - b) / denominator].into_iter().filter(inside).collect() }
        }
        [a, b, d, e] => {
            // The derivative over 3: qa t² + qb t + qc.
            let (qa, qb, qc) = (-a + 3.0 * b - 3.0 * d + e, 2.0 * (a - 2.0 * b + d), b - a);
            let roots = if qa.abs() < f32::EPSILON {
                if qb == 0.0 { Vec::new() } else { vec![-qc / qb] }
            } else {
                let discriminant = qb * qb - 4.0 * qa * qc;
                if discriminant < 0.0 {
                    Vec::new()
                } else {
                    let root = discriminant.sqrt();
                    vec![(-qb + root) / (2.0 * qa), (-qb - root) / (2.0 * qa)]
                }
            };
            roots.into_iter().filter(inside).collect()
        }
        _ => Vec::new(),
    }
}

impl OutlinePen for ContourBoxes {
    fn move_to(&mut self, x: f32, y: f32) {
        self.boxes.push([x, y, x, y]);
        self.at = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.add((x, y));
        self.at = (x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.add_curve(&[(cx0, cy0)], (x, y));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.add_curve(&[(cx0, cy0), (cx1, cy1)], (x, y));
    }

    fn close(&mut self) {}
}

/// The box around every contour of `boxes`; `None` for an empty outline.
fn union(boxes: &[Box2]) -> Option<Box2> {
    boxes.iter().copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

/// The thickest stroke of a ring over its thinnest, from the outer contour's box and the largest box inside it: the
/// widest of the four clearances between them (left, right, top and bottom) over the narrowest, so a counter set off
/// center counts. `None` without an inner contour or with a stroke of no thickness.
fn stroke_ratio(boxes: &[Box2]) -> Option<f32> {
    let area = |b: &Box2| (b[2] - b[0]) * (b[3] - b[1]);
    let outer = boxes.iter().copied().max_by(|a, b| area(a).total_cmp(&area(b)))?;
    let inside = |b: &&Box2| **b != outer && b[0] > outer[0] && b[1] > outer[1] && b[2] < outer[2] && b[3] < outer[3];
    let inner = boxes.iter().filter(inside).max_by(|a, b| area(a).total_cmp(&area(b)))?;
    let clearances = [inner[0] - outer[0], outer[2] - inner[2], inner[1] - outer[1], outer[3] - inner[3]];
    let thin = clearances.iter().copied().fold(f32::INFINITY, f32::min);
    let thick = clearances.iter().copied().fold(0.0, f32::max);
    (thin > 0.0).then_some(thick / thin)
}

/// The contrast grade a PANOSE contrast digit states for a Latin text face: 2 to 4 low, 5 to 7 medium, 8 and 9 high.
fn panose_contrast(panose: [u8; 10]) -> Option<Grade> {
    if panose[0] != 2 {
        return None;
    }
    match panose[4] {
        2..=4 => Some(Grade::Low),
        5..=7 => Some(Grade::Medium),
        8 | 9 => Some(Grade::High),
        _ => None,
    }
}

/// The work of TrueType programs, in the units of [`WorkLimit`], that one [`read_shape`] may use: 70,000 instructions for
/// each of the glyphs it draws at most.
const MAX_PROGRAM_WORK: u64 = 4_000_000;

/// The x-height, contrast, case and figures of a face at its variation location (a named instance's), from its
/// `OS/2` metrics (with `MVAR`'s deltas) and the outlines of `x`, `H`, `o`, `0` and the Latin letters. `None` when the
/// face can't be loaded or states no units per em. `seen` gets the bytes the read uses.
///
/// The work per family is bounded by count, not by time: at most four glyph outlines for the height, contrast and
/// figures, and for the case at most 52 more (each small letter with a glyph of its own, and its capital). Each outline
/// is drawn by skrifa, which reports malformed data as an error. There is no time limit, so a face with unusually
/// large glyphs costs its outlines' size times that count on one host job lane. A face that needs its TrueType
/// instructions runs them, with the font's own programs, for at most [`MAX_PROGRAM_WORK`]; the rest of its glyphs are
/// measured as stored. A read that fails (the face cannot be loaded or parsed, or states no units per em) is final for
/// the [`FamilyInfos`] that holds it, which lives for one catalog generation: the family is left out while an outline
/// property is chosen, and a rescan reads it again.
fn read_shape(catalog: &Catalog, face: &FaceInfo, seen: &mut dyn FnMut(&[u8])) -> Option<Shape> {
    let data = face_data(catalog, face, seen)?;
    let font = FontRef::from_index(data.bytes(), data.index()).ok()?;
    let em = f32::from(font.head().ok()?.units_per_em());
    if em <= 0.0 {
        return None;
    }
    let location = font.axes().location(face.variations.iter().map(|(tag, value)| (Tag::new(tag), *value)));
    let map = CharacterMap::new(&font);
    let program_work = WorkLimit::new(MAX_PROGRAM_WORK);
    let outlines = FaceOutlines::new_within(font.clone(), location.clone(), &program_work);
    let glyph = |c: char| -> Option<(GlyphId, Vec<Box2>)> {
        let id = map.map(c)?;
        let mut pen = ContourBoxes::default();
        outlines.draw_within(id, &program_work, &mut pen)?.ok()?;
        Some((id, pen.boxes))
    };
    let top = |c: char| glyph(c).and_then(|(_, boxes)| union(&boxes)).map(|b| b[3]);
    let metrics = font.metrics(Size::unscaled(), &location);
    let stated = |value: Option<f32>| value.filter(|v| *v > 0.0);
    let x_height = stated(metrics.x_height).or_else(|| top('x'));
    let cap_height = stated(metrics.cap_height).or_else(|| top('H'));
    let height = x_height.map(|x| grade(x / em, 0.45, 0.52));
    let measured = glyph('o').and_then(|(_, boxes)| stroke_ratio(&boxes)).map(|ratio| grade(ratio, 1.5, 3.0));
    let contrast = measured.or_else(|| panose_contrast(face.panose));
    let case = read_case(&|c: char| map.map(c), &glyph, em);
    let figures = match (top('0'), x_height, cap_height) {
        (Some(zero), Some(x), Some(cap)) if cap > x => Some(if zero < (x + cap) / 2.0 { FontFigures::Oldstyle } else { FontFigures::Lining }),
        _ => None,
    };
    Some(Shape { height, contrast, case, figures })
}

/// Caps only when every capital A to Z is mapped and every small letter is missing, maps to its capital's glyph or
/// draws its capital's box (within 1% of the em). A comparable pair with different boxes is standard. Without every
/// capital or with an unavailable comparison and no differing pair, returns `None`. Outlines are drawn only for a
/// small letter with a glyph of its own.
fn read_case(id: &impl Fn(char) -> Option<GlyphId>, glyph: &impl Fn(char) -> Option<(GlyphId, Vec<Box2>)>, em: f32) -> Option<FontCase> {
    if !('A'..='Z').all(|capital| id(capital).is_some()) {
        return None;
    }
    let same_box = |a: Box2, b: Box2| a.iter().zip(b).all(|(p, q)| (p - q).abs() <= em / 100.0);
    let mut unavailable = false;
    for (capital, small) in ('A'..='Z').zip('a'..='z') {
        match id(small) {
            None => continue,
            Some(small_id) if Some(small_id) == id(capital) => continue,
            Some(_) => {}
        }
        let drawn = |c: char| glyph(c).and_then(|(_, boxes)| union(&boxes));
        match drawn(small).zip(drawn(capital)) {
            Some((a, b)) if !same_box(a, b) => return Some(FontCase::Standard),
            Some(_) => {}
            None => unavailable = true,
        }
    }
    if unavailable { None } else { Some(FontCase::CapsOnly) }
}

/// The class of a family from its regular face, `None` when the catalog lacks it.
pub(super) fn class_of(catalog: &Catalog, family: &str) -> Option<FontClass> {
    let faces = catalog.styles(family);
    read_traits(regular_face(&faces)?).class
}

/// Name fragments (lowercase) that mark a blackletter face; the tables have no class for it.
const BLACKLETTER: [&str; 7] = ["fraktur", "blackletter", "black letter", "textura", "old english", "schwabacher", "rotunda"];

/// Classify from the OS/2 `sFamilyClass` (high byte: the IBM class), the PANOSE digits, the
/// `post` fixed-pitch flag and, last, the family name.
pub(super) fn classify(family: &str, family_class: i16, panose: [u8; 10], fixed_pitch: bool) -> Option<FontClass> {
    let name = family.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    // Whole words of the name, so "Encode Sans" isn't read as a "code" font.
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // PANOSE Latin Text proportion 9 is monospaced.
    if fixed_pitch || (panose[0] == 2 && panose[3] == 9) {
        return Some(FontClass::Monospace);
    }
    if has(&BLACKLETTER) {
        return Some(FontClass::Blackletter);
    }
    // PANOSE family kind: 3 Latin Hand Written, 4 Latin Decoratives, 5 Latin Symbol.
    match panose[0] {
        3 => return Some(if family_class >> 8 == 10 { FontClass::Script } else { FontClass::Handwritten }),
        4 | 5 => return Some(FontClass::Decorative),
        _ => {}
    }
    match family_class >> 8 {
        // 4 is Clarendon: bracketed serifs (Georgia), not slabs.
        1..=4 | 7 => return Some(FontClass::Serif),
        5 => return Some(FontClass::SlabSerif),
        8 => return Some(FontClass::SansSerif),
        9 | 12 => return Some(FontClass::Decorative),
        10 => return Some(if has(&["hand", "marker", "brush", "pen", "chalk"]) { FontClass::Handwritten } else { FontClass::Script }),
        _ => {}
    }
    // PANOSE Latin Text serif style: 11-15 are sans (normal, obtuse, perpendicular, flared,
    // rounded); square (6) is a slab; the rest, the square coves (bracketed serifs, as Georgia's)
    // included, are serifs.
    if panose[0] == 2 {
        match panose[1] {
            11..=15 => return Some(FontClass::SansSerif),
            6 => return Some(FontClass::SlabSerif),
            2..=10 => return Some(FontClass::Serif),
            _ => {}
        }
    }
    // Last, the name.
    if words.iter().any(|w| matches!(*w, "mono" | "monospace" | "monospaced" | "code" | "courier") || w.starts_with("consol")) {
        Some(FontClass::Monospace)
    } else if has(&["slab"]) {
        Some(FontClass::SlabSerif)
    } else if has(&["sans", "grotesk", "grotesque", "gothic"]) {
        Some(FontClass::SansSerif)
    } else if has(&["serif", "roman", "garamond", "times", "bodoni", "baskerville", "caslon"]) {
        Some(FontClass::Serif)
    } else if has(&["hand", "marker", "brush", "chalk"]) {
        Some(FontClass::Handwritten)
    } else if has(&["script"]) {
        Some(FontClass::Script)
    } else {
        None
    }
}

/// What a list is made for.
pub(super) struct Listing<'a> {
    /// The typed text that narrows the list.
    pub(super) query: &'a str,
    pub(super) search_styles: bool,
    /// Stars, recents and the name language; without it no stars or recents show.
    pub(super) settings: Option<&'a FontPickerSettings>,
    /// The filters; they apply only to a `narrowed` list.
    pub(super) filters: &'a FontFilters,
    /// The interface language code the names are shown in.
    pub(super) language: &'a str,
    /// Families the host can fetch but the catalog lacks; they list with the matches, by rank and name, with no class, format or sample.
    pub(super) served: &'a [String],
    /// The host's family sets; those whose key is in the filters and that are enabled narrow the list.
    pub(super) sets: &'a [FamilySet<'a>],
    /// The installed emoji families form a section after the recents while nothing is typed and no filter is on.
    pub(super) emoji: bool,
}

/// Whether `family` is an emoji family: its name holds "emoji", ignoring ASCII case (Noto Color Emoji, Segoe UI Emoji,
/// Apple Color Emoji, Twemoji). The catalog's scan records no colour tables, so the name is what tells. It allocates
/// nothing, as the popup asks it of every listed family each pass.
pub(super) fn emoji_family(family: &str) -> bool {
    family.as_bytes().windows(5).any(|word| word.eq_ignore_ascii_case(b"emoji"))
}

/// The sets that filter: their key is in `keys` ([`FontFilters::sets`]) and they are enabled, and of a menu's sets the
/// first such one, the one its dropdown shows. A key naming a disabled set or no set filters nothing, so a toggle the
/// user cannot turn off never hides families.
pub(super) fn active<'s, 'a>(sets: &'s [FamilySet<'a>], keys: &[String]) -> Vec<&'s FamilySet<'a>> {
    let mut on: Vec<&FamilySet<'a>> = Vec::new();
    for set in sets.iter().filter(|set| set.enabled && keys.iter().any(|key| key == set.key)) {
        if set.menu_name().is_none_or(|menu| on.iter().all(|other| other.menu_name() != Some(menu))) {
            on.push(set);
        }
    }
    on
}

/// How the interface language folds and orders text.
pub(super) struct Language<'a> {
    pub(super) folder: &'a Folder,
    pub(super) collator: &'a Collator,
}

/// The rows the list shows for `listing` and whether Show Similar Fonts had a reference to compare with: recents
/// first (when the query is empty and no filter is on), then in that same case, under
/// [`FontPickerSettings::language_fonts_first`], the families that cover the interface language's script, and when
/// `listing.emoji` asks for it, the installed emoji families in their order, then the matching families, the best match
/// first and ties in the interface language's order. A list that is not `narrowed` has no filters, no recents, no
/// language group and no emoji section.
pub(super) fn list(
    catalog: &Arc<Catalog>,
    infos: &FamilyInfos,
    listing: &Listing<'_>,
    language: &Language<'_>,
    narrowed: bool,
) -> (Vec<FamilyRow>, bool) {
    let read = |family: &str, kind: ReadKind| {
        Some(match kind {
            ReadKind::Shape => FontRead::Shape(infos.shape(catalog, family)),
            ReadKind::Scripts => FontRead::Scripts(infos.scripts(catalog, family)),
        })
    };
    let (rows, comparable, _) = list_with_read(catalog, infos, listing, language, narrowed, &read, &|family| read(family, ReadKind::Scripts));
    (rows.families, comparable)
}

/// How many times the picker ranked its candidates on `ctx`, for regression trials.
#[cfg(feature = "screen-testing")]
#[derive(Clone, Copy, Default)]
struct Rankings(u64);

/// How many times a [`FontPicker`]'s open list ranked its candidates on `ctx`.
#[doc(hidden)]
#[cfg(feature = "screen-testing")]
pub fn rankings(ctx: &egui::Context) -> u64 {
    craft_ui::runtime::memory::with_session::<Rankings, _>(ctx, rankings_id(), |count| count.0)
}

/// Where the ranking count lives in the context's memory.
#[cfg(feature = "screen-testing")]
fn rankings_id() -> egui::Id {
    craft_ui::runtime::memory::global("font_picker_rankings", ())
}

pub(super) fn ui_list(
    catalog: &Arc<Catalog>,
    infos: &FamilyInfos,
    listing: &Listing<'_>,
    language: &Language<'_>,
    cx: &Cx<'_, FontPicker<'_>>,
) -> (RankedRows, bool, bool) {
    infos.collect_reads(cx);
    let pending = Cell::new(false);
    // The language's group grows as its reads finish: the list does not wait for it.
    let group_waits = Cell::new(false);
    let queued = |family: &str, kind: ReadKind, waits: &Cell<bool>| {
        let read = infos.queued_read(catalog, family, kind);
        waits.set(waits.get() || read.is_none());
        read
    };
    let (rows, comparable, _ranked_now) =
        list_with_read(catalog, infos, listing, language, true, &|family, kind| queued(family, kind, &pending), &|family| {
            queued(family, ReadKind::Scripts, &group_waits)
        });
    #[cfg(feature = "screen-testing")]
    if _ranked_now {
        craft_ui::runtime::memory::with_session::<Rankings, _>(&cx.response.ctx, rankings_id(), |count| count.0 += 1);
    }
    infos.advance_reads(cx, pending.get() || group_waits.get());
    (rows, comparable, pending.get())
}

/// [`ui_list`] for a closed popup, which may still draw while it fades: the rows the reads already held allow, with
/// no new reads, and whether rows still wait on reads. Unless a pass of this frame listed with reads, the repaint for
/// finished reads is dropped.
pub(super) fn closed_list(
    catalog: &Arc<Catalog>,
    infos: &FamilyInfos,
    listing: &Listing<'_>,
    language: &Language<'_>,
    cx: &Cx<'_, FontPicker<'_>>,
) -> (RankedRows, bool, bool) {
    if let Some(reads) = lock(&infos.reads).as_ref()
        && reads.listed_frame != Some(cx.response.ctx.cumulative_frame_nr())
    {
        *lock(&reads.waker) = None;
    }
    let pending = Cell::new(false);
    let read = |family: &str, kind: ReadKind| {
        let read = infos.cached_read(family, kind);
        pending.set(pending.get() || read.is_none());
        read
    };
    let (rows, comparable, _) =
        list_with_read(catalog, infos, listing, language, true, &read, &|family| infos.cached_read(family, ReadKind::Scripts));
    (rows, comparable, pending.get())
}

fn list_with_read(
    catalog: &Arc<Catalog>,
    infos: &FamilyInfos,
    listing: &Listing<'_>,
    language: &Language<'_>,
    narrowed: bool,
    read: &impl Fn(&str, ReadKind) -> Option<FontRead>,
    group_read: &impl Fn(&str) -> Option<FontRead>,
) -> (RankedRows, bool, bool) {
    let default_filters = FontFilters::default();
    let filters = if narrowed { listing.filters } else { &default_filters };
    let settings = listing.settings;
    let english = settings.is_some_and(|s| s.names_in_english);
    let matcher = Matcher::new(language.folder, listing.query);
    let (RankedRows { families: mut rows, styles }, ranked_now) = infos.ranked(catalog, listing, language, english);
    if filters.favorites {
        rows.retain(|r| r.starred);
    }
    if filters.variable {
        rows.retain(|r| r.format == Some(FontFormat::Variable));
    }
    if let Some(class) = filters.class {
        rows.retain(|r| r.class == Some(class));
    }
    // The sets narrow the rows before the script and property filters, so families outside them queue no reads.
    // Each set is read once, so a library of thousands of families costs one lookup a row.
    let on: Vec<_> = active(listing.sets, &filters.sets).into_iter().map(|set| (set.ordered, set.places())).collect();
    for (_, places) in &on {
        rows.retain(|r| places.contains_key(&r.family.to_ascii_lowercase()));
    }
    // Weight and width come from the scan, so they narrow the rows before the script read.
    if filters.properties.weight.is_some() || filters.properties.width.is_some() {
        rows.retain(|r| infos.has_scanned(&r.family, &filters.properties));
    }
    if let Some(script) = filters.script {
        // A served family has no local face to read coverage from: unknown coverage keeps it listed.
        rows.retain(|r| {
            !infos.families.contains_key(&r.family)
                || matches!(read(&r.family, ReadKind::Scripts), Some(FontRead::Scripts(scripts)) if scripts.contains(&script))
        });
    }
    if let Some(preset) = filters.indic_preset {
        rows.retain(|r| {
            if !preset.family_matches(&r.family) {
                return false;
            }
            infos.families.contains_key(&r.family)
                && matches!(
                    read(&r.family, ReadKind::Scripts),
                    Some(FontRead::Scripts(scripts)) if preset.scripts().iter().any(|script| scripts.contains(script))
                )
        });
    }
    if filters.properties.any() {
        rows.retain(|r| infos.has(&r.family, &filters.properties, read));
    }
    // The first set that is on and ordered gives the order; the others only filter.
    if let Some((_, places)) = on.iter().find(|(ordered, _)| *ordered) {
        rows.sort_by_cached_key(|r| places.get(&r.family.to_ascii_lowercase()).copied());
    }
    let mut comparable = true;
    if let Some(reference_family) = filters.similar.as_deref() {
        let reference = infos.traits(reference_family).filter(|t| t.class.is_some() || t.panose.iter().any(|d| *d > 1));
        if let Some(reference) = reference {
            let mut scored: Vec<(f32, FamilyRow)> = rows
                .drain(..)
                .filter_map(|r| {
                    let traits = infos.traits(&r.family)?;
                    let distance = if r.family == reference_family { -1.0 } else { reference.difference(&traits) };
                    Some((distance, r))
                })
                .collect();
            scored.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows = scored.into_iter().take(SIMILAR_COUNT).map(|(_, r)| r).collect();
        } else {
            comparable = false;
        }
    }
    let narrowing = !on.is_empty() || (FontFilters { sets: Vec::new(), ..filters.clone() }).any();
    let browsing = narrowed && matcher.is_empty() && !narrowing;
    if browsing && listing.emoji {
        // Moved, not copied: each installed emoji family is listed in the section only, in the families' order. A
        // served family is not installed and keeps its place.
        let (mut emoji, others): (Vec<FamilyRow>, Vec<FamilyRow>) =
            rows.into_iter().partition(|r| infos.families.contains_key(&r.family) && emoji_family(&r.family));
        for row in &mut emoji {
            row.emoji = true;
        }
        emoji.extend(others);
        rows = emoji;
    }
    if browsing && let Some(settings) = settings {
        let mut first: Vec<FamilyRow> = settings
            .recent
            .iter()
            .take(settings.recent_limit)
            .filter_map(|f| rows.iter().find(|r| r.family == *f))
            .map(|r| FamilyRow { recent: true, emoji: false, ..r.clone() })
            .collect();
        if settings.language_fonts_first {
            first.extend(language_group(infos, &rows, listing.language, group_read));
        }
        rows.splice(0..0, first);
    }
    (RankedRows { families: rows, styles }, comparable, ranked_now)
}

/// The rows of `rows` whose family covers the script `language` is written in, in their order and marked as the
/// language's group; none for a language written in Latin or in a script the picker does not read. A served family
/// has no local face to read coverage from, so it is left out of the group. The script reads held are checked under
/// one lock; `read` is called only for a family without one, which is left out while `read` gives nothing.
fn language_group(infos: &FamilyInfos, rows: &[FamilyRow], language: &str, read: &impl Fn(&str) -> Option<FontRead>) -> Vec<FamilyRow> {
    let Some(script) = FontScript::of_language(language) else { return Vec::new() };
    // Whether each row's family covers the script; `None` while its read is not held.
    let held: Vec<Option<bool>> = {
        let scripts = lock(&infos.scripts);
        rows.iter()
            .map(|r| if infos.families.contains_key(&r.family) { scripts.get(&r.family).map(|held| held.contains(&script)) } else { Some(false) })
            .collect()
    };
    rows.iter()
        .zip(held)
        .filter(|(r, held)| held.unwrap_or_else(|| matches!(read(&r.family), Some(FontRead::Scripts(scripts)) if scripts.contains(&script))))
        .map(|(r, _)| FamilyRow { language_group: true, emoji: false, ..r.clone() })
        .collect()
}

/// The host rows the list shows for `query`, as (group, row) in group order: every row for an empty query, else the
/// face and action rows whose name matches as a family name would. A notice speaks of its group as a whole, so it
/// shows only in the unfiltered list.
pub(super) fn host_rows(groups: &[HostFontGroup<'_>], query: &str, folder: &Folder) -> Vec<(usize, usize)> {
    let matcher = Matcher::new(folder, query);
    let listed =
        |row: &super::HostFontRow| matcher.is_empty() || (!matches!(row.kind, HostFontKind::Notice) && matcher.score(row.name.as_str()).is_some());
    groups
        .iter()
        .enumerate()
        .flat_map(|(group, rows)| rows.rows.iter().enumerate().map(move |(at, row)| (group, at, row)))
        .filter(|(_, _, row)| listed(row))
        .map(|(group, at, _)| (group, at))
        .collect()
}

/// Makes reads on `jobs` as a pass does, sets a repaint that holds a stand-in for the context, submits a read that
/// `jobs` keeps unrun, and replaces the reads with ones on another jobs provider as a pass does after the host's jobs
/// change. Returns the stand-in's strong count before and after the replacement.
#[doc(hidden)]
#[cfg(feature = "screen-testing")]
pub fn replaced_reads_hold(jobs: &Arc<craft_host::ManualJobs>) -> (usize, usize) {
    let context = Arc::new(());
    let mut slot = None;
    let shared: Arc<dyn craft_host::Jobs> = jobs.clone();
    if let Some(reads) = Reads::follow(&mut slot, shared) {
        let held = Arc::clone(&context);
        *lock(&reads.waker) = Some(Box::new(move || {
            let _ = &held;
        }));
        reads.queue.submit(("Book".to_owned(), ReadKind::Shape), Priority::BACKGROUND, |_| ReadKind::Shape.empty());
    }
    let before = Arc::strong_count(&context);
    let replacement: Arc<dyn craft_host::Jobs> = Arc::new(craft_host::ManualJobs::new());
    let _ = Reads::follow(&mut slot, replacement);
    (before, Arc::strong_count(&context))
}

/// The bytes the picker's script read and shape read of `face` used (`None` for a read that did not go through
/// [`face_data`]), and the scripts it read.
#[doc(hidden)]
#[cfg(feature = "screen-testing")]
pub fn table_reads(catalog: &Catalog, face: &FaceInfo) -> (Option<*const u8>, Option<*const u8>, Vec<FontScript>) {
    let mut scripts_from = None;
    let scripts = read_scripts(catalog, face, &mut |bytes| scripts_from = Some(bytes.as_ptr())).unwrap_or_default();
    let mut shape_from = None;
    let _ = read_shape(catalog, face, &mut |bytes| shape_from = Some(bytes.as_ptr()));
    (scripts_from, shape_from, scripts)
}
