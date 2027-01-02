//! `PaintBar`: which members each tool disables, the smoothing options, the Pencil's Angle, the gestures, the
//! combinations list, what the load swatch shows, a click on its menu, the percents each field holds, the Mixer
//! Brush fields' ranges and tooltips, and the Mixer Brush bar's Airbrush, Smoothing, Angle and Pressure for Size.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::{EditEvent, Mixed};
use craft_draw::ui::{EraserMode, MIXER_COMBINATIONS, MixerLoad, PaintBar, PaintTool, PaintValues};
use craft_host::AppInfo;
use craft_i18n::Lang;
use craft_theme::Srgba;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::choice::SwatchImage;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Entry, InsideLabel, Role, ShowContainer as _};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{moved, part_rect_of_node, press, release, wheel_lines};
use craft_ui::testing::{Fixture, Room, Target, trial};
use craft_ui::text::RangeAlert;
use egui::{Color32, ColorImage, Event, ImeEvent, Key, Modifiers, Pos2, Shape, TextureId};

struct Host {
    values: PaintValues<u32>,
    eraser: EraserMode,
    edits: Vec<EditEvent<PaintValues<u32>>>,
    /// How many passes reported Clean Brush.
    cleans: u32,
    /// The range alerts the passes reported, one per clamped commit.
    alerts: Vec<RangeAlert>,
    history_enabled: bool,
    /// Whether a disabled Erase to History keeps showing the stored flag.
    history_keeps_check: bool,
    /// The range alerts the passes reported while the text was still being typed, not committed.
    live: Vec<RangeAlert>,
    /// The alerts for entered text a field does not take (the Angle's fractions and non-numbers).
    invalid: Vec<RangeAlert>,
}

/// The bar's host, English whatever the machine's locale is: the trials type digits and read the digits the fields
/// paint, so the number format has to be the one they write.
fn english_host() -> Arc<craft_host::Host> {
    region_host("en")
}

/// An English host whose number format is the region `tag`'s, whatever the machine's region is.
fn region_host(tag: &str) -> Arc<craft_host::Host> {
    let (i18n, _) = craft_i18n::I18n::from_owned(Vec::new(), &["en"]);
    i18n.set_format(craft_i18n::Format::from_tag(tag));
    Arc::new(craft_host::Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).lang(Lang::EN).i18n(Arc::new(i18n)).build())
}

fn harness(tool: PaintTool, eraser: EraserMode, prepare: impl FnOnce(&mut PaintValues<u32>)) -> (Fixture, Rc<RefCell<Host>>) {
    harness_with(tool, eraser, false, prepare)
}

/// [`harness`] with the percent fields stepping and scrubbing as an options bar's when `bar_fields`.
fn harness_with(tool: PaintTool, eraser: EraserMode, bar_fields: bool, prepare: impl FnOnce(&mut PaintValues<u32>)) -> (Fixture, Rc<RefCell<Host>>) {
    let mut values = PaintValues::new(0u32);
    prepare(&mut values);
    let host = Rc::new(RefCell::new(Host {
        values,
        eraser,
        edits: Vec::new(),
        cleans: 0,
        alerts: Vec::new(),
        history_enabled: true,
        history_keeps_check: false,
        live: Vec::new(),
        invalid: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { values, eraser, edits, cleans, alerts, history_enabled, history_keeps_check, live, invalid } = &mut *host;
        let modes = [Entry::new(0u32, "Normal"), Entry::new(1u32, "Multiply")];
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let mut bar = PaintBar::new(tool, &mut *values)
                .modes(&modes)
                .erase_to_history_enabled(*history_enabled)
                .erase_to_history_keeps_check(*history_keeps_check);
            if tool == PaintTool::Eraser {
                bar = bar.eraser_mode(&mut *eraser);
            }
            if bar_fields {
                bar = bar.bar_fields();
            }
            let out = bar.show(ui);
            edits.extend(out.edits);
            *cleans += u32::from(out.mixer_clean);
            alerts.extend(out.out_of_range);
            live.extend(out.live_out_of_range);
            invalid.extend(out.invalid_entry);
        });
    });
    fixture.host(english_host());
    // The options bar spans an application window; its members still run past it, and the bar scrolls.
    fixture.in_room(Room::Window).settle();
    (fixture, host)
}

/// `number` with the decimal mark of [`english_host`]'s format, which the fields of [`harness`] read whatever the
/// system's mark is.
fn host_local(number: &str) -> String {
    let (mark, _) = craft_i18n::Format::from_tag("en").separators();
    number.replace('.', &mark.to_string())
}

/// Pages the options bar to its end, so its last members are in view where a click reaches them.
fn page_to_end(fixture: &mut Fixture) {
    let bar = fixture.by_label("Options").expect("the options bar");
    fixture.access(AccessActionKind::ScrollRight, &bar).settle();
}

fn disabled(fixture: &Fixture, label: &str) -> bool {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("the bar shows {label}"));
    fixture.tree().is_disabled_key(target.node)
}

/// Availability hides a stored true flag without turning it off, including when another member is edited.
#[trial]
fn unavailable_history_is_unchecked_without_losing_the_hosts_choice() {
    let (mut fixture, host) = harness(PaintTool::Eraser, EraserMode::Brush, |values| values.erase_to_history = true);
    page_to_end(&mut fixture);
    let checkbox = fixture.by_label("Erase to History").expect("the history checkbox");
    assert!(!disabled(&fixture, "Erase to History"));
    assert_eq!(fixture.tree().toggled_of(checkbox.node), Some(Mixed::Same(true)));
    host.borrow_mut().history_enabled = false;
    fixture.idle(3);
    let checkbox = fixture.by_label("Erase to History").expect("the unavailable checkbox remains listed");
    assert!(disabled(&fixture, "Erase to History"));
    assert_eq!(fixture.tree().toggled_of(checkbox.node), Some(Mixed::Same(false)));
    fixture.click(&checkbox);
    fixture.idle(3);
    assert!(host.borrow().values.erase_to_history);
    assert!(host.borrow().edits.is_empty(), "a disabled checkbox does not edit the host");

    let bar = fixture.by_label("Options").expect("the options bar");
    fixture.access(AccessActionKind::ScrollLeft, &bar).settle();
    type_into(&mut fixture, "Opacity", "50");
    assert!(host.borrow().values.opacity < 1.0, "the unrelated edit took effect");
    assert!(host.borrow().values.erase_to_history, "the hidden flag is retained past another edit");
    host.borrow_mut().history_enabled = true;
    fixture.idle(3);
    page_to_end(&mut fixture);
    let checkbox = fixture.by_label("Erase to History").expect("the restored checkbox");
    assert!(!disabled(&fixture, "Erase to History"));
    assert_eq!(fixture.tree().toggled_of(checkbox.node), Some(Mixed::Same(true)));
}

/// photocraft#17692: a host can grey Erase to History with its stored check mark still shown; a click on it changes
/// nothing, and an unchecked stored flag still reads unchecked.
#[trial]
fn unavailable_history_can_keep_the_stored_check_mark() {
    for stored in [true, false] {
        let (mut fixture, host) = harness(PaintTool::Eraser, EraserMode::Brush, |values| values.erase_to_history = stored);
        {
            let mut host = host.borrow_mut();
            host.history_enabled = false;
            host.history_keeps_check = true;
        }
        fixture.idle(3);
        page_to_end(&mut fixture);
        let checkbox = fixture.by_label("Erase to History").expect("the history checkbox");
        assert!(disabled(&fixture, "Erase to History"));
        assert_eq!(fixture.tree().toggled_of(checkbox.node), Some(Mixed::Same(stored)), "stored={stored}");
        fixture.click(&checkbox);
        fixture.idle(3);
        assert_eq!(host.borrow().values.erase_to_history, stored);
        assert!(host.borrow().edits.is_empty(), "a disabled checkbox does not edit the host");
    }
}

/// A keystroke that leaves a percent field's range while the text is still being typed is reported apart from the
/// edit and apart from a commit (photocraft#17612): typing "150" without Enter reports the number as typed and names
/// the range, while the commit keeps reporting the alert as before and a plain in-range keystroke reports nothing.
#[trial]
fn an_out_of_range_keystroke_while_typing_is_reported_apart_from_the_commit() {
    for (label, range) in [("Opacity", 1.0..=100.0), ("Flow", 1.0..=100.0), ("Smoothing", 0.0..=100.0)] {
        let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| {
            v.opacity = 0.5;
            v.flow = 0.5;
            v.smoothing.amount = 0.5;
        });
        type_without_commit(&mut fixture, label, "150");
        let host = host.borrow();
        assert_eq!(host.live.len(), 1, "{label}: \"150\" typed without a commit is reported once: {:?}", host.live);
        assert_eq!(host.live[0].typed, 150.0, "{label}: the report names the number as typed");
        assert_eq!(host.live[0].range, range, "{label}: the report names the range the keystroke left");
        // The host's own value is already the range's end this pass, and `kept` names that end rather than the value
        // the host held before: a host that holds back an out-of-range keystroke keeps its own last in-range value.
        let held = match label {
            "Opacity" => host.values.opacity,
            "Flow" => host.values.flow,
            _ => host.values.smoothing.amount,
        };
        assert_eq!(held, 1.0, "{label}: the Update this pass carries is the clamped range end, not 0.5");
        assert_eq!(host.live[0].kept, 100.0, "{label}: kept is the range's end, not the previous in-range value");
        assert!(host.alerts.is_empty(), "{label}: a keystroke while typing is not a commit alert: {:?}", host.alerts);
        assert!(!host.edits.is_empty(), "{label}: the in-range prefixes are still edits");
    }
}

/// An in-range keystroke applies as typed and reports nothing, and the passes that follow the keystroke report it
/// no second time (photocraft#17612).
#[trial]
fn an_in_range_keystroke_while_typing_reports_nothing() {
    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| v.opacity = 0.5);
    type_without_commit(&mut fixture, "Opacity", "37");
    let host = host.borrow();
    assert!(host.live.is_empty(), "\"37\" is in range and reports nothing: {:?}", host.live);
    assert!(host.alerts.is_empty(), "and commits nothing: {:?}", host.alerts);
    assert_eq!(host.values.opacity, 0.37, "\"37\" applies as typed");
}

/// The commit path keeps its report: a typed value past the range still arrives as exactly one commit alert, beside
/// the one keystroke report of the pass that typed it (photocraft#17612).
#[trial]
fn a_committed_out_of_range_value_keeps_its_alert() {
    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| v.opacity = 0.5);
    type_into(&mut fixture, "Opacity", "150");
    let host = host.borrow();
    assert_eq!(host.values.opacity, 1.0, "the commit keeps 100 %");
    assert_eq!(host.alerts.len(), 1, "the commit is reported once: {:?}", host.alerts);
    assert_eq!(host.live.len(), 1, "the pass that typed past the range is reported once, apart from it: {:?}", host.live);
    assert_eq!(host.live[0], host.alerts[0], "and names the same keystroke");
}

/// A scrub over a field whose open draft lay out of range never re-reports that stale draft: the press on the caption
/// commits the draft first, so no pass that writes a scrub's Update still holds an open draft (photocraft#17612).
#[trial]
fn a_scrub_over_an_open_out_of_range_draft_reports_no_stale_keystroke() {
    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| v.opacity = 0.5);
    type_without_commit(&mut fixture, "Opacity", "150");
    let typed = host.borrow().live.clone();
    assert_eq!(typed.len(), 1, "the keystroke that typed \"150\" is reported once: {typed:?}");
    assert!(host.borrow().alerts.is_empty(), "and nothing has committed yet: {:?}", host.borrow().alerts);
    let caption = fixture.texts().iter().find(|text| text.text == "Opacity").expect("the bar paints the Opacity caption").rect;
    fixture.drag_at(caption.center(), egui::vec2(-40.0, 0.0)).settle();
    let host = host.borrow();
    assert_eq!(host.values.opacity, 0.6, "every Update the scrub writes is the scrub's own value");
    assert_eq!(host.live, typed, "no scrub pass re-reports the draft the press closed: {:?}", host.live);
    assert_eq!(host.alerts.len(), 1, "the press that begins the scrub commits the open draft, and reports it as a commit: {:?}", host.alerts);
    assert_eq!(host.alerts[0].typed, 150.0, "that commit names the draft it closed");
}

/// The wheel steps a field under an open out-of-range draft without that draft being reported again: the pass is the
/// wheel's, not a keystroke's, so a host that holds back out-of-range keystrokes still applies the step
/// (photocraft#17612).
#[trial]
fn a_wheel_step_under_an_open_out_of_range_draft_reports_no_stale_keystroke() {
    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| v.opacity = 0.5);
    type_without_commit(&mut fixture, "Opacity", "150");
    let typed = host.borrow().live.clone();
    assert_eq!(typed.len(), 1, "the keystroke that typed \"150\" is reported once: {typed:?}");
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    fixture.frame(vec![moved(field.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]).settle();
    let host = host.borrow();
    assert!(host.values.opacity < 1.0, "the wheel stepped the value down: {}", host.values.opacity);
    assert_eq!(host.live, typed, "the wheel's pass reports no keystroke: {:?}", host.live);
}

/// A draft that does not apply as typed stays out of the live report: the expression "150+50" waits for its commit,
/// so the pass that steps the field reports its own value and never the expression's number (photocraft#17612).
#[trial]
fn an_expression_draft_untouched_by_a_step_reports_nothing() {
    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| v.opacity = 0.5);
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("150+50");
    fixture.settle();
    assert_eq!(host.borrow().values.opacity, 0.5, "\"150+50\" applies on its commit only");
    assert!(host.borrow().live.is_empty(), "an expression draft reports nothing: {:?}", host.borrow().live);
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    fixture.frame(vec![moved(field.center())]);
    fixture.frame(vec![wheel_lines(1.0)]).settle();
    let host = host.borrow();
    assert_eq!(host.values.opacity, 0.51, "the wheel steps the field's own value under the open draft");
    assert!(host.live.is_empty(), "the step's pass names the step, not the open expression: {:?}", host.live);
    assert!(host.alerts.is_empty(), "and it commits nothing: {:?}", host.alerts);
}

/// photocraft#13163: Pulled String Mode never catches up, so while it is on the two catch-up options are disabled with
/// their check marks kept, and a click on them changes nothing; turning it off enables them again.
#[trial]
fn pulled_string_mode_disables_the_catch_up_options() {
    let catch_up = [("Stroke Catch-up", true), ("Catch-up on Stroke End", false)];
    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| {
        v.smoothing.amount = 0.5;
        v.smoothing.catch_up = true;
    });
    page_to_end(&mut fixture);
    let gear = fixture.by_label("Smoothing options").expect("the bar shows the smoothing gear");
    fixture.click(&gear);
    fixture.idle(3);
    for pulled in [true, false] {
        let mode = fixture.by_label("Pulled String Mode").expect("the popover shows Pulled String Mode");
        fixture.click(&mode);
        fixture.idle(3);
        assert_eq!(host.borrow().values.smoothing.pulled_string, pulled);
        for (label, checked) in catch_up {
            assert_eq!(disabled(&fixture, label), pulled, "pulled string {pulled}: {label}");
            let option = fixture.by_label(label).expect("the popover keeps the option");
            assert_eq!(fixture.tree().toggled_of(option.node), Some(Mixed::Same(checked)), "pulled string {pulled}: {label}");
            if pulled {
                fixture.click(&option);
                fixture.idle(3);
            }
        }
        for label in ["Pulled String Mode", "Adjust for Zoom"] {
            assert!(!disabled(&fixture, label), "pulled string {pulled}: {label} stays enabled");
        }
        let smoothing = host.borrow().values.smoothing;
        assert_eq!((smoothing.catch_up, smoothing.catch_up_on_end), (true, false), "the options keep their values");
    }
}

/// The members each tool disables, the smoothing options that wait for an amount, one terminating event per field
/// gesture, and one `Set` for a combinations pick.
#[trial]
fn paint_bar_rules() {
    let cases: [(PaintTool, EraserMode, &[&str], &[&str]); 5] = [
        (PaintTool::Brush, EraserMode::Brush, &[], &["Opacity", "Flow", "Mode", "Build-up"]),
        (PaintTool::Pencil, EraserMode::Brush, &[], &["Opacity", "Mode", "Pressure controls size"]),
        (PaintTool::Eraser, EraserMode::Brush, &[], &["Opacity", "Flow", "Mode"]),
        (PaintTool::Eraser, EraserMode::Pencil, &["Flow", "Build-up"], &["Opacity", "Mode"]),
        (PaintTool::Eraser, EraserMode::Block, &["Opacity", "Flow", "Pressure controls opacity"], &["Mode"]),
    ];
    for (tool, eraser, off, on) in cases {
        let (fixture, _) = harness(tool, eraser, |_| {});
        for label in off {
            assert!(disabled(&fixture, label), "{tool:?} {eraser:?}: {label} is disabled");
        }
        for label in on {
            assert!(!disabled(&fixture, label), "{tool:?} {eraser:?}: {label} is enabled");
        }
    }

    let options = ["Pulled String Mode", "Stroke Catch-up", "Catch-up on Stroke End", "Adjust for Zoom"];
    for (amount, expect_disabled) in [(0.0, true), (0.1, false)] {
        let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| {
            v.smoothing.amount = amount;
            v.smoothing.catch_up = true;
            v.smoothing.adjust_for_zoom = true;
        });
        page_to_end(&mut fixture);
        let gear = fixture.by_label("Smoothing options").expect("the bar shows the smoothing gear");
        fixture.click(&gear);
        fixture.idle(3);
        for label in options {
            assert_eq!(disabled(&fixture, label), expect_disabled, "amount {amount}: {label}");
        }
        let host = host.borrow();
        assert!(host.values.smoothing.catch_up && host.values.smoothing.adjust_for_zoom, "the options keep their values");
        assert!(host.edits.is_empty());
    }

    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |_| {});
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("50");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
    let host = host.borrow();
    assert!((host.values.opacity - 0.5).abs() < 1e-9, "{:?}", host.values);
    let begins = host.edits.iter().filter(|e| matches!(e, EditEvent::Begin { .. })).count();
    let commits = host.edits.iter().filter(|e| matches!(e, EditEvent::Commit { .. })).count();
    let sets = host.edits.iter().filter(|e| matches!(e, EditEvent::Set { .. })).count();
    assert_eq!(begins, commits, "every Begin has its Commit");
    assert_eq!(commits + sets, 1, "one terminating event per gesture: {} events", host.edits.len());
    drop(host);

    let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| v.mixer.flow = 0.42);
    let list = fixture.by_label("Useful mixer brush combinations").expect("the bar shows the combinations");
    fixture.click(&list);
    fixture.idle(3);
    let entry = fixture.by_label("Moist, Light Mix").expect("the list shows the entry");
    fixture.click(&entry);
    fixture.idle(3);
    let host = host.borrow();
    let (wet, load, mix) = MIXER_COMBINATIONS[5].expect("the entry sets values");
    assert_eq!((host.values.mixer.wet, host.values.mixer.load, host.values.mixer.mix), (wet, load, mix));
    assert_eq!(host.values.mixer.flow, 0.42, "Flow stays");
    assert_eq!(host.values.mixer.combination, 5);
    assert!(matches!(host.edits.as_slice(), [EditEvent::Set { .. }]), "one Set for the pick: {} events", host.edits.len());
}

/// A click at `at`: hover, press and release in one pass, as egui_kittest's `click` sends them, or in separate passes.
fn click_at(fixture: &mut Fixture, at: Pos2, one_pass: bool) {
    if one_pass {
        fixture.frame(vec![moved(at), press(at), release(at)]).frame(Vec::new());
    } else {
        fixture.click_at(at);
    }
}

/// A pointer click on the load swatch's menu row Clean Brush reports it once, also when the click comes in one pass.
#[trial]
fn a_click_on_the_load_swatch_menus_clean_brush_row_reports_it_once() {
    for one_pass in [true, false] {
        let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |_| {});
        let swatch = fixture.by_label("Current brush load").expect("the bar shows the load swatch");
        click_at(&mut fixture, swatch.center(), one_pass);
        fixture.idle(3);
        let row = fixture.by_label("Clean Brush").expect("the click opens the load swatch's menu");
        click_at(&mut fixture, row.center(), one_pass);
        fixture.idle(3);
        assert_eq!(host.borrow().cleans, 1, "one pass: {one_pass}");
    }
}

/// Every shape of the frame, groups opened.
fn flat(shapes: Vec<Shape>) -> Vec<Shape> {
    shapes.into_iter().flat_map(|shape| if let Shape::Vec(inner) = shape { flat(inner) } else { vec![shape] }).collect()
}

/// What the load swatch shows: its accessible value and the pictures painted in it (the checkerboard, a sampled image).
fn load_swatch(fixture: &mut Fixture) -> (Option<String>, usize) {
    let swatch = fixture.by_label("Current brush load").expect("the bar shows the load swatch");
    let value = fixture.tree().value_of(swatch.node).map(str::to_owned);
    let well = swatch.rect.expand(0.5);
    let mut pictures: Vec<TextureId> = flat(fixture.frame_shapes())
        .iter()
        .filter(|shape| well.contains_rect(shape.visual_bounding_rect()))
        .map(Shape::texture_id)
        .filter(|texture| *texture != TextureId::default())
        .collect();
    pictures.sort_by_key(|texture| format!("{texture:?}"));
    pictures.dedup();
    (value, pictures.len())
}

/// The load swatch shows what the brush holds: a clean brush the checkerboard alone, a colour that colour, a sampled
/// tip image that picture over the checkerboard.
#[trial]
fn the_load_swatch_shows_each_mixer_load() {
    let green = Srgba::rgb(0.0, 1.0, 0.0);
    let tip = SwatchImage::new(ColorImage::filled([64, 64], Color32::from_rgb(0, 0, 255)));
    let cases =
        [(MixerLoad::Clean, Some("Empty".to_owned()), 1), (MixerLoad::Color(green), Some(green.to_hex()), 0), (MixerLoad::Image(tip), None, 2)];
    for (load, value, pictures) in cases {
        let shown = load.clone();
        let (mut fixture, _) = harness(PaintTool::MixerBrush, EraserMode::Brush, move |v| v.mixer.current_load = shown);
        assert_eq!(load_swatch(&mut fixture), (value, pictures), "{load:?}");
    }
}

/// The bar's percent control named `label`, by its spin button node: the field keeps that node while the bar disables
/// it, so a trial reads the control and not its caption.
fn control(fixture: &Fixture, label: &str) -> Target {
    fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|field| fixture.tree().name_of(field.node) == Some(label))
        .unwrap_or_else(|| panic!("the bar shows the {label} field"))
}

/// Whether the bar's percent control named `label` paints digits inside its own bounds.
fn shows_digits(fixture: &Fixture, label: &str) -> bool {
    let field = control(fixture, label);
    fixture.texts().iter().any(|run| field.rect.intersects(run.rect) && run.text.chars().any(|c| c.is_ascii_digit()))
}

/// The number the bar's percent control named `label` reports to assistive technology, in shown percent; `None` when
/// the field has no number to read.
fn shown_number(fixture: &Fixture, label: &str) -> Option<f64> {
    fixture.tree().numeric_of(control(fixture, label).node).and_then(|numeric| numeric.value)
}

/// The middle of the bar's painted caption named `label`: the scrub handle a drag starts on.
fn handle_of(fixture: &Fixture, label: &str) -> Pos2 {
    let caption = fixture.texts().iter().find(|painted| painted.text == label).unwrap_or_else(|| panic!("the bar shows the {label} caption"));
    caption.rect.center()
}

/// Types `text` into the bar's number field named `label` and commits it with Enter; empty `text` clears the field.
/// The field is found by its spin button node where it has one, so a trial reaches the control and not its caption.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let spin = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| fixture.tree().name_of(field.node) == Some(label));
    let target = spin.or_else(|| fixture.by_label(label)).unwrap_or_else(|| panic!("the bar shows {label}"));
    let field = fixture.visible(&target).expect("the field is on screen");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    if text.is_empty() {
        fixture.key(Key::Backspace, Modifiers::NONE);
    }
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

/// What the bar adds while the pointer rests on the control named `label`, after the tooltip delay, as one line.
fn hover_texts(fixture: &mut Fixture, label: &str) -> String {
    let target = fixture.visible(&fixture.by_label(label).expect("the bar shows the control")).expect("the control is on screen");
    let before: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    fixture.frame(vec![moved(target.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let added: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text)).collect();
    added.join(" ")
}

/// The value the bar's values hold for the field named `label`, of the Brush bar's fields.
fn value_of(values: &PaintValues<u32>, label: &str) -> f64 {
    match label {
        "Opacity" => values.opacity,
        "Flow" => values.flow,
        "Smoothing" => values.smoothing.amount,
        other => panic!("{other} is not one of the fields this trial types into"),
    }
}

/// Measured on the reference application: the Mixer Brush's Load and Flow refuse a value below 1 % and keep the
/// nearest one, the clamp reported once with the range it belongs to; a 1 % entry itself commits without an alert.
#[trial]
fn a_mixer_load_or_flow_below_one_percent_keeps_one_percent_and_reports_the_clamp() {
    let cases: [(&str, &str, f64, f64, usize); 4] =
        [("Load", "0", 0.0, 0.01, 1), ("Flow", "0", 0.0, 0.01, 1), ("Load", "-8", -8.0, 0.01, 1), ("Load", "1", 1.0, 0.01, 0)];
    for (label, typed, typed_number, kept, alerts) in cases {
        let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| {
            v.mixer.load = 0.5;
            v.mixer.flow = 0.42;
        });
        page_to_end(&mut fixture);
        type_into(&mut fixture, label, typed);
        let host = host.borrow();
        let stored = if label == "Load" { host.values.mixer.load } else { host.values.mixer.flow };
        assert_eq!(stored, kept, "{label}: {typed} stores {kept}");
        assert_eq!(host.alerts.len(), alerts, "{label}: {typed} reports {alerts} alerts: {:?}", host.alerts);
        if let Some(alert) = host.alerts.first() {
            assert_eq!(alert.typed, typed_number, "{label}: the alert names what was typed");
            assert_eq!(alert.kept, 1.0, "{label}: the alert names the nearest value");
            assert_eq!(alert.range, 1.0..=100.0, "{label}: the field holds 1 to 100 %");
            assert!(alert.whole, "{label}: the field commits whole percents");
            assert_eq!(alert.unit_kind, Some(UnitKind::Percent), "{label}: the range is worded in percent");
        }
    }

    // A value above the range keeps the top end, with the same alert for the two fields.
    for label in ["Load", "Flow"] {
        let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| {
            v.mixer.load = 0.5;
            v.mixer.flow = 0.42;
        });
        page_to_end(&mut fixture);
        type_into(&mut fixture, label, "150");
        let host = host.borrow();
        let stored = if label == "Load" { host.values.mixer.load } else { host.values.mixer.flow };
        assert_eq!(stored, 1.0, "{label}: 150 stores 100 %");
        assert_eq!(host.alerts.len(), 1, "{label}: the clamp is reported once");
        assert_eq!(host.alerts[0].range, 1.0..=100.0, "{label}: the range ends at 100 %");
    }
}

/// Measured: Wet and Mix keep 0 as their own value with no alert, and only a value past 0 or past 100 reports the
/// clamp of a 0 to 100 % range.
#[trial]
fn the_mixer_wet_and_mix_fields_keep_zero_and_report_only_values_past_their_range() {
    for label in ["Wet", "Mix"] {
        for (typed, kept, alerts) in [("0", 0.0, 0), ("50", 0.5, 0), ("150", 1.0, 1), ("-5", 0.0, 1)] {
            let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| {
                v.mixer.wet = 0.2;
                v.mixer.mix = 0.5;
            });
            page_to_end(&mut fixture);
            type_into(&mut fixture, label, typed);
            let host = host.borrow();
            let stored = if label == "Wet" { host.values.mixer.wet } else { host.values.mixer.mix };
            assert_eq!(stored, kept, "{label}: {typed} stores {kept}");
            assert_eq!(host.alerts.len(), alerts, "{label}: {typed} reports {alerts} alerts: {:?}", host.alerts);
            if let Some(alert) = host.alerts.first() {
                assert_eq!(alert.range, 0.0..=100.0, "{label}: the field holds 0 to 100 %");
                assert_eq!(alert.kept, kept * 100.0, "{label}: the alert names the nearest value");
            }
        }
    }
}

/// Measured: while Wet is 0 the Mix field is greyed out and shows an empty field, and it comes back with the value it
/// kept once Wet is above 0 again.
#[trial]
fn the_mixer_mix_field_blanks_and_closes_while_wet_is_zero_and_reopens_with_its_value() {
    let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| {
        v.mixer.wet = 0.0;
        v.mixer.mix = 0.5;
    });
    page_to_end(&mut fixture);
    assert!(shows_digits(&fixture, "Wet"), "the trial reads a field that shows its number");
    assert!(fixture.tree().is_disabled_key(control(&fixture, "Mix").node), "Mix is greyed out while Wet is 0");
    assert!(!shows_digits(&fixture, "Mix"), "and shows an empty field");
    assert_eq!(shown_number(&fixture, "Mix"), None, "while closed the field reports no number to assistive technology");
    assert_eq!(fixture.tree().value_of(control(&fixture, "Mix").node), Some(""), "and its text value is empty");
    let held = host.borrow();
    assert_eq!(held.values.mixer.mix, 0.5, "the closed field keeps its value");
    assert!(held.edits.is_empty(), "showing a closed field edits nothing");
    drop(held);

    type_into(&mut fixture, "Wet", "40");
    assert!(!fixture.tree().is_disabled_key(control(&fixture, "Mix").node), "Mix opens again while Wet is above 0");
    assert!(shows_digits(&fixture, "Mix"), "and shows its number again");
    assert_eq!(shown_number(&fixture, "Mix"), Some(50.0), "and reads 50 % out again");
    let host = host.borrow();
    assert_eq!((host.values.mixer.wet, host.values.mixer.mix), (0.4, 0.5), "Wet took the typed value, Mix kept its own");
}

/// The caption handle is the other path a percent value moves by, and a closed field takes it not at all: a drag on
/// the Mixer Brush's Mix handle while Wet is 0 leaves the stored mix alone and reports nothing.
#[trial]
fn a_scrub_on_a_closed_mixer_fields_handle_scrubs_nothing() {
    let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| {
        v.mixer.wet = 0.0;
        v.mixer.mix = 0.5;
    });
    page_to_end(&mut fixture);
    fixture.drag_at(handle_of(&fixture, "Mix"), egui::Vec2::new(-120.0, 0.0)).settle();
    fixture.idle(3);
    let host = host.borrow();
    assert_eq!(host.values.mixer.mix, 0.5, "a drag on the closed Mix handle changes nothing");
    assert!(host.edits.is_empty(), "and asks for no edit: {} events", host.edits.len());
    assert!(host.alerts.is_empty(), "nor reports a range: {:?}", host.alerts);
}

/// And the same handle on an open field keeps the range: a Load handle dragged down from 5 % stops at 1 %. A scrub
/// stays inside the range without a range report, which only a typed entry past the end earns.
#[trial]
fn a_scrub_on_the_mixer_load_handle_stops_at_one_percent() {
    let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| v.mixer.load = 0.05);
    page_to_end(&mut fixture);
    assert_eq!(shown_number(&fixture, "Load"), Some(5.0), "the field starts at 5 %");
    fixture.drag_at(handle_of(&fixture, "Load"), egui::Vec2::new(-120.0, 0.0)).settle();
    fixture.idle(3);
    let host = host.borrow();
    assert_eq!(host.values.mixer.load, 0.01, "a scrub down past 1 % stops at 1 %");
    assert_eq!(shown_number(&fixture, "Load"), Some(1.0), "and the field reads 1 %");
    assert!(host.alerts.is_empty(), "a scrub is not a typed entry past the range: {:?}", host.alerts);
}

/// Measured: the five Mixer Brush controls carry these tooltips, as the accessible description of the control and as
/// the text hovering it shows.
#[trial]
fn the_mixer_bars_five_controls_carry_their_measured_tooltips() {
    let cases: [(&str, &str); 5] = [
        ("Wet", "Set the amount of paint picked up from the Canvas"),
        ("Load", "Set the amount of paint on the brush"),
        ("Mix", "Set the color mixing ratio for stroke"),
        ("Flow", "Set flow rate for stroke"),
        ("Sample All Layers", "Pick up wet paint from all layers"),
    ];
    for (label, tip) in cases {
        let (mut fixture, _) = harness(PaintTool::MixerBrush, EraserMode::Brush, |_| {});
        page_to_end(&mut fixture);
        let node = fixture.by_label(label).expect("the bar shows the control").node;
        assert_eq!(fixture.tree().description_of(node), Some(tip), "{label}: the tooltip is the control's description");
        let shown = hover_texts(&mut fixture, label);
        let one_line = shown.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(one_line.contains(tip), "{label}: resting the pointer shows {tip:?}, the bar shows {shown:?}");
    }
}

/// The bar's other tools keep the ranges and the plain fields they have: Smoothing takes 0 with no alert, Opacity and
/// Flow keep the 1 to 100 % they hold on every tool, each clamps past its ends with its own range, and none of them
/// takes a Mixer Brush tooltip.
#[trial]
fn the_other_bars_percent_fields_keep_their_ranges_and_carry_no_mixer_tooltip() {
    let fields = [
        (PaintTool::Brush, "Opacity", 1.0),
        (PaintTool::Brush, "Flow", 1.0),
        (PaintTool::Brush, "Smoothing", 0.0),
        (PaintTool::Pencil, "Opacity", 1.0),
    ];
    for (tool, label, low) in fields {
        for typed in ["0", "-5"] {
            let (mut fixture, host) = harness(tool, EraserMode::Brush, |_| {});
            page_to_end(&mut fixture);
            type_into(&mut fixture, label, typed);
            let host = host.borrow();
            let alerts = usize::from(typed.parse::<f64>().is_ok_and(|number| number < low));
            assert_eq!(value_of(&host.values, label), low / 100.0, "{tool:?} {label}: {typed} stores {low} %");
            assert_eq!(host.alerts.len(), alerts, "{tool:?} {label}: {typed} reports {alerts} alerts: {:?}", host.alerts);
            if let Some(alert) = host.alerts.first() {
                assert_eq!(alert.range, low..=100.0, "{tool:?} {label}: the field still holds {low} to 100 %");
            }
        }
    }

    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |_| {});
    page_to_end(&mut fixture);
    type_into(&mut fixture, "Opacity", "150");
    let host = host.borrow();
    assert_eq!(host.values.opacity, 1.0, "the Brush bar's Opacity still clamps at its top end");
    assert_eq!(host.alerts.len(), 1, "and reports the clamp once");
    assert_eq!(host.alerts[0].range, 1.0..=100.0, "the Brush bar's Opacity range starts at 1 %");
    drop(host);

    let (mut fixture, _) = harness(PaintTool::Brush, EraserMode::Brush, |_| {});
    page_to_end(&mut fixture);
    let shown = hover_texts(&mut fixture, "Flow");
    for tip in ["Set flow rate for stroke", "Set the amount of paint on the brush", "Set the color mixing ratio for stroke"] {
        assert!(!shown.contains(tip), "the Brush bar's Flow shows {tip:?}: {shown:?}");
    }
}

/// Escape in the open combinations list puts back the combination, Wet and Mix, and keeps the Load that the app set
/// meanwhile, also when the app turned the combination to Custom with it.
#[trial]
fn a_load_that_the_app_sets_while_the_combinations_are_open_stays() {
    for turns_custom in [false, true] {
        let (mut fixture, host) =
            harness(PaintTool::MixerBrush, EraserMode::Brush, |v| (v.mixer.wet, v.mixer.load, v.mixer.mix) = (0.71, 0.72, 0.73));
        let start = host.borrow().values.mixer.clone();
        let custom = MIXER_COMBINATIONS.iter().position(Option::is_none).expect("the Custom entry");
        assert_eq!(start.combination, custom);
        let lists = fixture.by_role(Role::COMBO_BOX);
        let list = lists.into_iter().find(|list| fixture.tree().name_of(list.node).is_some_and(|name| name.starts_with("Useful mixer")));
        let list = fixture.visible(&list.expect("the combinations list")).expect("the list is on screen");
        fixture.click(&list).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let picked = host.borrow().values.mixer.clone();
        assert_eq!(Some(Some((picked.wet, picked.load, picked.mix))), MIXER_COMBINATIONS.get(picked.combination).copied(), "the entry applies");
        host.borrow_mut().values.mixer.load = 0.33;
        if turns_custom {
            host.borrow_mut().values.mixer.combination = custom;
        }
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        let mut left = start;
        left.load = 0.33;
        assert_eq!(host.borrow().values.mixer, left, "the app turned the combination to Custom: {turns_custom}");
    }
}

/// A host that stored 0 in Load or Flow keeps seeing that 0 until it stores something else: the bar holds what the
/// user types and steps, it does not rewrite the values it was given. Guard test, passes before and after.
#[trial]
fn a_mixer_load_the_host_stored_below_the_range_is_shown_as_it_was_stored() {
    let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| {
        v.mixer.load = 0.0;
        v.mixer.flow = 0.0;
    });
    page_to_end(&mut fixture);
    fixture.idle(3);
    let host = host.borrow();
    assert_eq!((host.values.mixer.load, host.values.mixer.flow), (0.0, 0.0), "showing the bar keeps the stored values");
    assert!(host.edits.is_empty(), "and edits nothing: {} events", host.edits.len());
    assert!(host.alerts.is_empty(), "nor reports a range alert");
}

/// Types `text` into the field labelled `label` and stops there: no Enter, no focus loss, so nothing commits.
fn type_without_commit(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the bar shows {label}"));
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.settle();
}

/// Escape in a percent field, and its text deleted, give back exactly the fraction that the host stored: one below the
/// range of the field, and one that has no exact percent.
#[trial]
fn a_canceled_or_emptied_percent_gives_the_stored_fraction_back() {
    type Part = fn(&mut PaintValues<u32>) -> &mut f64;
    let fields: [(PaintTool, &str, f64, Part); 3] = [
        (PaintTool::MixerBrush, "Load", 0.0, |v| &mut v.mixer.load),
        (PaintTool::MixerBrush, "Flow", 0.0, |v| &mut v.mixer.flow),
        (PaintTool::Brush, "Opacity", 1.0 / 3.0, |v| &mut v.opacity),
    ];
    for (tool, label, stored, part) in fields {
        for end in [Key::Escape, Key::Enter] {
            let case = format!("{tool:?} {label}, {end:?}");
            let (mut fixture, host) = harness(tool, EraserMode::Brush, |v| *part(v) = stored);
            if tool == PaintTool::MixerBrush {
                page_to_end(&mut fixture);
            }
            let held = || *part(&mut host.borrow_mut().values);
            type_without_commit(&mut fixture, label, "50");
            assert_eq!(held(), 0.5, "{case}: the typed number applies");
            if end == Key::Enter {
                fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
                assert_eq!(held(), stored, "{case}: while the field is empty");
            }
            fixture.key(end, Modifiers::NONE).settle();
            assert_eq!(held(), stored, "{case}: after the edit");
        }
    }
}

/// Opacity and Flow hold 1 to 100 % on every tool that shows them (photocraft#16809): a typed 0 or -5 keeps 1 % and
/// 150 keeps 100 %, each reported once with a range that starts at 1 %. Smoothing still takes 0 with no alert.
#[trial]
fn opacity_and_flow_hold_one_to_a_hundred_percent_and_smoothing_still_takes_zero() {
    let fields = [
        (PaintTool::Brush, "Opacity"),
        (PaintTool::Brush, "Flow"),
        (PaintTool::Eraser, "Opacity"),
        (PaintTool::Eraser, "Flow"),
        (PaintTool::Pencil, "Opacity"),
    ];
    for (tool, label) in fields {
        for (typed, kept) in [("0", 0.01), ("-5", 0.01), ("150", 1.0)] {
            let (mut fixture, host) = harness(tool, EraserMode::Brush, |v| {
                v.opacity = 0.5;
                v.flow = 0.5;
            });
            type_into(&mut fixture, label, typed);
            let host = host.borrow();
            let value = if label == "Opacity" { host.values.opacity } else { host.values.flow };
            assert_eq!(value, kept, "{tool:?} {label}: {typed} keeps {kept}");
            assert_eq!(host.alerts.len(), 1, "{tool:?} {label}: {typed} is reported once: {:?}", host.alerts);
            assert_eq!(host.alerts[0].range, 1.0..=100.0, "{tool:?} {label}: the alert names 1 to 100 %");
        }
    }

    let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| v.smoothing.amount = 0.5);
    page_to_end(&mut fixture);
    type_into(&mut fixture, "Smoothing", "0");
    let host = host.borrow();
    assert_eq!(host.values.smoothing.amount, 0.0, "Smoothing takes 0");
    assert!(host.alerts.is_empty(), "and reports nothing: {:?}", host.alerts);
}

/// storytold/photocraft#28397: the Brush's Flow and Smoothing, emptied and committed, keep their value and report the
/// field's range once. Its Opacity and the other tools' fields keep their value and report nothing.
#[trial]
fn an_emptied_brush_flow_or_smoothing_keeps_its_value_and_reports_the_range() {
    let cases = [
        (PaintTool::Brush, "Flow", Some(1.0..=100.0)),
        (PaintTool::Brush, "Smoothing", Some(0.0..=100.0)),
        (PaintTool::Brush, "Opacity", None),
        (PaintTool::Eraser, "Flow", None),
        (PaintTool::Pencil, "Smoothing", None),
    ];
    for (tool, label, range) in cases {
        let (mut fixture, host) = harness(tool, EraserMode::Brush, |v| {
            v.opacity = 0.5;
            v.flow = 0.5;
            v.smoothing.amount = 0.5;
        });
        type_into(&mut fixture, label, "");
        let host = host.borrow();
        assert_eq!(value_of(&host.values, label), 0.5, "{tool:?} {label}: keeps its value");
        let reported: Vec<_> = host.alerts.iter().map(|alert| alert.range.clone()).collect();
        assert_eq!(reported, Vec::from_iter(range), "{tool:?} {label}: what it reports");
    }
}

/// storytold/photocraft#16807 and #16814: with `bar_fields` Opacity steps from 53 % by ten to 63 % on Shift+Up, takes
/// no step from Page Up, and a drag on the field leaves it; without, Shift+Up goes to the next multiple of ten.
#[trial]
fn bar_fields_step_from_the_value_and_scrub_only_by_the_label() {
    let shift_up = |bar_fields: bool, key: Key, modifiers: Modifiers| {
        let (mut fixture, host) = harness_with(PaintTool::Brush, EraserMode::Brush, bar_fields, |v| v.opacity = 0.53);
        let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
        fixture.click(&field).settle();
        fixture.key(key, modifiers).settle();
        let opacity = host.borrow().values.opacity;
        (opacity * 100.0).round()
    };
    assert_eq!(shift_up(true, Key::ArrowUp, Modifiers::SHIFT), 63.0, "bar fields: 53, Shift+Up");
    assert_eq!(shift_up(true, Key::PageUp, Modifiers::NONE), 53.0, "bar fields: Page Up steps nothing");
    assert_eq!(shift_up(false, Key::ArrowUp, Modifiers::SHIFT), 60.0, "plain fields: 53, Shift+Up");

    let (mut fixture, host) = harness_with(PaintTool::Brush, EraserMode::Brush, true, |v| v.opacity = 0.53);
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    fixture.drag_at(field.center(), egui::vec2(30.0, 0.0)).settle();
    assert_eq!(host.borrow().values.opacity, 0.53, "a drag on a bar field's body leaves the value");
}

#[trial]
fn brush_opacity_and_flow_keep_a_clicked_caret_and_select_on_double_click_or_tab() {
    use craft_ui::testing::access::focused_key;

    for label in ["Opacity", "Flow"] {
        let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| {
            v.opacity = 1.0;
            v.flow = 1.0;
        });
        let field = fixture.by_label(label).expect("the Brush bar has the named field");
        let text = fixture
            .texts()
            .iter()
            .find(|run| run.text.starts_with("100") && field.rect.contains(run.rect.center()))
            .expect("the field shows its initial number");
        let at = Pos2::new(text.rect.left() + text.rect.width() * 0.40, text.rect.center().y);
        fixture.click_at(at);
        assert_eq!(focused_key(fixture.tree()), field.node);
        let focused = fixture.focused().expect("the click focuses the field");
        let (anchor, focus) = fixture.tree().text_selection(focused).expect("the focused field exposes its caret");
        assert_eq!(anchor, focus, "a click places a caret in {label}");
        assert!(focus.1 > 0 && focus.1 < 3, "the caret is between the digits: {focus:?}");
        assert!(host.borrow().edits.is_empty(), "a click makes no edit");
        fixture.type_text("5");
        let want = format!("{}5{}", &"100"[..focus.1], &"100"[focus.1..]);
        assert!(fixture.tree().value_of(field.node).is_some_and(|value| value.starts_with(&want)));

        let (mut twice, _) = harness(PaintTool::Brush, EraserMode::Brush, |_| {});
        let field = twice.by_label(label).expect("the Brush bar has the named field");
        craft_ui::runtime::windows::WindowHost::of(twice.ctx()).inject_click(
            egui::ViewportId::ROOT,
            at,
            craft_behavior::PointerButton::Primary,
            2,
            craft_keymap::Mods::NONE,
            false,
        );
        twice.run_injected().idle(2);
        assert_eq!(focused_key(twice.tree()), field.node);
        let focused = twice.focused().expect("the double-click focuses the field");
        let (anchor, focus) = twice.tree().text_selection(focused).expect("a double-click exposes its selection");
        assert!(anchor.1.abs_diff(focus.1) >= 3, "double-click selects the number in {label}");
    }

    let (mut fixture, _) = harness(PaintTool::Brush, EraserMode::Brush, |_| {});
    let opacity = fixture.by_label("Opacity").expect("the Opacity field");
    let flow = fixture.by_label("Flow").expect("the Flow field");
    fixture.click(&opacity);
    for _ in 0..4 {
        fixture.key(Key::Tab, Modifiers::NONE);
        if focused_key(fixture.tree()) == flow.node {
            break;
        }
    }
    assert_eq!(focused_key(fixture.tree()), flow.node, "Tab reaches Flow");
    let focused = fixture.focused().expect("Tab focuses Flow");
    let (anchor, focus) = fixture.tree().text_selection(focused).expect("Tab brings a selection to Flow");
    assert!(anchor.1.abs_diff(focus.1) >= 3, "Tab still selects the number");
}

/// The Eraser's bar has the brush tip's Angle between the smoothing gear and Erase to History (photocraft#25423), read
/// as the Brush's: a value past the range keeps the closest end, a fraction its whole part. The Pencil eraser keeps the
/// field open; the Block eraser, which has no brush tip, closes and empties it and keeps the stored angle.
#[trial]
fn the_eraser_has_an_angle_field_before_erase_to_history() {
    let (fixture, _) = harness(PaintTool::Eraser, EraserMode::Brush, |_| {});
    let left = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the Eraser's bar shows {label}")).rect.left();
    let order = ["Smoothing options", "Angle", "Erase to History", "Pressure controls size"].map(left);
    assert!(order.is_sorted(), "the gear, the Angle, Erase to History, then Pressure for Size: {order:?}");

    for mode in [EraserMode::Brush, EraserMode::Pencil] {
        for (typed, kept, alerts, invalid) in [("400".to_owned(), 180.0, 1, 0), ("-45".to_owned(), -45.0, 0, 0), (host_local("45.5"), 45.0, 0, 1)] {
            let (mut fixture, host) = harness(PaintTool::Eraser, mode, |v| v.angle = 30.0);
            page_to_end(&mut fixture);
            type_into(&mut fixture, "Angle", &typed);
            let host = host.borrow();
            assert_eq!(host.values.angle, kept, "{mode:?}: {typed} keeps {kept}");
            assert_eq!((host.alerts.len(), host.invalid.len()), (alerts, invalid), "{mode:?}: {typed}");
        }
    }

    let (mut fixture, host) = harness(PaintTool::Eraser, EraserMode::Block, |v| v.angle = 30.0);
    page_to_end(&mut fixture);
    assert!(disabled(&fixture, "Angle"), "the Block eraser closes the Angle");
    // Painted text outside the clip is dropped, so the field has to be in view for the empty check to mean anything.
    let angle = control(&fixture, "Angle");
    assert_eq!(fixture.visible(&angle).map(|seen| seen.rect), Some(angle.rect), "the Angle is wholly in view");
    assert!(!shows_digits(&fixture, "Angle"), "and shows no number");
    let host = host.borrow();
    assert!(host.values.angle == 30.0 && host.edits.is_empty(), "the stored angle stays");
}

/// The Angle's glyph occupies the leading scrub handle for the Brush and Pencil (photocraft#21520).
#[trial]
fn the_brush_and_pencil_scrub_the_angle_from_its_inside_glyph() {
    for tool in [PaintTool::Brush, PaintTool::Pencil] {
        let (mut fixture, host) = harness(tool, EraserMode::Brush, |values| values.angle = 30.0);
        page_to_end(&mut fixture);
        let number = fixture.by_label("Angle").expect("the options bar names the Angle field");
        let glyph = part_rect_of_node(fixture.ctx(), number.node.into(), InsideLabel::PART).expect("the Angle has a sensed inside glyph");
        assert!(glyph.center().x < number.center().x, "the scrub handle is before the value");
        fixture.drag_at(glyph.center(), egui::vec2(24.0, 0.0));
        fixture.idle(2);
        assert!(host.borrow().values.angle > 30.0, "dragging the glyph raises the angle");
    }
}

/// The Pencil's bar has the smoothing gear after Smoothing, its options waiting for an amount as on the Brush, and the
/// brush tip's Angle after it (photocraft#11963, photocraft#11964): whole degrees from -180 to 180, a typed value past
/// them kept at the closest end and reported once. The edit's `before` keeps the host's own angle, a fraction too, so
/// an undo restores it.
#[trial]
fn the_pencil_has_the_smoothing_options_and_an_angle_field() {
    for (amount, expect_disabled) in [(0.0, true), (0.1, false)] {
        let (mut fixture, _) = harness(PaintTool::Pencil, EraserMode::Brush, |v| v.smoothing.amount = amount);
        page_to_end(&mut fixture);
        let gear = fixture.by_label("Smoothing options").expect("the Pencil's bar shows the smoothing gear");
        fixture.click(&gear);
        fixture.idle(3);
        assert_eq!(disabled(&fixture, "Pulled String Mode"), expect_disabled, "amount {amount}");
    }

    for (typed, kept, alerts) in [("400", 180.0, 1), ("-200", -180.0, 1), ("-45", -45.0, 0)] {
        let (mut fixture, host) = harness(PaintTool::Pencil, EraserMode::Brush, |v| v.angle = 30.4);
        page_to_end(&mut fixture);
        type_into(&mut fixture, "Angle", typed);
        let host = host.borrow();
        assert_eq!(host.values.angle, kept, "{typed} keeps {kept}");
        assert_eq!(host.alerts.len(), alerts, "{typed}: {:?}", host.alerts);
        if let Some(alert) = host.alerts.first() {
            assert_eq!(alert.range, -180.0..=180.0, "the alert names -180 to 180");
        }
        assert!(!host.edits.is_empty(), "{typed} is an edit");
        for edit in &host.edits {
            let before = match edit {
                EditEvent::Begin { before, .. } | EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => Some(before),
                _ => None,
            };
            if let Some(Mixed::Same(before)) = before {
                assert_eq!(before.angle, 30.4, "{typed}: the edit's before keeps the host's angle");
            }
        }
    }
}

/// What the Brush's Angle tests read: the values and the alerts of each kind the passes reported.
struct AngleHost {
    values: PaintValues<u32>,
    /// The range alerts.
    alerts: Vec<RangeAlert>,
    /// The invalid-entry alerts.
    invalid: Vec<RangeAlert>,
}

/// The Brush's bar with the angle at `start`.
fn angle_harness(start: f64) -> (Fixture, Rc<RefCell<AngleHost>>) {
    let mut values = PaintValues::new(0u32);
    values.angle = start;
    let host = Rc::new(RefCell::new(AngleHost { values, alerts: Vec::new(), invalid: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let AngleHost { values, alerts, invalid } = &mut *host;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let out = PaintBar::new(PaintTool::Brush, &mut *values).show(ui);
            alerts.extend(out.out_of_range);
            invalid.extend(out.invalid_entry);
        });
    });
    fixture.host(english_host());
    fixture.in_room(Room::Window).settle();
    (fixture, host)
}

/// The Brush's bar has the Angle between the smoothing gear and Pressure for Size (photocraft#11811). It takes whole
/// degrees (photocraft#17613): a number past -180 to 180 is kept at the closest end with the range alert, as empty text
/// is with the angle unchanged; a fraction keeps its whole part and text that is no number keeps the angle, each with
/// the invalid-entry alert. A number in range has no alert.
#[trial]
fn the_brush_has_an_angle_field_that_takes_whole_degrees() {
    let (mut fixture, _) = harness(PaintTool::Brush, EraserMode::Brush, |_| {});
    page_to_end(&mut fixture);
    let left = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the Brush's bar shows {label}")).rect.left();
    let (gear, angle, pressure) = (left("Smoothing options"), left("Angle"), left("Pressure controls size"));
    assert!(gear < angle && angle < pressure, "the smoothing gear, the Angle, then Pressure for Size: {gear} {angle} {pressure}");

    let (mut fixture, host) = angle_harness(30.0);
    page_to_end(&mut fixture);
    type_into(&mut fixture, "Angle", "400");
    let past = host.borrow().alerts.first().cloned().expect("400 has the range alert");

    // (start, typed, kept, range alerts, invalid-entry alerts)
    let cases: [(f64, String, f64, usize, usize); 9] = [
        (0.0, "400".into(), 180.0, 1, 0),
        (0.0, "-200".into(), -180.0, 1, 0),
        (12.0, String::new(), 12.0, 1, 0),
        (12.0, "abc".into(), 12.0, 0, 1),
        (12.0, "a3b".into(), 12.0, 0, 1),
        (45.0, "45.5".to_owned(), 45.0, 0, 1),
        (45.0, "12.5".to_owned(), 12.0, 0, 1),
        (45.0, "-12.5".to_owned(), -12.0, 0, 1),
        (-180.0, "90".into(), 90.0, 0, 0),
    ];
    for (start, typed, kept, alerts, invalid) in cases {
        let (mut fixture, host) = angle_harness(start);
        page_to_end(&mut fixture);
        type_into(&mut fixture, "Angle", &typed);
        fixture.idle(3);
        let host = host.borrow();
        assert_eq!(host.values.angle, kept, "{typed:?} from {start} keeps {kept}");
        assert_eq!((host.alerts.len(), host.invalid.len()), (alerts, invalid), "{typed:?}: {:?} {:?}", host.alerts, host.invalid);
        for alert in host.alerts.iter().chain(&host.invalid) {
            assert_eq!(
                (&alert.range, alert.whole, alert.unit_kind, &alert.decimals),
                (&past.range, past.whole, past.unit_kind, &past.decimals),
                "{typed:?}: worded as the field words its range"
            );
        }
    }
}

/// Text the Brush's Angle does not take ends its edit once: Enter lets the field go and shows the last valid angle
/// again, so leaving it after reports nothing more; leaving it after a number typed before keeps, and reports, the
/// angle the edit started from.
#[trial]
fn the_brushs_angle_reports_text_it_does_not_take_once_with_the_angle_it_keeps() {
    let (mut fixture, host) = angle_harness(12.0);
    page_to_end(&mut fixture);
    type_into(&mut fixture, "Angle", "abc");
    let angle = fixture.by_label("Angle").expect("the Brush's bar shows the Angle");
    let shown = fixture.tree().value_of(angle.node).map(str::to_owned);
    assert!(shown.as_deref().is_some_and(|text| text.contains("12") && !text.contains("abc")), "Enter shows 12 again: {shown:?}");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().invalid.len(), 1, "leaving after Enter reports nothing more: {:?}", host.borrow().invalid);

    for end in [Key::Tab, Key::Enter] {
        let (mut fixture, host) = angle_harness(30.0);
        page_to_end(&mut fixture);
        let field = fixture.by_label("Angle").expect("the Brush's bar shows the Angle");
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text("90");
        fixture.settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text("abc");
        fixture.settle();
        fixture.key(end, Modifiers::NONE);
        fixture.idle(3);
        let host = host.borrow();
        assert_eq!(host.values.angle, 30.0, "{end:?} keeps the angle the edit started from");
        let kept: Vec<f64> = host.invalid.iter().map(|alert| alert.kept).collect();
        assert_eq!(kept, [30.0], "{end:?}: reported once, with the angle kept");
    }
}

#[trial]
fn absolute_plus_in_opacity_is_opt_in_and_does_not_change_flow() {
    for absolute in [false, true] {
        let mut values = PaintValues::new(0u32);
        values.opacity = 0.5;
        values.flow = 0.5;
        let model = Rc::new(RefCell::new(values));
        let shown = Rc::clone(&model);
        let mut fixture = Fixture::new(move |ui| {
            PaintBar::new(PaintTool::Brush, &mut shown.borrow_mut()).opacity_leading_plus_absolute(absolute).show(ui);
        });
        fixture.in_room(Room::Window).settle();
        type_into(&mut fixture, "Opacity", "+4");
        assert!((model.borrow().opacity - if absolute { 0.04 } else { 0.54 }).abs() < 1e-9);
        type_into(&mut fixture, "Flow", "+4");
        assert!((model.borrow().flow - 0.54).abs() < 1e-9, "unmeasured Flow still adds to its start value");
    }
}

/// The bar of `tool` over `opacity`, with Opacity, Flow and Smoothing taking only digits, `-`, `%`, the locale's decimal
/// separator and the arithmetic signs as typed when `whole` is set.
fn whole_typing_harness(tool: PaintTool, whole: bool, opacity: f64) -> (Fixture, Rc<RefCell<Host>>) {
    let mut values = PaintValues::new(0u32);
    values.opacity = opacity;
    values.flow = opacity;
    let host = Rc::new(RefCell::new(Host {
        values,
        eraser: EraserMode::Brush,
        edits: Vec::new(),
        cleans: 0,
        alerts: Vec::new(),
        history_enabled: true,
        history_keeps_check: false,
        live: Vec::new(),
        invalid: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { values, alerts, .. } = &mut *host;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let out = PaintBar::new(tool, &mut *values).whole_percent_typing(whole).show(ui);
            alerts.extend(out.out_of_range);
        });
    });
    fixture.host(english_host());
    fixture.in_room(Room::Window).settle();
    (fixture, host)
}

/// Whole-percent typing keeps the locale's own decimal separator and drops the other one (photocraft#28391): the own
/// one rounds to a whole percent (5.5 to 6), the other never reaches the text (55), both without an alert.
#[trial]
fn whole_percent_typing_drops_only_the_separator_the_locale_does_not_use() {
    for (region, own, other) in [("en", "5.5", "5,5"), ("de", "5,5", "5.5")] {
        for label in ["Opacity", "Flow"] {
            for (typed, kept) in [(own, 0.06), (other, 0.55)] {
                let (mut fixture, host) = whole_typing_harness(PaintTool::Brush, true, 0.5);
                fixture.host(region_host(region));
                fixture.settle();
                type_into(&mut fixture, label, typed);
                let host = host.borrow();
                let value = if label == "Opacity" { host.values.opacity } else { host.values.flow };
                assert!((value - kept).abs() < 1e-9, "{label} {typed}, region {region}: {value} != {kept}");
                assert!(host.alerts.is_empty(), "{label} {typed}, region {region}: no alert");
            }
        }
    }
}

/// Whole-percent typing drops letters, not arithmetic (photocraft#28392): the operators and brackets reach Opacity, Flow
/// and Smoothing and their result is the value, and a leading `+` is a sign, not a step from the old value.
#[trial]
fn whole_percent_typing_keeps_typed_arithmetic() {
    for label in ["Opacity", "Flow", "Smoothing"] {
        for (typed, kept) in [("50/2", 0.25), ("50+10", 0.6), ("30*2", 0.6), ("10-5", 0.05), ("(20)", 0.2), ("+5", 0.05)] {
            let mut values = PaintValues::new(0u32);
            (values.opacity, values.flow, values.smoothing.amount) = (0.5, 0.5, 0.5);
            let model = Rc::new(RefCell::new(values));
            let shown = Rc::clone(&model);
            let mut fixture = Fixture::new(move |ui| {
                Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                    PaintBar::new(PaintTool::Brush, &mut shown.borrow_mut()).whole_percent_typing(true).opacity_leading_plus_absolute(true).show(ui);
                });
            });
            fixture.in_room(Room::Window).settle();
            if label == "Smoothing" {
                page_to_end(&mut fixture);
            }
            type_into(&mut fixture, label, typed);
            let model = model.borrow();
            let value = match label {
                "Opacity" => model.opacity,
                "Flow" => model.flow,
                _ => model.smoothing.amount,
            };
            assert!((value - kept).abs() < 1e-9, "{label} {typed}: {value} != {kept}");
        }
    }
}

/// With whole-percent typing on (photocraft#17610), a letter or the separator the locale does not use typed into Opacity
/// or Flow never reaches the field, while digits, `-` and `%` still go in: "a7b" commits 7 and "5,5" commits 55; the
/// bar without it reads the letters otherwise; "-1.5%" reads below the range and reports the range alert, and "abc" leaves
/// the text and the value as they were with no alert. A rejected key leaves focus free to move on with Tab.
#[trial]
fn whole_percent_typing_drops_letters_and_the_other_separator_from_opacity_and_flow() {
    let typed_value = |label: &str, whole: bool, start: f64, typed: &str| {
        let (mut fixture, host) = whole_typing_harness(PaintTool::Brush, whole, start);
        type_into(&mut fixture, label, typed);
        let host = host.borrow();
        let value = if label == "Opacity" { host.values.opacity } else { host.values.flow };
        (value, host.alerts.len())
    };
    for label in ["Opacity", "Flow"] {
        for (start, typed, kept, alerts, filter_matters) in
            [(0.01, "a7b", 0.07, 0, true), (0.07, "5,5", 0.55, 0, true), (1.0, "-1.5%", 0.01, 1, false), (0.42, "abc", 0.42, 0, false)]
        {
            let (value, reported) = typed_value(label, true, start, typed);
            assert!((value - kept).abs() < 1e-9, "{label} {typed}: {value} != {kept}");
            assert_eq!(reported, alerts, "{label} {typed}: alerts");
            if filter_matters {
                let (unfiltered, _) = typed_value(label, false, start, typed);
                assert!((unfiltered - kept).abs() > 1e-9, "{label} {typed}: the bar without the filter reads it otherwise");
            }
        }
    }

    let (mut fixture, _) = whole_typing_harness(PaintTool::Brush, true, 0.42);
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("x,");
    fixture.settle();
    let typing = fixture.focused();
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    assert!(fixture.tree().value_of(field.node).is_some_and(|text| text.contains("42")), "rejected keys leave the text");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert_ne!(fixture.focused(), typing, "Tab still leaves the field");
}

/// Whole-percent typing filters Smoothing as it does Opacity and Flow (photocraft#28392): letters and the separator the
/// locale does not use never reach it, and its range still starts at 0 %. The Mixer Brush's Smoothing takes any text.
#[trial]
fn whole_percent_typing_filters_smoothing_but_not_the_mixer_brushs() {
    let typed_value = |tool: PaintTool, whole: bool, comma: bool, typed: &str| {
        let (mut fixture, host) = whole_typing_harness(tool, whole, 0.5);
        host.borrow_mut().values.smoothing.amount = 0.5;
        fixture.host(region_host(if comma { "de" } else { "en" }));
        fixture.settle();
        page_to_end(&mut fixture);
        type_into(&mut fixture, "Smoothing", typed);
        let host = host.borrow();
        (host.values.smoothing.amount, host.alerts.len())
    };
    for (comma, own, other, below) in [(false, "5.5", "5,5", "-1.5%"), (true, "5,5", "5.5", "-1,5%")] {
        for (typed, kept, alerts) in [("a3", 0.03, 0), (own, 0.06, 0), (other, 0.55, 0), ("abc", 0.5, 0), (below, 0.0, 1)] {
            let (value, reported) = typed_value(PaintTool::Brush, true, comma, typed);
            assert!((value - kept).abs() < 1e-9, "{typed}, decimal comma {comma}: {value} != {kept}");
            assert_eq!(reported, alerts, "{typed}, decimal comma {comma}: alerts");
        }
    }
    let mixer = |whole| typed_value(PaintTool::MixerBrush, whole, false, "a3");
    assert_eq!(mixer(true), mixer(false), "the Mixer Brush's Smoothing reads letters as without the filter");
    assert!((mixer(true).0 - 0.03).abs() > 1e-9, "the letter reaches the Mixer Brush's Smoothing");
}

/// Whole-percent typing filters only typed keys (photocraft#17610 measured typing alone): a pasted or composed "5,5"
/// (the separator the English host does not use) in Opacity or Flow, over 42 %, reads as the bar without the filter
/// reads it, never as 55, which the typed-key rule would make of it.
#[trial]
fn whole_percent_typing_leaves_pasted_and_composed_text_whole() {
    const START: f64 = 0.42;
    let entered = |label: &str, whole: bool, events: &dyn Fn() -> Vec<Vec<Event>>| {
        let (mut fixture, host) = whole_typing_harness(PaintTool::Brush, whole, START);
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the bar shows {label}"));
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND);
        for frame in events() {
            fixture.frame(frame);
        }
        fixture.settle();
        // The draft before the commit: it must hold the text, so a path that discards the input cannot pass by
        // leaving the starting value.
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the bar shows {label}"));
        let draft = fixture.tree().value_of(field.node).map(|text| text.to_string()).unwrap_or_default();
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.settle();
        let host = host.borrow();
        (if label == "Opacity" { host.values.opacity } else { host.values.flow }, draft)
    };
    let paste_of = |text: &'static str| move || vec![vec![Event::Paste(text.to_owned())]];
    let compose_of = |text: &'static str| {
        move || {
            vec![
                vec![Event::Ime(ImeEvent::Preedit { text: text.to_owned(), active_range_chars: None })],
                vec![Event::Ime(ImeEvent::Commit(text.to_owned()))],
            ]
        }
    };
    let paste = paste_of("5,5");
    let compose = compose_of("5,5");
    for label in ["Opacity", "Flow"] {
        for (how, events) in [("paste", &paste as &dyn Fn() -> Vec<Vec<Event>>), ("composition", &compose)] {
            let (filtered, draft) = entered(label, true, events);
            let (unfiltered, _) = entered(label, false, events);
            assert!(draft.contains("5,5"), "{label} {how} of 5,5 never reached the field: {draft:?}");
            assert!((filtered - 0.55).abs() > 1e-9, "{label} {how} of 5,5 was filtered as typed keys: {filtered}");
            assert!((filtered - unfiltered).abs() < 1e-9, "{label} {how}: {filtered} != {unfiltered} without the filter");
        }
        // A valid "5.5" must reach the field and change the committed value, so the cases above cannot pass on a
        // path that discards everything.
        let paste_valid = paste_of("5.5");
        let compose_valid = compose_of("5.5");
        for (how, events) in [("paste", &paste_valid as &dyn Fn() -> Vec<Vec<Event>>), ("composition", &compose_valid)] {
            let (filtered, draft) = entered(label, true, events);
            let (unfiltered, _) = entered(label, false, events);
            assert!(draft.contains("5.5"), "{label} {how} of 5.5 never reached the field: {draft:?}");
            assert!((filtered - START).abs() > 1e-9, "{label} {how} of 5.5 left the value at {START}: {filtered}");
            assert!((filtered - unfiltered).abs() < 1e-9, "{label} {how} of 5.5: {filtered} != {unfiltered} without the filter");
        }
        // A host may deliver a composition's text as a typed text in the pass the composition ends (the web host can):
        // that text keeps its separator too and never reads as 55.
        let at_once = || {
            vec![vec![
                Event::Ime(ImeEvent::Preedit { text: "5,5".to_owned(), active_range_chars: None }),
                Event::Text("5,5".to_owned()),
                Event::Ime(ImeEvent::Commit("5,5".to_owned())),
            ]]
        };
        let (filtered, draft) = entered(label, true, &at_once);
        let (unfiltered, _) = entered(label, false, &at_once);
        assert!(draft.contains("5,5"), "{label} one-pass composition of 5,5 never reached the field: {draft:?}");
        assert!((filtered - 0.55).abs() > 1e-9, "{label} one-pass composition of 5,5 never reads as 55: {filtered}");
        assert!((filtered - unfiltered).abs() < 1e-9, "{label} one-pass composition: {filtered} != {unfiltered} without the filter");
        // The same with an empty end, so the typed text is the composition's only payload.
        let text_only = || {
            vec![vec![
                Event::Ime(ImeEvent::Preedit { text: "5,5".to_owned(), active_range_chars: None }),
                Event::Text("5,5".to_owned()),
                Event::Ime(ImeEvent::Commit(String::new())),
            ]]
        };
        let (filtered, draft) = entered(label, true, &text_only);
        let (unfiltered, _) = entered(label, false, &text_only);
        assert!(draft.contains("5,5"), "{label} composed text alone never reached the field: {draft:?}");
        assert!((filtered - 0.55).abs() > 1e-9, "{label} composed text alone was filtered as typed keys: {filtered}");
        assert!((filtered - unfiltered).abs() < 1e-9, "{label} composed text alone: {filtered} != {unfiltered} without the filter");
    }
}

/// Letters typed into a whole-percent Opacity go without an alert (photocraft#17610): the pass is not refused, so the
/// app plays nothing, and the value stays.
#[trial]
fn whole_percent_typing_drops_letters_without_an_alert() {
    use craft_ui::runtime::frame;
    let (mut fixture, host) = whole_typing_harness(PaintTool::Brush, true, 0.42);
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.settle();
    let _ = frame::take_output(fixture.ctx());
    fixture.type_text("abc");
    fixture.settle();
    assert!(!frame::take_output(fixture.ctx()).refused, "the dropped letters refuse nothing, so no alert plays");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!((host.borrow().values.opacity - 0.42).abs() < 1e-9, "the value stays");
    assert!(host.borrow().alerts.is_empty(), "and no range alert");
}

/// An IME deletion alone is no composition (a mobile keyboard's backspace can arrive as one): typing that shares its
/// pass is still filtered, so "a5" typed after "55" in the same pass drops the letter and reads 555, which the
/// field holds at 100 %.
#[trial]
fn whole_percent_typing_filters_text_typed_beside_an_ime_deletion() {
    let (mut fixture, host) = whole_typing_harness(PaintTool::Brush, true, 0.42);
    let field = fixture.by_label("Opacity").expect("the bar shows Opacity");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("55");
    fixture.settle();
    fixture.frame(vec![Event::Ime(ImeEvent::DeleteSurrounding { before_chars: 0, after_chars: 0 }), Event::Text("a5".to_owned())]);
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    let opacity = host.borrow().values.opacity;
    assert!((opacity - 1.0).abs() < 1e-9, "the letter typed beside a deletion is dropped (555 holds at 100 %): {opacity}");
}

/// The Opacity field takes the document key the host gives it (photocraft#17611): asking for the keyboard there
/// focuses it with its whole value selected, so typed digits replace the value rather than add to it.
#[trial]
fn a_focus_request_on_the_opacity_key_selects_the_whole_value() {
    use craft_behavior::DocKey;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::access::{focused_key, name};
    const OPACITY: DocKey = DocKey::new("test.paint-bar-opacity");
    let mut values = PaintValues::new(0u32);
    values.opacity = 0.5;
    let model = Rc::new(RefCell::new(values));
    let shown = Rc::clone(&model);
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let _ = PaintBar::new(PaintTool::Brush, &mut shown.borrow_mut()).opacity_key(OPACITY).show(ui);
        });
    });
    fixture.in_room(Room::Window).settle();
    let focused = |fixture: &Fixture| name(fixture.tree(), focused_key(fixture.tree())).map(str::to_owned);
    assert_ne!(focused(&fixture).as_deref(), Some("Opacity"), "nothing has the keyboard yet");
    request(fixture.ctx(), FocusTarget::Doc(OPACITY));
    fixture.settle();
    assert_eq!(focused(&fixture).as_deref(), Some("Opacity"), "the request focused Opacity");
    fixture.type_text("37");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    let opacity = model.borrow().opacity;
    assert!((opacity - 0.37).abs() < 1e-9, "the typed digits replaced the selected value: {opacity}");
}

/// The ▾ of the percent field labelled `label`: the field's Slider button, inside the field's bounds.
fn slider_chevron(fixture: &Fixture, label: &str) -> Option<craft_ui::testing::Target> {
    use craft_ui::contract::Role;
    use craft_ui::testing::access::name;
    let field = fixture.by_label(label)?;
    fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|button| name(fixture.tree(), button.node) == Some("Slider") && field.rect.contains(button.rect.center()))
}

/// Every percent field of the shared paint bar has the ▾ that opens a slider over its range (photocraft#16810):
/// Opacity, Flow and Smoothing, and the Mixer Brush's Wet, Load, Mix and Flow.
#[trial]
fn every_percent_field_has_a_slider_chevron() {
    let fields = [
        (PaintTool::Brush, &["Opacity", "Flow", "Smoothing"][..]),
        (PaintTool::Pencil, &["Opacity", "Smoothing"][..]),
        (PaintTool::Eraser, &["Opacity", "Flow", "Smoothing"][..]),
        (PaintTool::MixerBrush, &["Wet", "Load", "Mix", "Flow"][..]),
    ];
    for (tool, labels) in fields {
        let (mut fixture, _) = harness(tool, EraserMode::Brush, |_| {});
        for label in labels {
            if fixture.by_label(label).is_some_and(|field| fixture.visible(&field).is_none_or(|seen| seen.rect.width() <= 0.0)) {
                page_to_end(&mut fixture);
            }
            assert!(slider_chevron(&fixture, label).is_some(), "{tool:?} {label} has a slider chevron");
        }
    }
}

/// The Opacity slider: a click on its track sets that value and leaves it open, Escape closes it and puts back the
/// value from before it opened, and Enter closes it and keeps the value (photocraft#16810).
#[trial]
fn the_opacity_slider_sets_on_a_track_click_and_escape_restores_the_value_before_it_opened() {
    use craft_ui::contract::Role;
    for (close, kept) in [(Key::Escape, false), (Key::Enter, true)] {
        let (mut fixture, host) = harness(PaintTool::Brush, EraserMode::Brush, |v| v.opacity = 0.5);
        let chevron = slider_chevron(&fixture, "Opacity").expect("Opacity has a slider chevron");
        fixture.click(&chevron).settle();
        let track = fixture.by_role(Role::SLIDER).into_iter().next().expect("the chevron opened the slider");
        fixture.click_at(Pos2::new(track.rect.left() + track.rect.width() * 0.9, track.rect.center().y)).settle();
        let set = host.borrow().values.opacity;
        assert!(set > 0.5, "the track click raised Opacity: {set}");
        assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the slider stays open after a track click");
        fixture.key(close, Modifiers::NONE);
        fixture.settle();
        assert!(fixture.by_role(Role::SLIDER).is_empty(), "{close:?} closes the slider");
        let after = host.borrow().values.opacity;
        if kept {
            assert_eq!(after, set, "Enter keeps the slider's value");
        } else {
            assert_eq!(after, 0.5, "Escape puts back the value from before the slider opened");
        }
    }
}

/// Measured on the reference application (photocraft#11948): after Flow the Mixer Brush bar has Airbrush, Smoothing, the
/// smoothing gear and the Angle, then Sample All Layers, and Pressure for Size closes the bar.
#[trial]
fn the_mixer_bar_has_airbrush_smoothing_angle_and_pressure_for_size_in_the_measured_order() {
    let (mut fixture, _) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| v.smoothing.amount = 0.1);
    page_to_end(&mut fixture);
    let order = ["Flow", "Build-up", "Smoothing", "Smoothing options", "Angle", "Sample All Layers", "Pressure controls size"];
    let lefts: Vec<f32> =
        order.iter().map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("the Mixer Brush bar shows {label}")).rect.left()).collect();
    for (pair, left) in order.windows(2).zip(lefts.windows(2)) {
        assert!(left[0] < left[1], "{} comes before {}: {lefts:?}", pair[0], pair[1]);
    }
}

/// Measured: the four controls carry these tooltips on the Mixer Brush bar, the Angle the one it has on the Brush's.
#[trial]
fn the_mixer_bars_brush_controls_carry_their_measured_tooltips() {
    let cases: [(&str, &str); 5] = [
        ("Build-up", "Enable airbrush-style build-up effects"),
        ("Smoothing", "Set smoothing for stroke\nUse higher values to reduce the shakiness of brush strokes"),
        ("Smoothing options", "Set additional smoothing options"),
        ("Angle", "Set the brush angle"),
        ("Pressure controls size", "Always use Pressure for Size. When off, Brush Preset controls pressure"),
    ];
    let (mut fixture, _) = harness(PaintTool::MixerBrush, EraserMode::Brush, |_| {});
    page_to_end(&mut fixture);
    for (label, tip) in cases {
        let node = fixture.by_label(label).unwrap_or_else(|| panic!("the Mixer Brush bar shows {label}")).node;
        assert_eq!(fixture.tree().description_of(node), Some(tip), "{label}: the tooltip is the control's description");
    }
}

/// The two toggles edit the brush's own build-up and pressure-for-size flags, one `Set` a click, and the gear opens the
/// four smoothing options.
#[trial]
fn the_mixer_bars_toggles_and_smoothing_gear_edit_the_brush() {
    for (label, before) in [("Build-up", false), ("Pressure controls size", false), ("Pressure controls size", true)] {
        let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| {
            v.build_up = false;
            v.pressure_size = before;
        });
        page_to_end(&mut fixture);
        let toggle = fixture.by_label(label).expect("the Mixer Brush bar shows the toggle");
        fixture.click(&toggle);
        fixture.idle(3);
        let host = host.borrow();
        let now = if label == "Build-up" { host.values.build_up } else { host.values.pressure_size };
        assert_eq!(now, !before, "{label}: a click flips it");
        assert!(matches!(host.edits.as_slice(), [EditEvent::Set { .. }]), "{label}: one Set: {} events", host.edits.len());
    }

    let (mut fixture, _) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| v.smoothing.amount = 0.1);
    page_to_end(&mut fixture);
    let gear = fixture.by_label("Smoothing options").expect("the Mixer Brush bar shows the smoothing gear");
    fixture.click(&gear);
    fixture.idle(3);
    for label in ["Pulled String Mode", "Stroke Catch-up", "Catch-up on Stroke End", "Adjust for Zoom"] {
        assert!(!disabled(&fixture, label), "the gear opens {label}");
    }
}

/// Measured: Smoothing holds 0 to 100 % (150 keeps 100, -3 keeps 0, each reported; 0 is taken as typed), and the Angle
/// holds whole degrees from -180 to 180 as the Brush's does: 400 and -200 keep the closest end with the range alert,
/// 45.5 keeps 45 and "abc" keeps the angle, each with the invalid-entry alert.
#[trial]
fn the_mixer_bars_smoothing_and_angle_keep_their_measured_ranges() {
    for (typed, kept, alerts) in [("150", 1.0, 1), ("-3", 0.0, 1), ("0", 0.0, 0)] {
        let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| v.smoothing.amount = 0.1);
        page_to_end(&mut fixture);
        type_into(&mut fixture, "Smoothing", typed);
        let host = host.borrow();
        assert_eq!(host.values.smoothing.amount, kept, "Smoothing: {typed} keeps {kept}");
        assert_eq!(host.alerts.len(), alerts, "Smoothing: {typed}: {:?}", host.alerts);
        if let Some(alert) = host.alerts.first() {
            assert_eq!(alert.range, 0.0..=100.0, "Smoothing: the alert names 0 to 100 %");
        }
    }

    // (typed, kept, range alerts, invalid-entry alerts)
    let cases: [(String, f64, usize, usize); 4] =
        [("400".into(), 180.0, 1, 0), ("-200".into(), -180.0, 1, 0), (host_local("45.5"), 45.0, 0, 1), ("abc".into(), 12.0, 0, 1)];
    for (typed, kept, alerts, invalid) in cases {
        let (mut fixture, host) = harness(PaintTool::MixerBrush, EraserMode::Brush, |v| v.angle = 12.0);
        page_to_end(&mut fixture);
        type_into(&mut fixture, "Angle", &typed);
        fixture.idle(3);
        let host = host.borrow();
        assert_eq!(host.values.angle, kept, "Angle: {typed:?} keeps {kept}");
        assert_eq!((host.alerts.len(), host.invalid.len()), (alerts, invalid), "Angle: {typed:?}: {:?} {:?}", host.alerts, host.invalid);
        for alert in host.alerts.iter().chain(&host.invalid) {
            assert_eq!(alert.range, -180.0..=180.0, "Angle: {typed:?}: the alert names -180 to 180");
        }
    }
}

/// photocraft#27463: while the host's smoothing is off, the Smoothing field is greyed on every bar and neither typing
/// nor a drag on its handle edits it; switched on again it holds the same amount. The options gear stays usable.
#[trial]
fn smoothing_switched_off_greys_only_its_field() {
    for tool in [PaintTool::Brush, PaintTool::Pencil, PaintTool::Eraser, PaintTool::MixerBrush] {
        let (mut fixture, host) = harness(tool, EraserMode::Brush, |v| {
            v.smoothing.enabled = false;
            v.smoothing.amount = 0.4;
        });
        if tool == PaintTool::MixerBrush {
            page_to_end(&mut fixture);
        }
        assert!(disabled(&fixture, "Smoothing"), "{tool:?}: greyed while off");
        assert!(!disabled(&fixture, "Smoothing options"), "{tool:?}: the gear stays usable");
        type_into(&mut fixture, "Smoothing", "80");
        fixture.drag_at(handle_of(&fixture, "Smoothing"), egui::Vec2::new(60.0, 0.0)).settle();
        assert!(host.borrow().edits.is_empty(), "{tool:?}: a greyed field takes no input");

        host.borrow_mut().values.smoothing.enabled = true;
        fixture.idle(3);
        assert!(!disabled(&fixture, "Smoothing"), "{tool:?}: usable again once on");
        assert_eq!(host.borrow().values.smoothing.amount, 0.4, "{tool:?}: with the same amount");
        type_into(&mut fixture, "Smoothing", "80");
        assert!(host.borrow().values.smoothing.amount > 0.4, "{tool:?}: and it takes input");
    }
}
