//! `PaintChip`'s menu mark, the arrow after the well that is part of the chip, its swatch size, its ring and the
//! mark of a mixed paint.

use craft_behavior::{EditEvent, Mixed};
use craft_color_ui::ui::{GradientPreview, Paint, PaintChip, PaintChipSize};
use craft_theme::Srgba;
use craft_ui::buttons::PopupMark;
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::primitives::MixedMark;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Every shape of the frame, groups opened.
fn flat(shapes: Vec<Shape>) -> Vec<Shape> {
    shapes.into_iter().flat_map(|shape| if let Shape::Vec(inner) = shape { flat(inner) } else { vec![shape] }).collect()
}

/// A ring chip wider than it is high keeps an open middle: the hole inside the band is at least a third of the chip's
/// height, and the band is as thick at the sides as at the top and bottom. Checked for a solid paint, drawn as a band
/// of the colour, and for a gradient, whose middle is covered by the surface the chip sits on.
#[trial]
fn a_wide_ring_chip_keeps_an_open_middle() {
    let gradient = GradientPreview::new(vec![(0.0, Srgba::rgb(0.2, 0.4, 0.8)), (1.0, Srgba::WHITE)]);
    for paint in [Paint::Solid(Srgba::rgb(0.2, 0.4, 0.8)), Paint::Gradient(gradient)] {
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = paint.clone();
            let _ = PaintChip::new("Stroke", Bind::bound(&mut paint), Srgba::BLACK).ring(true).show(ui);
        });
        fixture.settle();
        let well = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well").rect;
        assert!(well.width() > well.height(), "the chip is wider than it is high");
        // The hole is the smallest rect drawn round the well's centre.
        let hole = flat(fixture.frame_shapes())
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) => Some(rect.rect),
                _ => None,
            })
            .filter(|rect: &Rect| rect.center().distance(well.center()) < 0.5 && rect.width() < well.width() - 2.0)
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .expect("a hole inside the band");
        assert!(hole.height() >= well.height() / 3.0, "the hole is {:?} in a {:?} well", hole.size(), well.size());
        let (side, top) = (hole.left() - well.left(), hole.top() - well.top());
        assert!((side - top).abs() < 0.5, "the band is {side} at the sides and {top} at the top");
    }
}

/// A click on the menu mark, past the well, opens the chip's popover, as a click on the well does.
#[trial]
fn a_click_on_the_menu_mark_opens_the_popover() {
    let mut fixture = Fixture::new(|ui| {
        let mut paint = Paint::Solid(Srgba::rgb(0.2, 0.4, 0.8));
        let _ = PaintChip::new("Fill", Bind::bound(&mut paint), Srgba::BLACK).popup_mark(PopupMark::Menu).show(ui);
    });
    fixture.settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well");
    // The mark's room is at the chip's end edge, past the well.
    fixture.click_at(egui::pos2(chip.rect.right() - 2.0, chip.rect.center().y)).idle(4);
    assert!(!fixture.by_role(Role::RADIO_BUTTON).is_empty(), "the popover's kind switch shows");
}

/// A host that stores only the chip's sRGB paint can echo each preview without interrupting the drag.
#[trial]
fn a_solid_paint_drag_survives_srgb_host_echoes() {
    let color = Rc::new(Cell::new(Srgba::BLACK));
    let updates = Rc::new(Cell::new(0));
    let (host, seen) = (Rc::clone(&color), Rc::clone(&updates));
    let (committed, canceled) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
    let (commit_seen, cancel_seen) = (Rc::clone(&committed), Rc::clone(&canceled));
    let mut fixture = Fixture::new(move |ui| {
        let out = PaintChip::new("Fill", Bind::given(Paint::Solid(host.get())), Srgba::BLACK).show(ui);
        for event in &out.edit.events {
            match event {
                EditEvent::Commit { .. } => commit_seen.set(true),
                EditEvent::Cancel { reason, .. } => cancel_seen.set(Some(*reason)),
                _ => {}
            }
            if let Some(Paint::Solid(next)) = event.landed()
                && *next != host.get()
            {
                host.set(*next);
                if matches!(event, EditEvent::Update { .. }) {
                    seen.set(seen.get() + 1);
                }
            }
        }
    });
    fixture.room(egui::vec2(600.0, 700.0));
    fixture.settle();
    let chip = fixture.by_label("Fill").expect("the paint chip");
    fixture.click(&chip).idle(4);
    let area = fixture.by_label("Saturation and brightness").expect("the colour field").rect;
    let start = area.min + area.size() * 0.2;
    fixture.drag_at_pausing(start, area.size() * 0.6, |_| {
        assert!(updates.get() > 1, "the host received multiple colour changes before release");
    });
    assert_eq!(canceled.get(), None, "the drag is not canceled");
    assert!(committed.get(), "the drag reaches its commit");
}

/// A host that stores the colour to 8 bits per channel still gets the same drag: its rounded echo is the picker's own
/// colour, so the drag is not canceled and the picker keeps its model values.
#[trial]
fn a_solid_paint_drag_survives_host_echoes_rounded_to_8_bits() {
    let color = Rc::new(Cell::new(Srgba::BLACK));
    let (host, canceled) = (Rc::clone(&color), Rc::new(Cell::new(None)));
    let (committed, cancel_seen) = (Rc::new(Cell::new(false)), Rc::clone(&canceled));
    let commit_seen = Rc::clone(&committed);
    let mut fixture = Fixture::new(move |ui| {
        let out = PaintChip::new("Fill", Bind::given(Paint::Solid(host.get())), Srgba::BLACK).show(ui);
        for event in &out.edit.events {
            match event {
                EditEvent::Commit { .. } => commit_seen.set(true),
                EditEvent::Cancel { reason, .. } => cancel_seen.set(Some(*reason)),
                _ => {}
            }
            if let Some(Paint::Solid(next)) = event.landed() {
                host.set(Srgba::from(next.to_rgba()));
            }
        }
    });
    fixture.room(egui::vec2(600.0, 700.0));
    fixture.settle();
    let chip = fixture.by_label("Fill").expect("the paint chip");
    fixture.click(&chip).idle(4);
    let area = fixture.by_label("Saturation and brightness").expect("the colour field").rect;
    let start = area.min + area.size() * 0.2;
    fixture.drag_at_pausing(start, area.size() * 0.6, |_| {});
    assert_eq!(canceled.get(), None, "the drag is not canceled");
    assert!(committed.get(), "the drag reaches its commit");
}

/// Three swatch chips a tight gap apart fit across a one-column tool rail's cell, `size.rail.button` less a tight gap.
#[trial]
fn three_swatch_chips_a_tight_gap_apart_fit_a_rail_cell() {
    use craft_ui::contract::{Gap, ShowContainer as _};
    use craft_ui::layout_components::Row;
    use craft_ui::runtime::env::Env;
    let cell = Rc::new(Cell::new(0.0_f32));
    let seen = Rc::clone(&cell);
    let mut fixture = Fixture::new(move |ui| {
        let env = Env::of(ui);
        let tokens = env.tokens.tokens();
        seen.set(tokens.size.rail.button - tokens.space.gap.tight);
        Row::new().gap(Gap::Tight).show(ui, |ui, _| {
            for label in ["Color", "Gradient", "None"] {
                let mut paint = Paint::None;
                let _ = PaintChip::new(label, Bind::bound(&mut paint), Srgba::BLACK).chip_size(PaintChipSize::Swatch).show(ui);
            }
        });
    });
    fixture.settle();
    let chips: Vec<Rect> = fixture.by_role(Role::COLOR_WELL).iter().map(|n| n.rect).collect();
    assert_eq!(chips.len(), 3, "three chips: {chips:?}");
    let span = chips[2].right() - chips[0].left();
    assert!(span <= cell.get() + 0.01, "the row {span} fits the cell {}: {chips:?}", cell.get());
    assert!(chips.windows(2).all(|w| w[0].right() <= w[1].left()), "apart: {chips:?}");
}

/// A display-only chip offers no click or focus, opens nothing on a click and reports no click, and keeps its name and
/// value.
#[trial]
fn a_display_only_chip_offers_no_click_or_focus_and_keeps_its_value() {
    use craft_ui::testing::access::Declared;
    let clicked = Rc::new(Cell::new(false));
    let seen = Rc::clone(&clicked);
    let mut fixture = Fixture::new(move |ui| {
        let mut paint = Paint::Solid(Srgba::WHITE);
        let out = PaintChip::new("Background", Bind::bound(&mut paint), Srgba::BLACK).popover(false).display_only().show(ui);
        seen.set(seen.get() || out.clicked.is_some());
    });
    fixture.settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well");
    let tree = fixture.tree();
    assert!(!tree.declares_key(chip.node, Declared::Click), "no click is offered");
    assert!(!tree.declares_key(chip.node, Declared::Focus), "no focus is offered");
    assert!(!tree.is_disabled_key(chip.node), "the chip is not disabled");
    assert_eq!(tree.name_of(chip.node), Some("Background"));
    assert_eq!(tree.value_of(chip.node), Some(Srgba::WHITE.to_hex().as_str()));
    fixture.click(&chip).idle(4);
    assert!(!clicked.get(), "no click is reported");
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "no popover opens");
}

/// A display-only chip with the popover left on advertises no popup and opens none on a click.
#[trial]
fn a_display_only_chip_with_the_default_popover_advertises_no_popup() {
    let mut fixture = Fixture::new(|ui| {
        let _ = PaintChip::new("Background", Bind::given(Paint::Solid(Srgba::WHITE)), Srgba::BLACK).display_only().show(ui);
    });
    fixture.settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well");
    assert_eq!(fixture.tree().has_popup_of(chip.node), None);
    fixture.click(&chip).idle(4);
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "no popover opens");
}

/// A chip that becomes display-only during a picker drag reports the drag canceled and closes the picker, which does
/// not come back when the chip opens one again.
#[trial]
fn switching_to_display_only_cancels_a_picker_drag() {
    let original = Paint::Solid(Srgba::rgb(0.2, 0.4, 0.8));
    let paint = Rc::new(RefCell::new(original.clone()));
    let bound = Rc::clone(&paint);
    let display_only = Rc::new(Cell::new(false));
    let mode = Rc::clone(&display_only);
    let canceled = Rc::new(Cell::new(false));
    let seen = Rc::clone(&canceled);
    let mut fixture = Fixture::new(move |ui| {
        let mut paint = bound.borrow_mut();
        let chip = PaintChip::new("Fill", Bind::bound(&mut *paint), Srgba::BLACK);
        let out = if mode.get() { chip.display_only() } else { chip }.show(ui);
        seen.set(seen.get() || out.edit.events.iter().any(|event| matches!(event, craft_behavior::EditEvent::Cancel { .. })));
    });
    fixture.room(egui::vec2(700.0, 700.0)).settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a color well");
    fixture.click(&chip).idle(4);
    let area = fixture.by_label("Saturation and brightness").expect("the picker area").rect;
    fixture.drag_hold_at(area.center(), egui::vec2(area.width() * 0.2, 0.0));
    assert_ne!(*paint.borrow(), original, "the drag writes a preview to the binding");
    display_only.set(true);
    fixture.idle(1);
    assert!(canceled.get(), "the drag reports a cancellation");
    fixture.release_at(area.center()).idle(4);
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "the picker closes");
    display_only.set(false);
    fixture.idle(4);
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "the picker stays closed once the chip opens one again");
}

/// A display-only chip draws the same shapes as an enabled chip of the same paint, not the faded disabled look.
#[trial]
fn a_display_only_chip_draws_as_an_enabled_chip() {
    let draw = |display_only: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = Paint::Solid(Srgba::WHITE);
            let chip = PaintChip::new("Background", Bind::bound(&mut paint), Srgba::BLACK).popover(false);
            let _ = if display_only { chip.display_only() } else { chip }.show(ui);
        });
        fixture.settle();
        format!("{:?}", flat(fixture.frame_shapes()))
    };
    assert_eq!(draw(true), draw(false), "the display-only chip draws as the enabled one");
}

/// A display-only chip with a menu mark draws no mark and keeps no room for it: it is as wide as a chip without one.
#[trial]
fn a_display_only_chip_draws_no_menu_mark() {
    let width = |mark: PopupMark, display_only: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let mut paint = Paint::Solid(Srgba::WHITE);
            let chip = PaintChip::new("Background", Bind::bound(&mut paint), Srgba::BLACK).popup_mark(mark);
            let _ = if display_only { chip.display_only() } else { chip }.show(ui);
        });
        fixture.settle();
        fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well").rect.width()
    };
    assert!(width(PopupMark::Menu, false) > width(PopupMark::None, false), "an interactive chip keeps room for its mark");
    assert_eq!(width(PopupMark::Menu, true), width(PopupMark::None, true), "a display-only chip keeps none");
}

/// A swatch chip opens no popover: a click reports its modifiers for the host's command.
#[trial]
fn a_click_on_a_swatch_chip_opens_nothing_and_reports_the_click() {
    let clicked = Rc::new(Cell::new(false));
    let seen = Rc::clone(&clicked);
    let mut fixture = Fixture::new(move |ui| {
        let mut paint = Paint::None;
        let out = PaintChip::new("None", Bind::bound(&mut paint), Srgba::BLACK).chip_size(PaintChipSize::Swatch).show(ui);
        seen.set(seen.get() || out.clicked.is_some());
    });
    fixture.settle();
    let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well");
    fixture.click(&chip).idle(4);
    assert!(clicked.get(), "the click is reported");
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "no popover opens");
}

/// A chip of a mixed paint shows the dash unless `mixed_mark` asks for the question mark, which it draws inside its
/// well.
#[trial]
fn a_mixed_chip_shows_the_mark_it_is_given() {
    for (mark, expected) in [(MixedMark::Dash, 0), (MixedMark::Question, 1)] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = PaintChip::new("Fill", Bind::given(Mixed::<Paint>::Mixed), Srgba::BLACK).popover(false).mixed_mark(mark).show(ui);
        });
        fixture.settle();
        let chip = fixture.by_role(Role::COLOR_WELL).first().copied().expect("the chip is a colour well").rect;
        let marks = flat(fixture.frame_shapes())
            .into_iter()
            .filter(|shape| {
                matches!(shape, Shape::Text(text) if text.galley.text() == "?"
                    && chip.contains(Rect::from_min_size(text.pos, text.galley.size()).center()))
            })
            .count();
        assert_eq!(marks, expected, "{mark:?}: the question marks inside the chip");
    }
}
