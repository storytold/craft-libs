use super::*;
use egui::{Context, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput};

struct SliderTest {
    ctx: Context,
    style: SliderStyle,
    value: f64,
    log: bool,
    step: Option<f64>,
    field: bool,
    rect: Option<Rect>,
    changes: usize,
}

impl SliderTest {
    fn new(value: f64) -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let style = SliderStyle::from_visuals(&egui::Visuals::light());
        Self { ctx, style, value, log: false, step: None, field: false, rect: None, changes: 0 }
    }

    fn frame(&mut self, events: Vec<Event>) -> (Response, FullOutput) {
        let ctx = self.ctx.clone();
        let mut response = None;
        let mut output =
            ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() }, |ui| {
                let mut s = Slider::new(&mut self.value, 10.0..=400.0, "Zoom", &self.style).width(200.0).mark(100.0);
                if self.log {
                    s = s.scale(Scale::Logarithmic);
                }
                if let Some(step) = self.step {
                    s = s.step(step);
                }
                if self.field {
                    s = s.editable(0, "%");
                }
                let r = s.show(ui);
                self.changes += usize::from(r.changed());
                self.rect = Some(r.rect);
                response = Some(r);
            });
        output.textures_delta.clear();
        (response.unwrap(), output)
    }

    /// The track's left and right thumb centres, from the first frame's layout.
    fn track(&mut self) -> (f32, f32, f32) {
        let (r, _) = self.frame(vec![]);
        (r.rect.left() + THUMB_RADIUS, r.rect.right() - THUMB_RADIUS, r.rect.center().y)
    }

    fn click(&mut self, x: f32, y: f32) {
        let p = pos2(x, y);
        self.frame(vec![Event::PointerMoved(p), pointer(p, true)]);
        self.frame(vec![pointer(p, false)]);
        self.frame(vec![]);
    }
}

fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn key(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

#[test]
fn clicking_the_track_sets_the_value_linearly_and_logarithmically() {
    let mut t = SliderTest::new(100.0);
    let (x0, x1, y) = t.track();
    t.click(x0 + (x1 - x0) * 0.5, y);
    assert!((t.value - 205.0).abs() < 1.0, "linear midpoint of 10–400: {}", t.value);
    assert!(t.changes > 0);

    let mut t = SliderTest::new(100.0);
    t.log = true;
    t.step = Some(1.0);
    let (x0, x1, y) = t.track();
    t.click(x0 + (x1 - x0) * 0.5, y);
    assert_eq!(t.value, 63.0, "logarithmic midpoint of 10–400 is √4000 ≈ 63, snapped to whole percent");
    t.click(x0, y);
    assert_eq!(t.value, 10.0);
    t.click(x1 + 50.0, y);
    assert_eq!(t.value, 10.0, "a click past the track isn't on the slider");
}

#[test]
fn double_click_returns_to_the_mark() {
    let mut t = SliderTest::new(250.0);
    t.log = true;
    let (x0, _, y) = t.track();
    let p = pos2(x0 + 20.0, y);
    t.frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    t.frame(vec![pointer(p, false)]);
    t.frame(vec![pointer(p, true)]);
    t.frame(vec![pointer(p, false)]);
    t.frame(vec![]);
    assert_eq!(t.value, 100.0);
}

#[test]
fn keyboard_moves_by_step_page_and_to_the_ends() {
    let mut t = SliderTest::new(100.0);
    t.step = Some(1.0);
    let (r, _) = t.frame(vec![]);
    t.ctx.memory_mut(|m| m.request_focus(r.id));
    t.frame(vec![]);
    t.frame(vec![key(Key::ArrowRight)]);
    assert_eq!(t.value, 101.0);
    t.frame(vec![key(Key::PageDown)]);
    assert_eq!(t.value, 91.0);
    t.frame(vec![key(Key::End)]);
    assert_eq!(t.value, 400.0);
    t.frame(vec![key(Key::Home)]);
    assert_eq!(t.value, 10.0);
}

/// Home and End reach the range's ends even when they are off the step grid.
#[test]
fn home_and_end_reach_off_grid_ends() {
    let ctx = Context::default();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut v = 5.0;
    let run = |events: Vec<Event>, v: &mut f64| -> egui::Id {
        let mut id = None;
        let mut out = ctx.run_ui(RawInput { events, ..Default::default() }, |ui| {
            id = Some(Slider::new(v, 0.3..=10.3, "Level", &style).step(1.0).show(ui).id);
        });
        out.textures_delta.clear();
        id.expect("laid out")
    };
    let id = run(vec![], &mut v);
    ctx.memory_mut(|m| m.request_focus(id));
    run(vec![], &mut v);
    run(vec![key(Key::End)], &mut v);
    assert_eq!(v, 10.3);
    run(vec![key(Key::Home)], &mut v);
    assert_eq!(v, 0.3);
    run(vec![key(Key::ArrowRight)], &mut v);
    assert_eq!(v, 1.0, "arrows still snap to the step");
}

/// Focusing and leaving an untouched field keeps the model value even when it is off the step
/// grid; only an actual edit snaps on commit.
#[test]
fn leaving_an_untouched_field_keeps_its_value() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 103.0;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
        });
        out.textures_delta.clear();
        out
    };
    let full = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    frame(vec![pointer(p, false)]);
    let tab = Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frame(vec![tab]);
    frame(vec![]);
    assert_eq!(value, 103.0, "an untouched off-step value is not snapped by focus leaving");
}

/// Keyboard increments publish their snapped value immediately, even from an off-grid value.
#[test]
fn a_focused_field_increment_publishes_the_snapped_value_in_that_frame() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 103.0;
    let mut response = None;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            response = Some(Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui));
        });
        out.textures_delta.clear();
        (response.take().unwrap(), out)
    };
    let (_, full) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    frame(vec![pointer(p, false)]);
    let up = Event::Key { key: Key::ArrowUp, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let (r, full) = frame(vec![up]);
    assert_eq!(value, 110.0, "103 + step 10 snaps to 110");
    assert!(r.changed(), "the increment is reported in the same frame");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let spin = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::SpinButton).expect("the field node");
    assert_eq!(spin.value(), Some("110"), "the field displays the accepted snapped value in that frame");
    assert_eq!(spin.numeric_value(), Some(110.0), "the field publishes the accepted snapped value in that frame");
    let slider = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider).expect("the slider node");
    assert_eq!(slider.value(), Some("110"), "the slider also reports the accepted value");
}

/// Escape discards a typed off-grid draft instead of committing it on focus loss.
#[test]
fn escape_discards_a_typed_field_draft() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 0.0;
    let mut response = None;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            response = Some(Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui));
        });
        out.textures_delta.clear();
        (response.take().unwrap(), out, value)
    };
    let (_, full, _) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    frame(vec![pointer(p, false)]);
    for digit in ["1", "2", "3"] {
        frame(vec![Event::Text(digit.into())]);
    }
    let esc = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let (r, _, value_after) = frame(vec![esc]);
    assert!(!r.changed(), "Escape cancels without reporting a change");
    assert_eq!(value_after, 0.0, "Escape discards the pending draft");
    let tab = Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frame(vec![tab]);
    let (_, _, value_after_tab) = frame(vec![]);
    assert_eq!(value_after_tab, 0.0, "leaving after Escape does not commit the discarded draft");
}

/// A drag on the value field replays on release for a caller that applies only on `drag_stopped`.
#[test]
fn a_field_drag_replays_on_release_for_a_release_only_caller() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut commits = 0;
    let mut committed = 0.0;
    let mut frame = |events: Vec<Event>| -> (FullOutput, usize, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let mut local = model;
            let r = Slider::new(&mut local, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
            if r.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed)
    };
    let (full, _, _) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))]);
    }
    let (_, commits, committed) = frame(vec![pointer(pos2(p.x + 20.0, p.y), false)]);
    assert_eq!(commits, 1, "the field drag commits exactly once on release");
    assert_ne!(committed, 100.0, "the release applies the dragged value: {committed}");
}

/// A right-to-left row allocates the field from the right edge and keeps it enabled/editable.
#[test]
fn a_right_to_left_row_keeps_the_field_enabled() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 10.0;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                Slider::new(&mut value, 0.0..=50.0, "Zoom", &style).width(200.0).editable(0, "").show(ui);
            });
        });
        out.textures_delta.clear();
        out
    };
    let full = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let field = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::SpinButton).expect("the field");
    assert!(!field.is_disabled(), "the field is enabled in a right-to-left row");
    let b = field.bounds().expect("field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    frame(vec![pointer(p, false)]);
    frame(vec![Event::Text("25".into())]);
    assert_eq!(value, 25.0, "the visible field is editable in a right-to-left row");
}

/// An external model change invalidates a pending typed draft instead of overwriting it on blur.
#[test]
fn an_external_value_change_discards_a_pending_draft() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 100.0;
    let mut frame = |events: Vec<Event>, set: Option<f64>| {
        if let Some(v) = set {
            value = v;
        }
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
        });
        out.textures_delta.clear();
        out
    };
    let full = frame(vec![], None);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], None);
    frame(vec![pointer(p, false)], None);
    for digit in ["1", "2", "3"] {
        frame(vec![Event::Text(digit.into())], None);
    }
    frame(vec![], Some(200.0));
    let tab = Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    frame(vec![tab], None);
    frame(vec![], None);
    drop(frame);
    assert_eq!(value, 200.0, "the caller's external value survives the stale draft");
}

/// A saved field drag is invalidated when the range changes before release.
#[test]
fn a_saved_field_drag_is_invalidated_when_the_range_changes() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut range = 0.0..=400.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>, range: std::ops::RangeInclusive<f64>| -> (FullOutput, usize, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let mut local = model;
            let r = range.clone();
            let resp = Slider::new(&mut local, r, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed)
    };
    let (full, _, _) = frame(vec![], range.clone());
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], range.clone());
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))], range.clone());
    }
    range = 0.0..=120.0;
    let (_, commits, committed) = frame(vec![pointer(pos2(p.x + 20.0, p.y), false)], range.clone());
    assert!((0.0..=120.0).contains(&committed), "the model never receives an out-of-range drag: {committed}");
    assert!(commits <= 1, "the invalidated drag commits at most once");
}

/// A field drag that is clipped before release still completes for a release-only caller.
#[test]
fn a_clipped_field_drag_still_completes_on_release() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>, clip: Option<Rect>| -> (FullOutput, usize, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            if let Some(clip) = clip {
                ui.set_clip_rect(clip);
            }
            let mut local = model;
            let resp = Slider::new(&mut local, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed)
    };
    let (full, _, _) = frame(vec![], None);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], None);
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))], None);
    }
    let clip = Rect::from_min_size(egui::pos2(300.0, 0.0), vec2(100.0, 100.0));
    let (_, commits, committed) = frame(vec![pointer(pos2(p.x + 20.0, p.y), false)], Some(clip));
    assert_eq!(commits, 1, "the clipped release completes the field drag once");
    assert_ne!(committed, 100.0, "the release applies the dragged value: {committed}");
}

/// Editing a pending draft back to the unchanged model value retires the saved draft instead of
/// restoring the earlier edit and committing it on focus loss.
#[test]
fn editing_a_pending_draft_back_to_the_model_value_clears_it() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 100.0;
    let mut response = None;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            response = Some(Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui));
        });
        out.textures_delta.clear();
        (response.take().unwrap(), out)
    };
    let (_, full) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    frame(vec![pointer(p, false)]);
    for digit in ["1", "2", "3"] {
        frame(vec![Event::Text(digit.into())]);
    }
    // Replace the typed 123 with the model value 100: the pending draft is gone, not restored.
    frame(vec![Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]);
    for digit in ["1", "0", "0"] {
        frame(vec![Event::Text(digit.into())]);
    }
    frame(vec![]);
    let tab = Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let mut changed = false;
    for events in [vec![tab], vec![]] {
        let (r, _) = frame(events);
        changed |= r.changed();
    }
    assert!(!changed, "leaving the field after returning to the model value is no change");
    assert_eq!(value, 100.0, "the stale draft must not commit 120");
}

/// A typed draft retired by a setting change does not return when the first setting comes back.
#[test]
fn a_draft_does_not_return_after_switching_settings() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 100.0;
    let mut frame = |events: Vec<Event>, label: &'static str| -> (FullOutput, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            Slider::new(&mut value, 0.0..=400.0, label, &style).width(200.0).step(10.0).editable(0, "").show(ui);
        });
        out.textures_delta.clear();
        (out, value)
    };
    let (full, _) = frame(vec![], "A");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], "A");
    frame(vec![pointer(p, false)], "A");
    for digit in ["1", "2", "3"] {
        frame(vec![Event::Text(digit.into())], "A");
    }
    frame(vec![], "B");
    frame(vec![key(Key::Tab)], "B");
    let (_, value) = frame(vec![], "B");
    assert_eq!(value, 100.0, "blurring under another setting does not commit the retired draft");
    let (full, _) = frame(vec![], "A");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let spin = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::SpinButton).expect("the field node");
    assert_eq!(spin.value(), Some("100"), "restoring the setting shows the model value, not the retired draft");
    frame(vec![key(Key::Tab)], "A");
    let (_, value) = frame(vec![], "A");
    assert_eq!(value, 100.0, "the retired draft does not commit after the setting returns");
}

/// Disabling an editable slider mid-drag retires the saved field drag: releasing the pointer
/// while disabled does not write the dragged value or report drag-stopped.
#[test]
fn a_saved_field_drag_is_retired_when_the_slider_is_disabled() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>, enabled: bool| -> (FullOutput, usize, f64, egui::Id) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut id = egui::Id::NULL;
        let mut out = ctx.run_ui(input, |ui| {
            let mut local = model;
            let resp = ui
                .add_enabled_ui(enabled, |ui| Slider::new(&mut local, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui))
                .inner;
            id = resp.id;
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed, id)
    };
    let (full, _, _, id) = frame(vec![], true);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], true);
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))], true);
    }
    let (_, _, _, disabled_id) = frame(vec![], false);
    assert_eq!(disabled_id, id, "disabling keeps the same slider id and saved drag entry");
    let (_, commits, committed, release_id) = frame(vec![pointer(pos2(p.x + 20.0, p.y), false)], false);
    assert_eq!(release_id, id, "the release frame keeps the same slider id");
    assert_eq!(commits, 0, "a disabled slider does not complete the field drag");
    assert_eq!(committed, 100.0, "the model stays at its own value: {committed}");
    // Re-enabling and pressing/releasing without a drag must not revive the retired gesture.
    frame(vec![Event::PointerMoved(p), pointer(p, true)], true);
    let (_, commits, committed, _) = frame(vec![pointer(p, false)], true);
    assert_eq!(commits, 0, "the retired drag does not revive after re-enabling");
    assert_eq!(committed, 100.0, "the model stays at its own value: {committed}");
}

/// Releasing a different pointer button while the drag's initiating button is still held is not
/// the field drag's completion: the saved value waits for the initiating button's release.
#[test]
fn another_buttons_release_does_not_complete_the_field_drag() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>| -> (FullOutput, usize, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let mut local = model;
            let resp = Slider::new(&mut local, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed)
    };
    let field_value = |out: &FullOutput| -> f64 {
        let update = out.platform_output.accesskit_update.as_ref().expect("accesskit is on");
        let spin = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::SpinButton).expect("the field node");
        spin.numeric_value().expect("the field numeric value")
    };
    let (full, _, _) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))]);
    }
    let (full, _, _) = frame(vec![]);
    let before_other = field_value(&full);
    let away = pos2(20.0, 90.0);
    let secondary = |pos: Pos2, pressed: bool| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    frame(vec![Event::PointerMoved(away), secondary(away, true)]);
    let (_, commits_after_other, committed_after_other) = frame(vec![secondary(away, false)]);
    assert_eq!(commits_after_other, 0, "another button's release must not complete the field drag");
    assert_eq!(committed_after_other, 100.0, "the model stays at its own value: {committed_after_other}");
    for dx in [30.0, 40.0] {
        let (_, commits_moving, _) = frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))]);
        assert_eq!(commits_moving, 0, "movement after another button's release keeps the gesture open");
    }
    let (full, _, _) = frame(vec![]);
    let after_move = field_value(&full);
    assert!(after_move > before_other, "movement after the other release keeps updating the field: {before_other} -> {after_move}");
    let (_, commits_after_drag, committed_after_drag) = frame(vec![pointer(pos2(p.x + 40.0, p.y), false)]);
    assert_eq!(commits_after_drag, 1, "releasing the initiating button completes the drag once");
    assert_eq!(committed_after_drag, after_move, "the release applies the value shown before release");
}

/// A drag initiated by the secondary button keeps that initiating button while primary is
/// pressed and moved; only the secondary button's release completes the gesture.
#[test]
fn a_secondary_initiated_field_drag_keeps_its_initiating_button() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>| -> (FullOutput, usize, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let mut local = model;
            let resp = Slider::new(&mut local, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed)
    };
    let (full, _, _) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    let secondary = |pos: Pos2, pressed: bool| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    frame(vec![Event::PointerMoved(p), secondary(p, true)]);
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))]);
    }
    // Primary is pressed and moved during the secondary-initiated drag.
    frame(vec![Event::PointerMoved(pos2(p.x + 20.0, p.y)), pointer(pos2(p.x + 20.0, p.y), true)]);
    frame(vec![Event::PointerMoved(pos2(p.x + 25.0, p.y))]);
    let (_, commits_primary, committed_primary) = frame(vec![pointer(pos2(p.x + 25.0, p.y), false)]);
    assert_eq!(commits_primary, 0, "releasing Primary does not complete a Secondary-initiated drag");
    assert_eq!(committed_primary, 100.0, "the model stays at its own value: {committed_primary}");
    let (_, commits_final, committed_final) = frame(vec![secondary(pos2(p.x + 25.0, p.y), false)]);
    assert_eq!(commits_final, 1, "releasing the initiating Secondary button completes the drag once");
    assert_ne!(committed_final, 100.0, "the release applies the dragged value: {committed_final}");
}

/// A saved field drag is retired when the slider is not drawn on the release frame: returning
/// later with the same setting and a new press cannot replay the old gesture.
#[test]
fn a_saved_field_drag_is_retired_when_the_slider_is_not_drawn_on_release() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>, shown: bool| -> (FullOutput, usize, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            if !shown {
                return;
            }
            let mut local = model;
            let resp = Slider::new(&mut local, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed)
    };
    let (full, _, _) = frame(vec![], true);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], true);
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))], true);
    }
    // The release frame does not draw the slider (its ribbon group folded away).
    frame(vec![pointer(pos2(p.x + 20.0, p.y), false)], false);
    // A new press happens while it is still hidden; the slider then returns with that button held.
    frame(vec![Event::PointerMoved(p), pointer(p, true)], false);
    frame(vec![], true);
    let (_, commits_after, committed_after) = frame(vec![pointer(pos2(p.x + 20.0, p.y), false)], true);
    assert_eq!(commits_after, 0, "a stale saved drag must not complete a new gesture");
    assert_eq!(committed_after, 100.0, "the model stays at its own value: {committed_after}");
}

/// A field drag saved under one range is retired by its release under another: when the first
/// range comes back, an unrelated pointer release must not replay the old drag.
#[test]
fn a_saved_field_drag_does_not_replay_when_the_range_returns() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut range = 0.0..=400.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>, range: std::ops::RangeInclusive<f64>| -> (FullOutput, usize, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let mut local = model;
            let r = range.clone();
            let resp = Slider::new(&mut local, r, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed)
    };
    let (full, _, _) = frame(vec![], range.clone());
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], range.clone());
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))], range.clone());
    }
    range = 0.0..=120.0;
    let (_, commits_after_change, committed_after_change) = frame(vec![pointer(pos2(p.x + 20.0, p.y), false)], range.clone());
    // The first range returns, and an unrelated press/release happens elsewhere.
    range = 0.0..=400.0;
    frame(vec![], range.clone());
    let away = pos2(20.0, 90.0);
    frame(vec![Event::PointerMoved(away), pointer(away, true)], range.clone());
    let (_, commits, committed) = frame(vec![pointer(away, false)], range.clone());
    assert_eq!(commits, commits_after_change, "the retired drag must not fire on an unrelated release");
    assert_eq!(committed, committed_after_change, "the model value must not change on an unrelated release: {committed}");
}

/// Releasing a field drag after the same slider is rebound to a setting with the same field
/// configuration does not write the old drag value into the replacement binding.
#[test]
fn a_field_drag_does_not_write_into_a_rebound_slider() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut first = 100.0;
    let mut second = 200.0;
    let mut commits = 0;
    let mut committed = 0.0;
    let mut frame = |events: Vec<Event>, second_binding: bool| -> (FullOutput, usize, f64) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            let model = if second_binding { &mut second } else { &mut first };
            let mut local = *model;
            let resp = Slider::new(&mut local, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui);
            if resp.drag_stopped() {
                *model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed)
    };
    let (full, _, _) = frame(vec![], false);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], false);
    for dx in [5.0, 10.0, 15.0, 20.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, p.y))], false);
    }
    let (_, commits, committed) = frame(vec![pointer(pos2(p.x + 20.0, p.y), false)], true);
    drop(frame);
    assert_eq!(commits, 0, "no completion is reported on the replacement binding");
    assert_eq!(first, 100.0, "the original binding is untouched");
    assert_eq!(second, 200.0, "the replacement binding keeps its own value: {committed}");
}

/// The field is measured with DragValue's own text style, not Body, so a larger drag-value font
/// still fits its widest value.
#[test]
fn the_field_width_uses_drag_value_text_style() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 0.0;
    let mut expected = 0.0;
    let mut out = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), ..Default::default() }, |ui| {
        ui.style_mut().drag_value_text_style = egui::TextStyle::Heading;
        let ui_style = ui.style().clone();
        let font = ui_style.drag_value_text_style.resolve(&ui_style);
        let widest = ui.fonts_mut(|f| f.layout_no_wrap("400".to_string(), font, Color32::WHITE).size().x);
        expected = (widest + 2.0 * ui.spacing().button_padding.x + 4.0).max(ui.spacing().interact_size.x);
        Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).editable(0, "").show(ui);
    });
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    let bounds = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let width = (bounds.x1 - bounds.x0) as f32;
    assert!(width + 0.5 >= expected, "the field holds the widest value at the drag-value font: {width} < {expected}");
}

/// Typing digits in separate frames keeps the pending text and snaps on commit.
#[test]
fn typing_digits_across_frames_snaps_only_on_commit() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 0.0;
    let mut response = None;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            response = Some(Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui));
        });
        out.textures_delta.clear();
        (response.take().unwrap(), out)
    };
    let (_, full) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
        .and_then(|(_, n)| n.bounds())
        .expect("the editable field bounds");
    let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    frame(vec![pointer(p, false)]);
    for digit in ["1", "2", "3"] {
        frame(vec![Event::Text(digit.into())]);
    }
    let enter = Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let (r, _) = frame(vec![enter]);
    assert_eq!(value, 120.0, "the typed 123 snaps to the nearest step-10 value on commit");
    assert!(r.changed(), "the commit reports the snapped value");
}

#[test]
fn the_field_keeps_its_width_and_the_track_does_not_move() {
    let mut t = SliderTest::new(99.0);
    t.field = true;
    let (a, _) = t.frame(vec![]);
    t.value = 100.0;
    let (b, _) = t.frame(vec![]);
    assert_eq!(a.rect, b.rect, "track and field together keep their size from 99% to 100%");
}

#[test]
fn non_finite_values_and_empty_ranges_are_harmless() {
    let mut t = SliderTest::new(f64::NAN);
    t.frame(vec![]);
    assert_eq!(t.value, 10.0);
    let style = SliderStyle::from_visuals(&egui::Visuals::dark());
    let ctx = Context::default();
    let mut v = 5.0;
    let mut out = ctx.run_ui(RawInput::default(), |ui| {
        Slider::new(&mut v, 3.0..=3.0, "Empty", &style).scale(Scale::Logarithmic).show(ui);
    });
    out.textures_delta.clear();
    assert_eq!(v, 5.0, "showing never changes a value nobody touched");
}

/// The percentage button is focusable like the glyph buttons, and shows the same focus fill when
/// the keyboard has left focus on it.
#[test]
fn the_percentage_button_shows_keyboard_focus() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = ZoomBarStyle {
        slider: SliderStyle::from_visuals(&egui::Visuals::light()),
        icon: Color32::GRAY,
        hover: Color32::LIGHT_GRAY,
        text: Color32::GRAY,
        font: 12.0,
    };
    let labels = ZoomBarLabels { zoom: "Zoom", zoom_in: "Zoom In", zoom_out: "Zoom Out" };
    let mut p = 100.0;
    let mut frame = |events: Vec<Event>| {
        let mut out = None;
        let mut full =
            ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 100.0))), events, ..Default::default() }, |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    out = Some(
                        ZoomBar::new(&mut p, 10.0..=500.0, labels, &style).stops(&[10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 500.0]).show(ui),
                    );
                });
            });
        full.textures_delta.clear();
        (out.expect("the bar is shown"), full)
    };
    let (r, _) = frame(vec![]);
    let b = r.response.rect;
    let at = pos2(b.right() - 8.0, b.center().y);
    frame(vec![Event::PointerMoved(at), pointer(at, true)]);
    let (clicked, full) = frame(vec![pointer(at, false)]);
    assert!(clicked.percent_clicked, "the percentage button was clicked");
    let target = full
        .platform_output
        .accesskit_update
        .as_ref()
        .and_then(|u| u.nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Zoom")).map(|(id, _)| *id))
        .expect("the percentage button is a node");
    let tab = Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let mut focused = false;
    for _ in 0..8 {
        frame(vec![tab.clone()]);
        let (_, full) = frame(vec![]);
        if ctx.memory(|m| m.focused()).is_some_and(|id| id.accesskit_id() == target) {
            focused = true;
            break;
        }
        drop(full);
    }
    assert!(focused, "the percentage button takes keyboard focus");
    frame(vec![Event::PointerMoved(pos2(590.0, 90.0))]);
    let (_, full) = frame(vec![]);
    assert!(
        ctx.memory(|m| m.focused()).is_some_and(|id| id.accesskit_id() == target),
        "the percentage button keeps keyboard focus with the pointer away"
    );
    let filled = full.shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Rect(r) if r.fill == style.hover));
    assert!(filled, "the focused percentage button shows its focus fill");
}

/// A range whose span overflows still maps the track midpoint to its finite middle instead of
/// clamping a `hi - lo = ∞` result to an end.
#[test]
fn a_range_whose_span_overflows_has_a_finite_middle() {
    let ctx = Context::default();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut v = 0.0;
    let frame = |events: Vec<Event>, v: &mut f64| {
        let mut rect = Rect::NOTHING;
        let mut out =
            ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() }, |ui| {
                rect = Slider::new(v, -1e308..=1e308, "Huge", &style).width(200.0).show(ui).rect;
            });
        out.textures_delta.clear();
        rect
    };
    let rect = frame(vec![], &mut v);
    let (x0, x1, y) = (rect.left() + THUMB_RADIUS, rect.right() - THUMB_RADIUS, rect.center().y);
    let mid = pos2(x0 + (x1 - x0) * 0.5, y);
    frame(vec![Event::PointerMoved(mid), pointer(mid, true)], &mut v);
    frame(vec![pointer(mid, false)], &mut v);
    frame(vec![], &mut v);
    assert!(v.is_finite() && v.abs() < 1e300, "the midpoint of an overflowing span stays near zero: {v}");
}

/// A step below the value's own resolution cannot snap: the clicked value is kept instead of
/// turning the quotient into infinity and clamping to the end of the range.
#[test]
fn a_step_below_the_values_resolution_keeps_the_value() {
    let mut t = SliderTest::new(205.0);
    t.step = Some(1e-308);
    let (x0, x1, y) = t.track();
    t.click(x0 + (x1 - x0) * 0.5, y);
    assert!((t.value - 205.0).abs() < 1.0, "the midpoint is kept: {}", t.value);
}

#[test]
fn assistive_technology_sees_a_labelled_slider() {
    let mut t = SliderTest::new(100.0);
    let (_, out) = t.frame(vec![]);
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider).expect("a slider node");
    assert_eq!(node.numeric_value(), Some(100.0));
    assert_eq!(node.label(), Some("Zoom"));
    assert_eq!((node.min_numeric_value(), node.max_numeric_value()), (Some(10.0), Some(400.0)), "the range too");
}

/// The editable value field is its own SpinButton node and carries the slider's accessible name.
#[test]
fn the_value_field_is_named_like_the_slider() {
    let mut t = SliderTest::new(100.0);
    t.field = true;
    let (_, out) = t.frame(vec![]);
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    let field = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::SpinButton).expect("the editable field");
    assert_eq!(field.label(), Some("Zoom"));
}

/// A slider clipped completely outside its Ui drops keyboard focus and accessibility actions
/// instead of changing a value nobody can see.
#[test]
fn a_fully_clipped_slider_is_inert() {
    use egui::accesskit::Action;
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 100.0;
    let mut frame = |events: Vec<Event>, clipped: bool| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut response = None;
        let mut out = ctx.run_ui(input, |ui| {
            if clipped {
                ui.set_clip_rect(Rect::from_min_size(egui::pos2(300.0, 0.0), vec2(100.0, 100.0)));
            }
            response = Some(Slider::new(&mut value, 10.0..=400.0, "Zoom", &style).width(200.0).step(1.0).show(ui));
        });
        out.textures_delta.clear();
        (response.unwrap(), out, value)
    };
    let (first, _, _) = frame(vec![], false);
    ctx.memory_mut(|m| m.request_focus(first.id));
    frame(vec![], false);
    assert_eq!(ctx.memory(|m| m.focused()), Some(first.id), "the slider has focus before it is clipped");
    let right = Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let (_, out, value) = frame(vec![right], true);
    assert_eq!(value, 100.0, "the clipped slider ignores keyboard movement");
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    let node = update.nodes.into_iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider).expect("a slider node");
    assert!(!node.supports_action(Action::Increment) && !node.supports_action(Action::Decrement), "the clipped slider advertises no actions");
    assert!(node.is_disabled(), "the clipped slider reads as disabled");
    assert_ne!(ctx.memory(|m| m.focused()), Some(first.id), "the clipped slider drops focus");
}

/// Every control of a ZoomBar clipped completely outside its Ui reads as disabled: none keeps
/// keyboard focus or advertises slider actions behind the bar's edge.
#[test]
fn a_fully_clipped_zoom_bar_reads_as_disabled() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut p = 100.0;
    let style = ZoomBarStyle {
        slider: SliderStyle::from_visuals(&egui::Visuals::light()),
        icon: Color32::GRAY,
        hover: Color32::LIGHT_GRAY,
        text: Color32::GRAY,
        font: 12.0,
    };
    let labels = ZoomBarLabels { zoom: "Zoom", zoom_in: "Zoom In", zoom_out: "Zoom Out" };
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        ui.set_clip_rect(Rect::from_min_size(egui::pos2(300.0, 0.0), vec2(100.0, 100.0)));
        ZoomBar::new(&mut p, 10.0..=400.0, labels, &style).show(ui);
    });
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    let nodes: Vec<_> = update.nodes.iter().map(|(_, n)| n).collect();
    let slider = nodes.iter().find(|n| n.role() == egui::accesskit::Role::Slider).expect("a slider node");
    assert!(slider.is_disabled(), "the clipped slider reads as disabled");
    for name in ["Zoom In", "Zoom Out", "Zoom"] {
        let node = nodes.iter().find(|n| n.role() == egui::accesskit::Role::Button && n.label() == Some(name)).unwrap_or_else(|| panic!("{name}"));
        assert!(node.is_disabled(), "the clipped {name} button reads as disabled");
    }
}

/// A clipped track still leaves a visible editable field interactive, and a clipped field is
/// disabled, so neither hidden part can change the value.
#[test]
fn a_clipped_track_keeps_a_visible_field_enabled_and_hides_a_clipped_one() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 100.0;
    let mut frame = |clip: Rect| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ui.set_clip_rect(clip);
            Slider::new(&mut value, 10.0..=400.0, "Zoom", &style).width(200.0).step(1.0).editable(0, "").show(ui);
        });
        out.textures_delta.clear();
        out
    };
    let nodes = |out: &FullOutput| {
        let update = out.platform_output.accesskit_update.as_ref().expect("accesskit is on");
        let slider = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider).expect("a slider node");
        let field = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::SpinButton).expect("a spin button");
        (slider.is_disabled(), field.is_disabled())
    };
    let (track, field) = nodes(&frame(Rect::from_min_size(egui::pos2(205.0, 0.0), vec2(200.0, 100.0))));
    assert!(track, "the clipped track is disabled");
    assert!(!field, "the visible field stays enabled");
    let (track, field) = nodes(&frame(Rect::from_min_size(egui::pos2(300.0, 0.0), vec2(100.0, 100.0))));
    assert!(track, "the clipped track is disabled");
    assert!(field, "the clipped field is disabled");
}

/// A logarithmic range whose endpoints round to the same logarithm falls back to linear, so the
/// track still maps positions to values.
#[test]
fn a_logarithmic_range_with_no_log_span_uses_linear() {
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut x = 0.0;
    let tiny = Slider::new(&mut x, 1e10..=1e10 + 1e-5, "Tiny", &style).scale(Scale::Logarithmic);
    assert!(!tiny.log(), "equal logarithms fall back to linear");
    let normal = Slider::new(&mut x, 1.0..=100.0, "Normal", &style).scale(Scale::Logarithmic);
    assert!(normal.log(), "a real log range keeps the logarithmic scale");
}

/// A SpinButton increment changes the slider and its accessibility value in the same frame, and
/// follows the slider step rather than an inert zero speed.
#[test]
fn an_accessible_field_increment_updates_the_value_in_that_frame() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 100.0;
    let mut response = None;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            response = Some(Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(1.0).editable(0, "").show(ui));
        });
        out.textures_delta.clear();
        (response.take().expect("the slider was shown"), out)
    };
    let (_, full) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let spin = update.nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton).map(|(id, _)| *id).expect("the editable field");
    let (response, full) = frame(vec![Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Increment,
        target_node: spin,
        target_tree: egui::accesskit::TreeId::ROOT,
        data: None,
    })]);
    assert!(response.changed(), "the field increment changes the slider");
    assert_eq!(value, 101.0, "the increment follows the slider step");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let slider = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider).expect("a slider node");
    assert_eq!(slider.value(), Some("101"), "the node reports the accepted value in the same frame");
}

/// The `+` button updates the slider thumb and accessibility value in the same frame.
#[test]
fn the_plus_button_updates_the_slider_node_in_the_same_frame() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut p = 100.0;
    let style = ZoomBarStyle {
        slider: SliderStyle::from_visuals(&egui::Visuals::light()),
        icon: Color32::GRAY,
        hover: Color32::LIGHT_GRAY,
        text: Color32::GRAY,
        font: 12.0,
    };
    let labels = ZoomBarLabels { zoom: "Zoom", zoom_in: "Zoom In", zoom_out: "Zoom Out" };
    let mut frame = |events: Vec<Event>| {
        let mut out =
            ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 100.0))), events, ..Default::default() }, |ui| {
                ZoomBar::new(&mut p, 10.0..=500.0, labels, &style).stops(&[10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 500.0]).show(ui);
            });
        out.textures_delta.clear();
        out
    };
    let full = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let b = update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Zoom In"))
        .and_then(|(_, n)| n.bounds())
        .expect("the plus button");
    let at = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    frame(vec![Event::PointerMoved(at), pointer(at, true)]);
    let full = frame(vec![pointer(at, false)]);
    assert_eq!(p, 150.0, "the plus button moved the percentage");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let slider = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider).expect("a slider node");
    assert_eq!(slider.value(), Some("150%"), "the slider node shows the same-frame value");
}

#[test]
fn assistive_technology_reads_the_zoom_bar_in_percent() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let mut p = 100.0;
    let style = ZoomBarStyle {
        slider: SliderStyle::from_visuals(&egui::Visuals::light()),
        icon: Color32::GRAY,
        hover: Color32::LIGHT_GRAY,
        text: Color32::GRAY,
        font: 12.0,
    };
    let labels = ZoomBarLabels { zoom: "Zoom", zoom_in: "Zoom In", zoom_out: "Zoom Out" };
    let mut out = ctx.run_ui(RawInput::default(), |ui| {
        ZoomBar::new(&mut p, 10.0..=400.0, labels, &style).percent_label("Zoom level").show(ui);
    });
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    let nodes: Vec<_> = update.nodes.iter().map(|(_, n)| n).collect();
    let slider = nodes.iter().find(|n| n.role() == egui::accesskit::Role::Slider).expect("a slider node");
    assert_eq!((slider.label(), slider.value()), (Some("Zoom"), Some("100%")));
    assert_eq!((slider.min_numeric_value(), slider.max_numeric_value(), slider.numeric_value_step()), (Some(10.0), Some(400.0), Some(1.0)));
    let level = nodes.iter().find(|n| n.label() == Some("Zoom level")).expect("the percentage is named");
    assert_eq!((level.role(), level.value()), (egui::accesskit::Role::Button, Some("100%")));
    assert!(nodes.iter().all(|n| !n.is_disabled()), "an enabled bar reads as enabled");

    // In a disabled Ui every part, buttons and percentage included, reads as disabled.
    let mut out = ctx.run_ui(RawInput::default(), |ui| {
        ui.disable();
        ZoomBar::new(&mut p, 10.0..=400.0, labels, &style).percent_label("Zoom level").show(ui);
    });
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.expect("accesskit is on");
    for name in ["Zoom", "Zoom In", "Zoom Out", "Zoom level"] {
        let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some(name)).unwrap_or_else(|| panic!("{name}"));
        assert!(node.is_disabled(), "{name} reads as disabled");
    }
}

#[test]
fn the_field_stays_beside_the_track_in_a_vertical_layout() {
    let ctx = Context::default();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut v = 1.0;
    let mut rect = None;
    let mut out = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))), ..Default::default() }, |ui| {
        ui.vertical(|ui| rect = Some(Slider::new(&mut v, 0.5..=2.0, "Speed", &style).editable(2, "×").show(ui).rect));
    });
    out.textures_delta.clear();
    assert!(rect.unwrap().height() <= HEIGHT + 4.0, "one row: {:?}", rect);
}

fn zoom_frame(ctx: &Context, percent: &mut f64, events: Vec<Event>) -> ZoomBarResponse {
    zoom_frame_in(ctx, percent, 10.0..=500.0, &[10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 500.0], events)
}

/// A frame of a zoom bar over a given range, with the given stops.
fn zoom_frame_in(ctx: &Context, percent: &mut f64, range: std::ops::RangeInclusive<f64>, stops: &[f64], events: Vec<Event>) -> ZoomBarResponse {
    let style = ZoomBarStyle {
        slider: SliderStyle::from_visuals(&egui::Visuals::light()),
        icon: Color32::GRAY,
        hover: Color32::LIGHT_GRAY,
        text: Color32::GRAY,
        font: 12.0,
    };
    let labels = ZoomBarLabels { zoom: "Zoom", zoom_in: "Zoom In", zoom_out: "Zoom Out" };
    let mut out = None;
    let mut o = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 100.0))), events, ..Default::default() }, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            out = Some(ZoomBar::new(percent, range.clone(), labels, &style).stops(stops).show(ui));
        });
    });
    o.textures_delta.clear();
    out.unwrap()
}

#[test]
fn zoom_bar_keeps_its_size_and_steps_through_its_stops() {
    let ctx = Context::default();
    let mut p = 99.0;
    let a = zoom_frame(&ctx, &mut p, vec![]).response.rect;
    p = 100.0;
    let b = zoom_frame(&ctx, &mut p, vec![]).response.rect;
    assert_eq!(a, b, "same block from 99% to 100%, in a right-to-left layout too");
    // The `+` button is the second 18 pt square from the right edge of the slider; find it by
    // clicking left to right across the block and watching the value.
    let y = b.center().y;
    let plus_x = b.left() + 18.0 + 110.0 + 9.0;
    for e in [vec![Event::PointerMoved(pos2(plus_x, y)), pointer(pos2(plus_x, y), true)], vec![pointer(pos2(plus_x, y), false)]] {
        zoom_frame(&ctx, &mut p, e);
    }
    assert_eq!(p, 150.0, "+ goes to the next stop");
    let minus_x = b.left() + 9.0;
    for e in [vec![Event::PointerMoved(pos2(minus_x, y)), pointer(pos2(minus_x, y), true)], vec![pointer(pos2(minus_x, y), false)]] {
        zoom_frame(&ctx, &mut p, e);
    }
    assert_eq!(p, 100.0, "- goes to the previous stop");
    // From between stops, + and - go to the nearest stop on that side, not past it.
    for (from, want) in [(99.7, 100.0), (100.3, 100.0)] {
        p = from;
        let x = if want > from { plus_x } else { minus_x };
        for e in [vec![Event::PointerMoved(pos2(x, y)), pointer(pos2(x, y), true)], vec![pointer(pos2(x, y), false)]] {
            zoom_frame(&ctx, &mut p, e);
        }
        assert_eq!(p, want, "from {from}");
    }
}

/// A range the bar cannot step within — its ends swapped, or a bound that is not a number — is
/// drawn without a panic and leaves the percentage exactly as it was, whatever it was: a click on
/// the track or on `+` writes nothing either, and no slider is drawn that could normalise it.
#[test]
fn an_unusable_range_is_drawn_without_panicking() {
    let ctx = Context::default();
    for range in [400.0..=10.0, 10.0..=f64::NAN, f64::NAN..=400.0] {
        for start in [100.0, f64::NAN, f64::INFINITY] {
            let mut p = start;
            let b = zoom_frame_in(&ctx, &mut p, range.clone(), &[10.0, 100.0, 400.0], vec![]).response.rect;
            assert_eq!(p.to_bits(), start.to_bits(), "the percentage stays {start} in {range:?}");
            let y = b.center().y;
            let track = pos2(b.left() + 18.0 + 55.0, y);
            let plus = pos2(b.left() + 18.0 + 110.0 + 9.0, y);
            for at in [track, plus] {
                for e in [vec![Event::PointerMoved(at), pointer(at, true)], vec![pointer(at, false)]] {
                    let r = zoom_frame_in(&ctx, &mut p, range.clone(), &[10.0, 100.0, 400.0], e);
                    assert_eq!(p.to_bits(), start.to_bits(), "a click at {at:?} leaves {start} alone in {range:?}");
                    assert!(!r.changed, "a click at {at:?} reports no change in {range:?}");
                }
            }
        }
    }
}

/// At the ends of the range the buttons move the percentage nowhere, and that is no change.
#[test]
fn the_zoom_buttons_report_no_change_at_the_ends_of_the_range() {
    let ctx = Context::default();
    let mut p = 500.0;
    let b = zoom_frame_in(&ctx, &mut p, 10.0..=500.0, &[10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 500.0], vec![]).response.rect;
    let y = b.center().y;
    let plus_x = b.left() + 18.0 + 110.0 + 9.0;
    for e in [vec![Event::PointerMoved(pos2(plus_x, y)), pointer(pos2(plus_x, y), true)], vec![pointer(pos2(plus_x, y), false)]] {
        let r = zoom_frame_in(&ctx, &mut p, 10.0..=500.0, &[10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 500.0], e);
        assert!(!r.changed, "+ at the top of the range changes nothing");
    }
    assert_eq!(p, 500.0, "the percentage stays at the top");

    let mut p = 10.0;
    let b = zoom_frame_in(&ctx, &mut p, 10.0..=500.0, &[10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 500.0], vec![]).response.rect;
    let y = b.center().y;
    let minus_x = b.left() + 9.0;
    for e in [vec![Event::PointerMoved(pos2(minus_x, y)), pointer(pos2(minus_x, y), true)], vec![pointer(pos2(minus_x, y), false)]] {
        let r = zoom_frame_in(&ctx, &mut p, 10.0..=500.0, &[10.0, 25.0, 50.0, 75.0, 100.0, 150.0, 200.0, 500.0], e);
        assert!(!r.changed, "- at the bottom of the range changes nothing");
    }
    assert_eq!(p, 10.0, "the percentage stays at the bottom");
}

#[test]
fn typed_values_drop_the_suffix_even_when_it_holds_a_digit() {
    assert_eq!(parse_typed("120%", "%"), Some(120.0));
    assert_eq!(parse_typed(" 12,5 pt ", "pt"), Some(12.5));
    assert_eq!(parse_typed("24fps", "fps"), Some(24.0));
    assert_eq!(parse_typed("30 f/1s", "f/1s"), Some(30.0), "the suffix's own digit is not read as part of the number");
    assert_eq!(parse_typed("24 fp", "fps"), Some(24.0), "a half-typed suffix");
    assert_eq!(parse_typed("fast", "%"), None);
    // Anything else after the number is not a value; a trailing separator still is.
    assert_eq!(parse_typed("12xyz", "%"), None);
    assert_eq!(parse_typed("12 pt", "%"), None);
    assert_eq!(parse_typed("12%x", "%"), None);
    assert_eq!(parse_typed("12.", "%"), Some(12.0));
    assert_eq!(parse_typed("12,", "%"), Some(12.0));
    assert_eq!(parse_typed("12", ""), Some(12.0));
    assert_eq!(parse_typed("12x", ""), None);
    // A suffix that holds a digit is recognised while it is half typed too.
    assert_eq!(parse_typed("30 f/1", "f/1s"), Some(30.0));
    assert_eq!(parse_typed("30 f/1x", "f/1s"), None);
    // A signed value is still a number.
    assert_eq!(parse_typed("-12 pt", " pt"), Some(-12.0));
    assert_eq!(parse_typed("+12", ""), Some(12.0));
    assert_eq!(parse_typed("-12 pt", "%"), None);
}

#[test]
fn a_drag_reports_where_it_ended_to_a_caller_that_applies_on_release() {
    // The caller keeps its own value and re-seeds the slider with it every frame, applying only
    // when the drag ends: the release frame must hand back the dragged-to value.
    let ctx = Context::default();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut applied = Vec::new();
    let frame = |events: Vec<Event>, model: &mut f64, applied: &mut Vec<f64>| -> Rect {
        let mut rect = Rect::NOTHING;
        let mut out =
            ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() }, |ui| {
                let mut v = *model;
                let r = Slider::new(&mut v, 10.0..=400.0, "Size", &style).width(200.0).show(ui);
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    applied.push(v);
                    *model = v;
                }
                rect = r.rect;
            });
        out.textures_delta.clear();
        rect
    };
    let rect = frame(vec![], &mut model, &mut applied);
    let (x0, x1, y) = (rect.left() + THUMB_RADIUS, rect.right() - THUMB_RADIUS, rect.center().y);
    let from = pos2(x0 + 2.0, y);
    let to = pos2(x1, y);
    frame(vec![Event::PointerMoved(from), pointer(from, true)], &mut model, &mut applied);
    for k in 1..=6 {
        let p = from.lerp(to, k as f32 / 6.0);
        frame(vec![Event::PointerMoved(p)], &mut model, &mut applied);
    }
    assert!(applied.is_empty(), "nothing applies while the slider is held: {applied:?}");
    frame(vec![pointer(to, false)], &mut model, &mut applied);
    frame(vec![], &mut model, &mut applied);
    assert_eq!(applied.len(), 1, "{applied:?}");
    assert!((model - 400.0).abs() < 1e-6, "the release applies the end of the range, got {model}");
}

/// A drag started while visible settles when its release frame is clipped away.
#[test]
fn a_drag_settles_on_a_clipped_release_frame() {
    let ctx = Context::default();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 0.0;
    let mut commits = 0;
    let mut committed = 0.0;
    let mut frame = |events: Vec<Event>, clip: Option<Rect>| -> (Rect, usize, f64) {
        let mut rect = Rect::NOTHING;
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            if let Some(clip) = clip {
                ui.set_clip_rect(clip);
            }
            // A release-only caller re-seeds a frame-local value from its model and commits only
            // when the drag stops, so visible drag frames alone must not satisfy the assertion.
            let mut local = model;
            let r = Slider::new(&mut local, 0.0..=400.0, "Zoom", &style).width(200.0).step(1.0).show(ui);
            rect = r.rect;
            if r.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (rect, commits, committed)
    };
    let (rect, _, _) = frame(vec![], None);
    let (x0, x1, y) = (rect.left() + THUMB_RADIUS, rect.right() - THUMB_RADIUS, rect.center().y);
    let from = pos2(x0 + 2.0, y);
    let to = pos2(x1, y);
    let (_, commits, _) = frame(vec![Event::PointerMoved(from), pointer(from, true)], None);
    assert_eq!(commits, 0, "visible drag frames do not commit a release-only caller");
    for k in 1..=4 {
        let p = from.lerp(to, k as f32 / 4.0);
        let (_, commits, _) = frame(vec![Event::PointerMoved(p)], None);
        assert_eq!(commits, 0, "visible drag frames do not commit a release-only caller");
    }
    let clip = Rect::from_min_size(egui::pos2(300.0, 0.0), vec2(100.0, 100.0));
    let (_, commits, committed) = frame(vec![pointer(to, false)], Some(clip));
    assert_eq!(commits, 1, "the clipped release commits exactly once");
    assert!(committed > 300.0, "the clipped release commits the dragged value: {committed}");
}

/// The slider advertises the accessibility actions it honours, and only those the value can still
/// take: none of them is added by `widget_info`.
#[test]
fn assistive_technology_offers_only_the_actions_the_value_can_take() {
    use egui::accesskit::Action;
    let node = |value: f64| {
        let mut t = SliderTest::new(value);
        let (_, out) = t.frame(vec![]);
        let update = out.platform_output.accesskit_update.expect("accesskit is on");
        update.nodes.into_iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider).expect("a slider node")
    };
    let interior = node(100.0);
    assert!(interior.supports_action(Action::Increment), "an interior value can still rise");
    assert!(interior.supports_action(Action::Decrement), "an interior value can still fall");
    let low = node(10.0);
    assert!(low.supports_action(Action::Increment), "the lower end can still rise");
    assert!(!low.supports_action(Action::Decrement), "the lower end cannot fall");
    let high = node(400.0);
    assert!(!high.supports_action(Action::Increment), "the upper end cannot rise");
    assert!(high.supports_action(Action::Decrement), "the upper end can still fall");
}

/// In a wrapping parent the track and its field stay on one row, and a slider that does not fit the
/// rest of the row moves to the next one whole instead of overflowing the parent from a sliver.
#[test]
fn a_wrapping_parent_keeps_the_track_and_field_on_one_row() {
    let ctx = Context::default();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut v = 1.0;
    let mut rect = None;
    let mut row = Rect::NOTHING;
    let mut out = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(240.0, 200.0))), ..Default::default() }, |ui| {
        ui.horizontal_wrapped(|ui| {
            row = ui.max_rect();
            ui.add_space(100.0);
            rect = Some(Slider::new(&mut v, 0.5..=2.0, "Speed", &style).width(110.0).editable(2, "×").show(ui).rect);
        });
    });
    out.textures_delta.clear();
    let rect = rect.unwrap();
    assert!(rect.height() <= HEIGHT + 4.0, "one row: {rect:?}");
    assert!(rect.right() <= row.right() + 0.01, "inside the parent: {rect:?} in {row:?}");
    assert!(rect.top() >= row.top() + HEIGHT / 2.0, "the whole slider moved to the next row: {rect:?}");
}

/// The wrap check reserves the value field's minimum: a short field (a `0`–`1` range, no suffix)
/// still needs the interactive width, so the slider moves to the next row rather than letting the
/// field run past the row's edge.
#[test]
fn a_wrapping_parent_reserves_the_fields_minimum_width() {
    let ctx = Context::default();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut v = 0.0;
    let mut rect = None;
    let mut row = Rect::NOTHING;
    let mut out = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(240.0, 200.0))), ..Default::default() }, |ui| {
        ui.horizontal_wrapped(|ui| {
            // With a wider interactive minimum, the complete control needs more than the 160pt left.
            ui.spacing_mut().interact_size.x = 80.0;
            row = ui.max_rect();
            // Leave a room that fits the text-based field estimate but not the field's minimum.
            let pad = (ui.available_width() - 160.0).max(0.0);
            ui.add_space(pad);
            rect = Some(Slider::new(&mut v, 0.0..=1.0, "Level", &style).width(110.0).editable(0, "").show(ui).rect);
        });
    });
    out.textures_delta.clear();
    let rect = rect.unwrap();
    assert!(rect.right() <= row.right() + 0.01, "inside the parent: {rect:?} in {row:?}");
    assert!(rect.top() >= row.top() + HEIGHT / 2.0, "the whole slider moved to the next row: {rect:?}");
}

/// Tab visits the zoom bar's controls in visual order: −, slider, +, percentage.
#[test]
fn zoom_bar_tab_order_matches_visual_order() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = ZoomBarStyle {
        slider: SliderStyle::from_visuals(&egui::Visuals::light()),
        icon: Color32::GRAY,
        hover: Color32::LIGHT_GRAY,
        text: Color32::GRAY,
        font: 12.0,
    };
    let labels = ZoomBarLabels { zoom: "Zoom", zoom_in: "Zoom In", zoom_out: "Zoom Out" };
    let mut p = 100.0;
    let tab = key(Key::Tab);
    let mut seen = Vec::new();
    for _ in 0..4 {
        let mut out = ctx.run_ui(
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 100.0))), events: vec![tab.clone()], ..Default::default() },
            |ui| {
                ZoomBar::new(&mut p, 10.0..=400.0, labels, &style).percent_label("Zoom level").show(ui);
            },
        );
        out.textures_delta.clear();
        let update = out.platform_output.accesskit_update.as_ref().expect("accesskit is on");
        let focused = ctx.memory(|m| m.focused()).expect("Tab focuses a control");
        let node = update
            .nodes
            .iter()
            .find(|(id, _)| *id == focused.accesskit_id())
            .map(|(_, n)| n)
            .expect("the focused control is in the accessibility tree");
        seen.push(node.label().unwrap_or_default().to_string());
    }
    assert_eq!(seen, ["Zoom Out", "Zoom", "Zoom In", "Zoom level"], "Tab follows the visual order");
}

/// A click reported for a previous enabled registration of `+` is ignored while the bar is
/// disabled or clipped, and still works while it is enabled and visible.
#[test]
fn the_plus_button_ignores_a_stale_click_when_disabled_or_clipped() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = ZoomBarStyle {
        slider: SliderStyle::from_visuals(&egui::Visuals::light()),
        icon: Color32::GRAY,
        hover: Color32::LIGHT_GRAY,
        text: Color32::GRAY,
        font: 12.0,
    };
    let labels = ZoomBarLabels { zoom: "Zoom", zoom_in: "Zoom In", zoom_out: "Zoom Out" };
    let mut p = 100.0;
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 100.0));
    let away = Rect::from_min_size(pos2(700.0, 0.0), vec2(50.0, 100.0));
    let mut frame = |events: Vec<Event>, enabled: bool, clip: Rect| -> (FullOutput, f64) {
        let input = RawInput { screen_rect: Some(screen), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ui.set_clip_rect(clip);
            ui.add_enabled_ui(enabled, |ui| {
                ZoomBar::new(&mut p, 10.0..=400.0, labels, &style).show(ui);
            });
        });
        out.textures_delta.clear();
        (out, p)
    };
    let (full, _) = frame(vec![], true, screen);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let zoom_in = update.nodes.iter().find(|(_, n)| n.label() == Some("Zoom In")).map(|(id, _)| *id).expect("the zoom-in button");
    let click = Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_node: zoom_in,
        target_tree: egui::accesskit::TreeId::ROOT,
        data: None,
    });
    let (_, p_disabled) = frame(vec![click.clone()], false, screen);
    assert_eq!(p_disabled, 100.0, "a disabled Zoom In does not step the percentage");
    let (_, _) = frame(vec![], true, screen);
    let (_, p_clipped) = frame(vec![click.clone()], true, away);
    assert_eq!(p_clipped, 100.0, "a fully clipped Zoom In does not step the percentage");
    let (_, _) = frame(vec![], true, screen);
    let (_, p_enabled) = frame(vec![click], true, screen);
    assert_ne!(p_enabled, 100.0, "a visible enabled Zoom In still steps the percentage");
}

/// A SetValue accessibility action publishes the accepted snapped value on the SpinButton in
/// the same frame.
#[test]
fn a_set_value_action_publishes_the_accepted_snapped_value() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut value = 100.0;
    let mut response = None;
    let mut frame = |events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            response = Some(Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui));
        });
        out.textures_delta.clear();
        (response.take().expect("the slider was shown"), out)
    };
    let (_, full) = frame(vec![]);
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let spin = update.nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton).map(|(id, _)| *id).expect("the field");
    let (r, full) = frame(vec![Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::SetValue,
        target_node: spin,
        target_tree: egui::accesskit::TreeId::ROOT,
        data: Some(egui::accesskit::ActionData::NumericValue(123.0)),
    })]);
    assert!(r.changed(), "the SetValue action changes the slider");
    assert_eq!(value, 120.0, "123 snaps to the step grid");
    let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::SpinButton).expect("the field node");
    assert_eq!(node.numeric_value(), Some(120.0), "the SpinButton publishes the accepted value");
    assert_eq!(node.value(), Some("120"), "the SpinButton text shows the accepted value");

    // Focused SpinButton: the same SetValue request also applies and publishes that frame.
    {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let style = SliderStyle::from_visuals(&egui::Visuals::light());
        let mut value = 100.0;
        let mut response = None;
        let mut frame = |events: Vec<Event>| {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                response = Some(Slider::new(&mut value, 0.0..=400.0, "Zoom", &style).width(200.0).step(10.0).editable(0, "").show(ui));
            });
            out.textures_delta.clear();
            (response.take().expect("the slider was shown"), out)
        };
        let (_, full) = frame(vec![]);
        let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
        let spin = update.nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton).map(|(id, _)| *id).expect("the field");
        let b = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::SpinButton)
            .and_then(|(_, n)| n.bounds())
            .expect("the editable field bounds");
        let p = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        frame(vec![Event::PointerMoved(p), pointer(p, true)]);
        frame(vec![pointer(p, false)]);
        let (r, full) = frame(vec![Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::SetValue,
            target_node: spin,
            target_tree: egui::accesskit::TreeId::ROOT,
            data: Some(egui::accesskit::ActionData::NumericValue(123.0)),
        })]);
        assert!(r.changed(), "the focused SetValue action changes the slider");
        assert_eq!(value, 120.0, "the focused SetValue snaps to the step grid");
        let update = full.platform_output.accesskit_update.as_ref().expect("accesskit is on");
        let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::SpinButton).expect("the field node");
        assert_eq!(node.numeric_value(), Some(120.0), "the focused SpinButton publishes the accepted value");
        assert_eq!(node.value(), Some("120"), "the focused SpinButton text shows the accepted value");
    }
}

/// A track drag stays open across another button's release, keeps updating while the
/// initiating button is held, and completes once that button is released.
#[test]
fn another_buttons_release_does_not_complete_the_track_drag() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>| -> (FullOutput, usize, f64, Rect) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut rect = Rect::NOTHING;
        let mut out = ctx.run_ui(input, |ui| {
            let mut local = model;
            let resp = Slider::new(&mut local, 10.0..=400.0, "Zoom", &style).width(200.0).mark(100.0).show(ui);
            rect = resp.rect;
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed, rect)
    };
    let track_value = |out: &FullOutput| -> f64 {
        let update = out.platform_output.accesskit_update.as_ref().expect("accesskit is on");
        let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider).expect("the slider node");
        node.numeric_value().expect("the slider value")
    };
    let (_, _, _, rect) = frame(vec![]);
    let y = rect.center().y;
    let p = pos2(rect.left() + THUMB_RADIUS + 60.0, y);
    frame(vec![Event::PointerMoved(p), pointer(p, true)]);
    for dx in [10.0, 20.0, 30.0] {
        frame(vec![Event::PointerMoved(pos2(p.x + dx, y))]);
    }
    let (full, _, _, _) = frame(vec![]);
    let before_other = track_value(&full);
    let away = pos2(20.0, 90.0);
    let secondary = |pos: Pos2, pressed: bool| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    frame(vec![Event::PointerMoved(away), secondary(away, true)]);
    let (_, commits_after_other, committed_after_other, _) = frame(vec![secondary(away, false)]);
    assert_eq!(commits_after_other, 0, "another button's release must not complete the track drag");
    assert_eq!(committed_after_other, 100.0, "the model stays at its own value: {committed_after_other}");
    for dx in [50.0, 70.0] {
        let (_, commits_moving, _, _) = frame(vec![Event::PointerMoved(pos2(p.x + dx, y))]);
        assert_eq!(commits_moving, 0, "movement after another button's release keeps the track gesture open");
    }
    let (full, _, _, _) = frame(vec![]);
    let after_move = track_value(&full);
    assert!(after_move > before_other, "movement after the other release keeps updating the track: {before_other} -> {after_move}");
    let (_, commits_after_drag, committed_after_drag, _) = frame(vec![pointer(pos2(p.x + 70.0, y), false)]);
    assert_eq!(commits_after_drag, 1, "releasing the initiating button completes the track drag once");
    assert_eq!(committed_after_drag, after_move, "the release applies the value shown before release");
}

/// Escape cancels a track drag, retiring its saved state so a later external update is not
/// overwritten when the initiating button is finally released.
#[test]
fn escape_cancels_a_track_drag_without_late_completion() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let style = SliderStyle::from_visuals(&egui::Visuals::light());
    let mut model = 100.0;
    let mut commits = 0;
    let mut committed = 100.0;
    let mut frame = |events: Vec<Event>, set: Option<f64>| -> (FullOutput, usize, f64, Rect) {
        if let Some(v) = set {
            model = v;
        }
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0))), events, ..Default::default() };
        let mut rect = Rect::NOTHING;
        let mut out = ctx.run_ui(input, |ui| {
            let mut local = model;
            let resp = Slider::new(&mut local, 10.0..=400.0, "Zoom", &style).width(200.0).mark(100.0).show(ui);
            rect = resp.rect;
            if resp.drag_stopped() {
                model = local;
                committed = local;
                commits += 1;
            }
        });
        out.textures_delta.clear();
        (out, commits, committed, rect)
    };
    let (_, _, _, rect) = frame(vec![], None);
    let y = rect.center().y;
    let p = pos2(rect.left() + THUMB_RADIUS + 80.0, y);
    frame(vec![Event::PointerMoved(p), pointer(p, true)], None);
    frame(vec![Event::PointerMoved(pos2(p.x + 30.0, y))], None);
    let (_, commits_escape, committed_escape, _) = frame(vec![key(Key::Escape)], None);
    assert_eq!(commits_escape, 0, "Escape cancels the drag without completion");
    assert_eq!(committed_escape, 100.0, "the model keeps its value on cancellation");
    let (_, commits_after, _, _) = frame(vec![], Some(200.0));
    assert_eq!(commits_after, 0, "no completion is reported while the button is held");
    let (_, commits_release, committed_release, _) = frame(vec![pointer(pos2(p.x + 30.0, y), false)], None);
    assert_eq!(commits_release, 0, "releasing after an Escape-cancelled drag does not complete it");
    assert_eq!(committed_release, 100.0, "the external value is not replaced by the cancelled drag: {committed_release}");
}
