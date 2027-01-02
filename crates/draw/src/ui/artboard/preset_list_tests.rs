//! The Size preset list of the Artboard bar and the Properties section (storytold/photocraft#25790): a separator before
//! each preset that starts a group, the stored preset shown when two presets share a size, and the bar reporting which
//! preset was picked so the app can store its name.

use super::{ArtboardBackground, ArtboardBar, ArtboardBarTarget, ArtboardItem, ArtboardPreset, ArtboardProperties, current_preset, preset_entries};
use craft_behavior::kurbo::{Point, Rect, Size};
use craft_behavior::{CancelReason, EditEvents, GESTURE_GAP};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::runtime::env::{WheelScope, with_env};
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

const TALL: Size = Size::new(300.0, 500.0);

/// Two groups; the first preset of each starts a group, and the first two presets share a size.
fn presets() -> Vec<ArtboardPreset> {
    vec![
        ArtboardPreset::new("Alpha", TALL).separated(),
        ArtboardPreset::new("Beta", TALL),
        ArtboardPreset::new("Gamma", Size::new(100.0, 100.0)).separated(),
    ]
}

#[trial]
fn the_size_list_puts_a_separator_before_each_group_and_keeps_every_preset() {
    let entries = preset_entries("Custom".into(), &presets());
    let rows: Vec<String> = entries.iter().map(|e| if e.is_separator() { "---".to_string() } else { e.label().as_str().to_string() }).collect();
    assert_eq!(rows, ["Custom", "---", "Alpha", "Beta", "---", "Gamma"], "Custom, then a separator before each group");
    let picks: Vec<Option<usize>> = entries.iter().filter(|e| !e.is_separator()).filter_map(|e| e.value().copied()).collect();
    assert_eq!(picks, [None, Some(0), Some(1), Some(2)], "separators take no index: each preset still reports its own");

    let plain = [ArtboardPreset::new("Alpha", TALL), ArtboardPreset::new("Gamma", Size::new(100.0, 100.0))];
    assert!(preset_entries("Custom".into(), &plain).iter().all(|e| !e.is_separator()), "a list without groups draws no separator");
}

#[trial]
fn the_shown_preset_follows_the_stored_name_when_two_presets_share_a_size() {
    let presets = presets();
    assert_eq!(current_preset(&presets, TALL, Some("Beta")), Some(1), "the stored name picks the second preset of the size");
    assert_eq!(current_preset(&presets, TALL, None), Some(0), "with no stored name, the first preset of the size");
    assert_eq!(current_preset(&presets, TALL, Some("Gamma")), Some(0), "a stored name of another size is not shown");
    assert_eq!(current_preset(&presets, TALL, Some("Retired")), Some(0), "a stored name no longer listed falls back to the size");
    assert_eq!(current_preset(&presets, Size::new(7.0, 9.0), Some("Beta")), None, "a size no preset has is Custom");
}

struct Host {
    name: Option<&'static str>,
    picked: Vec<usize>,
}

/// The bar for the next board, of the two presets' shared size, with the stored preset `name`.
fn bar(name: Option<&'static str>) -> (Fixture, Rc<RefCell<Host>>) {
    let host = Rc::new(RefCell::new(Host { name, picked: Vec::new() }));
    let shown = Rc::clone(&host);
    let presets = presets();
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let name = held.name;
        let mut members = None;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let target = ArtboardBarTarget::next(TALL, ArtboardBackground::White);
            members = Some(ArtboardBar::new(target, &presets).preset(name).show(ui));
        });
        if let Some(picked) = members.and_then(|members| members.preset) {
            held.picked.push(picked);
        }
    });
    fixture.room(egui::vec2(1600.0, 80.0)).settle();
    (fixture, host)
}

fn painted(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|run| run.text == text)
}

#[trial]
fn the_bar_shows_the_stored_preset_and_reports_the_one_picked() {
    let (fixture, _) = bar(None);
    assert!(painted(&fixture, "Alpha") && !painted(&fixture, "Beta"), "with no stored name Size shows the first preset of the size");

    let (mut fixture, host) = bar(Some("Beta"));
    assert!(painted(&fixture, "Beta") && !painted(&fixture, "Alpha"), "Size shows the stored preset, not the first of its size");
    assert!(host.borrow().picked.is_empty(), "showing the bar picks nothing");

    let size = fixture.by_label("Size").expect("the Size select");
    fixture.click(&size).settle();
    let alpha = fixture.by_label("Alpha").expect("the open list's first preset");
    fixture.click(&alpha).settle();
    assert_eq!(host.borrow().picked, [0], "picking a preset reports its index once");
}

/// The Properties section of a board of the two presets' shared size, with the stored preset `name`, and the presets
/// it reported as picked.
fn section(name: Option<&'static str>) -> (Fixture, Rc<RefCell<Vec<usize>>>) {
    let presets = presets();
    let board = ArtboardItem::new("Board", Rect::from_origin_size((0.0, 0.0), TALL));
    let picked = Rc::new(RefCell::new(Vec::new()));
    let reported = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        if let Some(picked) = ArtboardProperties::new(&board, &presets).preset(name).show(ui).preset {
            reported.borrow_mut().push(picked);
        }
    });
    fixture.settle();
    (fixture, picked)
}

/// Opens Size on its stored preset Alpha and moves the keys to Beta, of the same size.
fn preview_beta(fixture: &mut Fixture) {
    let size = fixture.by_label("Size").expect("the Size select");
    fixture.click(&size).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
}

#[trial]
fn a_previewed_preset_is_reported_only_once_it_is_committed() {
    let (mut fixture, host) = bar(Some("Alpha"));
    preview_beta(&mut fixture);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(host.borrow().picked.is_empty(), "the bar names no preset for a preview that Escape cancelled");
    preview_beta(&mut fixture);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(host.borrow().picked, [1], "Enter on the previewed preset reports it once");

    let (mut fixture, picked) = section(Some("Alpha"));
    preview_beta(&mut fixture);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(picked.borrow().is_empty(), "the section names no preset for a preview that Escape cancelled");
    preview_beta(&mut fixture);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*picked.borrow(), [1], "Enter on the previewed preset reports it once");
}

#[trial]
fn the_properties_section_shows_the_stored_preset() {
    let (fixture, _) = section(None);
    assert!(painted(&fixture, "Alpha") && !painted(&fixture, "Beta"), "with no stored name Size shows the first preset of the size");
    let (fixture, _) = section(Some("Beta"));
    assert!(painted(&fixture, "Beta") && !painted(&fixture, "Alpha"), "Size shows the stored preset, not the first of its size");
}

const SMALL: Size = Size::new(100.0, 100.0);

/// An app that resizes on every size event, previews included (or, with `commits_only`, on a commit only), and can
/// store the name of each preset reported.
struct Applying {
    size: Size,
    name: Option<&'static str>,
    picked: Vec<usize>,
    commits_only: bool,
    stores_preset: bool,
    cancelled: Vec<CancelReason>,
    /// The name and center of the selected board; with none the bar shows the next board, and the section a board at
    /// the origin.
    board: Option<(&'static str, Point)>,
    /// The app's key for the target.
    key: Option<u32>,
}

impl Applying {
    /// A target of Gamma's size, stored as Gamma.
    fn gamma() -> Rc<RefCell<Self>> {
        Self::stored(SMALL, "Gamma")
    }

    /// A target of `size`, stored as `name`.
    fn stored(size: Size, name: &'static str) -> Rc<RefCell<Self>> {
        let name = Some(name);
        Rc::new(RefCell::new(Applying {
            size,
            name,
            picked: Vec::new(),
            commits_only: false,
            stores_preset: true,
            cancelled: Vec::new(),
            board: None,
            key: None,
        }))
    }

    /// The selected `board` of `size`, stored as `name`, which the app resizes about its center.
    fn on_board(size: Size, name: &'static str, board: (&'static str, Point)) -> Rc<RefCell<Self>> {
        let host = Self::stored(size, name);
        host.borrow_mut().board = Some(board);
        host
    }

    /// The selected board as the widgets take it.
    fn item(&self) -> Option<ArtboardItem> {
        self.board.map(|(name, center)| ArtboardItem::new(name, Rect::from_center_size(center, self.size)))
    }

    /// A target of `size`, stored as `name`, whose app resizes on a commit only.
    fn committing(size: Size, name: &'static str) -> Rc<RefCell<Self>> {
        let host = Self::stored(size, name);
        host.borrow_mut().commits_only = true;
        host
    }

    /// Takes the pass's size events and the preset it reported.
    fn report(&mut self, size: &EditEvents<Size>, picked: Option<usize>) {
        if let Some(size) = if self.commits_only { size.committed() } else { size.landed() } {
            self.size = *size;
        }
        self.cancelled.extend(size.cancel_reason());
        if let Some(picked) = picked {
            if self.stores_preset {
                self.name = Some(["Alpha", "Beta", "Gamma"][picked]);
            }
            self.picked.push(picked);
        }
    }
}

fn applying_bar() -> (Fixture, Rc<RefCell<Applying>>) {
    applying_bar_of(Applying::gamma())
}

fn applying_bar_of(host: Rc<RefCell<Applying>>) -> (Fixture, Rc<RefCell<Applying>>) {
    let shown = Rc::clone(&host);
    let presets = presets();
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let mut members = None;
        let board = held.item();
        // A free wheel scope, so a notch over the closed Size field steps it.
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| {
                Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                    let next = ArtboardBarTarget::next(held.size, ArtboardBackground::White);
                    let target = board.as_ref().map_or(next, ArtboardBarTarget::Board);
                    let bar = ArtboardBar::new(target, &presets).preset(held.name);
                    members = Some(if let Some(key) = held.key { bar.edit_target(key) } else { bar }.show(ui));
                });
            },
        );
        if let Some(members) = members {
            held.report(&members.size, members.preset);
        }
    });
    fixture.room(egui::vec2(1600.0, 80.0)).settle();
    (fixture, host)
}

fn applying_section() -> (Fixture, Rc<RefCell<Applying>>) {
    applying_section_of(Applying::gamma())
}

fn applying_section_of(host: Rc<RefCell<Applying>>) -> (Fixture, Rc<RefCell<Applying>>) {
    let shown = Rc::clone(&host);
    let presets = presets();
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let board = held.item().unwrap_or_else(|| ArtboardItem::new("Board", Rect::from_origin_size((0.0, 0.0), held.size)));
        // A free wheel scope, so a notch over the closed Size field steps it.
        let section = ArtboardProperties::new(&board, &presets).preset(held.name);
        let section = if let Some(key) = held.key { section.edit_target(key) } else { section };
        let out = with_env(ui, |set| set.wheel = Some(WheelScope::Free), |ui| section.show(ui));
        held.report(&out.rect.map(|rect| rect.size()), out.preset);
    });
    fixture.settle();
    (fixture, host)
}

/// Opens Size on Gamma, moves the keys up to Beta (the second preset of its size) and leaves with Tab.
fn tab_onto_beta(fixture: &mut Fixture) {
    let size = fixture.by_label("Size").expect("the Size select");
    fixture.click(&size).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}

/// One wheel notch up over the closed Size field, from Gamma to Beta, with the run left to end.
fn wheel_onto_beta(fixture: &mut Fixture) {
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the Size select").rect;
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
}

#[trial]
fn a_pick_of_the_second_preset_of_a_size_survives_an_app_that_applies_the_preview() {
    let trials = [
        ("the bar", "Tab", applying_bar(), tab_onto_beta as fn(&mut Fixture)),
        ("the section", "Tab", applying_section(), tab_onto_beta),
        ("the section", "the wheel", applying_section(), wheel_onto_beta),
    ];
    for (widget, what, (mut fixture, host), pick) in trials {
        pick(&mut fixture);
        let host = host.borrow();
        assert_eq!(host.size, TALL, "{widget}: {what} resizes to the picked preset");
        assert_eq!(host.picked, [1], "{widget}: {what} reports the second preset of the size, not the first or none");
        let field: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).take_while(|text| text != "W").collect();
        assert!(field.contains(&"Beta".to_string()) && !field.contains(&"Alpha".to_string()), "{widget}: Size shows the preset {what} picked");
    }
}

#[trial]
fn a_wheel_run_does_not_name_a_target_the_app_switched_to() {
    let (mut fixture, host) = applying_section();
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the Size select").rect;
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(1.0)]);
    assert_eq!(host.borrow().size, TALL, "the notch previews Beta and the app resizes");
    assert!(host.borrow().picked.is_empty(), "nothing is committed while the run is open");
    // The app shows another board in the same section: Beta's size, stored as Alpha.
    host.borrow_mut().name = Some("Alpha");
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let host = host.borrow();
    assert!(host.picked.is_empty(), "a run begun on the other board names no preset here: {:?}", host.picked);
    assert_eq!(host.name, Some("Alpha"), "the board keeps its stored preset");
}

/// One wheel notch of `lines` over the closed Size field, with the run left open.
fn notch(fixture: &mut Fixture, lines: f32) {
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the Size select").rect;
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(lines)]);
}

#[trial]
fn a_wheel_run_does_not_name_a_switched_to_target_that_shows_the_previewed_preset() {
    let (mut fixture, host) = applying_section_of(Applying::stored(TALL, "Beta"));
    notch(&mut fixture, -1.0);
    assert_eq!(host.borrow().size, SMALL, "the notch previews Gamma and the app resizes");
    // The app shows another board: Gamma's size, stored under a name of another size, so Size falls back to Gamma,
    // the very row the open run previews.
    host.borrow_mut().name = Some("Alpha");
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let host = host.borrow();
    assert!(host.picked.is_empty(), "a run begun on the other board names no preset here: {:?}", host.picked);
    assert_eq!(host.name, Some("Alpha"), "the board keeps its stored name");
}

#[trial]
fn a_wheel_run_does_not_outlive_a_switch_between_targets_stored_under_unlisted_names() {
    let (mut fixture, host) = applying_section_of(Applying::stored(SMALL, "Retired-A"));
    notch(&mut fixture, 1.0);
    assert_eq!(host.borrow().size, TALL, "the notch previews Beta and the app resizes");
    // Another board of Beta's size, stored under a different name that is not listed either.
    host.borrow_mut().name = Some("Retired-B");
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let host = host.borrow();
    assert!(host.picked.is_empty(), "a run begun on the other board names no preset here: {:?}", host.picked);
    let field: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).take_while(|text| text != "W").collect();
    assert!(field.contains(&"Alpha".to_string()) && !field.contains(&"Beta".to_string()), "Size shows the new board's own preset: {field:?}");
}

/// The texts of the Size field: those before the W caption.
fn size_field(fixture: &Fixture) -> Vec<String> {
    fixture.texts().iter().map(|run| run.text.clone()).take_while(|text| text != "W").collect()
}

/// A run belongs to the board it began on: when the app selects another board of the same size, stored under the same
/// preset, the run names no preset there and Size shows that board's own preset.
#[trial]
fn a_wheel_run_does_not_name_another_board_of_the_same_size_and_stored_preset() {
    const FIRST: (&str, Point) = ("Board", Point::new(0.0, 0.0));
    let others = [
        ("a board of another name", Some(("Other", Point::new(0.0, 0.0)))),
        ("a board of the same name elsewhere", Some(("Board", Point::new(900.0, 0.0)))),
        ("the next board", None),
    ];
    // (stored preset, previewed preset, the preset the other board shows): Alpha and Beta share a size, and a board of
    // Gamma's size stored as Beta shows Gamma, the row the run previews.
    for (stored, previewed, own) in [("Alpha", "Beta", "Alpha"), ("Beta", "Gamma", "Gamma")] {
        for (what, other) in others {
            for (widget, mut fixture, host) in widgets(|| Applying::on_board(TALL, stored, FIRST)) {
                if other.is_none() && widget == "the section" {
                    continue; // The section always shows a board.
                }
                notch(&mut fixture, -1.0);
                fixture.idle(2);
                let field = size_field(&fixture);
                assert!(field.contains(&previewed.to_string()), "{widget}: the open run previews {previewed}: {field:?}");
                host.borrow_mut().board = other;
                fixture.advance(GESTURE_GAP * 2.0).idle(3);
                let host = host.borrow();
                assert!(host.picked.is_empty(), "{widget}, {what}, from {stored}: the run names no preset: {:?}", host.picked);
                assert_eq!(host.name, Some(stored), "{widget}, {what}: the board keeps its stored preset");
                let field = size_field(&fixture);
                assert!(field.contains(&own.to_string()), "{widget}, {what}: Size shows the board's own preset {own}: {field:?}");
            }
        }
    }
}

/// The app switches right after the preview to a board of the same name and stored preset. One farther away than the
/// resize can move a corner is told apart by that, and one at the same center by the app's key.
#[trial]
fn a_wheel_run_does_not_resize_or_name_a_board_of_the_same_name_selected_right_after_the_preview() {
    const AWAY: Point = Point::new(900.0, 0.0);
    const HERE: Point = Point::ZERO;
    let switches =
        [(TALL, AWAY, None, "Beta"), (SMALL, AWAY, None, "Gamma"), (TALL, HERE, Some((1, 2)), "Beta"), (SMALL, HERE, Some((1, 2)), "Gamma")];
    for (size, center, keys, own) in switches {
        for (widget, mut fixture, host) in widgets(|| {
            let host = Applying::on_board(TALL, "Beta", ("Board", Point::new(0.0, 0.0)));
            host.borrow_mut().key = keys.map(|(first, _)| first);
            host
        }) {
            let case = format!("{widget}, a board of {size:?} at {center:?}, keys {keys:?}");
            notch(&mut fixture, -1.0);
            assert_eq!(host.borrow().size, SMALL, "{case}: the notch previews Gamma and the app resizes");
            {
                let mut host = host.borrow_mut();
                (host.size, host.board, host.key) = (size, Some(("Board", center)), keys.map(|(_, second)| second));
            }
            fixture.advance(GESTURE_GAP * 2.0).idle(3);
            let host = host.borrow();
            assert_eq!(host.size, size, "{case}: the new board keeps its size");
            assert!(host.picked.is_empty(), "{case}: the run names no preset: {:?}", host.picked);
            let field = size_field(&fixture);
            assert!(field.contains(&own.to_string()), "{case}: Size shows {own}: {field:?}");
        }
    }
}

/// An app that stores another preset for the board during the run has changed it: the run does not replace that preset,
/// also where the key stays.
#[trial]
fn a_wheel_run_does_not_replace_a_preset_the_app_stored_during_it() {
    for (widget, mut fixture, host) in widgets(|| {
        let host = Applying::committing(TALL, "Beta");
        host.borrow_mut().key = Some(1);
        host
    }) {
        notch(&mut fixture, -1.0);
        host.borrow_mut().name = Some("Alpha");
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        let host = host.borrow();
        assert!(host.picked.is_empty(), "{widget}: the run names no preset: {:?}", host.picked);
        assert_eq!(host.size, TALL, "{widget}: the board keeps its size");
    }
}

#[trial]
fn a_second_wheel_run_retires_the_old_preset_after_the_app_acknowledges_the_commit() {
    for (widget, mut fixture, host) in widgets(|| {
        let host = Applying::on_board(TALL, "Alpha", ("Board", Point::ORIGIN));
        {
            let mut held = host.borrow_mut();
            held.key = Some(1);
            held.commits_only = true;
            held.stores_preset = false;
        }
        host
    }) {
        notch(&mut fixture, -1.0);
        // The next notch starts a new run in the same pass that the first run commits Beta.
        fixture.advance(GESTURE_GAP * 2.0).frame(vec![wheel_lines(-1.0)]);
        assert_eq!(host.borrow().picked, [1], "{widget}: the first run committed Beta");

        // Let the host take an extra frame to report Beta. The second run keeps previewing Gamma.
        fixture.idle(1);
        assert!(size_field(&fixture).iter().any(|text| text == "Gamma"), "{widget}: the preview survives while Beta is pending");
        {
            let mut held = host.borrow_mut();
            held.name = Some("Beta");
            held.stores_preset = true;
        }
        fixture.idle(1);
        assert!(size_field(&fixture).iter().any(|text| text == "Gamma"), "{widget}: the preview survives the acknowledgment");

        host.borrow_mut().name = Some("Alpha");
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        let host = host.borrow();
        assert_eq!(host.picked, [1], "{widget}: the second run did not commit Gamma");
        assert_eq!(host.name, Some("Alpha"), "{widget}: the board keeps the preset the app stored");
        assert_eq!(host.size, TALL, "{widget}: the board keeps its size");
    }
}

/// The app may move and rename a board during the run while its key stays.
#[trial]
fn a_wheel_run_goes_on_while_the_key_of_the_board_stays() {
    for (widget, mut fixture, host) in widgets(|| {
        let host = Applying::on_board(SMALL, "Gamma", ("Board", Point::new(50.0, 50.0)));
        host.borrow_mut().key = Some(1);
        host
    }) {
        notch(&mut fixture, 1.0);
        host.borrow_mut().board = Some(("Renamed", Point::new(70.0, 50.0)));
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(host.borrow().picked, [1], "{widget}: the run reports Beta for the board it began on");
    }
}

/// The notches left of a run that began on another board do nothing to the board the app switched to, which shows the
/// previewed preset too.
#[trial]
fn the_rest_of_a_wheel_run_does_not_reach_the_board_the_app_switched_to() {
    for (widget, mut fixture, host) in widgets(|| Applying::on_board(TALL, "Beta", ("Board", Point::new(0.0, 0.0)))) {
        notch(&mut fixture, -1.0);
        assert_eq!(host.borrow().size, SMALL, "{widget}: the notch previews Gamma and the app resizes");
        host.borrow_mut().board = Some(("Other", Point::new(0.0, 0.0)));
        fixture.frame(vec![wheel_lines(1.0)]);
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        let host = host.borrow();
        assert_eq!(host.size, SMALL, "{widget}: the new board keeps its size");
        assert!(host.picked.is_empty(), "{widget}: the run names no preset: {:?}", host.picked);
    }
}

/// A width typed for one board is not committed to the board of the same size that the app selects next.
#[trial]
fn a_typed_width_is_discarded_when_the_key_of_the_board_changes() {
    for (switch, width) in [(false, 250.0), (true, TALL.width)] {
        for (widget, mut fixture, host) in widgets(|| {
            let host = Applying::committing(TALL, "Alpha");
            host.borrow_mut().key = Some(1);
            host
        }) {
            // The field is named by its label: the caption W in the bar, the word in the section.
            let field = fixture.by_label(if widget == "the bar" { "W" } else { "Width" }).expect("the W field");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("250");
            if switch {
                host.borrow_mut().key = Some(2);
                fixture.idle(1);
            }
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(host.borrow().size, Size::new(width, TALL.height), "{widget}, another board {switch}");
        }
    }
}

/// An app that resizes a board about its center moves its corner with each preview; the run stays on that board.
#[trial]
fn a_wheel_run_survives_an_app_that_resizes_the_board_about_its_center() {
    for (widget, mut fixture, host) in widgets(|| Applying::on_board(SMALL, "Gamma", ("Board", Point::new(50.0, 50.0)))) {
        wheel_onto_beta(&mut fixture);
        let host = host.borrow();
        assert_eq!(host.size, TALL, "{widget}: the run resizes to the picked preset");
        assert_eq!(host.picked, [1], "{widget}: the run reports Beta");
        assert!(host.cancelled.is_empty(), "{widget}: the run ends with no cancel: {:?}", host.cancelled);
    }
}

/// Opens Size, moves the keys `keys` times and leaves with `then`.
fn keys_then(fixture: &mut Fixture, keys: &[Key], then: Key) {
    let size = fixture.by_label("Size").expect("the Size select");
    fixture.click(&size).settle();
    for key in keys {
        fixture.key(*key, Modifiers::NONE).settle();
    }
    fixture.key(then, Modifiers::NONE).settle();
}

fn widgets(host: impl Fn() -> Rc<RefCell<Applying>>) -> [(&'static str, Fixture, Rc<RefCell<Applying>>); 2] {
    let (bar, bar_host) = applying_bar_of(host());
    let (section, section_host) = applying_section_of(host());
    [("the bar", bar, bar_host), ("the section", section, section_host)]
}

#[trial]
fn a_pick_through_a_same_size_preset_survives_an_app_that_applies_only_committed_sizes() {
    for (widget, mut fixture, host) in widgets(|| Applying::committing(TALL, "Alpha")) {
        keys_then(&mut fixture, &[Key::ArrowDown, Key::ArrowDown], Key::Tab);
        let host = host.borrow();
        assert_eq!(host.picked, [2], "{widget}: Tab reports Gamma, reached through Beta of the same size");
        assert_eq!(host.size, SMALL, "{widget}: the commit resizes to Gamma");
        assert!(host.cancelled.is_empty(), "{widget}: the pick ends with no cancel: {:?}", host.cancelled);
    }
}

#[trial]
fn a_pick_of_custom_after_a_same_size_preset_is_not_cancelled_by_an_app_that_applies_only_committed_sizes() {
    for (widget, mut fixture, host) in widgets(|| Applying::committing(TALL, "Beta")) {
        keys_then(&mut fixture, &[Key::ArrowUp, Key::ArrowUp], Key::Tab);
        let host = host.borrow();
        assert_eq!(host.cancelled, [CancelReason::Unchanged], "{widget}: Custom has no size, so the pick ends unchanged, not host-changed");
        assert_eq!(host.size, TALL, "{widget}: the board keeps its size");
        assert!(host.picked.is_empty(), "{widget}: Custom names no preset");
    }
}

#[trial]
fn escape_on_a_previewed_preset_gives_an_app_that_applied_it_the_old_size_back() {
    let trials: [(&str, Size, &'static str, Key); 2] =
        [("a preset", SMALL, "Gamma", Key::ArrowUp), ("Custom", Size::new(7.0, 9.0), "Retired", Key::ArrowDown)];
    for (began_on, size, name, key) in trials {
        for (widget, mut fixture, host) in widgets(|| Applying::stored(size, name)) {
            let open = fixture.by_label("Size").expect("the Size select");
            fixture.click(&open).settle();
            fixture.key(key, Modifiers::NONE).settle();
            assert_eq!(host.borrow().size, TALL, "{widget}, from {began_on}: the preview resizes");
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            let host = host.borrow();
            assert_eq!(host.size, size, "{widget}, from {began_on}: Escape gives the size the pick began at back");
            assert_eq!(host.cancelled, [CancelReason::Escape], "{widget}, from {began_on}: the cancel reaches the app");
            assert!(host.picked.is_empty(), "{widget}, from {began_on}: a cancelled preview names no preset");
        }
    }
}
