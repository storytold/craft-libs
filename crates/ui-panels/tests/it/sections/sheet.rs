//! A property sheet's section: a band across the panel, its title the button, its chevron at the end edge.

use craft_behavior::MotionMode;
use craft_ui::contract::{BandReach, Role, Show as _, ShowContainer as _};
use craft_ui::runtime::env::Direction;
use craft_ui::sections::{HeaderStrength, Section};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, Shape, vec2};

const ROOM: egui::Vec2 = vec2(240.0, 160.0);
/// From the section's end edge to a point on the chevron
const ON_CHEVRON: f32 = 5.0;

/// An open sheet section over one line of text, which folds at once
fn sheet(direction: Direction) -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        Section::new("Size").strength(HeaderStrength::Sheet).show(ui, |ui, _| {
            craft_ui::display::Text::new("Row").show(ui);
        });
    });
    fixture.direction(direction).room(ROOM).motion(MotionMode::Off).settle();
    fixture
}

fn heading(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::HEADING).first().expect("the title row is a heading").rect
}

fn is_open(fixture: &Fixture) -> bool {
    fixture.texts().iter().any(|run| run.text == "Row")
}

/// A click at the band's end edge folds the section, at the left in a right-to-left interface
#[trial]
fn a_sheets_chevron_folds_it_at_the_end_edge() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = sheet(direction);
        let title = heading(&fixture);
        let section = fixture.by_role(Role::GROUP).first().expect("the section is a group").rect;
        let x = if direction == Direction::Rtl { section.left() + ON_CHEVRON } else { section.right() - ON_CHEVRON };
        let chevron = Pos2::new(x, title.center().y);
        assert!(!title.contains(chevron), "the chevron {chevron:?} stands after the title {title:?}");

        fixture.click_at(chevron).settle();
        assert!(!is_open(&fixture), "a click on the chevron folds the section ({direction:?})");
    }
}

/// A folded band keeps more room under it than an open section keeps under its rows, so two folded bands stay apart
#[trial]
fn a_folded_sheet_keeps_its_band_clear_of_the_next() {
    let under = |fixture: &Fixture, above: f32| fixture.by_role(Role::GROUP).first().expect("the section is a group").rect.bottom() - above;
    let mut fixture = sheet(Direction::Ltr);
    let row = fixture.texts().iter().find(|run| run.text == "Row").expect("the row shows").rect;
    let open = under(&fixture, row.bottom());

    fixture.click_at(heading(&fixture).center()).settle();
    assert!(!is_open(&fixture), "a click on the title folds the section");
    let title = heading(&fixture);
    let shapes = fixture.frame_shapes();
    let band = shapes.iter().map(Shape::visual_bounding_rect).filter(|rect| rect.contains_rect(title) && rect.height() < title.height() * 2.0);
    let folded = under(&fixture, band.map(|rect| rect.bottom()).fold(title.bottom(), f32::max));
    assert!(folded > open + 2.0, "{folded} under the folded band against {open} under the rows");
}

/// The title and the chevron are one stop for the keyboard, and it folds the section
#[trial]
fn a_sheets_header_is_one_tab_stop_that_folds_it() {
    let mut fixture = sheet(Direction::Ltr);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let first = fixture.focused_stop();
    assert!(first.is_some(), "Tab reaches the header");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(fixture.focused_stop(), first, "the header has no second stop");

    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!is_open(&fixture), "Enter folds the section");
}

/// The band shows past the rows on both sides, over the panel's padding or as far as the scope says
#[trial]
fn a_sheets_band_reaches_past_its_rows() {
    let padding = band_reach(BandReach::default());
    assert!(padding > 0.0, "the band shows past the rows");
    assert!(band_reach(BandReach::points(padding + 4.0)) > padding, "a longer reach shows further past them");
}

/// How far the band behind the title shows past the section, on the side where it shows less
fn band_reach(reach: BandReach) -> f32 {
    let mut fixture = Fixture::new(|ui| {
        // Room beside the section for the band
        egui::Frame::new().inner_margin(egui::Margin::symmetric(24, 0)).show(ui, |ui| {
            Section::new("Size").strength(HeaderStrength::Sheet).show(ui, |ui, _| {
                craft_ui::display::Text::new("Row").show(ui);
            });
        });
    });
    fixture.root_value(reach);
    fixture.room(ROOM).settle();
    let section = fixture.by_role(Role::GROUP).first().expect("the section is a group").rect;
    let title = heading(&fixture);
    let reaches = |(clip, shape): &(Rect, Shape)| match shape {
        Shape::Rect(rect) => {
            let seen = rect.rect.intersect(*clip);
            seen.contains_rect(title).then(|| (section.left() - seen.left()).min(seen.right() - section.right()))
        }
        _ => None,
    };
    let shapes = fixture.frame_clipped_shapes();
    // The room's own ground is taller than a header
    let bands = shapes.iter().filter(|(_, shape)| shape.visual_bounding_rect().height() < title.height() * 2.0);
    bands.filter_map(reaches).fold(0.0, f32::max)
}
