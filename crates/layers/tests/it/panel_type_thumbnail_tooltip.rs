//! The tooltip of a type layer's T thumbnail (photocraft#27148): resting on it says what it stands for, the other
//! thumbnails show none, and the row still drags from it while the tooltip shows.

use craft_layers::testing;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, MaskInfo, ThumbBadge};
use craft_ui::contract::Tracked;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);
const TIP: &str = "Indicates text layer";

type Events = Rc<RefCell<Vec<LayersEvent<u32>>>>;

/// The panel over `layers`, top first, and what it reports.
fn rig(layers: &[LayerInfo]) -> (Fixture, Events) {
    let mut tree = FakeLayers::default();
    for info in layers {
        tree.add(None, info.clone(), false);
    }
    let tree = Tracked::new(tree);
    let events = Events::default();
    let seen = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        let out = LayersPanel::new(&tree).show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(PANEL);
    fixture.settle();
    (fixture, events)
}

/// The middle of the thumbnail of `info`'s row that shows `part`.
fn thumb(fixture: &Fixture, info: &LayerInfo, part: LayerPart) -> Pos2 {
    let row = fixture.by_label(&info.name).unwrap_or_else(|| panic!("no row {}", info.name)).node.into();
    testing::thumb_rect(fixture.ctx(), row, info, part).unwrap_or_else(|| panic!("{} shows no {part:?}", info.name)).center()
}

/// Rests the pointer at `at` for the tooltip's delay; whether the type tooltip shows then.
fn tip_at(fixture: &mut Fixture, at: Pos2) -> bool {
    fixture.frame(vec![moved(at)]);
    fixture.advance(DELAY);
    fixture.settle();
    fixture.texts().iter().any(|run| run.text == TIP)
}

/// Only the T thumbnail of a type layer shows the tooltip: not its mask's, not one with the missing-font badge, not
/// another kind's.
#[trial]
fn only_a_type_layers_own_thumbnail_shows_the_tooltip() {
    let mut title = LayerInfo::new("Title", LayerKind::Text);
    title.masks.push(MaskInfo::new(LayerPart::LayerMask, true, true));
    let mut missing = LayerInfo::new("Old Title", LayerKind::Text);
    missing.thumb_badge = Some(ThumbBadge::MissingFont);
    let kinds = [LayerKind::Pixel, LayerKind::Shape, LayerKind::SmartObject, LayerKind::Adjustment, LayerKind::Group];
    let others: Vec<LayerInfo> = kinds.into_iter().map(|kind| LayerInfo::new(format!("{kind:?} row"), kind)).collect();
    let mut layers = vec![title.clone(), missing.clone()];
    layers.extend(others.iter().cloned());

    let at_rest = |info: &LayerInfo, part| {
        let (mut fixture, _) = rig(&layers);
        let at = thumb(&fixture, info, part);
        tip_at(&mut fixture, at)
    };
    assert!(at_rest(&title, LayerPart::Pixels), "the T thumbnail shows {TIP:?}");
    assert!(!at_rest(&title, LayerPart::LayerMask), "the type layer's mask thumbnail shows none");
    for info in others.iter().chain([&missing]) {
        assert!(!at_rest(info, LayerPart::Pixels), "the thumbnail of {} shows none", info.name);
    }
}

/// A drag that starts on the T thumbnail while its tooltip shows still moves the layer's row.
#[trial]
fn the_row_still_drags_from_the_thumbnail_under_its_tooltip() {
    let title = LayerInfo::new("Title", LayerKind::Text);
    let below = LayerInfo::new("Photo", LayerKind::Pixel);
    let (mut fixture, events) = rig(&[title.clone(), below.clone(), LayerInfo::new("Paper", LayerKind::Pixel)]);
    let from = thumb(&fixture, &title, LayerPart::Pixels);
    let row = fixture.by_label(&below.name).expect("the row below").rect;
    assert!(tip_at(&mut fixture, from), "the tooltip shows before the drag");
    fixture.drag_at(from, Vec2::new(0.0, row.bottom() - 2.0 - from.y)).settle();
    let events = events.borrow();
    assert!(events.iter().any(|event| matches!(event, LayersEvent::Drop(_))), "the drag moves the row: {events:?}");
}
