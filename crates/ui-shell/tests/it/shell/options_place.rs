//! The options bar's place: a drag of its grip docks or floats it on the release; Escape, a blur and a release outside
//! the body leave it where it was.

use craft_behavior::IconId;
use craft_i18n::Direction;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{
    Bind, ContainerProps, DropMark, DropOperation, DropTarget, DropZone, Mount, Overlay, Props as _, Show as _, ShowContainer as _, Sizing,
};
use craft_ui::display::Text;
use craft_ui::layout_components::Row;
use craft_ui::runtime::drag::{self, zone_target};
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::runtime::frame::{ChromeToggle, request_chrome_toggle};
use craft_ui::shell::{AppShell, BarGrip, OptionsBarDrag, OptionsBarPlace, ScreenMode};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use egui::emath::TSTransform;
use egui::{Event, Key, Modifiers, Pos2, Rect, ViewportId, pos2, vec2};
use std::cell::Cell;

/// What one frame of the shell showed.
struct Seen {
    grip: Rect,
    content: Rect,
    body: Rect,
    options: Option<Rect>,
    clip: Rect,
}

#[derive(Clone, Copy)]
enum StatusAdded {
    Before,
    After,
}

/// A window shell whose options bar holds a grip, with the place the bar writes.
struct Window {
    frames: Frames,
    place: OptionsBarPlace,
    mode: ScreenMode,
    /// Whether the bottom band docks the bar.
    bottom_dock: bool,
    dock_band: u16,
    /// A status bar, added before the options bar, after it, or not at all.
    status: Option<StatusAdded>,
    fixed_float: bool,
    wide_content: bool,
    padded_bar: bool,
    /// The grip leads the bar as its leading group.
    leading_grip: bool,
    scale: f32,
}

impl Window {
    fn new() -> Self {
        Window {
            frames: Frames::new(),
            place: OptionsBarPlace::default(),
            mode: ScreenMode::Standard,
            bottom_dock: true,
            dock_band: 0,
            status: None,
            fixed_float: false,
            wide_content: false,
            padded_bar: false,
            leading_grip: false,
            scale: 1.0,
        }
    }

    fn pass(&mut self, events: Vec<Event>) -> Seen {
        let Window { frames, place, mode, bottom_dock, dock_band, status, fixed_float, wide_content, padded_bar, leading_grip, scale } = self;
        let bottom_dock = *bottom_dock;
        let mut seen = Seen { grip: Rect::NOTHING, content: Rect::NOTHING, body: Rect::NOTHING, options: None, clip: Rect::NOTHING };
        frames.frame(events, |ui| {
            if *scale != 1.0 {
                ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(*scale));
            }
            let mut grip = Rect::NOTHING;
            let mut content = Rect::NOTHING;
            let mut clip = Rect::NOTHING;
            let shell = AppShell::new(WindowKey::main());
            let shell = if *fixed_float { shell.fixed_floating_options_bar(160, 7, 18) } else { shell };
            fn status_bar(shell: AppShell<'_, ()>) -> AppShell<'_, ()> {
                shell.status(true, |_| None, |ui, _, _: &mut ()| drop(Text::new("Status").show(ui)))
            }
            let shell = shell.screen_mode(Bind::bound(&mut *mode)).options_place(Bind::bound(&mut *place)).options_bottom_dock(bottom_dock);
            let shell = if matches!(status, Some(StatusAdded::Before)) { status_bar(shell) } else { shell };
            let shell = shell.options_dock_band(*dock_band).options_bar(
                true,
                |_| None,
                |ui, _, _: &mut ()| {
                    clip = ui.clip_rect();
                    if *leading_grip {
                        Bar::new("Options", BarKind::Options).leading(|ui, _| grip = BarGrip::new().show(ui).rect).show(ui, |ui, _| {
                            content = IconButton::new(IconId::new("house")).label("Home").show(ui).rect;
                        });
                        return;
                    }
                    let mut show_grip = |ui: &mut egui::Ui| {
                        grip = BarGrip::new().show(ui).rect;
                        let contents =
                            if *wide_content { "Options with far more than one fixed bar's worth of controls ".repeat(10) } else { "Options".into() };
                        content = Text::new(contents).show(ui).rect;
                    };
                    if *padded_bar {
                        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                            Row::new().show(ui, |ui, _| show_grip(ui));
                        });
                    } else {
                        show_grip(ui);
                    }
                },
            );
            let shell = if matches!(status, Some(StatusAdded::After)) { status_bar(shell) } else { shell };
            let out = shell.body(|_, _, _| {}).show(ui, &mut ());
            let options = out.regions.slots.iter().find(|(key, _)| *key == "options").map(|(_, rect)| *rect);
            seen = Seen { grip, content, body: out.regions.body, options, clip };
        });
        seen
    }

    fn settle(&mut self) -> Seen {
        (0..3).map(|_| self.pass(Vec::new())).last().expect("three passes")
    }

    /// Presses the grip, drags it past the slop and on to `to`, and stops there with the button held. Returns what the
    /// next frame shows.
    fn hold(&mut self, to: Pos2) -> Seen {
        let seen = self.settle();
        let from = seen.grip.intersect(seen.clip).center();
        self.pass(vec![moved(from)]);
        self.pass(vec![press(from)]);
        self.pass(vec![moved(from + vec2(0.0, 24.0))]);
        self.pass(vec![moved(to)]);
        self.pass(Vec::new())
    }

    /// Releases at `at` and lets the shell settle.
    fn drop_at(&mut self, at: Pos2) -> Seen {
        self.pass(vec![release(at)]);
        self.settle()
    }
}

fn escape() -> Event {
    Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

#[trial]
fn dragging_the_bar_grip_docks_or_floats_the_options_bar_and_escape_leaves_it() {
    let mut window = Window::new();
    let docked = window.settle();
    let bar = docked.options.expect("the bar shows in the top slot");
    let body = docked.body;
    assert!(bar.bottom() <= body.top() + 0.5, "docked at the top, the bar is above the body");
    let grab = docked.grip.center() - bar.min;

    let from = docked.grip.center();
    window.pass(vec![moved(from)]);
    window.pass(vec![press(from)]);
    window.pass(vec![release(from)]);
    window.settle();
    assert_eq!(window.place, OptionsBarPlace::default(), "a press with no drag changes nothing");

    let middle = body.center();
    window.hold(middle);
    assert_eq!(window.place, OptionsBarPlace::default(), "the bar stays where it is until the release");
    let floating = window.drop_at(middle);
    let at = window.place.at.expect("a released floating bar has a place");
    assert!(floating.grip.x_range().contains(middle.x), "the grip lands at the pointer, at {:?} for {middle:?}", floating.grip);
    assert!(window.place.floating && !window.place.bottom, "a release between the bands floats the bar");
    assert!(floating.body.top() < body.top(), "the body takes the band the bar left");
    assert!((at[1] - (middle.y - grab.y - floating.body.top())).abs() < 0.5, "the bar keeps the grab: pointer minus grab, relative to the body");
    assert!(floating.options.is_none(), "a floating bar claims no slot");
    assert!(floating.body.height() > body.height(), "a floating bar takes no room from the body");

    let to_bottom = pos2(floating.body.center().x, floating.body.bottom() - 2.0);
    window.hold(to_bottom);
    let bottom = window.drop_at(to_bottom);
    assert_eq!(window.place, OptionsBarPlace::new(true, false, Some(at)), "the bottom band docks the bar and docking keeps the corner");
    assert!(
        bottom.options.expect("the bar shows in the bottom slot").top() >= bottom.body.bottom() - 0.5,
        "docked at the bottom, the bar is below the body"
    );

    let to_top = pos2(bottom.body.center().x, bottom.body.top() + 2.0);
    window.hold(to_top);
    window.drop_at(to_top);
    assert_eq!(window.place, OptionsBarPlace::new(false, false, Some(at)), "the top band docks the bar at the top");

    let rest = window.place;
    window.hold(middle);
    window.pass(vec![escape()]);
    window.drop_at(middle);
    assert_eq!(window.place, rest, "Escape leaves the drag");

    let outside = pos2(-40.0, -40.0);
    window.hold(middle);
    window.pass(vec![moved(outside)]);
    window.drop_at(outside);
    assert_eq!(window.place, rest, "a release outside the body leaves the bar");

    window.hold(middle);
    window.pass(vec![Event::WindowFocused(false)]);
    window.drop_at(middle);
    assert_eq!(window.place, rest, "losing the window's focus leaves the drag");
}

#[trial]
fn without_the_bottom_dock_only_the_top_band_docks_the_options_bar() {
    let mut window = Window { bottom_dock: false, ..Window::new() };
    let docked = window.settle();
    let to_bottom = pos2(docked.body.center().x, docked.body.bottom() - 2.0);
    window.hold(to_bottom);
    let floating = window.drop_at(to_bottom);
    assert!(window.place.floating && !window.place.bottom, "a release in the bottom band floats the bar");
    assert!(floating.options.is_none(), "the floating bar claims no slot");

    let to_top = pos2(floating.body.center().x, floating.body.top() + 2.0);
    window.hold(to_top);
    let top = window.drop_at(to_top);
    assert!(!window.place.floating && !window.place.bottom, "the top band still docks the bar");
    assert!(top.options.expect("the bar shows in the top slot").bottom() <= top.body.top() + 0.5, "docked at the top, the bar is above the body");
}

/// photocraft#31317: the docked grip stood at the top of the bar, and only its icon's square took the drag.
#[trial]
fn a_docked_leading_grip_stands_on_the_controls_line_and_the_whole_end_of_the_bar_drags() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let window = || {
            let mut window = Window { leading_grip: true, ..Window::new() };
            window.frames.root(RootEnv::default().direction(direction));
            window
        };
        let docked = window().settle();
        let (bar, home) = (docked.options.expect("the bar shows in the top slot"), docked.content);
        assert!((docked.grip.center().y - home.center().y).abs() < 1.0, "{direction:?}: the grip stands on the line of the controls");

        // From the bar's start edge to just before the first control.
        let (edge, inner) = match direction {
            Direction::Rtl => (bar.right() - 1.0, home.right() + 1.0),
            _ => (bar.left() + 1.0, home.left() - 1.0),
        };
        let drag = |from: Pos2| {
            let mut window = window();
            let to = window.settle().body.center();
            for event in [moved(from), press(from), moved(from + vec2(0.0, 24.0)), moved(to)] {
                window.pass(vec![event]);
            }
            window.drop_at(to);
            window.place.floating
        };
        for x in [edge, docked.grip.center().x, inner] {
            for y in [bar.top() + 2.0, bar.center().y, bar.bottom() - 2.0] {
                assert!(drag(pos2(x, y)), "{direction:?}: a drag from ({x}, {y}) floats the bar");
            }
        }
        assert!(!drag(home.center()), "{direction:?}: the first control keeps its presses");
    }
}

#[trial]
fn without_the_bottom_dock_the_lower_half_of_a_short_room_floats_the_options_bar() {
    let mut window = Window { bottom_dock: false, ..Window::new() };
    let tall = window.settle();
    let bar = tall.options.expect("the bar shows in the top slot").height();
    // A window whose body is one and a half bars tall, so the top band reaches past the middle of the body.
    window.frames.window(vec2(800.0, 600.0 - tall.body.height() + 1.5 * bar));
    let short = window.settle();
    assert!(short.body.height() < 2.0 * bar && short.body.height() > bar, "the body is taller than one bar and shorter than two");

    let lower = pos2(short.body.center().x, short.body.top() + 0.9 * bar);
    assert!(lower.y > short.body.center().y && lower.y < short.body.top() + bar, "the drop is in the lower half and in the top band");
    window.hold(lower);
    window.drop_at(lower);
    assert!(window.place.floating && !window.place.bottom, "a release in the lower half of a short room floats the bar");

    let floating = window.settle();
    let upper = pos2(floating.body.center().x, floating.body.top() + 2.0);
    assert!(upper.y < floating.body.center().y, "the drop is in the upper half");
    window.hold(upper);
    window.drop_at(upper);
    assert!(!window.place.floating && !window.place.bottom, "a release in the upper half still docks the bar at the top");
}

/// storytold/photocraft#31319
#[trial]
fn a_dock_band_docks_at_the_edge_only_and_marks_it_with_a_line() {
    let mut window = Window { fixed_float: true, bottom_dock: false, dock_band: 12, ..Window::new() };
    window.frames.window(vec2(640.0, 400.0));
    let edge = window.settle().options.expect("the bar starts in the top slot").top();
    // Out of the slot, from a place away from the edge, and from one so close to it that the bar covers every drop.
    for (floating, at) in [(false, [80.0, 120.0]), (true, [80.0, 120.0]), (true, [80.0, 2.0])] {
        for (below, docks) in [(4.0, true), (13.0, false), (30.0, false)] {
            window.place = OptionsBarPlace::new(false, floating, Some(at));
            let to = pos2(320.0, edge + below);
            window.hold(to);
            window.pass(Vec::new());
            let line = match drag::mark(&window.frames.ctx) {
                Some(DropMark::Line { from, to, .. }) => Some((from, to)),
                _ => None,
            };
            assert_eq!(line.is_some(), docks, "floating {floating} at {at:?}, {below} below the edge: a line shows while a release docks");
            if let Some((from, to)) = line {
                assert!(from.y == to.y && (from.y - edge).abs() < 0.5, "the line lies along the top edge: {from:?} to {to:?}");
            }
            window.drop_at(to);
            assert_eq!(window.place.floating, !docks, "floating {floating} at {at:?}, dropped {below} below the edge");
            assert_eq!(window.place.at == Some(at), docks, "a drop that floats the bar moves it, one that docks it keeps the corner");
        }
    }
}

/// Drags the grip to 4, 13 and 30 points in from `edge` (`sign` points into the window) and checks that a thin band docks
/// only the first: a line shows along the edge while a release docks, and a floating drop moves the bar off the edge. Each
/// drag starts from the bar as it is: `floating` or docked.
fn drops_from_the_edge(window: &mut Window, edge: f32, sign: f32, bottom: bool, floating: bool, at: [f32; 2], label: &str) {
    for (inside, docks) in [(4.0, true), (13.0, false), (30.0, false)] {
        window.place = OptionsBarPlace::new(bottom, floating, Some(at));
        let to = pos2(320.0, edge + sign * inside);
        window.hold(to);
        window.pass(Vec::new());
        let line = match drag::mark(&window.frames.ctx) {
            Some(DropMark::Line { from, to, .. }) => Some((from, to)),
            _ => None,
        };
        assert_eq!(line.is_some(), docks, "{label}, {inside} in from the edge: a line shows while a release docks");
        if let Some((from, to)) = line {
            assert!(from.y == to.y && (from.y - edge).abs() < 0.5, "{label}: the line lies along the edge {edge}: {from:?} to {to:?}");
        }
        window.drop_at(to);
        assert_eq!(window.place.floating, !docks, "{label}, dropped {inside} in from the edge");
    }
}

/// A bar docked at the bottom has its band at the window's edge, not at the top of the docked bar, so a drop at the real
/// bottom edge docks it and one just inside the band floats it, as the band at the top does.
#[trial]
fn a_dock_band_at_the_bottom_edge_counts_from_the_window_edge_while_the_bar_is_docked_there() {
    for fixed_float in [true, false] {
        let mut window = Window { fixed_float, bottom_dock: true, dock_band: 12, ..Window::new() };
        window.frames.window(vec2(640.0, 400.0));
        window.place = OptionsBarPlace::new(true, false, Some([80.0, 120.0]));
        let docked = window.settle();
        let bar = docked.options.expect("the bar starts in the bottom slot");
        assert!(bar.top() >= docked.body.bottom() - 0.5, "docked at the bottom, the bar is below the body");
        assert!(bar.height() > 13.0, "the bar is taller than the drops tried");
        let label = format!("fixed floating {fixed_float}, docked at the bottom");
        drops_from_the_edge(&mut window, bar.bottom(), -1.0, true, false, [80.0, 120.0], &label);

        // Once the bar floats, the body reaches the same edge and the band is in the same place.
        window.place = OptionsBarPlace::new(true, true, Some([80.0, 120.0]));
        let edge = window.settle().body.bottom();
        assert!((edge - bar.bottom()).abs() < 0.5, "the body reaches the window's edge once the bar floats");
        drops_from_the_edge(&mut window, edge, -1.0, true, true, [80.0, 120.0], &format!("fixed floating {fixed_float}, floating at the bottom"));
    }
}

/// The band lies at the outer edge of the slot the bar takes at the bottom: the window's edge when the status bar was added
/// after the options bar and so lies above the docked bar, the top of the status bar when it was added first.
#[trial]
fn a_dock_band_at_the_bottom_counts_from_the_edge_the_docked_bar_lands_at_whichever_slot_was_added_first() {
    for (added, name) in [(StatusAdded::After, "status after"), (StatusAdded::Before, "status before")] {
        for fixed_float in [true, false] {
            let mut window = Window { fixed_float, status: Some(added), bottom_dock: true, dock_band: 12, ..Window::new() };
            window.frames.window(vec2(640.0, 400.0));
            window.place = OptionsBarPlace::new(true, false, Some([80.0, 120.0]));
            let docked = window.settle();
            let bar = docked.options.expect("the bar starts in the bottom slot");
            assert!(bar.height() > 13.0, "the bar is taller than the drops tried");
            if matches!(added, StatusAdded::After) {
                assert!((bar.bottom() - 400.0).abs() < 0.5, "the bar docked first lies at the window's edge");
                assert!(docked.body.bottom() < bar.top() - 1.0, "the status bar lies between the body and the bar");
            }
            for (floating, state) in [(false, "docked"), (true, "floating")] {
                let label = format!("{name}, fixed floating {fixed_float}, {state} at the bottom");
                drops_from_the_edge(&mut window, bar.bottom(), -1.0, true, floating, [80.0, 120.0], &label);
            }
        }
    }
}

/// Without a fixed floating bar the drop zone is the body: with a thin band it also reaches the slot of a docked bar, so
/// the band at the slot's outer edge docks the bar and a drop below that band in the slot floats it.
#[trial]
fn a_dock_band_reaches_into_the_slot_of_the_docked_bar_when_the_bar_is_not_fixed() {
    let mut window = Window { bottom_dock: false, dock_band: 12, ..Window::new() };
    window.frames.window(vec2(640.0, 400.0));
    let docked = window.settle();
    let bar = docked.options.expect("the bar starts in the top slot");
    assert!(bar.height() > 13.0, "the bar is taller than the drops tried");
    drops_from_the_edge(&mut window, bar.top(), 1.0, false, false, [80.0, 120.0], "docked at the top, not fixed");
}

/// A room that holds two bands and a bar floats a drop between the bands, when the band is taller than the bar: the
/// room is shorter than three bands, but it is not shorter than two bands and a bar.
#[trial]
fn a_dock_band_taller_than_the_bar_floats_a_middle_drop_in_a_room_that_holds_two_bands_and_a_bar() {
    let mut window = Window { bottom_dock: true, ..Window::new() };
    let tall = window.settle();
    let bar = tall.options.expect("the bar shows in the top slot").height();
    let band = (2.0 * bar).ceil();
    window.dock_band = band as u16;
    // A body of four and a half bars, so the room it has once the bar floats is five and a half bars tall.
    window.frames.window(vec2(800.0, 600.0 - tall.body.height() + 4.5 * bar));
    let short = window.settle();
    let room = short.body.height() + bar;
    assert!(room >= 2.0 * band + bar && room < 3.0 * band, "the room holds two bands and a bar and is shorter than three bands: {room}");

    let middle = pos2(short.body.center().x, short.body.bottom() - room / 2.0);
    window.hold(middle);
    window.drop_at(middle);
    assert!(window.place.floating, "a release between the bands floats the bar");
}

/// storytold/photocraft#31318
#[trial]
fn fixed_float_bar_follows_the_pointer_and_lands_where_it_shows() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut window = Window { fixed_float: true, bottom_dock: false, ..Window::new() };
        window.frames.window(vec2(640.0, 400.0));
        window.frames.root(RootEnv::default().direction(direction));
        let docked = window.settle();
        let (middle, rest) = (docked.body.center(), window.place);

        let held = window.hold(middle);
        assert!(held.grip.contains(middle), "{direction:?}: the grip is under the pointer, at {:?} for {middle:?}", held.grip);
        assert!(held.content.intersect(held.clip).is_positive(), "the controls move with the bar");
        assert_eq!(held.body, docked.body, "the band the bar left stays until the release");
        let band = docked.options.expect("the bar shows in the top slot");
        let over_dock = pos2(middle.x, band.center().y);
        window.pass(vec![moved(over_dock)]);
        let docking = window.pass(Vec::new());
        assert!((docking.grip.min - held.grip.min - (over_dock - middle)).length() < 0.5, "the bar follows over the dock place too");

        window.pass(vec![escape()]);
        assert_eq!(window.settle().grip, docked.grip, "Escape puts the bar back");
        window.drop_at(middle);
        assert_eq!(window.place, rest);

        window.hold(middle);
        window.pass(vec![moved(over_dock)]);
        window.drop_at(over_dock);
        assert_eq!(window.place, rest, "the band the bar was dragged out of docks it again");

        let held = window.hold(middle);
        let floating = window.drop_at(middle);
        assert!((floating.grip.min - held.grip.min).length() < 0.5, "the bar lands where it showed: {:?} and {:?}", held.grip, floating.grip);
        assert!(floating.body.top() < docked.body.top(), "the band closes on the release");

        // A floating bar moves by exactly the pointer's way, wherever its strip is grabbed.
        let by = vec2(30.0, 40.0);
        let moving = window.hold(floating.grip.center() + by);
        assert!((moving.grip.min - floating.grip.min - by).length() < 0.5, "a floating bar follows from where it is");
        let moved = window.drop_at(floating.grip.center() + by);
        assert!((moved.grip.min - moving.grip.min).length() < 0.5, "and stays there");
    }
}

/// The floating bar sized by its content follows a drag out of the dock in both axes, though the docked bar is as wide as
/// the window.
#[trial]
fn a_content_wide_bar_follows_the_pointer_sideways() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut window = Window::new();
        window.frames.window(vec2(640.0, 400.0));
        window.frames.root(RootEnv::default().direction(direction));
        let middle = window.settle().body.center();
        let held = window.hold(middle);
        assert!(held.grip.x_range().contains(middle.x), "{direction:?}: the grip is under the pointer, at {:?} for {middle:?}", held.grip);
        let by = vec2(40.0, 30.0);
        window.pass(vec![moved(middle + by)]);
        let further = window.pass(Vec::new());
        assert!((further.grip.min - held.grip.min - by).length() < 0.5, "{direction:?}: the bar follows sideways");
        let dropped = window.drop_at(middle + by);
        assert!((dropped.grip.min - further.grip.min).length() < 0.5, "{direction:?}: the bar lands where it showed");

        // A grip set in from the bar's edge holds the bar, not itself.
        window.padded_bar = true;
        let padded = window.settle();
        let down = vec2(0.0, 30.0);
        let moving = window.hold(padded.grip.center() + down);
        assert!((moving.grip.min - padded.grip.min - down).length() < 0.5, "{direction:?}: a floating bar moves by the pointer's way");
    }
}

#[trial]
fn the_bottom_band_a_bar_is_dragged_out_of_docks_it_again() {
    for fixed_float in [false, true] {
        let mut window = Window { fixed_float, ..Window::new() };
        window.frames.window(vec2(640.0, 400.0));
        window.place = OptionsBarPlace::new(true, false, None);
        let docked = window.settle();
        let band = docked.options.expect("the bar shows in the bottom slot");
        window.hold(docked.body.center());
        window.pass(vec![moved(band.center())]);
        window.drop_at(band.center());
        assert_eq!(window.place, OptionsBarPlace::new(true, false, None), "fixed width {fixed_float}: the emptied band docks the bar");
    }
}

/// A host's own place for a bar with a grip in the shell's body.
struct HostPlace;

impl DropTarget<OptionsBarDrag> for HostPlace {
    type Drop = ();

    fn accept(&self, _: &OptionsBarDrag, _: Pos2, _: DropOperation) -> Option<()> {
        Some(())
    }

    fn mark(&self, (): &()) -> DropMark {
        DropMark::None
    }
}

#[trial]
fn a_grip_in_the_body_leaves_the_options_bar_and_its_drop_to_the_host() {
    let mut frames = Frames::new();
    let mut place = OptionsBarPlace::default();
    let (mut own, mut host, mut taken) = (Rect::NOTHING, Rect::NOTHING, 0);
    let mut pass = |events: Vec<Event>| {
        frames.frame(events, |ui| {
            AppShell::new(WindowKey::main())
                .options_place(Bind::bound(&mut place))
                .options_bar(true, |_| None, |ui, _, _: &mut ()| own = BarGrip::new().show(ui).rect)
                .body(|ui, _, _| {
                    host = BarGrip::new().show(ui).rect;
                    let zone = DropZone::new(ui.layer_id(), ui.max_rect());
                    taken += usize::from(zone_target::<OptionsBarDrag, _>(ui, ui.scope_id().with("host"), zone, &HostPlace).is_some());
                })
                .show(ui, &mut ());
        });
        (own, host, taken)
    };
    pass(Vec::new());
    let (rest, grip, _) = pass(Vec::new());
    let from = grip.center();
    let to = from + vec2(80.0, 120.0);
    for event in [moved(from), press(from), moved(from + vec2(0.0, 24.0)), moved(to)] {
        pass(vec![event]);
    }
    assert_eq!(pass(Vec::new()).0, rest, "the options bar stays where it is");
    pass(vec![release(to)]);
    let (after, _, taken) = pass(Vec::new());
    assert_eq!((after, taken), (rest, 1), "the host's place takes the drop");
    assert_eq!(place, OptionsBarPlace::default());
}

/// A target of an app's own that takes every drop of an options bar drag.
struct TakesBarDrops;

impl DropTarget<OptionsBarDrag> for TakesBarDrops {
    type Drop = ();

    fn accept(&self, _: &OptionsBarDrag, _: Pos2, _: DropOperation) -> Option<()> {
        Some(())
    }

    fn mark(&self, _: &()) -> DropMark {
        DropMark::Into(Rect::ZERO)
    }
}

/// An app's own grip on a toolbar in a floating panel, released over that panel, drops on the app's own target there, not
/// on the shell's zone, though the shell has an options bar slot.
#[trial]
fn an_apps_own_grip_in_a_floating_panel_drops_on_the_apps_own_target() {
    let taken = Cell::new(0);
    let (grip, text) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let mut place = OptionsBarPlace::default();
    let mut frames = Frames::new();
    let mut pass = |events: Vec<Event>| {
        frames.frame(events, |ui| {
            AppShell::new(WindowKey::main())
                .options_place(Bind::bound(&mut place))
                .options_bar(
                    true,
                    |_| None,
                    |ui, _, _: &mut ()| {
                        Text::new("Options").show(ui);
                    },
                )
                .body(|ui, _, _| {
                    let overlay = Overlay::floating().placed_at(pos2(200.0, 150.0));
                    let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
                    Slab::new(props).id_salt("panel").show(ui, |ui, _| {
                        grip.set(BarGrip::new().show(ui).rect);
                        text.set(Text::new("A toolbar of the app with its own drop target").show(ui).rect);
                        let zone = DropZone::new(ui.layer_id(), Rect::from_min_size(Pos2::ZERO, vec2(2000.0, 2000.0)));
                        if drag::zone_target(ui, ui.scope_id().with("host"), zone, &TakesBarDrops).is_some() {
                            taken.set(taken.get() + 1);
                        }
                    });
                })
                .show(ui, &mut ());
        });
    };
    for _ in 0..3 {
        pass(Vec::new());
    }
    let from = grip.get().center();
    let to = text.get().center();
    pass(vec![moved(from)]);
    pass(vec![press(from)]);
    pass(vec![moved(from + vec2(0.0, 12.0))]);
    pass(vec![moved(to)]);
    pass(vec![release(to)]);
    for _ in 0..3 {
        pass(Vec::new());
    }
    assert!(taken.get() > 0, "the app's own target takes the drop on the panel's layer");
    assert_eq!(place, OptionsBarPlace::default(), "the shell's place stays as it is");
}

/// A grip in a panel opened from the floating options bar shows on the panel's layer, not the bar's, so the shell does
/// not take a release over the panel: the bar stays where it is.
#[trial]
fn a_grip_in_a_panel_opened_from_the_floating_bar_leaves_the_bar_where_it_is() {
    let (grip, text) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let held = OptionsBarPlace::new(false, true, Some([40.0, 60.0]));
    let mut place = held;
    let mut frames = Frames::new();
    frames.window(vec2(640.0, 400.0));
    let mut pass = |events: Vec<Event>| {
        frames.frame(events, |ui| {
            AppShell::new(WindowKey::main())
                .options_place(Bind::bound(&mut place))
                .options_bar(
                    true,
                    |_| None,
                    |ui, _, _: &mut ()| {
                        Text::new("Options").show(ui);
                        let overlay = Overlay::floating().placed_at(pos2(300.0, 250.0));
                        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
                        Slab::new(props).id_salt("panel").show(ui, |ui, _| {
                            grip.set(BarGrip::new().show(ui).rect);
                            text.set(Text::new("A panel opened from the options bar").show(ui).rect);
                        });
                    },
                )
                .body(|_, _, _| {})
                .show(ui, &mut ());
        });
    };
    for _ in 0..3 {
        pass(Vec::new());
    }
    let from = grip.get().center();
    let to = text.get().center();
    pass(vec![moved(from)]);
    pass(vec![press(from)]);
    pass(vec![moved(from + vec2(0.0, 12.0))]);
    pass(vec![moved(to)]);
    pass(vec![release(to)]);
    for _ in 0..3 {
        pass(Vec::new());
    }
    assert_eq!(place, held, "a release over the panel leaves the bar where it was");
}

/// A grip in a panel opened from the docked options bar is the panel's: it keeps its own size and takes no drag over the
/// bar, whose controls keep their presses.
#[trial]
fn a_grip_in_a_panel_opened_from_the_docked_bar_does_not_reach_into_the_bar() {
    let (grip, bar, dragged) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(false));
    let mut place = OptionsBarPlace::default();
    let mut frames = Frames::new();
    frames.window(vec2(640.0, 400.0));
    let mut pass = |events: Vec<Event>| {
        frames.frame(events, |ui| {
            let out = AppShell::new(WindowKey::main())
                .options_place(Bind::bound(&mut place))
                .options_bar(
                    true,
                    |_| None,
                    |ui, _, _: &mut ()| {
                        Text::new("Options").show(ui);
                        let overlay = Overlay::floating().placed_at(pos2(300.0, 250.0));
                        let props = ContainerProps::new().mount(Mount::Layer(overlay)).sizing(Sizing::Content);
                        Slab::new(props).id_salt("panel").show(ui, |ui, _| {
                            grip.set(BarGrip::new().show(ui).rect);
                        });
                    },
                )
                .body(|_, _, _| {})
                .show(ui, &mut ());
            if let Some((_, rect)) = out.regions.slots.iter().find(|(key, _)| *key == "options") {
                bar.set(*rect);
            }
            dragged.set(dragged.get() || drag::active::<OptionsBarDrag>(ui.ctx()).is_some());
        });
    };
    for _ in 0..3 {
        pass(Vec::new());
    }
    let (grip, bar) = (grip.get(), bar.get());
    assert!(grip.height() < bar.height(), "the panel's grip {grip:?} is not as tall as the bar {bar:?}");
    let from = pos2(grip.center().x, bar.center().y);
    for event in [moved(from), press(from), moved(from + vec2(0.0, 12.0)), moved(from + vec2(0.0, 40.0))] {
        pass(vec![event]);
    }
    assert!(!dragged.get(), "a press on the bar over the panel's grip drags nothing");
}

/// A grip that is not in the shell's options bar (the app's own, in the body) is not taken by the shell in the room a thin
/// band adds around the body, the slot of the docked bar.
#[trial]
fn a_dock_band_leaves_a_drag_from_another_grip_over_the_slot_of_the_docked_bar() {
    let (grip, bar) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let mut place = OptionsBarPlace::default();
    let mut frames = Frames::new();
    frames.window(vec2(640.0, 400.0));
    let mut pass = |events: Vec<Event>| {
        frames.frame(events, |ui| {
            let out = AppShell::new(WindowKey::main())
                .options_place(Bind::bound(&mut place))
                .options_bottom_dock(false)
                .options_dock_band(12)
                .options_bar(
                    true,
                    |_| None,
                    |ui, _, _: &mut ()| {
                        Text::new("Options").show(ui);
                    },
                )
                .body(|ui, _, _| {
                    grip.set(BarGrip::new().show(ui).rect);
                })
                .show(ui, &mut ());
            if let Some((_, rect)) = out.regions.slots.iter().find(|(key, _)| *key == "options") {
                bar.set(*rect);
            }
        });
    };
    for _ in 0..3 {
        pass(Vec::new());
    }
    let bar = bar.get();
    assert!(bar.height() > 13.0, "the slot is taller than the band");
    let from = grip.get().center();
    // Below the band, where a drop from the bar's own grip floats the bar.
    let to = pos2(bar.center().x, bar.bottom() - 1.0);
    pass(vec![moved(from)]);
    pass(vec![press(from)]);
    pass(vec![moved(from + vec2(0.0, 12.0))]);
    pass(vec![moved(to)]);
    pass(vec![release(to)]);
    for _ in 0..3 {
        pass(Vec::new());
    }
    assert_eq!(place, OptionsBarPlace::default(), "the shell does not take another grip's drop over the bar's slot");
}

/// storytold/photocraft#32017
#[trial]
fn fixed_float_lands_at_the_height_it_was_dropped_from_either_edge_and_from_a_reveal() {
    for (bottom, mode) in [(false, ScreenMode::Standard), (true, ScreenMode::Standard), (false, ScreenMode::FullScreen)] {
        let mut window = Window { fixed_float: true, mode, ..Window::new() };
        window.frames.window(vec2(640.0, 400.0));
        window.place = OptionsBarPlace::new(bottom, false, None);
        window.settle();
        if mode == ScreenMode::FullScreen {
            request_chrome_toggle(&window.frames.ctx, ViewportId::ROOT, ChromeToggle::Panels);
        }
        let docked = window.settle();
        let bar = docked.options.expect("the bar shows docked");
        assert_eq!(bar.intersects(docked.body.shrink(1.0)), mode == ScreenMode::FullScreen, "only a revealed bar covers the body");
        let to = docked.body.center();
        window.hold(to);
        let grip = window.drop_at(to).grip;
        assert!(window.place.floating, "the bar floats");
        assert!(grip.y_range().contains(to.y), "docked at the bottom {bottom}, {mode:?}: the grip is at {grip:?}, dropped at {to:?}");
    }
}

#[trial]
fn fixed_float_keeps_its_width_and_reachable_drag_strip() {
    let mut window = Window::new();
    window.frames.window(vec2(640.0, 400.0));
    window.fixed_float = true;
    window.bottom_dock = false;
    let docked = window.settle();
    let body = docked.body;
    let bar_height = docked.options.expect("the bar starts in the top slot").height();

    window.hold(body.center());
    let short = window.drop_at(body.center());
    assert!(window.place.floating);
    assert!((short.grip.width() - bar_height * 7.0 / 18.0).abs() < 1.0, "the floating grip follows the configured strip ratio");
    assert!((short.clip.width() - bar_height * 160.0 / 18.0).abs() < 1.0, "the bar follows the configured aspect ratio");
    assert!(short.content.intersect(short.clip).is_positive(), "short controls remain visible");
    assert!(short.content.left() >= short.grip.right() - 0.5, "controls sit beside the grip");

    window.wide_content = true;
    let wide = window.settle();
    assert_eq!(short.grip, wide.grip, "a tool change leaves the strip in place");
    assert_eq!(short.clip, wide.clip, "wider content is clipped");

    let edge = pos2(body.right() - 1.0, body.center().y);
    window.hold(edge);
    let outside = window.drop_at(edge);
    assert!(window.place.floating);
    assert!(outside.clip.width() < short.clip.width(), "part of the bar can extend past the window");
    assert!(outside.grip.intersect(outside.clip).width() > 1.0, "the strip remains reachable");

    let saved = window.place;
    window.hold(body.center());
    window.pass(vec![escape()]);
    window.drop_at(body.center());
    assert_eq!(window.place, saved, "Escape leaves the saved corner");

    let floating_body = window.settle().body;
    assert!(floating_body.top() < body.top(), "floating the bar opens the docked band");
    let band = pos2(floating_body.center().x, floating_body.top() + 1.0);
    window.hold(band);
    assert!(window.drop_at(band).options.is_some(), "the bar docked again");
    assert!(!window.place.floating);

    let restored = OptionsBarPlace::new(false, true, Some([-1_000.0, 40.0]));
    window.place = restored;
    window.frames.window(vec2(260.0, 200.0));
    let after_resize = window.settle();
    assert!(after_resize.body.width() < floating_body.width(), "the window actually shrank");
    assert!(after_resize.grip.left() < after_resize.body.left(), "the saved bar can extend left of the window");
    assert!(after_resize.grip.intersect(after_resize.clip).width() > 1.0, "the left strip remains reachable after restore");
    assert_eq!(window.place, restored, "view constraints do not rewrite saved coordinates");
}

#[trial]
fn fixed_float_keeps_a_padded_grip_reachable_at_both_edges() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut window = Window { fixed_float: true, bottom_dock: false, padded_bar: true, ..Window::new() };
        window.frames.window(vec2(640.0, 400.0));
        window.frames.root(RootEnv::default().direction(direction));
        for x in [-1_000.0, 1_000.0] {
            let restored = OptionsBarPlace::new(false, true, Some([x, 80.0]));
            window.place = restored;
            let shown = window.settle();
            assert!(shown.grip.intersect(shown.clip).is_positive(), "the padded grip is visible at {direction:?} edge {x}");

            let to = shown.body.center();
            window.hold(to);
            window.drop_at(to);
            assert!(window.place.floating && window.place != restored, "the padded grip can move the bar");
        }
    }
}

#[trial]
fn fixed_float_lands_the_grip_under_the_pointer_that_undocked_it() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut window = Window { fixed_float: true, bottom_dock: false, ..Window::new() };
        window.frames.window(vec2(640.0, 400.0));
        window.frames.root(RootEnv::default().direction(direction));
        let to = window.settle().body.center();
        window.hold(to);
        let dropped = window.drop_at(to);
        assert!(window.place.floating, "the bar floats");
        assert!(dropped.grip.x_range().contains(to.x), "{direction:?}: the grip is at {:?}, the pointer let go at {to:?}", dropped.grip);
    }
}

#[trial]
fn fixed_float_uses_the_scaled_mount_for_its_clip_and_grip() {
    let mut window = Window { fixed_float: true, bottom_dock: false, wide_content: true, ..Window::new() };
    window.frames.window(vec2(840.0, 500.0));
    window.place = OptionsBarPlace::new(false, true, Some([80.0, 60.0]));
    let base = window.settle();

    for scale in [0.75, 1.5] {
        window.scale = scale;
        let shown = window.settle();
        assert!((shown.clip.width() - base.clip.width() * scale).abs() < 1.0, "the clip follows the mounted width at {scale}");
        assert!((shown.grip.width() - base.grip.width() * scale).abs() < 1.0, "the grip follows the mounted scale at {scale}");
        assert!(shown.grip.intersect(shown.clip).is_positive(), "the grip is inside the bar's clip at {scale}");
    }
}

#[trial]
fn fixed_float_rtl_keeps_its_leading_grip_reachable() {
    let mut window = Window { fixed_float: true, bottom_dock: false, ..Window::new() };
    window.frames.window(vec2(640.0, 400.0));
    window.frames.root(RootEnv::default().direction(Direction::Rtl));
    window.place = OptionsBarPlace::new(false, true, Some([120.0, 80.0]));
    let centered = window.settle();
    assert!(centered.content.intersect(centered.clip).is_positive(), "short controls remain visible in RTL");
    assert!(centered.content.right() <= centered.grip.left() + 0.5, "controls read from the right-hand grip in RTL");

    for x in [-1_000.0, 1_000.0] {
        let restored = OptionsBarPlace::new(false, true, Some([x, 80.0]));
        window.place = restored;
        let shown = window.settle();
        assert!(shown.grip.intersect(shown.clip).is_positive(), "the visible part of the RTL strip remains reachable at {x}");
        assert_eq!(window.place, restored, "restoring does not change the saved corner");

        let to = shown.body.center();
        window.hold(to);
        let dragged = window.drop_at(to);
        assert!(window.place.floating && window.place != restored, "the visible strip can move the bar");
        assert!(dragged.content.intersect(dragged.clip).is_positive(), "the bar brought back into the window shows its controls");
    }
}

#[trial]
fn fixed_float_keeps_a_padded_bar_on_its_middle_line_as_docked() {
    let mut window = Window { fixed_float: true, bottom_dock: false, padded_bar: true, ..Window::new() };
    window.frames.window(vec2(640.0, 400.0));
    let docked = window.settle();
    let slot = docked.options.expect("the bar starts in the top slot");
    assert!((docked.content.center().y - slot.center().y).abs() < 1.0, "docked, the members sit on the bar's middle");

    window.place = OptionsBarPlace::new(false, true, Some([80.0, 120.0]));
    let floating = window.settle();
    let bar = floating.clip;
    assert!((bar.height() - slot.height()).abs() < 1.0, "the floating bar is as tall as the docked one");
    assert!((floating.content.center().y - bar.center().y).abs() < 1.0, "floating, the members sit on the bar's middle as docked");
    assert!((floating.content.height() - docked.content.height()).abs() < 0.5, "the members keep their docked height");
    assert!(floating.grip.top() >= bar.top() - 0.5 && floating.grip.bottom() <= bar.bottom() + 0.5, "the drag strip stays inside the bar");
}
