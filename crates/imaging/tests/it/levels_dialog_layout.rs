//! The Levels dialog with a button column: OK, Cancel, Auto, the point pickers and Preview stand beside the editor, and
//! the editor stands in a group box under the Channel select (storytold/photocraft#25727).

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::ui::adjust::{HostedAdjustDialog, Levels, LevelsPanel, ToneChannels, TonePicker, TonePickerRow, ToneSpace};
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{ButtonPlace, DialogHost, DialogResult, StackDialog as _};
use craft_ui::runtime::env::{AltCodeKeys, RootEnv};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, Vec2};

/// The dialog's value: one `Levels` per channel of an RGB document.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Value {
    levels: Vec<Levels>,
}

impl Default for Value {
    fn default() -> Self {
        Value { levels: vec![Levels::identity(0.0..=255.0); 4] }
    }
}

type LevelsDialog = HostedAdjustDialog<Value, ()>;

/// A histogram with nothing in its lowest and highest levels, so Auto moves both input ends.
fn histograms() -> [[u32; 256]; 4] {
    let mut counts = [0u32; 256];
    for bin in &mut counts[40..200] {
        *bin = 100;
    }
    [counts; 4]
}

/// The Levels dialog as a host builds it: with `side`, the button column takes Auto and the point pickers and the
/// editor is framed; without, every part is where the panel and the form put it by default.
fn levels_dialog(side: bool) -> LevelsDialog {
    let dialog = LevelsDialog::new("image.adjustments.levels", "Levels", Value::default(), move |ui, value, cx| {
        let histograms = histograms();
        let panel = LevelsPanel::new("Levels", Bind::bound(&mut value.levels), ToneChannels::of(ToneSpace::Rgb, false))
            .histograms(&histograms)
            .context(cx.context)
            .channel(Bind::bound(&mut *cx.channel));
        // The panel is asked for Options… either way: with the button column it is the column's.
        let panel = panel.auto_options(true);
        let panel = if side { panel.footer_auto(cx.pressed == Some(0)).framed() } else { panel.pickers(Bind::bound(&mut *cx.picker)) };
        let _ = panel.show(ui);
        None
    });
    if !side {
        return dialog;
    }
    dialog
        .button_place(ButtonPlace::Side)
        .footer_button(|ui, _, channel| LevelsPanel::auto_button(ui, &histograms(), channel))
        .footer_button(|ui, _, _| LevelsPanel::auto_options_button(ui))
        .side_controls(|ui, cx| {
            let _ = TonePickerRow::new(Bind::bound(&mut *cx.picker)).uncaptioned().show(ui);
        })
}

fn opened(side: bool) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(levels_dialog(side));
    fixture.idle(10);
    (host, fixture)
}

fn rect_of(fixture: &Fixture, label: &str) -> Rect {
    fixture.by_label(label).unwrap_or_else(|| panic!("the dialog shows {label}")).rect
}

fn text_of(fixture: &Fixture, starts: &str) -> Option<Rect> {
    fixture.texts().iter().find(|text| text.text.starts_with(starts)).map(|text| text.rect)
}

/// How far the histogram starts in from the Channel caption's start edge.
fn histogram_inset(fixture: &Fixture) -> f32 {
    rect_of(fixture, "Histogram").left() - text_of(fixture, "Channel").expect("the Channel caption").left()
}

// The column reads OK, Cancel, Auto, Options…, the three pickers in one row, Preview, top to bottom, beside the editor; the
// captions stand over the histogram and the output bar, and the editor is framed under the Channel select.
#[trial]
fn the_levels_dialog_stands_its_buttons_auto_pickers_and_preview_in_a_side_column() {
    let (_, fixture) = opened(true);
    let histogram = rect_of(&fixture, "Histogram");
    let column = ["OK", "Cancel", "Auto", "Options…", "Set Black Point", "Preview"].map(|label| (label, rect_of(&fixture, label)));
    for pair in column.windows(2) {
        let ((above, upper), (below, lower)) = (pair[0], pair[1]);
        assert!(upper.bottom() <= lower.top(), "{above} {upper:?} stands above {below} {lower:?}");
    }
    for (label, rect) in column {
        assert!(rect.left() >= histogram.right(), "{label} {rect:?} stands beside the editor {histogram:?}");
    }
    let pickers = ["Set Black Point", "Set Neutral Gray Point", "Set White Point"].map(|label| rect_of(&fixture, label));
    assert!(pickers.windows(2).all(|pair| pair[0].right() <= pair[1].left() && (pair[0].center().y - pair[1].center().y).abs() < 1.0));
    assert!(text_of(&fixture, "Eyedroppers").is_none(), "the column's picker row has no caption");

    let tree = fixture.tree();
    let buttons: Vec<_> = tree.with_role(Role::BUTTON).into_iter().filter_map(|key| tree.name_of(key)).collect();
    for label in ["Auto", "Options…"] {
        assert_eq!(buttons.iter().filter(|name| **name == label).count(), 1, "the dialog has one {label}, among its buttons: {buttons:?}");
    }

    let input = text_of(&fixture, "Input Levels").expect("the Input Levels caption");
    let output = text_of(&fixture, "Output Levels").expect("the Output Levels caption");
    assert!(input.bottom() <= histogram.top() + 1.0, "Input Levels {input:?} stands over the histogram {histogram:?}");
    assert!(output.top() >= histogram.bottom(), "Output Levels {output:?} stands under the histogram {histogram:?}");
    let select = rect_of(&fixture, "Channel");
    assert!(select.bottom() <= input.top(), "the Channel select {select:?} stands over the framed editor");

    let (_, plain) = opened(false);
    assert!(histogram_inset(&fixture) > histogram_inset(&plain), "the frame insets the editor under the Channel row");
}

// Without the options the dialog is as it was: Auto in the Channel row, the picker row over it with its caption, and
// Preview in the footer's line with OK.
#[trial]
fn a_levels_dialog_without_the_side_options_keeps_its_layout() {
    let (_, fixture) = opened(false);
    let [auto, select, ok, preview, histogram] = ["Auto", "Channel", "OK", "Preview", "Histogram"].map(|label| rect_of(&fixture, label));
    assert!(
        auto.left() >= select.right() && auto.top() < select.bottom() && auto.bottom() > select.top(),
        "Auto {auto:?} ends the Channel row {select:?}"
    );
    assert!(preview.top() < ok.bottom() && preview.bottom() > ok.top(), "Preview {preview:?} shares the footer's line with OK {ok:?}");
    assert!(ok.top() >= histogram.bottom(), "the buttons stand under the editor");
    let caption = text_of(&fixture, "Eyedroppers").expect("the picker row's caption");
    assert!(caption.bottom() <= select.top() + 1.0, "the picker row stands over the Channel row");
}

// The column's controls act as the ones they replace: Auto sets the shown channel's levels from its histogram, a
// picker arms the dialog's own picker (the `picker` automation field), and Preview toggles and compares while held.
#[trial]
fn the_side_columns_auto_pickers_and_preview_act_on_the_dialog() {
    let (host, mut fixture) = opened(true);
    let state = |read: &dyn Fn(&LevelsDialog) -> bool| host.borrow().get::<LevelsDialog>().is_some_and(read);

    let auto = fixture.by_label("Auto").expect("the Auto button");
    assert!(!fixture.tree().is_disabled_key(auto.node), "a histogram with samples enables Auto");
    fixture.click(&auto).settle();
    let levels = host.borrow().get::<LevelsDialog>().map(|dialog| dialog.value().levels.clone()).expect("Auto keeps the dialog open");
    assert!(levels[0].in_black > 0.0 && levels[0].in_white < 255.0, "Auto moves the shown channel's input ends: {:?}", levels[0]);
    assert_eq!(levels[1], Levels::identity(0.0..=255.0), "the other channels stay");
    assert!(state(&|dialog| dialog.edited()), "Auto is an edit");

    let black = fixture.by_label("Set Black Point").expect("the black point picker");
    fixture.click(&black).settle();
    assert!(state(&|dialog| dialog.picker() == Some(TonePicker::Black)), "the column's picker arms the dialog's picker");
    let fields = host.borrow().get::<LevelsDialog>().and_then(|dialog| dialog.json_fields());
    assert_eq!(fields.as_ref().and_then(|fields| fields.get("picker")), Some(&serde_json::json!("black")));
    let black = fixture.by_label("Set Black Point").expect("the black point picker");
    fixture.click(&black).settle();
    assert!(state(&|dialog| dialog.picker().is_none()), "a second click disarms it");

    let preview = fixture.by_label("Preview").expect("the Preview box");
    fixture.press(&preview).idle(1);
    assert!(state(&|dialog| dialog.is_previewing() && dialog.is_comparing()), "holding Preview compares");
    fixture.release(&preview).settle();
    assert!(state(&|dialog| !dialog.is_previewing() && !dialog.is_comparing()), "the release unticks Preview");

    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(host.borrow_mut().take::<LevelsDialog>(), Some(DialogResult::Cancel), "Escape cancels");
}

// In a colour mode without point pickers the uncaptioned row is still its three buttons, all disabled, and no wider
// for the note the captioned row writes after them; Tab still reaches a button, which then shows the note.
#[trial]
fn the_uncaptioned_picker_row_is_its_three_buttons() {
    let row = |uncaptioned: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let mut armed = None;
            let row = TonePickerRow::new(Bind::bound(&mut armed)).unavailable();
            let _ = if uncaptioned { row.uncaptioned().show(ui) } else { row.show(ui) };
        });
        fixture.room(Vec2::new(800.0, 200.0));
        fixture.settle();
        fixture
    };
    let (bare, captioned) = (row(true), row(false));
    assert!(text_of(&captioned, "Unavailable").is_some(), "the captioned row writes its note");
    assert!(text_of(&bare, "Eyedroppers").is_none() && text_of(&bare, "Unavailable").is_none(), "the uncaptioned row paints no text");
    for label in ["Set Black Point", "Set Neutral Gray Point", "Set White Point"] {
        let picker = bare.by_label(label).unwrap_or_else(|| panic!("the uncaptioned row keeps {label}"));
        assert!(bare.tree().is_disabled_key(picker.node), "{label} is disabled without pickers");
    }
    assert!(rect_of(&bare, "Set Black Point").left() < rect_of(&captioned, "Set Black Point").left(), "no caption leads the buttons");

    let mut bare = bare;
    bare.key(Key::Tab, Modifiers::NONE).settle();
    let black = bare.by_label("Set Black Point").expect("the black point picker");
    assert_eq!(bare.tree().focused_key(), black.node, "Tab reaches a disabled picker, which has a reason to show");
    bare.advance(craft_ui::contract::tooltip::DELAY);
    bare.settle();
    assert!(text_of(&bare, "Unavailable").is_some(), "the focused picker shows why it is unavailable");
}

/// Alt+4 and Alt+2 switch the channel at every Tab stop of the dialog and after a click on Auto:
/// the footer and the button column are outside the panel that takes the keys.
#[trial]
fn the_channel_keys_work_from_everywhere_in_the_dialog() {
    for side in [false, true] {
        let (host, mut fixture) = opened(side);
        fixture.root(RootEnv::default().alt_code_keys(AltCodeKeys::Keypad)).settle();
        let switches = |fixture: &mut Fixture, at: &str| {
            for (key, channel) in [(Key::Num4, 2), (Key::Num2, 0)] {
                fixture.key(key, Modifiers::ALT).settle();
                let shown = host.borrow().get::<LevelsDialog>().map(LevelsDialog::channel);
                assert_eq!(shown, Some(channel), "column {side}: {key:?} at {at}");
            }
        };
        let mut stops = Vec::new();
        for _ in 0..16 {
            let name = fixture.tree().name_of(fixture.tree().focused_key()).unwrap_or_default().to_owned();
            // A field being typed in keeps Alt with a digit for itself (the app's typing rule).
            if fixture.focused_role().is_none_or(|role| !role.text) {
                switches(&mut fixture, &name);
            }
            stops.push(name);
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        }
        let outside: &[&str] = if side { &["OK", "Cancel"] } else { &["Cancel", "Preview", "Auto"] };
        for needed in outside {
            assert!(stops.iter().any(|stop| stop == needed), "column {side}: {needed} is a stop: {stops:?}");
        }
        let auto = fixture.by_label("Auto").expect("Auto");
        fixture.click(&auto).settle();
        switches(&mut fixture, "a click on Auto");
    }
}
