//! `PaintBar`: which members each tool disables, the smoothing options, the Pencil's Angle, the gestures, the
//! combinations list, what the load swatch shows, a click on its menu and the percents each field holds.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed};
use craft_draw::ui::{EraserMode, MIXER_COMBINATIONS, MixerLoad, PaintBar, PaintTool, PaintValues};
use craft_theme::Srgba;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::choice::SwatchImage;
use craft_ui::contract::{Entry, ShowContainer as _};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, Room, trial};
use craft_ui::text::RangeAlert;
use egui::{Color32, ColorImage, Key, Modifiers, Pos2, Shape, TextureId};

struct Host {
    values: PaintValues<u32>,
    eraser: EraserMode,
    edits: Vec<EditEvent<PaintValues<u32>>>,
    /// How many passes reported Clean Brush.
    cleans: u32,
    /// The range alerts the passes reported.
    alerts: Vec<RangeAlert>,
    history_enabled: bool,
}

fn harness(tool: PaintTool, eraser: EraserMode, prepare: impl FnOnce(&mut PaintValues<u32>)) -> (Fixture, Rc<RefCell<Host>>) {
    let mut values = PaintValues::new(0u32);
    prepare(&mut values);
    let host = Rc::new(RefCell::new(Host { values, eraser, edits: Vec::new(), cleans: 0, alerts: Vec::new(), history_enabled: true }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { values, eraser, edits, cleans, alerts, history_enabled } = &mut *host;
        let modes = [Entry::new(0u32, "Normal"), Entry::new(1u32, "Multiply")];
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let mut bar = PaintBar::new(tool, &mut *values).modes(&modes).erase_to_history_enabled(*history_enabled);
            if tool == PaintTool::Eraser {
                bar = bar.eraser_mode(&mut *eraser);
            }
            let out = bar.show(ui);
            edits.extend(out.edits);
            *cleans += u32::from(out.mixer_clean);
            alerts.extend(out.out_of_range);
        });
    });
    // The options bar spans an application window; its members still run past it, and the bar scrolls.
    fixture.in_room(Room::Window).settle();
    (fixture, host)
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
            v.smoothing.pulled_string = true;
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
        assert!(host.values.smoothing.pulled_string && host.values.smoothing.adjust_for_zoom, "the options keep their values");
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

fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the bar shows {label}"));
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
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

/// The Pencil's bar has the smoothing gear after Smoothing, its options waiting for an amount as on the Brush, and the
/// brush tip's Angle after it (photocraft#11963, photocraft#11964): whole degrees from -180 to 180, a typed value past
/// them kept at the closest end and reported once. The edit's `before` keeps the host's own angle, a fraction too, so
/// an undo restores it. The Brush's bar has no Angle.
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

    let (fixture, _) = harness(PaintTool::Brush, EraserMode::Brush, |_| {});
    assert!(fixture.by_label("Angle").is_none(), "the Brush's bar has no Angle");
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
