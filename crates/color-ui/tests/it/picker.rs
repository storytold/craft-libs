//! `ColorPicker`, its hex pair field, `ColorReadout` and `ColorChoice`: the edit rules the picker owns.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_color_ui::ui::{
    ChannelRow, ChannelRowOutput, ChannelRule, ChannelUnit, ColorPicker, ColorPickerDialog, ColorPickerDialogLayout, ColorPickerLayout,
    ColorPickerTab, ColorPickerWords, ColorPopover, ColorReadout, ColorWarning, PickedColor, PickedSwatch, PickerLibrary, PickerSwatches, ShownSpace,
};
use craft_host::{AppInfo, Host};
use craft_theme::{ColorModel, HsbModel, LabModel, ModelValues, OklchModel, RgbModel, Rgba, Size, Srgba, ThemeId};
use craft_ui::contract::{Bind, EditResponse, Role, SaveKey, ShowContainer as _};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog, dialog_id};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Label, Scale};
use craft_ui::testing::{Fixture, Target, check_reset_drops_answer, trial};
use egui::{Key, Modifiers, Rect, vec2};

use craft_color_ui::ui::{PanelSession, SystemPanel};
use craft_window::color_panel::SystemPanelState;

struct ScriptedPanel(Rc<RefCell<Result<SystemPanelState, String>>>);

impl PanelSession for ScriptedPanel {
    fn poll(&self) -> Result<SystemPanelState, String> {
        self.0.borrow().clone()
    }
    fn set(&self, _: [u8; 3]) -> Result<(), String> {
        Ok(())
    }
}

/// An open session keeps itself read: each poll asks for a later pass, a short wait away, as the system panel wakes
/// nothing; with the session closed a poll asks for none.
#[trial]
fn an_open_system_panel_asks_for_a_later_pass_and_a_closed_one_does_not() {
    let reading = Rc::new(RefCell::new(Ok(SystemPanelState { color: None, open: true })));
    let source = reading.clone();
    let slot = Rc::new(RefCell::new(SystemPanel::with(move |_| Ok(Box::new(ScriptedPanel(source.clone()))))));
    let polled = slot.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = polled.borrow().poll(ui.ctx());
    });
    fixture.settle();
    let settled = fixture.repaint_delay();
    slot.borrow_mut().open([0, 0, 0]).expect("the scripted panel opens");
    fixture.idle(1);
    let wait = fixture.repaint_delay().expect("an open session asks for a later pass");
    assert!(wait > std::time::Duration::ZERO && wait < std::time::Duration::from_millis(100), "a short wait, not at once: {wait:?}");
    assert_ne!(Some(wait), settled, "the wait is the session's, not the settled frame's");
    slot.borrow_mut().close();
    fixture.settle();
    assert_eq!(fixture.repaint_delay(), settled, "a closed session asks for nothing more than a settled frame does");
}

#[trial]
fn a_hidden_system_panel_keeps_its_draft_until_the_session_ends() {
    let reading = Rc::new(RefCell::new(Ok(SystemPanelState { color: Some([30, 60, 90]), open: true })));
    let source = reading.clone();
    let opens = Rc::new(std::cell::Cell::new(0));
    let counted = opens.clone();
    let slot = Rc::new(RefCell::new(SystemPanel::with(move |_| {
        counted.set(counted.get() + 1);
        Ok(Box::new(ScriptedPanel(source.clone())))
    })));
    let value = Rc::new(RefCell::new(PickedColor::rgb(Srgba::BLACK)));
    let shown_value = value.clone();
    let shown_slot = slot.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = shown_value.borrow_mut();
        let mut slot = shown_slot.borrow_mut();
        let _ = ColorPicker::new("Color", Bind::bound(&mut *value)).layout(ColorPickerLayout::SystemPanel).system_panel(&mut slot).show(ui);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs a second pass");
        }
    });
    fixture.room(vec2(700.0, 500.0)).idle(2);
    let button = fixture.by_label("Choose Color…").expect("the panel button");
    fixture.click(&button).idle(1);
    fixture.frame(vec![egui::Event::WindowFocused(false)]);
    *reading.borrow_mut() = Ok(SystemPanelState { color: Some([30, 60, 90]), open: false });
    fixture.idle(1);
    assert_eq!(opens.get(), 1, "a click opens once even when the frame has two passes");
    assert_eq!(&value.borrow().color.to_rgba().0[..3], &[30, 60, 90]);
    assert!(slot.borrow().is_open(), "a hidden panel with a draft stays owned");
    fixture.frame(vec![egui::Event::WindowFocused(true)]);
    fixture.idle(1);
    assert!(!slot.borrow().is_open(), "the end reading closes the session");
}

#[trial]
fn a_failing_system_panel_falls_back_to_the_in_app_picker() {
    for fail_open in [true, false] {
        let value = Rc::new(RefCell::new(PickedColor::rgb(Srgba::BLACK)));
        let shown = value.clone();
        let mut slot = SystemPanel::with(move |_| {
            if fail_open { Err("Panel failed".into()) } else { Ok(Box::new(ScriptedPanel(Rc::new(RefCell::new(Err("Panel failed".into())))))) }
        });
        let mut fixture = Fixture::new(move |ui| {
            let _ = ColorPicker::new("Color", Bind::bound(&mut *shown.borrow_mut()))
                .layout(ColorPickerLayout::SystemPanel)
                .system_panel(&mut slot)
                .show(ui);
        });
        fixture.room(vec2(700.0, 500.0)).idle(2);
        let button = fixture.by_label("Choose Color…").expect("the panel button");
        fixture.click(&button).idle(2);
        assert!(fixture.by_label("Panel failed").is_some(), "the failure is shown");
        type_into(&mut fixture, "Hex color", "336699");
        assert_eq!(&value.borrow().color.to_rgba().0[..3], &[0x33, 0x66, 0x99], "the fallback remains editable");
        assert!(fixture.by_label("Choose Color…").is_some(), "the fallback offers a retry");
    }
}

/// A host that holds the system panel itself lends no slot: it says whether the panel is offered. Offered, Choose Color
/// shows and its press reaches the host as `choose`; not offered, the button does not show.
#[trial]
fn a_host_held_panel_shows_choose_color_while_offered_and_reports_its_press() {
    for offered in [true, false] {
        let chosen = Rc::new(std::cell::Cell::new(false));
        let seen = chosen.clone();
        let mut value = PickedColor::rgb(Srgba::BLACK);
        let mut fixture = Fixture::new(move |ui| {
            let picker = ColorPicker::new("Color", Bind::bound(&mut value)).layout(ColorPickerLayout::SystemPanel).hosted_panel(offered);
            if picker.show(ui).choose {
                seen.set(true);
            }
        });
        fixture.room(vec2(700.0, 500.0)).idle(2);
        let button = fixture.by_label("Choose Color…");
        assert_eq!(button.is_some(), offered, "Choose Color shows only while the host offers its panel");
        if let Some(button) = button {
            fixture.click(&button).idle(1);
            assert!(chosen.get(), "the press reaches the host");
        }
    }
}

#[trial]
fn a_hex_field_keeps_a_partial_entry_and_the_last_colour() {
    let value = Rc::new(RefCell::new(PickedColor::rgb(Srgba::rgb(0.0, 0.0, 0.0).with_alpha(0.5))));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = ColorPicker::new("Color", Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.room(vec2(700.0, 500.0)).idle(2);
    let field = fixture.by_label("Hex color").expect("the hex field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND);
    for digit in ["3", "3", "6", "6", "9"] {
        fixture.type_text(digit);
    }
    let field = fixture.by_label("Hex color").expect("the hex field");
    assert_eq!(fixture.tree().value_of(field.node), Some("33669"), "the incomplete draft stays in the field");
    assert_eq!(&value.borrow().color.to_rgba().0[..3], &[0, 0, 0]);
    fixture.type_text("9");
    assert_eq!(&value.borrow().color.to_rgba().0[..3], &[0x33, 0x66, 0x99]);
    fixture.key(Key::Backspace, Modifiers::NONE);
    assert_eq!(&value.borrow().color.to_rgba().0[..3], &[0x33, 0x66, 0x99]);
    assert_eq!(value.borrow().color.to_rgba().0[3], 128);
}

/// With `keeps_incomplete_hex`, leaving the hex field on incomplete digits keeps them in the field and keeps the last
/// valid colour typed in the same edit, not the colour the edit started from; without it the field puts that start
/// back.
#[trial]
fn leaving_incomplete_hex_keeps_the_last_valid_colour_where_the_host_asks() {
    for keeps in [true, false] {
        let value = Rc::new(RefCell::new(PickedColor::rgb(Srgba::BLACK)));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ColorPicker::new("Color", Bind::bound(&mut *shown.borrow_mut())).keeps_incomplete_hex(keeps).show(ui);
        });
        fixture.room(vec2(700.0, 500.0)).idle(2);
        let field = fixture.by_label("Hex color").expect("the hex field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND);
        fixture.type_text("336699");
        assert_eq!(&value.borrow().color.to_rgba().0[..3], &[0x33, 0x66, 0x99], "six digits set the colour as typed");
        fixture.key(Key::Backspace, Modifiers::NONE).key(Key::Backspace, Modifiers::NONE);
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let field = fixture.by_label("Hex color").expect("the hex field");
        let text = fixture.tree().value_of(field.node).map(str::to_owned);
        let rgb = value.borrow().color.to_rgba().0;
        if keeps {
            assert_eq!(text.as_deref(), Some("3366"), "the incomplete digits stay in the field");
            assert_eq!(&rgb[..3], &[0x33, 0x66, 0x99], "the colour stays the last valid one");
        } else {
            assert_ne!(&rgb[..3], &[0x33, 0x66, 0x99], "a plain picker puts the start colour back");
        }
    }
}

/// With `incomplete_hex_note`, a line in the bad tone stands under the hex row while its digits are no colour, while
/// typing and after leaving the field, and goes once they are; without it no such line shows.
#[trial]
fn incomplete_hex_shows_the_hosts_note_while_it_is_no_colour() {
    const NOTE: &str = "Enter six hex digits, for example FF80C0.";
    for noted in [true, false] {
        let value = Rc::new(RefCell::new(PickedColor::rgb(Srgba::BLACK)));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut held = shown.borrow_mut();
            let picker = ColorPicker::new("Color", Bind::bound(&mut *held)).keeps_incomplete_hex(true);
            let picker = if noted { picker.incomplete_hex_note(NOTE) } else { picker };
            let _ = picker.show(ui);
        });
        fixture.room(vec2(700.0, 500.0)).idle(2);
        assert!(fixture.by_label(NOTE).is_none(), "no note over a colour");
        let field = fixture.by_label("Hex color").expect("the hex field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND);
        fixture.type_text("33");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(fixture.by_label(NOTE).is_some(), noted, "the note shows over incomplete digits only where asked");
        let field = fixture.by_label("Hex color").expect("the hex field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND);
        fixture.type_text("336699");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert!(fixture.by_label(NOTE).is_none(), "the note goes once the digits are a colour");
    }
}

/// The note stands under the hex row while the incomplete digits are still being typed, before the field is left.
#[trial]
fn incomplete_hex_shows_the_note_while_typing() {
    const NOTE: &str = "Enter six hex digits, for example FF80C0.";
    let value = Rc::new(RefCell::new(PickedColor::rgb(Srgba::BLACK)));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let _ = ColorPicker::new("Color", Bind::bound(&mut *held)).keeps_incomplete_hex(true).incomplete_hex_note(NOTE).show(ui);
    });
    fixture.room(vec2(700.0, 500.0)).idle(2);
    let field = fixture.by_label("Hex color").expect("the hex field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND);
    fixture.type_text("FF80");
    fixture.settle();
    assert!(fixture.by_label(NOTE).is_some(), "the note shows while the digits are typed");
}

/// With `hex_unfocused`, the picker's first show leaves the hex field unfocused: typed digits reach no field.
#[trial]
fn an_unfocused_picker_takes_no_typing_at_its_first_show() {
    for unfocused in [false, true] {
        let value = Rc::new(RefCell::new(PickedColor::rgb(Srgba::BLACK)));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut held = shown.borrow_mut();
            let _ = ColorPicker::new("Color", Bind::bound(&mut *held)).hex_unfocused(unfocused).show(ui);
        });
        fixture.room(vec2(700.0, 500.0)).idle(4);
        fixture.type_text("336699");
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.settle();
        let typed = value.borrow().color.to_hex() == "#336699";
        assert_eq!(typed, !unfocused, "the hex field takes the first typing only when focused at the open (unfocused: {unfocused})");
    }
}

fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the picker shows a {label} field"));
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
}

/// Two items with different G, B and alpha, shown by a readout the way a multi-selection host does.
fn mixed_readout(items: Rc<RefCell<[Rgba; 2]>>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let mut items = items.borrow_mut();
        let out = ColorReadout::new("Color", Bind::given(Mixed::<Rgba>::Mixed)).show(ui);
        for edit in &out.channel {
            if let Some(Some(byte)) = edit.event.value() {
                for item in items.iter_mut() {
                    item.0[edit.channel.index()] = *byte;
                }
            }
        }
        if let Some(color) = out.events.value() {
            items.fill(*color);
        }
    });
    fixture.room(vec2(480.0, 60.0));
    fixture.settle();
    fixture
}

/// A channel typed while the colour is mixed sets that channel of every item and keeps each item's other channels
/// and alpha; a hex value sets the whole colour of both.
#[trial]
fn a_channel_typed_into_a_mixed_readout_keeps_each_items_other_channels() {
    let items = Rc::new(RefCell::new([Rgba([10, 20, 30, 100]), Rgba([40, 50, 60, 200])]));
    let mut fixture = mixed_readout(items.clone());
    type_into(&mut fixture, "Red", "255");
    assert_eq!(*items.borrow(), [Rgba([255, 20, 30, 100]), Rgba([255, 50, 60, 200])]);
    type_into(&mut fixture, "Hex color", "336699");
    let whole = items.borrow()[0];
    assert_eq!(&whole.0[..3], &[0x33, 0x66, 0x99], "the hex sets the colour");
    assert_eq!(items.borrow()[1], whole, "and sets it for both items");
}

/// What the dialog recalls on open: Only Web Colors snaps the opening colour and the compare swatch, so OK without an
/// edit changes nothing; with it off, the model values `kept` gives stay on the current and the opening colour.
#[trial]
fn a_dialog_reopened_keeps_only_web_colors_and_recalls_the_values_kept_on_ok() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-test", name: "Picker test", version: "0" }).build()));
    let ctx = fixture.ctx().clone();
    let id = dialog_id(("color-picker", "fill"));
    let opened = Srgba::from_hex("#123456").expect("a colour");

    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", opened));
    fixture.idle(6);
    let set = dialogs.borrow_mut().set_json_field(&ctx, id, "webColors", serde_json::json!(true));
    assert_eq!(set, Ok(()), "Only Web Colors is a field of the dialog");
    assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx), "OK answers");
    assert!(dialogs.borrow_mut().take::<ColorPickerDialog>().is_some());

    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", opened));
    fixture.idle(6);
    let hex = |picked: Option<PickedColor>| picked.map(|picked| picked.color.to_hex());
    let (opening, current) = dialogs.borrow().get::<ColorPickerDialog>().map(|d| (hex(d.opening()), hex(d.current()))).unwrap_or_default();
    assert_eq!(opening.as_deref(), Some("#003366"), "the recalled Only Web Colors snaps the opening colour");
    assert_eq!(current, opening, "and the colour OK would answer");
    // Turn it off so the next open starts plain; OK stores that.
    let set = dialogs.borrow_mut().set_json_field(&ctx, id, "webColors", serde_json::json!(false));
    assert_eq!(set, Ok(()));
    assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx));
    let answered = dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).map(|result| hex(Some(result.picked)));
    assert_eq!(answered, Some(opening), "OK without an edit answers the snapped colour");

    let values = ModelValues::new("cmyk", &[10.0, 20.0, 30.0, 40.0]);
    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", opened).kept(values));
    fixture.idle(6);
    let (opening, current) = dialogs.borrow().get::<ColorPickerDialog>().map(|d| (d.opening(), d.current())).unwrap_or_default();
    assert_eq!(opening.and_then(|picked| picked.model), Some(values), "the compare swatch's colour keeps the typed values");
    assert_eq!(current.and_then(|picked| picked.model), Some(values), "and so does the current colour");

    // Current (the compare swatch's current half) and Reset return to the opening colour with its typed values.
    let edited =
        |dialogs: &Rc<RefCell<DialogHost>>| dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current()).and_then(|picked| picked.model);
    let set = dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!("#ff0000"));
    assert_eq!(set, Ok(()), "the colour is a field of the dialog");
    fixture.idle(4);
    assert_ne!(edited(&dialogs), Some(values), "the edit replaces the typed values");
    let restore = fixture.by_label("Restore current color").expect("the compare swatch's current half");
    fixture.click(&restore).idle(4);
    assert_eq!(edited(&dialogs), Some(values), "Current returns the typed values");

    let set = dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!("#ff0000"));
    assert_eq!(set, Ok(()));
    fixture.idle(4);
    assert_ne!(edited(&dialogs), Some(values));
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(4);
    fixture.hold(Modifiers::NONE).idle(2);
    assert_eq!(edited(&dialogs), Some(values), "Reset returns the typed values");
}

/// A dialog that is opened again in the frame after the press of Escape that closed it has the focus in its hex field,
/// as the first opening had. Escape closes each of them.
#[trial]
fn a_dialog_opened_again_at_once_has_the_focus_in_its_hex_field() {
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::key_press;
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0)).settle();
    for (turn, color) in [SWATCH_RED, SWATCH_BLUE, SWATCH_RED].into_iter().enumerate() {
        dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", color));
        fixture.frame(vec![key_release(Key::Escape, Modifiers::NONE)]).idle(6);
        let field = fixture.by_label("Hex color").expect("the dialog shows its hex field");
        assert_eq!(fixture.tree().focused_key(), field.node, "opening {turn}: the hex field has the focus");
        fixture.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
        let answer = dialogs.borrow_mut().take::<ColorPickerDialog>();
        assert!(matches!(answer, Some(DialogResult::Cancel)), "opening {turn}: Escape closes the dialog");
    }
}

/// On its Color Swatches view the picker has nothing in focus, and the eyedropper on the canvas under it takes every
/// Escape that it is offered. One Escape closes the picker.
#[trial]
fn one_escape_closes_a_picker_on_its_swatches_over_an_eyedropper() {
    use craft_behavior::{CanvasView, kurbo};
    use craft_color_ui::ui::DropperTool;
    use craft_ui::canvas::{Canvas, ToolHost, tool_pass};
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let dropper = Rc::new(RefCell::new(DropperTool::new(|_| None)));
    let (shown, hosted) = (Rc::clone(&dialogs), Rc::clone(&dropper));
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), kurbo::Point::new(300.0, 200.0), 1.0);
        let _ = Canvas::new("Document").document(kurbo::Size::new(600.0, 400.0)).view(view).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *hosted.borrow_mut());
            }
        });
        shown.borrow_mut().run(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    let libraries = vec![PickerLibrary::new("Basic", vec![(Label::from("Brick"), SWATCH_RED)])];
    let request = craft_ui::runtime::requests::ColorRequest::new("fill", SWATCH_RED).on_swatches();
    dialogs.borrow_mut().open(ColorPickerDialog::from_request(request).swatch_view(PickerSwatches::new(libraries, "No swatches")));
    fixture.settle();
    assert!(fixture.by_label("Brick").is_some(), "precondition: the picker shows its swatches");
    assert_eq!(fixture.focused(), None, "precondition: nothing has the focus");
    fixture.key(Key::Escape, Modifiers::NONE);
    let answer = dialogs.borrow_mut().take::<ColorPickerDialog>();
    assert!(matches!(answer, Some(DialogResult::Cancel)), "one Escape closes the picker");
    assert!(!dropper.borrow_mut().cancelled(), "the eyedropper gets no Escape");
}

/// A replacement picker shows its new color and gives its hex field the focus.
#[trial]
fn a_replacement_color_picker_dialog_focuses_its_hex_field() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", SWATCH_RED).web_colors_remembered(false));
    fixture.room(vec2(900.0, 700.0)).settle();

    let red = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Red"))
        .expect("the picker shows a Red field");
    fixture.click(&red).settle();
    assert_eq!(fixture.tree().focused_key(), red.node, "the Red field has the focus before replacement");

    let replacement = Srgba::from_hex("#123456").expect("a valid replacement color");
    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", replacement).web_colors_remembered(false));
    fixture.settle();
    let field = fixture.by_label("Hex color").expect("the replacement shows its hex field");
    assert_eq!(fixture.tree().focused_key(), field.node, "the replacement gives the hex field the focus");
    assert_eq!(fixture.tree().value_of(field.node).map(|value| value.trim_start_matches('#')), Some("123456"));
}

/// A picker in a popover that closes and, after one pass without it, opens again on another color compares with that
/// color: the current half of its swatch gives back the color of this opening and not of the one before.
#[trial]
fn a_popover_opened_again_at_once_gives_back_the_color_it_opened_on() {
    use craft_ui::popover::Popover;
    use std::cell::Cell;
    let open = Rc::new(Cell::new(true));
    let value = Rc::new(RefCell::new(PickedColor::rgb(SWATCH_RED)));
    let (shown, held) = (Rc::clone(&open), Rc::clone(&value));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        let _ = Popover::new("Fill", Bind::bound(&mut now)).at_point(egui::pos2(20.0, 20.0)).show(ui, |ui, _| {
            let _ = ColorPicker::new("Fill", Bind::bound(&mut *held.borrow_mut())).layout(ColorPickerLayout::Full).show(ui);
        });
        shown.set(now);
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    fixture.key(Key::Escape, Modifiers::NONE);
    assert!(!open.get(), "Escape closes the popover");

    *value.borrow_mut() = PickedColor::rgb(SWATCH_BLUE);
    open.set(true);
    fixture.settle();
    type_into(&mut fixture, "Hex color", "00ff00");
    assert_eq!(value.borrow().color.to_hex(), "#00ff00", "the typed color is set");
    let current = fixture.by_label("Restore current color").expect("the compare swatch's current half");
    fixture.click(&current).settle();
    assert_eq!(value.borrow().color, SWATCH_BLUE, "the current half holds the color the popover opened on");
}

/// A working RGB twice as wide as sRGB: 255 is sRGB's half.
struct WideRgb;

impl ColorModel for WideRgb {
    fn id(&self) -> &'static str {
        RgbModel.id()
    }
    fn name(&self) -> &'static str {
        RgbModel.name()
    }
    fn channels(&self) -> &[craft_theme::Channel] {
        static RGB: RgbModel = RgbModel;
        RGB.channels()
    }
    fn from_srgb(&self, c: Srgba) -> ModelValues {
        ModelValues::new(self.id(), &[c.r * 510.0, c.g * 510.0, c.b * 510.0])
    }
    fn to_srgb(&self, v: &[f32; craft_theme::MAX_CHANNELS]) -> Srgba {
        Srgba::rgb(v[0] / 510.0, v[1] / 510.0, v[2] / 510.0)
    }
    fn default_on(&self) -> craft_theme::DefaultOn {
        RgbModel.default_on()
    }
}

/// The dialog's RGB fields are the host's working RGB, in both layouts: the values `kept` gives in it stand, where the
/// built-in sRGB would show its own numbers.
#[trial]
fn the_dialogs_rgb_fields_show_the_hosts_working_values() {
    let wide = Srgba::rgb(0.3, 0.2, 0.1);
    let kept = WideRgb.from_srgb(wide);
    for layout in [ColorPickerDialogLayout::Full, ColorPickerDialogLayout::Tabbed] {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        let dialog = ColorPickerDialog::new("fill", "Fill", wide).layout(layout).tab(ColorPickerTab::Custom).working_rgb(WideRgb).kept(kept);
        dialogs.borrow_mut().open(dialog);
        fixture.idle(6);
        if layout == ColorPickerDialogLayout::Tabbed {
            let ctx = fixture.ctx().clone();
            let set = dialogs.borrow_mut().set_json_field(&ctx, dialog_id(("color-picker", "fill")), "model", serde_json::json!("rgb"));
            assert_eq!(set, Ok(()), "the compact picker shows RGB");
            fixture.idle(4);
        }
        let tree = fixture.tree();
        let red = tree.with_role(Role::SPIN_BUTTON).into_iter().find(|node| tree.name_of(*node) == Some("Red"));
        let shown = red.and_then(|node| tree.numeric_of(node)).and_then(|numeric| numeric.value);
        let shown = shown.unwrap_or_else(|| panic!("{layout:?}: the Red field"));
        assert!((shown - f64::from(kept.values[0])).abs() < 0.5, "{layout:?}: Red shows the working value {kept:?}, not {shown}");
    }
}

/// `ChannelRow::show` returns the row's edit, and `show_with_units` returns the same edit with the units cell's
/// double click, which typing into the field does not report.
#[trial]
fn a_channel_rows_show_returns_its_edit_and_show_with_units_adds_the_units_cell() {
    let rule = ChannelRule::ALPHA;
    /// Each edit: the row, the value and whether the units cell was double-clicked.
    type Seen = Rc<RefCell<Vec<(&'static str, f64, bool)>>>;
    let got: Seen = Rc::default();
    let seen = Rc::clone(&got);
    let mut fixture = Fixture::new(move |ui| {
        let edit: Option<EditResponse<f64>> = ChannelRow::new("Plain", Bind::given(40.0), rule.clone()).show(ui);
        for event in edit.into_iter().flat_map(|edit| edit.events) {
            if let Some(v) = event.value() {
                seen.borrow_mut().push(("Plain", *v, false));
            }
        }
        let row: ChannelRowOutput = ChannelRow::new("Units", Bind::given(40.0), rule.clone()).show_with_units(ui);
        for event in row.edit.into_iter().flat_map(|edit| edit.events) {
            if let Some(v) = event.value() {
                seen.borrow_mut().push(("Units", *v, row.units_double_clicked));
            }
        }
    });
    fixture.room(vec2(320.0, 200.0));
    fixture.idle(2);
    for (i, text) in [(0, "70"), (1, "20")] {
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().nth(i).unwrap_or_else(|| panic!("number field {i}"));
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.settle();
    }
    let got = got.borrow();
    assert!(got.iter().any(|&(row, v, _)| row == "Plain" && v == 70.0), "show reports the typed value: {got:?}");
    assert!(got.iter().any(|&(row, v, _)| row == "Units" && v == 20.0), "show_with_units reports the typed value: {got:?}");
    assert!(got.iter().all(|&(_, _, clicked)| !clicked), "typing is not a double click on the units cell: {got:?}");
}

/// A units cell reads the row's units: the degree word for degrees, a model's own unit text as given, and the range
/// with at least the field's decimals for plain numbers, and more where an end needs them.
#[trial]
fn a_units_cell_reads_the_units_of_its_row() {
    let rule = |end: f64, decimals: u8| ChannelRule { range: 0.0..=end, decimals, ..ChannelRule::ALPHA };
    let mut fixture = Fixture::new(move |ui| {
        let _ = ChannelRow::new("Hue", Bind::given(40.0), rule(360.0, 0)).unit(ChannelUnit::Degrees).show_with_units(ui);
        let _ = ChannelRow::new("Black", Bind::given(40.0), rule(100.0, 0)).unit(ChannelUnit::Text("ink")).show_with_units(ui);
        let _ = ChannelRow::new("Level", Bind::given(0.5), rule(1.0, 2)).show_with_units(ui);
        let _ = ChannelRow::new("Fraction", Bind::given(0.2), rule(0.4, 0)).show_with_units(ui);
        let _ = ChannelRow::new("Tiny", Bind::given(0.0), rule(1e-7, 0)).show_with_units(ui);
        let _ = ChannelRow::new("Least", Bind::given(0.0), rule(1e-18, 0)).show_with_units(ui);
    });
    fixture.room(vec2(320.0, 200.0));
    fixture.idle(2);
    for (name, value) in [
        ("Hue units", "Degrees"),
        ("Black units", "ink"),
        ("Level units", "0.00 to 1.00"),
        ("Fraction units", "0 to 0.4"),
        ("Tiny units", "0 to 0.0000001"),
        ("Least units", "0 to 0.000000000000000001"),
    ] {
        let cell = fixture.by_label(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(fixture.tree().value_of(cell.node), Some(value), "{name}");
    }
}

/// The densities and themes every layout trial runs in: compact and comfortable, a Pro and a Studio theme.
const LOOKS: [(Size, &str); 4] =
    [(Size::Compact, "craft.pro"), (Size::Comfortable, "craft.pro"), (Size::Compact, "craft.studio"), (Size::Comfortable, "craft.studio")];

/// Half a point: less than a pixel at any scale.
const SLACK: f32 = 0.5;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < SLACK
}

fn overlap(a: Rect, b: Rect) -> bool {
    let both = a.intersect(b);
    both.width() > SLACK && both.height() > SLACK
}

/// The rect of every node named `name` together: a warning chip and its swatch share the warning's tip, so this is the
/// whole chip, icon over swatch.
fn named(fixture: &Fixture, name: &str) -> Rect {
    let tree = fixture.tree();
    let rects = tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some(name)).filter_map(|key| tree.bounds_of(key));
    rects.reduce(Rect::union).unwrap_or_else(|| panic!("the picker shows {name}"))
}

/// The Full picker's parts, as AccessKit and the painted text show them.
#[derive(Debug, PartialEq)]
struct FullParts {
    area: Rect,
    strip: Rect,
    /// The compare block with its captions and warnings column.
    block: Rect,
    /// The compare block's current half.
    current: Rect,
    new_caption: Rect,
    radios: Vec<Rect>,
    fields: Vec<Rect>,
    hex: Rect,
    hash: Rect,
    web: Rect,
    sample: Rect,
    warnings: Vec<Rect>,
    /// The unit texts ("°", "%").
    units: Vec<Rect>,
}

impl FullParts {
    fn of(fixture: &Fixture, warnings: usize) -> FullParts {
        let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the picker shows {label}")).rect;
        let text = |text: &str| fixture.texts().iter().filter(|run| run.text == text).map(|run| run.rect).collect::<Vec<_>>();
        let area = rect("Saturation and brightness");
        // The area's point picker reports its two axes as sliders; the strip is the slider after the area.
        let strips: Vec<Rect> = fixture.by_role(Role::SLIDER).into_iter().map(|t| t.rect).filter(|r| r.left() >= area.right() - SLACK).collect();
        assert_eq!(strips.len(), 1, "one slider, the strip, stands after the area: {strips:?}");
        let tips = ["Out of gamut for printing", "Not a web color"];
        FullParts {
            area,
            strip: strips[0],
            block: rect("New color"),
            current: rect("Restore current color"),
            new_caption: *text("new").first().expect("the new caption"),
            radios: fixture.by_role(Role::RADIO_BUTTON).into_iter().map(|t| t.rect).collect(),
            fields: fixture.by_role(Role::SPIN_BUTTON).into_iter().map(|t| t.rect).collect(),
            hex: rect("Hex color"),
            hash: *text("#").first().expect("the # before the hex field"),
            web: rect("Only Web Colors"),
            sample: rect("Sample color from the screen"),
            warnings: tips[..warnings].iter().map(|tip| named(fixture, tip)).collect(),
            units: [text("\u{b0}"), text("%")].concat(),
        }
    }

    /// Every part's rect, for the pairwise overlap check.
    fn all(&self) -> Vec<Rect> {
        let one = [self.area, self.strip, self.block, self.hex, self.hash, self.web, self.sample];
        one.into_iter().chain(self.radios.iter().copied()).chain(self.fields.iter().copied()).chain(self.units.iter().copied()).collect()
    }
}

/// Every part a Full picker shows, found by role and name without requiring any: what a narrow room leaves of it.
fn fixture_parts(fixture: &Fixture) -> Vec<Rect> {
    let labelled = ["Saturation and brightness", "New color", "Hex color", "Only Web Colors", "Sample color from the screen"];
    let named = labelled.iter().filter_map(|label| fixture.by_label(label)).map(|t| t.rect);
    let roles = [Role::SLIDER, Role::RADIO_BUTTON, Role::SPIN_BUTTON].into_iter().flat_map(|role| fixture.by_role(role)).map(|t| t.rect);
    let texts = fixture.texts().iter().filter(|run| ["#", "\u{b0}", "%"].contains(&run.text.as_str())).map(|run| run.rect);
    let mut all: Vec<Rect> = named.chain(roles).chain(texts).collect();
    all.sort_by(|a, b| a.min.x.total_cmp(&b.min.x).then(a.min.y.total_cmp(&b.min.y)));
    all
}

/// A Full picker with HSB, RGB, Lab and OKLCH in a room `width` wide, at `density` in `theme`, with the first
/// `warnings` of the out-of-gamut and web-colour warnings.
fn full_picker(width: f32, (density, theme): (Size, &str), warnings: usize) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let models: [&dyn ColorModel; 4] = [&HsbModel, &RgbModel, &LabModel, &OklchModel];
        let mut color = PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6));
        let all = [
            ColorWarning::new("Out of gamut for printing", Srgba::rgb(0.2, 0.4, 0.5)),
            ColorWarning::web_colors("Not a web color", Srgba::rgb(0.2, 0.4, 0.6)),
        ];
        let _ = ColorPicker::new("Color", Bind::bound(&mut color))
            .layout(ColorPickerLayout::Full)
            .models(models)
            .compare(PickedColor::rgb(Srgba::rgb(0.9, 0.2, 0.1)))
            .warnings(all.into_iter().take(warnings))
            .eyedropper(true)
            .show(ui);
    });
    fixture.density(density).theme_id(ThemeId::parse(theme).expect("a theme id")).room(vec2(width, 700.0));
    fixture.settle();
    fixture
}

/// The Full picker has one arrangement, Photoshop's, in every room, density and theme: nothing wraps, stacks or
/// stretches; the area is square with the strip beside it; the compare block's halves are one block taller than wide
/// with its warnings column after it from its top; both field groups start under the compare block on one row; the
/// fields of a group share x and width with their units after them; the "#" stands before the hex field in the radio
/// column; Only Web Colors and the screen-pick button share the row under the area; and no two parts overlap.
#[trial]
fn the_full_picker_keeps_photoshops_arrangement_in_every_room_density_and_theme() {
    for look in LOOKS {
        let wide = full_picker(600.0, look, 2);
        let parts = FullParts::of(&wide, 2);
        // The rooms are compared in one look, the widest: each look's own arrangement is checked below.
        if look == ROOMS_LOOK {
            the_arrangement_holds_in_other_rooms(look, &wide, &parts);
        }
        the_area_strip_and_compare_block_stand_as_in_photoshop(look, &parts);
        the_field_groups_stand_under_the_compare_block(look, &parts);
        the_hex_field_and_the_rows_under_the_area_stand_as_in_photoshop(look, &parts);
        for (i, a) in parts.all().iter().enumerate() {
            for b in &parts.all()[i + 1..] {
                assert!(!overlap(*a, *b), "{look:?}: no two parts overlap: {a:?} {b:?}");
            }
        }
    }
}

type Look = (Size, &'static str);

/// The look the other rooms are compared in: the comfortable density is the widest, so a narrow room presses it most.
const ROOMS_LOOK: Look = (Size::Comfortable, "craft.studio");

/// Wider and narrower rooms leave the arrangement alone, and the warnings move no other part.
fn the_arrangement_holds_in_other_rooms(look: Look, wide: &Fixture, parts: &FullParts) {
    assert_eq!(&FullParts::of(&full_picker(1200.0, look, 2), 2), parts, "{look:?}: the same arrangement in a room 1200 wide");
    // A room narrower than the picker clips it: every part it shows stands where it stands in a wide room.
    let inside = |rects: Vec<Rect>| rects.into_iter().filter(|r| r.right() <= 320.0).collect::<Vec<_>>();
    let narrow = inside(fixture_parts(&full_picker(320.0, look, 2)));
    assert!(!narrow.is_empty(), "{look:?}: a narrow room shows the picker's start");
    assert_eq!(narrow, inside(fixture_parts(wide)), "{look:?}: the same arrangement in a room 320 wide, clipped");
    let without = FullParts::of(&full_picker(600.0, look, 0), 0);
    assert_eq!(&FullParts { warnings: parts.warnings.clone(), ..without }, parts, "{look:?}: the warnings move no other part");
}

fn the_area_strip_and_compare_block_stand_as_in_photoshop(look: Look, parts: &FullParts) {
    let FullParts { area, strip, block, current, new_caption, ref fields, ref warnings, .. } = *parts;
    assert!(near(area.width(), area.height()), "{look:?}: the area is square: {area:?}");
    assert!(near(strip.top(), area.top()) && near(strip.height(), area.height()), "{look:?}: the strip is as tall as the area: {strip:?}");
    assert!(strip.left() >= area.right() - SLACK, "{look:?}: the strip stands after the area");

    // The compare block: the current half is the lower of two halves of one block, wider than a control is high.
    let control = fields[0].height();
    assert!(current.width() > control, "{look:?}: the block is wider than one control: {current:?}");
    assert!(2.0 * current.height() > current.width(), "{look:?}: two halves make it taller than wide: {current:?}");
    assert!(near(block.top(), area.top()), "{look:?}: the new caption stands level with the area's top: {block:?} {area:?}");
    assert!(new_caption.bottom() <= current.top() - current.height() + SLACK, "{look:?}: the new caption is over the new half");
    let new_top = current.top() - current.height();
    assert!(near(warnings[0].top(), new_top), "{look:?}: the first warning is level with the block's top: {:?}", warnings[0]);
    assert!(warnings.iter().all(|w| w.left() >= current.right() - SLACK), "{look:?}: the warnings stand after the block");
    assert!(warnings[0].bottom() <= warnings[1].top() + SLACK, "{look:?}: one warning under the other");
}

/// Two groups: HSB and RGB at one x, Lab and OKLCH at another, starting on one row under the compare block.
fn the_field_groups_stand_under_the_compare_block(look: Look, parts: &FullParts) {
    let FullParts { current, ref fields, ref units, .. } = *parts;
    let mut starts: Vec<f32> = Vec::new();
    for field in fields {
        if !starts.iter().any(|start| near(*start, field.left())) {
            starts.push(field.left());
        }
    }
    starts.sort_by(f32::total_cmp);
    assert_eq!(starts.len(), 2, "{look:?}: the fields start in two groups: {fields:?}");
    let group = |at: usize| fields.iter().filter(|f| near(f.left(), starts[at])).copied().collect::<Vec<_>>();
    let (first, second) = (group(0), group(1));
    let top = |rects: &[Rect]| rects.iter().map(|r| r.top()).fold(f32::MAX, f32::min);
    assert!(near(top(&first), top(&second)), "{look:?}: the second group starts on the first group's first row");
    assert!(top(fields) >= current.bottom(), "{look:?}: the groups start under the compare block");
    for group in [&first, &second] {
        assert!(group.iter().all(|f| near(f.width(), group[0].width())), "{look:?}: a group's fields share a width: {group:?}");
        assert!(group[0].width() < parts.hex.width(), "{look:?}: the fields are narrower than the hex field");
    }
    for unit in units {
        assert!(
            fields.iter().any(|f| near(f.center().y, unit.center().y) && unit.left() >= f.right() - SLACK),
            "{look:?}: a unit stands after its field, outside it: {unit:?}"
        );
    }
}

fn the_hex_field_and_the_rows_under_the_area_stand_as_in_photoshop(look: Look, parts: &FullParts) {
    let FullParts { area, ref radios, ref fields, hex, hash, web, sample, .. } = *parts;
    let first_left = fields.iter().map(|f| f.left()).fold(f32::MAX, f32::min);
    let first_radio = radios.iter().map(|r| r.left()).fold(f32::MAX, f32::min);
    assert!(hash.left() >= first_radio - SLACK && hash.right() <= first_left, "{look:?}: the # stands in the radio column: {hash:?}");
    assert!(hex.left() > hash.right() && hex.left() < first_left, "{look:?}: the hex field starts in the letter column: {hex:?}");

    assert!(web.top() >= area.bottom() && near(web.left(), area.left()), "{look:?}: Only Web Colors stands under the area at its start");
    assert!(sample.left() > web.right() && near(sample.center().y, web.center().y), "{look:?}: the screen-pick button ends Only Web Colors' row");
}

/// The Color Picker dialog takes the picker's size, its buttons in the picker's actions cell over the second field
/// group, no end column beside it: in Photoshop's proportions, about twice as wide as the area and one and a half
/// times as tall.
#[trial]
fn the_color_picker_dialog_stands_its_buttons_over_the_second_group_in_photoshops_proportions() {
    for look in LOOKS {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.density(look.0).theme_id(ThemeId::parse(look.1).expect("a theme id")).room(vec2(1200.0, 900.0));
        dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", Srgba::rgb(0.2, 0.4, 0.6)));
        fixture.idle(6);
        let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the dialog shows {label}")).rect;
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog").rect;
        let (area, ok, cancel, add) = (rect("Saturation and brightness"), rect("OK"), rect("Cancel"), rect("Add to Swatches"));
        let radios: Vec<Rect> = fixture.by_role(Role::RADIO_BUTTON).into_iter().map(|t| t.rect).collect();
        let fields: Vec<Rect> = fixture.by_role(Role::SPIN_BUTTON).into_iter().map(|t| t.rect).collect();
        let second = radios.iter().map(|r| r.left()).fold(f32::MIN, f32::max);
        assert!(ok.bottom() <= cancel.top() && cancel.bottom() <= add.top(), "{look:?}: OK, Cancel, then Add to Swatches");
        assert!(near(ok.left(), second), "{look:?}: the buttons start at the second group's edge: {ok:?} against {second}");
        assert!(fields.iter().all(|f| f.top() >= add.bottom()), "{look:?}: the groups start under the buttons");
        assert!(ok.right() <= dialog.right() && dialog.right() - ok.right() < ok.width(), "{look:?}: no button column stands beside the body");
        let wide = dialog.width() / area.width();
        let tall = dialog.height() / area.width();
        assert!((1.9..=2.3).contains(&wide), "{look:?}: the dialog is about twice as wide as the area: {wide}");
        assert!((1.4..=1.8).contains(&tall), "{look:?}: and about one and a half times as tall: {tall}");
    }
}

#[trial]
fn a_picker_channel_label_scrubs_while_its_number_is_focused() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    let start = Srgba::from_hex("#607080").expect("a valid starting color");
    dialogs.borrow_mut().open(ColorPickerDialog::foreground(start).web_colors_remembered(false));
    fixture.settle();

    let red = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Red"))
        .expect("the picker shows a Red field");
    fixture.click(&red).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), red.node);
    let color = || dialogs.borrow().get::<ColorPickerDialog>().and_then(ColorPickerDialog::current).expect("the picker has a color").color;
    fixture.drag(&red, vec2(-16.0, 0.0)).settle();
    assert_eq!(color(), start, "dragging the focused value still selects text");

    let label = fixture.texts().iter().find(|run| run.text == "R:").expect("the Red channel label is painted").rect.center();
    fixture.drag_at(label, vec2(32.0, 0.0)).settle();
    let scrubbed = color();
    assert!(scrubbed.r > start.r, "dragging the label adjusts the focused channel");
    assert_eq!([scrubbed.g, scrubbed.b], [start.g, start.b]);

    fixture.click(&red).key(Key::A, Modifiers::COMMAND).type_text("106").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(color().to_hex(), "#6a7080", "the number still accepts typed edits");
}

/// Placement belongs to the opt-in key, independently of the picker ID and its answer.
#[trial]
fn the_hosted_color_picker_remembers_dragged_placement_across_answers_and_clamps_it() {
    const PLACEMENT: SaveKey = SaveKey::new("craft_color_ui.test_picker_placement");
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let window = vec2(1500.0, 1000.0);
    fixture.window(window);
    let color = Srgba::rgb(1.0, 0.0, 0.0);
    let rect = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().expect("the picker is shown").rect;
    let drag = |fixture: &mut Fixture, title: &str, by: egui::Vec2| {
        let before = rect(fixture);
        let from = fixture.texts().iter().find(|run| run.text == title).expect("the title is painted").rect.center();
        fixture.drag_at(from, by).settle();
        let moved = rect(fixture);
        let shift = moved.min - before.min;
        assert!(shift.x > by.x / 2.0 && shift.y > by.y / 2.0, "the picker follows a real title drag: {before:?} to {moved:?}");
        assert!((moved.size() - before.size()).length() < 1.0, "the move keeps the picker size");
        moved
    };

    let foreground = dialogs.borrow_mut().open(ColorPickerDialog::foreground(color).remember_placement(PLACEMENT));
    fixture.settle();
    let accepted = drag(&mut fixture, "Color Picker (Foreground Color)", vec2(180.0, 120.0));
    let ok = fixture.by_label("OK").expect("the picker shows OK");
    fixture.click(&ok).settle();
    let answer = dialogs.borrow_mut().take_by_id::<ColorPickerDialog>(foreground);
    assert!(matches!(answer, Some(DialogResult::Ok(answer)) if answer.key == "foreground"));

    let background = dialogs.borrow_mut().open(ColorPickerDialog::background(color).web_colors_remembered(false).remember_placement(PLACEMENT));
    assert_ne!(foreground, background);
    fixture.settle();
    assert!(rect(&fixture).min.distance(accepted.min) < 1.0, "the other ID opens where OK left the picker");
    let cancelled = drag(&mut fixture, "Color Picker (Background Color)", vec2(95.0, 70.0));
    let cancel = fixture.by_label("Cancel").expect("the picker shows Cancel");
    fixture.click(&cancel).settle();
    assert!(matches!(dialogs.borrow_mut().take_by_id::<ColorPickerDialog>(background), Some(DialogResult::Cancel)));

    let unkeyed = dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill Color", color));
    fixture.settle();
    assert!(rect(&fixture).min.distance(cancelled.min) > 50.0, "a picker without the key keeps its ordinary placement");
    assert!(dialogs.borrow_mut().cancel_by_id(fixture.ctx(), unkeyed));
    fixture.settle();

    let reopen = dialogs.borrow_mut().open(ColorPickerDialog::foreground(color).remember_placement(PLACEMENT));
    fixture.settle();
    assert!(rect(&fixture).min.distance(cancelled.min) < 1.0, "Cancel kept the final drag and the unkeyed picker did not replace it");
    assert!(dialogs.borrow_mut().cancel_by_id(fixture.ctx(), reopen));
    fixture.settle();

    let smaller = cancelled.max.to_vec2() - vec2(70.0, 60.0);
    fixture.window(smaller).settle();
    dialogs.borrow_mut().open(ColorPickerDialog::background(color).remember_placement(PLACEMENT));
    fixture.settle();
    let clamped = rect(&fixture);
    assert!(
        clamped.left() >= 0.0 && clamped.top() >= 0.0 && clamped.right() <= smaller.x + 1.0 && clamped.bottom() <= smaller.y + 1.0,
        "{clamped:?}"
    );
    assert!(clamped.min.distance(cancelled.min) > 35.0, "the smaller viewport requires the picker to move");
    assert!((clamped.size() - cancelled.size()).length() < 1.0, "clamping keeps the picker size");
}

/// The Color Swatches button switches the dialog to the swatch view, which marks the cell of the current colour; a click
/// on another cell is an edit that OK answers. A remembered library past the end shows the last library, and an empty
/// library shows the notice.
#[trial]
fn the_color_picker_dialogs_swatch_view_marks_the_current_colour_and_a_pick_is_an_edit() {
    let (red, blue, green) = (Srgba::rgb(1.0, 0.0, 0.0), Srgba::rgb(0.0, 0.0, 1.0), Srgba::rgb(0.0, 1.0, 0.0));
    let library = |name: &'static str, swatches: &[(&'static str, Srgba)]| {
        PickerLibrary::new(name, swatches.iter().map(|(name, color)| (Label::from(*name), *color)).collect())
    };
    let open = |libraries: Vec<PickerLibrary>| {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        let dialog = ColorPickerDialog::new("fill", "Fill", red).swatch_view(PickerSwatches::new(libraries, "No swatches"));
        dialogs.borrow_mut().open(dialog);
        fixture.idle(6);
        (dialogs, fixture)
    };
    let id = dialog_id(("color-picker", "fill"));

    let (dialogs, mut fixture) = open(vec![library("Basic", &[("Red", red), ("Blue", blue)])]);
    let toggle = fixture.by_label("Color Swatches").expect("the dialog shows the Color Swatches button");
    fixture.click(&toggle).idle(4);
    let selected = |fixture: &Fixture, name: &str| {
        let cell = fixture.by_label(name).unwrap_or_else(|| panic!("the swatch view shows {name}"));
        fixture.tree().selected_of(cell.node).unwrap_or(false)
    };
    assert!(selected(&fixture, "Red"), "the cell equal to the current colour is marked");
    assert!(!selected(&fixture, "Blue"), "and no other");
    let blue_cell = fixture.by_label("Blue").expect("the blue cell");
    fixture.click(&blue_cell).idle(4);
    let current = dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current()).map(|picked| picked.color.to_hex());
    assert_eq!(current, Some(blue.to_hex()), "a click on a cell edits the colour");
    let ctx = fixture.ctx().clone();
    assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx));
    let answered = dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).map(|result| result.picked.color.to_hex());
    assert_eq!(answered, Some(blue.to_hex()), "OK answers the picked colour");

    let (dialogs, mut fixture) = open(vec![library("Basic", &[("Red", red)]), library("Spare", &[("Green", green)])]);
    let ctx = fixture.ctx().clone();
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatches", serde_json::json!(true)), Ok(()));
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "library", serde_json::json!(9)), Ok(()));
    fixture.idle(4);
    assert!(fixture.by_label("Green").is_some(), "a library past the end shows the last library");

    let (dialogs, mut fixture) = open(vec![library("Empty", &[])]);
    let ctx = fixture.ctx().clone();
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatches", serde_json::json!(true)), Ok(()));
    fixture.idle(4);
    assert!(fixture.texts().iter().any(|run| run.text == "No swatches"), "an empty library shows the notice");
}

/// A library with more swatches than one row of the dialog holds wraps them into rows inside the dialog, at interface
/// scales 1 and 2: the dialog is as wide as it is for a short library and stays inside the window, every swatch lies
/// inside the dialog, and a click on the last swatch picks it.
#[trial]
fn the_color_picker_dialogs_swatch_view_wraps_a_long_library_inside_the_dialog() {
    const COUNT: u16 = 120;
    let swatches: Vec<(Label, Srgba)> = (0..COUNT)
        .map(|i| {
            let t = f32::from(i) / f32::from(COUNT);
            (Label::from(format!("Swatch {i}")), Srgba::rgb(t, 0.5, 1.0 - t))
        })
        .collect();
    let last = swatches.last().map(|(_, color)| *color).expect("a swatch");
    let id = dialog_id(("color-picker", "fill"));
    let room = vec2(900.0, 1000.0);
    for scale in [1.0, 2.0] {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(room).scale(Scale::new(scale));
        let libraries = vec![PickerLibrary::new("Few", vec![(Label::from("Red"), SWATCH_RED)]), PickerLibrary::new("Many", swatches.clone())];
        let dialog = ColorPickerDialog::new("fill", "Fill", SWATCH_RED).swatch_view(PickerSwatches::new(libraries, "No swatches"));
        dialogs.borrow_mut().open(dialog);
        fixture.idle(6);
        let ctx = fixture.ctx().clone();
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatches", serde_json::json!(true)), Ok(()));
        fixture.idle(6);
        let few = fixture.by_role(Role::DIALOG).first().expect("the dialog").rect;
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "library", serde_json::json!(1)), Ok(()));
        fixture.idle(30);
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog").rect;
        assert!(near(dialog.width(), few.width()), "scale {scale}: a long library keeps the dialog's width: {dialog:?} against {few:?}");
        assert!(
            Rect::from_min_size(egui::Pos2::ZERO, room).expand(SLACK).contains_rect(dialog),
            "scale {scale}: the dialog {dialog:?} stays inside the window"
        );
        let table = fixture.by_role(Role::LIST_BOX).first().expect("the swatch table").rect;
        assert!(dialog.expand(SLACK).contains_rect(table), "scale {scale}: the swatch table {table:?} lies inside the dialog {dialog:?}");
        let first = fixture.by_label("Swatch 0").expect("the first swatch").rect;
        let end = fixture.by_label(&format!("Swatch {}", COUNT - 1)).expect("the last swatch");
        assert!(dialog.expand(SLACK).contains_rect(end.rect), "scale {scale}: the last swatch {:?} lies inside the dialog {dialog:?}", end.rect);
        assert!(end.rect.top() > first.bottom(), "scale {scale}: the swatches wrap into more than one row");
        let end = fixture.visible(&end).expect("the last swatch can be seen");
        fixture.click(&end).idle(4);
        assert_eq!(
            swatch_answer(&dialogs, &fixture),
            Some((last.to_hex(), Some(PickedSwatch::new(1, usize::from(COUNT - 1))))),
            "scale {scale}: a click on the last swatch picks it"
        );
    }
}

const SWATCH_RED: Srgba = Srgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
const SWATCH_BLUE: Srgba = Srgba { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };

/// A picker opened on red over two libraries, showing library 1: two swatches of one blue, and red.
fn swatch_picker() -> (Rc<RefCell<DialogHost>>, Fixture) {
    swatch_picker_with(|dialog| dialog)
}

/// [`swatch_picker`] with the dialog set up by `setup` before it opens.
fn swatch_picker_with(setup: impl FnOnce(ColorPickerDialog) -> ColorPickerDialog) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let (red, blue) = (SWATCH_RED, SWATCH_BLUE);
    let id = dialog_id(("color-picker", "fill"));
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    let libraries = vec![
        PickerLibrary::new("Basic", vec![(Label::from("Red"), red)]),
        PickerLibrary::new("Inks", vec![(Label::from("Blue A"), blue), (Label::from("Blue B"), blue), (Label::from("Ink Red"), red)]),
    ];
    let dialog = ColorPickerDialog::new("fill", "Fill", red).swatch_view(PickerSwatches::new(libraries, "No swatches"));
    dialogs.borrow_mut().open(setup(dialog));
    fixture.idle(6);
    let ctx = fixture.ctx().clone();
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatches", serde_json::json!(true)), Ok(()));
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "library", serde_json::json!(1)), Ok(()));
    fixture.idle(4);
    (dialogs, fixture)
}

/// OK on the picker: its colour and the swatch it names.
fn swatch_answer(dialogs: &Rc<RefCell<DialogHost>>, fixture: &Fixture) -> Option<(String, Option<PickedSwatch>)> {
    let ctx = fixture.ctx().clone();
    assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx));
    dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).map(|result| (result.picked.color.to_hex(), result.swatch))
}

/// OK names the swatch the colour was picked from, by its library and its place there, also among swatches of one
/// colour and for a click on the colour already held; a later change to the colour leaves it named by none.
#[trial]
fn the_color_picker_dialog_answers_the_swatch_its_colour_was_picked_from() {
    let (red, blue) = (SWATCH_RED, SWATCH_BLUE);
    let id = dialog_id(("color-picker", "fill"));
    let open = swatch_picker;
    let answer = swatch_answer;
    let click = |fixture: &mut Fixture, name: &str| {
        let cell = fixture.by_label(name).unwrap_or_else(|| panic!("the swatch view shows {name}"));
        fixture.click(&cell).idle(4);
    };

    let (dialogs, mut fixture) = open();
    click(&mut fixture, "Blue B");
    assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.picked_swatch()), Some(PickedSwatch::new(1, 1)));
    let selected = |fixture: &Fixture, name: &str| {
        let cell = fixture.by_label(name).unwrap_or_else(|| panic!("the swatch view shows {name}"));
        fixture.tree().selected_of(cell.node).unwrap_or(false)
    };
    assert!(selected(&fixture, "Blue B") && !selected(&fixture, "Blue A"), "the clicked one of two blue swatches is marked");
    assert_eq!(answer(&dialogs, &fixture), Some((blue.to_hex(), Some(PickedSwatch::new(1, 1)))), "the second of two blue swatches");

    let (dialogs, mut fixture) = open();
    click(&mut fixture, "Ink Red");
    assert_eq!(answer(&dialogs, &fixture), Some((red.to_hex(), Some(PickedSwatch::new(1, 2)))), "a click on the colour already held");

    let (dialogs, mut fixture) = open();
    click(&mut fixture, "Blue A");
    let ctx = fixture.ctx().clone();
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!("#00ff00")), Ok(()));
    fixture.idle(2);
    assert_eq!(answer(&dialogs, &fixture), Some(("#00ff00".to_owned(), None)), "a colour set after the click is no swatch's");

    let (dialogs, fixture) = open();
    assert_eq!(answer(&dialogs, &fixture), Some((red.to_hex(), None)), "the opening colour was picked from no swatch");
}

/// The Color Swatches view draws the colors the host gives, asked for by library and place, and a click on such a cell
/// picks the swatch's own color, which is also the cell's accessible value.
#[trial]
fn the_swatch_view_draws_the_hosts_colors_and_picks_its_own() {
    fn fills(shapes: &[egui::Shape], rect: Rect) -> Vec<egui::Color32> {
        let mut found = Vec::new();
        for shape in shapes {
            match shape {
                egui::Shape::Vec(inner) => found.extend(fills(inner, rect)),
                egui::Shape::Rect(painted) if rect.expand(SLACK).contains_rect(painted.rect) => found.push(painted.fill),
                _ => {}
            }
        }
        found
    }
    let muted = Srgba::rgb(0.2, 0.25, 0.5);
    let (dialogs, mut fixture) = swatch_picker_with(move |dialog| dialog.swatches_drawn(move |at| (at == PickedSwatch::new(1, 1)).then_some(muted)));
    let shapes = fixture.frame_shapes();
    let cell = |fixture: &Fixture, name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("the swatch view shows {name}"));
    let paints = |name: &str, color: Srgba| fills(&shapes, cell(&fixture, name).rect).contains(&egui::Color32::from(color));
    assert!(paints("Blue B", muted) && !paints("Blue B", SWATCH_BLUE), "the swatch the host gives a color draws it");
    assert!(paints("Blue A", SWATCH_BLUE) && !paints("Blue A", muted), "another swatch of the same color draws its own");
    let target = cell(&fixture, "Blue B");
    assert_eq!(fixture.tree().value_of(target.node), Some(SWATCH_BLUE.to_hex().as_str()));
    fixture.click(&target).idle(4);
    assert_eq!(swatch_answer(&dialogs, &fixture), Some((SWATCH_BLUE.to_hex(), Some(PickedSwatch::new(1, 1)))), "OK answers the swatch's own color");
}

/// Automation picks a swatch by its place, as a click does, is refused a place the view does not have, and clears the
/// pick with null; a refused batch of fields leaves the colour, the pick and the library as they were.
#[trial]
fn automation_picks_a_color_picker_swatch_and_a_refused_batch_restores_the_pick() {
    let (red, blue) = (SWATCH_RED, SWATCH_BLUE);
    let id = dialog_id(("color-picker", "fill"));
    let open = swatch_picker;
    let answer = swatch_answer;
    let (dialogs, fixture) = open();
    let ctx = fixture.ctx().clone();
    for bad in [serde_json::json!([1, 3]), serde_json::json!([2, 0]), serde_json::json!([1]), serde_json::json!([1, 0.5]), serde_json::json!("1,1")] {
        assert!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatch", bad.clone()).is_err(), "{bad} is refused");
    }
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatch", serde_json::json!([1.0, 1.0])), Ok(()), "a zero fraction is a whole number");
    let fields = dialogs.borrow().get::<ColorPickerDialog>().and_then(StackDialog::json_fields);
    assert_eq!(fields.as_ref().map(|f| f["swatch"].clone()), Some(serde_json::json!([1, 1])), "the fields report the picked swatch");
    assert_eq!(answer(&dialogs, &fixture), Some((blue.to_hex(), Some(PickedSwatch::new(1, 1)))), "a swatch picked by automation");

    let (dialogs, fixture) = open();
    let ctx = fixture.ctx().clone();
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatch", serde_json::json!([1, 1])), Ok(()));
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatch", serde_json::Value::Null), Ok(()));
    assert_eq!(dialog_field(&dialogs, "swatch"), Some(serde_json::Value::Null));
    assert_eq!(answer(&dialogs, &fixture), Some((blue.to_hex(), None)), "clearing the pick keeps its colour");

    for picked in [None, Some(PickedSwatch::new(1, 1))] {
        let (dialogs, fixture) = open();
        let ctx = fixture.ctx().clone();
        if let Some(swatch) = picked {
            assert_eq!(dialogs.borrow_mut().get_mut::<ColorPickerDialog>().expect("the picker").pick_swatch(swatch), Some(()));
        }
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "library", serde_json::json!(0)), Ok(()));
        let before = dialogs.borrow().get::<ColorPickerDialog>().and_then(StackDialog::json_fields);
        let current = dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current());
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let edits = [
                ("color".to_owned(), serde_json::json!("#00ff00")),
                ("swatch".to_owned(), serde_json::json!([0, 0])),
                ("library".to_owned(), serde_json::json!(1)),
            ];
            let mut fields: Vec<_> = order.into_iter().map(|index| edits[index].clone()).collect();
            fields.push(("swatch".to_owned(), serde_json::json!([2, 0])));
            assert!(dialogs.borrow_mut().set_json_fields(&ctx, id, &fields).is_err());
            assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(StackDialog::json_fields), before);
            assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current()), current);
        }
        let color = if picked.is_some() { blue } else { red };
        assert_eq!(answer(&dialogs, &fixture), Some((color.to_hex(), picked)), "a refused batch restores the earlier pick");
    }
}

#[trial]
fn a_refused_hdr_picker_batch_restores_exact_color_and_swatch() {
    use craft_theme::FloatRgbModel;
    let ctx = egui::Context::default();
    let color = Srgba::rgb(1e-8, 2.5, -0.25).with_alpha(0.37);
    let swatch = PickedSwatch::new(0, 0);
    let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("HDR"), color)])];
    let mut dialog = ColorPickerDialog::new("float", "Float", SWATCH_RED)
        .working_rgb(FloatRgbModel::raw())
        .web_colors_remembered(false)
        .swatch_view(PickerSwatches::new(libraries, "No swatches"));
    assert_eq!(dialog.pick_swatch(swatch), Some(()));
    let before = dialog.json_fields().expect("the picker fields");
    assert_eq!(before["color"], serde_json::json!(color.to_rgb_array()));
    assert_eq!(before["swatch"], serde_json::json!([0, 0]));

    let fields = [("color".to_owned(), serde_json::json!([3.5, 0.2345678, -0.5])), ("swatch".to_owned(), serde_json::json!([0, 1]))];
    let refusal = dialog.set_json_fields(&ctx, &fields).expect_err("the invalid swatch refuses the batch");
    assert!(refusal.starts_with("`swatch`"), "the preceding RGB array must be accepted: {refusal}");
    assert_eq!(dialog.json_fields(), Some(before));
    let answer = dialog.confirm(&ctx).expect("an OK answer after rollback");
    assert_eq!(answer.picked.color, color);
    assert_eq!(answer.swatch, Some(swatch));
}

/// A tabbed picker shows no swatch view, so it refuses a swatch pick and keeps its colour.
#[trial]
fn a_tabbed_color_picker_refuses_swatch_picks() {
    let red = SWATCH_RED;
    let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Blue"), SWATCH_BLUE)])];
    let mut dialog = ColorPickerDialog::new("fill", "Fill", red)
        .layout(ColorPickerDialogLayout::Tabbed)
        .swatch_view(PickerSwatches::new(libraries, "No swatches"));
    let before = dialog.json_fields();
    assert_eq!(dialog.pick_swatch(PickedSwatch::new(0, 0)), None);
    assert_eq!(dialog.json_fields(), before);
    assert!(dialog.set_json_field(&egui::Context::default(), "swatch", serde_json::json!([0, 0])).is_err());
    assert_eq!(dialog.json_fields(), before);
    assert_eq!(dialog.current(), Some(PickedColor::rgb(red)));
    assert_eq!(dialog.picked_swatch(), None);

    let mut dialog = dialog.layout(ColorPickerDialogLayout::Full);
    assert_eq!(dialog.pick_swatch(PickedSwatch::new(0, 0)), Some(()));
    let dialog = dialog.layout(ColorPickerDialogLayout::Tabbed);
    assert_eq!(dialog.current(), Some(PickedColor::rgb(SWATCH_BLUE)));
    assert_eq!(dialog.picked_swatch(), None);
}

/// A refused batch of fields set before the dialog first runs leaves it as it was, and its start runs later as usual.
#[trial]
fn a_refused_color_picker_batch_restores_state_before_startup() {
    let opened = Srgba::from_hex("#123456").expect("a color outside the web colors");
    let snapped = Srgba::from_hex("#003366").expect("the nearest web color");
    let id = dialog_id(("color-picker", "fill"));
    for render in [false, true] {
        for picked in [None, Some(PickedSwatch::new(1, 0))] {
            let dialogs = Rc::new(RefCell::new(DialogHost::new()));
            let shown = Rc::clone(&dialogs);
            let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
            fixture.room(vec2(900.0, 700.0));
            fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "swatch-batch-test", name: "Picker test", version: "0" }).build()));
            fixture.idle(1);
            let ctx = fixture.ctx().clone();
            dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", SWATCH_RED));
            assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "webColors", serde_json::json!(true)), Ok(()));
            assert_eq!(swatch_answer(&dialogs, &fixture), Some((SWATCH_RED.to_hex(), None)));

            let libraries = vec![
                PickerLibrary::new("Basic", vec![(Label::from("Red"), SWATCH_RED)]),
                PickerLibrary::new("Inks", vec![(Label::from("Blue"), SWATCH_BLUE)]),
            ];
            let request = craft_ui::runtime::requests::ColorRequest::new("fill", opened).on_swatches();
            let mut dialog =
                ColorPickerDialog::from_request(request).tab(ColorPickerTab::Custom).swatch_view(PickerSwatches::new(libraries, "No swatches"));
            if let Some(swatch) = picked {
                assert_eq!(dialog.pick_swatch(swatch), Some(()));
            }
            let before = dialog.json_fields();
            let current = dialog.current();
            assert!(dialog.set_json_field(&ctx, "swatch", serde_json::json!([2, 0])).is_err());
            assert_eq!(dialog.json_fields(), before);
            assert_eq!(dialog.opening(), Some(PickedColor::rgb(opened)));
            assert_eq!(dialog.current(), current);
            assert_eq!(dialog.picked_swatch(), picked);
            let fields = [("swatch".to_owned(), serde_json::json!([0, 0])), ("swatch".to_owned(), serde_json::json!([2, 0]))];
            assert!(dialog.set_json_fields(&ctx, &fields).is_err());
            assert_eq!(dialog.json_fields(), before);
            assert_eq!(dialog.opening(), Some(PickedColor::rgb(opened)));
            assert_eq!(dialog.current(), current);
            assert_eq!(dialog.picked_swatch(), picked);

            dialogs.borrow_mut().open(dialog);
            if render {
                fixture.idle(6);
                assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.opening()), Some(PickedColor::rgb(snapped)));
            }
            let color = if picked.is_some() { SWATCH_BLUE } else { snapped };
            assert_eq!(swatch_answer(&dialogs, &fixture), Some((color.to_hex(), picked)), "startup runs after a refused batch");
            dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", SWATCH_RED));
            fixture.idle(6);
            assert_eq!(dialog_field(&dialogs, "tab"), Some(serde_json::json!("custom")));
            assert_eq!(dialog_field(&dialogs, "swatches"), Some(serde_json::json!(true)));
            assert_eq!(dialog_field(&dialogs, "library"), Some(serde_json::json!(usize::from(picked.is_some()))));
        }
    }
}

/// Restoring the opening color clears an equal-color swatch selection.
#[trial]
fn restoring_the_current_color_clears_the_picked_swatch() {
    let (dialogs, mut fixture) = swatch_picker();
    let red = fixture.by_label("Ink Red").expect("the opening color's swatch");
    fixture.click(&red).idle(4);
    assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.picked_swatch()), Some(PickedSwatch::new(1, 2)));
    let models = fixture.by_label("Color Models").expect("the model view button");
    fixture.click(&models).idle(4);
    let restore = fixture.by_label("Restore current color").expect("the compare block's current half");
    fixture.click(&restore).idle(4);
    assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.picked_swatch()), None);
    assert_eq!(swatch_answer(&dialogs, &fixture), Some((SWATCH_RED.to_hex(), None)));
}

/// The numbers the picker's fields named `names` show.
fn field_numbers(fixture: &Fixture, names: &[&str]) -> Vec<f64> {
    let tree = fixture.tree();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let number = |name: &&str| {
        let field = fields.iter().find(|field| tree.name_of(field.node) == Some(*name)).unwrap_or_else(|| panic!("the {name} field"));
        tree.numeric_of(field.node).and_then(|numeric| numeric.value).unwrap_or_else(|| panic!("{name} shows a number"))
    };
    names.iter().map(number).collect()
}

/// Model values the host gives with a color stay in their fields, although the dialog's own converter gives the color
/// other ones, and an edit of one field leaves the other fields as they are. This holds for a clicked swatch, a swatch
/// picked by automation, the opening color and a color the host sets.
#[trial]
fn host_model_values_stay_in_the_fields_and_through_an_edit() {
    let id = dialog_id(("color-picker", "fill"));
    let swatch = PickedSwatch::new(1, 1);
    let cases: [(ModelValues, &[&str]); 2] = [
        (ModelValues::new("cmyk", &[10.0, 20.0, 30.0, 40.0]), &["Cyan", "Magenta", "Yellow", "Black"]),
        (ModelValues::new(LabModel.id(), &[40.0, 20.0, -30.0]), &["Lightness", "Green-red", "Blue-yellow"]),
    ];
    for (values, names) in cases {
        for way in ["click", "automation", "opening", "set"] {
            let (dialogs, mut fixture) = swatch_picker_with(|dialog| match way {
                "opening" => dialog.kept(values),
                _ => dialog.swatch_values(move |at| (at == swatch).then_some(values)),
            });
            let ctx = fixture.ctx().clone();
            match way {
                "click" => {
                    let cell = fixture.by_label("Blue B").expect("the swatch view shows Blue B");
                    fixture.click(&cell).idle(4);
                }
                "automation" => {
                    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatch", serde_json::json!([1, 1])), Ok(()));
                    // A refused batch puts the pick back with its values.
                    let refused = [("swatch".to_owned(), serde_json::json!([1, 0])), ("swatch".to_owned(), serde_json::json!([2, 0]))];
                    assert!(dialogs.borrow_mut().set_json_fields(&ctx, id, &refused).is_err());
                }
                "set" => {
                    let picked = PickedColor::in_model(SWATCH_BLUE, values);
                    dialogs.borrow_mut().get_mut::<ColorPickerDialog>().expect("the picker").set_color(picked);
                }
                _ => {}
            }
            let color = if way == "opening" { SWATCH_RED } else { SWATCH_BLUE };
            let current = |dialogs: &Rc<RefCell<DialogHost>>| dialogs.borrow().get::<ColorPickerDialog>().and_then(ColorPickerDialog::current);
            assert_eq!(current(&dialogs), Some(PickedColor::in_model(color, values)), "{way}: the color comes with its values");

            assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatches", serde_json::json!(false)), Ok(()));
            fixture.idle(4);
            let mut expected: Vec<f64> = values.values.iter().take(names.len()).map(|value| f64::from(*value)).collect();
            assert_eq!(field_numbers(&fixture, names), expected, "{way}: the {} fields show the values given", values.model);

            let tree = fixture.tree();
            let first = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|field| tree.name_of(field.node) == Some(names[0])).expect("a field");
            fixture.click(&first).key(Key::A, Modifiers::COMMAND).type_text("50").key(Key::Tab, Modifiers::NONE).settle();
            expected[0] = 50.0;
            assert_eq!(field_numbers(&fixture, names), expected, "{way}: an edit of {} leaves the other fields", names[0]);
            let edited = current(&dialogs).and_then(|picked| picked.model).expect("the edited values");
            let kept: Vec<f64> = edited.values.iter().take(names.len()).map(|value| f64::from(*value)).collect();
            assert_eq!((edited.model, kept), (values.model, expected), "{way}: OK would answer the values shown");
        }
    }
}

#[trial]
fn custom_tab_keeps_host_hsb_values_through_an_edit() {
    let values = ModelValues::new("hsb", &[180.0, 60.0, 70.0]);
    let names = ["Hue", "Saturation", "Brightness"];
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    let dialog = ColorPickerDialog::new("fill", "Fill", SWATCH_RED).layout(ColorPickerDialogLayout::Tabbed).tab(ColorPickerTab::Custom);
    dialogs.borrow_mut().open(dialog);
    fixture.idle(6);
    let ctx = fixture.ctx().clone();
    let id = dialog_id(("color-picker", "fill"));
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "model", serde_json::json!("hsb")), Ok(()));
    dialogs.borrow_mut().get_mut::<ColorPickerDialog>().expect("the picker").set_color(PickedColor::in_model(SWATCH_BLUE, values));
    fixture.idle(4);
    assert_ne!(values, HsbModel.from_srgb(SWATCH_BLUE));
    assert_eq!(field_numbers(&fixture, &names), [180.0, 60.0, 70.0]);

    let saturation = channel_field(&fixture, "Saturation");
    fixture.click(&saturation).key(Key::A, Modifiers::COMMAND).type_text("45").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(field_numbers(&fixture, &names), [180.0, 45.0, 70.0]);
    let current = dialogs.borrow().get::<ColorPickerDialog>().and_then(ColorPickerDialog::current).expect("the edited color");
    assert_eq!(current.model, Some(ModelValues::new("hsb", &[180.0, 45.0, 70.0])));
}

#[trial]
fn a_web_color_edit_drops_cmyk_swatch_values() {
    use craft_cms::convert::CmykConverter;
    use craft_color_ui::{CmykModel, web_safe};

    let swatch = PickedSwatch::new(1, 1);
    let values = ModelValues::new("cmyk", &[10.0, 20.0, 30.0, 40.0]);
    let (dialogs, mut fixture) = swatch_picker_with(|dialog| dialog.swatch_values(move |at| (at == swatch).then_some(values)));
    let cell = fixture.by_label("Blue B").expect("the swatch view shows Blue B");
    fixture.click(&cell).idle(4);
    let ctx = fixture.ctx().clone();
    let id = dialog_id(("color-picker", "fill"));
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "webColors", serde_json::json!(true)), Ok(()));
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatches", serde_json::json!(false)), Ok(()));
    fixture.idle(4);
    let current = dialogs.borrow().get::<ColorPickerDialog>().and_then(ColorPickerDialog::current);
    assert_eq!(current, Some(PickedColor::in_model(SWATCH_BLUE, values)));
    assert_eq!(field_numbers(&fixture, &["Cyan", "Magenta", "Yellow", "Black"]), [10.0, 20.0, 30.0, 40.0]);

    let cmyk = CmykModel::new(CmykConverter::coated().clone());
    let unsnapped = cmyk.to_srgb(&[50.0, 20.0, 30.0, 40.0]);
    let snapped = Srgba::from_rgb_array(web_safe(unsnapped.to_rgb_array()));
    assert!(!unsnapped.same_rgb8(snapped), "the Cyan edit needs a web snap");
    let cyan = channel_field(&fixture, "Cyan");
    fixture.click(&cyan).key(Key::A, Modifiers::COMMAND).type_text("50").key(Key::Tab, Modifiers::NONE).settle();
    assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx));
    let answer = dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).expect("an OK answer");
    assert_eq!(answer.picked, PickedColor::rgb(snapped));
}

#[trial]
fn refused_swatches_leave_the_earlier_pick_and_its_values() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use craft_theme::FloatRgbModel;

    let values = ModelValues::new("cmyk", &[10.0, 20.0, 30.0, 40.0]);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let infinite = Srgba::rgb(f32::INFINITY, 0.0, 0.0);
    let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Blue"), SWATCH_BLUE), (Label::from("Infinite"), infinite)])];
    let mut dialog = ColorPickerDialog::new("fill", "Fill", SWATCH_RED)
        .working_rgb(FloatRgbModel::raw())
        .swatch_view(PickerSwatches::new(libraries, "No swatches"))
        .swatch_values(move |_| {
            seen.fetch_add(1, Ordering::Relaxed);
            Some(values)
        });
    let swatch = PickedSwatch::new(0, 0);
    assert_eq!(dialog.pick_swatch(swatch), Some(()));
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    let missing = PickedSwatch::new(0, 2);
    assert_eq!(dialog.pick_swatch(missing), None);
    assert_eq!(dialog.restore_swatch(missing), None);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let picked = Some(PickedColor::in_model(SWATCH_BLUE, values));
    assert_eq!(dialog.current(), picked);
    assert_eq!(dialog.picked_swatch(), Some(swatch));

    assert_eq!(dialog.pick_swatch(PickedSwatch::new(0, 1)), None);
    assert_eq!(dialog.current(), picked);
    assert_eq!(dialog.picked_swatch(), Some(swatch));
}

/// Model values that are no numbers do not count as an edit of the color on the frames after the pick.
#[trial]
fn a_swatch_whose_values_are_no_numbers_stays_picked() {
    let values = ModelValues::new("cmyk", &[f32::NAN, 20.0, 30.0, 40.0]);
    let (dialogs, mut fixture) = swatch_picker_with(|dialog| dialog.swatch_values(move |_| Some(values)));
    let cell = fixture.by_label("Blue B").expect("the swatch view shows Blue B");
    fixture.click(&cell).idle(4);
    let (picked, current) = {
        let host = dialogs.borrow();
        let dialog = host.get::<ColorPickerDialog>().expect("the picker");
        (dialog.picked_swatch(), dialog.current().map(|picked| (picked.color, picked.model)))
    };
    assert_eq!(picked, Some(PickedSwatch::new(1, 1)));
    assert_eq!(current, Some((SWATCH_BLUE, None)));
}

#[trial]
fn swatch_clicks_apply_the_bounded_working_rgb_model() {
    use craft_theme::FloatRgbModel;

    let values = ModelValues::new("cmyk", &[10.0, 20.0, 30.0, 40.0]);
    let wide = Srgba::rgb(2.0, 0.25, -0.5).with_alpha(0.75);
    let infinite = Srgba::rgb(f32::INFINITY, 0.0, 0.0);
    let libraries =
        vec![PickerLibrary::new("Inks", vec![(Label::from("Blue"), SWATCH_BLUE), (Label::from("Wide"), wide), (Label::from("Infinite"), infinite)])];
    let dialog = ColorPickerDialog::new("fill", "Fill", SWATCH_RED)
        .layout(ColorPickerDialogLayout::Full)
        .working_rgb(FloatRgbModel::bounded())
        .swatch_view(PickerSwatches::new(libraries, "No swatches"))
        .swatch_values(move |_| Some(values));
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    dialogs.borrow_mut().open(dialog);
    fixture.idle(6);
    let ctx = fixture.ctx().clone();
    let id = dialog_id(("color-picker", "fill"));
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatches", serde_json::json!(true)), Ok(()));
    fixture.idle(4);

    let click = |fixture: &mut Fixture, name: &str| {
        let cell = fixture.by_label(name).unwrap_or_else(|| panic!("the swatch view shows {name}"));
        fixture.click(&cell).idle(4);
    };
    let check = |index, picked| {
        let dialogs = dialogs.borrow();
        let dialog = dialogs.get::<ColorPickerDialog>().expect("the picker is open");
        assert_eq!(dialog.picked_swatch(), Some(PickedSwatch::new(0, index)));
        assert_eq!(dialog.current(), Some(picked));
    };
    let blue = PickedColor::in_model(SWATCH_BLUE, values);
    click(&mut fixture, "Blue");
    check(0, blue);

    click(&mut fixture, "Wide");
    let bounded = Srgba::rgb(1.0, 0.25, 0.0).with_alpha(0.75);
    check(1, PickedColor::rgb(bounded));

    click(&mut fixture, "Blue");
    check(0, blue);
    click(&mut fixture, "Infinite");
    check(0, blue);
}

/// Without the opening color in the compare block, a click on its current half sets the first color shown again, with
/// the model values the host gave for it, also after the host set another color.
#[trial]
fn restoring_the_first_color_shown_brings_its_model_values_back_to_the_fields() {
    let names = ["Cyan", "Magenta", "Yellow", "Black"];
    let inks = |first: f32| PickedColor::cmyk(SWATCH_BLUE, [first, 20.0, 30.0, 40.0]);
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    let mut dialog = ColorPickerDialog::new("fill", "Fill", SWATCH_RED).compare(false);
    dialog.set_color(inks(10.0));
    dialogs.borrow_mut().open(dialog);
    fixture.idle(6);
    dialogs.borrow_mut().get_mut::<ColorPickerDialog>().expect("the picker").set_color(inks(70.0));
    fixture.idle(4);
    assert_eq!(field_numbers(&fixture, &names), [70.0, 20.0, 30.0, 40.0]);
    let restore = fixture.by_label("Restore current color").expect("the compare block's current half");
    fixture.click(&restore).idle(4);
    assert_eq!(field_numbers(&fixture, &names), [10.0, 20.0, 30.0, 40.0]);
}

/// A swatch the host gives no model values for is picked as its color alone, also after one with values.
#[trial]
fn a_swatch_without_model_values_is_picked_as_its_color_alone() {
    let values = ModelValues::new("cmyk", &[10.0, 20.0, 30.0, 40.0]);
    let (dialogs, mut fixture) = swatch_picker_with(|dialog| dialog.swatch_values(move |at| (at == PickedSwatch::new(1, 1)).then_some(values)));
    for (name, picked) in [("Blue B", PickedColor::in_model(SWATCH_BLUE, values)), ("Blue A", PickedColor::rgb(SWATCH_BLUE))] {
        let cell = fixture.by_label(name).unwrap_or_else(|| panic!("the swatch view shows {name}"));
        fixture.click(&cell).idle(4);
        assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(ColorPickerDialog::current), Some(picked), "{name}");
    }
}

/// Opening model values leave a picked swatch's RGB-only result unchanged.
#[trial]
fn opening_model_values_do_not_change_a_picked_swatch() {
    let values = ModelValues::new("cmyk", &[0.0, 100.0, 100.0, 0.0]);
    let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Blue"), SWATCH_BLUE)])];
    let mut dialog = ColorPickerDialog::new("fill", "Fill", SWATCH_RED).swatch_view(PickerSwatches::new(libraries, "No swatches"));
    assert_eq!(dialog.pick_swatch(PickedSwatch::new(0, 0)), Some(()));
    let mut dialog = dialog.kept(values);
    assert_eq!(dialog.opening(), Some(PickedColor { color: SWATCH_RED, model: Some(values) }));
    assert_eq!(dialog.current(), Some(PickedColor::rgb(SWATCH_BLUE)));
    let result = dialog.confirm(&egui::Context::default()).expect("the selected swatch");
    assert_eq!(result.picked, PickedColor::rgb(SWATCH_BLUE));
    assert_eq!(result.swatch, Some(PickedSwatch::new(0, 0)));
}

#[trial]
fn restoring_a_swatch_before_kept_preserves_native_values_on_confirmation() {
    for values in [ModelValues::new("cmyk", &[0.0, 100.0, 0.0, 0.0]), ModelValues::new("lab", &[50.0, 150.0, -30.0])] {
        for color in [SWATCH_BLUE, SWATCH_RED] {
            let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Ink"), color)])];
            let mut dialog = ColorPickerDialog::new("fill", "Fill", SWATCH_RED).swatch_view(PickerSwatches::new(libraries, "No swatches"));
            let swatch = PickedSwatch::new(0, 0);
            assert_eq!(dialog.restore_swatch(swatch), Some(()));
            let fields = [("swatch".to_owned(), serde_json::json!([0, 0])), ("swatch".to_owned(), serde_json::json!([99, 0]))];
            let ctx = egui::Context::default();
            assert!(dialog.set_json_fields(&ctx, &fields).is_err());
            let mut dialog = dialog.kept(values);
            let native = PickedColor { color: SWATCH_RED, model: Some(values) };
            assert_eq!(dialog.current(), Some(native));
            assert_eq!(dialog.opening(), Some(native));
            let result = dialog.confirm(&ctx).unwrap();
            assert_eq!(result.picked, native);
            assert_eq!(result.swatch, Some(swatch));
            assert_eq!(dialog.pick_swatch(swatch), Some(()));
            assert_eq!(dialog.restore_swatch(swatch), Some(()));
            let mut dialog = dialog.kept(values);
            let result = dialog.confirm(&ctx).unwrap();
            assert_eq!(result.picked, PickedColor::rgb(color));
            assert_eq!(result.swatch, Some(swatch));
        }
    }
}

#[trial]
fn restoring_a_swatch_again_after_startup_keeps_values_until_a_color_edit() {
    for values in [ModelValues::new("cmyk", &[0.0, 100.0, 0.0, 0.0]), ModelValues::new("lab", &[50.0, 150.0, -30.0])] {
        for edit in [false, true] {
            let dialogs = Rc::new(RefCell::new(DialogHost::new()));
            let shown = Rc::clone(&dialogs);
            let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
            fixture.room(vec2(900.0, 700.0));
            fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "restore-swatch-repeat-test", name: "Picker test", version: "0" }).build()));
            fixture.idle(1);
            let ctx = fixture.ctx().clone();
            let id = dialog_id(("color-picker", "fill"));
            dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", SWATCH_RED));
            assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "webColors", serde_json::json!(true)), Ok(()));
            assert_eq!(swatch_answer(&dialogs, &fixture), Some((SWATCH_RED.to_hex(), None)));

            let ink = Srgba::from_hex("#123456").unwrap();
            let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Ink"), ink)])];
            let mut dialog = ColorPickerDialog::new("fill", "Fill", ink).swatch_view(PickerSwatches::new(libraries, "No swatches"));
            let swatch = PickedSwatch::new(0, 0);
            assert_eq!(dialog.restore_swatch(swatch), Some(()));
            assert_eq!(dialog.set_json_field(&ctx, "library", serde_json::json!(0)), Ok(()));
            assert_eq!(dialog.opening().unwrap().color.to_hex(), "#003366");
            assert_eq!(dialog.current(), Some(PickedColor::rgb(ink)));
            assert_eq!(dialog.restore_swatch(swatch), Some(()));
            if edit {
                assert_eq!(dialog.set_json_field(&ctx, "color", serde_json::json!(SWATCH_BLUE.to_hex())), Ok(()));
                assert_eq!(dialog.restore_swatch(swatch), Some(()));
            }
            let mut dialog = dialog.kept(values);
            let result = dialog.confirm(&ctx).unwrap();
            assert_eq!(result.picked, if edit { PickedColor::rgb(SWATCH_BLUE) } else { PickedColor { color: ink, model: Some(values) } });
            assert_eq!(result.swatch, Some(swatch));
        }
    }
}

#[trial]
fn restoring_a_swatch_preserves_native_values_and_later_edits_clear_it() {
    for values in [ModelValues::new("cmyk", &[0.0, 100.0, 0.0, 0.0]), ModelValues::new("lab", &[50.0, 150.0, -30.0])] {
        for edit in [false, true] {
            let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Blue"), SWATCH_BLUE)])];
            let mut dialog =
                ColorPickerDialog::new("fill", "Fill", SWATCH_RED).kept(values).swatch_view(PickerSwatches::new(libraries, "No swatches"));
            let opening = dialog.opening();
            let current = dialog.current();
            let swatch = PickedSwatch::new(0, 0);
            assert_eq!(dialog.restore_swatch(swatch), Some(()));
            assert_eq!(dialog.opening(), opening);
            assert_eq!(dialog.current(), current);
            assert_eq!(dialog.picked_swatch(), Some(swatch));
            let before = dialog.json_fields();
            for missing in [PickedSwatch::new(1, 0), PickedSwatch::new(0, 1), PickedSwatch::new(usize::MAX, usize::MAX)] {
                assert_eq!(dialog.restore_swatch(missing), None);
                assert_eq!(dialog.json_fields(), before);
                assert_eq!(dialog.current(), current);
                assert_eq!(dialog.opening(), opening);
            }
            let edited = PickedColor::rgb(SWATCH_BLUE);
            if edit {
                dialog.set_color(edited);
            }
            let result = dialog.confirm(&egui::Context::default()).unwrap();
            assert_eq!(result.picked, if edit { edited } else { current.unwrap() });
            assert_eq!(result.swatch, (!edit).then_some(swatch));
        }
    }
}

#[trial]
fn restored_swatch_identity_follows_working_rgb_conversion_and_later_picks() {
    use craft_theme::FloatRgbModel;
    for opening in [Srgba::rgb(2.0, 0.0, -0.25), Srgba::rgb(0.5, 0.0, 0.25)] {
        let opening = opening.with_alpha(0.37);
        let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Blue"), SWATCH_BLUE)])];
        let mut dialog = ColorPickerDialog::new("fill", "Fill", opening)
            .working_rgb(FloatRgbModel::raw())
            .web_colors_remembered(false)
            .swatch_view(PickerSwatches::new(libraries, "No swatches"));
        let swatch = PickedSwatch::new(0, 0);
        assert_eq!(dialog.restore_swatch(swatch), Some(()));
        let mut dialog = dialog.working_rgb(FloatRgbModel::bounded());
        let ctx = egui::Context::default();
        let answer = dialog.confirm(&ctx).unwrap();
        let expected = Srgba::rgb(opening.r.clamp(0.0, 1.0), opening.g, opening.b.clamp(0.0, 1.0)).with_alpha(opening.a);
        assert_eq!(answer.picked.color, expected);
        assert_eq!(answer.swatch, (expected == opening).then_some(swatch));
        assert_eq!(dialog.pick_swatch(swatch), Some(()));
        let answer = dialog.confirm(&ctx).unwrap();
        assert_eq!(answer.picked.color, SWATCH_BLUE);
        assert_eq!(answer.swatch, Some(swatch));
    }
}

#[trial]
fn restoring_a_swatch_rejects_unavailable_views_without_changing_color() {
    let mut absent = ColorPickerDialog::new("fill", "Fill", SWATCH_RED);
    let mut empty = ColorPickerDialog::new("fill", "Fill", SWATCH_RED).swatch_view(PickerSwatches::new(Vec::new(), "No swatches"));
    let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Blue"), SWATCH_BLUE)])];
    let mut tabbed = ColorPickerDialog::new("fill", "Fill", SWATCH_RED)
        .swatch_view(PickerSwatches::new(libraries, "No swatches"))
        .layout(ColorPickerDialogLayout::Tabbed);
    for dialog in [&mut absent, &mut empty, &mut tabbed] {
        let before = dialog.json_fields();
        assert_eq!(dialog.restore_swatch(PickedSwatch::new(0, 0)), None);
        assert_eq!(dialog.json_fields(), before);
        assert_eq!(dialog.current(), Some(PickedColor::rgb(SWATCH_RED)));
    }
}

#[trial]
fn restoring_a_swatch_before_startup_keeps_native_values_with_remembered_web_colors() {
    for render in [false, true] {
        for values in [ModelValues::new("cmyk", &[0.0, 100.0, 0.0, 0.0]), ModelValues::new("lab", &[50.0, 150.0, -30.0])] {
            let dialogs = Rc::new(RefCell::new(DialogHost::new()));
            let shown = Rc::clone(&dialogs);
            let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
            fixture.room(vec2(900.0, 700.0));
            fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "restore-swatch-start-test", name: "Picker test", version: "0" }).build()));
            fixture.idle(1);
            let ctx = fixture.ctx().clone();
            let id = dialog_id(("color-picker", "fill"));
            dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", SWATCH_RED));
            assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "webColors", serde_json::json!(true)), Ok(()));
            assert_eq!(swatch_answer(&dialogs, &fixture), Some((SWATCH_RED.to_hex(), None)));

            let ink = Srgba::from_hex("#123456").unwrap();
            let libraries = vec![
                PickerLibrary::new("Basic", vec![(Label::from("Red"), SWATCH_RED)]),
                PickerLibrary::new("Inks", vec![(Label::from("Ink"), ink)]),
            ];
            let mut dialog = ColorPickerDialog::new("fill", "Fill", ink).kept(values).swatch_view(PickerSwatches::new(libraries, "No swatches"));
            let current = dialog.current().unwrap();
            let swatch = PickedSwatch::new(1, 0);
            assert_eq!(dialog.restore_swatch(swatch), Some(()));
            dialogs.borrow_mut().open(dialog);
            if render {
                fixture.idle(6);
                let names: &[&str] =
                    if values.model == "cmyk" { &["Cyan", "Magenta", "Yellow", "Black"] } else { &["Lightness", "Green-red", "Blue-yellow"] };
                let given: Vec<f64> = values.values.iter().take(names.len()).map(|value| f64::from(*value)).collect();
                assert_eq!(field_numbers(&fixture, names), given, "the {} fields show the native values", values.model);
            }
            assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx));
            let result = dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).unwrap();
            assert_eq!(result.picked, current, "render={render}, model={}", values.model);
            assert_eq!(result.swatch, Some(swatch));
            dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", SWATCH_RED));
            fixture.idle(6);
            assert_eq!(dialog_field(&dialogs, "library"), Some(serde_json::json!(1)));
            assert_eq!(dialog_field(&dialogs, "webColors"), Some(serde_json::json!(true)));
        }
    }
}

/// A swatch picked before the dialog first runs keeps its colour through the Only Web Colors snap, and OK remembers its
/// library.
#[trial]
fn a_color_picker_swatch_picked_before_startup_survives_it() {
    let red = SWATCH_RED;
    let id = dialog_id(("color-picker", "fill"));
    let answer = swatch_answer;
    for render in [false, true] {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "swatch-start-test", name: "Picker test", version: "0" }).build()));
        fixture.idle(1);
        let ctx = fixture.ctx().clone();
        dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", red));
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "webColors", serde_json::json!(true)), Ok(()));
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "swatches", serde_json::json!(true)), Ok(()));
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "library", serde_json::json!(0)), Ok(()));
        assert_eq!(answer(&dialogs, &fixture), Some((red.to_hex(), None)));

        let ink = Srgba::from_hex("#123456").expect("a colour outside the web colours");
        let libraries =
            vec![PickerLibrary::new("Basic", vec![(Label::from("Red"), red)]), PickerLibrary::new("Inks", vec![(Label::from("Ink"), ink)])];
        let mut dialog = ColorPickerDialog::new("fill", "Fill", red).swatch_view(PickerSwatches::new(libraries, "No swatches"));
        assert_eq!(dialog.pick_swatch(PickedSwatch::new(1, 0)), Some(()));
        dialogs.borrow_mut().open(dialog);
        if render {
            fixture.idle(6);
        }
        assert_eq!(answer(&dialogs, &fixture), Some((ink.to_hex(), Some(PickedSwatch::new(1, 0)))), "startup keeps the direct pick");
        dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", red));
        fixture.idle(6);
        assert_eq!(dialog_field(&dialogs, "library"), Some(serde_json::json!(1)), "OK remembers the picked swatch's library");
    }
}

/// Replacing the swatch view before startup keeps the selected color and clears its swatch identity.
#[trial]
fn replacing_the_swatch_view_before_startup_preserves_the_selected_color() {
    for render in [false, true] {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "swatch-replace-test", name: "Picker test", version: "0" }).build()));
        fixture.idle(1);
        let ctx = fixture.ctx().clone();
        let id = dialog_id(("color-picker", "fill"));
        dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", SWATCH_RED));
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "webColors", serde_json::json!(true)), Ok(()));
        assert_eq!(swatch_answer(&dialogs, &fixture), Some((SWATCH_RED.to_hex(), None)));

        let ink = Srgba::from_hex("#123456").expect("a color outside the web colors");
        let libraries = vec![PickerLibrary::new("Inks", vec![(Label::from("Ink"), ink)])];
        let mut dialog = ColorPickerDialog::new("fill", "Fill", SWATCH_RED).swatch_view(PickerSwatches::new(libraries, "No swatches"));
        assert_eq!(dialog.pick_swatch(PickedSwatch::new(0, 0)), Some(()));
        let dialog = dialog.swatch_view(PickerSwatches::new(Vec::new(), "No swatches"));
        assert_eq!(dialog.picked_swatch(), None);
        assert_eq!(dialog.current(), Some(PickedColor::rgb(ink)));
        dialogs.borrow_mut().open(dialog);
        if render {
            fixture.idle(6);
        }
        assert_eq!(swatch_answer(&dialogs, &fixture), Some((ink.to_hex(), None)));
    }
}

/// Sampling the selected swatch's color from the canvas clears its swatch identity.
#[trial]
fn an_equal_color_canvas_sample_clears_the_picked_swatch() {
    let (dialogs, mut fixture) = swatch_picker();
    let blue = fixture.by_label("Blue B").expect("the blue swatch");
    fixture.click(&blue);
    fixture.settle();
    assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.picked_swatch()), Some(PickedSwatch::new(1, 1)));
    let models = fixture.by_label("Color Models").expect("the model view button");
    fixture.click(&models);
    fixture.settle();
    dialogs.borrow_mut().get_mut::<ColorPickerDialog>().expect("the picker").requests().answer_eyedropper("fill", SWATCH_BLUE);
    fixture.settle();
    assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current()), Some(PickedColor::rgb(SWATCH_BLUE)));
    assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.picked_swatch()), None);
    assert_eq!(swatch_answer(&dialogs, &fixture), Some((SWATCH_BLUE.to_hex(), None)));
}

/// The Compact picker's width is set by the area and the strip, and its rows take that width; its popover is as wide
/// wherever the well stands and whatever the room.
#[trial]
fn the_compact_picker_is_as_wide_as_its_area_and_strip_wherever_it_opens() {
    let span = |width: f32, align: RowAlign| {
        let mut fixture = Fixture::new(move |ui| {
            let mut color = PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6));
            Row::new().fill_width().align(align).show(ui, |ui, _| {
                let _ = ColorPopover::new("Fill", Bind::bound(&mut color)).picker(|picker| picker.eyedropper(true)).show(ui);
            });
        });
        fixture.room(vec2(width, 700.0));
        fixture.settle();
        let well = fixture.by_label("Fill").expect("the well");
        fixture.click(&well).idle(4);
        let area = fixture.by_label("Saturation and brightness").expect("the popover's area").rect;
        let hex = fixture.by_label("Hex color").expect("the hex field").rect;
        let sample = fixture.by_label("Sample color from the screen").expect("the screen-pick button").rect;
        assert!(hex.left() >= area.left() - SLACK, "the hex row starts under the area");
        (area.size(), sample.right() - area.left())
    };
    let first = span(600.0, RowAlign::Start);
    for (width, align) in [(600.0, RowAlign::End), (1200.0, RowAlign::Start), (1200.0, RowAlign::End)] {
        assert_eq!(span(width, align), first, "the popover is as wide in a room {width} wide with the well at {align:?}");
    }
    assert!(first.0.x > first.0.y, "the compact area is wider than tall");
    assert!(first.1 > first.0.x, "the rows reach past the area, to the strip's end");
}

/// A wide well fills its row, as a property row's colour value does; the default well stands square.
#[trial]
fn a_wide_well_fills_its_row_and_the_default_one_is_square() {
    let well_of = |wide: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let mut color = PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6));
            Row::new().fill_width().show(ui, |ui, _| {
                let popover = ColorPopover::new("Fill", Bind::bound(&mut color));
                let _ = if wide { popover.wide() } else { popover }.show(ui);
            });
        });
        fixture.room(vec2(400.0, 200.0));
        fixture.settle();
        fixture.by_label("Fill").expect("the well").rect
    };
    let (square, wide) = (well_of(false), well_of(true));
    assert!((square.width() - square.height()).abs() <= 1.0, "the default well is square: {square:?}");
    assert!(wide.width() > 300.0, "the wide well fills the row: {wide:?}");
}

/// A field of the open dialog as automation reads it.
fn dialog_field(dialogs: &Rc<RefCell<DialogHost>>, name: &str) -> Option<serde_json::Value> {
    dialogs.borrow().get::<ColorPickerDialog>().and_then(|dialog| dialog.json_fields()).and_then(|fields| fields.get(name).cloned())
}

/// #7984: a dialog with no current colour shows the Colors heading and the compare block, its current half is not a
/// restore button, and the dialog still opens on the colour it was given.
#[trial]
fn the_standard_page_without_a_current_colour_offers_no_restore() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-test", name: "Picker test", version: "0" }).build()));
    let cells = vec![(Label::from("Standard 0"), Srgba::from_hex("#ff0000").expect("a colour"))];
    dialogs.borrow_mut().open(
        ColorPickerDialog::new("fill", "Fill", Srgba::from_hex("#000000").expect("a colour"))
            .layout(ColorPickerDialogLayout::Tabbed)
            .standard(cells, Vec::new())
            .no_current()
            .web_colors_remembered(false),
    );
    fixture.idle(6);
    assert!(fixture.by_label("Colors:").is_some(), "the honeycomb has its heading");
    assert!(fixture.by_label("New color").is_some(), "the compare block shows without a current colour");
    assert!(fixture.by_label("Restore current color").is_none(), "there is nothing to restore");
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#000000"), "the dialog opens on the colour it was given");
    fixture.click(&fixture.by_label("Standard 0").expect("a cell"));
    fixture.idle(4);
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#ff0000"));
}

/// The current colour of the open dialog as `#rrggbb`.
fn dialog_color(dialogs: &Rc<RefCell<DialogHost>>) -> Option<String> {
    dialogs.borrow().get::<ColorPickerDialog>().and_then(|dialog| dialog.current()).map(|picked| picked.color.to_hex())
}

/// The tabbed dialog opens on the tab it was given; a hex typed on Custom and a honeycomb cell picked on Standard both
/// reach the answer, and the tab is a field automation reads and sets.
#[trial]
fn the_tabbed_colors_dialog_opens_on_its_tab_and_answers_from_either_page() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-test", name: "Picker test", version: "0" }).build()));
    let ctx = fixture.ctx().clone();
    let id = dialog_id(("color-picker", "fill"));
    let colour = |hex: &str| Srgba::from_hex(hex).expect("a colour");
    let cells: Vec<(Label, Srgba)> = ["#ff0000", "#00ff00", "#0000ff", "#ffff00"]
        .iter()
        .enumerate()
        .map(|(at, hex)| (Label::from(format!("Standard {at}")), colour(hex)))
        .collect();
    let greys = vec![(Label::from("Gray 1"), colour("#808080"))];

    dialogs.borrow_mut().open(
        ColorPickerDialog::new("fill", "Fill", colour("#123456"))
            .layout(ColorPickerDialogLayout::Tabbed)
            .standard(cells, greys)
            .tab(ColorPickerTab::Custom)
            .web_colors_remembered(false),
    );
    fixture.idle(6);
    assert_eq!(dialog_field(&dialogs, "tab"), Some(serde_json::json!("custom")), "the dialog opens on the tab it was given");
    assert!(fixture.by_label("Hex color").is_some(), "the Custom page shows the compact picker");
    assert!(fixture.by_label("Colors:").is_some(), "and the Colors heading over it");
    assert!(fixture.by_label("Standard 0").is_none(), "and not the honeycomb");
    assert_eq!(dialog_field(&dialogs, "model"), Some(serde_json::Value::Null), "no model is picked yet");
    assert!(fixture.by_label("Red").is_none(), "the first model (HSB) shows no red channel");
    let set = dialogs.borrow_mut().set_json_field(&ctx, id, "model", serde_json::json!(RgbModel.id()));
    assert_eq!(set, Ok(()), "the model of the Custom page is a field");
    fixture.idle(6);
    assert_eq!(dialog_field(&dialogs, "model"), Some(serde_json::json!(RgbModel.id())), "the field names the model shown");
    assert!(fixture.by_label("Red").is_some(), "and the compact rows show that model's channels");

    type_into(&mut fixture, "Hex color", "336699");
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#336699"), "a hex typed on Custom is the colour");

    let set = dialogs.borrow_mut().set_json_field(&ctx, id, "tab", serde_json::json!("standard"));
    assert_eq!(set, Ok(()), "the tab is a field of the dialog");
    fixture.idle(6);
    assert!(fixture.by_label("Hex color").is_none(), "Standard shows no hex field");
    let cell = fixture.by_label("Standard 2").expect("the honeycomb shows its cells");
    fixture.click(&cell);
    fixture.idle(4);
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#0000ff"), "a honeycomb pick is the colour");
    // #7984: the Standard page shows the compare block too, and its current half restores the opening colour.
    assert!(fixture.by_label("New color").is_some(), "the Standard page shows the compare block");
    let restore = fixture.by_label("Restore current color").expect("the compare block's current half");
    fixture.click(&restore);
    fixture.idle(4);
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#123456"), "the current half restores the opening colour");
    let cell = fixture.by_label("Standard 2").expect("the honeycomb shows its cells");
    fixture.click(&cell);
    fixture.idle(4);

    assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx), "OK answers");
    let answered = dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).map(|result| result.picked.color.to_hex());
    assert_eq!(answered.as_deref(), Some("#0000ff"));
}

/// Asked to (WordCraft's custom colour field), the tabbed dialog's hex field also takes a colour written as `0x` digits,
/// `rgb(r, g, b)` or three channel values; written text that is no colour leaves the colour as it was.
#[trial]
fn the_hex_field_takes_written_colours_when_the_host_asks() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-test", name: "Picker test", version: "0" }).build()));
    let colour = |hex: &str| Srgba::from_hex(hex).expect("a colour");
    dialogs.borrow_mut().open(
        ColorPickerDialog::new("fill", "Fill", colour("#123456"))
            .layout(ColorPickerDialogLayout::Tabbed)
            .tab(ColorPickerTab::Custom)
            .web_colors_remembered(false)
            .hex_notations(true),
    );
    fixture.idle(6);
    for (typed, expected) in [("0xFF8800", "#ff8800"), ("rgb(12, 34, 56)", "#0c2238"), ("336699", "#336699"), ("12, 34, 56", "#0c2238")] {
        type_into(&mut fixture, "Hex color", typed);
        assert_eq!(dialog_color(&dialogs).as_deref(), Some(expected), "{typed} is the colour");
    }
    type_into(&mut fixture, "Hex color", "rgb(1, 2)");
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#0c2238"), "two channel values are no colour");
    type_into(&mut fixture, "Hex color", "12.5, 34, 56");
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#0c2238"), "a channel value with a decimal point is no colour");
}

/// The Full dialog opens with its hex field focused and selected; digits typed there and Enter commit the colour and
/// confirm the dialog, as in the reference image editor's Color Picker (the tabbed Colors dialog keeps Enter in the
/// field instead).
#[trial]
fn enter_in_the_full_dialogs_hex_field_confirms_the_typed_colour() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-test", name: "Picker test", version: "0" }).build()));
    let colour = |hex: &str| Srgba::from_hex(hex).expect("a colour");
    dialogs
        .borrow_mut()
        .open(ColorPickerDialog::new("foreground", "Color Picker (Foreground Color)", colour("#000000")).web_colors_remembered(false));
    fixture.idle(6);
    assert!(dialogs.borrow().get::<ColorPickerDialog>().is_some(), "the picker is open");

    fixture.type_text("336699");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(dialogs.borrow().get::<ColorPickerDialog>().is_none(), "Enter in the hex field confirms the dialog");
    let answer = dialogs.borrow_mut().take::<ColorPickerDialog>();
    let Some(DialogResult::Ok(result)) = answer else { panic!("the dialog answers OK") };
    assert_eq!(result.picked.color.to_hex(), "#336699", "with the typed colour");
}

/// A host can start the full picker in Lab regardless of the model that supplied the opening colour.
#[trial]
fn lab_lightness_can_take_initial_focus_and_tab_continues_to_lab_a() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-test", name: "Picker test", version: "0" }).build()));
    let color = Srgba::rgb(0.2, 0.4, 0.6);
    let dialog = ColorPickerDialog::new("foreground", "Color Picker", color).kept(HsbModel.from_srgb(color)).focus_lab_lightness();
    dialogs.borrow_mut().open(dialog);
    fixture.idle(6);

    let assert_focus = |fixture: &Fixture, name| {
        let tree = fixture.tree();
        let focused = craft_ui::testing::access::focused_key(tree);
        assert_eq!(tree.name_of(focused), Some(name));
        assert_eq!(tree.role_of(focused), Some(Role::SPIN_BUTTON));
    };
    assert_focus(&fixture, "Lightness");

    // Typing without clicking or selecting first replaces the opening number.
    fixture.type_text("73").key(Key::Tab, Modifiers::NONE).settle();
    let model = dialogs.borrow().get::<ColorPickerDialog>().and_then(ColorPickerDialog::current).and_then(|color| color.model).unwrap();
    assert_eq!(model.model, LabModel.id());
    assert_eq!(model.values[0], 73.0);
    assert_focus(&fixture, "Green-red");
}

/// With Lab values as shown, a typed Lab channel keeps the other Lab channels as their fields show them: `L: 50` on
/// ff8000 keeps a 45 and b 75, not the unrounded 45.5 and 74.8 the colour converts to (storytold/photocraft#19720).
#[trial]
fn a_typed_lab_channel_keeps_the_other_lab_channels_as_shown() {
    let typed = |as_shown: bool| {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-test", name: "Picker test", version: "0" }).build()));
        let dialog = ColorPickerDialog::new("foreground", "Color Picker", Srgba::rgb(1.0, 128.0 / 255.0, 0.0)).focus_lab_lightness();
        dialogs.borrow_mut().open(if as_shown { dialog.lab_values_as_shown() } else { dialog });
        fixture.idle(6);
        fixture.type_text("50").key(Key::Tab, Modifiers::NONE).settle();
        let picked = dialogs.borrow().get::<ColorPickerDialog>().and_then(ColorPickerDialog::current).unwrap();
        let model = picked.model.unwrap();
        assert_eq!(model.model, LabModel.id());
        (model.values, picked.color.to_hex())
    };
    let (values, hex) = typed(true);
    assert_eq!(values[..3], [50.0, 45.0, 75.0], "the a and b the fields show are kept");
    assert_eq!(hex, "#c65100");
    let (values, _) = typed(false);
    assert!(values[1].fract() != 0.0, "without the option the other channels stay unrounded: {values:?}");
}

/// A request that asks for the swatches opens the picker on its Color Swatches view; one that doesn't opens it on the
/// Color Models.
#[trial]
fn a_request_for_the_swatches_opens_the_picker_on_its_swatch_view() {
    let red = Srgba::rgb(1.0, 0.0, 0.0);
    let shows_swatches = |request: craft_ui::runtime::requests::ColorRequest| {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        let libraries = vec![PickerLibrary::new("Basic", vec![(Label::from("Brick"), red)])];
        dialogs.borrow_mut().open(ColorPickerDialog::from_request(request).swatch_view(PickerSwatches::new(libraries, "No swatches")));
        fixture.idle(6);
        fixture.by_label("Brick").is_some()
    };
    let request = || craft_ui::runtime::requests::ColorRequest::new("fill", red);
    assert!(shows_swatches(request().on_swatches()), "the swatch view shows the library's cells");
    assert!(!shows_swatches(request()), "without it the picker opens on the Color Models");
}

/// A keyed picker names its saturation and brightness area `<key>.area`, in both layouts, and a drag found by that key
/// moves the colour.
#[trial]
fn a_keyed_picker_names_its_area_and_a_drag_there_moves_the_colour() {
    for layout in [ColorPickerLayout::Compact, ColorPickerLayout::Full] {
        let value = Rc::new(RefCell::new(PickedColor::rgb(Srgba::rgb(0.5, 0.25, 0.25))));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let _ = ColorPicker::new("Color", Bind::bound(&mut *shown.borrow_mut())).automation_key("shadow.color").layout(layout).show(ui);
        });
        fixture.room(vec2(800.0, 700.0)).idle(2);
        let keyed = fixture.tree().find_key("shadow.color.area");
        assert_eq!(keyed.len(), 1, "{layout:?}: one node takes the area's key");
        let area = fixture.target(keyed[0]).expect("the keyed area has bounds");
        let before = value.borrow().color.to_rgba();
        fixture.drag(&area, vec2(-area.rect.width() / 4.0, -area.rect.height() / 4.0)).settle();
        assert_ne!(value.borrow().color.to_rgba(), before, "{layout:?}: a drag in the keyed area moves the colour");
    }
}

/// The actual RGB consumers leave room for their fields and, on Inline rows, a usable track.
fn assert_exact_rgb_controls_fit(fixture: &Fixture, context: &str, inline: bool) {
    let room = fixture.ctx().content_rect();
    let dialog = fixture.by_role(Role::DIALOG).first().map(|target| target.rect);
    for name in ["Red", "Green", "Blue"] {
        let field = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some(name))
            .unwrap_or_else(|| panic!("{context}: the {name} number field"));
        assert!(room.contains_rect(field.rect), "{context}: {name} field fits the room: {:?} in {room:?}", field.rect);
        if let Some(dialog) = dialog {
            assert!(dialog.contains_rect(field.rect), "{context}: {name} field fits its dialog");
        }
        if inline {
            let track = fixture
                .by_role(Role::SLIDER)
                .into_iter()
                .find(|target| fixture.tree().name_of(target.node) == Some(name))
                .unwrap_or_else(|| panic!("{context}: the {name} channel track"));
            assert!(track.rect.width() > 0.0, "{context}: {name} leaves a positive-width slider");
            assert!(room.contains_rect(track.rect), "{context}: {name} track fits the room");
            assert!(track.rect.right() <= field.rect.left(), "{context}: the track and number field do not overlap");
        }
    }
}

#[trial]
fn exact_working_rgb_fields_and_automation_preserve_components_in_both_dialog_layouts() {
    use craft_theme::FloatRgbModel;
    for layout in [ColorPickerDialogLayout::Full, ColorPickerDialogLayout::Tabbed] {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        let opening = Srgba::rgb(1e-8, 2.5, -0.25).with_alpha(0.37);
        dialogs.borrow_mut().open(
            ColorPickerDialog::new("float", "Float", opening)
                .layout(layout)
                .tab(ColorPickerTab::Custom)
                .working_rgb(FloatRgbModel::raw())
                .web_colors_remembered(false),
        );
        fixture.idle(6);
        let ctx = fixture.ctx().clone();
        let id = dialog_id(("color-picker", "float"));
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "model", serde_json::json!("rgb")), Ok(()));
        fixture.idle(4);
        assert_exact_rgb_controls_fit(&fixture, "working-RGB dialog", layout == ColorPickerDialogLayout::Tabbed);
        // The Full layout's area-mode radio is also named Red; address the number field by role and name.
        let red = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some("Red"))
            .expect("the float red numeric field");
        assert_eq!(fixture.tree().numeric_of(red.node).and_then(|numeric| numeric.value), Some(f64::from(opening.r)));
        fixture.click(&red).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current()).expect("current color").color, opening);
        fixture.click(&red).key(Key::A, Modifiers::COMMAND).type_text("0.1234567").key(Key::Tab, Modifiers::NONE).settle();
        let typed = Srgba::rgb(0.1234567, 2.5, -0.25).with_alpha(0.37);
        assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current()).expect("typed color").color, typed);
        let reset = fixture.by_label("Restore current color").expect("the original color swatch");
        fixture.click(&reset).settle();
        assert_eq!(dialogs.borrow().get::<ColorPickerDialog>().and_then(|d| d.current()).expect("restored color").color, opening);
        let rgb = [3.5_f32, 0.2345678, -0.5];
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!(rgb)), Ok(()));
        fixture.settle();
        assert_eq!(dialog_field(&dialogs, "color"), Some(serde_json::json!(rgb)));
        assert!(dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!([1e100, 0, 0])).is_err());
        assert!(dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!([1, 2])).is_err());
        assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx));
        let answer = dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).expect("an OK answer");
        assert_eq!(answer.picked.color, Srgba::rgb(rgb[0], rgb[1], rgb[2]).with_alpha(opening.a));

        dialogs
            .borrow_mut()
            .open(ColorPickerDialog::new("float", "Float", opening).layout(layout).working_rgb(FloatRgbModel::raw()).web_colors_remembered(false));
        fixture.idle(6);
        assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!([4, 5, 6])), Ok(()));
        fixture.settle();
        let cancel = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some("Cancel"))
            .expect("the Cancel button after the changed color is shown");
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the color dialog").rect;
        assert!(dialog.contains_rect(cancel.rect), "{layout:?}: the complete Cancel button fits the dialog");
        assert!(fixture.ctx().content_rect().contains_rect(cancel.rect), "{layout:?}: Cancel fits the visible room");
        fixture.click(&cancel).settle();
        let answer = dialogs.borrow_mut().take::<ColorPickerDialog>();
        assert!(answer.unwrap_or_else(|| panic!("{layout:?}: a Cancel answer")).ok().is_none());
    }
}

#[trial]
fn bounded_float_dialog_arrays_and_legacy_hex_keep_their_distinct_contracts() {
    use craft_theme::FloatRgbModel;
    let ctx = egui::Context::default();
    let opening = Srgba::rgb(0.1234567, 0.5, 0.75).with_alpha(0.37);
    let mut exact = ColorPickerDialog::new("bounded", "Bounded", opening).working_rgb(FloatRgbModel::bounded()).web_colors_remembered(false);
    assert_eq!(exact.set_json_field(&ctx, "color", serde_json::json!([2.5, 0.1234567, -0.25])), Ok(()));
    assert_eq!(exact.current().expect("bounded color").color, Srgba::rgb(1.0, 0.1234567, 0.0).with_alpha(opening.a));
    assert_eq!(exact.set_json_field(&ctx, "color", serde_json::json!("#336699")), Ok(()));
    assert_eq!(exact.current().expect("hex color").color.a, opening.a);
    let mut legacy = ColorPickerDialog::new("legacy", "Legacy", opening).web_colors_remembered(false);
    assert_eq!(legacy.json_fields().and_then(|v| v.get("color").cloned()), Some(serde_json::json!(opening.to_hex())));
    assert!(legacy.set_json_field(&ctx, "color", serde_json::json!([1, 0, 0])).is_err());
    assert_eq!(legacy.set_json_field(&ctx, "color", serde_json::json!("#336699")), Ok(()));
    assert_eq!(legacy.current().expect("legacy hex").color.to_hex(), "#336699");
}

#[trial]
fn explicit_hex_and_web_edits_clamp_float_rgb_even_when_the_projection_is_unchanged() {
    use craft_theme::FloatRgbModel;
    for hex in [true, false] {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        let opening = Srgba::rgb(2.0, 0.0, -0.25).with_alpha(0.37);
        dialogs
            .borrow_mut()
            .open(ColorPickerDialog::new("sdr", "SDR choice", opening).working_rgb(FloatRgbModel::raw()).web_colors_remembered(false));
        fixture.idle(6);
        assert_eq!(dialog_field(&dialogs, "color"), Some(serde_json::json!(opening.to_rgb_array())), "passive hex display preserves HDR");
        if hex {
            type_into(&mut fixture, "Hex color", "ff0000");
        } else {
            let web = fixture.by_label("Only Web Colors").expect("the Web control");
            fixture.click(&web).settle();
            let ctx = fixture.ctx().clone();
            assert!(dialogs.borrow_mut().confirm::<ColorPickerDialog>(&ctx));
        }
        let answer = dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).expect("the SDR choice answers OK");
        assert_eq!(answer.picked.color, Srgba::rgb(1.0, 0.0, 0.0).with_alpha(opening.a));
        assert!(answer.picked.model.is_none());
    }
}

#[trial]
fn raw_float_channel_keeps_untouched_hdr_numbers_but_edits_an_sdr_track() {
    use craft_color_ui::ui::{ChannelRow, ChannelRule};
    use craft_theme::FloatRgbModel;
    let value = Rc::new(RefCell::new(2.5_f64));
    let shown = Rc::clone(&value);
    let model = FloatRgbModel::raw();
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let basis = model.from_srgb(Srgba::rgb(*held as f32, 0.0, 0.0));
        let rule = ChannelRule::in_model(&model, &model.channels()[0]);
        let _ = ChannelRow::new("Red", Bind::bound(&mut *held), rule).track(model.track(0, &basis)).show(ui);
    });
    fixture.room(vec2(1000.0, 400.0));
    fixture.settle();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    fixture.click(fields.first().expect("the raw numeric field")).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), 2.5, "the bounded track does not clamp an untouched HDR number");
    let track = fixture.by_role(Role::SLIDER).first().expect("the bounded SDR track").rect;
    fixture.click_at(track.center()).settle();
    assert!((0.45..=0.55).contains(&*value.borrow()), "the midpoint selects an SDR component near 0.5, not the raw range's zero");

    // Exercise the production Compact picker and Color panel, not just the shared row in a wide room.
    for model in [FloatRgbModel::raw(), FloatRgbModel::bounded()] {
        let color = Srgba::rgb(0.1234567, 0.5, 0.75);
        let mut compact = Fixture::new(move |ui| {
            let mut picked = PickedColor::in_model(color, model.from_srgb(color));
            let _ =
                ColorPicker::new("Color", Bind::bound(&mut picked)).layout(ColorPickerLayout::Compact).models([&model as &dyn ColorModel]).show(ui);
        });
        compact.room(vec2(600.0, 700.0)).settle();
        assert_exact_rgb_controls_fit(&compact, "Compact exact RGB", true);

        let mut panel = Fixture::new(move |ui| {
            use craft_color_ui::ui::{ColorPanel, ColorPanelMode, ColorPanelState};
            let mut state = ColorPanelState { mode: ColorPanelMode::RgbSliders, ..Default::default() };
            let _ = ColorPanel::new(Bind::bound(&mut state), [color, color]).working_rgb(&model).show(ui);
        });
        panel.room(vec2(320.0, 600.0)).settle();
        assert_exact_rgb_controls_fit(&panel, "Color panel exact RGB", true);
    }
}

#[trial]
fn exact_non_rgb_channels_keep_their_declared_track_range() {
    use craft_color_ui::ui::{ChannelRow, ChannelRule};
    use craft_theme::{Channel, ChannelPrecision, DefaultOn, HsbModel, MAX_CHANNELS, ModelValues};
    struct FloatHue;
    impl ColorModel for FloatHue {
        fn id(&self) -> &'static str {
            "hsb"
        }
        fn name(&self) -> &'static str {
            "HSB"
        }
        fn channels(&self) -> &[Channel] {
            static HSB: HsbModel = HsbModel;
            HSB.channels()
        }
        fn channel_precision(&self) -> ChannelPrecision {
            ChannelPrecision::Float32
        }
        fn from_srgb(&self, c: Srgba) -> ModelValues {
            HsbModel.from_srgb(c)
        }
        fn to_srgb(&self, v: &[f32; MAX_CHANNELS]) -> Srgba {
            HsbModel.to_srgb(v)
        }
        fn default_on(&self) -> DefaultOn {
            HsbModel.default_on()
        }
    }
    let value = Rc::new(RefCell::new(0.0));
    let shown = Rc::clone(&value);
    let model = FloatHue;
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let rule = ChannelRule::in_model(&model, &model.channels()[0]);
        let _ = ChannelRow::new("Hue", Bind::bound(&mut *held), rule).show(ui);
    });
    fixture.room(vec2(1000.0, 400.0));
    fixture.settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the hue track").rect;
    fixture.click_at(track.center()).settle();
    assert!((170.0..=190.0).contains(&*value.borrow()), "float precision does not replace the declared hue range with SDR RGB");
}

/// The number a Compact picker's channel field named `channel` paints, the picker showing HSB `values`.
fn compact_field_number(values: [f32; 3], channel: &str) -> String {
    let hsb = ModelValues::new(HsbModel.id(), &values);
    let mut fixture = Fixture::new(move |ui| {
        let mut color = PickedColor::in_model(HsbModel.to_srgb(&hsb.values), hsb);
        let models: [&dyn ColorModel; 2] = [&HsbModel, &RgbModel];
        let _ = ColorPicker::new("Color", Bind::bound(&mut color)).layout(ColorPickerLayout::Compact).models(models).show(ui);
    });
    fixture.room(vec2(600.0, 700.0));
    fixture.settle();
    channel_number(&fixture, channel)
}

/// The number field of the Compact picker's channel row named `channel`.
fn channel_field(fixture: &Fixture, channel: &str) -> Target {
    let tree = fixture.tree();
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|t| tree.name_of(t.node) == Some(channel));
    field.unwrap_or_else(|| panic!("the picker shows a {channel} field"))
}

/// The number the channel field named `channel` paints.
fn channel_number(fixture: &Fixture, channel: &str) -> String {
    let field = channel_field(fixture, channel).rect;
    let texts = fixture.texts();
    let number = texts.iter().find(|run| field.contains(run.rect.center()) && run.text.starts_with(|c: char| c.is_ascii_digit()));
    number
        .unwrap_or_else(|| panic!("the {channel} field shows its value: {:?}", texts.iter().map(|r| r.text.to_string()).collect::<Vec<_>>()))
        .text
        .to_string()
}

/// A Compact picker's channel rows, which the Color panel and the harmony brightness row share, show the decimals their
/// channel declares, a percent channel too: HSB saturation declares none, so 66.7 % reads "67", not the percent look's
/// "66.7".
#[trial]
fn the_compact_pickers_percent_channels_show_the_decimals_they_declare() {
    assert_eq!(compact_field_number([210.0, 66.7, 60.0], "Saturation"), "67");
    assert_eq!(compact_field_number([210.0, 66.7, 60.0], "Hue"), "210", "a degree channel keeps its whole degrees");
}

/// What the space trial's host holds: the colour, the space and the model it binds, the spaces the picker reported
/// switching to, and whether each frame runs a second pass.
struct SpaceHost {
    color: PickedColor,
    space: ShownSpace,
    model: Option<&'static str>,
    reported: Vec<ShownSpace>,
    rerun: bool,
}

/// Types `text` into the channel field named `channel` and commits it with Enter.
fn type_into_channel(fixture: &mut Fixture, channel: &str, text: &str) {
    let field = channel_field(fixture, channel);
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
}

/// A Compact picker with its space bound: under Linear its RGB rows show the linear triplet and a value typed there
/// lands encoded and reads back as typed; a black keeps its hue and saturation through a switch of space made with the
/// space choice, which the host's binding takes and the output reports once, also when the frame of the switch runs a
/// second pass.
#[trial]
fn a_linear_space_edits_linear_values_round_trips_and_a_black_keeps_its_hue() {
    let grey = Srgba::rgb(0.5, 0.5, 0.5);
    let host = Rc::new(RefCell::new(SpaceHost {
        color: PickedColor::rgb(grey),
        space: ShownSpace::Linear,
        model: Some(RgbModel.id()),
        reported: Vec::new(),
        rerun: false,
    }));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let SpaceHost { color, space, model, reported, rerun } = &mut *host;
        let models: [&dyn ColorModel; 2] = [&RgbModel, &HsbModel];
        let out = ColorPicker::new("Color", Bind::bound(color)).models(models).space(Bind::bound(space)).shown_model(Bind::bound(model)).show(ui);
        reported.extend(out.space);
        if *rerun && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs a second pass");
        }
    });
    fixture.room(vec2(600.0, 800.0));
    fixture.settle();

    let shown_red: u32 = channel_number(&fixture, "Red").parse().expect("the Red field shows a whole number");
    let encoded_red = (grey.r * 255.0).round() as u32;
    assert!(shown_red < encoded_red, "a 50 % grey reads darker in linear light: Red shows {shown_red}");

    type_into_channel(&mut fixture, "Red", "128");
    let held = host.borrow().color.color;
    let typed = Srgba::from_linear_rgb([128.0 / 255.0, 0.0, 0.0]).r;
    assert!((held.r - typed).abs() < 1e-3, "the typed linear red is held encoded: {held:?}");
    for other in [held.g, held.b] {
        assert!((other - grey.g).abs() < 0.01, "the channels not typed keep the grey: {held:?}");
    }
    assert_eq!(channel_number(&fixture, "Red"), "128", "the typed value reads back as typed");
    assert!(host.borrow().reported.is_empty(), "an edit of a channel reports no switch of space");

    {
        let mut host = host.borrow_mut();
        host.color = PickedColor::in_model(Srgba::BLACK, ModelValues::new(HsbModel.id(), &[200.0, 60.0, 0.0]));
        host.space = ShownSpace::Encoded;
        host.model = Some(HsbModel.id());
    }
    fixture.settle();
    assert_eq!(channel_number(&fixture, "Hue"), "200", "the black shows the hue it was picked with");
    let words = ColorPickerWords::default();
    let choice = fixture.by_label(words.space.as_str()).expect("the space choice");
    fixture.click(&choice).settle();
    let linear = fixture.by_label(words.linear.as_str()).expect("the open space choice offers Linear");
    host.borrow_mut().rerun = true;
    fixture.click(&linear);
    host.borrow_mut().rerun = false;
    fixture.settle();
    let host = host.borrow();
    assert_eq!(host.space, ShownSpace::Linear, "the choice writes the host's space");
    assert_eq!(host.reported, [ShownSpace::Linear], "the switch is reported once, in the pass that made it");
    assert_eq!(host.color.color, Srgba::BLACK, "a switch of space edits no colour");
    assert_eq!(channel_number(&fixture, "Hue"), "200", "a black keeps its hue through the switch");
    assert_eq!(channel_number(&fixture, "Saturation"), "60", "and its saturation");
}

/// A picker another dialog stands in for draws no dialog of its own and blocks the window beneath, Escape included;
/// it answers the colour the app sets when the app confirms it, and shows itself once the stand-in is turned off.
#[trial]
fn an_external_color_picker_blocks_the_window_and_answers_the_colour_the_app_sets() {
    let red = Srgba { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let (shown, clicks, beneath) = (Rc::clone(&dialogs), Rc::new(std::cell::Cell::new(0)), Rc::new(std::cell::Cell::new(Rect::NOTHING)));
    let (counted, placed) = (Rc::clone(&clicks), Rc::clone(&beneath));
    let mut fixture = Fixture::new(move |ui| {
        let button = ui.button("Beneath");
        placed.set(button.rect);
        if button.clicked() {
            counted.set(counted.get() + 1);
        }
        shown.borrow_mut().run(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    let id = dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", red).external(true));
    fixture.idle(4);
    assert!(fixture.by_label("OK").is_none(), "the picker draws no dialog while another stands in for it");
    fixture.click_at(beneath.get().center()).idle(2);
    assert_eq!(clicks.get(), 0, "the window beneath takes no click");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(dialogs.borrow().get_by_id::<ColorPickerDialog>(id).is_some(), "Escape belongs to the stand-in");

    let green = Srgba { r: 0.0, g: 1.0, b: 0.0, a: 1.0 };
    dialogs.borrow_mut().get_mut_by_id::<ColorPickerDialog>(id).expect("open").set_color(PickedColor::rgb(green));
    let ctx = fixture.ctx().clone();
    assert!(dialogs.borrow_mut().confirm_by_id(&ctx, id));
    let answer = dialogs.borrow_mut().take_by_id::<ColorPickerDialog>(id).and_then(DialogResult::ok).map(|r| r.picked.color);
    assert_eq!(answer, Some(green), "OK answers the colour the stand-in picked");

    let id = dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", red).external(true));
    fixture.idle(2);
    dialogs.borrow_mut().get_mut_by_id::<ColorPickerDialog>(id).expect("open").set_external(false);
    fixture.idle(4);
    assert!(fixture.by_label("OK").is_some(), "with the stand-in off the picker shows itself");
}

/// A Reset of the host returns to the opening color with its typed values, before the first pass too. A dialog whose color
/// another window edits has no Reset of its own.
#[trial]
fn a_reset_of_the_host_returns_to_the_opening_color_with_its_typed_values() {
    let values = ModelValues::new("cmyk", &[10.0, 20.0, 30.0, 40.0]);
    let opened = Srgba::from_hex("#123456").expect("a color");
    for passes in [0, 6] {
        let dialogs = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&dialogs);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0));
        fixture.host(std::sync::Arc::new(Host::builder(AppInfo { id: "picker-reset", name: "Picker reset", version: "0" }).build()));
        let ctx = fixture.ctx().clone();
        let id = dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", opened).kept(values));
        fixture.idle(passes);
        let colors = || dialogs.borrow().get::<ColorPickerDialog>().map(|dialog| (dialog.current(), dialog.opening())).expect("the picker is open");
        assert!(!dialogs.borrow().can_reset_by_id(id), "after {passes} passes: the dialog opens with nothing to reset");
        let set = dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!("#ff0000"));
        assert_eq!(set, Ok(()), "after {passes} passes: the color is a field of the dialog");

        dialogs.borrow_mut().get_mut::<ColorPickerDialog>().expect("the picker is open").set_external(true);
        assert!(!dialogs.borrow_mut().reset_by_id(&ctx, id), "after {passes} passes: the other window resets its own color");
        dialogs.borrow_mut().get_mut::<ColorPickerDialog>().expect("the picker is open").set_external(false);
        assert!(dialogs.borrow().can_reset_by_id(id), "after {passes} passes: the color can be reset");
        assert!(dialogs.borrow_mut().reset_by_id(&ctx, id), "after {passes} passes: Reset restores the color");

        let (current, opening) = colors();
        assert_eq!(current, opening, "after {passes} passes: the opening color is back before the next pass");
        assert_eq!(current.and_then(|picked| picked.model), Some(values), "after {passes} passes: with its typed values");
        fixture.idle(4);
        assert_eq!(colors(), (current, opening), "after {passes} passes: the next ones keep it");
        assert!(!dialogs.borrow().can_reset_by_id(id), "after {passes} passes: nothing is left to reset");
    }
}

/// A Reset of the host while a hex color is typed leaves the opening color, when an earlier edit had changed the color
/// that the typing began with.
#[trial]
fn a_reset_of_the_host_while_a_hex_color_is_typed_leaves_the_opening_color() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0));
    let ctx = fixture.ctx().clone();
    let opened = Srgba::from_hex("#123456").expect("a color");
    let id = dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", opened).web_colors_remembered(false));
    fixture.idle(6);
    assert_eq!(dialogs.borrow_mut().set_json_field(&ctx, id, "color", serde_json::json!("#ff0000")), Ok(()));
    fixture.idle(4);
    let field = fixture.by_label("Hex color").expect("the hex field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("336699");
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#336699"), "the typed digits set the color");

    assert!(dialogs.borrow_mut().reset_by_id(&ctx, id), "the picker has a Reset");
    fixture.idle(4);
    assert_eq!(dialog_color(&dialogs).as_deref(), Some("#123456"), "the opening color stays");
    assert!(!dialogs.borrow().can_reset_by_id(id), "nothing is left to reset");
}

#[trial]
fn a_reset_drops_an_eyedropper_answer() {
    check_reset_drops_answer(
        |_| ColorPickerDialog::new("fill", "Fill", Srgba::rgb(0.0, 0.0, 0.0)),
        |dialog| dialog.requests().answer_eyedropper("fill", SWATCH_BLUE),
    );
}

/// A typed hex goes through the host's constraint once when it commits: a constraint that halves red gives f00 (a
/// shorthand, which applies only on commit) a red of one half, not one quarter, in both layouts.
#[trial]
fn a_typed_hex_goes_through_the_hosts_constraint_once() {
    for layout in [ColorPickerLayout::Compact, ColorPickerLayout::Full] {
        let picked = Rc::new(RefCell::new(PickedColor::rgb(Srgba::rgb(0.0, 0.0, 0.0))));
        let held = Rc::clone(&picked);
        let mut fixture = Fixture::new(move |ui| {
            let mut color = *held.borrow();
            let _ = ColorPicker::new("Color", Bind::bound(&mut color))
                .layout(layout)
                .constrain(|color: Srgba| Srgba { r: color.r * 0.5, ..color })
                .show(ui);
            *held.borrow_mut() = color;
        });
        fixture.room(vec2(600.0, 700.0));
        fixture.settle();
        type_into(&mut fixture, "Hex color", "f00");
        let red = picked.borrow().color.r;
        assert!((red - 0.5).abs() < 0.01, "{layout:?}: f00 under a constraint that halves red: red {red}");
    }
}

#[trial]
fn a_picker_forgets_a_gray_hue_after_the_host_shows_another_color() {
    use craft_behavior::EditEvent;

    let gray = Srgba::rgb(0.5, 0.5, 0.5);
    let host = Rc::new(std::cell::Cell::new(gray));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let models: [&dyn ColorModel; 1] = [&HsbModel];
        let output = ColorPicker::new("Color", Bind::given(PickedColor::rgb(shown.get()))).layout(ColorPickerLayout::Compact).models(models).show(ui);
        for event in output.events.iter() {
            if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event {
                shown.set(after.color);
            }
        }
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let read_hue = |fixture: &mut Fixture| {
        let tree = fixture.tree();
        let hue = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|seen| tree.name_of(seen.node) == Some("Hue")).expect("the Hue field");
        fixture
            .texts()
            .iter()
            .find_map(|run| hue.rect.contains(run.rect.center()).then(|| run.text.parse::<u32>().ok()).flatten())
            .expect("the Hue number")
    };
    assert_eq!(read_hue(&mut fixture), 0);
    let tree = fixture.tree();
    let hue = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|seen| tree.name_of(seen.node) == Some("Hue")).unwrap();
    fixture.click(&hue).key(egui::Key::A, egui::Modifiers::COMMAND).type_text("210").key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert_eq!(read_hue(&mut fixture), 210, "a hue edit is retained for the current gray");
    assert!(host.get().same_rgb8(gray));

    host.set(Srgba::rgb(0.0, 1.0, 0.0));
    fixture.settle();
    assert_eq!(read_hue(&mut fixture), 120);
    host.set(gray);
    fixture.settle();
    assert_eq!(read_hue(&mut fixture), 0, "a different selection's gray follows the host without the old hue");
}

/// Regression: a host that stores the colour in its own units (linear light, as a material editor does) and gives it
/// back as a plain colour gave the picker neither the hue of a grey nor the exact colour it emitted, so the area read
/// the host as changing the value under its drag and cancelled it: the drag did not edit live and did not set the
/// colour. From a grey and from a colour, the drag now edits live and the release keeps what it showed.
#[trial]
fn a_drag_edits_a_host_that_stores_the_colour_in_linear_light() {
    use craft_behavior::EditEvent;
    fn to_linear(v: f32) -> f32 {
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }
    fn to_srgb(v: f32) -> f32 {
        if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.max(0.0).powf(1.0 / 2.4) - 0.055 }
    }
    for start in [[0.5, 0.5, 0.5], [0.2, 0.4, 0.6]] {
        let host = Rc::new(std::cell::Cell::new(start.map(to_linear)));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| {
            let [r, g, b] = shown.get().map(to_srgb);
            let events = ColorPopover::new("Fill", Bind::given(PickedColor::rgb(Srgba::rgb(r, g, b)))).show(ui).events;
            for event in events.iter() {
                let picked = match event {
                    EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } | EditEvent::Set { after: value, .. } => value,
                    EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } => before,
                    _ => continue,
                };
                shown.set(picked.color.to_rgb_array().map(to_linear));
            }
        });
        fixture.room(vec2(600.0, 700.0));
        fixture.settle();
        let well = fixture.by_label("Fill").expect("the well");
        fixture.click(&well).idle(4);
        let area = fixture.by_label("Saturation and brightness").expect("the popover's area").rect;
        let from = area.center();
        fixture.frame(vec![egui::Event::PointerMoved(from)]);
        fixture.frame(vec![egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        let mut seen = vec![host.get()];
        for share in [vec2(-0.3, -0.3), vec2(0.0, -0.4), vec2(0.35, 0.2)] {
            fixture.frame(vec![egui::Event::PointerMoved(from + area.size() * share)]);
            fixture.frame(Vec::new());
            seen.push(host.get());
        }
        assert!(seen.windows(2).all(|pair| pair[0] != pair[1]), "start {start:?}: each move edits the colour live: {seen:?}");
        let live = host.get();
        fixture.release_at(from + area.size() * vec2(0.35, 0.2));
        fixture.settle();
        assert_eq!(host.get(), live, "start {start:?}: the release keeps the colour the drag showed");
    }
}

#[trial]
fn a_host_echo_signal_preserves_gray_hue_across_rgb8_boundaries() {
    use craft_behavior::EditEvent;
    use std::cell::Cell;

    let edit_channel = |fixture: &mut Fixture, channel: &str, text: &str| {
        let tree = fixture.tree();
        let field =
            fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|seen| tree.name_of(seen.node) == Some(channel)).expect("the channel number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
    };
    // Four fixtures use two keyboard edits each to check hue retention and its effect on saturation.
    for (signal, returned, keeps_hue) in
        [(Some(true), 0.49996, true), (None, 0.49996, false), (Some(false), 0.50004, false), (Some(true), 0.49, false)]
    {
        let host = Rc::new(Cell::new(Srgba::rgb(0.50004, 0.50004, 0.50004)));
        let shown = Rc::clone(&host);
        let emitted = Rc::new(Cell::new(Srgba::BLACK));
        let reported = Rc::clone(&emitted);
        let mut fixture = Fixture::new(move |ui| {
            let models: [&dyn ColorModel; 1] = [&HsbModel];
            let mut picker = ColorPicker::new("Color", Bind::given(PickedColor::rgb(shown.get()))).layout(ColorPickerLayout::Compact).models(models);
            if let Some(signal) = signal {
                picker = picker.host_echo(signal);
            }
            for event in picker.show(ui).events.iter() {
                if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event {
                    reported.set(after.color);
                    shown.set(Srgba::rgb(returned, returned, returned));
                }
            }
        });
        fixture.room(vec2(600.0, 700.0)).settle();
        edit_channel(&mut fixture, "Hue", "210");
        fixture.settle();
        let tree = fixture.tree();
        let hue = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|seen| tree.name_of(seen.node) == Some("Hue")).expect("the Hue field");
        let number = fixture
            .texts()
            .iter()
            .find_map(|run| hue.rect.contains(run.rect.center()).then(|| run.text.parse::<u32>().ok()).flatten())
            .expect("the Hue number");
        assert_eq!(number == 210, keeps_hue, "signal {signal:?}, returned gray {returned}: retained hue {number}");
        edit_channel(&mut fixture, "Saturation", "50");
        let color = emitted.get();
        assert_eq!(color.b > color.r, keeps_hue, "the next saturation edit uses the retained hue only for a valid echo: {color:?}");
    }
}
