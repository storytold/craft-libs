//! RAW Develop's edited badge on the filmstrip's and the grid view's tiles.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawTarget};
use craft_ui::dialog::{DialogHost, HostedWorkspace};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

use super::raw_develop::{Source, fixture, focus_canvas};

/// Each tile of the edited photo holds one "Edited" badge, and no other tile holds one.
fn check_badges(fixture: &Fixture, view: &str) {
    let tree = fixture.tree();
    let badges: Vec<_> = tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Edited")).filter_map(|key| tree.bounds_of(key)).collect();
    let tiles = fixture.by_role(Role::LIST_ITEM);
    let mut edited_tiles = 0;
    for tile in tiles {
        let Some(name) = tree.name_of(tile.node) else { continue };
        let held = badges.iter().filter(|badge| tile.rect.contains(badge.center())).count();
        if name.starts_with("IMG_0001.CR3") {
            edited_tiles += 1;
            assert_eq!(held, 1, "the edited photo's tile shows the badge in the {view}");
        } else if name.starts_with("IMG_0002.CR3") {
            assert_eq!(held, 0, "an unedited photo's tile shows none in the {view}");
        }
    }
    assert!(edited_tiles > 0, "the {view} shows the edited photo");
}

#[trial]
fn an_edited_photo_shows_a_badge_in_the_filmstrip_and_the_grid_view() {
    let mut edited = RawFilmItem::new("IMG_0001.CR3");
    edited.edited = true;
    let items = vec![edited, RawFilmItem::new("IMG_0002.CR3")];
    let open = RawDevelopOpen::new("IMG_0001.CR3", PixelSize::new(600, 400), RawTarget::OpenRaw, RawDevelopSettings::default())
        .demosaic(Demosaic::Ahd)
        .filmstrip(items, 0);
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
    fixture.idle(10);
    check_badges(&fixture, "filmstrip");

    focus_canvas(&mut fixture);
    fixture.key(Key::G, Modifiers::NONE).idle(4);
    check_badges(&fixture, "grid view");
}
