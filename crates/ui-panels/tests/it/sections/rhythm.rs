//! `SectionRhythm`: the room around the rule above a section's header.

use craft_ui::contract::{SectionRhythm, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::{Env, RootEnv};
use craft_ui::sections::Section;
use craft_ui::testing::{Frames, trial};
use egui::{Rect, Ui};

/// What a stack of a row and a fixed section shows under `rhythm`: the room from the row to the section's rule, the room
/// from the rule to the section's body, and `space.gap.section`.
fn rule_room(rhythm: SectionRhythm) -> (f32, f32, f32) {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.values.set(rhythm);
    frames.root(root);
    let (mut row, mut body, mut section_gap) = (Rect::NOTHING, Rect::NOTHING, 0.0);
    let mut show = |ui: &mut Ui| {
        section_gap = Env::of(ui).tokens.space.gap.section;
        Stack::new().show(ui, |ui, _| {
            row = Text::new("Fill").show(ui).rect;
            Section::fixed("Stroke").show(ui, |ui, _| body = Text::new("Width").show(ui).rect);
        });
    };
    frames.idle(2, &mut show);
    let rule = frames
        .frame_shapes(&mut show)
        .iter()
        .map(egui::Shape::visual_bounding_rect)
        .find(|line| {
            line.is_finite() && line.height() <= 2.0 && line.width() > body.width() && line.top() >= row.bottom() && line.bottom() <= body.top()
        })
        .expect("the section draws its rule between the row and its body");
    (rule.top() - row.bottom(), body.top() - rule.bottom(), section_gap)
}

/// Regression: a ruled section in a stack took only the stack's gap above its rule and its header right under it, so an
/// app could not keep production's room around its panel dividers. `Spaced` stands the rule `space.gap.section` off the
/// row above and the header further from the rule; `Tight` keeps the stack's rhythm.
#[trial]
fn a_spaced_section_stands_its_rule_off_the_row_above_and_its_header() {
    let (tight_above, tight_below, _) = rule_room(SectionRhythm::Tight);
    let (spaced_above, spaced_below, section_gap) = rule_room(SectionRhythm::Spaced);
    assert!(spaced_above > tight_above, "the spaced rule stands further off the row ({spaced_above}) than the tight one ({tight_above})");
    assert!(spaced_above >= section_gap - 0.5, "the spaced rule stands a section gap ({section_gap}) off the row, not {spaced_above}");
    assert!(spaced_below > tight_below, "the spaced header stands further below its rule ({spaced_below}) than the tight one ({tight_below})");
}

/// A section that returns where its body's text landed, to show directly or as a memoized view's content.
fn section_at(title: &mut &'static str, ui: &mut Ui) -> Rect {
    let mut body = Rect::NOTHING;
    Section::fixed(*title).show(ui, |ui, _| body = Text::new("Width").show(ui).rect);
    body
}

/// Where the bodies of three sections land under `SectionRhythm::Spaced`: in a quiet-titled panel whose title heads its
/// body (`QuietHeader::Heads`) and in a plain stack after a row, each section shown directly or, with `memo`, in a
/// `MemoView` of its own.
fn section_bodies(memo: bool) -> Vec<Rect> {
    use craft_ui::contract::{MemoView, QuietHeader};
    use craft_ui::sections::{HeaderStrength, Panel};
    const TITLES: [&str; 3] = ["Transform", "Appearance", "Stroke"];
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.values.set(SectionRhythm::Spaced);
    root.values.set(QuietHeader::Heads);
    frames.root(root);
    let sections = |ui: &mut Ui, bodies: &mut Vec<Rect>| {
        for (at, title) in TITLES.into_iter().enumerate() {
            let body = if memo { MemoView::new(("section", at), title, section_at).show(ui) } else { Some(section_at(&mut { title }, ui)) };
            bodies.push(body.unwrap_or(Rect::NOTHING));
        }
    };
    let mut bodies = Vec::new();
    let mut show = |ui: &mut Ui| {
        bodies.clear();
        Panel::new("Properties").titled().strength(HeaderStrength::Quiet).show(ui, |ui, _| sections(ui, &mut bodies));
        Stack::new().show(ui, |ui, _| {
            let _ = Text::new("Fill").show(ui);
            sections(ui, &mut bodies);
        });
    };
    frames.idle(4, &mut show);
    bodies
}

/// Regression: a section shown in a `MemoView` in a spaced stack lost the stack's gap and flow start, so under
/// `QuietHeader::Heads` the first one drew the rule above it with a section gap of room and each later one stood a
/// stack gap further down. A memoized section lands where the same section shown directly does, on its first run and
/// on its replays.
#[trial]
fn a_memoized_section_in_a_spaced_stack_lands_where_a_direct_one_does() {
    let direct = section_bodies(false);
    let memoized = section_bodies(true);
    assert_eq!(direct.len(), 6, "every section shows its body");
    assert!(direct.iter().all(|body| body.is_positive()), "every section's body is placed: {direct:?}");
    assert_eq!(memoized, direct, "memoized sections land where direct ones do");
}

/// Where the bodies of two sections land in a spaced two-column grid of equal, top-aligned columns, in the last frame
/// after they swap cells, each shown directly or, with `memo`, in a `MemoView` of its own. The first cell starts the
/// grid's flow and the second does not, and both cells give a section a room of the same size.
fn bodies_after_a_swap(memo: bool) -> [Rect; 2] {
    use craft_behavior::ColumnWidth;
    use craft_ui::contract::MemoView;
    use craft_ui::layout::CellAlign;
    use craft_ui::layout_components::Grid;
    static HALVES: [ColumnWidth; 2] = [ColumnWidth::fill(0.5), ColumnWidth::fill(0.5)];
    const TITLES: [&str; 2] = ["Stroke", "Fill"];
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.values.set(SectionRhythm::Spaced);
    frames.root(root);
    let mut bodies = [Rect::NOTHING; 2];
    let mut show = |ui: &mut Ui, swapped: bool| {
        Grid::new(&HALVES).fill().cells(CellAlign::Top).show(ui, |ui, _| {
            for cell in 0..2 {
                let at = if swapped { 1 - cell } else { cell };
                bodies[at] = if memo {
                    MemoView::new(("section", at), TITLES[at], section_at).show(ui).unwrap_or(Rect::NOTHING)
                } else {
                    section_at(&mut { TITLES[at] }, ui)
                };
            }
        });
    };
    frames.idle(3, |ui| show(ui, false));
    frames.idle(3, |ui| show(ui, true));
    bodies
}

/// Regression: a memoized section that ran in the cell that starts its body's flow replayed that run in a cell of the
/// same size after it, without the room a section after another stands under, and the other the other way round. A view
/// whose place in its body's flow changed runs again.
#[trial]
fn a_memoized_section_runs_again_when_its_place_in_the_flow_changes() {
    let direct = bodies_after_a_swap(false);
    assert!(direct.iter().all(|body| body.is_positive()), "every section's body is placed: {direct:?}");
    assert_eq!(bodies_after_a_swap(true), direct, "memoized sections land where direct ones do");
}
