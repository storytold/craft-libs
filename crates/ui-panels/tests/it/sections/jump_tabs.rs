//! Jump tabs over a panel's sections: the lit tab follows the section at the view's start, a tab click reveals its
//! section in the pass of the click and pins its tab until the view moves.

use craft_behavior::IconId;
use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::primitives::IconSpec;
use craft_ui::sections::{JumpSection, JumpTabs, Panel, Section};
use craft_ui::tabs::TabShows;
use craft_ui::testing::pointer::{moved, wheel};
use craft_ui::testing::{Fixture, Target, trial};
use egui::vec2;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TITLES: [&str; 4] = ["Layout", "Fill", "Stroke", "Effects"];

/// What the strip over a [`jumping`] panel reported.
#[derive(Clone, Default)]
struct Seen {
    lit: Rc<Cell<Option<u8>>>,
    /// Each jump the strip reported, with the index of the pass that reported it.
    jumps: Rc<RefCell<Vec<(usize, u8)>>>,
    /// While set, every frame runs a second pass.
    rerun: Rc<Cell<bool>>,
}

/// A panel with jump tabs over four sections, the section at each index holding that many `rows`, each taking
/// `estimate` before its first run (`None`: the framework's default).
fn jumping(rows: [usize; 4], estimate: Option<f32>, seen: &Seen) -> Fixture {
    let seen = seen.clone();
    Fixture::new(move |ui| {
        let sections: Vec<JumpSection<u8>> =
            (0_u8..).zip(TITLES).map(|(key, title)| JumpSection { key, title: title.into(), icon: IconSpec::svg(IconId::new("settings")) }).collect();
        let jumped = Cell::new(None);
        let pass = ui.ctx().current_pass_index();
        Panel::new("Properties")
            .strip(|ui, cx| {
                let out = JumpTabs::new(&sections).label("Sections").show(ui, cx);
                seen.lit.set(out.lit);
                if let Some(key) = out.jumped {
                    seen.jumps.borrow_mut().push((pass, key));
                    jumped.set(Some(key));
                }
            })
            .show(ui, |ui, _| {
                let jump = jumped.get();
                for (section, count) in sections.iter().zip(rows) {
                    JumpTabs::section(ui, &section.key, jump.as_ref(), estimate, |ui| {
                        Section::new(section.title.clone()).id_salt(section.key).show(ui, |ui, _| {
                            for row in 0..count {
                                Button::new(format!("{} {row}", section.title.as_str())).show(ui);
                            }
                        });
                    });
                }
            });
        if seen.rerun.get() && pass == 0 {
            ui.ctx().request_discard("the click frame runs twice");
        }
    })
}

/// The node of `role` named `name`.
fn named(fixture: &Fixture, role: Role, name: &str) -> Option<Target> {
    fixture.by_role(role).into_iter().find(|node| fixture.tree().name_of(node.node) == Some(name))
}

#[trial]
fn a_jump_tab_reveals_its_section_and_stays_lit_until_the_view_moves() {
    let seen = Seen::default();
    let mut fixture = jumping([10; 4], Some(300.0), &seen);
    fixture.room(vec2(320.0, 240.0)).settle();
    assert_eq!(seen.lit.get(), Some(0), "at rest the first section is lit");
    let top = named(&fixture, Role::HEADING, "Layout").expect("the first section shows").rect.min.y;

    // The click's frames each run two passes; the click reaches only the first pass of its frame.
    let tab = named(&fixture, Role::TAB, "Stroke").expect("the strip has a tab per section");
    seen.rerun.set(true);
    fixture.click(&tab);
    seen.rerun.set(false);
    assert_eq!(*seen.jumps.borrow(), [(0, 2)], "the click jumps once, in the first pass of its frame");
    fixture.idle(40);
    assert_eq!(seen.lit.get(), Some(2), "the clicked tab is lit");
    let landed = named(&fixture, Role::HEADING, "Stroke").expect("the clicked section is in view").rect.min.y;
    assert!((landed - top).abs() < 1.0, "the clicked section starts at the view's start: {landed} against {top}");
    fixture.idle(10);
    assert_eq!(seen.lit.get(), Some(2), "the clicked tab stays lit while the view rests");

    // The view moves back into the section before: the pin goes and the section at the view's start is lit.
    let body = named(&fixture, Role::HEADING, "Stroke").expect("the clicked section is in view").rect.center();
    fixture.frame(vec![moved(body), wheel(60.0)]);
    fixture.idle(10);
    assert_eq!(seen.lit.get(), Some(1), "a moved view lights the section at its start");

    // At the end of the body the last section is lit, though it cannot reach the view's start.
    for _ in 0..20 {
        fixture.frame(vec![moved(body), wheel(-400.0)]);
    }
    fixture.idle(10);
    assert_eq!(seen.lit.get(), Some(3), "at the end of the body the last section is lit");
    assert_eq!(seen.jumps.borrow().len(), 1, "only the click jumped");
}

#[trial]
fn a_clicked_tab_whose_section_cannot_reach_the_view_start_stays_lit() {
    let seen = Seen::default();
    let mut fixture = jumping([10, 10, 1, 1], Some(300.0), &seen);
    fixture.room(vec2(320.0, 400.0)).settle();
    let heading = named(&fixture, Role::HEADING, "Layout").expect("the first section shows").rect;
    let (top, body) = (heading.min.y, heading.center());

    // Every section runs once, so the jump is measured against real extents and not against estimates.
    for delta in [-400.0, 400.0] {
        for _ in 0..20 {
            fixture.frame(vec![moved(body), wheel(delta)]);
        }
        fixture.idle(10);
    }
    assert_eq!(seen.lit.get(), Some(0), "back at the start the first section is lit");

    let tab = named(&fixture, Role::TAB, "Stroke").expect("the strip has a tab per section");
    fixture.click(&tab);
    for frame in 0..40 {
        assert_eq!(seen.lit.get(), Some(2), "the clicked tab is lit while the view glides, frame {frame}");
        fixture.idle(1);
    }
    // The view rests at its end, where the unpinned strip would light the last section.
    let landed = named(&fixture, Role::HEADING, "Stroke").expect("the clicked section is in view").rect.min.y;
    assert!(landed > top + 1.0, "the clicked section stops short of the view's start: {landed} against {top}");
    assert_eq!(seen.lit.get(), Some(2), "the clicked tab stays lit once the view rests");
}

/// Icon-only jump tabs keep a tab for every section in a strip too narrow for their titles: each is named by its
/// section's title, inside the panel's room, and none covers another.
#[trial]
fn icon_jump_tabs_keep_a_named_tab_for_every_section_in_a_narrow_strip() {
    let mut fixture = Fixture::new(|ui| {
        let sections: Vec<JumpSection<u8>> =
            (0_u8..).zip(TITLES).map(|(key, title)| JumpSection { key, title: title.into(), icon: IconSpec::svg(IconId::new("settings")) }).collect();
        Panel::new("Properties")
            .strip(|ui, cx| {
                let _ = JumpTabs::new(&sections).shows(TabShows::Icon).label("Sections").show(ui, cx);
            })
            .show(ui, |ui, _| {
                for section in &sections {
                    JumpTabs::section(ui, &section.key, None, None, |ui| {
                        Section::new(section.title.clone()).id_salt(section.key).show(ui, |ui, _| {
                            Button::new(section.title.as_str()).show(ui);
                        });
                    });
                }
            });
    });
    // Narrower than the four titles' first letters beside their icons, so titled tabs would leave the row.
    let size = vec2(170.0, 240.0);
    fixture.room(size).settle();
    let room = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let tabs: Vec<egui::Rect> =
        TITLES.iter().map(|title| named(&fixture, Role::TAB, title).unwrap_or_else(|| panic!("the section {title} keeps its tab")).rect).collect();
    for (title, tab) in TITLES.iter().zip(&tabs) {
        assert!(room.contains_rect(*tab), "the tab of {title} lies inside the panel: {tab:?} in {room:?}");
    }
    for pair in tabs.windows(2) {
        assert!(pair[0].right() <= pair[1].left() + 0.5, "the tabs stand side by side, none covering the next: {pair:?}");
    }
}

/// With no estimate from the app, a section never shown yet still lands at the view's start when its tab is clicked:
/// the sections before it take their measured heights as they run during the glide.
#[trial]
fn a_jump_to_a_section_with_no_estimate_lands_it_at_the_view_start() {
    let seen = Seen::default();
    let mut fixture = jumping([10; 4], None, &seen);
    fixture.room(vec2(320.0, 240.0)).settle();
    let top = named(&fixture, Role::HEADING, "Layout").expect("the first section shows").rect.min.y;

    let tab = named(&fixture, Role::TAB, "Effects").expect("the strip has a tab per section");
    fixture.click(&tab);
    fixture.idle(40);
    let landed = named(&fixture, Role::HEADING, "Effects").expect("the clicked section is in view").rect.min.y;
    assert!((landed - top).abs() < 1.0, "the clicked section starts at the view's start: {landed} against {top}");
}
