//! RAW Develop's photo info under the histogram: the shown photo's camera, ISO speed, lens, aperture and shutter speed.
//!
//! Each trial opens the window once, which takes most of its time, and shows its photos one after the other.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawFilmMeta, RawTarget};
use craft_ui::dialog::{DialogHost, HostedWorkspace, StackDialog as _};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::Vec2;
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture};

/// The photo the issue measured: ISO 100, a 24-105 mm zoom at 24 mm, f/4, 1/100 s.
fn measured() -> RawFilmMeta {
    RawFilmMeta {
        camera: Some("Generic Camera 1".into()),
        iso: Some(100.0),
        focal_length: Some(24.0),
        focal_range: Some([24.0, 105.0]),
        aperture: Some(4.0),
        shutter: Some(0.01),
        ..RawFilmMeta::default()
    }
}

/// The workspace over one photo for each of `photos`, the first shown.
fn opened(target: RawTarget, photos: Vec<RawFilmMeta>) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    let items = photos.into_iter().enumerate().map(|(index, meta)| {
        let mut item = RawFilmItem::new(format!("{index}.CR3"));
        item.meta = meta;
        item
    });
    let open = RawDevelopOpen::new("0.CR3", PixelSize::new(400, 200), target, RawDevelopSettings::default())
        .demosaic(Demosaic::Ahd)
        .filmstrip(items.collect(), 0);
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
    fixture.idle(10);
    (host, fixture)
}

/// Shows photo `index`, as the app answers a filmstrip pick.
fn show(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, index: usize) {
    let settings = RawDevelopSettings::default();
    host.borrow_mut().get_mut::<Hosted>().expect("the workspace is open").workspace_mut().show_item(
        index,
        settings.clone(),
        settings,
        Some(Demosaic::Ahd),
    );
    fixture.idle(3);
}

/// The top of the controls: their first section.
fn controls_top(fixture: &Fixture) -> f32 {
    let tree = fixture.tree();
    let light = fixture.by_role(Role::GROUP).into_iter().find(|group| tree.name_of(group.node) == Some("Light"));
    light.expect("the first section of the controls").rect.top()
}

/// The photo info as a screen reader finds it: the texts standing between the histogram and the controls, from the
/// start edge.
fn photo_info(fixture: &Fixture) -> Vec<String> {
    let tree = fixture.tree();
    let histogram = fixture.by_label("Histogram").expect("the docked histogram").rect.bottom();
    let controls = controls_top(fixture);
    let between = |label: &Target| label.rect.top() >= histogram && label.rect.bottom() <= controls;
    let mut texts: Vec<Target> = fixture.by_role(Role::LABEL).into_iter().filter(between).collect();
    texts.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
    texts.into_iter().filter_map(|label| tree.name_of(label.node).map(str::to_owned)).collect()
}

fn fields(host: &Rc<RefCell<DialogHost>>) -> Value {
    host.borrow().get::<Hosted>().and_then(|dialog| dialog.json_fields()).unwrap_or(Value::Null)
}

#[trial]
fn the_photo_info_stands_under_the_histogram_as_the_issue_measured_it_while_the_controls_scroll() {
    let (_host, mut fixture) = opened(RawTarget::OpenRaw, vec![measured()]);
    assert_eq!(photo_info(&fixture), ["Generic Camera 1", "ISO 100", "24-105@24 mm", "f/4", "1/100s"]);

    // A window too low for the controls: the wheel scrolls them, and the row stays with the histogram.
    fixture.room(Vec2::new(1100.0, 600.0)).idle(4);
    let contrast = |fixture: &Fixture| {
        let tree = fixture.tree();
        fixture
            .by_role(Role::SLIDER)
            .into_iter()
            .find(|slider| tree.name_of(slider.node) == Some("Contrast"))
            .expect("the Contrast slider")
            .rect
            .top()
    };
    let (row, before) = (fixture.by_label("ISO 100").expect("the row").rect, contrast(&fixture));
    let light = fixture.by_label("Light").expect("the Light section").rect.center();
    fixture.frame(vec![pointer::moved(light)]).frame(vec![pointer::wheel(-160.0)]).idle(8);
    assert!(contrast(&fixture) < before, "the controls scroll");
    assert_eq!(fixture.by_label("ISO 100").map(|label| label.rect), Some(row), "the row keeps its place");
}

#[trial]
fn a_lens_without_a_range_shows_its_focal_length_and_a_missing_value_is_left_out() {
    let photos = vec![
        // The issue's second measurement: a focal length of 35 mm without a lens range.
        RawFilmMeta { focal_length: Some(35.0), shutter: Some(0.01), ..RawFilmMeta::default() },
        // A lens whose two ends are one focal length is no zoom.
        RawFilmMeta { focal_length: Some(35.0), focal_range: Some([35.0, 35.0]), ..RawFilmMeta::default() },
        // A value that is no number above zero, or a blank name, is a missing one.
        RawFilmMeta { camera: Some("  ".into()), iso: Some(0.0), aperture: Some(f64::NAN), shutter: Some(-1.0), ..measured() },
        RawFilmMeta::default(),
    ];
    let (host, mut fixture) = opened(RawTarget::OpenRaw, photos);
    assert_eq!(photo_info(&fixture), ["35 mm", "1/100s"], "no camera, ISO speed or aperture: only what the photo has");
    show(&host, &mut fixture, 1);
    assert_eq!(photo_info(&fixture), ["35 mm"]);
    show(&host, &mut fixture, 2);
    assert_eq!(photo_info(&fixture), ["24-105@24 mm"]);
    let row = fixture.by_label("24-105@24 mm").expect("the row").rect.top();
    show(&host, &mut fixture, 3);
    assert!(photo_info(&fixture).is_empty(), "a photo without any of it has no row");
    assert_eq!(controls_top(&fixture), row, "and the controls stand where the row stood");
    assert_eq!(fields(&host).get("photoInfo"), None, "and the automation reply has no field for it");
}

#[trial]
fn a_shutter_speed_that_is_no_fraction_of_a_second_reads_in_seconds() {
    // A third and a sixth of a second as Exif's `3333/10000` and `1667/10000`, one a little short and one a little
    // long; one second, which is no fraction; and two times that need rounding, one over a second and one between two
    // fractions.
    let speeds = [0.3333, 0.1667, 1.0, 10.0 / 3.0, 1.0 / 2.8];
    let (host, mut fixture) =
        opened(RawTarget::OpenRaw, speeds.map(|seconds| RawFilmMeta { shutter: Some(seconds), ..RawFilmMeta::default() }).to_vec());
    assert_eq!(photo_info(&fixture), ["1/3s"]);
    show(&host, &mut fixture, 1);
    assert_eq!(photo_info(&fixture), ["1/6s"]);
    // Four digits in all, as craft-metadata writes a shutter speed, and no zeros after them.
    for (index, digits, longer) in [(2, "1", "1."), (3, "3.333", "3.3333"), (4, "0.3571", "0.35714")] {
        show(&host, &mut fixture, index);
        let text = photo_info(&fixture).concat();
        assert!(text.contains(digits) && !text.contains('/'), "{digits} s is no fraction of a second: {text}");
        assert!(!text.contains(longer), "the seconds are rounded to {digits}: {text}");
    }
}

#[trial]
fn the_photo_info_and_its_automation_field_follow_the_photo_shown() {
    let second = RawFilmMeta {
        camera: Some("Generic Camera 2".into()),
        iso: Some(400.0),
        focal_length: Some(35.0),
        aperture: Some(8.0),
        shutter: Some(0.004),
        ..RawFilmMeta::default()
    };
    let (host, mut fixture) = opened(RawTarget::OpenRaw, vec![measured(), second]);
    let first =
        json!({"camera": "Generic Camera 1", "iso": 100.0, "focalLength": 24.0, "focalRange": [24.0, 105.0], "aperture": 4.0, "shutterSpeed": 0.01});
    assert_eq!(fields(&host)["photoInfo"], first, "the values the row shows, as numbers");

    show(&host, &mut fixture, 1);
    let shown = photo_info(&fixture);
    assert!(shown.iter().any(|text| text == "Generic Camera 2") && !shown.iter().any(|text| text == "ISO 100"), "the row follows: {shown:?}");
    let second = json!({"camera": "Generic Camera 2", "iso": 400.0, "focalLength": 35.0, "aperture": 8.0, "shutterSpeed": 0.004});
    assert_eq!(fields(&host)["photoInfo"], second, "and so does the field, without the range the second lens lacks");
}

#[trial]
fn only_raws_being_opened_show_and_report_the_photo_info_and_a_filter_with_the_same_data_does_not() {
    let (host, fixture) = opened(RawTarget::OpenRaw, vec![measured()]);
    assert!(!photo_info(&fixture).is_empty() && fields(&host).get("photoInfo").is_some(), "a raw being opened has both");
    let (host, fixture) = opened(RawTarget::Filter, vec![measured()]);
    assert!(photo_info(&fixture).is_empty(), "a filter has no photo");
    assert_eq!(fields(&host).get("photoInfo"), None);
}
