//! A caption-strength section is a quiet label over a group of controls: its title reads as written, with no rule
//! above it, while a section-strength one sits under a rule.

use craft_ui::contract::ShowContainer as _;
use craft_ui::sections::{HeaderStrength, Section};
use craft_ui::testing::{Fixture, trial};
use egui::{Shape, Vec2};

const ROOM: Vec2 = Vec2::new(400.0, 300.0);

/// The section titled `title` at `strength`, and the horizontal lines across most of its width that a frame paints.
fn rules(title: &'static str, strength: HeaderStrength) -> (Fixture, usize) {
    let mut fixture = Fixture::new(move |ui| {
        Section::fixed(title).strength(strength).show(ui, |ui, _| {
            ui.label("body");
        });
    });
    fixture.room(ROOM).settle();
    let lines = fixture
        .frame_shapes()
        .iter()
        .filter(|shape| !matches!(shape, Shape::Text(_)))
        .map(Shape::visual_bounding_rect)
        .filter(|rect| rect.is_finite() && rect.height() <= 2.0 && rect.width() >= ROOM.x / 2.0)
        .count();
    (fixture, lines)
}

#[trial]
fn a_caption_section_shows_its_title_as_written_with_no_rule_while_a_section_has_one() {
    let (caption, caption_lines) = rules("Blend mode", HeaderStrength::Caption);
    assert!(caption.texts().iter().any(|run| run.text == "Blend mode"), "the caption reads as written, not in capitals");
    let (_, section_lines) = rules("Blend mode", HeaderStrength::Section);
    assert!(section_lines > caption_lines, "a section draws a rule above its title; a caption draws none");
}

/// An overline section reads its title in capitals, with no rule above it.
#[trial]
fn an_overline_section_shows_its_title_in_capitals_with_no_rule() {
    let (overline, lines) = rules("Pages to print", HeaderStrength::Overline);
    assert!(overline.texts().iter().any(|run| run.text == "PAGES TO PRINT"), "the overline is in capitals");
    let (_, section_lines) = rules("Pages to print", HeaderStrength::Section);
    assert!(section_lines > lines, "no rule above an overline");
}

/// The header's height, and the filled shapes as wide as most of the room and as high as the header that a collapsible
/// section paints with the pointer over its title, under `look`.
fn header_under_pointer(look: craft_ui::sections::SectionHeaderLook) -> (f32, usize) {
    let mut fixture = Fixture::new(|ui| {
        Section::new("Audio").show(ui, |ui, _| {
            ui.label("body");
        });
    });
    fixture.root_value(look).room(ROOM).settle();
    let header = fixture.by_role(craft_ui::contract::Role::HEADING).first().expect("the header is a heading").rect;
    let over = vec![egui::Event::PointerMoved(header.center())];
    fixture.frame_shapes_with(over.clone());
    let fills = fixture
        .frame_shapes_with(over)
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill.a() > 0 => Some(rect.rect),
            _ => None,
        })
        .filter(|rect| rect.width() >= ROOM.x / 2.0 && rect.height() >= header.height() / 2.0 && rect.contains(header.center()))
        .count();
    (header.height(), fills)
}

/// An app whose section headers are one wide button (`SectionHeaderLook::Row`) gets a header lower than a panel header
/// that tints its whole row under the pointer; the panel look leaves the row unfilled.
#[trial]
fn a_row_look_header_is_lower_and_tints_its_row_under_the_pointer() {
    use craft_ui::sections::SectionHeaderLook;
    let ((panel_height, panel_fills), (row_height, row_fills)) =
        (header_under_pointer(SectionHeaderLook::Panel), header_under_pointer(SectionHeaderLook::Row));
    assert!(row_fills > panel_fills, "the hovered header row takes a fill under Row ({row_fills}) that it lacks under Panel ({panel_fills})");
    assert!(row_height < panel_height, "the Row header ({row_height}) is lower than the panel-high one ({panel_height})");
}

/// The height of a strong title row under `look`: heading a section, or standing alone as a panel's title does.
fn strong_height(look: craft_ui::sections::SectionHeaderLook, in_section: bool) -> f32 {
    let mut fixture = Fixture::new(move |ui| {
        if in_section {
            Section::fixed("Basic Correction").strength(HeaderStrength::Strong).show(ui, |ui, _| {
                ui.label("body");
            });
        } else {
            use craft_ui::contract::Show as _;
            craft_ui::sections::TitleRow::new("Basic Correction").strength(HeaderStrength::Strong).show(ui);
        }
    });
    fixture.root_value(look).room(ROOM).settle();
    fixture.by_role(craft_ui::contract::Role::HEADING).first().expect("the title is a heading").rect.height()
}

/// Under the Row look a strong section header, a panel section under a rule, keeps room round its title, so it stands
/// taller than a panel's strong title; the Panel look keeps the two alike.
#[trial]
fn a_strong_section_header_under_the_row_look_stands_taller_than_a_panel_title() {
    use craft_ui::sections::SectionHeaderLook;
    let (section, title) = (strong_height(SectionHeaderLook::Row, true), strong_height(SectionHeaderLook::Row, false));
    assert!(section > title, "the strong section header ({section}) is taller than a panel's strong title ({title})");
    let (section, title) = (strong_height(SectionHeaderLook::Panel, true), strong_height(SectionHeaderLook::Panel, false));
    assert!((section - title).abs() < 0.5, "under Panel the two are alike ({section} against {title})");
}

/// A band section paints a filled rect behind its heading, across the section's width, and reads its title in
/// capitals; an overline paints none.
#[trial]
fn a_band_section_fills_a_band_behind_its_capital_title() {
    let band = |strength| {
        let mut fixture = Fixture::new(move |ui| {
            Section::new("Parameters").strength(strength).show(ui, |ui, _| {
                ui.label("body");
            });
        });
        fixture.room(ROOM).settle();
        let heading = fixture.by_role(craft_ui::contract::Role::HEADING).first().expect("the title row is a heading").rect;
        let filled = fixture.frame_shapes().iter().any(
            |shape| matches!(shape, Shape::Rect(rect) if rect.fill.a() > 0 && rect.rect.contains_rect(heading) && rect.rect.width() >= ROOM.x / 2.0),
        );
        (fixture, filled)
    };
    let (banded, filled) = band(HeaderStrength::Band);
    assert!(filled, "a filled band lies behind the heading");
    assert!(banded.texts().iter().any(|run| run.text == "PARAMETERS"), "the band's title is in capitals");
    assert!(!band(HeaderStrength::Overline).1, "an overline has no band");
}

/// Guards a sub-section losing its child inset: a level-1 section's heading and body start past its parent's, and a
/// level-1 bulk-edit row's check box past its parent row's.
#[trial]
fn a_nested_section_and_a_child_group_step_in() {
    use craft_ui::contract::{Bind, Props as _, Role};
    use craft_ui::sections::GroupBox;
    let mut fixture = Fixture::new(|ui| {
        Section::new("Parameters").show(ui, |ui, _| {
            ui.label("outer");
            Section::new("Pattern").id_salt("pattern").level(1).show(ui, |ui, _| {
                ui.label("inner");
            });
        });
        let (mut parent, mut child) = (true, false);
        GroupBox::apply("Opacity", Bind::bound(&mut parent)).id_salt("parent").show(ui, |ui, _| {
            ui.label("parent field");
        });
        GroupBox::apply("Flow", Bind::bound(&mut child)).id_salt("child").level(1).show(ui, |ui, _| {
            ui.label("child field");
        });
    });
    fixture.room(ROOM).settle();
    let text = |name: &str| fixture.texts().iter().find(|run| run.text == name).map(|run| run.rect).unwrap_or_else(|| panic!("{name}"));
    assert!(text("inner").left() > text("outer").left() + 0.5, "the sub-section's body steps in");
    let headings: Vec<_> = fixture.by_role(Role::HEADING).into_iter().map(|heading| heading.rect.left()).collect();
    assert!(headings.len() >= 2, "both section headings: {headings:?}");
    assert!(headings[1] > headings[0] + 0.5, "the sub-section's heading steps in: {headings:?}");
    let boxes: Vec<_> = fixture.by_role(Role::CHECK_BOX).into_iter().map(|check| check.rect.left()).collect();
    assert_eq!(boxes.len(), 2, "both rows' check boxes");
    assert!(boxes[1] > boxes[0] + 0.5, "the child row's check box steps in: {boxes:?}");
}

/// The height of a sub-heading's title row under `row`.
fn subheading_height(row: craft_ui::sections::QuietTitleRow) -> f32 {
    let mut fixture = Fixture::new(|ui| {
        Section::fixed("Ellipse Properties").strength(HeaderStrength::Subheading).show(ui, |ui, _| {
            ui.label("body");
        });
    });
    fixture.root_value(row).room(ROOM).settle();
    fixture.by_role(craft_ui::contract::Role::HEADING).first().expect("the sub-heading is a heading").rect.height()
}

/// An app whose sub-headings are a line of text over their fields (`QuietTitleRow::Text`) gets a title row shorter
/// than the control-high one other apps keep.
#[trial]
fn a_text_row_subheading_stands_lower_than_a_control_high_one() {
    use craft_ui::sections::QuietTitleRow;
    let (control, text) = (subheading_height(QuietTitleRow::Control), subheading_height(QuietTitleRow::Text));
    assert!(text < control, "the text row ({text}) is lower than the control-high row ({control})");
}
