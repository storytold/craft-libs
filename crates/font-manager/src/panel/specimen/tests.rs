//! A sample whose face can't be drawn says so in its band and to a screen reader, and a face that draws shows the
//! sample. On the chosen row of a listbox the sample and its note read in the row's selected ink.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host, InlineJobs};
use craft_theme::{Contrast, Mode, ThemeId};
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::style::rgba_color;
use craft_ui::testing::style::tokens_named;
use craft_ui::testing::{Fixture, Room, trial};
use egui::{Color32, Id, Key, Modifiers, Rect, Response, Shape, Ui};

use super::{FontSample, SampleFace};
use crate::craft_font_catalog::{Limits, Os};
use crate::panel::faces::{Owner, UNCUT_FILE_MAX};
use crate::picker::banner::FontPreviewBanner;
use crate::picker::{FontPicker, FontPickerSettings};
use crate::{Catalog, FaceInfo, FontEnv, Source};

/// A Thai and Latin face, read in place.
const SARABUN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../font-subset/tests/data/sarabun/Sarabun-Regular.ttf");
const SAMPLE: &str = "Hamburg";
const UNAVAILABLE: &str = "Unavailable";
/// What the banner of the family Sarabun announces when its preview can't be drawn.
const ANNOUNCED: &str = "Preview of Sarabun unavailable";
const APP: AppInfo = AppInfo { id: "fonts-sample-test", name: "Fonts sample test", version: "1.0" };

/// What a shown component paints and how a screen reader describes it.
struct Seen {
    texts: Vec<String>,
    description: Option<String>,
    /// How many times the frames announced that the preview is unavailable.
    announced: usize,
}

impl Seen {
    fn paints(&self, text: &str) -> bool {
        self.texts.iter().any(|painted| painted == text)
    }
}

/// The texts a frame of `fixture` paints.
fn painted(fixture: &mut Fixture) -> Vec<String> {
    let shapes = fixture.frame_shapes();
    let mut pending: Vec<_> = shapes.iter().collect();
    let mut texts = Vec::new();
    while let Some(shape) = pending.pop() {
        match shape {
            Shape::Text(text) => texts.push(text.galley.job.text.clone()),
            Shape::Vec(children) => pending.extend(children),
            Shape::PaintChunk(children) => pending.extend(children.iter().map(|entry| &entry.shape)),
            _ => {}
        }
    }
    texts
}

/// How many times the frames since the last call announced that Sarabun's preview is unavailable.
fn announced(fixture: &Fixture) -> usize {
    let announcements = craft_ui::runtime::frame::take_output(fixture.ctx()).announcements;
    announcements.iter().filter(|said| said.trim_end_matches('\u{200b}') == ANNOUNCED).count()
}

/// The host of the trials: its jobs run on the caller's thread, so a face's load has run when it is asked for.
fn host() -> Arc<Host> {
    Arc::new(Host::builder(APP).jobs(Arc::new(InlineJobs)).build())
}

/// Sarabun as the catalog reads it, and the same face as if its file were over the largest drawn whole where no cut is
/// made. The large face's path names no file, so where cuts are made the cut can't be read either, and the face can't
/// be drawn in any build.
fn faces(catalog: &Catalog) -> Option<(FaceInfo, FaceInfo)> {
    let faces = catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default());
    let face = faces.ok().and_then(|faces| faces.into_iter().next());
    assert!(face.is_some(), "the test face loads");
    let face = face?;
    let mut large = face.clone();
    large.file_bytes = Some(UNCUT_FILE_MAX + 1);
    large.path = Some(Path::new(SARABUN).with_file_name("Sarabun-Missing.ttf"));
    Some((face, large))
}

/// Shows a face, given what the picker keeps of the banner's announcements between passes.
type Show = fn(&mut Ui, SampleFace<'_>, &mut Option<String>) -> Response;

/// What `show` shows of `face` from `catalog` once its loads have run, on the caller's thread.
fn seen(catalog: &Arc<Catalog>, face: FaceInfo, show: Show) -> Seen {
    let catalog = Arc::clone(catalog);
    let id = Rc::new(Cell::new(None::<Id>));
    let shown = Rc::clone(&id);
    let mut kept = None;
    let mut fixture = Fixture::new(move |ui| {
        let face = SampleFace::Face { catalog: &catalog, owner: Owner::Installed, face: &face };
        shown.set(Some(show(ui, face, &mut kept).id));
    });
    // More passes after it settles: an announcement repeated in each pass would show in the count.
    fixture.host(host()).settle().idle(3);
    let announced = announced(&fixture);
    let texts = painted(&mut fixture);
    let description = id.get().and_then(|id| fixture.tree().description(id)).map(str::to_owned);
    Seen { texts, description, announced }
}

fn sample(ui: &mut Ui, face: SampleFace<'_>, _: &mut Option<String>) -> Response {
    FontSample::new("Sarabun: sample", SAMPLE, face, 24.0).show(ui)
}

fn banner(ui: &mut Ui, face: SampleFace<'_>, kept: &mut Option<String>) -> Response {
    FontPreviewBanner::new("Font preview: Sarabun", "Sarabun", SAMPLE, face, kept).show(ui)
}

#[trial]
fn a_sample_whose_face_is_too_large_to_draw_says_its_preview_is_unavailable() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let Some((face, large)) = faces(&catalog) else { return };
    // A list shows many samples, so only the banner, which previews one family, announces the change.
    let shows = [("the sample", sample as Show, 0), ("the picker's banner", banner, 1)];
    for (what, show, announces) in shows {
        let drawn = seen(&catalog, face.clone(), show);
        assert!(drawn.paints(SAMPLE), "a face under the limit draws {what}: {:?}", drawn.texts);
        assert!(!drawn.paints(UNAVAILABLE) && drawn.description.is_none(), "with no note in {what}: {:?}", drawn.texts);
        assert_eq!(drawn.announced, 0, "{what} announces nothing for a face that draws");

        let shown = seen(&catalog, large.clone(), show);
        assert!(shown.paints(UNAVAILABLE), "a face over the limit shows the note in {what}: {:?}", shown.texts);
        assert!(!shown.paints(SAMPLE), "and no sample in {what}: {:?}", shown.texts);
        assert_eq!(shown.description.as_deref(), Some(UNAVAILABLE), "{what} is described as unavailable");
        assert_eq!(shown.announced, announces, "{what} announces the unavailable preview {announces} times over several passes");
    }
}

/// The filled rects a frame of `fixture` paints.
fn blocks(fixture: &mut Fixture) -> usize {
    fixture.frame_shapes().iter().filter(|shape| matches!(shape, Shape::Rect(rect) if rect.fill.a() > 0 && rect.rect.is_positive())).count()
}

/// Where the caller asks for it a block stands for a sample whose face isn't there yet, in the band the sample has.
#[trial]
fn a_waiting_sample_shows_a_block_where_asked() {
    let waiting = |shows: bool| {
        let height = Rc::new(Cell::new(0.0));
        let seen = Rc::clone(&height);
        let mut fixture = Fixture::new(move |ui| {
            seen.set(FontSample::new("Sarabun: sample", SAMPLE, SampleFace::Missing, 24.0).shows_wait(shows).show(ui).rect.height());
        });
        fixture.settle();
        (blocks(&mut fixture), height.get())
    };
    let ((plain, height), (block, same)) = (waiting(false), waiting(true));
    assert_eq!(block, plain + 1);
    assert_eq!(same, height, "the row keeps its height when the sample comes");
}

/// A sample set smaller to stay in its band is cut only where it does not fit at that size.
#[trial]
fn a_sample_shrunk_to_its_band_is_not_cut_for_its_full_size() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let Some((face, _)) = faces(&catalog) else { return };
    let cut = |points: f32, band: f32, room: f32| {
        let (catalog, face) = (Arc::clone(&catalog), face.clone());
        let mut fixture = Fixture::new(move |ui| {
            let face = SampleFace::Face { catalog: &catalog, owner: Owner::Installed, face: &face };
            FontSample::new("Sarabun: sample", SAMPLE, face, points).band(band).show(ui);
        });
        fixture.host(host()).room(egui::vec2(room, 200.0)).settle();
        let cut = |shape: &Shape| matches!(shape, Shape::Text(text) if text.galley.job.text != SAMPLE || text.galley.elided);
        let shapes = fixture.frame_shapes();
        assert!(shapes.iter().any(|shape| matches!(shape, Shape::Text(_))), "the sample is drawn");
        shapes.iter().any(cut)
    };
    let (points, band, room) = (48.0, 48.0, 150.0);
    assert!(cut(points, points * 2.0, room), "at its full size it is wider than the room");
    assert!(!cut(points, band, room), "at the size its band leaves it, it fits");
}

/// A sample that is cut keeps its size where only the part past the cut would leave the band.
#[trial]
fn a_cut_sample_keeps_its_size_for_the_part_that_shows() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let Some((face, _)) = faces(&catalog) else { return };
    let size = |sample: &'static str, room: f32| {
        let (catalog, face) = (Arc::clone(&catalog), face.clone());
        let mut fixture = Fixture::new(move |ui| {
            let face = SampleFace::Face { catalog: &catalog, owner: Owner::Installed, face: &face };
            FontSample::new("Sarabun: sample", sample, face, 40.0).band(48.0).show(ui);
        });
        fixture.host(host()).room(egui::vec2(room, 200.0)).settle();
        let shapes = fixture.frame_shapes();
        shapes.iter().find_map(|shape| match shape {
            Shape::Text(text) => text.galley.job.sections.first().map(|section| section.format.font_id.size),
            _ => None,
        })
    };
    let plain = size("Hands Hands Hands Hands", 200.0);
    assert!(plain.is_some(), "the sample is drawn");
    // Marks stacked over a tall letter reach over the band.
    assert!(size("Hands Hands Hands ปี่ปี่", 2000.0) < plain, "whole, the marks set the size");
    assert_eq!(size("Hands Hands Hands ปี่ปี่", 200.0), plain);
}

/// A sample that is cut stays inside its band where each smaller size shows more of it that is taller.
#[trial]
fn a_cut_sample_stays_inside_its_band() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let Some((face, _)) = faces(&catalog) else { return };
    let mut sample = "n".repeat(20);
    for taller in ["H", "É", "Ấ", "ป่", "ปิ่", "ปี่", "ปื่"] {
        sample.push_str(&taller.repeat(3));
    }
    sample.push_str(&"n".repeat(40));
    for room in (400..900).step_by(5) {
        let (catalog, face, sample) = (Arc::clone(&catalog), face.clone(), sample.clone());
        let mut fixture = Fixture::new(move |ui| {
            let face = SampleFace::Face { catalog: &catalog, owner: Owner::Installed, face: &face };
            FontSample::new("Sarabun: sample", sample.as_str(), face, 48.0).band(40.0).show(ui);
        });
        fixture.host(host()).room(egui::vec2(room as f32, 200.0)).settle();
        let shapes = fixture.frame_shapes();
        let inks = shapes.iter().filter_map(|shape| match shape {
            Shape::Text(text) => Some(text.galley.mesh_bounds.translate(text.pos.to_vec2())),
            _ => None,
        });
        let inks: Vec<Rect> = inks.collect();
        assert!(!inks.is_empty() && inks.iter().all(|ink| ink.top() > -1.0 && ink.bottom() < 41.0), "{inks:?} in {room}");
    }
}

/// A sample with a line break shows its first line, as large as that line alone.
#[trial]
fn a_sample_of_two_lines_shows_the_first_at_its_size() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let Some((face, _)) = faces(&catalog) else { return };
    let drawn = |sample: &'static str| {
        let (catalog, face) = (Arc::clone(&catalog), face.clone());
        let mut fixture = Fixture::new(move |ui| {
            let face = SampleFace::Face { catalog: &catalog, owner: Owner::Installed, face: &face };
            FontSample::new("Sarabun: sample", sample, face, 24.0).show(ui);
        });
        fixture.host(host()).room(egui::vec2(400.0, 200.0)).settle();
        let shapes = fixture.frame_shapes();
        shapes.iter().find_map(|shape| match shape {
            Shape::Text(text) => text.galley.rows.first().map(|row| (text.galley.rows.len(), row.row.size.y)),
            _ => None,
        })
    };
    let one = drawn(SAMPLE);
    assert!(one.is_some(), "the sample is drawn");
    assert_eq!(drawn("Hamburg\nHamburg"), one);
}

#[trial]
fn the_banner_announces_an_unavailable_preview_again_when_its_list_opens_again() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let Some((_, large)) = faces(&catalog) else { return };
    // Whether the banner's list is open (a closed list fading out still shows it).
    let open = Rc::new(Cell::new(true));
    let opens = Rc::clone(&open);
    let mut kept = None;
    let mut fixture = Fixture::new(move |ui| {
        let face = SampleFace::Face { catalog: &catalog, owner: Owner::Installed, face: &large };
        FontPreviewBanner::new("Font preview: Sarabun", "Sarabun", SAMPLE, face, &mut kept).open(opens.get()).show(ui);
    });
    fixture.host(host()).settle().idle(3);
    assert_eq!(announced(&fixture), 1, "the banner announces the unavailable preview once");
    // Shown over a closed list for two frames, then the list opens again.
    open.set(false);
    fixture.idle(2);
    assert_eq!(announced(&fixture), 0, "a closed list announces nothing");
    open.set(true);
    fixture.settle().idle(3);
    assert_eq!(announced(&fixture), 1, "the list opened again announces it again, once");
}

/// The Classic theme, whose selected row is a dark fill under light text.
fn classic(fixture: &mut Fixture) -> &mut Fixture {
    let theme = ThemeId::parse("craft.classic");
    assert!(theme.is_ok(), "the Classic theme's id parses");
    if let Ok(theme) = theme {
        fixture.theme_id(theme);
    }
    fixture.theme(Mode::Light, Contrast::Standard)
}

/// The normal text color and the selected row's text color of the Classic theme.
fn classic_inks() -> (Color32, Color32) {
    let tokens = tokens_named("classic", Mode::Light, Contrast::Standard);
    (rgba_color(tokens.color.text.normal), rgba_color(tokens.color.text.on_selected))
}

/// The texts a frame of `fixture` paints, each with the rect it covers and its color.
fn painted_inks(fixture: &mut Fixture) -> Vec<(String, Rect, Color32)> {
    let shapes = fixture.frame_shapes();
    let mut pending: Vec<_> = shapes.iter().collect();
    let mut texts = Vec::new();
    while let Some(shape) = pending.pop() {
        match shape {
            Shape::Text(text) => {
                let section = text.galley.job.sections.first().map(|section| section.format.color).filter(|color| *color != Color32::PLACEHOLDER);
                let ink = text.override_text_color.or(section).unwrap_or(text.fallback_color);
                texts.push((text.galley.job.text.clone(), text.visual_bounding_rect(), ink));
            }
            Shape::Vec(children) => pending.extend(children),
            Shape::PaintChunk(children) => pending.extend(children.iter().map(|entry| &entry.shape)),
            _ => {}
        }
    }
    texts
}

#[trial]
fn an_unavailable_note_on_a_chosen_row_reads_in_the_rows_selected_ink() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let Some((_, large)) = faces(&catalog) else { return };
    let (normal, selected) = classic_inks();
    for (chosen, ink) in [(true, selected), (false, normal)] {
        let (catalog, large) = (Arc::clone(&catalog), large.clone());
        let mut fixture = Fixture::new(move |ui| {
            let face = SampleFace::Face { catalog: &catalog, owner: Owner::Installed, face: &large };
            FontSample::new("Sarabun: sample", SAMPLE, face, 24.0).chosen(chosen).show(ui);
        });
        classic(fixture.host(host())).settle().idle(1);
        let notes: Vec<_> = painted_inks(&mut fixture).into_iter().filter(|(text, ..)| text == UNAVAILABLE).map(|(.., ink)| ink).collect();
        assert_eq!(notes, vec![ink], "the note of a sample on a chosen row ({chosen}) reads in {ink:?}");
    }
}

#[trial]
fn the_pickers_selected_row_draws_its_sample_in_the_rows_selected_ink() {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let inter = include_bytes!("../../../../ui-contract/fonts/inter/Inter-Regular.ttf");
    assert!(catalog.add_bytes(inter.to_vec(), Source::Bundled, &Limits::default()).is_ok(), "bundled Inter loads");
    assert!(catalog.add_file(Path::new(SARABUN), Source::Bundled, &Limits::default()).is_ok(), "Sarabun loads");
    catalog.rescan();
    let (mut family, mut settings) = ("Inter".to_owned(), FontPickerSettings::default());
    let mut fixture = Fixture::new(move |ui| {
        FontPicker::new("Font family", Bind::bound(&mut family), &catalog).settings(Bind::bound(&mut settings)).show(ui);
    });
    classic(fixture.host(host()).in_room(Room::Window)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle().idle(3);
    // Each family row's sample, as a screen reader finds it: named "<family>: <sample text>", with its band.
    let samples = |fixture: &Fixture, family: &str| -> Vec<(Rect, String)> {
        let tree = fixture.tree();
        let prefix = format!("{family}: ");
        tree.keys()
            .into_iter()
            .filter(|key| tree.role_of(*key) == Some(Role::LABEL))
            .filter_map(|key| Some((tree.bounds_of(key)?, tree.name_of(key)?.strip_prefix(&prefix)?.to_owned())))
            .collect()
    };
    let (current, other) = (samples(&fixture, "Inter"), samples(&fixture, "Sarabun"));
    let texts = painted_inks(&mut fixture);
    // The ink of each sample text painted in its own band: a band that shows a note or nothing adds none.
    let inks = |bands: &[(Rect, String)]| -> Vec<Color32> {
        let drawn = |(text, rect, _): &&(String, Rect, Color32)| bands.iter().any(|(band, sample)| sample == text && band.contains(rect.center()));
        texts.iter().filter(drawn).map(|(.., ink)| *ink).collect()
    };
    let (normal, selected) = classic_inks();
    let (current_inks, other_inks) = (inks(&current), inks(&other));
    assert!(!current_inks.is_empty() && !other_inks.is_empty(), "both rows draw a sample: {current:?} {other:?} {texts:?}");
    assert!(current_inks.iter().all(|ink| *ink == selected), "the selected row's sample reads in {selected:?}: {current_inks:?}");
    assert!(other_inks.iter().all(|ink| *ink == normal), "another row's sample keeps {normal:?}: {other_inks:?}");
}
