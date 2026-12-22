//! RAW Develop's filmstrip is a row under the preview until another orientation is chosen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawFilmstrip, RawTarget};
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, DialogResult, HostedWorkspace};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};

use super::raw_develop::{Hosted, Source, fixture, focus_canvas};

fn open_two(host: &Rc<RefCell<DialogHost>>) {
    let items = vec![RawFilmItem::new("a.CR3"), RawFilmItem::new("b.CR3")];
    let open = RawDevelopOpen::new("a.CR3", PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default())
        .demosaic(Demosaic::Ahd)
        .filmstrip(items, 0);
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
}

/// Whether the second raw's tile lies under the preview, and whether it lies at the preview's start side.
fn placed(fixture: &Fixture) -> (bool, bool) {
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview");
    let tile = fixture.by_label("b.CR3").expect("a tile");
    (tile.rect.min.y >= canvas.rect.max.y - 1.0, tile.rect.max.x <= canvas.rect.min.x + 1.0)
}

#[trial]
fn a_fresh_strip_runs_under_the_preview_and_a_chosen_column_is_kept() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    open_two(&host);
    fixture.idle(10);
    assert_eq!(placed(&fixture), (true, false), "a row under the preview");

    focus_canvas(&mut fixture);
    fixture.key(Key::F, Modifiers::COMMAND | Modifiers::SHIFT).idle(6);
    let cancel = fixture.by_label("Cancel").expect("Cancel");
    fixture.click(&cancel).idle(4);
    assert!(matches!(host.borrow_mut().take::<Hosted>(), Some(DialogResult::Cancel)));
    open_two(&host);
    fixture.idle(10);
    assert_eq!(placed(&fixture), (false, true), "the chosen column is kept for the next opening");
}

#[trial]
fn a_strip_shown_on_its_own_lays_its_tiles_in_a_row() {
    let items = vec![RawFilmItem::new("a.CR3"), RawFilmItem::new("b.CR3")];
    let mut current = 0_usize;
    let mut fixture = Fixture::new(move |ui| {
        let _ = RawFilmstrip::new(&items, Bind::bound(&mut current)).show(ui);
    });
    fixture.room(Vec2::new(1000.0, 400.0));
    fixture.idle(4);
    let first = fixture.by_label("a.CR3").expect("the first tile");
    let second = fixture.by_label("b.CR3").expect("the second tile");
    assert!(second.rect.min.x >= first.rect.max.x - 1.0, "the second tile follows the first along the row: {first:?} {second:?}");
    assert!(second.rect.min.y < first.rect.max.y, "and sits beside it, not under it: {first:?} {second:?}");
}
