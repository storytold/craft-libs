//! Documents, a catalog and lookups shared by the tests.

use craft_prproj::{Document, ImportOptions, Imported, Item, ProjectEntry, Report, Sequence, Track, import_document};
use craft_timeline::fx::Standard;
use craft_timeline::interchange::{Catalog, EffectDef, EffectInstance, EffectKind, Ext, ParamDef, ParamValue, Sequence as Timeline, TrackKind};
use craft_timeline::time::{FrameRate, TICKS_PER_SECOND, Tick};

/// `n` seconds.
pub fn s(n: i64) -> Tick {
    Tick(n * TICKS_PER_SECOND)
}

/// Standard effects plus a Lumetri effect and a Gaussian Blur with two of their controls each.
pub struct TestCatalog;

fn lumetri() -> EffectDef {
    EffectDef {
        id: "lumetri".into(),
        name: "Lumetri Color".into(),
        kind: EffectKind::Video,
        category: "Color".into(),
        intrinsic: false,
        params: vec![
            ParamDef { id: "exposure".into(), label: "Exposure".into(), default: ParamValue::Float(0.0) },
            ParamDef { id: "basic_on".into(), label: "Basic Correction".into(), default: ParamValue::Bool(true) },
        ],
    }
}

fn gaussian_blur() -> EffectDef {
    let param = |id: &str, default| ParamDef { id: id.into(), label: id.into(), default };
    EffectDef {
        id: "gaussian_blur".into(),
        name: "Gaussian Blur".into(),
        kind: EffectKind::Video,
        category: "Blur".into(),
        intrinsic: false,
        params: vec![param("blurriness", ParamValue::Float(0.0)), param("dimensions", ParamValue::Choice(0))],
    }
}

impl Catalog for TestCatalog {
    fn effect(&self, id: &str) -> Option<EffectDef> {
        match id {
            "lumetri" => Some(lumetri()),
            "gaussian_blur" => Some(gaussian_blur()),
            _ => Standard.effect(id),
        }
    }
    fn effect_by_name(&self, name: &str) -> Option<EffectDef> {
        if name.eq_ignore_ascii_case("Lumetri Color") { Some(lumetri()) } else { Standard.effect_by_name(name) }
    }
    fn intrinsic(&self, kind: TrackKind) -> Vec<EffectInstance> {
        Standard.intrinsic(kind)
    }
}

pub fn options(catalog: &dyn Catalog) -> ImportOptions<'_> {
    ImportOptions { base_dir: None, name: None, catalog, namespace: "test" }
}

/// Import `document` with [`TestCatalog`].
pub fn run(document: &Document) -> (Imported, Report) {
    run_with(document, &TestCatalog)
}

pub fn run_with(document: &Document, catalog: &dyn Catalog) -> (Imported, Report) {
    let mut report = Report::default();
    let imported = import_document(document, &options(catalog), &mut report).expect("import");
    (imported, report)
}

pub fn document(sequences: Vec<Sequence>) -> Document {
    Document { sequences, relative_media: Default::default(), saved_media: Default::default(), bins: Vec::new(), items: Vec::new() }
}

/// A 1920×1080, 24 fps sequence.
pub fn sequence(uid: &str, tracks: Vec<Track>) -> Sequence {
    Sequence {
        object_uid: uid.into(),
        name: format!("Sequence {uid}"),
        width: 1920,
        height: 1080,
        frame_rate: Some(FrameRate::FPS_24),
        sample_rate: Some(48_000),
        work_out: Tick::ZERO,
        markers: Vec::new(),
        tracks,
    }
}

pub fn track(kind: &str, index: usize, items: Vec<Item>) -> Track {
    Track { kind: kind.into(), index, muted: false, name: None, locked: false, items }
}

/// A clip of `/media/<id>.mov` from `start` to `end` seconds, from the media's start.
pub fn clip(id: &str, start: i64, end: i64) -> Item {
    Item {
        object_id: id.into(),
        link: None,
        audio: Default::default(),
        color: Vec::new(),
        video_effects: Vec::new(),
        graphic: false,
        disabled: false,
        label: id.into(),
        color_label: None,
        start: s(start),
        end: s(end),
        source_in: Tick::ZERO,
        source_out: s(end - start),
        speed: 1.0,
        media_path: Some(format!("/media/{id}.mov")),
        synthetic: None,
        adjustment_layer: None,
        media_markers: Vec::new(),
        nested_sequence: None,
        text: None,
        audio_category: None,
        effects: Vec::new(),
        motion: Default::default(),
        motion_keys: Default::default(),
        transitions: Vec::new(),
    }
}

/// A panel item with no source yet.
pub fn entry(name: &str) -> ProjectEntry {
    ProjectEntry {
        name: name.into(),
        bin: None,
        media_path: None,
        synthetic: None,
        nested_sequence: None,
        adjustment_layer: None,
        duration: None,
        video: true,
        subclip: None,
        markers: Vec::new(),
        color_label: None,
    }
}

/// The `"prproj"` object of an `ext` field (null when there is none).
pub fn ext(e: &Ext) -> serde_json::Value {
    e.as_deref().and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok()).map(|v| v["prproj"].clone()).unwrap_or_default()
}

/// The imported sequence named `name`.
pub fn timeline<'a>(imported: &'a Imported, name: &str) -> &'a Timeline {
    imported.project.items.values().find(|i| i.name == name).and_then(|i| i.as_sequence()).expect("sequence")
}
