//! The slider-based adjustment editors, driven through the public API as a host would show them: one binding per
//! editor, one gesture per slider drag, the Set of a check box, a preset or a button, and the requests the colour wells
//! file.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed};
use craft_imaging::ui::adjust::{AdjustSession, BlackWhite, BlackWhiteEditor, BlackWhitePreset, HueRangeValue, HueSaturation, HueSaturationEditor};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};

// ---------------------------------------------------------------------------------------------
// Hue/Saturation

/// Dragging a range thumb across 0 degrees keeps the four bounds increasing.
#[trial]
fn range_thumbs_wrap_through_zero() {
    // The Magentas' end thumb dragged from 345 to 20 degrees.
    let moved = HueRangeValue::move_bound(HueRangeValue::neutral(5).bounds, 3, 20.0);
    assert_eq!(moved, [255.0, 285.0, 315.0, 380.0]);
    // The Reds' start thumb dragged from 315 (-45) to 340 degrees, past the second thumb's room.
    let moved = HueRangeValue::move_bound(HueRangeValue::neutral(0).bounds, 0, 340.0);
    assert_eq!(moved, [-20.0, -15.0, 15.0, 45.0]);
    assert!(moved.windows(2).all(|pair| pair[0] <= pair[1]));
}

/// What the Hue/Saturation editor's host sees: the value, the range shown and what the editor asked the engine last pass.
struct HueHost {
    value: HueSaturation,
    shown: Option<usize>,
    asked: Vec<(HueSaturation, Srgba)>,
}

/// The Hue/Saturation editor over `start`, with an engine that changes nothing and notes what it was asked.
fn hue_saturation(start: HueSaturation) -> (Fixture, Rc<RefCell<HueHost>>) {
    let host = Rc::new(RefCell::new(HueHost { value: start, shown: None, asked: Vec::new() }));
    let held = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        let HueHost { value, shown, asked } = &mut *host;
        let noted = RefCell::new(Vec::new());
        let engine = |value: &HueSaturation, color: Srgba| {
            noted.borrow_mut().push((*value, color));
            color
        };
        *shown = HueSaturationEditor::new("Hue/Saturation", Bind::bound(value)).adjusted(&engine).show(ui).shown_range;
        *asked = noted.into_inner();
    });
    fixture.room(vec2(400.0, 640.0));
    fixture.settle();
    (fixture, host)
}

/// The range swatches in order, each with whether it is checked.
fn range_swatches(fixture: &Fixture) -> Vec<(String, bool)> {
    let tree = fixture.tree();
    fixture
        .by_role(Role::RADIO_BUTTON)
        .iter()
        .map(|swatch| (tree.name_of(swatch.node).unwrap_or_default().to_owned(), tree.toggled_of(swatch.node) == Some(Mixed::Same(true))))
        .collect()
}

/// The painted degree texts above the Hue row's title: the centre label, if one shows.
fn centre_labels(fixture: &Fixture) -> Vec<String> {
    let texts = fixture.texts();
    let hue = texts.iter().find(|text| text.text == "Hue").expect("the Hue row's title").rect;
    texts.iter().filter(|text| text.text.contains('°') && text.rect.bottom() <= hue.top() + 0.5).map(|text| text.text.clone()).collect()
}

fn click(fixture: &mut Fixture, label: &str) {
    let swatch = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} swatch"));
    fixture.click(&swatch).settle();
}

const RANGES: [&str; 7] = ["Master", "Reds", "Yellows", "Greens", "Cyans", "Blues", "Magentas"];

/// Seven round swatches pick the range, Master selected at first; there is no range dropdown.
#[trial]
fn seven_swatches_replace_the_dropdown_with_master_selected() {
    let (fixture, _) = hue_saturation(HueSaturation::default());
    let want: Vec<(String, bool)> = RANGES.iter().enumerate().map(|(i, name)| ((*name).to_owned(), i == 0)).collect();
    assert_eq!(range_swatches(&fixture), want);
    assert!(fixture.by_role(Role::COMBO_BOX).is_empty(), "no range dropdown");
}

/// A click on a swatch shows that range, checks only its swatch and puts the range's centre above the Hue row; Master
/// has no centre.
#[trial]
fn a_click_selects_that_range_and_shows_its_centre() {
    let (mut fixture, host) = hue_saturation(HueSaturation::default());
    assert!(centre_labels(&fixture).is_empty(), "no centre for Master");
    click(&mut fixture, "Blues");
    assert_eq!(host.borrow().shown, Some(4));
    assert!(range_swatches(&fixture).iter().all(|(name, on)| *on == (name == "Blues")), "{:?}", range_swatches(&fixture));
    assert_eq!(centre_labels(&fixture), ["240°"]);
    click(&mut fixture, "Reds");
    assert_eq!(centre_labels(&fixture), ["0°"]);
    click(&mut fixture, "Master");
    assert_eq!(host.borrow().shown, None);
    assert!(centre_labels(&fixture).is_empty(), "no centre for Master");
}

/// A range's centre is the middle of its fully-on span, within one turn; a Hue shift shows where it moves the centre.
#[trial]
fn centre_labels_name_the_range_centre_and_where_its_hue_moves_it() {
    let centres: Vec<f64> = [0, 1, 4, 5].map(|r| HueRangeValue::neutral(r).centre()).to_vec();
    assert_eq!(centres, [0.0, 60.0, 240.0, 300.0]);
    assert_eq!(HueRangeValue::new(0.0, 0.0, 0.0, [190.0, 220.0, 240.0, 270.0]).centre(), 230.0);
    for (shift, shown) in [(30.0, "0° / 30°"), (-30.0, "0° / 330°")] {
        let mut start = HueSaturation::default();
        start.ranges[0].hue = shift;
        let (mut fixture, _) = hue_saturation(start);
        click(&mut fixture, "Reds");
        assert_eq!(centre_labels(&fixture), [shown]);
    }
}

/// Colorize shows one read-only swatch of the colorize colour and no range swatches.
#[trial]
fn colorize_collapses_the_row_into_one_swatch() {
    let (fixture, _) = hue_saturation(HueSaturation { hue: 120.0, saturation: 25.0, colorize: true, ..HueSaturation::default() });
    assert!(range_swatches(&fixture).is_empty(), "no range swatches");
    let tree = fixture.tree();
    let wells = fixture.by_role(Role::COLOR_WELL).iter().filter(|well| tree.name_of(well.node) == Some("Colorize Color")).count();
    assert_eq!(wells, 1);
}

/// An edited range's swatch shows its centre before and after that range alone: the engine is asked about the centre
/// under a value holding only that range. Back at neutral (what Reset writes) the swatch shows one colour again.
#[trial]
fn an_edited_range_shows_before_and_after() {
    let mut start = HueSaturation { hue: 90.0, ..HueSaturation::default() };
    start.ranges[0].hue = 30.0;
    let (mut fixture, host) = hue_saturation(start);
    let mut only_reds = HueSaturation::default();
    only_reds.ranges[0].hue = 30.0;
    let red = |color: &Srgba| color.r > 0.99 && color.g < 0.01 && color.b < 0.01;
    assert!(host.borrow().asked.iter().any(|(value, color)| *value == only_reds && red(color)), "the Reds' centre under the Reds alone");
    let reds = fixture.by_label("Reds").expect("the Reds swatch");
    assert!(fixture.tree().value_of(reds.node).is_some_and(|value| value.contains(" / ")), "before and after");

    host.borrow_mut().value = HueSaturation::default();
    fixture.settle();
    let shown = host.borrow().value;
    assert!(host.borrow().asked.iter().all(|(value, _)| *value == shown), "no range is asked about alone");
    let reds = fixture.by_label("Reds").expect("the Reds swatch");
    assert!(fixture.tree().value_of(reds.node).is_some_and(|value| !value.contains(" / ")), "one colour");
}

// ---------------------------------------------------------------------------------------------
// Black & White's Preset menu

/// What the Black & White editor's host holds: the value, the events the editor reported, and host-side requests to
/// mark or forget a manual edit before the next pass.
#[derive(Default)]
struct BlackWhiteHost {
    value: BlackWhite,
    edits: Vec<EditEvent<BlackWhite>>,
    mark: bool,
    clear: bool,
}

fn black_white(start: BlackWhite) -> (Fixture, Rc<RefCell<BlackWhiteHost>>) {
    let host = Rc::new(RefCell::new(BlackWhiteHost { value: start, ..BlackWhiteHost::default() }));
    let held = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        if std::mem::take(&mut host.mark) {
            BlackWhiteEditor::mark_custom(ui, &host.value);
        }
        if std::mem::take(&mut host.clear) {
            BlackWhiteEditor::clear_custom(ui);
        }
        let out = BlackWhiteEditor::new("Black & White", Bind::bound(&mut host.value)).show(ui);
        host.edits.extend((&out.edit.events).into_iter().cloned());
    });
    // Tall enough for the whole open menu.
    fixture.room(vec2(480.0, 1400.0));
    fixture.settle();
    (fixture, host)
}

/// The name the Preset menu shows.
fn preset_shown(fixture: &Fixture) -> String {
    let tree = fixture.tree();
    let menu = fixture.by_role(Role::COMBO_BOX).into_iter().find(|menu| tree.name_of(menu.node) == Some("Preset")).expect("the Preset menu");
    tree.value_of(menu.node).unwrap_or_default().to_owned()
}

fn pick_preset(fixture: &mut Fixture, name: &str) {
    let tree = fixture.tree();
    let menu = fixture.by_role(Role::COMBO_BOX).into_iter().find(|menu| tree.name_of(menu.node) == Some("Preset")).expect("the Preset menu");
    fixture.click(&menu);
    fixture.idle(3);
    let tree = fixture.tree();
    let option = fixture
        .by_role(Role::LIST_BOX_OPTION)
        .into_iter()
        .find(|option| tree.name_of(option.node) == Some(name))
        .unwrap_or_else(|| panic!("the {name} option"));
    fixture.click(&option).settle();
}

/// One keyboard step of the Reds slider, up or down.
fn step_reds(fixture: &mut Fixture, key: Key) {
    let tree = fixture.tree();
    let reds = fixture.by_role(Role::SLIDER).into_iter().find(|slider| tree.name_of(slider.node) == Some("Reds")).expect("the Reds slider");
    fixture.access(AccessActionKind::Focus, &reds);
    fixture.idle(1);
    fixture.key(key, Modifiers::NONE);
    fixture.settle();
}

/// The menu lists Default, the other presets and Custom. Each preset applies its weights as one Set that keeps Tint,
/// and the menu then names it; Default returns the starting mix.
#[trial]
fn black_white_presets_apply_their_weights_and_keep_tint() {
    let start = BlackWhite { tint: true, tint_color: Srgba::rgb(0.2, 0.4, 0.6), ..BlackWhite::default() };
    let (mut fixture, host) = black_white(start);
    assert_eq!(preset_shown(&fixture), "Default");
    let order = [
        "Darker",
        "Lighter",
        "Deep Shadows",
        "Bright Highlights",
        "Even Color Weights",
        "Red Filter",
        "Yellow Filter",
        "Green Filter",
        "Blue Filter",
        "Strong Red Filter",
        "Strong Blue Filter",
        "Infrared Foliage",
        "Default",
    ];
    let mut seen = Vec::new();
    for name in order {
        let before = host.borrow().value;
        host.borrow_mut().edits.clear();
        pick_preset(&mut fixture, name);
        let host = host.borrow();
        let [EditEvent::Set { after, .. }] = host.edits.as_slice() else { panic!("{name}: one Set, not {:?}", host.edits) };
        assert_eq!(*after, host.value);
        assert_ne!(host.value.weights, before.weights, "{name} changes the mix");
        assert!(BlackWhitePreset::of(host.value.weights).is_some(), "{name} applies a preset's weights");
        assert!(!seen.contains(&host.value.weights), "{name} has its own weights");
        seen.push(host.value.weights);
        assert_eq!((host.value.tint, host.value.tint_color), (start.tint, start.tint_color), "{name} keeps Tint");
        drop(host);
        assert_eq!(preset_shown(&fixture), name);
    }
    assert_eq!(host.borrow().value, start, "Default restores the starting mix");
    assert_eq!(BlackWhitePreset::ALL.len(), order.len());
}

/// A manual edit that lands exactly on a preset's weights shows Custom, and so does picking Custom. Picking the preset
/// the value already has is no edit; the Default button and the host's reset name the preset again.
#[trial]
fn black_white_manual_edits_show_custom_until_a_preset_or_reset() {
    let (mut fixture, host) = black_white(BlackWhite::default());
    step_reds(&mut fixture, Key::ArrowRight);
    assert_eq!(preset_shown(&fixture), "Custom");
    step_reds(&mut fixture, Key::ArrowLeft);
    assert_eq!(host.borrow().value, BlackWhite::default(), "back on the default mix");
    assert_eq!(preset_shown(&fixture), "Custom", "a manual edit stays Custom");

    host.borrow_mut().edits.clear();
    pick_preset(&mut fixture, "Default");
    assert!(host.borrow().edits.is_empty(), "the value already has the mix");
    assert_eq!(preset_shown(&fixture), "Default");

    pick_preset(&mut fixture, "Custom");
    assert!(host.borrow().edits.is_empty(), "Custom changes nothing");
    assert_eq!(preset_shown(&fixture), "Custom");

    host.borrow_mut().clear = true;
    fixture.settle();
    assert_eq!(preset_shown(&fixture), "Default", "the host's reset forgets the manual edit");

    host.borrow_mut().mark = true;
    fixture.settle();
    assert_eq!(preset_shown(&fixture), "Custom", "a host-applied change is manual");

    step_reds(&mut fixture, Key::ArrowRight);
    assert_eq!(preset_shown(&fixture), "Custom");
    let tree = fixture.tree();
    let button = fixture.by_role(Role::BUTTON).into_iter().find(|button| tree.name_of(button.node) == Some("Default")).expect("the Default button");
    fixture.click(&button).settle();
    assert_eq!(host.borrow().value, BlackWhite::default());
    assert_eq!(preset_shown(&fixture), "Default", "the Default button is no manual edit");

    pick_preset(&mut fixture, "Custom");
    assert_eq!(preset_shown(&fixture), "Custom");
    host.borrow_mut().edits.clear();
    fixture.click(&button).settle();
    assert!(host.borrow().edits.is_empty(), "the value already has the default mix");
    assert_eq!(preset_shown(&fixture), "Default", "the Default button forgets Custom without an edit");
}

// ---------------------------------------------------------------------------------------------
// The slider table and the session

/// Tracked, edited, Reset: the start settings; Reset again: the defaults; a pass without tracking or another target
/// takes the committed settings anew.
#[trial]
fn reset_returns_to_the_values_found_when_edited_else_defaults() {
    let mut session = AdjustSession::new();
    session.track(7, 1, &10);
    session.track(7, 2, &20);
    assert_eq!(session.start(), None, "nothing is offered before an edit");
    session.edited();
    session.track(7, 3, &30);
    assert_eq!(session.start(), Some(&10), "following passes keep the settings found first");
    assert_eq!(session.reset(|| 0), 10, "edited: the start settings");
    assert!(!session.is_edited());
    assert_eq!(session.reset(|| 0), 0, "a second Reset gives the defaults");

    session.edited();
    session.track(7, 9, &90);
    assert!(!session.is_edited());
    session.edited();
    assert_eq!(session.start(), Some(&90));

    session.track(8, 10, &5);
    assert!(!session.is_edited());
    session.edited();
    assert_eq!(session.start(), Some(&5));
}
