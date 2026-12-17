//! Trials of `DockColumn`: the corners of columns shown as cards.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

use super::card_rect;
use crate::docking::{CardInset, ColumnCards, DockColumn, DockSizes, PanelSpec};
use crate::runtime::env::{Env, Scale};
use crate::style::UiTokens;
use crate::tabs::PanelTabLook;
use crate::testing::memory::global;
use crate::testing::{Fixture, trial};
use craft_behavior::dock::{Column, DockEdge, Group};
use egui::{CornerRadius, Pos2, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// How far a painted edge may lie from the card's and still meet it, in points: the rounding to the pixel grid.
const SLACK: f32 = 0.75;

/// The size of each of the trial's two columns.
const COLUMN: Vec2 = Vec2::new(200.0, 240.0);

/// The room the fixture shows the two columns in.
const ROOM: Vec2 = Vec2::new(500.0, 400.0);

fn spec(_: &u8) -> PanelSpec {
    PanelSpec::new("Tools")
}

/// What two card columns side by side in one layer paint beside tabs in `look` at interface scale `scale`, the first at
/// the window edge and the second inward of it: the filled rects, each card's rect and the cards' corner radius.
fn card_paint(look: PanelTabLook, scale: f32) -> (Vec<egui::epaint::RectShape>, Vec<Rect>, CornerRadius) {
    let seen: Rc<RefCell<(Vec<Rect>, CornerRadius)>> = Rc::default();
    let shown = Rc::clone(&seen);
    let mut fixture = Fixture::hosted(move |ui| {
        let column = Column::new(vec![Group::new(vec![0_u8], 0)]);
        let sizes = DockSizes { column_cards: ColumnCards::All, ..DockSizes::of_scope(ui) };
        let size = COLUMN;
        let mut cards = Vec::new();
        for (at, place) in [CardInset::Edge, CardInset::Gutter].into_iter().enumerate() {
            let rect = Rect::from_min_size(Pos2::new(at as f32 * size.x, 0.0), size);
            cards.push(card_rect(rect, Some(place), &sizes, DockEdge::Start, false));
            let card_column = DockColumn::new("Panels", global("dock column card corners", at), &column, &spec).card(place).tab_look(look);
            let _ = card_column.show_groups_at(ui, rect, |_, _, _, _| {});
        }
        *shown.borrow_mut() = (cards, UiTokens::corner(Env::of(ui).tokens.shape.radius.surface));
        ui.advance_cursor_after_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(2.0 * size.x, size.y)));
        None
    });
    fixture.scale(Scale::new(scale)).room(ROOM).settle();
    let shapes = fixture.frame_shapes();
    let (cards, radius) = seen.borrow().clone();
    let rects = shapes
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 => Some(rect),
            _ => None,
        })
        .collect();
    (rects, cards, radius)
}

/// A card column's bar beside block tabs (`PanelTabLook::Block`, VectorCraft's) and the card under it keep to the
/// card's rounded top corners: every surface inside the card that reaches one of them is rounded there at least as the
/// card is, so no square corner of the card shows past the bar's. Each of two columns in one layer keeps to its own
/// card. Beside plain tabs the card alone shows, rounded alike. At interface scales 1 and 2.
#[trial]
fn a_card_columns_bar_and_card_share_the_cards_top_corners() {
    let near = |a: f32, b: f32| (a - b).abs() <= SLACK;
    for look in [PanelTabLook::Block, PanelTabLook::Plain] {
        for scale in [1.0, 2.0] {
            let (rects, cards, radius) = card_paint(look, scale);
            assert!(radius.nw > 0 && radius.ne > 0, "the cards' corners are rounded: {radius:?}");
            assert_eq!(cards.len(), 2, "both columns show");
            for (at, card) in cards.iter().enumerate() {
                let inside: Vec<_> = rects.iter().filter(|rect| card.expand(SLACK).contains_rect(rect.rect)).collect();
                let reaches = |right: bool| {
                    inside
                        .iter()
                        .filter(|rect| near(rect.rect.top(), card.top()))
                        .filter(|rect| if right { near(rect.rect.right(), card.right()) } else { near(rect.rect.left(), card.left()) })
                        .collect::<Vec<_>>()
                };
                let (left, right) = (reaches(false), reaches(true));
                assert!(!left.is_empty() && !right.is_empty(), "{look:?} at {scale}, card {at}: its top is painted: {inside:?} in {card:?}");
                for rect in left {
                    assert!(rect.corner_radius.nw >= radius.nw, "{look:?} at {scale}, card {at}: a square corner shows at its top left: {rect:?}");
                }
                for rect in right {
                    assert!(rect.corner_radius.ne >= radius.ne, "{look:?} at {scale}, card {at}: a square corner shows at its top right: {rect:?}");
                }
            }
        }
    }
}
