//! A link side label is a link to assistive technology, reports its click to the control's host and leaves focus alone;
//! a drag on it still scrubs, and a plain label beside it still focuses its control.

use super::kit::{Dial, Field, Seen};
use super::{ROW_A, START};
use craft_host::target::Os;
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{FieldLayout, LinkLabelLook, LinkLabelUnderline, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2, Rect, Ui, Vec2, pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const ROW_B: Rect = Rect { min: pos2(10.0, 60.0), max: pos2(310.0, 90.0) };
/// A row with room for the dial and some 80 points of its label.
const NARROW: Rect = Rect { min: pos2(10.0, 10.0), max: pos2(200.0, 110.0) };
const DRAG: f32 = 40.0;

/// One row of the trial: its label, its value, what its dial saw and whether its label ever reported a link click.
#[derive(Clone)]
struct Row {
    label: &'static str,
    value: Rc<Cell<f64>>,
    seen: Rc<RefCell<Seen>>,
    linked: Rc<Cell<bool>>,
}

impl Row {
    fn new() -> Self {
        Row { label: "Opacity", value: Rc::new(Cell::new(START)), seen: Rc::default(), linked: Rc::default() }
    }

    fn show(&self, ui: &mut Ui, salt: &'static str, side: SideLabel, at: Rect) {
        let mut value = self.value.get();
        Field::new(self.label, side).id_salt(salt).show_at(ui, at, |ui, _| {
            Dial::new(&mut value, &self.seen).show(ui);
        });
        self.value.set(value);
        let link = self.seen.borrow().label.as_ref().is_some_and(|label| label.link);
        self.linked.set(self.linked.get() || link);
    }

    fn label_at(&self) -> Pos2 {
        let seen = self.seen.borrow();
        seen.label.as_ref().map(|label| label.rect.center()).unwrap_or_else(|| panic!("the dial ran inside a label scope"))
    }
}

#[trial]
fn a_link_label_reports_its_click_to_the_host_and_still_scrubs() {
    let (link, plain) = (Row::new(), Row::new());
    let shown = (link.clone(), plain.clone());
    let mut fixture = Fixture::new(move |ui| {
        shown.0.show(ui, "link", SideLabel::new().link().scrub(true), ROW_A);
        shown.1.show(ui, "plain", SideLabel::new().scrub(true), ROW_B);
    });
    fixture.settle();
    let links = fixture.by_role(craft_ui::runtime::access::Role::LINK);
    assert!(
        links.len() == 1 && links[0].rect.contains(link.label_at()),
        "the link label is a link to assistive technology, the plain one is not: {links:?}"
    );

    fixture.click_at(link.label_at());
    assert!(link.linked.get(), "a click on a link label reports to the host");
    assert_ne!(fixture.focused(), link.seen.borrow().id, "a link click leaves focus alone");

    fixture.click_at(plain.label_at());
    assert!(!plain.linked.get(), "a plain label reports no link");
    assert_eq!(fixture.focused(), plain.seen.borrow().id, "a click on a plain label focuses its control");

    fixture.drag_at(link.label_at(), Vec2::new(DRAG, 0.0));
    assert!(link.value.get() > START, "a drag on a link label scrubs: {}", link.value.get());
}

/// `Fixture::by_label` gives the control a link label names, not the link that carries the same name.
#[trial]
fn by_label_gives_the_control_a_link_label_names() {
    let row = Row::new();
    let shown = row.clone();
    let mut fixture = Fixture::new(move |ui| shown.show(ui, "link", SideLabel::new().link(), ROW_A));
    fixture.settle();
    let dial = row.seen.borrow().id.expect("the dial ran");
    let control = fixture.node_of(dial).expect("the dial is in the access tree").node;
    assert_eq!(fixture.by_label("Opacity").map(|found| found.node), Some(control), "the label's name finds its control");
}

/// What a frame paints of a link label.
struct Painted {
    clip: Rect,
    /// Where its name starts, and the bounds of what the name paints.
    at: Pos2,
    name: Rect,
    text: Arc<egui::Galley>,
    /// The line the label draws under its name (`LinkLabelUnderline::Inside`).
    inside: Option<Rect>,
}

impl Painted {
    /// The label of `row` in the next frame of `fixture`.
    fn of(fixture: &mut Fixture, row: &Row) -> Self {
        let shapes = fixture.frame_clipped_shapes();
        let (clip, at, name, text) = shapes
            .iter()
            .find_map(|(clip, shape)| match shape {
                egui::Shape::Text(text) if text.galley.text() == row.label => {
                    Some((*clip, text.pos, shape.visual_bounding_rect(), Arc::clone(&text.galley)))
                }
                _ => None,
            })
            .expect("the side label paints its name");
        let inside = shapes
            .iter()
            .filter(|(at, shape)| *at == clip && !matches!(shape, egui::Shape::Text(_)))
            .map(|(_, shape)| shape.visual_bounding_rect())
            .find(|rect| rect.is_finite() && rect.height() <= 2.0 && rect.width() >= name.width() / 2.0);
        Painted { clip, at, name, text, inside }
    }

    /// Whether the whole name has egui's underline (`LinkLabelUnderline::Edge`), and whether the label draws the line
    /// (`LinkLabelUnderline::Inside`).
    fn lines(&self) -> [bool; 2] {
        [self.text.job.sections.iter().all(|section| section.format.underline.width > 0.0), self.inside.is_some()]
    }

    /// Where each letter of the name stands.
    fn letters(&self) -> Vec<Pos2> {
        self.text
            .rows
            .iter()
            .flat_map(|row| {
                let origin = self.at + row.pos.to_vec2();
                row.glyphs.iter().map(move |glyph| origin + glyph.pos.to_vec2())
            })
            .collect()
    }
}

/// Regression: egui strokes a link's underline on its text box's bottom edge, which the clip of a label rect no taller
/// than that box cut away, so the link showed no underline. Under `LinkLabelUnderline::Inside` the label draws the
/// underline under its name, inside its rect.
#[trial]
fn an_inside_underline_is_painted_under_the_name_inside_the_clip() {
    let row = Row::new();
    let shown = row.clone();
    let mut fixture = Fixture::new(move |ui| shown.show(ui, "link", SideLabel::new().link(), ROW_A));
    fixture.root_value(LinkLabelUnderline::Inside).settle();
    let Painted { clip, name, inside, .. } = Painted::of(&mut fixture, &row);
    let line = inside.expect("the label draws its underline");
    assert!(line.center().y > name.center().y, "the underline {line:?} lies under the name {name:?}");
    assert!(clip.y_range().contains(line.top()) && clip.y_range().contains(line.bottom()), "the underline {line:?} lies inside the clip {clip:?}");
}

/// Under `LinkLabelLook::Hovered` a link label shows its line under the pointer and during a scrub, and not at rest. Its
/// letters stay put when the line appears, whether egui draws the line with the name, the label draws it or the name
/// wraps. At high contrast the label keeps the line at rest.
#[trial]
fn a_hovered_look_underlines_a_link_label_under_the_pointer() {
    const NONE: [bool; 2] = [false, false];
    const EDGE: [bool; 2] = [true, false];
    // Each case has a row of its own, whose value its drag starts from.
    let one_line = || (Row::new(), SideLabel::new(), ROW_A);
    let long = Row { label: "Opacity of the selected objects", ..Row::new() };
    let wrapped = (long, SideLabel::new().layout(FieldLayout::After), NARROW);
    for (place, (row, side, at), line) in [
        (LinkLabelUnderline::Edge, one_line(), EDGE),
        (LinkLabelUnderline::Inside, one_line(), [false, true]),
        // egui draws the line of a name that wraps, one under each of its rows.
        (LinkLabelUnderline::Inside, wrapped, EDGE),
    ] {
        let shown = row.clone();
        let mut fixture = Fixture::new(move |ui| shown.show(ui, "link", side.clone().link().scrub(true), at));
        fixture.root_value(place).settle();
        let painted = Painted::of(&mut fixture, &row);
        let (rows, letters) = (painted.text.rows.len(), painted.letters());
        let case = format!("{place:?}, {rows} rows");
        assert_eq!(rows > 1, at == NARROW, "{case}: only the long name wraps");
        assert_eq!(painted.lines(), line, "{case}: the default look underlines the label at rest");

        fixture.root_value(LinkLabelLook::Hovered).settle();
        let seen = |fixture: &mut Fixture| {
            let painted = Painted::of(fixture, &row);
            assert_eq!(painted.letters(), letters, "{case}: no letter moves");
            painted.lines()
        };
        assert_eq!(seen(&mut fixture), NONE, "{case}: at rest the label has no line");
        fixture.frame(vec![pointer::moved(row.label_at())]);
        assert_eq!(seen(&mut fixture), line, "{case}: the line shows under the pointer");
        fixture.frame(vec![pointer::gone()]);
        assert_eq!(seen(&mut fixture), NONE, "{case}: and goes with it");

        let from = row.label_at();
        let outside = pos2(at.right() + DRAG, from.y);
        fixture.drag_at_pausing(from, outside - from, |fixture| {
            assert!(row.value.get() > START, "{case}: the scrub is changing the value");
            assert_eq!(seen(fixture), line, "{case}: the line remains during a scrub outside the label");
        });
        assert_eq!(seen(&mut fixture), NONE, "{case}: the line goes when the scrub ends outside the label");

        fixture.theme(Mode::Dark, Contrast::High).settle();
        assert_eq!(Painted::of(&mut fixture, &row).lines(), line, "{case}: at high contrast the label keeps its line");
    }
}

/// While Alt is held, the letter of the access key is a span of its own, without the kerning to its neighbors. It stays
/// one when the line of `LinkLabelLook::Hovered` shows under the pointer, so no letter moves, on one line and wrapped.
#[trial]
fn a_hovered_look_moves_no_letter_while_the_access_key_shows() {
    let wraps = SideLabel::new().layout(FieldLayout::After);
    for (label, side, at) in [("AVAVA", SideLabel::new(), ROW_A), ("AVAVA AVAVA AVAVA AVAVA", wraps, NARROW)] {
        let row = Row { label, ..Row::new() };
        let shown = row.clone();
        let mut fixture = Fixture::new(move |ui| shown.show(ui, "link", side.clone().link().access_key('V', Some(1)), at));
        fixture.os(Os::Windows).root_value(LinkLabelLook::Hovered).settle();
        let plain = Painted::of(&mut fixture, &row);
        assert_eq!(plain.text.rows.len() > 1, at == NARROW, "{label}: only the long name wraps");

        fixture.hold(Modifiers::ALT);
        let at_rest = Painted::of(&mut fixture, &row);
        assert_ne!(at_rest.letters(), plain.letters(), "{label}: the key's letter loses its kerning");
        assert_eq!(at_rest.lines(), [false, false], "{label}: at rest only the key's letter has a line");

        fixture.frame(vec![pointer::moved(row.label_at())]);
        let hovered = Painted::of(&mut fixture, &row);
        assert_eq!(hovered.lines(), [true, false], "{label}: the whole name has the line under the pointer");
        assert_eq!(hovered.letters(), at_rest.letters(), "{label}: no letter moves");
    }
}

/// A link label retains its hover underline during a captured drag even when its read-only control cannot scrub.
#[trial]
fn a_hovered_link_label_keeps_its_underline_during_a_read_only_drag() {
    let row = Row::new();
    let shown = row.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = shown.value.get();
        Field::new(shown.label, SideLabel::new().link().scrub(true)).show_at(ui, ROW_A, |ui, _| {
            Dial::new(&mut value, &shown.seen).read_only(true).show(ui);
        });
        shown.value.set(value);
    });
    fixture.root_value(LinkLabelLook::Hovered).settle();
    let from = row.label_at();
    let outside = pos2(ROW_A.right() + DRAG, from.y);
    fixture.drag_at_pausing(from, outside - from, |fixture| {
        assert_eq!(row.value.get().to_bits(), START.to_bits(), "the read-only dial does not scrub");
        assert_eq!(Painted::of(fixture, &row).lines(), [true, false], "the label keeps its line outside its bounds");
    });
    assert_eq!(Painted::of(&mut fixture, &row).lines(), [false, false], "the line goes when the drag ends");
}

/// A plain side label stays unlined under the pointer when `LinkLabelLook::Hovered` is set at the root.
#[trial]
fn a_hovered_look_does_not_underline_a_plain_side_label() {
    let row = Row::new();
    let shown = row.clone();
    let mut fixture = Fixture::new(move |ui| shown.show(ui, "plain", SideLabel::new(), ROW_A));
    fixture.root_value(LinkLabelLook::Hovered).settle();
    fixture.frame(vec![pointer::moved(row.label_at())]);
    assert_eq!(Painted::of(&mut fixture, &row).lines(), [false, false], "the plain label stays unlined");
}

/// A disabled link label has no line under `LinkLabelLook::Hovered`, at rest and under the pointer.
#[trial]
fn a_hovered_look_underlines_no_disabled_link_label() {
    for contrast in [Contrast::Standard, Contrast::High] {
        let row = Row::new();
        let shown = row.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut value = START;
            Field::new(shown.label, SideLabel::new().link()).enabled(false).show_at(ui, ROW_A, |ui, _| {
                Dial::new(&mut value, &shown.seen).show(ui);
            });
        });
        fixture.theme(Mode::Dark, contrast).root_value(LinkLabelLook::Hovered).settle();
        assert_eq!(Painted::of(&mut fixture, &row).lines(), [false, false], "{contrast:?}: at rest");
        fixture.frame(vec![pointer::moved(row.label_at())]);
        assert_eq!(Painted::of(&mut fixture, &row).lines(), [false, false], "{contrast:?}: under the pointer");
    }
}
