//! The looks that keep the accent to an edge and a tint: `ActiveLook::Tint` and `InlineInk::Normal`.

use craft_behavior::IconId;
use craft_ui::buttons::{ActiveLook, IconButton};
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{FieldLook, InlineInk, NumberField};
use egui::{Color32, Id, Rect, Shape, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// The frame's filled rects
fn fills(fixture: &mut Fixture) -> Vec<(Rect, Color32)> {
    let filled = |shape: &Shape| match shape {
        Shape::Rect(rect) if rect.fill.a() > 0 => Some((rect.rect, rect.fill)),
        _ => None,
    };
    fixture.frame_shapes().iter().filter_map(filled).collect()
}

/// A button that is on lies on the accent's tint over the panel: between the two, and neither
#[trial]
fn a_button_that_is_on_lies_on_a_tint_of_the_accent() {
    let colors = Rc::new(Cell::new((Color32::TRANSPARENT, Color32::TRANSPARENT)));
    let seen = colors.clone();
    let mut fixture = Fixture::new(move |ui| {
        let env = Env::of(ui);
        let color = &env.tokens.color;
        seen.set((craft_ui::style::rgba_color(color.accent.indicator), craft_ui::style::rgba_color(color.surface.panel)));
        IconButton::new(IconId::new("bookmark")).label("Bookmarks").selected(true).show(ui);
    });
    fixture.root_value(ActiveLook::Tint);
    fixture.room(vec2(120.0, 80.0)).settle();

    let (accent, panel) = colors.get();
    let between = |fill: Color32| {
        let inside = |at: u8, a: u8, b: u8| (a.min(b)..=a.max(b)).contains(&at);
        fill != accent && fill != panel && inside(fill.r(), accent.r(), panel.r()) && inside(fill.b(), accent.b(), panel.b())
    };
    let fills = fills(&mut fixture);
    assert!(fills.iter().any(|(_, fill)| between(*fill)), "a plate between {accent:?} and {panel:?}: {fills:?}");
}

/// A strip of words stands in one box under the tint, and in none by default
#[trial]
fn words_share_one_box() {
    let boxed = |look: ActiveLook| {
        let id = Id::unique("shared box");
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(0_u8, "Off"), Entry::new(1, "On")];
            let _ = Segmented::new("Mode", Bind::given(0_u8), &entries).id(id).show(ui);
        });
        fixture.root_value(look);
        fixture.room(vec2(200.0, 80.0)).settle();
        let words = ["Off", "On"].map(|name| fixture.by_label(name).expect("a segment's node").rect);
        let strip = fixture.node_of(id).expect("the strip's node").rect;
        fills(&mut fixture).iter().any(|(rect, _)| strip.expand(1.0).contains_rect(*rect) && words.iter().all(|word| rect.contains_rect(*word)))
    };
    assert!(boxed(ActiveLook::Tint), "one box holds both words");
    assert!(!boxed(ActiveLook::Accent), "the default strip has no box");
}

/// The number on a row reads in the accent by default and in the row's own ink where an app asks
#[trial]
fn a_rows_number_can_read_in_the_rows_ink() {
    let ink = |ink: InlineInk| {
        let mut fixture = Fixture::new(|ui| {
            NumberField::new("Opacity", Bind::given(Some(40.0))).look(FieldLook::Inline).show(ui);
        });
        fixture.root_value(ink);
        fixture.room(vec2(120.0, 60.0)).settle();
        let painted = |shape: &Shape| match shape {
            Shape::Text(text) if text.galley.text().starts_with("40") => {
                Some(text.override_text_color.or_else(|| text.galley.job.sections.first().map(|section| section.format.color)))
            }
            _ => None,
        };
        fixture.frame_shapes().iter().find_map(painted).expect("the number is painted")
    };
    assert_ne!(ink(InlineInk::Accent), ink(InlineInk::Normal));
}
