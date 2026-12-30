//! The slider-based adjustment editors, driven through the public API as a host would show them: one binding per
//! editor, one gesture per slider drag, the Set of a check box, a preset or a button, and the requests the colour wells
//! file.

use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::Mixed;
use craft_host::{AppInfo, Host};
use craft_imaging::ui::adjust::{
    AdjustContext, AdjustField, AdjustSession, AdjustSliders, AdjustWords, BrightnessContrast, BrightnessContrastEditor, HostedAdjustDialog,
    HueRangeValue, HueSaturation, HueSaturationEditor, SelectiveColor, SelectiveColorEditor,
};
use craft_theme::Srgba;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Event, Key, Modifiers, Pos2, vec2};

// ---------------------------------------------------------------------------------------------
// Brightness/Contrast

#[trial]
fn brightness_contrast_auto_requests_host_values_only_when_available() {
    let mut standard = Fixture::new(|ui| {
        let mut value = BrightnessContrast::default();
        BrightnessContrastEditor::new("Brightness/Contrast", Bind::bound(&mut value)).show(ui);
    });
    standard.settle();
    assert!(standard.by_label("Auto").is_none(), "current editor hosts do not offer an unhandled Auto action");

    for clip_to_sdr in [false, true] {
        let start = BrightnessContrast::new(12.0, -5.0, true);
        let state = Rc::new(RefCell::new((start, 0)));
        let held = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (value, requests) = &mut *held.borrow_mut();
            let (edit, auto) = BrightnessContrastEditor::new("Brightness/Contrast", Bind::bound(value)).clip_to_sdr(clip_to_sdr).show_with_auto(ui);
            if auto {
                assert!(edit.events.is_empty(), "Auto asks the host and does not write a slider edit");
                *requests += 1;
            }
        });
        fixture.settle();

        click(&mut fixture, "Auto");
        assert_eq!(*state.borrow(), (start, 1));
        if clip_to_sdr {
            click(&mut fixture, "Clip to SDR");
            let auto = fixture.by_label("Auto").expect("the disabled Auto button remains visible");
            assert!(fixture.tree().is_disabled_key(auto.node));
            fixture.click(&auto).settle();
            assert_eq!(*state.borrow(), (start, 1), "unclipped 32-bit Auto makes no request");
            click(&mut fixture, "Clip to SDR");
            click(&mut fixture, "Auto");
            assert_eq!(*state.borrow(), (start, 2), "clipping again makes Auto available");
        }
    }
}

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
    hue_saturation_in(start, AdjustContext::dialog(true))
}

fn hue_saturation_in(start: HueSaturation, context: AdjustContext) -> (Fixture, Rc<RefCell<HueHost>>) {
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
        *shown = HueSaturationEditor::new("Hue/Saturation", Bind::bound(value)).adjusted(&engine).context(context).show(ui).shown_range;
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

/// Brightness/Contrast with its optional centered-neutral track, driven as an editor host.
fn brightness_contrast(start: BrightnessContrast, center_neutral: bool) -> (Fixture, Rc<RefCell<BrightnessContrast>>) {
    let value = Rc::new(RefCell::new(start));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.borrow_mut();
        let mut editor = BrightnessContrastEditor::new("Brightness/Contrast", Bind::bound(&mut *value));
        if center_neutral {
            editor = editor.center_contrast_neutral();
        }
        editor.show(ui);
    });
    fixture.room(vec2(400.0, 420.0));
    fixture.settle();
    (fixture, value)
}

/// The Contrast slider in the editor's AccessKit tree.
fn contrast_slider(fixture: &Fixture) -> craft_ui::testing::Target {
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(Role::SLIDER) && tree.name_of(*key) == Some("Contrast"));
    key.and_then(|key| fixture.target(key)).unwrap_or_else(|| panic!("no Contrast slider"))
}

/// Centering the thumb changes only the track projection; it is opt-in and keeps the established default mapping.
#[trial]
fn contrast_neutral_centering_is_opt_in_and_edits_model_values() {
    let (mut centered, centered_value) = brightness_contrast(BrightnessContrast::default(), true);
    let slider = contrast_slider(&centered);
    centered.click(&slider).settle();
    assert_eq!(centered_value.borrow().contrast, 0.0, "the track midpoint is neutral in the opt-in editor");
    let slider = contrast_slider(&centered);
    centered.drag_at(slider.rect.center(), vec2(-slider.rect.width() * 0.5, 0.0)).settle();
    assert_eq!(centered_value.borrow().contrast, -50.0, "the left end keeps the modern model minimum");
    let slider = contrast_slider(&centered);
    centered.drag_at(slider.rect.left_center(), vec2(slider.rect.width(), 0.0)).settle();
    assert_eq!(centered_value.borrow().contrast, 100.0, "the right end keeps the modern model maximum");

    let (mut default, default_value) = brightness_contrast(BrightnessContrast::default(), false);
    let slider = contrast_slider(&default);
    default.click(&slider).settle();
    assert_eq!(default_value.borrow().contrast, 25.0, "the default editor retains its linear -50..=100 model mapping");

    let (fixture, existing) = brightness_contrast(BrightnessContrast::new(0.0, 35.0, false), true);
    assert_eq!(existing.borrow().contrast, 35.0, "opening the opt-in editor preserves an existing model value");
    let tree = fixture.tree();
    let number = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(Role::SPIN_BUTTON) && tree.name_of(*key) == Some("Contrast"));
    assert!(number.is_some_and(|key| tree.numeric_of(key).is_some_and(|value| value.value == Some(35.0))), "the number field remains in model units");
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
// Selective Color

struct SelectiveHost {
    value: SelectiveColor,
    shown: usize,
}

/// The Selective Color editor over `start`, noting the range it shows.
fn selective_color(start: SelectiveColor) -> (Fixture, Rc<RefCell<SelectiveHost>>) {
    let host = Rc::new(RefCell::new(SelectiveHost { value: start, shown: usize::MAX }));
    let held = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        let SelectiveHost { value, shown } = &mut *host;
        *shown = SelectiveColorEditor::new("Selective Color", Bind::bound(value)).show(ui).shown_range;
    });
    fixture.room(vec2(400.0, 640.0));
    fixture.settle();
    (fixture, host)
}

const SELECTIVE_RANGES: [&str; 9] = ["Reds", "Yellows", "Greens", "Cyans", "Blues", "Magentas", "Whites", "Neutrals", "Blacks"];

/// The range swatches (the radio buttons named after a range, not Relative and Absolute) in the tree's order.
fn selective_swatches(fixture: &Fixture) -> Vec<Target> {
    let tree = fixture.tree();
    fixture
        .by_role(Role::RADIO_BUTTON)
        .into_iter()
        .filter(|radio| tree.name_of(radio.node).is_some_and(|name| SELECTIVE_RANGES.contains(&name)))
        .collect()
}

/// The value the editor's number field `name` shows.
fn number_of(fixture: &Fixture, name: &str) -> Option<f64> {
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(Role::SPIN_BUTTON) && tree.name_of(*key) == Some(name))?;
    tree.numeric_of(key).and_then(|value| value.value)
}

/// Nine round swatches in one row pick the range, Reds checked at first, each filled with a colour of its own; there
/// is no Colors dropdown.
#[trial]
fn nine_swatches_replace_the_colors_dropdown_with_reds_selected() {
    let (fixture, host) = selective_color(SelectiveColor::default());
    let tree = fixture.tree();
    let swatches = selective_swatches(&fixture);
    let shown: Vec<(String, bool)> = swatches
        .iter()
        .map(|swatch| (tree.name_of(swatch.node).unwrap_or_default().to_owned(), tree.toggled_of(swatch.node) == Some(Mixed::Same(true))))
        .collect();
    let want: Vec<(String, bool)> = SELECTIVE_RANGES.iter().enumerate().map(|(i, name)| ((*name).to_owned(), i == 0)).collect();
    assert_eq!(shown, want);
    assert_eq!(host.borrow().shown, 0, "Reds is shown on open");
    assert!(fixture.by_role(Role::COMBO_BOX).is_empty(), "no Colors dropdown");
    let first = swatches[0].rect;
    assert!(swatches.iter().all(|swatch| (swatch.rect.center().y - first.center().y).abs() < 1.0), "one row");
    assert!(swatches.windows(2).all(|pair| pair[0].rect.right() <= pair[1].rect.left()), "left to right in range order");
    let fills: Vec<String> = swatches.iter().map(|swatch| tree.value_of(swatch.node).unwrap_or_default().to_owned()).collect();
    for (i, fill) in fills.iter().enumerate() {
        assert!(!fill.is_empty() && fills[..i].iter().all(|other| other != fill), "each swatch has its own colour: {fills:?}");
    }
}

/// A click on a swatch shows that range: only its swatch is checked and the four rows show its values; the other
/// ranges keep theirs.
#[trial]
fn a_click_selects_that_range_and_the_rows_show_its_values() {
    let mut start = SelectiveColor::default();
    start.ranges[0][0] = -20.0;
    start.ranges[4][0] = 30.0;
    start.ranges[4][3] = 15.0;
    let (mut fixture, host) = selective_color(start);
    assert_eq!(number_of(&fixture, "Cyan"), Some(-20.0), "the Reds' Cyan at first");
    click(&mut fixture, "Blues");
    assert_eq!(host.borrow().shown, 4);
    let tree = fixture.tree();
    let checked: Vec<String> = selective_swatches(&fixture)
        .iter()
        .filter(|swatch| tree.toggled_of(swatch.node) == Some(Mixed::Same(true)))
        .map(|swatch| tree.name_of(swatch.node).unwrap_or_default().to_owned())
        .collect();
    assert_eq!(checked, ["Blues"]);
    assert_eq!((number_of(&fixture, "Cyan"), number_of(&fixture, "Black")), (Some(30.0), Some(15.0)), "the Blues' values");
    click(&mut fixture, "Reds");
    assert_eq!(number_of(&fixture, "Cyan"), Some(-20.0), "back to the Reds' values");
    assert_eq!(host.borrow().value, start, "showing a range changes no value");
}

/// The swatches are a radio group the keys work: Tab arrives at the checked swatch, an arrow moves to its neighbour
/// and Space picks it.
#[trial]
fn the_keys_pick_a_neighbouring_range_swatch() {
    let (mut fixture, host) = selective_color(SelectiveColor::default());
    click(&mut fixture, "Greens");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(host.borrow().shown, 3, "Cyans after Greens");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(host.borrow().shown, 2, "back to Greens");
}

// ---------------------------------------------------------------------------------------------
// The slider table and the session

const VIBRANCE_RANGE_TIP: &str = "Minimum: -100, Maximum: 100";

fn vibrance(properties: bool, vibrance_range: Option<RangeInclusive<f64>>) -> (Fixture, Rc<RefCell<Vec<f64>>>) {
    let value = Rc::new(RefCell::new(vec![21.0, -13.0]));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let words = Env::of(ui).words::<AdjustWords>();
        let mut fields = if properties { AdjustField::vibrance_properties(&words) } else { AdjustField::vibrance(&words) };
        if let Some(range) = &vibrance_range {
            fields[0].range = range.clone();
        }
        let context = if properties { AdjustContext::properties(true) } else { AdjustContext::dialog(true) };
        AdjustSliders::new("Vibrance adjustment", &fields, Bind::bound(&mut *held.borrow_mut())).context(context).show(ui);
    });
    fixture.room(vec2(420.0, 250.0)).settle();
    (fixture, value)
}

fn control(fixture: &Fixture, role: Role, name: &str) -> Target {
    fixture.by_role(role).into_iter().find(|part| fixture.tree().name_of(part.node) == Some(name)).unwrap_or_else(|| panic!("the {name} {role:?}"))
}

fn shows_range_tip(fixture: &mut Fixture, at: Pos2, expected: &str) -> bool {
    fixture.frame(vec![Event::PointerGone]).advance(DELAY).settle();
    fixture.frame(vec![Event::PointerMoved(at)]).advance(DELAY).settle();
    fixture.texts().iter().any(|run| run.text == expected)
}

#[trial]
fn vibrance_properties_display_signed_unitless_values_and_accept_percent_input() {
    let (mut fixture, value) = vibrance(true, None);
    for (name, text) in [("Vibrance", "+21"), ("Saturation", "-13")] {
        let field = control(&fixture, Role::SPIN_BUTTON, name);
        assert_eq!(fixture.tree().value_of(field.node), Some(text));
        assert!(fixture.texts().iter().any(|run| field.rect.contains(run.rect.center()) && run.text == text));
        assert!(!fixture.texts().iter().any(|run| field.rect.contains(run.rect.center()) && run.text.contains('%')));
    }
    for (name, input) in [("Vibrance", "0"), ("Saturation", "21%")] {
        let field = control(&fixture, Role::SPIN_BUTTON, name);
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(input).key(Key::Enter, Modifiers::NONE).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert_eq!(*value.borrow(), [0.0, 21.0]);
    for (name, text) in [("Vibrance", "0"), ("Saturation", "+21")] {
        let field = control(&fixture, Role::SPIN_BUTTON, name);
        assert_eq!(fixture.tree().value_of(field.node), Some(text));
    }
}

#[trial]
fn vibrance_properties_range_tip_is_on_each_control_and_not_its_caption() {
    let (mut fixture, _) = vibrance(true, None);
    for name in ["Vibrance", "Saturation"] {
        let caption = fixture.texts().iter().find(|run| run.text == name).expect("the row caption").rect.center();
        assert!(!shows_range_tip(&mut fixture, caption, VIBRANCE_RANGE_TIP), "{name} caption");
        for role in [Role::SLIDER, Role::SPIN_BUTTON] {
            let part = control(&fixture, role, name);
            assert_eq!(fixture.tree().description_of(part.node), Some(VIBRANCE_RANGE_TIP));
            assert!(shows_range_tip(&mut fixture, part.rect.center(), VIBRANCE_RANGE_TIP), "{name} {role:?}");
        }
    }

    let (mut legacy, _) = vibrance(false, None);
    let field = control(&legacy, Role::SPIN_BUTTON, "Vibrance");
    assert!(legacy.tree().value_of(field.node).is_some_and(|value| value.contains('%') && !value.starts_with('+')));
    for role in [Role::SLIDER, Role::SPIN_BUTTON] {
        let part = control(&legacy, role, "Vibrance");
        assert!(!shows_range_tip(&mut legacy, part.rect.center(), VIBRANCE_RANGE_TIP), "existing {role:?}");
    }
}

#[trial]
fn vibrance_properties_range_tip_uses_the_controls_configured_bounds() {
    let (mut fixture, _) = vibrance(true, Some(-50.0..=60.0));
    for (name, tip) in [("Vibrance", "Minimum: -50, Maximum: 60"), ("Saturation", VIBRANCE_RANGE_TIP)] {
        for role in [Role::SLIDER, Role::SPIN_BUTTON] {
            let part = control(&fixture, role, name);
            assert_eq!(fixture.tree().description_of(part.node), Some(tip), "{name} {role:?}");
            assert!(shows_range_tip(&mut fixture, part.rect.center(), tip), "{name} {role:?}");
        }
    }
}

/// A fractional range over the whole-unit step a range wider than ten gets keeps all its bounds' decimals, six
/// included, written with the locale's decimal comma, while a whole range stays without decimals.
#[trial]
fn vibrance_properties_range_tip_keeps_fractional_bounds_in_a_decimal_comma_locale() {
    for (range, vibrance_tip) in [(-50.5..=60.25, "Minimum: -50,5, Maximum: 60,25"), (-50.123456..=60.25, "Minimum: -50,123456, Maximum: 60,25")] {
        let (mut fixture, _) = vibrance(true, Some(range));
        let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
        assert!(problems.is_empty(), "{problems:?}");
        i18n.set_format(craft_i18n::Format::from_tag("de-DE"));
        fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())).settle();
        for (name, tip) in [("Vibrance", vibrance_tip), ("Saturation", VIBRANCE_RANGE_TIP)] {
            for role in [Role::SLIDER, Role::SPIN_BUTTON] {
                let part = control(&fixture, role, name);
                assert_eq!(fixture.tree().description_of(part.node), Some(tip), "{name} {role:?}");
                assert!(shows_range_tip(&mut fixture, part.rect.center(), tip), "{name} {role:?}");
            }
        }
    }
}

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

// #14751: editor-only dialog presentation; action columns and app adoption are separate.

#[trial]
fn hue_dialog_plain_numbers_keep_unit_parsing_and_properties_readouts() {
    let start = HueSaturation { hue: 30.0, saturation: 20.0, lightness: 10.0, ..HueSaturation::default() };
    for dialog in [true, false] {
        let context = if dialog { AdjustContext::dialog(true) } else { AdjustContext::properties(true) };
        let (mut fixture, host) = hue_saturation_in(start, context);
        let values: Vec<_> =
            fixture.by_role(Role::SPIN_BUTTON).iter().map(|field| fixture.tree().value_of(field.node).unwrap_or_default().to_owned()).collect();
        assert_eq!(values.len(), 3);
        assert_eq!(values.iter().any(|text| text.contains('°')), !dialog);
        assert_eq!(values.iter().any(|text| text.contains('%')), !dialog);
        assert_eq!(fixture.by_label("Before - After").is_some(), dialog);
        let hue = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|field| fixture.tree().name_of(field.node) == Some("Hue"))
            .expect("the numeric Hue field");
        fixture.click(&hue).key(Key::A, Modifiers::COMMAND).type_text("45°").key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(host.borrow().value.hue, 45.0, "hidden suffixes retain the same degree reader");
        let saturation = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|field| fixture.tree().name_of(field.node) == Some("Saturation"))
            .expect("the numeric Saturation field");
        fixture.click(&saturation).key(Key::A, Modifiers::COMMAND).type_text("25%").key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(host.borrow().value.saturation, 25.0);
        assert_eq!(host.borrow().value.lightness, start.lightness);
    }
}

#[trial]
fn hue_dialog_samples_rotate_both_bars_without_rotating_stored_values() {
    let start = HueSaturation { hue: 25.0, lightness: 10.0, ..HueSaturation::default() };
    for dialog in [true, false] {
        let context = if dialog { AdjustContext::dialog(true) } else { AdjustContext::properties(true) };
        let (mut fixture, host) = hue_saturation_in(start, context);
        let shapes = fixture.frame_shapes();
        let host = host.borrow();
        let samples: Vec<_> = host
            .asked
            .iter()
            .rev()
            .take(37)
            .rev()
            .map(|(value, colour)| {
                assert_eq!(*value, start, "the engine receives the original adjustment");
                *colour
            })
            .collect();
        assert_eq!(samples.len(), 37);
        // The unchanged host paints both spectrum ramps. Inspect the real gradient meshes, not just the
        // samples delivered to the adjustment callback (which only drives the After ramp).
        let painted: Vec<_> = shapes
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if mesh.vertices.len() == 74 && mesh.calc_bounds().width() > 200.0 => {
                    Some([mesh.vertices[0].color, mesh.vertices[36].color, mesh.vertices[72].color])
                }
                _ => None,
            })
            .collect();
        assert_eq!(painted.len(), 2, "both full-width spectrum bars are drawn");
        let expected = if dialog {
            [egui::Color32::from_rgb(0, 255, 255), egui::Color32::RED, egui::Color32::from_rgb(0, 255, 255)]
        } else {
            [egui::Color32::RED, egui::Color32::from_rgb(0, 255, 255), egui::Color32::RED]
        };
        for ramp in painted {
            assert_eq!(ramp, expected, "the painted spectrum starts, centres and ends at the expected hues");
        }
        let red = |c: Srgba| c.r > 0.99 && c.g < 0.01 && c.b < 0.01;
        let cyan = |c: Srgba| c.r < 0.01 && c.g > 0.99 && c.b > 0.99;
        assert_eq!(cyan(samples[0]) && red(samples[18]) && cyan(samples[36]), dialog);
        assert_eq!(red(samples[0]) && cyan(samples[18]) && red(samples[36]), !dialog);
        assert_eq!(host.value, start);
    }
}

fn hue_range_thumb(fixture: &Fixture, label: &str) -> craft_ui::testing::Target {
    // ThumbRow combines its row label and thumb label with the framework's normal joined-name separator.
    let name = format!("Hue spectrum, after, {label}");
    let target = fixture.by_label(&name).unwrap_or_else(|| panic!("the registered thumb hit target {name}"));
    assert_eq!(fixture.tree().role_of(target.node), Some(Role::SLIDER));
    target
}

#[trial]
fn hue_dialog_reds_thumb_hits_and_drag_use_the_rotated_coordinate() {
    let (mut fixture, host) = hue_saturation(HueSaturation::default());
    click(&mut fixture, "Reds");
    let names = ["Range start", "Fully affected start", "Fully affected end", "Range end"];
    let markers: Vec<_> = names.iter().map(|label| hue_range_thumb(&fixture, label)).collect();
    assert!(markers.windows(2).all(|pair| pair[0].center().x < pair[1].center().x), "Reds form one contiguous block");
    let before = host.borrow().value;
    let step = markers[3].center().x - markers[2].center().x;
    fixture.drag(&markers[3], vec2(step / 2.0, 0.0)).settle();
    let after = host.borrow().value;
    assert!(after.ranges[0].bounds[3] > before.ranges[0].bounds[3]);
    assert_eq!(&after.ranges[0].bounds[..3], &before.ranges[0].bounds[..3]);
    assert_eq!(&after.ranges[1..], &before.ranges[1..]);
    assert_eq!((after.hue, after.saturation, after.lightness), (before.hue, before.saturation, before.lightness));

    let (mut properties, _) = hue_saturation_in(HueSaturation::default(), AdjustContext::properties(true));
    click(&mut properties, "Reds");
    let start = hue_range_thumb(&properties, "Range start");
    let end = hue_range_thumb(&properties, "Range end");
    assert!(start.center().x > end.center().x, "Properties retains its existing wrap seam");
}

#[trial]
fn hue_dialog_thumb_drag_retains_unedited_fractions_through_release_and_cancel() {
    for bounds in [[-44.125, -14.25, 15.375, 45.5], [-44.1, -14.2, 15.3, 45.4], [675.875, 705.75, 735.375, 765.5]] {
        for cancel in [false, true] {
            let mut start = HueSaturation::default();
            start.ranges[0].bounds = bounds;
            let (mut fixture, host) = hue_saturation(start);
            click(&mut fixture, "Reds");
            assert_eq!(host.borrow().value, start, "idle projection never rounds the stored range");
            let target = hue_range_thumb(&fixture, "Range end");
            fixture.drag_hold_at(target.center(), vec2(12.0, 0.0)).settle();
            let dragged = host.borrow().value;
            assert_ne!(dragged.ranges[0].bounds[3], start.ranges[0].bounds[3], "the actual pointer drag began");
            assert_eq!(&dragged.ranges[0].bounds[..3], &start.ranges[0].bounds[..3], "held drag retains all untouched fractional endpoints");
            assert_eq!(&dragged.ranges[1..], &start.ranges[1..]);
            if cancel {
                fixture.key(Key::Escape, Modifiers::NONE);
            }
            fixture.release_at(target.center() + vec2(12.0, 0.0)).settle();
            let after = host.borrow().value;
            if cancel {
                assert_eq!(after, start, "cancellation restores the original whole adjustment");
            } else {
                assert_ne!(after.ranges[0].bounds[3], start.ranges[0].bounds[3], "release commits the changed endpoint");
                assert_eq!(&after.ranges[0].bounds[..3], &start.ranges[0].bounds[..3], "commit also retains untouched fractional endpoints");
                assert_eq!(&after.ranges[1..], &start.ranges[1..]);
            }
        }
    }
}

/// A later update of an inner thumb must not use the already-updated model as the unchanged-endpoint baseline.
#[trial]
fn hue_dialog_inner_thumb_preserves_fractions_across_multiple_updates() {
    let mut start = HueSaturation::default();
    start.ranges[0].bounds = [-44.1, -14.2, 15.3, 45.4];
    for cancel in [false, true] {
        let (mut fixture, host) = hue_saturation(start);
        click(&mut fixture, "Reds");
        let target = hue_range_thumb(&fixture, "Fully affected start");
        let end = hue_range_thumb(&fixture, "Fully affected end");
        let distance = end.center().x - target.center().x;
        let at = target.center();
        let check = |value: HueSaturation| {
            assert!(value.ranges[0].bounds[1] > start.ranges[0].bounds[1], "the inner thumb actually moved");
            for index in [0, 2, 3] {
                assert_eq!(value.ranges[0].bounds[index].to_bits(), start.ranges[0].bounds[index].to_bits(), "untouched thumb {index}");
            }
            assert_eq!(&value.ranges[1..], &start.ranges[1..]);
        };
        fixture.drag_hold_at(at, vec2(distance / 4.0, 0.0)).settle();
        let first = host.borrow().value;
        check(first);
        let last = at + vec2(distance / 2.0, 0.0);
        fixture.frame(vec![Event::PointerMoved(last)]).settle();
        let second = host.borrow().value;
        check(second);
        assert!(second.ranges[0].bounds[1] > first.ranges[0].bounds[1], "a second held update moved the inner thumb further");
        if cancel {
            fixture.key(Key::Escape, Modifiers::NONE);
        }
        fixture.release_at(last).settle();
        let after = host.borrow().value;
        if cancel {
            assert_eq!(after, start, "Escape restores the gesture-start adjustment");
        } else {
            check(after);
            assert_eq!(after, second, "release commits the last held update");
        }
    }
}

/// The first thumb still follows the row's wrap and span constraints after its edited value is rounded.
#[trial]
fn hue_dialog_start_thumb_wrap_keeps_neighbours_and_maximum_span() {
    use craft_ui::testing::focus::AccessActionKind;

    for (bounds, home) in [([-150.1, -10.5, 10.3, 180.2], true), ([170.1, 200.2, 220.3, 250.4], false)] {
        let mut start = HueSaturation::default();
        start.ranges[0].bounds = bounds;
        let (mut fixture, host) = hue_saturation(start);
        click(&mut fixture, "Reds");
        let first = hue_range_thumb(&fixture, "Range start");
        fixture.access(AccessActionKind::Focus, &first).settle();
        if home {
            fixture.key(Key::Home, Modifiers::NONE).settle();
        } else {
            for _ in 0..20 {
                fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
            }
        }
        let after = host.borrow().value.ranges[0].bounds;
        assert_eq!(&after[1..], &bounds[1..], "moving the start never rewrites its neighbours");
        assert!(after[0] <= after[1] && after[0] >= after[1] - 180.0);
        assert!(after[3] - after[0] <= 359.0, "rounding cannot exceed the row's maximum span: {after:?}");
        if home {
            assert!(after[0] < bounds[0], "Home actually moves the first thumb");
            assert!((after[3] - after[0] - 359.0).abs() < 1e-9, "Home reaches the maximum-span bound");
        } else {
            assert!(after[0] > 180.0, "the actual first-thumb edit crossed the displayed cyan seam");
        }
    }
}

/// The shared editor obeys its host's existing policy; requesting no opening focus remains an app/host choice.
#[trial]
fn hue_editor_preserves_the_hosts_requested_initial_focus_policy() {
    use craft_ui::dialog::DialogHost;
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::focus::DialogFocus;

    for policy in [DialogFocus::Unfocused, DialogFocus::FirstField] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let mut root = RootEnv::new();
        root.dialog_focus = policy;
        fixture.root(root).room(vec2(800.0, 800.0));
        host.borrow_mut().open(HostedAdjustDialog::<HueSaturation>::new(
            "hue-layout",
            "Hue/Saturation",
            HueSaturation::default(),
            |ui, value, cx| {
                let _ = HueSaturationEditor::new("Hue/Saturation", Bind::bound(value)).context(cx.context).show(ui);
                None
            },
        ));
        fixture.settle();
        let focused = fixture.tree().focused_key();
        let numeric_focus = fixture.by_role(Role::SPIN_BUTTON).iter().any(|field| field.node == focused);
        assert_eq!(numeric_focus, policy == DialogFocus::FirstField, "opening honors the configured host policy");
        let original = *host.borrow().get::<HostedAdjustDialog<HueSaturation>>().unwrap().value();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        let after = *host.borrow().get::<HostedAdjustDialog<HueSaturation>>().unwrap().value();
        if policy == DialogFocus::Unfocused {
            assert_eq!(after, original, "no field focused means Up edits nothing");
        } else {
            assert_ne!(after, original, "the ordinary first-field host retains keyboard editing");
        }
    }
}

#[trial]
fn hue_dialog_accessible_range_thumb_reads_and_sets_the_real_hue() {
    for context in [AdjustContext::dialog(true), AdjustContext::properties(true)] {
        let (mut fixture, host) = hue_saturation_in(HueSaturation::default(), context);
        click(&mut fixture, "Reds");
        let before = host.borrow().value.ranges[0].bounds;
        let end = hue_range_thumb(&fixture, "Range end");
        let numeric = fixture.tree().numeric_of(end.node).expect("the range end reports a number");
        assert_eq!(numeric.value, Some(before[3].rem_euclid(360.0)), "the accessible hue is not the thumb's display offset");

        fixture.access(craft_ui::testing::focus::AccessActionKind::SetValue(60.0), &end).settle();
        let after = host.borrow().value.ranges[0].bounds;
        assert_eq!(&after[..3], &before[..3], "setting the range end leaves its neighbours alone");
        assert_eq!(after[3].rem_euclid(360.0), 60.0, "the value passed by assistive technology is a real hue");
        let end = hue_range_thumb(&fixture, "Range end");
        assert_eq!(fixture.tree().numeric_of(end.node).and_then(|n| n.value), Some(60.0));
    }
}

#[trial]
fn hue_dialog_accessible_writeback_preserves_fractional_hue() {
    let mut start = HueSaturation::default();
    start.ranges[0].bounds = [-44.1, -14.2, 15.3, 45.4];
    let (mut fixture, host) = hue_saturation(start);
    click(&mut fixture, "Reds");
    let end = hue_range_thumb(&fixture, "Range end");
    let current = fixture.tree().numeric_of(end.node).and_then(|n| n.value).expect("the reported hue");
    assert!((current - 45.4).abs() < 1e-9);
    fixture.access(craft_ui::testing::focus::AccessActionKind::SetValue(current), &end).settle();
    assert_eq!(host.borrow().value, start, "writing back the reported number is not a deliberate whole-degree edit");

    let end = hue_range_thumb(&fixture, "Range end");
    fixture.access(craft_ui::testing::focus::AccessActionKind::SetValue(60.0), &end).settle();
    let after = host.borrow().value.ranges[0].bounds;
    assert_eq!(&after[..3], &start.ranges[0].bounds[..3]);
    assert!((after[3] - 60.0).abs() < 1e-9, "a deliberately different hue still edits the endpoint");
}
