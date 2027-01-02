//! The RAW Develop title names the shown raw's format after its place in the filmstrip or the selection count.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use craft_behavior::PixelSize;
use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::scopes::ClippingMask;
use craft_imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopSource, RawDevelopWorkspace, RawFilmItem, RawPreviewRequest, RawTarget};
use craft_imaging::ui::scopes::{ScopeFrame, ScopeReadout};
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::dialog::{DialogHost, HostedWorkspace};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::pending::Job;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, ColorImage, Key, Modifiers, Vec2};

const IMAGE: [u32; 2] = [400, 200];

/// A flat grey picture.
struct Grey;

impl RasterSource for Grey {
    fn size(&self) -> PixelSize {
        PixelSize::new(IMAGE[0], IMAGE[1])
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        (since == self.revision()).then(PixelRect::default)
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::from_gray(0x80));
    }
}

/// The app's side: one picture for before and after, Auto that changes nothing.
struct Source(Grey);

impl RawDevelopSource for Source {
    fn after(&self) -> &dyn RasterSource {
        &self.0
    }

    fn before(&self) -> &dyn RasterSource {
        &self.0
    }

    fn develop(&self, _: &RawPreviewRequest) -> Job<PreviewDone, String> {
        Job::new(|_, _| Ok(PreviewDone::new(Duration::from_millis(5))))
    }

    fn auto(&self, settings: &RawDevelopSettings) -> RawDevelopSettings {
        settings.clone()
    }

    fn scope(&self, _: bool, _: bool, _: Option<[f64; 2]>, show: &mut dyn FnMut(Option<ScopeFrame<'_>>)) {
        show(None);
    }

    fn clipping(&self) -> Option<(Arc<ClippingMask>, Revision)> {
        None
    }

    fn sample(&self, _: [f64; 2], _: bool, _: bool) -> Option<ScopeReadout> {
        None
    }

    fn has_selection(&self) -> bool {
        false
    }
}

/// The workspace over `open`, shown.
fn shown(open: RawDevelopOpen) -> Fixture {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let ran = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| ran.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Arc::new(Source(Grey))));
    fixture.idle(10);
    fixture
}

/// Whether a node of the accessibility tree is named with `text` in it.
fn shows(fixture: &Fixture, text: &str) -> bool {
    let tree = fixture.tree();
    tree.keys().into_iter().any(|key| tree.name_of(key).is_some_and(|name| name.contains(text)))
}

fn open(subject: &str, target: RawTarget) -> RawDevelopOpen {
    RawDevelopOpen::new(subject, PixelSize::new(IMAGE[0], IMAGE[1]), target, RawDevelopSettings::default())
}

#[trial]
fn the_title_names_the_format_with_one_and_several_raws_selected() {
    let items = ["img01.dng", "img02.dng"].into_iter().map(RawFilmItem::new).collect();
    let mut fixture = shown(open("img01.dng", RawTarget::OpenRaw).filmstrip(items, 0));
    assert!(shows(&fixture, "img01.dng (1 of 2) - DNG"));
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
    fixture.click(&canvas).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).idle(4);
    assert!(shows(&fixture, "img01.dng (2/2 Selected) - DNG"));
}

#[trial]
fn the_title_of_a_single_raw_names_its_format() {
    let fixture = shown(open("photo.nef", RawTarget::OpenRaw));
    assert!(shows(&fixture, "photo.nef - NEF"));
}

#[trial]
fn a_name_ending_in_a_dot_gets_no_format() {
    let fixture = shown(open("photo.", RawTarget::OpenRaw));
    assert!(shows(&fixture, "photo."));
    assert!(!shows(&fixture, "photo. - "));
}
