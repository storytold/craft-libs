//! `PropertiesDialog` and `HostedPropertiesDialog`: Reset Panel next to the form's own Reset, and the shown tab and the
//! values as the fields automation reads and sets.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CanvasGesture, Outcome as _, Show as _, clicked};
use craft_ui::dialog::{DialogHost, DialogId};
use craft_ui::patterns::form_dialogs::{
    DialogFields, FieldValue, HostedPropertiesDialog, Param, ParamKind, PropertiesDialog, PropertiesTab, PropertyRow,
};
use craft_ui::runtime::sampler;
use craft_ui::testing::{Fixture, trial};
use egui::{Modifiers, Vec2};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Two tabs: Character resets and holds a row without a default (`extra`), a check box and the row it enables;
/// Paragraph does not reset.
fn tabs() -> Vec<PropertiesTab> {
    vec![
        PropertiesTab::new(
            "Character",
            vec![
                PropertyRow::field(Param::number("size", "Size", 12.0, 1.0, 0)),
                PropertyRow::field(Param::new("extra", "Extra", ParamKind::optional_number(0.0, 100.0, None, 0.0, 0))),
                PropertyRow::field(Param::new("title", "Title", ParamKind::text(""))),
                PropertyRow::field(Param::new("locked", "Locked", ParamKind::bool(false))),
                PropertyRow::field(Param::new("detail", "Detail", ParamKind::text("")).enabled_when("locked", true)),
            ],
        )
        .key("character")
        .resettable(),
        PropertiesTab::new("Paragraph", vec![PropertyRow::field(Param::number("indent", "Indent", 0.0, 1.0, 0))]).key("paragraph"),
    ]
}

#[trial]
fn reset_panel_puts_the_shown_tabs_keys_back_to_their_defaults() {
    let values = Rc::new(RefCell::new(DialogFields::new()));
    let (shown, pressed) = (Rc::clone(&values), Rc::new(Cell::new(false)));
    let seen = Rc::clone(&pressed);
    let mut fixture = Fixture::new(move |ui| {
        let out = PropertiesDialog::new("properties", "Properties", tabs(), Bind::bound(&mut *shown.borrow_mut())).show(ui);
        if out.tab_reset {
            seen.set(true);
        }
    });
    fixture.room(Vec2::new(900.0, 700.0));
    // The first pass opens the dialog with every row's default; `extra` has none.
    fixture.settle();
    assert!(!values.borrow().contains("extra"), "a row without a default opens without the key");
    {
        let mut edited = values.borrow_mut();
        edited.set("size", 20.0);
        edited.set("extra", 5.0);
        edited.set("title", "hello");
        edited.set("indent", 7.0);
    }
    fixture.settle();

    let reset_panel = fixture.by_label("Reset Panel").expect("a resettable tab shows the Reset Panel button");
    fixture.click(&reset_panel).settle();
    assert!(pressed.get(), "the press is reported in the output");
    {
        let after = values.borrow();
        assert_eq!(after.number("size"), Some(12.0), "a keyed row goes back to its default");
        assert_eq!(after.text("title"), Some(""), "a text row goes back to its default");
        assert!(!after.contains("extra"), "a row without a default loses its key");
        assert_eq!(after.number("indent"), Some(7.0), "the other tab's keys keep their values");
        assert!(after.was_reset("character"), "the reset tab is marked by its key");
    }

    // The form's own Reset still restores everything from when the dialog opened, the other tab included.
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(2);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(values.borrow().number("indent"), Some(0.0), "Alt-Reset puts the other tab's keys back to the opening values");
}

/// The fields of the open dialog `id`, as automation lists them.
fn listed(host: &Rc<RefCell<DialogHost>>, id: DialogId) -> Value {
    host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap_or(Value::Null)
}

#[trial]
fn the_shown_tab_and_the_values_are_json_fields() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 700.0));
    let ctx = fixture.ctx().clone();
    let dialog =
        HostedPropertiesDialog::new("properties", DialogFields::new(), |values| PropertiesDialog::new("properties", "Properties", tabs(), values));
    let id = host.borrow_mut().open(dialog.previews());
    fixture.idle(10);
    let set = |field: &str, value: Value| host.borrow_mut().set_json_field(&ctx, id, field, value);

    let before = listed(&host, id);
    assert_eq!(before.get("tab"), Some(&json!("character")), "the shown tab is listed by its key: {before}");
    assert_eq!(before.get("preview"), Some(&json!(true)), "the Preview check box starts on: {before}");

    assert_eq!(set("tab", json!("paragraph")), Ok(()), "a tab key switches the tab");
    fixture.idle(4);
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("paragraph")));
    assert!(fixture.by_label("Indent").is_some(), "the dialog shows the tab the field named");
    assert!(set("tab", json!("nope")).is_err(), "an unknown tab key is refused");
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("paragraph")), "a refused tab changes nothing");

    assert_eq!(set("size", json!(30.0)), Ok(()), "a field of another tab is set");
    assert_eq!(listed(&host, id).get("size"), Some(&json!(30.0)));
    assert!(set("detail", json!("x")).is_err(), "a row its check box disables is refused");
    assert!(set("noSuchField", json!(1)).is_err(), "an unknown field is refused");

    assert_eq!(set("preview", json!(false)), Ok(()), "preview takes a bool");
    fixture.idle(4);
    let preview = fixture.by_label("Preview").expect("the dialog has the Preview check box");
    fixture.click(&preview).idle(4);
    assert_eq!(listed(&host, id).get("preview"), Some(&json!(true)), "the check box writes the field the host lists");
}

#[trial]
fn a_measuring_run_keeps_the_hosted_dialogs_tab() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = super::hosted::measured_fixture(&host);
    let ctx = fixture.ctx().clone();
    let dialog =
        HostedPropertiesDialog::new("properties", DialogFields::new(), |values| PropertiesDialog::new("properties", "Properties", tabs(), values));
    let id = host.borrow_mut().open(dialog);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "tab", json!("paragraph")), Ok(()), "the dialog opens on its second tab");
    fixture.frame(Vec::new());
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("paragraph")), "the first frame keeps the opening tab");
    fixture.idle(4);
    assert_eq!(listed(&host, id).get("tab"), Some(&json!("paragraph")), "later frames keep it too");
    assert!(fixture.by_label("Indent").is_some(), "the dialog shows the second tab's rows");
}

#[trial]
fn a_closed_dialog_leaves_its_bound_tab_alone() {
    let tab = Rc::new(Cell::new(1_usize));
    let (held, values) = (Rc::clone(&tab), Rc::new(RefCell::new(DialogFields::new())));
    let mut fixture = Fixture::new(move |ui| {
        let mut at = held.get();
        let mut open = false;
        let _ = PropertiesDialog::new("properties", "Properties", tabs(), Bind::bound(&mut *values.borrow_mut()))
            .opened(Bind::bound(&mut open))
            .tab(Bind::bound(&mut at))
            .show(ui);
        held.set(at);
    });
    fixture.room(Vec2::new(900.0, 700.0));
    fixture.idle(4);
    assert_eq!(tab.get(), 1, "a dialog that shows no body writes no tab");
}

/// The presses that reach a canvas under the hosted dialog `dialog` makes over that canvas's id. The canvas's host
/// passes its running tool's primary press in every pass, as `ToolHost::run` does; it passes the modal layer only
/// while the dialog keeps the canvas.
fn presses_under(dialog: impl FnOnce(egui::Id) -> HostedPropertiesDialog) -> u32 {
    let (host, canvas, presses) = (Rc::new(RefCell::new(DialogHost::new())), Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
    let (shown, seen, counted) = (Rc::clone(&host), Rc::clone(&canvas), Rc::clone(&presses));
    let mut fixture = Fixture::new(move |ui| {
        let surface = Button::new("Canvas").show(ui);
        let id = surface.response().id;
        seen.set(Some((id, surface.response().rect.center())));
        sampler::pass_tool_gesture(ui.ctx(), id, CanvasGesture::PRIMARY);
        if clicked(&surface) {
            counted.set(counted.get() + 1);
        }
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1200.0, 900.0));
    fixture.settle();
    let (id, at) = canvas.get().expect("the canvas showed");
    host.borrow_mut().open(dialog(id));
    fixture.idle(4);
    assert!(fixture.by_label("Size").is_some(), "the dialog shows");
    fixture.click_at(at).settle();
    presses.get()
}

/// The two-tab dialog over `canvas`.
fn over(canvas: egui::Id) -> HostedPropertiesDialog {
    HostedPropertiesDialog::new("properties", DialogFields::new(), move |values| {
        PropertiesDialog::new("properties", "Properties", tabs(), values).canvas(canvas)
    })
}

/// A dialog over `canvas` with one tab that does not reset, which shows as a tabbed parameter dialog.
fn plain_over(canvas: egui::Id) -> HostedPropertiesDialog {
    let tabs = vec![PropertiesTab::new("Character", vec![PropertyRow::field(Param::number("size", "Size", 12.0, 1.0, 0))])];
    HostedPropertiesDialog::new("properties", DialogFields::new(), move |values| {
        PropertiesDialog::new("properties", "Properties", tabs.clone(), values).canvas(canvas)
    })
}

// A dialog over a document canvas keeps that canvas's view usable under its modal layer, both as a form (Preview
// check box, Reset Panel) and as a tabbed parameter dialog. Without a canvas the press stays blocked.
#[trial]
fn a_dialog_over_a_canvas_keeps_it_open_as_a_form_and_as_a_parameter_dialog() {
    assert_eq!(presses_under(|canvas| over(canvas).previews()), 1, "the press reaches the canvas under the previewing dialog");
    assert_eq!(presses_under(over), 1, "the press reaches the canvas under the dialog with Reset Panel");
    assert_eq!(presses_under(plain_over), 1, "the press reaches the canvas under the tabbed parameter dialog");
    let covering = |_| {
        HostedPropertiesDialog::new("properties", DialogFields::new(), |values| PropertiesDialog::new("properties", "Properties", tabs(), values))
            .previews()
    };
    assert_eq!(presses_under(covering), 0, "a dialog without a canvas leaves the canvas blocked");
}

/// Whether any rectangle of `shapes` is filled with `color`.
fn paints(shapes: &[egui::Shape], color: egui::Color32) -> bool {
    shapes.iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => rect.fill == color,
        egui::Shape::Vec(inner) => paints(inner, color),
        _ => false,
    })
}

// The host's drawn color reaches a properties dialog's colour rows, both as a form (Preview check box) and as a
// tabbed parameter dialog, and leaves the values alone.
#[trial]
fn a_properties_colour_row_draws_the_hosts_drawn_color() {
    let (blue, yellow) = (craft_theme::Srgba::new(0.0, 0.0, 1.0, 1.0), craft_theme::Srgba::new(1.0, 1.0, 0.0, 1.0));
    let inverted: craft_ui::dialog::DrawnColors =
        std::sync::Arc::new(|c: craft_theme::Srgba| craft_theme::Srgba::new(1.0 - c.r, 1.0 - c.g, 1.0 - c.b, 1.0));
    for previews in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(Vec2::new(900.0, 700.0));
        let tabs = vec![PropertiesTab::new("Character", vec![PropertyRow::field(Param::new("tint", "Tint", ParamKind::color(None)))])];
        let opened = DialogFields::from_pairs([("tint", FieldValue::Color([0.0, 0.0, 1.0]))]);
        let dialog =
            HostedPropertiesDialog::new("properties", opened, move |values| PropertiesDialog::new("properties", "Properties", tabs.clone(), values));
        let id = host.borrow_mut().open(if previews { dialog.previews() } else { dialog });
        fixture.idle(10);
        assert!(paints(&fixture.frame_shapes(), blue.into()), "the row draws its own blue first (previews: {previews})");
        let before = listed(&host, id).get("tint").cloned();

        host.borrow_mut().drawn_colors(id, Some(std::sync::Arc::clone(&inverted)));
        fixture.idle(4);
        let shapes = fixture.frame_shapes();
        assert!(paints(&shapes, yellow.into()) && !paints(&shapes, blue.into()), "the row draws the host's color (previews: {previews})");
        assert_eq!(listed(&host, id).get("tint").cloned(), before, "the drawn color leaves the values (previews: {previews})");
    }
}
