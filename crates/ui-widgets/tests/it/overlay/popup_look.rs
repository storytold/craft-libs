//! `PopupLook`: what a popup's surface draws under each look.

use craft_theme::{Contrast, Mode};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::display::{Divider, Text};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::popover::Popover;
use craft_ui::style::PopupLook;
use craft_ui::testing::{Fixture, trial};
use egui::epaint::RectShape;

/// The surface an open popover draws under `look`: the largest bordered or filled rect under its body.
fn surface(look: PopupLook) -> Vec<RectShape> {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Brush").show(ui);
        let mut is_open = true;
        Popover::new("Brush options", Bind::bound(&mut is_open)).opened_by(&opener).show(ui, |ui, _| {
            let _ = Text::new("Brush options body").show(ui);
        });
    });
    fixture.root_value(look);
    fixture.theme(Mode::Dark, Contrast::Standard).settle();
    let shapes = fixture.frame_shapes();
    let body = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(run) if run.galley.text() == "Brush options body" => Some(run.visual_bounding_rect()),
            _ => None,
        })
        .expect("the body is painted");
    shapes
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.rect.contains_rect(body) && rect.rect.width() < 2.0 * body.width() => Some(rect),
            _ => None,
        })
        .collect()
}

/// A card rounds the theme's popup further and draws another edge; a tool menu has a fill of its own as well.
#[trial]
fn each_popup_look_draws_a_surface_of_its_own() {
    let radius = |rects: &[RectShape]| rects.iter().map(|rect| rect.corner_radius.nw).max().expect("a surface");
    let fills = |rects: &[RectShape]| rects.iter().map(|rect| rect.fill).filter(|fill| fill.a() == 255).collect::<Vec<_>>();
    let edges = |rects: &[RectShape]| rects.iter().map(|rect| rect.stroke.color).filter(|edge| edge.a() > 0).collect::<Vec<_>>();
    let (theme, card, tool) = (surface(PopupLook::Theme), surface(PopupLook::Card), surface(PopupLook::Tool));
    assert!(radius(&card) > radius(&theme), "{card:?} against {theme:?}");
    assert_eq!(fills(&card), fills(&theme), "a card keeps the theme's fill");
    assert_ne!(edges(&card), edges(&theme), "and has another edge");
    assert_ne!(fills(&tool), fills(&theme), "a tool menu has a fill of its own");
    let picker = surface(PopupLook::Picker);
    // Its hard shadow is a fill as well, so the theme's is one of two.
    assert!(fills(&theme).iter().all(|fill| fills(&picker).contains(fill)), "a picker keeps the theme's fill");
    assert_ne!(edges(&picker), edges(&card), "its edge is a control's, not a card's");
}

/// A card counts its edge into the padding beside its rows and gives its separators more room.
#[trial]
fn a_card_sets_its_rows_further_in_and_its_groups_further_apart() {
    let measure = |look: PopupLook| {
        let mut fixture = Fixture::new(|ui| {
            let button = Button::new("Open").show(ui);
            Menu::new("Actions").opened_by(&button, Trigger::Click).show(ui, |ui, _| {
                MenuItem::new("Cut").show(ui);
                Divider::horizontal().show(ui);
                MenuItem::new("Paste").show(ui);
            });
        });
        fixture.root_value(look);
        fixture.settle();
        let button = fixture.by_label("Open").expect("the button");
        fixture.click(&button);
        fixture.settle();
        let menu = fixture.by_role(Role::MENU).first().map(|menu| menu.rect).expect("the menu is open");
        let (cut, paste) = (fixture.by_label("Cut").expect("a row").rect, fixture.by_label("Paste").expect("a row").rect);
        (cut.left() - menu.left(), paste.top() - cut.bottom())
    };
    let (theme, card) = (measure(PopupLook::Theme), measure(PopupLook::Card));
    assert!(card.0 > theme.0, "the rows stand further in: {card:?} against {theme:?}");
    assert!(card.1 > theme.1, "the groups stand further apart: {card:?} against {theme:?}");
}
