//! The options bar's place: a drag of its grip docks or floats it on the release; Escape, a blur and a release outside
//! the body leave it where it was.

use craft_i18n::Direction;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Bind, DropMark, DropOperation, DropTarget, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Row;
use craft_ui::runtime::drag::{DropZone, zone_target};
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::runtime::frame::{ChromeToggle, request_chrome_toggle};
use craft_ui::shell::{AppShell, BarGrip, OptionsBarDrag, OptionsBarPlace, ScreenMode};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use egui::emath::TSTransform;
use egui::{Event, Key, Modifiers, Pos2, Rect, ViewportId, pos2, vec2};

/// What one frame of the shell showed.
struct Seen {
    grip: Rect,
    content: Rect,
    body: Rect,
    options: Option<Rect>,
    clip: Rect,
}

/// A window shell whose options bar holds a grip, with the place the bar writes.
struct Window {
    frames: Frames,
    place: OptionsBarPlace,
    mode: ScreenMode,
    /// Whether the bottom band docks the bar.
    bottom_dock: bool,
    fixed_float: bool,
    wide_content: bool,
    padded_bar: bool,
    scale: f32,
}

impl Window {
    fn new() -> Self {
        Window {
            frames: Frames::new(),
            place: OptionsBarPlace::default(),
            mode: ScreenMode::Standard,
            bottom_dock: true,
            fixed_float: false,
            wide_content: false,
            padded_bar: false,
            scale: 1.0,
        }
    }

    fn pass(&mut self, events: Vec<Event>) -> Seen {
        let Window { frames, place, mode, bottom_dock, fixed_float, wide_content, padded_bar, scale } = self;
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
            let out = shell
                .screen_mode(Bind::bound(&mut *mode))
                .options_place(Bind::bound(&mut *place))
                .options_bottom_dock(bottom_dock)
                .options_bar(
                    true,
                    |_| None,
                    |ui, _, _: &mut ()| {
                        clip = ui.clip_rect();
                        let mut show_grip = |ui: &mut egui::Ui| {
                            grip = BarGrip::new().show(ui).rect;
                            let contents = if *wide_content {
                                "Options with far more than one fixed bar's worth of controls ".repeat(10)
                            } else {
                                "Options".into()
                            };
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
                )
                .body(|_, _, _| {})
                .show(ui, &mut ());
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
