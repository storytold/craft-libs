//! The options bar's place: a drag of its grip docks or floats it on the release; Escape, a blur and a release outside
//! the body leave it where it was.

use craft_i18n::Direction;
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::docking::DockGripMarks;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::shell::{AppShell, BarGrip, OptionsBarPlace};
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use egui::emath::TSTransform;
use egui::{Event, Key, Modifiers, Pos2, Rect, pos2, vec2};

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
            bottom_dock: true,
            fixed_float: false,
            wide_content: false,
            padded_bar: false,
            scale: 1.0,
        }
    }

    fn pass(&mut self, events: Vec<Event>) -> Seen {
        self.run(Some(events)).0
    }

    /// One frame with no events, and the shapes it painted.
    fn painted(&mut self) -> (Seen, Vec<egui::Shape>) {
        self.run(None)
    }

    /// One frame of `events`, or with none, keeping the shapes it painted.
    fn run(&mut self, events: Option<Vec<Event>>) -> (Seen, Vec<egui::Shape>) {
        let Window { frames, place, bottom_dock, fixed_float, wide_content, padded_bar, scale } = self;
        let bottom_dock = *bottom_dock;
        let mut seen = Seen { grip: Rect::NOTHING, content: Rect::NOTHING, body: Rect::NOTHING, options: None, clip: Rect::NOTHING };
        let show = |ui: &mut egui::Ui| {
            if *scale != 1.0 {
                ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_scaling(*scale));
            }
            let mut grip = Rect::NOTHING;
            let mut content = Rect::NOTHING;
            let mut clip = Rect::NOTHING;
            let shell = AppShell::new(WindowKey::main());
            let shell = if *fixed_float { shell.fixed_floating_options_bar(160, 7, 18) } else { shell };
            let out = shell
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
        };
        let shapes = match events {
            Some(events) => {
                frames.frame(events, show);
                Vec::new()
            }
            None => frames.frame_shapes(show),
        };
        (seen, shapes)
    }

    fn settle(&mut self) -> Seen {
        (0..3).map(|_| self.pass(Vec::new())).last().expect("three passes")
    }

    /// Presses the grip, drags it past the slop and on to `to`, and stops there with the button held.
    fn hold(&mut self, to: Pos2) {
        let seen = self.settle();
        let from = seen.grip.intersect(seen.clip).center();
        self.pass(vec![moved(from)]);
        self.pass(vec![press(from)]);
        self.pass(vec![moved(from + vec2(0.0, 24.0))]);
        self.pass(vec![moved(to)]);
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
    window.drop_at(middle);
    let at = window.place.at.expect("a released floating bar has a place");
    assert!(window.place.floating && !window.place.bottom, "a release between the bands floats the bar");
    assert!(at[0].abs() < 0.5, "the bar is as wide as the body, so it stays inside at its left edge");
    assert!((at[1] - (middle.y - grab.y - body.top())).abs() < 0.5, "the bar keeps the grab: pointer minus grab, relative to the body");
    let floating = window.settle();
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

/// The quads of the one mesh in `shapes` that lies inside `grip`, and their colour: a grip's marks.
fn grip_marks(shapes: &[egui::Shape], grip: Rect) -> Option<(Vec<Rect>, egui::Color32)> {
    shapes.iter().find_map(|shape| {
        let egui::Shape::Mesh(mesh) = shape else { return None };
        let quads: Vec<Rect> = mesh.vertices.chunks(4).map(|quad| Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>())).collect();
        let inside = !quads.is_empty() && quads.iter().all(|quad| grip.expand(0.01).contains_rect(*quad));
        inside.then(|| (quads, mesh.vertices.first().map_or(egui::Color32::TRANSPARENT, |v| v.color)))
    })
}

/// A docked options bar's grip shows the dock grips' marks turned to lie across the bar (photocraft#16350): a column
/// of level ticks stacked down the grip, evenly apart, centred in it, in the theme's `line.grip`; an app that hides the
/// dock's grip marks hides these too, and the grip still drags.
#[trial]
fn a_docked_bar_grip_shows_a_column_of_level_ticks_unless_grip_marks_are_hidden() {
    let mut window = Window::new();
    window.settle();
    let (docked, shapes) = window.painted();
    let bar = docked.options.expect("the bar shows in the top slot");
    assert!(bar.contains_rect(docked.grip), "the grip is in the docked bar: {:?} in {bar:?}", docked.grip);
    let (ticks, ink) = grip_marks(&shapes, docked.grip).expect("the docked grip paints its marks");
    assert!(ticks.len() > 1, "a run of marks, not one: {ticks:?}");
    let first = ticks[0];
    assert!(first.width() > first.height(), "each tick lies level, across the bar: {ticks:?}");
    assert!(ticks.iter().all(|tick| (tick.size() - first.size()).length() < 0.01), "the ticks are one size: {ticks:?}");
    let gap = ticks[1].top() - ticks[0].bottom();
    assert!(
        gap > 0.0 && ticks.windows(2).all(|w| (w[1].top() - w[0].bottom() - gap).abs() < 0.01 && (w[1].center().x - w[0].center().x).abs() < 0.01),
        "the ticks stack down the grip, evenly apart, one above the next: {ticks:?}"
    );
    let run = ticks.iter().fold(Rect::NOTHING, |run, tick| run.union(*tick));
    assert!(run.height() > run.width(), "the column runs across the bar: {run:?}");
    assert!(
        (run.center().x - docked.grip.center().x).abs() <= 0.5 && (run.center().y - docked.grip.center().y).abs() <= 0.5,
        "the column is centred in the grip: {run:?} in {:?}",
        docked.grip
    );
    let grip_ink = StyleCx::with_root(&window.frames.ctx, |cx| cx.tokens.color.line.grip);
    let [r, g, b, a] = grip_ink.0;
    assert_eq!(ink, egui::Color32::from_rgba_unmultiplied(r, g, b, a), "the ticks are in the theme's line.grip");

    let mut hidden = Window::new();
    let mut root = RootEnv::default();
    root.values.set(DockGripMarks::Hidden);
    hidden.frames.root(root);
    hidden.settle();
    let (shown, shapes) = hidden.painted();
    assert!(grip_marks(&shapes, shown.grip).is_none(), "with the dock's grip marks hidden the grip paints no marks");
    assert!(shown.grip.is_positive(), "the grip stays: {:?}", shown.grip);
    let middle = shown.body.center();
    hidden.hold(middle);
    hidden.drop_at(middle);
    assert!(hidden.place.floating, "the unmarked grip still drags the bar");
}

/// A docked grip is as tall as the column of marks it paints at a display scale whose one-point ticks and gaps round to
/// two pixels each (150%), so none of the marks falls outside the grip, where its paint is clipped.
#[trial]
fn a_docked_bar_grip_holds_its_whole_column_of_ticks_at_a_fractional_display_scale() {
    let mut window = Window::new();
    window.frames.pixels_per_point(1.5);
    window.settle();
    let (docked, shapes) = window.painted();
    let column = Rect::from_x_y_ranges(docked.grip.x_range(), f32::NEG_INFINITY..=f32::INFINITY);
    let (ticks, _) = grip_marks(&shapes, column).expect("the docked grip paints its marks");
    let run = ticks.iter().fold(Rect::NOTHING, |run, tick| run.union(*tick));
    assert!(docked.grip.expand(0.01).contains_rect(run), "the grip holds its whole column of marks: {run:?} in {:?}", docked.grip);
}
