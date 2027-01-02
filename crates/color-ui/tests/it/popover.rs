//! `ColorPopover`: the window kind beside its panel, and the picker's hex field inside a popover.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, PartKey};
use craft_color_ui::ui::{ColorPickerWords, ColorPopover, ColorPopoverKind, PickedColor};
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{Dismiss, Outside};
use craft_ui::contract::{Bind, Pad, Role, SaveKey, Show as _, ShowContainer as _, clicked};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::TextField;
use egui::{Key, Modifiers, Pos2, Rect, vec2};

const SLACK: f32 = 0.5;

/// The panel the colour bar's wells stand in, at the window's end: the window kind opens at its start.
const PANEL: Rect = Rect { min: Pos2::new(700.0, 40.0), max: Pos2::new(1000.0, 700.0) };

/// The one key every bar's window remembers its size under.
const WINDOW_SIZE: SaveKey = SaveKey::new("trial.color_window");

/// The wells of the bar, in order.
const WELLS: [&str; 2] = ["Fill", "Stroke"];

/// The bottom left corner's place among a window's resize grips.
const BOTTOM_LEFT_GRIP: u64 = 7;

/// What the bar holds: each well's colour and whether its window is open.
struct Bar {
    colors: [PickedColor; 2],
    open: [bool; 2],
}

/// The open window's rect; `None` while none shows.
fn window(fixture: &Fixture) -> Option<Rect> {
    fixture.by_role(Role::DIALOG).first().map(|window| window.rect)
}

/// Clicks the bar's button named `name`, then lets the window open.
fn open_well(fixture: &mut Fixture, name: &str) {
    let button = fixture.by_label(name).unwrap_or_else(|| panic!("the bar shows its {name} button"));
    fixture.click(&button).idle(4);
}

/// A colour bar whose wells open the picker as a window beside the bar's panel, sharing one remembered size, and close
/// it on a press outside unless Alt is held, as the production bar does. The window stands at the panel's start, moves
/// by its title and resizes at a free corner; with the hex field holding a draft the first Escape drops the draft and
/// the second closes the window, the colour as it was. The other well opens its window at the size left.
#[trial]
fn a_window_popover_stands_beside_its_panel_moves_by_its_title_resizes_to_a_remembered_size_and_drops_a_field_draft_on_close() {
    let start = PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6));
    let bar = Rc::new(RefCell::new(Bar { colors: [start; 2], open: [false; 2] }));
    let shown = bar.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut bar = shown.borrow_mut();
        let Bar { colors, open } = &mut *bar;
        let alt = ui.input(|input| input.modifiers.alt);
        let _ = Stack::new().surface(SurfaceKind::Panel).show_at(ui, PANEL, |ui, _| {
            for (i, (color, open)) in colors.iter_mut().zip(open.iter_mut()).enumerate() {
                let opener = Button::new(WELLS[i]).show(ui);
                if clicked(&opener) {
                    *open = !*open;
                }
                let out = ColorPopover::new(WELLS[i], Bind::bound(color))
                    .kind(ColorPopoverKind::Window)
                    .dismiss(Dismiss::new().outside(Outside::Keep))
                    .remember(WINDOW_SIZE)
                    .anchor(&opener, Bind::bound(&mut *open))
                    .show(ui);
                if out.pressed_outside && !alt {
                    *open = false;
                }
            }
        });
    });
    fixture.room(vec2(1000.0, 700.0));
    fixture.settle();
    assert!(window(&fixture).is_none(), "the window starts closed");

    open_well(&mut fixture, "Fill");
    let opened = window(&fixture).expect("the Fill button opens the window");
    assert!(opened.right() <= PANEL.left() + SLACK, "the window stands at the panel's start: {opened:?} beside {PANEL:?}");
    assert!(opened.top() < PANEL.bottom() && opened.bottom() > PANEL.top(), "the window stands beside the panel: {opened:?}");

    // The title row takes a drag; a click with no drag moves nothing.
    let title = fixture
        .by_role(Role::HEADING)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Fill"))
        .expect("the window shows its title row");
    fixture.click(&title).idle(2);
    let clicked_title = window(&fixture).expect("a click on the title keeps the window");
    assert!((clicked_title.min - opened.min).abs().max_elem() < SLACK, "a click on the title moves nothing: {opened:?} -> {clicked_title:?}");
    let by = vec2(-120.0, 50.0);
    fixture.drag(&title, by).idle(2);
    let moved = window(&fixture).expect("the window stays open through its move");
    assert!(
        (moved.min - (opened.min + by)).abs().max_elem() < SLACK,
        "the title drag moves the window by the pointer's travel: {opened:?} -> {moved:?}"
    );
    assert!((moved.size() - opened.size()).abs().max_elem() < SLACK, "the move keeps the size: {opened:?} -> {moved:?}");

    let node = fixture.by_role(Role::DIALOG).first().expect("the window is a dialog").node;
    let grip = pointer::part_rect_of_node(fixture.ctx(), node.into(), PartKey::new("resize_grip").at(BOTTOM_LEFT_GRIP))
        .expect("the window has a grip at its bottom left corner");
    fixture.drag_at(grip.center(), vec2(-60.0, 80.0)).idle(2);
    let resized = window(&fixture).expect("the window stays open through its resize");
    assert!(
        resized.width() > moved.width() + SLACK && resized.height() > moved.height() + SLACK,
        "the corner resizes the window: {moved:?} -> {resized:?}"
    );

    let hex = fixture.by_label(ColorPickerWords::default().hex.as_str()).expect("the window's picker shows its hex field");
    fixture.click(&hex);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("ff0000");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(window(&fixture).is_some(), "the first Escape is the hex field's: the window stays open");
    assert_eq!(bar.borrow().colors[0], start, "the dropped draft edits no colour");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(window(&fixture).is_none(), "the second Escape closes the window");
    assert!(!bar.borrow().open[0], "the close writes the bar's open state");
    assert_eq!(bar.borrow().colors[0], start, "the window closed with the colour as it was");

    open_well(&mut fixture, "Stroke");
    let stroke = window(&fixture).expect("the Stroke button opens its window");
    assert!((stroke.size() - resized.size()).abs().max_elem() < SLACK, "every well's window takes the size left: {resized:?} vs {stroke:?}");

    let outside = Pos2::new(8.0, 690.0);
    assert!(!stroke.contains(outside) && !PANEL.contains(outside), "the press lands outside the window and the bar");
    fixture.hold(Modifiers::ALT);
    fixture.click_at(outside).idle(2);
    fixture.hold(Modifiers::NONE);
    assert!(window(&fixture).is_some() && bar.borrow().open[1], "an Alt-press outside keeps the window open");
    fixture.click_at(outside).idle(4);
    assert!(window(&fixture).is_none() && !bar.borrow().open[1], "a plain press outside closes it");
}

/// The window of a well inside the panel's padding stands beside the panel, not beside the well.
#[trial]
fn a_window_popover_of_a_well_inside_its_panel_leaves_the_panel_uncovered() {
    let mut color = PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6));
    let mut fixture = Fixture::new(move |ui| {
        let _ = Stack::new().surface(SurfaceKind::Panel).pad(Pad::Regular).show_at(ui, PANEL, |ui, _| {
            let _ = ColorPopover::new("Fill", Bind::bound(&mut color)).kind(ColorPopoverKind::Window).show(ui);
        });
    });
    fixture.room(vec2(1000.0, 700.0));
    fixture.settle();
    let well = fixture.by_label("Fill").expect("the panel shows the well");
    assert!(well.rect.left() > PANEL.left() + SLACK, "premise: the well is inside the panel's padding: {:?}", well.rect);
    fixture.click(&well).idle(4);
    let opened = window(&fixture).expect("the well opens the window");
    assert!((opened.right() - PANEL.left()).abs() <= SLACK, "the window ends where the panel starts: {opened:?} beside {PANEL:?}");
}

/// The name of the host's own field under the picker.
const NOTE: &str = "Note";

/// What the hex trial's host holds: the colour, the text of another field in the popover, and the colours of the
/// finished edits the popover reported.
struct HexHost {
    color: PickedColor,
    note: String,
    edits: Vec<PickedColor>,
}

/// A hex code typed into the picker's hex field and left there is applied when another field takes the focus: one
/// finished edit, to the typed colour.
#[trial]
fn a_hex_code_typed_is_applied_when_another_widget_takes_the_focus() {
    let start = PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6));
    let host = Rc::new(RefCell::new(HexHost { color: start, note: String::new(), edits: Vec::new() }));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let HexHost { color, note, edits } = &mut *host;
        let opener = Button::new("Fill").show(ui);
        let out = ColorPopover::new("Fill colour", Bind::bound(color))
            .anchor(&opener, Bind::given(true))
            .below(|ui| {
                let _ = TextField::new(NOTE, Bind::bound(&mut *note)).show(ui);
            })
            .show(ui);
        edits.extend(out.events.iter().filter_map(|event| match event {
            EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(*after),
            _ => None,
        }));
    });
    fixture.room(vec2(800.0, 900.0));
    fixture.settle();

    let hex = fixture.by_label(ColorPickerWords::default().hex.as_str()).expect("the popover's picker shows its hex field");
    fixture.click(&hex);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("ff0000");
    fixture.idle(2);
    assert!(host.borrow().edits.is_empty(), "a code still being typed is no finished edit");

    let note = fixture.by_label(NOTE).expect("the field under the picker");
    fixture.click(&note).idle(2);
    let typed = Srgba::from_hex("ff0000").expect("a hex code");
    let host = host.borrow();
    assert_eq!(host.edits.len(), 1, "the focus leaving the hex field applies its code once: {:?}", host.edits);
    assert_eq!(host.edits[0].color.to_rgba(), typed.to_rgba(), "the edit is the typed colour");
    assert_eq!(host.color.color.to_rgba(), typed.to_rgba(), "the bound colour takes the typed code");
}

/// A window popover says how it closed: Escape as Escape, its Close button as a request, so a caller that keeps a pick
/// waiting across Escape can still close on Close.
#[trial]
fn a_window_popover_tells_escape_from_its_close_button() {
    let closes = Rc::new(RefCell::new(Vec::new()));
    let seen = closes.clone();
    let (mut color, mut open) = (PickedColor::rgb(Srgba::rgb(0.2, 0.4, 0.6)), false);
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Fill").show(ui);
        if clicked(&opener) {
            open = !open;
        }
        let out = ColorPopover::new("Fill", Bind::bound(&mut color)).kind(ColorPopoverKind::Window).anchor(&opener, Bind::bound(&mut open)).show(ui);
        seen.borrow_mut().extend(out.closed);
    });
    fixture.room(vec2(1000.0, 700.0));
    fixture.settle();

    open_well(&mut fixture, "Fill");
    assert!(window(&fixture).is_some(), "the button opens the window");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(window(&fixture).is_none(), "Escape closes the window");
    assert_eq!(closes.borrow().as_slice(), [CloseReason::Escape], "the close is reported once, as Escape");

    open_well(&mut fixture, "Fill");
    let close = fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Close"))
        .expect("the window's title row shows its Close button");
    fixture.click(&close).idle(4);
    assert!(window(&fixture).is_none(), "the Close button closes the window");
    assert_eq!(closes.borrow().as_slice(), [CloseReason::Escape, CloseReason::Requested], "the Close button is reported as a request");
}
