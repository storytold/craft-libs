//! An adjustment restyles the keyboard focus but can't take it away: a cue the app made visible stays as it is, and where
//! nothing visible is left the control has a focus ring.

use craft_behavior::keyed;
use craft_theme::{Contrast, Mode, ThemeId};
use craft_ui::buttons::{Button, ButtonStyle, CommandSearch};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Validity};
use craft_ui::layout_components::Stack;
use craft_ui::list::{EventList, EventListStyle, ListRow, LogListLook};
use craft_ui::pickers::{Anchor9, ReferencePoint, ReferencePointStyle};
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::env::{Message, Overrides, with_env};
use craft_ui::style::{Adjust, Flags, FocusLook, Stateful, States, StyleColor, SurfaceKind, SurfaceLook, TokenAdjust};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{FieldLook, FieldStyle, NumberField, NumberLook, TextField};
use egui::{Color32, Event, Key, Modifiers, Rect, Shape, Stroke, UiBuilder, Vec2, pos2, vec2};

/// The colour of the cues the app makes itself.
const OWN: Color32 = Color32::from_rgb(200, 0, 200);
/// A colour the app gives a line in every state.
const PLAIN: Color32 = Color32::from_rgb(0, 120, 120);
/// The colour the app gives a warning or a failure.
const AMBER: StyleColor = StyleColor(Color32::from_rgb(200, 150, 0));
/// The width of the app's own thick ring.
const THICK: f32 = 5.0;

fn clear() -> Stateful<StyleColor> {
    Stateful::new(StyleColor(Color32::TRANSPARENT))
}

/// `OWN` with the keyboard focus, nothing without it.
fn own_with_focus() -> Stateful<StyleColor> {
    clear().when(Flags::FOCUSED, StyleColor(OWN))
}

fn no_lines(surface: &mut SurfaceLook) {
    (surface.border, surface.inner, surface.ring) = (None, None, None);
}

/// A colour a control draws around itself or fills itself with, and how wide the line is; a fill has no width.
type Drawn = (Color32, Option<f32>);

/// What `shapes` draw around or over `control`.
fn drawn(shapes: &[Shape], control: Rect) -> Vec<Drawn> {
    let whole = |rect: &Rect| rect.expand(1.0).contains_rect(control.shrink(2.0)) && control.expand(8.0).contains_rect(*rect);
    let rects = shapes.iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None }).filter(|rect| whole(&rect.rect));
    let line = |stroke: Stroke| (stroke.color.a() > 0 && stroke.width >= 0.25).then_some((stroke.color, Some(stroke.width)));
    let fill = |color: Color32| (color.a() > 0).then_some((color, None));
    rects.flat_map(|rect| [line(rect.stroke), fill(rect.fill)]).flatten().collect()
}

/// The state a control is shown in.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
    focused: bool,
    invalid: bool,
    warned: bool,
}

const REST: Shown = Shown { focused: false, invalid: false, warned: false };
const FOCUSED: Shown = Shown { focused: true, ..REST };
const INVALID: Shown = Shown { invalid: true, ..REST };
const FOCUSED_INVALID: Shown = Shown { focused: true, ..INVALID };
const WARNED: Shown = Shown { warned: true, ..REST };
const FOCUSED_WARNED: Shown = Shown { focused: true, ..WARNED };

/// Shows a control at a place in a state.
type Show = fn(&mut egui::Ui, Rect, Shown);

/// The size a control is shown in.
const WIDE: Vec2 = vec2(120.0, 24.0);

fn button(ui: &mut egui::Ui, at: Rect, _: Shown) {
    Button::new("Apply").show_at(ui, at);
}

/// A button that gives its ring the app's colour itself, after the adjustments around it.
fn own_ring(ui: &mut egui::Ui, at: Rect, _: Shown) {
    static OWN_RING: Adjust<ButtonStyle> = Adjust::new("test.cues.own_ring", |s, _| s.focus.stroke.color = OWN);
    Button::new("Apply").adjust(&OWN_RING).show_at(ui, at);
}

fn field(ui: &mut egui::Ui, at: Rect, shown: Shown) {
    let check: fn(&String) -> Validity<String> = match shown {
        Shown { invalid: true, .. } => |_| Validity::Refuse(Message::new("Not accepted")),
        Shown { warned: true, .. } => |_| Validity::Warn(Message::new("Long")),
        _ => |_| Validity::Ok,
    };
    TextField::new("Name", Bind::bound(&mut String::from("Layer")).check(check)).show_at(ui, at);
}

/// Shows `control` on a panel, where the window's own ground may be another colour.
fn on_panel(ui: &mut egui::Ui, at: Rect, control: Show) {
    ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
        let _ = Stack::new().surface(SurfaceKind::Panel).show(ui, |ui, _| control(ui, at, REST));
    });
}

/// A number whose box shows only while it has the focus.
fn number(ui: &mut egui::Ui, at: Rect, _: Shown) {
    let plain = |o: &mut Overrides| {
        o.values.set(NumberLook::Plain);
    };
    with_env(ui, plain, |ui| NumberField::new("Size", Bind::given(Some(12.0))).show_at(ui, at));
}

/// A text field whose box shows only while it has the focus.
fn inline(ui: &mut egui::Ui, at: Rect, _: Shown) {
    TextField::new("Name", Bind::given(String::from("Layer"))).look(FieldLook::Inline).show_at(ui, at);
}

fn search(ui: &mut egui::Ui, at: Rect, _: Shown) {
    CommandSearch::new(CommandRef::new("demo.find"), "Search commands").show_at(ui, at);
}

/// A list of one event that has no surface of its own.
fn events(ui: &mut egui::Ui, at: Rect, _: Shown) {
    let plain = |o: &mut Overrides| {
        o.values.set(LogListLook::Plain);
    };
    with_env(ui, plain, |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
            let source = keyed(&[0_u64], |key: &u64| *key);
            let _ = EventList::new("Events").show_items(ui, &source, &mut |_, _| ListRow::new("Saved"));
        });
    });
}

/// The themes the rows are shown in: a flat one in both modes, and a bevelled one whose fields have no edge at rest and whose
/// buttons have a frame beside the ring while they are focused.
const LOOKS: [Look; 3] = [DARK, LIGHT, ("craft.classic", Mode::Dark, Contrast::Standard)];
const DARK: Look = ("craft.graphite", Mode::Dark, Contrast::High);
const LIGHT: Look = ("craft.graphite", Mode::Light, Contrast::Standard);

/// The window's ground is further from a field's fill than the panel here.
const PALE: Look = ("craft.pro-light-gray", Mode::Light, Contrast::Standard);

type Look = (&'static str, Mode, Contrast);

/// Two states of a control; what it draws in the second and not in the first is the cue.
type Pair = (Shown, Shown);

/// The cue between the two `states` of the control `show` shows under `scope`.
fn cue((theme, mode, contrast): Look, show: Show, (off, on): Pair, scope: fn(&mut Overrides)) -> Vec<Drawn> {
    let place = |top: f32| Rect::from_min_size(pos2(20.0, top), WIDE);
    let (first, second) = (place(20.0), place(100.0));
    let mut fixture = Fixture::new(move |ui| {
        with_env(ui, scope, |ui| {
            show(ui, first, on);
            show(ui, second, off);
        });
    });
    fixture.theme_id(ThemeId::parse(theme).expect("a theme id")).theme(mode, contrast).settle();
    let mut shapes = |focused: bool, at: Rect| {
        if focused {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
            let focused = fixture.focused().and_then(|owner| fixture.node_of(owner));
            assert!(focused.is_some_and(|control| at.expand(1.0).contains_rect(control.rect)), "Tab focuses the control at {at}");
        }
        drawn(&fixture.frame_shapes(), at)
    };
    let (mut on, off) = (shapes(on.focused, first), shapes(off.focused, second));
    on.retain(|drawn| !off.contains(drawn));
    on
}

/// What a row expects of the cue.
#[derive(Clone, Copy, Debug)]
enum Want {
    /// A line in a colour of the shared cue: its ring, or a line of it the app left.
    Shared,
    /// A line in any colour.
    Seen,
    /// The app's own line, at least this wide, and no shared one beside it.
    Line(f32),
    /// The app's own fill, and no shared cue beside it.
    Fill,
}

type Row = (&'static str, Pair, fn(&mut Overrides), Want);

macro_rules! adjusted {
    ($style:ty, $change:expr) => {
        |o: &mut Overrides| {
            static CHANGE: Adjust<$style> = Adjust::new(concat!("test.cues.", line!()), $change);
            o.adjust(&CHANGE);
        }
    };
}

macro_rules! tokens {
    ($change:expr) => {
        |o: &mut Overrides| {
            static CHANGE: TokenAdjust = TokenAdjust::new(concat!("test.cues.", line!()), $change);
            o.adjust_tokens(&CHANGE);
        }
    };
}

const BUTTONS: &[Row] = &[
    ("a ring without a width", (REST, FOCUSED), adjusted!(ButtonStyle, |s, _| s.focus.stroke.width = 0.0), Want::Shared),
    ("a ring with a negative width", (REST, FOCUSED), adjusted!(ButtonStyle, |s, _| s.focus.stroke.width = -2.0), Want::Shared),
    ("a ring too thin to see", (REST, FOCUSED), adjusted!(ButtonStyle, |s, _| s.focus.stroke.width = 0.1), Want::Shared),
    ("a clear ring", (REST, FOCUSED), adjusted!(ButtonStyle, |s, _| s.focus.stroke.color = Color32::TRANSPARENT), Want::Shared),
    (
        "no ring and no lines",
        (REST, FOCUSED),
        adjusted!(ButtonStyle, |s, _| {
            s.focus = FocusLook::new(Stroke::NONE, 0.0);
            no_lines(&mut s.surface);
        }),
        Want::Shared,
    ),
    ("a button made a well", (REST, FOCUSED), adjusted!(ButtonStyle, |s, _| s.surface.kind = Some(SurfaceKind::Well)), Want::Shared),
    ("a focus token without a width", (REST, FOCUSED), tokens!(|t, _| t.stroke.focus = 0.0), Want::Shared),
    ("a clear focus token", (REST, FOCUSED), tokens!(|t, _| t.color.line.focus = craft_theme::Rgba::TRANSPARENT), Want::Shared),
    (
        "a thicker ring in the app's colour",
        (REST, FOCUSED),
        adjusted!(ButtonStyle, |s, _| {
            s.focus.stroke = Stroke::new(THICK, OWN);
        }),
        Want::Line(THICK),
    ),
    (
        "the focus on the edge of a button",
        (REST, FOCUSED),
        adjusted!(ButtonStyle, |s, _| {
            s.focus.stroke = Stroke::NONE;
            (s.surface.border, s.surface.border_width) = (Some(own_with_focus()), 2.0);
        }),
        Want::Line(1.0),
    ),
    (
        "the focus in the fill of a button",
        (REST, FOCUSED),
        adjusted!(ButtonStyle, |s, _| {
            s.focus.stroke = Stroke::NONE;
            s.surface.kind = None;
            s.surface.fill = own_with_focus();
        }),
        Want::Fill,
    ),
    (
        "a ring of the surface too thin to see",
        (REST, FOCUSED),
        adjusted!(ButtonStyle, |s, _| {
            s.focus.stroke = Stroke::NONE;
            (s.surface.ring, s.surface.ring_width) = (Some(own_with_focus()), 0.1);
        }),
        Want::Shared,
    ),
];

const FIELDS: &[Row] = &[
    ("no edge", (REST, FOCUSED), adjusted!(FieldStyle, |s, _| no_lines(&mut s.surface)), Want::Shared),
    ("an edge in one colour", (REST, FOCUSED), adjusted!(FieldStyle, |s, _| s.surface.border = Some(Stateful::new(StyleColor(PLAIN)))), Want::Shared),
    ("a clear edge", (REST, FOCUSED), adjusted!(FieldStyle, |s, _| s.surface.border = Some(clear())), Want::Shared),
    ("an edge without a width", (REST, FOCUSED), adjusted!(FieldStyle, |s, _| s.surface.border_width = 0.0), Want::Shared),
    (
        "an edge in the focus colour",
        (REST, FOCUSED),
        adjusted!(FieldStyle, |s, cx| {
            s.surface.border = Some(Stateful::new(cx.color(cx.tokens.color.line.focus)));
        }),
        Want::Shared,
    ),
    ("no edge on an invalid field, focused", (INVALID, FOCUSED_INVALID), adjusted!(FieldStyle, |s, _| no_lines(&mut s.surface)), Want::Shared),
    (
        "a clear focus edge on an invalid field, whose failure line moves inward with the focus",
        (INVALID, FOCUSED_INVALID),
        adjusted!(FieldStyle, |s, _| {
            for (mask, ink) in s.surface.border.iter_mut().flat_map(|edge| &mut edge.when) {
                if mask.0 == Flags::FOCUSED {
                    *ink = StyleColor(Color32::TRANSPARENT);
                }
            }
        }),
        Want::Shared,
    ),
    ("a clear focus token", (REST, FOCUSED), tokens!(|t, _| t.color.line.focus = craft_theme::Rgba::TRANSPARENT), Want::Shared),
    (
        "the focus edge of a field in the app's colour",
        (REST, FOCUSED),
        adjusted!(FieldStyle, |s, _| {
            s.surface.border = Some(own_with_focus());
        }),
        Want::Line(1.0),
    ),
    (
        "the focus edge beside a failure edge, both the app's",
        (REST, FOCUSED),
        adjusted!(FieldStyle, |s, _| {
            (s.surface.border, s.surface.inner) =
                (Some(Stateful::new(StyleColor(PLAIN)).when(Flags::INVALID, AMBER).when(Flags::FOCUSED, StyleColor(OWN))), None);
        }),
        Want::Line(1.0),
    ),
    (
        "the shared line inside the app's failure edge, which shows with the focus",
        (INVALID, FOCUSED_INVALID),
        adjusted!(FieldStyle, |s, _| {
            s.surface.border = Some(Stateful::new(StyleColor(PLAIN)).when(Flags::INVALID, AMBER).when(Flags::FOCUSED, StyleColor(OWN)));
        }),
        Want::Seen,
    ),
    (
        "the focus edge of a field in the failure colour",
        (REST, FOCUSED),
        adjusted!(FieldStyle, |s, cx| {
            s.surface.border = Some(Stateful::new(cx.recording_edge()).when(Flags::FOCUSED, StyleColor(OWN)));
        }),
        Want::Line(1.0),
    ),
    (
        "the focus on a warned field, under the app's warning edge",
        (WARNED, FOCUSED_WARNED),
        adjusted!(FieldStyle, |s, _| {
            s.surface.border = Some(Stateful::new(StyleColor(PLAIN)).when(Flags::WARN, AMBER));
        }),
        Want::Shared,
    ),
    ("the focus on the inner line", (REST, FOCUSED), INNER, Want::Line(1.0)),
];

/// An edge in one colour, and the focus on the line inside it.
const INNER: fn(&mut Overrides) = adjusted!(FieldStyle, |s, _| {
    (s.surface.border, s.surface.inner) = (Some(Stateful::new(StyleColor(PLAIN))), Some(own_with_focus()));
});

/// Controls that make their surface from a field's, a list without a surface, and a button with an adjustment of its own.
const OTHERS: &[(Show, Row)] = &[
    (search, ("the focus on the inner line of a field, which a command search has not", (REST, FOCUSED), INNER, Want::Shared)),
    (
        number,
        (
            "the focus in the fill of a number without a box",
            (REST, FOCUSED),
            adjusted!(FieldStyle, |s, _| {
                (s.surface.border, s.surface.fill) = (None, own_with_focus());
            }),
            Want::Shared,
        ),
    ),
    (
        events,
        (
            "the focus on the edge of a list that has none",
            (REST, FOCUSED),
            adjusted!(EventListStyle, |s, _| {
                (s.surface, s.focus) = (Some(SurfaceLook::new(clear()).border(own_with_focus(), 2.0)), None);
            }),
            Want::Line(2.0),
        ),
    ),
    (
        own_ring,
        (
            "a well, and a ring the instance recolours",
            (REST, FOCUSED),
            adjusted!(ButtonStyle, |s, _| s.surface.kind = Some(SurfaceKind::Well)),
            Want::Shared,
        ),
    ),
];

/// Controls whose box shows only with the focus, on a panel that has nearly the colour of the box.
const BOXLESS: &[(Show, Row)] = &[
    (
        |ui, at, _| on_panel(ui, at, number),
        (
            "an edge in one colour on a number",
            (REST, FOCUSED),
            adjusted!(FieldStyle, |s, _| s.surface.border = Some(Stateful::new(StyleColor(PLAIN)))),
            Want::Shared,
        ),
    ),
    (
        |ui, at, _| on_panel(ui, at, inline),
        ("no edge on a text field", (REST, FOCUSED), adjusted!(FieldStyle, |s, _| no_lines(&mut s.surface)), Want::Shared),
    ),
];

/// The rows of the control `show` whose cue is not what they want in one of `looks`.
fn wrong(show: Show, rows: &[Row], looks: &[Look]) -> Vec<String> {
    let mut wrong = Vec::new();
    for &look in looks {
        let mut shared: Vec<(Pair, Vec<Drawn>)> = Vec::new();
        for &(name, states, scope, want) in rows {
            let at = shared.iter().position(|(known, _)| *known == states).unwrap_or_else(|| {
                shared.push((states, cue(look, show, states, |_| {})));
                shared.len() - 1
            });
            let shared = &shared[at].1;
            assert!(!shared.is_empty(), "{name}: the shared look shows the cue in {look:?}");
            let shown = cue(look, show, states, scope);
            let left = shown.iter().any(|(color, line)| line.is_some() && shared.iter().any(|(was, _)| was == color));
            let own = |line: Option<f32>| shown.iter().any(|&(color, width)| color == OWN && (width.is_none() == line.is_none()) && width >= line);
            let right = match want {
                Want::Shared => left,
                Want::Seen => shown.iter().any(|(_, line)| line.is_some()),
                Want::Line(least) => own(Some(least)),
                Want::Fill => own(None),
            };
            // The shared ring is the widest line of the shared cue.
            let ring = shared.iter().max_by(|a, b| a.1.unwrap_or(0.0).total_cmp(&b.1.unwrap_or(0.0))).map(|ring| ring.0);
            let doubled = matches!(want, Want::Line(_) | Want::Fill) && shown.iter().any(|&(color, line)| Some(color) == ring && line.is_some());
            if !right || doubled {
                wrong.push(format!("{name} in {look:?}: draws {shown:?}, not {want:?} (shared {shared:?})"));
            }
        }
    }
    wrong
}

#[trial]
fn an_adjustment_never_removes_the_focus_of_a_button() {
    let wrong = wrong(button, BUTTONS, &LOOKS);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[trial]
fn an_adjustment_never_removes_the_focus_of_a_field() {
    let wrong = wrong(field, FIELDS, &LOOKS);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[trial]
fn an_adjustment_never_removes_the_focus_of_a_control_with_another_surface() {
    let wrong: Vec<String> = OTHERS.iter().flat_map(|&(show, row)| wrong(show, &[row], &LOOKS)).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The box that appears with the focus is no cue where it can't be told from the panel, also in a theme whose window ground is
/// further from it.
#[trial]
fn a_field_that_takes_the_fill_of_its_panel_with_the_focus_has_a_ring() {
    let wrong: Vec<String> = BOXLESS.iter().flat_map(|&(show, row)| wrong(show, &[row], &[DARK, LIGHT, PALE])).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A component with parts shows its ring round the active one, which an edge round the whole doesn't tell.
#[trial]
fn the_ring_stays_on_the_active_part_when_the_focus_moves_to_the_edge() {
    let edge = adjusted!(ReferencePointStyle, |s, _| {
        s.focus.stroke = Stroke::NONE;
        (s.surface.border, s.surface.border_width) = (Some(Stateful::new(StyleColor(PLAIN)).when(Flags::FOCUSED, StyleColor(OWN))), 1.0);
    });
    let mut fixture = Fixture::new(move |ui| {
        with_env(ui, edge, |ui| ReferencePoint::new("Reference point", Bind::given(Some(Anchor9::Centre))).show(ui));
    });
    fixture.settle();
    let mut lines = |key: Key| -> Vec<(Rect, Color32)> {
        fixture.key(key, Modifiers::NONE).settle();
        let shapes = fixture.frame_shapes();
        let rects = shapes.iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None });
        rects.filter(|rect| rect.stroke.width >= 0.25 && rect.stroke.color.a() > 0).map(|rect| (rect.rect, rect.stroke.color)).collect()
    };
    let (first, second) = (lines(Key::Tab), lines(Key::ArrowLeft));
    assert!(first != second, "the ring moves with the active point: {first:?}");
}

/// A surface that shows the focus in its hover fill tells it whether the pointer is over it or not.
#[trial]
fn a_focus_fill_that_is_the_hover_fill_needs_no_ring_under_the_pointer() {
    let fill = adjusted!(ButtonStyle, |s, _| {
        s.focus.stroke = Stroke::NONE;
        s.surface.kind = None;
        no_lines(&mut s.surface);
        let (clear, own) = (StyleColor(Color32::TRANSPARENT), StyleColor(OWN));
        s.surface.fill = Stateful::new(clear).off(States::new(clear, own, own, clear)).when(Flags::FOCUSED, own);
    });
    let at = Rect::from_min_size(pos2(20.0, 20.0), WIDE);
    let mut fixture = Fixture::new(move |ui| with_env(ui, fill, |ui| button(ui, at, FOCUSED)));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let away = drawn(&fixture.frame_shapes(), at);
    fixture.frame(vec![Event::PointerMoved(at.center())]).settle();
    let over = drawn(&fixture.frame_shapes(), at);
    assert_eq!((away.as_slice(), over.as_slice()), ([(OWN, None)].as_slice(), [(OWN, None)].as_slice()));
}
