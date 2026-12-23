//! `ControlSkin` changes how dials and faders paint and nothing else: the same input gives the same values and the
//! same accessible value under every skin, a painted skin paints in place of the built-in look, and high contrast
//! always draws the built-in look.

use craft_behavior::{Axis, Mixed};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::style::UiTokens;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use craft_ui::value_drag::{
    AngleDial, ControlSkin, DialDrag, DialFace, DialFill, SkinCx, SkinPainter, Slider, SliderCapLook, SliderFill, SliderHandle, SliderThumb,
    SliderTrack,
};
use egui::{Key, Modifiers, Rect, Ui, Vec2};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// A pan knob as craft-audio's `PanKnob` shows it: relative drag, a sweep, reset at the centre.
fn pan(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("value", 0.0).reset(0.0)).label("Pan").range(-100.0..=100.0).drag(DialDrag::Relative).sweep(135.0).show(ui).into()
}

/// A fader as craft-audio's `Fader` shows it: vertical, a cap thumb, reset at unity.
fn fader(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Slider::new(data.bind("value", 0.0).reset(0.0), -60.0..=12.0).axis(Axis::Y).thumb(SliderThumb::Cap).label("Volume").show(ui).into()
}

fn shown(show: fn(&mut Ui, &mut StoryData) -> StoryOutput, skin: ControlSkin) -> Fixture {
    let mut fixture = Fixture::story(&Story::new("skins", show));
    fixture.root_value(skin);
    fixture.settle();
    fixture
}

fn value(fixture: &Fixture) -> f64 {
    *fixture.data().value("value", f64::NAN)
}

/// What the control reports after each step of one input script: its value and its accessible value text.
fn script(show: fn(&mut Ui, &mut StoryData) -> StoryOutput, label: &str, skin: ControlSkin) -> Vec<(f64, Option<String>)> {
    let mut fixture = shown(show, skin);
    let mut seen = Vec::new();
    let mut note = |fixture: &Fixture| {
        let node = fixture.by_label(label).expect("the control").node;
        seen.push((value(fixture), fixture.tree().value_of(node).map(str::to_owned)));
    };
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    for (key, modifiers) in
        [(Key::ArrowUp, Modifiers::NONE), (Key::ArrowUp, Modifiers::SHIFT), (Key::PageDown, Modifiers::NONE), (Key::ArrowDown, Modifiers::ALT)]
    {
        fixture.key(key, modifiers);
        fixture.idle(2);
        note(&fixture);
    }
    let control = fixture.by_label(label).expect("the control");
    fixture.drag(&control, Vec2::new(0.0, -12.0));
    fixture.idle(2);
    note(&fixture);
    let control = fixture.by_label(label).expect("the control");
    fixture.drag(&control, Vec2::new(0.0, 20.0));
    fixture.idle(2);
    note(&fixture);
    seen
}

/// The shapes a frame of `fixture` paints.
fn painted(fixture: &mut Fixture) -> String {
    format!("{:?}", fixture.frame_shapes())
}

/// The number of steps of [`script`] that are keys; the rest are drags.
const KEY_STEPS: usize = 4;

#[trial]
fn a_skin_changes_how_a_dial_and_a_fader_paint_but_not_what_input_does() {
    for (show, label) in [(pan as fn(&mut Ui, &mut StoryData) -> StoryOutput, "Pan"), (fader, "Volume")] {
        let standard = script(show, label, ControlSkin::Standard);
        assert!(standard.iter().any(|(value, _)| *value != 0.0), "{label}: the script moves the value");
        let console = script(show, label, ControlSkin::console());
        assert_eq!(standard[..KEY_STEPS], console[..KEY_STEPS], "{label}: keys set the same values and accessible values under either skin");
        let (mut plain, mut skinned) = (shown(show, ControlSkin::Standard), shown(show, ControlSkin::console()));
        assert_ne!(painted(&mut plain), painted(&mut skinned), "{label}: the console skin paints differently");
    }
    // The console's knob keeps the dial's geometry, so its drags match too; its fader's longer cap shortens the travel
    // (the cap's centre still follows the pointer), so a skin that keeps the thumb's size is the one whose fader
    // drags match.
    assert_eq!(script(pan, "Pan", ControlSkin::Standard), script(pan, "Pan", ControlSkin::console()), "the knob drags alike");
    assert_eq!(
        script(fader, "Volume", ControlSkin::Standard),
        script(fader, "Volume", ControlSkin::painted(SameSize)),
        "a fader whose skin keeps the thumb's size drags alike"
    );
}

/// A painter that takes over the fader and paints nothing, keeping the built-in thumb's size.
struct SameSize;

impl SkinPainter for SameSize {
    fn name(&self) -> &str {
        "same size"
    }

    fn key(&self) -> u64 {
        2
    }

    fn slider(&self, _: SliderThumb, _: Axis, standard: Vec2, _: &UiTokens) -> Option<Vec2> {
        Some(standard)
    }
}

/// A painter that counts what it is asked to paint, and paints a fader cap twice the built-in length.
struct Counting {
    dials: Arc<AtomicUsize>,
    thumbs: Arc<AtomicUsize>,
    /// The last thumb rect it painted.
    cap: Arc<Mutex<Option<Rect>>>,
}

impl SkinPainter for Counting {
    fn name(&self) -> &str {
        "counting"
    }

    fn key(&self) -> u64 {
        1
    }

    fn dial(&self) -> bool {
        true
    }

    fn paint_dial(&self, _: &SkinCx<'_>, _: &DialFace) {
        self.dials.fetch_add(1, Ordering::Relaxed);
    }

    fn slider(&self, thumb: SliderThumb, _: Axis, standard: Vec2, _: &UiTokens) -> Option<Vec2> {
        (thumb == SliderThumb::Cap).then_some(Vec2::new(standard.x, standard.y * 2.0))
    }

    fn paint_slider_track(&self, _: &SkinCx<'_>, _: &SliderTrack) {}

    fn paint_slider_thumb(&self, _: &SkinCx<'_>, thumb: &SliderHandle) {
        self.thumbs.fetch_add(1, Ordering::Relaxed);
        *self.cap.lock().expect("the cap") = Some(thumb.rect);
    }
}

/// A counting skin and what it records.
struct Counted {
    skin: ControlSkin,
    dials: Arc<AtomicUsize>,
    thumbs: Arc<AtomicUsize>,
    cap: Arc<Mutex<Option<Rect>>>,
}

fn counting() -> Counted {
    let (dials, thumbs, cap) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(None)));
    Counted { skin: ControlSkin::painted(Counting { dials: dials.clone(), thumbs: thumbs.clone(), cap: cap.clone() }), dials, thumbs, cap }
}

#[trial]
fn a_painted_skin_paints_the_controls_it_takes_and_high_contrast_draws_the_built_in_look() {
    let Counted { skin, dials, thumbs, .. } = counting();
    let mut dial = shown(pan, skin.clone());
    let mut slider = shown(fader, skin.clone());
    let _ = (painted(&mut dial), painted(&mut slider));
    assert!(dials.load(Ordering::Relaxed) > 0 && thumbs.load(Ordering::Relaxed) > 0, "the skin paints the dial and the fader's cap");

    dial.theme(Mode::Dark, Contrast::High);
    slider.theme(Mode::Dark, Contrast::High);
    dial.settle();
    slider.settle();
    let (dials_before, thumbs_before) = (dials.load(Ordering::Relaxed), thumbs.load(Ordering::Relaxed));
    let (high_dial, high_slider) = (painted(&mut dial), painted(&mut slider));
    assert_eq!((dials.load(Ordering::Relaxed), thumbs.load(Ordering::Relaxed)), (dials_before, thumbs_before), "high contrast paints no skin");

    let mut plain_dial = shown(pan, ControlSkin::Standard);
    let mut plain_slider = shown(fader, ControlSkin::Standard);
    plain_dial.theme(Mode::Dark, Contrast::High);
    plain_slider.theme(Mode::Dark, Contrast::High);
    plain_dial.settle();
    plain_slider.settle();
    assert_eq!(high_dial, painted(&mut plain_dial), "under high contrast a skinned dial paints as the built-in one");
    assert_eq!(high_slider, painted(&mut plain_slider), "under high contrast a skinned fader paints as the built-in one");
}

/// The thumb a skin paints is the thumb a press grabs: a click near the end of the skin's longer cap, past the end
/// of the built-in one, lands on the thumb and leaves the value, where the built-in look takes it as a press on the
/// track and moves the value.
#[trial]
fn a_skin_that_paints_a_longer_cap_grabs_presses_on_all_of_it() {
    let Counted { skin, cap, .. } = counting();
    let mut skinned = shown(fader, skin);
    let _ = painted(&mut skinned);
    let cap = cap.lock().expect("the cap").expect("the skin painted the cap");
    let near_end = egui::Pos2::new(cap.center().x, cap.max.y - 2.0);
    let click = |fixture: &mut Fixture| {
        fixture.click_at(near_end);
        fixture.idle(2);
        value(fixture)
    };
    assert_eq!(click(&mut skinned), 0.0, "a click on the long cap leaves the value");
    let mut plain = shown(fader, ControlSkin::Standard);
    assert_ne!(click(&mut plain), 0.0, "the same click past the built-in cap moves the value");
}

/// The shapes focus adds to a frame of `show` under `skin`: what Tab paints over the unfocused frame.
fn focus_adds(show: fn(&mut Ui, &mut StoryData) -> StoryOutput, skin: ControlSkin) -> Vec<String> {
    let mut fixture = shown(show, skin);
    let before: Vec<String> = fixture.frame_shapes().iter().map(|shape| format!("{shape:?}")).collect();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    let mut left = before;
    let mut added = Vec::new();
    for shape in fixture.frame_shapes().iter().map(|shape| format!("{shape:?}")) {
        match left.iter().position(|seen| *seen == shape) {
            Some(at) => {
                left.swap_remove(at);
            }
            None => added.push(shape),
        }
    }
    added
}

/// The focus ring is the control's own: focus adds the same ring over a skinned dial or fader as over a built-in one.
#[trial]
fn a_skinned_control_keeps_its_own_focus_ring() {
    for (show, label) in [(pan as fn(&mut Ui, &mut StoryData) -> StoryOutput, "Pan"), (fader, "Volume")] {
        let standard = focus_adds(show, ControlSkin::Standard);
        assert!(!standard.is_empty(), "{label}: focus paints a ring");
        assert_eq!(standard, focus_adds(show, ControlSkin::console()), "{label}: the same ring under the console skin");
    }
}

/// The console skin's theme colours keep its parts apart in both modes: the pointer reads on the knob, the ring stands
/// out from the panel round the knob, the lit arc from the unlit one, and the fader's cap from the panel and from its
/// slot.
#[trial]
fn the_console_skin_s_parts_stand_out_in_both_modes() {
    use craft_theme::{Rgba, contrast_ratio, non_text_contrast_min};
    use craft_ui::testing::style::tokens;
    use craft_ui::value_drag::ConsolePalette;

    let rgba = |color: egui::Color32| Rgba(color.to_array());
    let least = non_text_contrast_min(Contrast::Standard);
    for mode in [Mode::Dark, Mode::Light] {
        let tokens = tokens(mode, Contrast::Standard);
        let palette = ConsolePalette::from_theme(&tokens.color);
        let panel = tokens.color.surface.panel;
        let pairs = [("pointer on the knob", palette.pointer, palette.knob), ("lit arc on the unlit arc", palette.arc_lit, palette.arc)];
        for (what, a, b) in pairs {
            let ratio = contrast_ratio(rgba(a), rgba(b));
            assert!(ratio >= least, "{mode:?}: {what} is {ratio:.2}:1");
        }
        let ring = contrast_ratio(rgba(palette.ring), panel);
        assert!(ring >= least, "{mode:?}: the ring on the panel is {ring:.2}:1");
        // The cap is what a press moves: its dark rim marks it on a light panel, its light face on a dark one.
        let cap = [palette.cap[0], palette.cap[1]].map(|color| contrast_ratio(rgba(color), panel)).into_iter().fold(0.0, f64::max);
        assert!(cap >= least, "{mode:?}: the cap on the panel is {cap:.2}:1");
        let slot = rgba(palette.slot);
        let on_slot = [palette.cap[0], palette.cap[1]].map(|color| contrast_ratio(rgba(color), slot)).into_iter().fold(0.0, f64::max);
        assert!(on_slot >= least, "{mode:?}: the cap on its slot is {on_slot:.2}:1");
    }
}

/// A painter that takes over a cap slider only while the built-in cap is shorter than its own, as a painter that never
/// shrinks a thumb would: it must be asked with the built-in size at paint as at layout, or it paints nothing.
struct NeverShorter {
    thumbs: Arc<AtomicUsize>,
}

/// The cap length [`NeverShorter`] paints: longer than any built-in cap.
const NEVER_SHORTER: f32 = 100.0;

impl SkinPainter for NeverShorter {
    fn name(&self) -> &str {
        "never shorter"
    }

    fn key(&self) -> u64 {
        3
    }

    fn slider(&self, thumb: SliderThumb, _: Axis, standard: Vec2, _: &UiTokens) -> Option<Vec2> {
        (thumb == SliderThumb::Cap && standard.y < NEVER_SHORTER).then_some(Vec2::new(standard.x, NEVER_SHORTER))
    }

    fn paint_slider_track(&self, _: &SkinCx<'_>, _: &SliderTrack) {}

    fn paint_slider_thumb(&self, _: &SkinCx<'_>, _: &SliderHandle) {
        self.thumbs.fetch_add(1, Ordering::Relaxed);
    }
}

#[trial]
fn a_skin_that_takes_a_fader_by_its_built_in_size_paints_the_thumb_it_sized() {
    let thumbs = Arc::new(AtomicUsize::new(0));
    let mut fixture = shown(fader, ControlSkin::painted(NeverShorter { thumbs: Arc::clone(&thumbs) }));
    fixture.idle(2);
    assert!(thumbs.load(Ordering::Relaxed) > 0, "the painter that sized the cap at layout paints it");
}

/// A fader shown on a track too short for the console's cap.
fn short_fader(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let rect = Rect::from_min_size(ui.max_rect().min + Vec2::splat(20.0), Vec2::new(40.0, 36.0));
    Slider::new(data.bind("value", 0.0).reset(0.0), -60.0..=12.0).axis(Axis::Y).thumb(SliderThumb::Cap).label("Volume").show_at(ui, rect).into()
}

#[trial]
fn a_skinned_cap_on_a_short_track_still_leaves_the_fader_room_to_move() {
    for skin in [ControlSkin::Standard, ControlSkin::console()] {
        let mut fixture = shown(short_fader, skin.clone());
        let control = fixture.by_label("Volume").expect("the fader");
        fixture.drag(&control, Vec2::new(0.0, -6.0));
        fixture.idle(2);
        assert!(value(&fixture) > 0.0, "{skin:?}: dragging the cap up raises the value");
    }
}

/// A fader at `value` that is enabled or not.
fn fader_at(ui: &mut Ui, data: &mut StoryData, enabled: bool) -> StoryOutput {
    Slider::new(data.bind("value", -12.0), -60.0..=12.0).axis(Axis::Y).thumb(SliderThumb::Cap).label("Volume").enabled(enabled).show(ui).into()
}

/// The shaded meshes (gradients) a frame paints.
fn shaded(fixture: &mut Fixture) -> usize {
    fixture.frame_shapes().iter().filter(|shape| matches!(shape, egui::Shape::Mesh(_))).count()
}

#[trial]
fn a_disabled_console_fader_draws_its_cap_flat_as_a_disabled_built_in_cap_does() {
    let on = |ui: &mut Ui, data: &mut StoryData| fader_at(ui, data, true);
    let off = |ui: &mut Ui, data: &mut StoryData| fader_at(ui, data, false);
    let (mut enabled, mut disabled) = (shown(on, ControlSkin::console()), shown(off, ControlSkin::console()));
    let (lit, flat) = (shaded(&mut enabled), shaded(&mut disabled));
    assert!(flat < lit, "the disabled cap drops its shading: {flat} shaded shapes against {lit} enabled");
}

/// A painter that takes over dials and records each face it paints.
struct Faces {
    seen: Arc<Mutex<Vec<DialFace>>>,
}

impl SkinPainter for Faces {
    fn name(&self) -> &str {
        "faces"
    }

    fn key(&self) -> u64 {
        4
    }

    fn dial(&self) -> bool {
        true
    }

    fn paint_dial(&self, _: &SkinCx<'_>, dial: &DialFace) {
        self.seen.lock().expect("the faces").push(*dial);
    }
}

/// The last face [`Faces`] painted for a dial shown by `show`.
fn last_face(show: fn(&mut Ui, &mut StoryData) -> StoryOutput) -> DialFace {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut fixture = shown(show, ControlSkin::painted(Faces { seen: Arc::clone(&seen) }));
    fixture.idle(2);
    let last = seen.lock().expect("the faces").last().copied();
    last.expect("the painter painted the dial")
}

fn last_share(show: fn(&mut Ui, &mut StoryData) -> StoryOutput) -> Option<f32> {
    last_face(show).share
}

/// A volume knob near the top of its range, lit from the range's start.
fn volume(ui: &mut Ui, data: &mut StoryData, reversed: bool, scale: u8) -> StoryOutput {
    let dial = AngleDial::new(data.bind("value", 0.9)).label("Volume").range(0.0..=1.0).step(0.1).sweep(135.0);
    dial.fill(DialFill::FromStart).reverse_sweep(reversed).scale(scale).show(ui).into()
}

#[trial]
fn a_painted_face_follows_a_reversed_sweep_from_the_end_its_fill_starts_at() {
    let forward = last_face(|ui, data| volume(ui, data, false, 0));
    let reversed = last_face(|ui, data| volume(ui, data, true, 0));
    for (face, name) in [(forward, "forward"), (reversed, "reversed")] {
        let (share, start, direction) = (face.share.expect("a share"), face.fill_start.expect("a fill"), face.direction.expect("a needle"));
        assert_eq!(share > 0.5, direction.x > 0.0, "{name}: the share lies on the needle's side of the sweep");
        assert!((share - start).abs() > 0.5, "{name}: a value near the top lights most of the sweep");
    }
    assert_ne!(forward.fill_start, reversed.fill_start, "a reversed sweep starts at its other end");
    assert_eq!(last_face(pan).fill_start, None, "a dial that sets no fill reports none");
}

#[trial]
fn a_skinned_dial_keeps_its_scale_round_the_painted_face() {
    let plain = last_face(|ui, data| volume(ui, data, false, 0));
    let scaled = last_face(|ui, data| volume(ui, data, false, 9));
    assert_eq!(scaled.radius, plain.radius, "the face keeps its size inside the scale's ring");
    let shapes = |show: fn(&mut Ui, &mut StoryData) -> StoryOutput| {
        let mut fixture = shown(show, ControlSkin::painted(Faces { seen: Arc::default() }));
        fixture.frame_shapes().len()
    };
    assert!(shapes(|ui, data| volume(ui, data, false, 9)) > shapes(|ui, data| volume(ui, data, false, 0)), "the dial paints the scale's dots");
}

#[trial]
fn a_skin_s_cap_is_the_same_under_a_short_cap_look() {
    let cap = |look: SliderCapLook| {
        let cap = Arc::new(Mutex::new(None));
        let mut fixture = Fixture::story(&Story::new("skins", fader));
        fixture.root_value(look);
        fixture.root_value(ControlSkin::painted(Counting { dials: Arc::default(), thumbs: Arc::default(), cap: Arc::clone(&cap) }));
        fixture.settle();
        let painted: Option<Rect> = *cap.lock().expect("the cap");
        painted.expect("the painter painted the cap")
    };
    assert_eq!(cap(SliderCapLook::Tab), cap(SliderCapLook::ShortRidged), "the skin alone sizes the cap it paints");
}

#[trial]
fn a_painted_face_gets_the_value_s_share_of_the_range_with_or_without_a_sweep_and_none_while_mixed() {
    let plain = |ui: &mut Ui, data: &mut StoryData| -> StoryOutput {
        AngleDial::new(data.bind("value", 90.0)).range(0.0..=360.0).label("Angle").show(ui).into()
    };
    let mixed = |ui: &mut Ui, data: &mut StoryData| -> StoryOutput {
        AngleDial::new(data.bind_mixed("value", Mixed::Mixed)).range(0.0..=360.0).label("Angle").show(ui).into()
    };
    let share = last_share(plain).expect("a dial with a value reports its share without a sweep");
    assert!(share > 0.0 && share < 0.5, "90 of 0 to 360 lies in the first half of the range: {share}");
    assert!(last_share(pan).is_some(), "a dial with a sweep reports its share");
    assert_eq!(last_share(mixed), None, "a mixed dial has no share");
}

#[trial]
fn a_painted_face_gets_the_value_s_share_even_across_the_widest_finite_range() {
    let top = |ui: &mut Ui, data: &mut StoryData| -> StoryOutput {
        AngleDial::new(data.bind("value", f64::MAX)).range(-f64::MAX..=f64::MAX).label("Angle").show(ui).into()
    };
    let middle = |ui: &mut Ui, data: &mut StoryData| -> StoryOutput {
        AngleDial::new(data.bind("value", 0.0)).range(-f64::MAX..=f64::MAX).label("Angle").show(ui).into()
    };
    assert_eq!(last_share(top), Some(1.0), "the end of the range is all of it");
    assert_eq!(last_share(middle), Some(0.5), "zero is the middle of a range symmetric about it");
}

#[trial]
fn a_painted_face_gets_the_value_s_share_even_across_the_narrowest_range() {
    let top = |ui: &mut Ui, data: &mut StoryData| -> StoryOutput {
        let tiny = f64::from_bits(1);
        AngleDial::new(data.bind("value", tiny)).range(0.0..=tiny).label("Angle").show(ui).into()
    };
    assert_eq!(last_share(top), Some(1.0), "the end of the narrowest range is all of it");
}

/// A pan knob bound to a mixed value, enabled or not.
fn mixed_pan(ui: &mut Ui, data: &mut StoryData, enabled: bool) -> StoryOutput {
    AngleDial::new(data.bind_mixed("value", Mixed::Mixed)).label("Pan").range(-100.0..=100.0).sweep(135.0).enabled(enabled).show(ui).into()
}

#[trial]
fn a_disabled_console_dial_draws_its_face_flat_even_while_mixed() {
    let on = |ui: &mut Ui, data: &mut StoryData| mixed_pan(ui, data, true);
    let off = |ui: &mut Ui, data: &mut StoryData| mixed_pan(ui, data, false);
    let (mut enabled, mut disabled) = (shown(on, ControlSkin::console()), shown(off, ControlSkin::console()));
    let (lit, flat) = (shaded(&mut enabled), shaded(&mut disabled));
    assert!(flat < lit, "the disabled face drops its shading: {flat} shaded shapes against {lit} enabled");
}

/// A painter that takes over dials and fader caps and records, for each face or cap it paints, whether it was told a
/// drag is running.
struct Held {
    seen: Arc<Mutex<Vec<bool>>>,
}

impl SkinPainter for Held {
    fn name(&self) -> &str {
        "held"
    }

    fn key(&self) -> u64 {
        5
    }

    fn dial(&self) -> bool {
        true
    }

    fn paint_dial(&self, _: &SkinCx<'_>, dial: &DialFace) {
        self.seen.lock().expect("the states").push(dial.state.held);
    }

    fn slider(&self, thumb: SliderThumb, _: Axis, standard: Vec2, _: &UiTokens) -> Option<Vec2> {
        (thumb == SliderThumb::Cap).then_some(standard)
    }

    fn paint_slider_thumb(&self, _: &SkinCx<'_>, thumb: &SliderHandle) {
        self.seen.lock().expect("the states").push(thumb.state.held);
    }
}

/// What a [`Held`] painter saw on the control labelled `label`: on the last paint while a drag holds still, and on
/// the first paint of the pass `end` ends it in.
fn held_around(show: fn(&mut Ui, &mut StoryData) -> StoryOutput, label: &str, end: fn(&mut Fixture, egui::Pos2)) -> (bool, bool) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut fixture = shown(show, ControlSkin::painted(Held { seen: Arc::clone(&seen) }));
    let from = fixture.by_label(label).expect("the control").rect.center();
    let by = Vec2::new(0.0, -12.0);
    fixture.drag_hold_at(from, by);
    let running = *seen.lock().expect("the states").last().expect("the painter painted the running drag");
    seen.lock().expect("the states").clear();
    end(&mut fixture, from + by);
    let ended = *seen.lock().expect("the states").first().expect("the painter painted the pass the drag ended in");
    (running, ended)
}

#[trial]
fn a_painter_is_told_a_drag_runs_until_the_pass_that_commits_or_cancels_it() {
    let release: fn(&mut Fixture, egui::Pos2) = |fixture, at| {
        fixture.release_at(at);
    };
    let cancel: fn(&mut Fixture, egui::Pos2) = |fixture, at| {
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.release_at(at);
    };
    for (show, label) in [(fader as fn(&mut Ui, &mut StoryData) -> StoryOutput, "Volume"), (pan, "Pan")] {
        for (end, how) in [(release, "released"), (cancel, "cancelled")] {
            let (running, ended) = held_around(show, label, end);
            assert!(running, "{label}: a painter sees the drag held while it runs");
            assert!(!ended, "{label}: the first paint of the pass the drag is {how} in shows it no longer held");
        }
    }
}

#[trial]
fn a_painter_is_not_told_a_wheel_run_is_a_drag() {
    use std::cell::RefCell;
    use std::rc::Rc;
    type Shown = fn(&mut Ui, &mut f64, Rect);
    let fader: Shown = |ui, value, rect| {
        Slider::new(craft_ui::contract::Bind::bound(value), -12.0..=12.0).axis(Axis::Y).thumb(SliderThumb::Cap).label("Volume").show_at(ui, rect);
    };
    let pan: Shown = |ui, value, rect| {
        AngleDial::new(craft_ui::contract::Bind::bound(value))
            .label("Pan")
            .range(-100.0..=100.0)
            .drag(DialDrag::Relative)
            .sweep(135.0)
            .show_at(ui, rect);
    };
    for (show, label, rect) in [
        (fader, "Volume", Rect::from_min_size(egui::Pos2::new(20.0, 20.0), Vec2::new(40.0, 200.0))),
        (pan, "Pan", Rect::from_min_size(egui::Pos2::new(20.0, 20.0), Vec2::new(48.0, 48.0))),
    ] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let value = Rc::new(RefCell::new(0.0));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| show(ui, &mut held.borrow_mut(), rect));
        fixture.root_value(ControlSkin::painted(Held { seen: Arc::clone(&seen) }));
        fixture.motion(craft_behavior::MotionMode::Off).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let at = rect.center();
        seen.lock().expect("the states").clear();
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).frame(vec![craft_ui::testing::pointer::wheel_lines(1.0)]).advance(1.0).settle();
        assert_ne!(*value.borrow(), 0.0, "{label}: the wheel moves the control");
        let seen = seen.lock().expect("the states");
        assert!(!seen.is_empty(), "{label}: the painter painted the wheel's passes");
        assert!(seen.iter().all(|held| !held), "{label}: a wheel run is no drag, so the control is never shown held: {seen:?}");
    }
}

/// What a [`Looks`] painter was handed: whether each dial and thumb takes input, and each track.
#[derive(Default)]
struct Seen {
    enabled: Vec<bool>,
    tracks: Vec<SliderTrack>,
}

/// A painter that takes over dials and every slider and records what it is told.
struct Looks {
    seen: Arc<Mutex<Seen>>,
}

impl SkinPainter for Looks {
    fn name(&self) -> &str {
        "looks"
    }

    fn key(&self) -> u64 {
        6
    }

    fn dial(&self) -> bool {
        true
    }

    fn paint_dial(&self, _: &SkinCx<'_>, dial: &DialFace) {
        self.seen.lock().expect("the looks").enabled.push(dial.state.enabled);
    }

    fn slider(&self, _: SliderThumb, _: Axis, standard: Vec2, _: &UiTokens) -> Option<Vec2> {
        Some(standard)
    }

    fn paint_slider_track(&self, _: &SkinCx<'_>, track: &SliderTrack) {
        self.seen.lock().expect("the looks").tracks.push(*track);
    }

    fn paint_slider_thumb(&self, _: &SkinCx<'_>, thumb: &SliderHandle) {
        self.seen.lock().expect("the looks").enabled.push(thumb.state.enabled);
    }
}

#[trial]
fn a_read_only_control_is_painted_as_taking_no_input_until_read_only_clears() {
    use std::cell::Cell;
    use std::rc::Rc;
    type Shown = fn(&mut Ui, bool);
    let fader: Shown = |ui, read_only| {
        let mut value = -12.0;
        Slider::new(craft_ui::contract::Bind::bound(&mut value), -60.0..=12.0)
            .axis(Axis::Y)
            .thumb(SliderThumb::Cap)
            .label("Volume")
            .read_only(read_only)
            .show(ui);
    };
    let pan: Shown = |ui, read_only| {
        let mut value = 0.0;
        AngleDial::new(craft_ui::contract::Bind::bound(&mut value)).label("Pan").range(-100.0..=100.0).sweep(135.0).read_only(read_only).show(ui);
    };
    for (show, label) in [(fader, "Volume"), (pan, "Pan")] {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let read_only = Rc::new(Cell::new(false));
        let flag = Rc::clone(&read_only);
        let mut fixture = Fixture::new(move |ui| show(ui, flag.get()));
        fixture.root_value(ControlSkin::painted(Looks { seen: Arc::clone(&seen) }));
        let looks = |fixture: &mut Fixture, on: bool| {
            read_only.set(on);
            seen.lock().expect("the looks").enabled.clear();
            fixture.frame(vec![]).settle();
            let looks = seen.lock().expect("the looks").enabled.clone();
            assert!(!looks.is_empty(), "{label}: the painter painted");
            looks
        };
        let editable = looks(&mut fixture, false);
        assert!(editable.iter().all(|enabled| *enabled), "{label}: an editable control is painted as taking input: {editable:?}");
        let held = looks(&mut fixture, true);
        assert!(held.iter().all(|enabled| !enabled), "{label}: read-only, it is painted as taking no input: {held:?}");
        let cleared = looks(&mut fixture, false);
        assert!(cleared.iter().all(|enabled| *enabled), "{label}: clearing read-only brings the editable look back: {cleared:?}");
    }
}

#[trial]
fn a_painted_track_starts_its_fill_at_the_flow_s_start_across_and_at_the_bottom_up() {
    use craft_i18n::Direction;
    let tracks = |axis: Axis, direction: Direction| {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let size = if axis == Axis::X { Vec2::new(200.0, 40.0) } else { Vec2::new(40.0, 200.0) };
        let rect = Rect::from_min_size(egui::Pos2::new(20.0, 20.0), size);
        let mut fixture = Fixture::new(move |ui| {
            let mut value = 50.0;
            Slider::new(craft_ui::contract::Bind::bound(&mut value), 0.0..=100.0).axis(axis).label("Level").show_at(ui, rect);
        });
        fixture.root_value(ControlSkin::painted(Looks { seen: Arc::clone(&seen) }));
        fixture.direction(direction).settle();
        *seen.lock().expect("the looks").tracks.last().expect("the painter painted the track")
    };
    let (ltr, rtl) = (tracks(Axis::X, Direction::Ltr), tracks(Axis::X, Direction::Rtl));
    assert_eq!((ltr.travel, ltr.at), (rtl.travel, rtl.at), "at the midpoint the track and the thumb's centre match in both directions");
    assert!(
        ltr.start.x < ltr.travel.center().x && rtl.start.x > rtl.travel.center().x,
        "the fill starts at the flow's start edge: {:?} then {:?}",
        ltr.start,
        rtl.start
    );
    let (up, up_rtl) = (tracks(Axis::Y, Direction::Ltr), tracks(Axis::Y, Direction::Rtl));
    assert_eq!(up, up_rtl, "a vertical track is the same in either direction");
    assert!(up.start.y > up.travel.center().y, "a vertical fill starts at the bottom: {:?} in {:?}", up.start, up.travel);
}

#[trial]
fn a_painted_track_is_told_whether_its_slider_fills_and_from_where() {
    let track = |fill: SliderFill| {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let mut fixture = Fixture::new(move |ui| {
            let mut value = -12.0;
            Slider::new(craft_ui::contract::Bind::bound(&mut value), -60.0..=12.0)
                .axis(Axis::Y)
                .thumb(SliderThumb::Cap)
                .fill(fill)
                .label("Volume")
                .show(ui);
        });
        fixture.root_value(ControlSkin::painted(Looks { seen: Arc::clone(&seen) }));
        fixture.settle();
        *seen.lock().expect("the looks").tracks.last().expect("the painter painted the track")
    };
    let (start, none, from) = (track(SliderFill::Start), track(SliderFill::None), track(SliderFill::From(0.0)));
    assert!(start.fill && from.fill, "a filling slider tells its painter so");
    assert!(!none.fill, "a slider without a fill tells its painter so");
    assert!(
        from.start.y < start.start.y && from.travel.y_range().contains(from.start.y),
        "a fill from 0 dB starts at 0 dB on the travel, above the bottom: {:?} then {:?} in {:?}",
        start.start,
        from.start,
        from.travel
    );
}

/// A console fader at -12 that fills its track or not.
fn console_fader(ui: &mut Ui, data: &mut StoryData, fill: bool) -> StoryOutput {
    Slider::new(data.bind("value", -12.0), -60.0..=12.0)
        .axis(Axis::Y)
        .thumb(SliderThumb::Cap)
        .fill(if fill { SliderFill::Start } else { SliderFill::None })
        .label("Volume")
        .show(ui)
        .into()
}

/// The rects in `shapes` filled with `color`.
fn filled_with(shapes: &[egui::Shape], color: egui::Color32) -> Vec<Rect> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill == color => Some(rect.rect),
            _ => None,
        })
        .collect()
}

/// The console fader lights its slot only when the slider fills its track, and the lit segment leaves the cap where
/// it was: the same rect, which a press near its end still grabs without moving the value.
#[trial]
fn a_console_fader_lights_its_slot_only_when_it_fills_and_keeps_its_cap() {
    use craft_ui::testing::style::tokens;
    use craft_ui::value_drag::{ConsolePalette, ConsoleSkin};

    let mut palette = ConsolePalette::from_theme(&tokens(Mode::Dark, Contrast::Standard).color);
    // Colours nothing else in the frame paints, so the lit segment and the cap's rim are found by colour.
    palette.arc_lit = egui::Color32::from_rgb(1, 254, 3);
    palette.cap[0] = egui::Color32::from_rgb(253, 2, 251);
    let skin = ControlSkin::painted(ConsoleSkin::with_palette(palette));
    let filled: fn(&mut Ui, &mut StoryData) -> StoryOutput = |ui, data| console_fader(ui, data, true);
    let unfilled: fn(&mut Ui, &mut StoryData) -> StoryOutput = |ui, data| console_fader(ui, data, false);
    let look = |show| {
        let mut fixture = shown(show, skin.clone());
        let shapes = fixture.frame_shapes();
        let (lit, caps) = (filled_with(&shapes, palette.arc_lit), filled_with(&shapes, palette.cap[0]));
        let cap = *caps.first().expect("the cap's rim");
        // A press near the cap's far end, past the built-in cap, lands on the cap and leaves the value.
        fixture.click_at(egui::Pos2::new(cap.center().x, cap.max.y - 2.0));
        fixture.idle(2);
        (lit, cap, value(&fixture))
    };
    let (lit_on, cap_on, after_on) = look(filled);
    let (lit_off, cap_off, after_off) = look(unfilled);
    assert!(lit_off.is_empty(), "a fader without a fill lights no segment: {lit_off:?}");
    assert!(lit_on.iter().any(|lit| lit.height() > 0.0), "a filling fader lights a segment of its slot: {lit_on:?}");
    assert_eq!(cap_on, cap_off, "the fill leaves the cap's rect, its hit area, where it was");
    assert_eq!((after_on, after_off), (-12.0, -12.0), "a press near the cap's end grabs it with or without the fill");
}
