//! PhotoCraft #17884: interpolation is a visible captioned field, not only a named select.

use std::{cell::RefCell, rc::Rc};

use craft_behavior::{geometry::quad::BoxState, kurbo::Rect};
use craft_draw::ui::transform::{Interpolation, TransformFields, TransformGroups, TransformRow};
use craft_ui::{
    bars::{Bar, BarKind},
    contract::{Bind, Show as _, ShowContainer as _},
    testing::{Fixture, trial},
};

fn fixture(width: f32, groups: TransformGroups) -> (Fixture, Rc<RefCell<Vec<Interpolation>>>) {
    let start = Rect::new(0.0, 0.0, 200.0, 100.0);
    let mut row = TransformRow::new(BoxState::from_rect(start), 0.0);
    let mut linked = true;
    let mut interpolation = Interpolation::Bicubic;
    let changes = Rc::new(RefCell::new(Vec::new()));
    let shown = changes.clone();
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Transform", BarKind::Options).show(ui, |ui, _| {
            let out = TransformFields::new("Transform", Bind::bound(&mut row), start, Bind::bound(&mut linked))
                .bar()
                .groups(groups)
                .interpolation(Bind::bound(&mut interpolation))
                .show(ui);
            if let Some(value) = out.interpolation {
                shown.borrow_mut().push(value);
            }
        });
    });
    fixture.room(egui::vec2(width, 160.0)).settle();
    (fixture, changes)
}

fn caption(fixture: &Fixture, name: &str) -> egui::Rect {
    let texts = fixture.texts();
    let text = texts.iter().find(|text| text.text == name || text.text == format!("{name}:")).unwrap_or_else(|| panic!("visible {name} caption"));
    if text.text == name {
        assert!(
            texts.iter().any(|colon| colon.text.trim() == ":"
                && colon.rect.left() >= text.rect.right() - 1.0
                && colon.rect.left() <= text.rect.right() + 8.0
                && (colon.rect.center().y - text.rect.center().y).abs() < 2.0),
            "{name} has the form caption's colon"
        );
    }
    text.rect
}

#[trial]
fn interpolation_caption_precedes_its_select_after_vertical_skew() {
    let (fixture, _) = fixture(1500.0, TransformGroups::ALL);
    let caption = caption(&fixture, "Interpolation");
    let select = fixture.by_label("Interpolation").expect("the select keeps its accessible name").rect;
    let vertical = fixture.by_label("Vertical skew").expect("vertical skew").rect;
    assert!(vertical.right() <= caption.left() && caption.right() <= select.left() + 1.0, "skew, caption and menu stay in order");
}

#[trial]
fn interpolation_uses_the_same_caption_layout_as_position_fields_in_less_room() {
    let mut groups = TransformGroups::NONE;
    groups.position = true;
    groups.interpolation = true;
    for width in [420.0, 640.0] {
        let (fixture, _) = fixture(width, groups);
        for (glyph, name) in [("X", "X position"), ("Y", "Y position"), ("Interpolation", "Interpolation")] {
            let label = caption(&fixture, glyph);
            let control = fixture.by_label(name).expect("captioned control").rect;
            assert!(label.right() <= control.left() + 1.0, "{glyph} keeps its beside label in {width}px");
        }
    }
}

#[trial]
fn caption_keeps_the_existing_interpolation_choices_and_selection() {
    let (mut fixture, changes) = fixture(1500.0, TransformGroups::ALL);
    let select = fixture.by_label("Interpolation").expect("interpolation select");
    fixture.click(&select).settle();
    for name in ["Nearest Neighbor", "Bilinear", "Bicubic"] {
        assert!(fixture.by_label(name).is_some(), "existing menu choice {name}");
    }
    let choice = fixture.by_label("Bilinear").expect("Bilinear choice");
    fixture.click(&choice).settle();
    assert_eq!(changes.borrow().last(), Some(&Interpolation::Bilinear));
}
