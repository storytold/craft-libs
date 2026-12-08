//! `BlendPair`: its two controls share a narrow cell in either arrangement, and its opacity edits reach the host.

use craft_layers::ui::blend_pair::{BlendArrangement, BlendPair, BlendPairWords};
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::rows::LayerPropertyEdit;
use craft_layers::ui::tree::LayerTree as _;
use craft_ui::contract::Show as _;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A cell narrower than a panel row, so the two controls have little room to share.
const CELL: f32 = 160.0;

/// What the pair belongs to.
const OWNER: &str = "Layer 1";

/// The opacity the layer starts at.
const START: f64 = 80.0;

#[trial]
fn both_arrangements_keep_the_mode_and_the_opacity_apart_inside_the_cell() {
    for arrangement in [BlendArrangement::Stacked, BlendArrangement::Inline] {
        let modes = FakeLayers::sample().blend_modes(false, "normal");
        let opacity = Rc::new(Cell::new(START));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let cell = Rc::new(Cell::new(Rect::NOTHING));
        let mut fixture = Fixture::new({
            let (opacity, edits, cell) = (Rc::clone(&opacity), Rc::clone(&edits), Rc::clone(&cell));
            move |ui| {
                ui.set_width(CELL);
                cell.set(ui.max_rect());
                let out = BlendPair::new(modes.clone(), "normal", opacity.get()).arrangement(arrangement).name(OWNER).show(ui);
                for event in &out.events {
                    if let LayerPropertyEdit::Opacity(edit) = event
                        && let Some(value) = edit.value()
                    {
                        opacity.set(*value);
                    }
                }
                edits.borrow_mut().extend(out.events);
            }
        });
        fixture.settle();
        let cell = cell.get();
        let words = BlendPairWords::default();
        let mode = fixture.by_label(&words.blend_mode_of.fill(&[("owner", OWNER)]).to_string()).expect("the select is named after its owner");
        let field = fixture.by_label(&words.opacity_of.fill(&[("owner", OWNER)]).to_string()).expect("the opacity field is named after its owner");
        let inside = |rect: Rect| rect.min.x >= cell.min.x - 0.5 && rect.max.x <= cell.max.x + 0.5;
        assert!(
            inside(mode.rect) && inside(field.rect),
            "{arrangement:?}: both controls stay in the cell {cell:?}: {:?}, {:?}",
            mode.rect,
            field.rect
        );
        assert!(!mode.rect.intersect(field.rect).is_positive(), "{arrangement:?}: the controls do not overlap: {:?}, {:?}", mode.rect, field.rect);
        match arrangement {
            BlendArrangement::Stacked => assert!(mode.rect.max.y <= field.rect.min.y + 0.5, "the select sits above the field"),
            _ => assert!(mode.rect.max.x <= field.rect.min.x + 0.5, "the select sits before the field"),
        }

        // A click into the field's text, then an arrow step: a typed-kind `Set` the host applies.
        fixture.click_at(field.rect.left_center() + vec2(field.rect.height() / 2.0, 0.0));
        fixture.key(Key::ArrowUp, Modifiers::NONE);
        fixture.idle(2);
        let seen = edits.borrow();
        assert!(seen.iter().any(|edit| matches!(edit, LayerPropertyEdit::Opacity(_))), "{arrangement:?}: the step is an opacity edit: {seen:?}");
        assert!(
            !seen.iter().any(|edit| matches!(edit, LayerPropertyEdit::Blend(_))),
            "{arrangement:?}: the field's step leaves the mode alone: {seen:?}"
        );
        assert!(opacity.get() > START, "{arrangement:?}: the step raises the opacity: {}", opacity.get());
    }
}
