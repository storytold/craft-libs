//! The ribbon: the fit rule, keyed group levels, a collapsed group's popover, the tab-change slide, the run model, the
//! line group titles share and the ribbon's own context menu.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{IconId, MotionMode};
use craft_keymap::CommandRef;
use craft_menu::ribbon::{GroupWords, RibbonBody, RibbonFit, RibbonLook, RibbonWords};
use craft_menu::{
    Gallery, GalleryFace, GalleryItem, GalleryMore, GroupLevel, GroupWidths, Ribbon, RibbonGroup, RibbonMenuRequest, RibbonRow, RibbonTab, plan,
};
use craft_ui::buttons::{Arrangement, Button, SplitButton};
use craft_ui::contract::{Bind, BodyCx, Entry, MemoProps, MemoView, Outbox, Props as _, Role, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::menu::MenuItem;
use craft_ui::primitives::ContentPainterCx;
use craft_ui::runtime::env::{Direction, Env, Label};
use craft_ui::runtime::inspect::{Element, Recorded};
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, MemoRun, is_measuring, last_frame_memo_runs, last_pass_measuring_runs, trial};
use craft_ui::text::NumberField;
use egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, Ui, vec2};

/// How collapsed a level is: 0 full, 1 compact, 2 collapsed.
fn rank(level: GroupLevel) -> u8 {
    match level {
        GroupLevel::Full => 0,
        GroupLevel::Compact => 1,
        _ => 2,
    }
}

/// The width of `group` at `level`.
fn width_at(group: &GroupWidths, level: GroupLevel) -> f32 {
    match rank(level) {
        0 => group.full,
        1 => group.compact,
        _ => group.collapsed,
    }
}

/// The width of the row with each group at its level.
fn total(widths: &[GroupWidths], levels: &[GroupLevel]) -> f32 {
    widths.iter().zip(levels).map(|(group, level)| width_at(group, *level)).sum()
}

/// The width of `group` one level wider than `level`.
fn wider(group: &GroupWidths, level: GroupLevel) -> f32 {
    if rank(level) == 2 { group.compact } else { group.full }
}

/// The fit shrinks the groups from the end, first to compact and then to collapsed, stopping as soon as the row
/// fits, and then gives a level back from the start while the row still fits.
#[trial]
fn the_plan_compacts_then_collapses_from_the_end_and_gives_back_from_the_start() {
    let even = [GroupWidths::new(100.0, 80.0, 40.0); 4];
    let mut last_collapsed = 0;
    for available in (0..=40).rev().map(|step| step as f32 * 10.0) {
        let levels = plan(&even, available);
        let collapsed: u8 = levels.iter().map(|level| rank(*level)).sum();
        assert!(collapsed >= last_collapsed, "a narrower row never shows more of a group ({available})");
        last_collapsed = collapsed;
        if available >= 160.0 {
            assert!(total(&even, &levels) <= available, "the row fits whenever it can ({available})");
        } else {
            assert!(levels.iter().all(|level| rank(*level) == 2), "a row nothing fits in shows every group collapsed ({available})");
        }
        assert!(levels.windows(2).all(|pair| rank(pair[0]) <= rank(pair[1])), "the groups at the end give up first ({available}): {levels:?}");
        for (group, level) in even.iter().zip(&levels) {
            if rank(*level) > 0 {
                let given_back = total(&even, &levels) - width_at(group, *level) + wider(group, *level);
                assert!(given_back > available, "nothing more can be given back ({available})");
            }
        }
    }
    let roomy = plan(&even, 400.0);
    assert!(roomy.iter().all(|level| rank(*level) == 0), "a row that fits shows every group in full");

    // A wide group that shrinks frees room: the groups the shrinking passed over give back what they gave up.
    let uneven = [
        GroupWidths::new(300.0, 250.0, 60.0),
        GroupWidths::new(500.0, 500.0, 60.0),
        GroupWidths::new(60.0, 60.0, 60.0),
        GroupWidths::new(60.0, 60.0, 60.0),
    ];
    let levels = plan(&uneven, 800.0);
    assert!(total(&uneven, &levels) <= 800.0, "the row fits");
    assert_eq!(levels.iter().map(|level| rank(*level)).collect::<Vec<_>>(), vec![0, 2, 0, 0], "only the wide group stays collapsed");
}

/// A group named `title` whose content is `labels` as stacked buttons.
fn group(row: &mut RibbonRow<'_>, key: &'static str, title: &'static str, labels: &[&'static str]) {
    row.group(RibbonGroup::new(key, title, IconId::new("list").into()), |ui| {
        for label in labels {
            Button::new(*label).arrangement(Arrangement::Stacked).show(ui);
        }
    });
}

const WIDE: [&str; 12] = ["Alpha1", "Alpha2", "Alpha3", "Alpha4", "Alpha5", "Alpha6", "Alpha7", "Alpha8", "Alpha9", "Alpha10", "Alpha11", "Alpha12"];

/// Two groups with one title, shown in either order, each keep their own level: the wide one collapses, the narrow
/// one stays whole, and re-ordering does not swap them.
#[trial]
fn groups_with_the_same_title_keep_their_own_level() {
    let swapped = Rc::new(Cell::new(false));
    let flag = swapped.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).show(ui, |row, _| {
            if flag.get() {
                group(row, "narrow", "Group", &["Only"]);
                group(row, "wide", "Group", &WIDE);
            } else {
                group(row, "wide", "Group", &WIDE);
                group(row, "narrow", "Group", &["Only"]);
            }
        });
    });
    fixture.room(vec2(420.0, 300.0));
    fixture.settle();
    assert!(fixture.by_label("Alpha1").is_none(), "the wide group is collapsed");
    assert!(fixture.by_label("Only").is_some(), "the narrow group of the same title stays whole");
    swapped.set(true);
    fixture.settle();
    assert!(fixture.by_label("Alpha1").is_none(), "the wide group stays collapsed after the groups swap places");
    assert!(fixture.by_label("Only").is_some(), "the narrow group stays whole after the groups swap places");
}

/// Under the scrolling fit a row too narrow for its groups keeps every group whole, labels and all, and scrolls
/// instead: the room that collapses the wide group under the default fit leaves it open, wider than the room.
#[trial]
fn the_scrolling_fit_keeps_every_group_whole_and_scrolls() {
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let look = RibbonLook::default().fit(RibbonFit::Scroll);
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
            group(row, "wide", "Group", &WIDE);
            group(row, "narrow", "Other", &["Only"]);
        });
    });
    fixture.room(vec2(420.0, 300.0));
    fixture.settle();
    let first = fixture.by_label("Alpha1").expect("the wide group keeps its first button");
    let last = fixture.by_label("Alpha12").expect("the wide group keeps its last button");
    assert!(last.rect.right() - first.rect.left() > 420.0, "the open group is wider than the room, so the row scrolls");
    assert!(fixture.by_label("Scroll ribbon right").is_some(), "the end chevron reaches the groups past the room");
}

/// A scrolling row that overflows cuts the group at its end short of the end chevron: that group shows in part, no
/// label shows under the chevron, and the groups before it still show.
#[trial]
fn an_overflowing_scrolling_row_cuts_its_last_group_clear_of_the_chevron() {
    const GROUPS: [(&str, [&str; 3]); 5] = [
        ("one", ["One1", "One2", "One3"]),
        ("two", ["Two1", "Two2", "Two3"]),
        ("three", ["Three1", "Three2", "Three3"]),
        ("four", ["Four1", "Four2", "Four3"]),
        ("five", ["Five1", "Five2", "Five3"]),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let look = RibbonLook::default().fit(RibbonFit::Scroll);
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
            for (key, labels) in &GROUPS {
                group(row, key, key, labels);
            }
        });
    });
    fixture.room(vec2(420.0, 300.0));
    fixture.settle();
    let chevron = fixture.by_label("Scroll ribbon right").expect("the row overflows the room").rect;
    let labels: Vec<_> = GROUPS.iter().flat_map(|(_, labels)| labels.iter().copied()).collect();
    let shown: Vec<_> = fixture
        .texts()
        .iter()
        .filter(|run| labels.contains(&run.text.as_str()))
        .filter(|run| run.rect.intersect(run.clip).width() > 0.0)
        .cloned()
        .collect();
    assert!(shown.iter().any(|run| run.text == "One1"), "the first group shows");
    for run in &shown {
        assert!(run.rect.intersect(run.clip).right() <= chevron.left() + 0.5, "{} shows clear of the end chevron", run.text);
    }
    assert!(shown.iter().any(|run| run.rect.right() > run.clip.right() + 0.5), "the group at the row's end shows in part, cut");
}

/// Five three-button groups in a scrolling row.
const FIVE: [(&str, [&str; 3]); 5] = [
    ("one", ["One1", "One2", "One3"]),
    ("two", ["Two1", "Two2", "Two3"]),
    ("three", ["Three1", "Three2", "Three3"]),
    ("four", ["Four1", "Four2", "Four3"]),
    ("five", ["Five1", "Five2", "Five3"]),
];

fn five_groups() -> Fixture {
    Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let look = RibbonLook::default().fit(RibbonFit::Scroll);
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
            for (key, labels) in &FIVE {
                group(row, key, key, labels);
            }
        });
    })
}

/// Whether the label `text` paints inside its clip.
fn painted(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|run| run.text == text && run.rect.intersect(run.clip).width() > 0.0)
}

/// Steps the row with its end chevron until the chevron goes, at most ten steps.
fn scroll_to_end(fixture: &mut Fixture) {
    for _ in 0..10 {
        let Some(chevron) = fixture.by_label("Scroll ribbon right") else { return };
        fixture.click(&chevron).settle();
    }
}

/// Scrolled to its end, the row shows its last group: no end chevron is left, so none keeps its slot.
#[trial]
fn a_scrolling_row_scrolled_to_its_end_shows_its_last_group() {
    let mut fixture = five_groups();
    fixture.room(vec2(420.0, 300.0));
    fixture.settle();
    scroll_to_end(&mut fixture);
    assert!(fixture.by_label("Scroll ribbon right").is_none(), "the end chevron goes at the row's end");
    assert!(painted(&fixture, "Five3"), "the last group shows at the row's end");
}

/// A gallery's More list hangs from its More button, below the ribbon row, clear of a taller control beside the
/// gallery, not from the gallery's own shorter rect.
#[trial]
fn a_gallerys_more_list_hangs_below_the_whole_ribbon_row() {
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let look = RibbonLook::default().row(22).fit(RibbonFit::Scroll);
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
            row.group(RibbonGroup::new("styles", "Styles", IconId::new("list").into()), |ui| {
                let paint = |_: &ContentPainterCx, _: egui::Rect| {};
                let items: Vec<GalleryItem<'_, usize>> =
                    (0..6).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) }).collect();
                let mut body = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                    Button::new("Inside").show(ui);
                };
                Gallery::new("Styles", &items, None).tiles(3, 3).more(GalleryMore::Body(&mut body)).show(ui);
            });
            row.group(RibbonGroup::new("tall", "Tall", IconId::new("list").into()), |ui| {
                Stack::new().show(ui, |ui, _| {
                    for label in ["First", "Second", "Third", "Fourth"] {
                        Button::new(label).show(ui);
                    }
                });
            });
        });
    });
    fixture.room(vec2(800.0, 400.0));
    fixture.settle();
    let more = fixture.by_label("More").expect("the gallery shows its More button");
    fixture.click(&more).settle();
    let inside = fixture.by_label("Inside").expect("More opens the list").rect;
    let fourth = fixture.by_label("Fourth").expect("the tall group shows").rect;
    assert!(inside.top() >= fourth.bottom(), "the list starts below the tallest control in the row");
    assert!(inside.left() >= more.rect.left(), "the list hangs from the More button, not from the gallery's start");
}

/// A row wider than its room stands as high as the same row in a room it fits: its overflow shows as the edge
/// chevrons, and no scroll bar takes height under the groups, so what follows the ribbon stays put on every tab.
#[trial]
fn an_overflowing_row_keeps_the_height_of_one_that_fits() {
    let below = Rc::new(Cell::new(f32::NAN));
    let seen = below.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let look = RibbonLook::default().fit(RibbonFit::Scroll);
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
            group(row, "wide", "Group", &WIDE);
        });
        seen.set(ui.cursor().top());
    });
    fixture.room(vec2(2000.0, 300.0));
    fixture.settle();
    assert!(fixture.by_label("Scroll ribbon right").is_none(), "the wide room fits the row");
    let fits = below.get();
    fixture.room(vec2(420.0, 300.0));
    fixture.settle();
    assert!(fixture.by_label("Scroll ribbon right").is_some(), "the narrow room overflows the row");
    assert_eq!(below.get(), fits, "what follows the overflowing ribbon starts where it did when the row fit");
}

/// Under a look that sets the row height, a field in the ribbon stands as high as a one-line button, so a group of
/// fields stacked three high fills the same body as three buttons and keeps the ribbon one height.
#[trial]
fn a_ribbon_field_takes_the_looks_row_height() {
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let look = RibbonLook::default().row(22).fit(RibbonFit::Scroll);
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
            row.group(RibbonGroup::new("timing", "Timing", IconId::new("list").into()), |ui| {
                Button::new("Start").show(ui);
                NumberField::new("Duration", Bind::given(Some(0.5))).show(ui);
            });
        });
    });
    fixture.room(vec2(800.0, 300.0));
    fixture.settle();
    let button = fixture.by_label("Start").expect("the button shows").rect;
    let field = fixture.by_label("Duration").expect("the field shows").rect;
    assert_eq!(field.height(), button.height(), "the field takes the ribbon's row height, as the button does");
}

/// A collapsed group opens a popover; a menu opened from a split button inside it and a pick from that menu leave
/// the popover open, and a press outside closes it.
#[trial]
fn a_collapsed_groups_popover_stays_open_while_a_child_popup_is_used() {
    let picked: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
    let seen = picked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let entries = [Entry::new(1_usize, "Keep text only"), Entry::new(2, "Paste values")];
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).show(ui, |row, _| {
            // Every control is stacked, so the clipboard group is as wide at the compact level as at the full one.
            row.group(RibbonGroup::new("clip", "Clipboard", IconId::new("list").into()), |ui| {
                if let Some(entry) = SplitButton::new("Paste", &entries).arrangement(Arrangement::Stacked).show(ui).chosen {
                    seen.borrow_mut().push(entry);
                }
                for label in &WIDE[..4] {
                    Button::new(*label).arrangement(Arrangement::Stacked).show(ui);
                }
            });
            group(row, "wide", "Wide", &WIDE);
        });
    });
    // The room is the clipboard group's own width and a little more, measured where both groups show whole: its content
    // alone fits, so its popover shows whole, but not beside the wide group's least, so the fit collapses it. Measured,
    // not a fixed room, so the trial does not hang on the buttons' padding.
    fixture.room(vec2(2000.0, 300.0));
    fixture.settle();
    let whole = fixture.by_label("Clipboard").expect("the clipboard group shows whole in a wide room").rect.width();
    fixture.room(vec2(whole + 8.0, 300.0));
    fixture.settle();
    assert!(fixture.by_label("Paste").is_none(), "the group is collapsed");
    let button = fixture.by_label("Clipboard").expect("the collapsed group's button");
    fixture.click(&button).idle(3);
    assert!(fixture.by_label("Paste").is_some(), "the button opens the group's popover");
    fixture.key(Key::ArrowDown, Modifiers::ALT).idle(3);
    fixture.key(Key::Enter, Modifiers::NONE).idle(3);
    assert_eq!(picked.borrow().clone(), vec![1], "the split button's menu picked its first row");
    assert!(fixture.by_label("Paste").is_some(), "the group's popover is still open after a pick from a menu opened inside it");
    fixture.click_at(Pos2::new(whole + 3.0, 295.0)).idle(3);
    assert!(fixture.by_label("Paste").is_none(), "a press outside closes the popover");
}

/// The ribbon's inspected record of the latest real run.
type Controls = Rc<RefCell<Option<Arc<Recorded>>>>;

/// The x at which the latest frame painted the group titled `title`: its rect in the ribbon's record, which maps each
/// element through the layer it shows on (the slide's), unlike its access bounds, which stay in that layer's points.
fn group_x(controls: &Controls, title: &str) -> f32 {
    let recorded = controls.borrow();
    let named = |element: &&Element| element.part.is_none() && element.facts.as_ref().and_then(|facts| facts.name.as_deref()) == Some(title);
    let elements: &[Element] = recorded.as_deref().map_or(&[], |recorded| recorded.elements.as_slice());
    elements.iter().filter(named).min_by_key(|element| element.depth).map_or(f32::NAN, |element| element.rect.left())
}

/// A ribbon of three tabs with one group each, showing the tab `shown` holds; `controls` takes its record.
fn slide_rig(shown: &Rc<Cell<usize>>, controls: &Controls, direction: Direction, motion: MotionMode) -> Fixture {
    let state = shown.clone();
    let record = controls.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "One"), RibbonTab::new(1, "Two"), RibbonTab::new(2, "Three")];
        let out = Ribbon::new("Ribbon", &tabs, Bind::given(state.get())).show(ui, |row, tab| match tab {
            0 => group(row, "a", "Alpha", &["First"]),
            1 => group(row, "b", "Beta", &["Second"]),
            _ => group(row, "c", "Gamma", &["Third"]),
        });
        if let Some(next) = out.shown {
            state.set(next);
        }
        if let Some(controls) = out.controls {
            *record.borrow_mut() = Some(controls);
        }
    });
    fixture.direction(direction).motion(motion).room(vec2(600.0, 300.0));
    fixture.settle();
    fixture
}

/// The x of the group of tab `to` on the first frame it shows after a click on its tab while tab `from` showed, and
/// at rest. The click's release reports the tab through `RibbonOutput::shown`; the rig applies it, so the frame after
/// the release (the click's idle frame) is the first that shows the new row.
fn slide(direction: Direction, motion: MotionMode, from: usize, to: usize) -> (f32, f32) {
    let shown = Rc::new(Cell::new(from));
    let controls: Controls = Rc::new(RefCell::new(None));
    let mut fixture = slide_rig(&shown, &controls, direction, motion);
    let tab = fixture.by_label(["One", "Two", "Three"][to]).expect("the tab to change to");
    fixture.click(&tab);
    assert_eq!(shown.get(), to, "the click on the tab showed it");
    let title = ["Alpha", "Beta", "Gamma"][to];
    // At rest `Region::slide` stays inline with no transform layer; the frame that spawns the transform `Area` discards
    // its first pass, so the row shows on that very frame.
    let first = group_x(&controls, title);
    assert!(!first.is_nan(), "the row is shown on the first frame of the slide");
    // The slide is a tween on the frame clock: two seconds of clock bring it to rest in the frames a settle runs.
    fixture.advance(2.0).settle();
    let rest = group_x(&controls, title);
    (first, rest)
}

/// A tab change slides the new group row in from the side of the new tab (mirrored in right-to-left) and reaches
/// rest; with reduced motion the row is at rest on the first frame.
#[trial]
fn a_tab_change_slides_the_row_in_from_the_new_tabs_side_and_shows_at_rest_under_reduced_motion() {
    let (first, rest) = slide(Direction::Ltr, MotionMode::Full, 0, 2);
    assert!(first > rest + 1.0, "a later tab's row starts toward the end side: {first} vs {rest}");
    let (first, rest) = slide(Direction::Ltr, MotionMode::Full, 2, 0);
    assert!(first < rest - 1.0, "an earlier tab's row starts toward the start side: {first} vs {rest}");
    let (first, rest) = slide(Direction::Rtl, MotionMode::Full, 0, 2);
    assert!(first < rest - 1.0, "under right-to-left the sides mirror: {first} vs {rest}");
    let (first, rest) = slide(Direction::Rtl, MotionMode::Full, 2, 0);
    assert!(first > rest + 1.0, "under right-to-left the sides mirror: {first} vs {rest}");
    let (first, rest) = slide(Direction::Ltr, MotionMode::Reduced, 0, 2);
    assert!((first - rest).abs() < 0.5, "with reduced motion the row shows at rest at once: {first} vs {rest}");
}

/// What each group's content did, by the group's key: how many times it ran in a measuring run since the counts were
/// cleared, and the level its last real run showed it at.
type Runs = Rc<RefCell<HashMap<&'static str, (u32, GroupLevel)>>>;

/// A group like [`group`] whose content counts its runs in `runs`.
fn counted(row: &mut RibbonRow<'_>, runs: &Runs, key: &'static str, labels: [&'static str; 2]) {
    let runs = runs.clone();
    row.group(RibbonGroup::new(key, key, IconId::new("list").into()), move |ui| {
        let level = Env::of(ui).get::<GroupLevel>();
        let measuring = is_measuring(ui.ctx());
        let mut runs = runs.borrow_mut();
        let entry = runs.entry(key).or_insert((0, level));
        if measuring {
            entry.0 += 1;
        } else {
            entry.1 = level;
        }
        for label in labels {
            Button::new(label).arrangement(Arrangement::Stacked).show(ui);
        }
    });
}

/// The measuring runs of `key`'s content since the counts were cleared.
fn measured(runs: &Runs, key: &str) -> u32 {
    runs.borrow().get(key).map_or(0, |(count, _)| *count)
}

/// The level `key`'s group last showed at.
fn level(runs: &Runs, key: &str) -> GroupLevel {
    runs.borrow().get(key).map_or(GroupLevel::Full, |(_, level)| *level)
}

/// Clears the measuring counts, keeping the levels.
fn clear(runs: &Runs) {
    for (count, _) in runs.borrow_mut().values_mut() {
        *count = 0;
    }
}

const KEYS: [&str; 4] = ["one", "two", "three", "four"];

/// Count trial of the run model: a settled ribbon runs no group's content in a measuring run; each shows once, at its
/// kept level.
#[trial]
fn a_settled_ribbon_runs_each_group_body_once() {
    let runs: Runs = Rc::new(RefCell::new(HashMap::new()));
    let seen = runs.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).show(ui, |row, _| {
            counted(row, &seen, "one", ["Alpha", "Beta"]);
            counted(row, &seen, "two", ["Gamma", "Delta"]);
            counted(row, &seen, "three", ["Epsilon", "Zeta"]);
            counted(row, &seen, "four", ["Eta", "Theta"]);
        });
    });
    fixture.room(vec2(900.0, 300.0));
    fixture.settle();
    assert!(KEYS.iter().all(|key| level(&runs, key) == GroupLevel::Full), "every group shows in full in a wide room");
    clear(&runs);
    fixture.idle(1);
    assert!(KEYS.iter().all(|key| measured(&runs, key) == 0), "a pass with unchanged inputs measures no group: {:?}", runs.borrow());
    assert!(last_pass_measuring_runs(fixture.ctx()).is_empty(), "a pass with unchanged inputs runs no measuring run");
}

/// Every open group's title sits on one line at the foot of the row whatever its content's height: a group of one
/// button, a group of three stacked rows and a group of one stacked button.
#[trial]
fn every_open_groups_title_sits_on_one_line() {
    let mut fixture = Fixture::new(|ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).show(ui, |row, _| {
            row.group(RibbonGroup::new("short", "Short", IconId::new("list").into()), |ui| {
                Button::new("One").show(ui);
            });
            row.group(RibbonGroup::new("rows", "Rows", IconId::new("list").into()), |ui| {
                Stack::new().show(ui, |ui, _| {
                    for label in ["First", "Second", "Third"] {
                        Button::new(label).show(ui);
                    }
                });
            });
            group(row, "big", "Big", &["Large"]);
        });
    });
    fixture.room(vec2(900.0, 400.0));
    fixture.settle();
    let baseline = |title: &str| fixture.texts().iter().find(|run| run.text == title).map_or(f32::NAN, |run| run.baseline);
    let (short, rows, big) = (baseline("Short"), baseline("Rows"), baseline("Big"));
    assert!((short - rows).abs() < 0.5, "a one-button group's title is on the line of a three-row group's: {short} against {rows}");
    assert!((big - rows).abs() < 0.5, "a stacked button group's title is on the same line: {big} against {rows}");
}

/// A group's title sits directly under its body on one line shared by groups with and without a dialog launcher, the
/// launcher sits on that line at the group's end, and each group, its separator with it, is no taller than its body
/// and title: in a room much taller than the ribbon, no group takes more height than that.
#[trial]
fn a_groups_title_sits_under_its_body_and_the_group_ends_with_it() {
    let mut fixture = Fixture::new(|ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).show(ui, |row, _| {
            row.group(RibbonGroup::new("plain", "Plain", IconId::new("list").into()), |ui| {
                Stack::new().show(ui, |ui, _| {
                    for label in ["First", "Second", "Third"] {
                        Button::new(label).show(ui);
                    }
                });
            });
            row.group(RibbonGroup::new("launched", "Launched", IconId::new("list").into()).launcher(CommandRef::new("group.dialog")), |ui| {
                Button::new("Large").arrangement(Arrangement::Stacked).show(ui);
            });
        });
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    let run = |title: &str| fixture.texts().iter().find(|run| run.text == title).cloned().expect("the title shows");
    let (plain, launched) = (run("Plain"), run("Launched"));
    assert!(
        (plain.baseline - launched.baseline).abs() < 0.5,
        "a launcher does not move its group's title: {} against {}",
        plain.baseline,
        launched.baseline
    );
    let third = fixture.by_label("Third").expect("the third row").rect;
    assert!(plain.rect.top() >= third.bottom() - 0.5, "the title {:?} is under the body {third:?}", plain.rect);
    assert!(plain.rect.top() - third.bottom() < plain.rect.height(), "the title {:?} sits directly under the body {third:?}", plain.rect);
    let launcher = fixture.by_label("Launched settings").expect("the launcher").rect;
    assert!((launcher.center().y - launched.rect.center().y).abs() <= 1.0, "the launcher {launcher:?} is on the title's line {:?}", launched.rect);
    assert!(launcher.contains_rect(launched.rect), "the launcher {launcher:?} covers the full caption row containing {:?}", launched.rect);
    // The ribbon's row is a group too: the title's own group is the narrowest one around it.
    let launched_group = fixture
        .by_role(Role::GROUP)
        .into_iter()
        .filter(|group| group.rect.contains(launched.rect.center()))
        .min_by(|a, b| a.rect.width().total_cmp(&b.rect.width()))
        .expect("the launched group");
    assert!(
        launcher.left() <= launched_group.rect.left() + 0.5,
        "the launcher {launcher:?} reaches the reading start of its group {launched_group:?}"
    );
    assert!(launcher.right() <= launched_group.rect.right(), "the launcher {launcher:?} stays in its group {launched_group:?}");
    let foot = plain.rect.bottom().max(launcher.bottom());
    for group in
        fixture.by_role(Role::GROUP).iter().filter(|group| group.rect.contains(plain.rect.center()) || group.rect.contains(launched.rect.center()))
    {
        assert!(group.rect.bottom() <= foot + 2.0, "the group {:?} ends with its title (at {foot}), not further down the room", group.rect);
    }
}

/// A titled group's launcher covers the caption row from edge to edge of the group's content, whichever of the body and
/// the title is wider, in both reading directions and in a row that scrolls, whether or not its groups fit: a press on
/// the title or on the empty start of the row runs its command once. Its icon keeps clear of a title as wide as the
/// group.
#[trial]
fn a_press_anywhere_on_a_caption_row_runs_the_groups_launcher() {
    use craft_ui::runtime::frame::take_output;

    const WIDE_BODY: &str = "A control much wider than the title";
    const LONG_TITLE: &str = "A title much wider than its body";
    const NARROW: f32 = 300.0;
    let scrolls = RibbonLook::default().fit(RibbonFit::Scroll);
    let looks = [(RibbonLook::default(), 900.0), (scrolls, 900.0), (scrolls, NARROW)];
    for (direction, (look, room)) in [Direction::Ltr, Direction::Rtl].into_iter().flat_map(|direction| looks.map(|look| (direction, look))) {
        let mut fixture = Fixture::new(move |ui| {
            let tabs = [RibbonTab::new(0_usize, "Home")];
            let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
                row.group(RibbonGroup::new("body", "Body", IconId::new("list").into()).launcher(CommandRef::new("body.dialog")), |ui| {
                    Button::new(WIDE_BODY).show(ui);
                });
                row.group(RibbonGroup::new("title", LONG_TITLE, IconId::new("list").into()).launcher(CommandRef::new("title.dialog")), |ui| {
                    Button::new("One").show(ui);
                });
            });
        });
        fixture.direction(direction).room(vec2(room, 400.0)).motion(MotionMode::Reduced).settle();
        let shapes = fixture.frame_shapes();
        let mut groups = vec![("Body", "body.dialog"), (LONG_TITLE, "title.dialog")];
        if room == NARROW {
            groups.truncate(1);
            let past = fixture.by_label(&format!("{LONG_TITLE} settings")).expect("its launcher").rect;
            assert!(past.left() < 0.0 || past.right() > room, "the row overflows its {room} points: {past:?}");
        }
        for (title, command) in groups {
            let caption = fixture.texts().iter().find(|run| run.text == title).expect("the title shows").rect;
            let launcher = fixture.by_label(&format!("{title} settings")).expect("the launcher").rect;
            if title == LONG_TITLE {
                assert!(launcher.width() >= caption.width() + 2.0 * launcher.height() - 0.5, "{launcher:?} keeps its icon's room beside {caption:?}");
            } else {
                let body = fixture.by_label(WIDE_BODY).expect("the body").rect;
                assert!(
                    (launcher.left() - body.left()).abs() <= 0.5 && (launcher.right() - body.right()).abs() <= 0.5,
                    "the launcher {launcher:?} spans the content {body:?}"
                );
            }
            let icon = shapes
                .iter()
                .filter(|shape| !matches!(shape, egui::Shape::Text(_)))
                .map(egui::Shape::visual_bounding_rect)
                .filter(|rect| rect.is_positive() && launcher.expand(1.0).contains_rect(*rect))
                .reduce(|all, rect| all.union(rect))
                .expect("the launcher's icon paints");
            let clear = if direction.is_rtl() { icon.right() <= caption.left() } else { icon.left() >= caption.right() };
            assert!(clear, "{direction:?}: the icon {icon:?} is past the reading end of the title {caption:?}");
            let start = if direction.is_rtl() { launcher.right() - 2.0 } else { launcher.left() + 2.0 };
            for at in [caption.center(), Pos2::new(start, launcher.center().y)] {
                let _ = take_output(fixture.ctx());
                fixture.click_at(at).settle();
                let fired: Vec<_> = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command).collect();
                assert_eq!(fired, vec![CommandRef::new(command)], "{direction:?}: a press at {at:?} on {title} runs its launcher once");
            }
        }
    }
}

/// Omitting painted titles frees their line while retaining group names. A launcher has its own end strip, so it
/// cannot cover even the last full-height control, in either reading direction.
#[trial]
fn an_untitled_ribbon_draws_no_group_titles_and_keeps_their_names() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let untitled = Rc::new(Cell::new(false));
        let flag = untitled.clone();
        let title_line = Rc::new(Cell::new(0.0_f32));
        let metric = title_line.clone();
        let launcher_name = Rc::new(RefCell::new(Label::Empty));
        let name = launcher_name.clone();
        let mut fixture = Fixture::new(move |ui| {
            let env = Env::of(ui);
            metric.set(env.tokens.typography.caption.line_height);
            *name.borrow_mut() = Label::from(env.words::<GroupWords>().launcher.fill(&[("title", "Launched")]));
            let tabs = [RibbonTab::new(0_usize, "Home")];
            let look = RibbonLook::new(30, 17).row(22);
            let look = if flag.get() { look.untitled() } else { look };
            Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
                row.group(RibbonGroup::new("plain", "Plain", IconId::new("list").into()), |ui| {
                    Button::new("First action").show(ui);
                });
                row.group(RibbonGroup::new("launched", "Launched", IconId::new("list").into()).launcher(CommandRef::new("group.dialog")), |ui| {
                    Button::new("Final action").sizing(Sizing::FillHeight).show(ui);
                });
            });
        });
        fixture.direction(direction).room(vec2(900.0, 700.0)).motion(MotionMode::Reduced).settle();
        let titled = fixture.by_label("Plain").expect("the titled group").rect;
        untitled.set(true);
        fixture.settle();
        let plain = fixture.by_label("Plain").expect("the untitled group retains its name").rect;
        let group = fixture.by_label("Launched").expect("the launcher group retains its name").rect;
        assert!(titled.height() > plain.height(), "omitting titles frees their line");
        assert!((titled.height() - plain.height() - title_line.get()).abs() < 0.5, "the freed height is the title line, rather than content height");
        assert!(fixture.texts().iter().all(|run| run.text != "Plain" && run.text != "Launched"), "group titles are not painted");
        let launcher = fixture.by_label(launcher_name.borrow().as_str()).expect("the named launcher").rect;
        let control = fixture.by_label("Final action").expect("the final full-height control").rect;
        assert!(group.contains_rect(launcher), "the launcher stays within the group");
        assert!(control.height() > launcher.height(), "the final control occupies the content height");
        let overlap = control.intersect(launcher);
        assert!(overlap.width() <= 0.0 || overlap.height() <= 0.0, "the reserved strip prevents overlap");
        assert!((launcher.bottom() - group.bottom()).abs() < 0.5, "the launcher sits at the foot");
        if direction.is_rtl() {
            assert!(launcher.right() <= control.left(), "the launcher strip is at the left under right-to-left");
            assert!(launcher.center().x < group.center().x, "the launcher occupies the end corner");
        } else {
            assert!(launcher.left() >= control.right(), "the launcher strip follows the final control");
            assert!(launcher.center().x > group.center().x, "the launcher occupies the end corner");
        }
    }
}

/// A card body is a raised card that stands in from the ribbon's sides, below its tab strip, and holds every group:
/// painted over the whole row, it met the window's edges and read as a flat band. The card has no edge, as the old
/// ribbon's card had none.
#[trial]
fn a_card_body_stands_in_from_the_ribbons_edges_and_holds_its_groups() {
    fn fills(shapes: &[egui::Shape], out: &mut Vec<(egui::Rect, egui::Color32)>, edges: &mut Vec<egui::Rect>) {
        for shape in shapes {
            match shape {
                egui::Shape::Vec(inner) => fills(inner, out, edges),
                egui::Shape::Rect(rect) => {
                    out.push((rect.rect, rect.fill));
                    if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 {
                        edges.push(rect.rect);
                    }
                }
                egui::Shape::Path(path) if path.stroke.width > 0.0 => edges.push(path.visual_bounding_rect()),
                _ => {}
            }
        }
    }

    for direction in [Direction::Ltr, Direction::Rtl] {
        let seen = Rc::new(Cell::new((egui::Rect::NOTHING, egui::Color32::TRANSPARENT)));
        let held = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let [r, g, b, a] = Env::of(ui).tokens.tokens().color.surface.raised.0;
            held.set((ui.max_rect(), egui::Color32::from_rgba_unmultiplied(r, g, b, a)));
            let tabs = [RibbonTab::new(0_usize, "Home")];
            let look = RibbonLook::new(30, 17).row(22).body(craft_menu::ribbon::RibbonBody::Card);
            Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
                group(row, "first", "First", &["One"]);
                group(row, "second", "Second", &["Two"]);
            });
        });
        fixture.direction(direction).room(vec2(900.0, 400.0)).motion(MotionMode::Reduced).settle();
        let (room, raised) = seen.get();
        let (mut painted, mut edges) = (Vec::new(), Vec::new());
        fills(&fixture.frame_shapes(), &mut painted, &mut edges);
        let groups = fixture.by_label("First").expect("the first group").rect.union(fixture.by_label("Second").expect("the second group").rect);
        let card = painted
            .iter()
            .filter(|(rect, fill)| *fill == raised && rect.contains_rect(groups))
            .map(|(rect, _)| *rect)
            .next()
            .unwrap_or_else(|| panic!("a raised card holds the groups {groups:?}: {painted:?}"));
        let tab = fixture.by_label("Home").expect("the tab").rect;
        assert!(card.left() > room.left() && card.right() < room.right(), "the card stands in from both sides of {room:?}: {card:?}");
        assert!(card.top() >= tab.bottom(), "the card sits below the tab strip {tab:?}: {card:?}");
        let framed = edges.iter().find(|edge| edge.expand(1.0).contains_rect(card) && card.expand(1.0).contains_rect(**edge));
        assert!(framed.is_none(), "the card {card:?} has no edge: {framed:?}");
    }
}

/// Each tab keeps its own offset, including while hidden. The query includes a pending chevron jump before
/// layout applies it, and rerunning the input frame does not apply the click again.
#[trial]
fn a_tab_keeps_its_own_group_row_scroll_offset_when_it_is_picked_again() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Tab {
        One,
        Two,
    }

    let selected = Rc::new(Cell::new(Tab::One));
    let shown = selected.clone();
    let pending = Rc::new(Cell::new(0.0_f64));
    let seen = pending.clone();
    let rerun = Rc::new(Cell::new(false));
    let discard = rerun.clone();
    let forward_name = Rc::new(RefCell::new(Label::Empty));
    let name = forward_name.clone();
    let id = Id::unique("ribbon.scroll_trial");
    let mut fixture = Fixture::new(move |ui| {
        if discard.take() {
            ui.ctx().request_discard("the ribbon input frame runs twice");
        }
        *name.borrow_mut() = Env::of(ui).words::<RibbonWords>().scroll_right.clone();
        let tab = shown.get();
        let before = Ribbon::<Tab>::scroll_position(ui.ctx(), id, &tab);
        let tabs = [RibbonTab::new(Tab::One, "One"), RibbonTab::new(Tab::Two, "Two")];
        let out = Ribbon::new("Ribbon", &tabs, Bind::given(tab)).id(id).show(ui, |row, _| {
            for (key, title) in ["First group", "Second group", "Third group", "Fourth group", "Fifth group", "Sixth group"].into_iter().enumerate() {
                row.group(RibbonGroup::new(key, title, IconId::new("list").into()), |ui| {
                    for label in WIDE {
                        Button::new(label).arrangement(Arrangement::Stacked).show(ui);
                    }
                });
            }
        });
        let after = Ribbon::<Tab>::scroll_position(ui.ctx(), id, &tab);
        seen.set(seen.get().max(after.x - before.x));
        if let Some(next) = out.shown {
            shown.set(next);
        }
    });
    assert_eq!(Ribbon::<Tab>::scroll_position(fixture.ctx(), id, &Tab::One), craft_behavior::ScrollPos::default(), "an unshown row has no offset");
    fixture.room(vec2(300.0, 300.0)).motion(MotionMode::Reduced).settle();
    let start = fixture.by_label("First group").expect("the first tab's first group").rect.left();
    let zero = Ribbon::<Tab>::scroll_position(fixture.ctx(), id, &Tab::One);
    let forward = fixture.by_label(forward_name.borrow().as_str()).expect("overflow exposes the forward chevron");
    rerun.set(true);
    fixture.click(&forward).settle();
    let scrolled = fixture.by_label("First group").expect("the scrolled first group").rect.left();
    let offset = Ribbon::<Tab>::scroll_position(fixture.ctx(), id, &Tab::One);
    assert!(scrolled < start, "the chevron moves the first row");
    assert!(offset.x > zero.x, "the query follows the actual scroll state");
    assert!(pending.get() > 0.0, "the query includes a jump before the next pass places the row");

    let second = fixture.by_label("Two").expect("the second tab");
    fixture.click(&second).settle();
    let second_start = fixture.by_label("First group").expect("the second tab's first group").rect.left();
    assert!((second_start - start).abs() < 0.5, "the second tab starts independently of the first");
    assert_eq!(Ribbon::<Tab>::scroll_position(fixture.ctx(), id, &Tab::Two), zero, "the second tab owns an untouched offset");
    assert_eq!(Ribbon::<Tab>::scroll_position(fixture.ctx(), id, &Tab::One), offset, "the query retains a hidden tab's offset");

    let first = fixture.by_label("One").expect("the first tab");
    fixture.click(&first).settle();
    let restored = fixture.by_label("First group").expect("the restored first group").rect.left();
    assert!((restored - scrolled).abs() < 0.5, "returning to the first tab restores its position");
    assert_eq!(Ribbon::<Tab>::scroll_position(fixture.ctx(), id, &Tab::One), offset, "the query follows the restored tab");
}

/// Presses and releases the secondary button at `at`, a frame each.
fn right_click(fixture: &mut Fixture, at: Pos2) {
    let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    fixture.frame(vec![Event::PointerMoved(at), button(true)]);
    fixture.frame(vec![button(false)]);
    fixture.idle(1);
}

/// The row the ribbon's context menu body shows.
const MENU_ROW: &str = "Add to Quick Access Toolbar";

/// A right click on a ribbon control opens the ribbon's own menu, whose body gets the control's bound command; the
/// menu stays open on a pass with no new input, and Escape closes it with focus back on the control. A right click on
/// a tab opens it with no command.
#[trial]
fn a_right_click_on_a_control_opens_the_ribbons_menu_with_its_command() {
    let menus: Rc<RefCell<Vec<Option<CommandRef>>>> = Rc::new(RefCell::new(Vec::new()));
    let paste_id = Rc::new(Cell::new(Id::NULL));
    let (seen, at) = (menus.clone(), paste_id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home"), RibbonTab::new(1, "Insert")];
        let mut body = |ui: &mut Ui, request: &RibbonMenuRequest, _: &mut BodyCx<'_>| {
            seen.borrow_mut().push(request.command.clone());
            MenuItem::new(MENU_ROW).show(ui);
        };
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).context_menu(&mut body).show(ui, |row, _| {
            row.group(RibbonGroup::new("clip", "Clipboard", IconId::new("list").into()), |ui| {
                at.set(Button::new("Paste").command(CommandRef::new("edit.paste")).arrangement(Arrangement::Stacked).show(ui).response.id);
            });
        });
    });
    fixture.room(vec2(600.0, 300.0));
    fixture.settle();
    let paste = fixture.by_label("Paste").expect("the control");
    // The control holds focus, so the menu has a stop to give it back to. A press on a button acts and moves no focus
    // to it (press focus kind 3, `classify_press`), so a Focus request puts it there.
    fixture.access(AccessActionKind::Focus, &paste).settle();
    assert_eq!(fixture.focused(), Some(paste_id.get()), "the Focus request focused the control");
    right_click(&mut fixture, paste.rect.center());
    assert!(fixture.by_label(MENU_ROW).is_some(), "the right click opens the ribbon's menu");
    assert!(
        menus.borrow().iter().all(|command| *command == Some(CommandRef::new("edit.paste"))) && !menus.borrow().is_empty(),
        "the body gets the control's command: {:?}",
        menus.borrow()
    );

    menus.borrow_mut().clear();
    fixture.idle(1);
    assert!(fixture.by_label(MENU_ROW).is_some(), "the menu stays open on a pass with no new input");
    assert!(!menus.borrow().is_empty(), "its body runs on that pass");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label(MENU_ROW).is_none(), "Escape closes the menu");
    assert_eq!(fixture.focused(), Some(paste_id.get()), "focus is back on the control");

    menus.borrow_mut().clear();
    let tab = fixture.by_label("Insert").expect("a tab");
    right_click(&mut fixture, tab.rect.center());
    assert!(fixture.by_label(MENU_ROW).is_some(), "a right click on a tab opens the menu");
    assert!(menus.borrow().iter().all(Option::is_none) && !menus.borrow().is_empty(), "a tab's request carries no command: {:?}", menus.borrow());
}

/// A ribbon with a context menu declares it on the node of every control it answers for (one with a bound command),
/// so automation and assistive technology can ask for it; a control with no command, which the menu does not answer
/// for, offers none, and a settled row keeps the offer.
#[trial]
fn a_ribbon_control_with_a_command_offers_its_context_menu() {
    let ids = Rc::new(RefCell::new([Id::NULL; 2]));
    let at = ids.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let mut body = |ui: &mut Ui, _: &RibbonMenuRequest, _: &mut BodyCx<'_>| {
            MenuItem::new(MENU_ROW).show(ui);
        };
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).context_menu(&mut body).show(ui, |row, _| {
            row.group(RibbonGroup::new("insert", "Insert", IconId::new("list").into()), |ui| {
                let bound = Button::new("Pictures").command(CommandRef::new("insert.picture")).arrangement(Arrangement::Stacked).show(ui);
                let unbound = Button::new("Plain").show(ui);
                *at.borrow_mut() = [bound.response.id, unbound.response.id];
            });
        });
    });
    fixture.room(vec2(600.0, 300.0));
    fixture.settle();
    let [bound, unbound] = *ids.borrow();
    assert!(fixture.tree().declares(bound, Declared::ContextMenu), "the control with a command offers the ribbon's menu");
    assert!(!fixture.tree().declares(unbound, Declared::ContextMenu), "a control the menu does not answer for offers none");
    fixture.idle(3);
    assert!(fixture.tree().declares(bound, Declared::ContextMenu), "the settled row keeps the offer");
}

/// A right click on the empty background of the ribbon's row opens the ribbon's menu with no command.
#[trial]
fn a_right_click_on_the_row_background_opens_the_menu_with_no_command() {
    let menus: Rc<RefCell<Vec<Option<CommandRef>>>> = Rc::new(RefCell::new(Vec::new()));
    let seen = menus.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let mut body = |ui: &mut Ui, request: &RibbonMenuRequest, _: &mut BodyCx<'_>| {
            seen.borrow_mut().push(request.command.clone());
            MenuItem::new(MENU_ROW).show(ui);
        };
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).context_menu(&mut body).show(ui, |row, _| {
            group(row, "clip", "Clipboard", &["Paste"]);
        });
    });
    fixture.room(vec2(600.0, 300.0));
    fixture.settle();
    let paste = fixture.by_label("Paste").expect("the control");
    right_click(&mut fixture, Pos2::new(500.0, paste.rect.center().y));
    assert!(fixture.by_label(MENU_ROW).is_some(), "a right click on empty row space opens the menu");
    assert!(menus.borrow().iter().all(Option::is_none) && !menus.borrow().is_empty(), "the row background carries no command: {:?}", menus.borrow());
}

/// What a ribbon of a one-button group, a group of three rows and a group of one stacked button shows in its first
/// frame and once settled: the ribbon's rect, and each group's rect, whose foot its title sits at, from the first frame
/// that shows the groups (the slide's layer shows nothing in its first frame).
fn first_and_settled() -> [(egui::Rect, [egui::Rect; 3]); 2] {
    let rect = Rc::new(Cell::new(egui::Rect::NOTHING));
    let controls: Controls = Rc::new(RefCell::new(None));
    let (out, record) = (rect.clone(), controls.clone());
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let shown = Stack::new().show(ui, |ui, _| {
            let shown = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).show(ui, |row, _| {
                row.group(RibbonGroup::new("short", "Short", IconId::new("list").into()), |ui| {
                    Button::new("One").show(ui);
                });
                row.group(RibbonGroup::new("rows", "Rows", IconId::new("list").into()).launcher(CommandRef::new("group.dialog")), |ui| {
                    Stack::new().show(ui, |ui, _| {
                        for label in ["First", "Second", "Third"] {
                            Button::new(label).show(ui);
                        }
                    });
                });
                group(row, "big", "Big", &["Large"]);
            });
            if let Some(controls) = shown.controls {
                *record.borrow_mut() = Some(controls);
            }
        });
        if !ui.is_sizing_pass() && !is_measuring(ui.ctx()) {
            out.set(shown.output.rect);
        }
    });
    fixture.room(vec2(900.0, 400.0));
    // A group is the outermost element of the ribbon's record named by its title: the record maps it through the
    // slide's layer, which shows nothing in its first frame.
    let seen = |_: &Fixture| {
        let recorded = controls.borrow();
        let elements: &[Element] = recorded.as_deref().map_or(&[], |recorded| recorded.elements.as_slice());
        let group = |title: &str| {
            let named = |element: &&Element| element.part.is_none() && element.facts.as_ref().and_then(|facts| facts.name.as_deref()) == Some(title);
            elements.iter().filter(named).min_by_key(|element| element.depth).map_or(egui::Rect::NOTHING, |element| element.rect)
        };
        (rect.get(), [group("Short"), group("Rows"), group("Big")])
    };
    fixture.frame(Vec::new());
    let (first, mut groups) = seen(&fixture);
    for _ in 0..2 {
        if groups.iter().all(|group| group.is_finite()) {
            break;
        }
        fixture.frame(Vec::new());
        groups = seen(&fixture).1;
    }
    fixture.settle();
    [(first, groups), seen(&fixture)]
}

/// The ribbon measures right in its first frame: no group stands taller than its content and title then, so a host
/// that lays out under the ribbon (a document view scrolling its caret into view) never sees a taller ribbon first.
#[trial]
fn the_ribbon_is_its_settled_height_in_its_first_frame() {
    let [(first, _), (settled, _)] = first_and_settled();
    assert!(settled.height() > 0.0, "the ribbon shows: {settled:?}");
    assert!((first.height() - settled.height()).abs() < 0.5, "the first frame's ribbon {first:?} is as tall as the settled one {settled:?}");
}

/// Every group fills the row's line in the first frame that shows it, so every title, at its group's foot, sits on the
/// settled line from the start.
#[trial]
fn group_titles_sit_at_the_foot_in_the_first_frame() {
    let [(_, first), (_, settled)] = first_and_settled();
    let foot = settled[1].bottom();
    for (title, (first, settled)) in ["Short", "Rows", "Big"].into_iter().zip(first.into_iter().zip(settled)) {
        assert!(
            (first.bottom() - foot).abs() < 0.5,
            "in the first frame that shows it the group {title} {first:?} ends on the settled foot ({foot})"
        );
        assert!((settled.bottom() - foot).abs() < 0.5, "once settled the group {title} {settled:?} ends on the row's foot ({foot})");
    }
}

/// Props for the memoized ribbon replay test.
#[derive(MemoProps)]
struct MemoRibbon;

fn show_memo_ribbon(_props: &mut MemoRibbon, ui: &mut Ui) {
    let tabs = [RibbonTab::new(0_usize, "One"), RibbonTab::new(1, "Two")];
    let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).show(ui, |row, tab| match tab {
        0 => group(row, "a", "Alpha", &["First"]),
        _ => group(row, "b", "Beta", &["Second"]),
    });
}

/// A ribbon at rest (`lead == 0.0`) keeps its row on the enclosing layer instead of spawning an extra transform area, so
/// a `MemoView` hosting it replays across idle frames rather than blocking replay.
#[trial]
fn settled_ribbon_replays_inside_a_memo_view() {
    let ctx_slot = Rc::new(RefCell::new(None));
    let capture = ctx_slot.clone();
    let mut fixture = Fixture::new(move |ui| {
        *capture.borrow_mut() = Some(ui.ctx().clone());
        let _ = MemoView::new("ribbon", MemoRibbon, show_memo_ribbon).show(ui);
    });
    fixture.room(vec2(600.0, 300.0));
    fixture.settle();
    fixture.idle(2);

    let ctx = ctx_slot.borrow().clone().expect("the fixture recorded its egui context");
    let runs: Vec<MemoRun> =
        last_frame_memo_runs(&ctx).into_iter().filter(|(name, _, _)| name.contains("MemoRibbon")).map(|(_, _, run)| run).collect();
    assert_eq!(runs, vec![MemoRun::Replayed], "an idle settled ribbon should replay inside its MemoView: {runs:?}");
}

/// Props for the memoized ribbon context-menu replay test.
#[derive(MemoProps)]
struct MemoRibbonWithMenu<'a> {
    picked: Outbox<'a, bool>,
}

fn show_memo_ribbon_with_menu(props: &mut MemoRibbonWithMenu<'_>, ui: &mut Ui) {
    let tabs = [RibbonTab::new(0_usize, "Home")];
    let mut body = |ui: &mut Ui, _request: &RibbonMenuRequest, _: &mut BodyCx<'_>| {
        if MenuItem::new(MENU_ROW).show(ui).ran {
            props.picked.send(true);
        }
    };
    let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).context_menu(&mut body).show(ui, |row, _| {
        row.group(RibbonGroup::new("clip", "Clipboard", IconId::new("list").into()), |ui| {
            Button::new("Paste").command(CommandRef::new("edit.paste")).arrangement(Arrangement::Stacked).show(ui);
        });
    });
}

/// A ribbon context menu opened inside a `MemoView` stays open while the pointer moves off the ribbon and the
/// `MemoView` replays for multiple frames, then remains open and clickable when the pointer returns to the menu.
#[trial]
fn ribbon_context_menu_stays_open_across_memo_view_replays() {
    let ctx_slot = Rc::new(RefCell::new(None));
    let capture = ctx_slot.clone();
    let picked = Rc::new(Cell::new(false));
    let seen = picked.clone();
    let mut fixture = Fixture::new(move |ui| {
        *capture.borrow_mut() = Some(ui.ctx().clone());
        let mut out = Vec::new();
        let _ = MemoView::new("ribbon", MemoRibbonWithMenu { picked: Outbox::new(&mut out) }, show_memo_ribbon_with_menu).show(ui);
        if !out.is_empty() {
            seen.set(true);
        }
    });
    fixture.room(vec2(600.0, 400.0));
    fixture.settle();

    let paste = fixture.by_label("Paste").expect("the control");
    right_click(&mut fixture, paste.rect.center());
    assert!(fixture.by_label(MENU_ROW).is_some(), "right-click opens the ribbon's context menu");

    // Move the pointer onto empty document space below the ribbon/menu and let the menu's opening fade settle so
    // MemoView replays across idle frames.
    fixture.frame(vec![Event::PointerMoved(Pos2::new(10.0, 380.0))]).advance(2.0).settle();
    fixture.idle(3);
    let ctx = ctx_slot.borrow().clone().expect("egui context");
    let runs: Vec<MemoRun> =
        last_frame_memo_runs(&ctx).into_iter().filter(|(name, _, _)| name.contains("MemoRibbonWithMenu")).map(|(_, _, run)| run).collect();
    assert_eq!(runs, vec![MemoRun::Replayed], "the ribbon with an open menu replays while pointer is away: {runs:?}");

    let row = fixture.by_label(MENU_ROW).expect("the menu must stay open across replayed frames");
    fixture.click(&row);
    assert!(picked.get(), "clicking the menu item after replayed frames must still succeed");
}

/// When a `MemoView` hosting a ribbon with an open context menu is absent for one frame while another `MemoView`
/// keeps memo room open, showing the ribbon again must clear the stale menu without replaying its open overlay.
#[trial]
fn ribbon_context_menu_closes_after_absent_memo_view_frame() {
    let ctx_slot = Rc::new(RefCell::new(None));
    let capture = ctx_slot.clone();
    let show_ribbon = Rc::new(Cell::new(true));
    let show_flag = show_ribbon.clone();
    let mut fixture = Fixture::new(move |ui| {
        *capture.borrow_mut() = Some(ui.ctx().clone());
        // Keep a second MemoView shown every frame so `absent_past_room` retains the absent ribbon entry.
        let _ = MemoView::new("keeper", MemoRibbon, show_memo_ribbon).show(ui);
        if show_flag.get() {
            let mut out = Vec::new();
            let _ = MemoView::new("ribbon_with_menu", MemoRibbonWithMenu { picked: Outbox::new(&mut out) }, show_memo_ribbon_with_menu).show(ui);
        }
    });
    fixture.room(vec2(600.0, 500.0));
    fixture.settle();

    let paste = fixture.by_label("Paste").expect("the control");
    right_click(&mut fixture, paste.rect.center());
    assert!(fixture.by_label(MENU_ROW).is_some(), "right-click opens the ribbon's context menu");

    // Settle into MemoView replay while the menu is open.
    fixture.frame(vec![Event::PointerMoved(Pos2::new(10.0, 480.0))]).advance(2.0).settle();
    fixture.idle(2);
    let ctx = ctx_slot.borrow().clone().expect("egui context");
    let runs: Vec<MemoRun> =
        last_frame_memo_runs(&ctx).into_iter().filter(|(name, _, _)| name.contains("MemoRibbonWithMenu")).map(|(_, _, run)| run).collect();
    assert_eq!(runs, vec![MemoRun::Replayed], "precondition: settled ribbon with open menu replays: {runs:?}");
    assert!(fixture.by_label(MENU_ROW).is_some(), "precondition: menu is open before absence");

    // Hide the ribbon MemoView for one frame while the keeper MemoView stays shown.
    show_ribbon.set(false);
    fixture.idle(1);
    assert!(fixture.by_label(MENU_ROW).is_none(), "menu disappears while the ribbon is absent");

    // Re-show the ribbon MemoView: the stale menu overlay must not replay or paint.
    show_ribbon.set(true);
    fixture.frame(Vec::new());
    let return_runs: Vec<MemoRun> =
        last_frame_memo_runs(&ctx).into_iter().filter(|(name, _, _)| name.contains("MemoRibbonWithMenu")).map(|(_, _, run)| run).collect();
    assert_eq!(return_runs, vec![MemoRun::Ran], "absent view with an open menu must re-run rather than replay stale overlay");
    assert!(fixture.by_label(MENU_ROW).is_none(), "stale context menu must remain closed immediately after returning");

    fixture.idle(2);
    assert!(fixture.by_label(MENU_ROW).is_none(), "stale context menu must stay closed across subsequent frames");
}

/// Under `RibbonBody::Card`, right-clicking both the outer padding margin and the empty row background opens the
/// context menu with no command, anchored at the same outer region rect.
#[trial]
fn card_ribbon_context_menu_opens_from_margin_and_row_with_consistent_anchor() {
    let seen: Rc<RefCell<Vec<RibbonMenuRequest>>> = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let mut look = RibbonLook::default();
    look.body = RibbonBody::Card;
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let mut body = |ui: &mut Ui, request: &RibbonMenuRequest, _: &mut BodyCx<'_>| {
            log.borrow_mut().push(request.clone());
            MenuItem::new(MENU_ROW).show(ui);
        };
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).context_menu(&mut body).show(ui, |row, _| {
            group(row, "clip", "Clipboard", &["Paste"]);
        });
    });
    fixture.room(vec2(600.0, 300.0));
    fixture.settle();

    let paste = fixture.by_label("Paste").expect("the control");
    // Right-click in the outer left margin of the Card region (`x = 2.0`, inside the padding inset).
    right_click(&mut fixture, Pos2::new(2.0, paste.rect.center().y));
    assert!(fixture.by_label(MENU_ROW).is_some(), "right-click in the Card margin opens the menu");
    let margin_at = seen.borrow().last().expect("margin request").at;
    assert!(seen.borrow().iter().all(|req| req.command.is_none()), "margin click carries no command");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    seen.borrow_mut().clear();

    // Right-click on the empty row background inside the Card (`x = 500.0`).
    right_click(&mut fixture, Pos2::new(500.0, paste.rect.center().y));
    assert!(fixture.by_label(MENU_ROW).is_some(), "right-click on the Card row background opens the menu");
    let row_at = seen.borrow().last().expect("row request").at;
    assert!(seen.borrow().iter().all(|req| req.command.is_none()), "row background click carries no command");
    assert!(
        (margin_at.x - row_at.x).abs() < 0.5 && (margin_at.y - row_at.y).abs() < 0.5,
        "both anchor on the outer Region rect: {margin_at:?} vs {row_at:?}"
    );
}

/// The ribbon's own record locates commands that show in its
/// scrolling row, without substituting a holder for a hidden control.
/// Multiple settled layouts and real scroll steps are needed to check
/// geometry throughout the ribbon's transition, rather than one frame.
#[trial]
fn ribbon_command_hit_rects_follow_scrolling_and_resizing() {
    fn command(label: &str) -> CommandRef {
        if matches!(label, "One1" | "One2") { CommandRef::new("trial.shared") } else { CommandRef::new(format!("trial.{label}")) }
    }

    let controls: Controls = Rc::new(RefCell::new(None));
    let out = controls.clone();

    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let look = RibbonLook::default().fit(RibbonFit::Scroll);

        let shown = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
            for (key, labels) in &FIVE {
                row.group(RibbonGroup::new(*key, *key, IconId::new("list").into()), |ui| {
                    for label in labels {
                        Button::new(*label).command(command(label)).arrangement(Arrangement::Stacked).show(ui);
                    }
                });
            }
        });

        if let Some(recorded) = shown.controls {
            *out.borrow_mut() = Some(recorded);
        }
    });

    let query = |fixture: &Fixture, label: &str| {
        controls.borrow().as_ref().expect("the ribbon records its controls").command_hit_rects(fixture.ctx(), &command(label))
    };

    // The full row exposes both instances of the shared command.
    fixture.room(vec2(2000.0, 300.0));
    fixture.settle();

    let shared = query(&fixture, "One1");

    assert_eq!(shared.len(), 2, "COMMAND_QUERY: both controls bound to the command are returned",);

    assert_ne!(shared[0], shared[1], "distinct controls keep separate geometry",);

    assert!(shared.iter().all(|rect| rect.is_positive()));

    let last = query(&fixture, "Five3");

    assert_eq!(last.len(), 1);
    assert!(last[0].is_positive());

    assert!(query(&fixture, "missing").is_empty(), "COMMAND_QUERY: an unrecorded command has no geometry",);

    // Narrow the window until the last group is outside the clip.
    fixture.room(vec2(420.0, 300.0));
    fixture.settle();

    assert!(fixture.by_label("Scroll ribbon right").is_some(), "the ribbon genuinely overflows",);

    assert!(painted(&fixture, "One1"));
    assert!(!query(&fixture, "One1").is_empty());

    assert!(!painted(&fixture, "Five3"));
    assert!(query(&fixture, "Five3").is_empty(), "COMMAND_QUERY: a hidden command is not a click target",);

    // Use the real ribbon scroll controls to reach the last group.
    scroll_to_end(&mut fixture);

    assert!(fixture.by_label("Scroll ribbon right").is_none(), "the ribbon has reached its end",);

    assert!(painted(&fixture, "Five3"));

    let last = query(&fixture, "Five3");

    assert_eq!(last.len(), 1, "the newly revealed command has a hit rectangle",);

    assert!(last[0].is_positive());

    assert!(last[0].left() >= 0.0 && last[0].right() <= 420.0, "the returned rectangle is inside the window: {:?}", last[0],);

    // Command-bound controls dispatch their command instead
    // of reporting an ordinary clicked response.
    use craft_ui::runtime::commands::FireSource;
    use craft_ui::runtime::frame::take_output;

    let _ = take_output(fixture.ctx());

    let at = last[0].center();

    println!("COMMAND_CLICK | rect={:?} at={at:?}", last[0]);

    fixture.click_at(at).settle();

    let fired: Vec<_> = take_output(fixture.ctx()).fired.into_iter().map(|fired| (fired.command, fired.source)).collect();

    println!("COMMAND_DISPATCH | {fired:?}");

    assert_eq!(fired, vec![(command("Five3"), FireSource::Pointer)], "COMMAND_DISPATCH: the reported rectangle fires its own command once",);

    // Enlarging the room restores the commands' geometry.
    fixture.room(vec2(2000.0, 300.0));
    fixture.settle();

    assert_eq!(query(&fixture, "One1").len(), 2);
    assert_eq!(query(&fixture, "Five3").len(), 1);
}

/// The group row's height in the latest frame for `look`.
fn row_height(look: RibbonLook) -> f32 {
    let height = Rc::new(Cell::new(f32::NAN));
    let seen = height.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let out = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(look).show(ui, |row, _| {
            row.group(RibbonGroup::new("g", "Group", IconId::new("list").into()), |ui| {
                Button::new("One").arrangement(Arrangement::Stacked).show(ui);
            });
        });
        seen.set(out.row.map_or(f32::NAN, |row| row.height()));
    });
    fixture.room(vec2(600.0, 300.0));
    fixture.settle();
    height.get()
}

/// #7680: the app look restores v0.18.1's 64-point body + 18-point label + 6-point frame, and the two fields are
/// independent of the body.
#[trial]
fn a_ribbon_look_can_restore_the_v018_body_and_label_height() {
    let default = row_height(RibbonLook::new(32, 17).arrow(10).row(20).tabs(3).body(RibbonBody::Band));
    let old = row_height(RibbonLook::new(32, 17).arrow(10).row(20).tabs(3).body(RibbonBody::Band).row_pad(6).title(18));
    let pad_only = row_height(RibbonLook::new(32, 17).arrow(10).row(20).tabs(3).body(RibbonBody::Band).row_pad(6));
    let title_only = row_height(RibbonLook::new(32, 17).arrow(10).row(20).tabs(3).body(RibbonBody::Band).title(18));
    assert!((default - 78.0).abs() < 0.5, "the framework look is 64 body + 14 caption line: {default}");
    assert!((old - 94.0).abs() < 0.5, "v0.18.1 is 64 + 18 + 2 x 6: {old}");
    assert!((pad_only - 90.0).abs() < 0.5, "pad without the old label is 64 + 14 + 12: {pad_only}");
    assert!((title_only - 82.0).abs() < 0.5, "label without the frame is 64 + 18: {title_only}");
}

/// #7680: a minimised ribbon shows no group row, so it reports none.
#[trial]
fn a_minimised_ribbon_reports_no_group_row() {
    let output_row: Rc<Cell<Option<egui::Rect>>> = Rc::new(Cell::new(None));
    let seen = output_row.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let out = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).minimised(Bind::given(true)).show(ui, |row, _| {
            row.group(RibbonGroup::new("g", "Group", IconId::new("list").into()), |ui| {
                Button::new("One").show(ui);
            });
        });
        seen.set(out.row);
    });
    fixture.room(vec2(600.0, 300.0));
    fixture.settle();
    assert!(output_row.get().is_none(), "a minimised ribbon shows no group row: {:?}", output_row.get());
}

// A minimised ribbon in a slot sized from its content (a top panel that offers last frame's height) takes the height
// of its strip and the buttons at its end however short the room it is offered, so a slot that once started short (a
// new window) grows to them instead of clipping them.
#[trial]
fn a_minimised_ribbon_takes_its_strips_height_in_a_short_room() {
    use craft_ui::primitives::IconSpec;
    use craft_ui::tabs::StripEnd;
    let took = Rc::new(Cell::new((egui::Rect::NOTHING, 0.0_f32)));
    let seen = took.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "One"), RibbonTab::new(1, "Two")];
        let ends = [StripEnd::command("Share", IconSpec::svg(IconId::new("share")), CommandRef::new("share"))];
        let short = egui::Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), 4.0));
        let mut slot = ui.new_child(egui::UiBuilder::new().max_rect(short));
        let out = Ribbon::new("Ribbon", &tabs, Bind::given(0)).trailing(&ends).minimised(Bind::given(true)).show(&mut slot, |row, _| {
            group(row, "a", "Alpha", &["First"]);
        });
        let tallest = out.controls.and_then(|controls| {
            let ctx = slot.ctx().clone();
            let layer = slot.layer_id();
            (0..controls.elements.len()).filter_map(|i| controls.rect_in(&ctx, i, layer)).map(|rect| rect.height()).reduce(f32::max)
        });
        seen.set((slot.min_rect(), tallest.unwrap_or(0.0)));
    });
    fixture.room(vec2(600.0, 300.0)).settle();
    let (slot, tallest) = took.get();
    let share = fixture.by_label("Share").expect("the strip shows Share").rect;
    assert!(share.height() > 4.0, "Share is taller than the room offered: {share:?}");
    assert!(slot.expand(0.5).contains_rect(share), "the slot ({slot:?}) contains Share ({share:?})");
    assert!(tallest > 4.0, "the strip shows its tabs and buttons: {tallest}");
    assert!(slot.height() + 0.5 >= tallest, "the slot ({slot:?}) takes the strip's tallest control ({tallest})");
}
