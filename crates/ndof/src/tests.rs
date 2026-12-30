use super::*;

#[test]
fn a_faster_display_does_not_make_the_cap_faster() {
    let distance = |step: u64| {
        let start = Instant::now();
        let mut input = Input::default();
        input.axes(start, [120, 0, 0, 0, 0, 0]);
        (1..=80 / step).map(|i| input.take(start + Duration::from_millis(i * step)).motion[0]).sum::<f64>()
    };
    assert!(distance(10) > 0.0);
    assert!((distance(10) - distance(20)).abs() < 1e-9);
}

#[test]
fn pan_speed_is_steady_and_a_slow_redraw_does_not_bank_a_jump() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut input = Input::default();
    input.axes(start, [350, 0, 0, 0, 0, 0]);
    let first = input.take(at(20)).motion[0];
    let held = input.take(at(40)).motion[0];
    assert!(first > 0.0 && (held - first).abs() < 1e-9);
    input.axes(at(40), [350, 0, 350, 0, 0, 0]);
    let [x, y, ..] = input.take(at(60)).motion;
    assert!((x.hypot(y) - first).abs() < 1e-9, "a diagonal should reach the same speed");
    for ms in (70..160).step_by(10) {
        input.axes(at(ms), [350, 0, 0, 0, 0, 0]);
    }
    let delayed = input.take(at(160)).motion;
    assert!(delayed[0].hypot(delayed[1]) < first * 2.0);
    assert!((input.take(at(180)).motion[0] - first).abs() < 1e-9, "no catch-up on the next frame");
}

#[test]
fn a_lost_release_stops_navigation_even_when_buttons_arrive() {
    let start = Instant::now();
    let mut input = Input::default();
    input.axes(start, [100, 80, 0, 0, 0, 60]);
    input.buttons(1);
    input.buttons(0);
    let frame = input.take(start + Duration::from_secs(1));
    assert!(frame.view(100.0, 100.0, true).is_none());
    assert!(!frame.moving);
    assert_eq!(frame.pressed, 1);
    assert_eq!(input.take(start + Duration::from_secs(2)).pressed, 0);
}

#[test]
fn a_delayed_redraw_keeps_a_released_pull_once_and_discards_a_stale_hold() {
    let start = Instant::now();
    let release = start + Duration::from_millis(20);
    let delayed = start + Duration::from_secs(1);
    let pull = [0, 350, 0, 0, 0, 0];
    let gesture = |last| {
        let mut input = Input::default();
        input.axes(start, pull);
        input.axes(release, last);
        input
    };
    let expected = gesture([0; 6]).take(release);
    assert!(expected.motion[2] > 0.0);
    let mut released = gesture([0; 6]);
    let step = released.take(delayed);
    assert_eq!(step.motion, expected.motion);
    assert!(!step.moving);
    assert_eq!(released.take(delayed).motion, [0.0; 4]);
    assert_eq!(gesture(pull).take(delayed).motion, [0.0; 4]);
}

#[test]
fn moving_only_the_zoom_and_twist_axes_cannot_scroll_a_list() {
    let start = Instant::now();
    let mut input = Input::default();
    input.scroll(start, [0, 200, 0, 110, -80, 200]);
    let frame = input.take(start + Duration::from_millis(12));
    assert!(!frame.moving);
    assert_eq!(frame.motion, [0.0; 4]);
}

#[test]
fn panel_motion_follows_the_pointer_but_yields_to_fields_keys_and_focus_loss() {
    use egui::{Event, RawInput, Rect, ViewportId, pos2, vec2};

    let ctx = egui::Context::default();
    let region = Rect::from_min_max(pos2(0.0, 0.0), pos2(120.0, 400.0));
    let target = NavigationTarget::Scroll { viewport: ViewportId::ROOT, owner: egui::Id::unique("panel"), bounds: region };
    let run = |at, focused, events: Vec<Event>| {
        let mut input = RawInput { focused, ..Default::default() };
        input.events.push(Event::PointerMoved(at));
        input.events.extend(events);
        let mut saw_wheel = false;
        let mut output = ctx.run_ui(input, |ui| {
            saw_wheel |= ui.input(|i| i.raw.events.iter().any(|e| matches!(e, Event::MouseWheel { .. })));
        });
        output.textures_delta.clear();
        saw_wheel
    };
    let left = pos2(10.0, 50.0);
    let field = pos2(60.0, 50.0);
    assert!(!run(left, true, vec![]));
    let queue = || {
        let step = Step { motion: [0.0, -0.01, 0.0, 0.0], ..Default::default() };
        assert!(step.route(&ctx, target, |_| Some(Rect::from_center_size(pos2(60.0, 50.0), vec2(30.0, 20.0)))).is_none());
    };
    queue();
    assert!(run(pos2(35.0, 50.0), true, vec![]));
    queue();
    assert!(!run(field, true, vec![]));
    queue();
    assert!(!run(left, true, vec![Event::Copy]));
    queue();
    assert!(!run(pos2(140.0, 50.0), true, vec![]));
    queue();
    assert!(!run(left, false, vec![]));
    assert!(!run(left, true, vec![]));
}

#[test]
fn a_model_gesture_keeps_all_six_axes_and_flat_views_ignore_tilt_and_roll() {
    let start = Instant::now();
    let mut input = Input::default();
    let axes = [100, -140, 180, -240, 270, -310];
    input.spatial(start, axes);
    let release = start + Duration::from_millis(20);
    input.spatial(release, [0; 6]);
    let step = input.take(release);
    let [right, down, pull, twist] = step.motion;
    let [tilt, roll] = step.tilt_roll;
    assert!(right > 0.0 && down > 0.0 && pull < 0.0 && twist < 0.0);
    assert!(tilt < 0.0 && roll > 0.0);
    assert!(!step.moving);
    input.axes(release, [0, 0, 0, 290, 290, 0]);
    let flat = input.take(release + Duration::from_millis(20));
    assert!(!flat.moving);
    assert_eq!(flat.tilt_roll, [0.0; 2]);
}

#[test]
fn an_egui_scroll_moves_once_without_leaving_motion_for_the_canvas() {
    let ctx = egui::Context::default();
    let owner = egui::Id::unique("tools");
    let bounds = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(160.0, 420.0));
    let panel = NavigationTarget::EguiScroll { viewport: egui::ViewportId::ROOT, owner, bounds };
    let frame = |x| {
        let input = egui::RawInput { focused: true, events: vec![egui::Event::PointerMoved(egui::pos2(x, 75.0))], ..Default::default() };
        let mut dy = 0.0;
        ctx.run_ui(input, |ui| dy += ui.input(|i| i.smooth_scroll_delta.y)).textures_delta.clear();
        dy
    };
    frame(60.0);
    let step = Step { motion: [0.0, -0.02, 0.0, 0.0], ..Default::default() };
    assert!(step.route(&ctx, panel, |_| None).is_none());
    assert!(frame(135.0) < 0.0);
    assert_eq!(frame(310.0), 0.0);
    frame(140.0);
    assert!(step.route(&ctx, panel, |_| None).is_none());
    assert_eq!(frame(310.0), 0.0);
}

#[test]
fn fine_scrolling_accepts_a_light_lift_but_stays_quiet_at_rest() {
    let now = Instant::now();
    let sample = |lift, fine| {
        let mut input = Input::default();
        let axes = [0, 0, lift, 0, 0, 0];
        if fine {
            input.fine_scroll(now, axes);
        } else {
            input.scroll(now, axes);
        }
        input.take(now + Duration::from_millis(16)).motion[1]
    };
    assert_eq!(sample(-2, true), 0.0);
    assert!(sample(-12, true) < 0.0);
    assert_eq!(sample(-12, false), 0.0);
    assert_eq!(sample(-350, true), sample(-350, false));
}

#[test]
fn a_redraw_stall_bounds_each_axis_without_losing_a_short_gesture() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    for axis in 0..6 {
        let mut axes = [0; 6];
        axes[axis] = 350;
        let mut input = Input::default();
        let distance = |step: Step| step.motion.into_iter().chain(step.tilt_roll).map(f64::abs).sum::<f64>();
        input.spatial(start, axes);
        let normal = distance(input.take(at(20)));
        for ms in (30..=1020).step_by(10) {
            input.spatial(at(ms), axes);
        }
        let delayed = distance(input.take(at(1020)));
        assert!(delayed >= normal && delayed < normal * 2.0, "axis {axis}");
        input.spatial(at(1040), [0; 6]);
        let released = input.take(at(1090));
        assert!(!released.moving);
        assert!((distance(released) - normal).abs() < 1e-9);
    }
}

#[test]
fn a_short_zoom_between_frames_keeps_its_travel_during_a_long_pan() {
    let start = Instant::now();
    let mut mixed = Input::default();
    for ms in (0..=100).step_by(10) {
        mixed.axes(start + Duration::from_millis(ms), [350, 0, 0, 0, 0, 0]);
    }
    let zoom = start + Duration::from_millis(110);
    let release = zoom + Duration::from_millis(10);
    let mut isolated = Input::default();
    for input in [&mut mixed, &mut isolated] {
        input.axes(zoom, [350, 350, 0, 0, 0, 0]);
        input.axes(release, [0; 6]);
    }
    let step = mixed.take(release);
    assert!(step.motion[0] > step.motion[2] && step.motion[2] > 0.0);
    assert_eq!(step.motion[2], isolated.take(release).motion[2]);
}
