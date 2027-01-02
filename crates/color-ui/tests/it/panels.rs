//! The colour panels through the fixture: the Color panel, the Swatches panel, the Color Guide and the swatch
//! palette and table.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed, Selection};
use craft_color_ui::harmony::{GuideOptions, Harmony, Variation};
use craft_color_ui::palette::{SwatchColor, SwatchEntry, SwatchGroup, SwatchKind, SwatchNote, read_swatches};
use craft_color_ui::ui::{
    ColorPanel, ColorPanelLayout, ColorPanelMode, ColorPanelRamp, ColorPanelShown, ColorPanelState, HarmonyCommand, HarmonyMenu, HarmonyPanel,
    HarmonyPanelState, HarmonyPicked, HarmonyWheel, PaletteCell, PanelTarget, PickedColor, PlainColor, SwatchEdit, SwatchKey, SwatchLibrary,
    SwatchPalette, SwatchesCommand, SwatchesMenu, SwatchesPanel, SwatchesState, SwatchesWords, Well, swatch_rows,
};
use craft_host::target::Os;
use craft_theme::{ColorModel as _, FloatRgbModel, HsbModel, ModelValues, RgbModel, Srgba};
use craft_ui::buttons::Button;
use craft_ui::choice::{SwatchSpacing, SwatchTable};
use craft_ui::contract::Role;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::PanelRow;
use craft_ui::runtime::commands::{CommandRef, CommandState};
use craft_ui::runtime::env::{Direction, Label, Scale};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{self, moved};
use craft_ui::testing::{Fixture, Room, Target, trial};
use egui::{Key, Modifiers, Vec2};

const RED: Srgba = Srgba::rgb(1.0, 0.0, 0.0);
const BLUE: Srgba = Srgba::rgb(0.0, 0.0, 1.0);

/// The rooms the panels are shown in.
const COLOR_ROOM: Vec2 = Vec2::new(320.0, 600.0);
const PALETTE_WIDE: Vec2 = Vec2::new(600.0, 300.0);

type Edits = Rc<RefCell<Vec<(PanelTarget, EditEvent<PickedColor>)>>>;

/// The Color panel on a state and two colours the test can change, collecting what it reports.
struct PanelRig {
    fixture: Fixture,
    state: Rc<RefCell<ColorPanelState>>,
    colors: Rc<Cell<[Srgba; 2]>>,
    edits: Edits,
}

impl PanelRig {
    fn new(mode: ColorPanelMode) -> Self {
        Self::in_room(mode, COLOR_ROOM)
    }

    fn in_room(mode: ColorPanelMode, room: Vec2) -> Self {
        Self::with_state(ColorPanelState { mode, ..Default::default() }, room, true, false)
    }

    /// The panel in `mode` on a foreground of `start` that takes each value the panel reports, as a host does.
    fn applying(mode: ColorPanelMode, start: Srgba) -> Self {
        let mut rig = Self::with_state(ColorPanelState { mode, ..Default::default() }, COLOR_ROOM, true, true);
        rig.set_colors([start, BLUE]);
        rig
    }

    /// The panel from `start`, with the RGB units cells where `units` is set, and the foreground taking each value the
    /// panel reports where `apply` is set.
    fn with_state(start: ColorPanelState, room: Vec2, units: bool, apply: bool) -> Self {
        Self::with_model(start, room, units, apply, None)
    }

    /// As [`PanelRig::with_state`], with `working` as the host's working-RGB model where it is set.
    fn with_model(start: ColorPanelState, room: Vec2, units: bool, apply: bool, working: Option<FloatRgbModel>) -> Self {
        let state = Rc::new(RefCell::new(start));
        let colors = Rc::new(Cell::new([RED, BLUE]));
        type Shared = (Edits, Rc<RefCell<Vec<ColorRequest>>>, Rc<RefCell<Vec<PanelTarget>>>);
        let (edits, opened, added): Shared = Default::default();
        let (s, c, e, o, a) = (state.clone(), colors.clone(), edits.clone(), opened, added);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = *s.borrow();
            let panel = ColorPanel::new(Bind::bound(&mut current), c.get()).rgb_units_cell(units);
            let shown = match &working {
                Some(model) => panel.working_rgb(model).show(ui),
                None => panel.show(ui),
            };
            *s.borrow_mut() = current;
            let taken = shown.edits.iter().rev().find_map(|(target, edit)| edit.value().filter(|_| *target == PanelTarget::Foreground));
            if let Some(picked) = taken.filter(|_| apply) {
                c.set([picked.color, c.get()[1]]);
            }
            e.borrow_mut().extend(shown.edits);
            o.borrow_mut().extend(shown.pick_color);
            a.borrow_mut().extend(shown.add_to_swatches);
        });
        fixture.room(room);
        fixture.settle();
        PanelRig { fixture, state, colors, edits }
    }

    fn set_colors(&mut self, colors: [Srgba; 2]) {
        self.colors.set(colors);
        self.fixture.settle();
    }
}

/// A saturated colour dragged to the cube's bottom right (black) keeps the remembered hue and saturation: the knob stays
/// in the corner and the strip keeps its hue.
#[trial]
fn dragging_to_the_bottom_right_keeps_the_knob_there() {
    let mut rig = PanelRig::new(ColorPanelMode::HueCube);
    rig.set_colors([Srgba::rgb(0.2, 0.4, 0.6), BLUE]);
    let area = rig.fixture.by_label("Saturation and brightness").expect("the area");
    rig.fixture.drag(&area, area.rect.size());
    let picked = rig.edits.borrow().iter().rev().find_map(|(_, e)| e.value().map(|v| v.color)).expect("a picked colour");
    assert_eq!(picked.to_rgba(), Srgba::rgb(0.0, 0.0, 0.0).to_rgba(), "the corner is black");

    rig.set_colors([picked, BLUE]);
    let area = rig.fixture.focused().expect("the dragged area keeps the focus");
    let value = rig.fixture.tree().value(area).expect("the area reports its value");
    assert!(value.contains("Saturation 100") && value.contains("Brightness 0"), "the knob stays at the corner: {value}");
}

/// The cubes fill the panel's room as Photoshop's field fills its dock group: the field takes the height the readout
/// leaves and the width the wells and the strip leave, so in a short, narrow group the strip and the readout stay in
/// view, and a taller group gives a taller field. The readout is one line in a 280 pt group and folds its R, G and B
/// fields under the hex field in a narrower one, never cut at the edge.
#[trial]
fn the_cubes_take_the_room_the_readout_and_the_strip_leave() {
    let mut heights = Vec::new();
    for room in [Vec2::new(280.0, 110.0), Vec2::new(280.0, 400.0)] {
        for (mode, name, strip) in
            [(ColorPanelMode::HueCube, "Saturation and brightness", "Hue"), (ColorPanelMode::BrightnessCube, "Hue and saturation", "Brightness")]
        {
            let rig = PanelRig::in_room(mode, room);
            let area = rig.fixture.by_label(name).expect("the field");
            let strip = rig.fixture.by_label(strip).expect("the strip");
            let readout = rig.fixture.by_label("Blue").expect("the readout's last field");
            let case = format!("{mode:?} in {room:?}");
            assert!(
                area.rect.right() <= strip.rect.left(),
                "{case}: the strip beside the field ({:?}, {:?}, readout {:?})",
                area.rect,
                strip.rect,
                readout.rect
            );
            assert!(strip.rect.right() <= room.x + 0.5, "{case}: the strip in view ({:?})", strip.rect);
            assert!(
                room.x - strip.rect.right() < 24.0,
                "{case}: the field takes the width the wells and the strip leave ({:?}, {:?})",
                area.rect,
                strip.rect
            );
            assert!(area.rect.bottom() <= readout.rect.top(), "{case}: the readout under the field");
            assert!(readout.rect.bottom() <= room.y + 0.5, "{case}: the readout in view ({:?})", readout.rect);
            assert!((area.rect.height() - strip.rect.height()).abs() < 1.0, "{case}: the strip as tall as the field");
            let hex = rig.fixture.by_label("Hex color").expect("the hex field");
            assert!(readout.rect.right() <= room.x + 0.5, "{case}: the readout fits the width ({:?})", readout.rect);
            assert!(hex.rect.y_range().contains(readout.rect.center().y), "{case}: the readout on one line ({:?}, {:?})", hex.rect, readout.rect);
            heights.push(area.rect.height());
        }
    }
    assert!(heights[2] > heights[0] + 200.0 && heights[3] > heights[1] + 200.0, "the field grows with the room: {heights:?}");
    let narrow = Vec2::new(170.0, 400.0);
    let rig = PanelRig::in_room(ColorPanelMode::HueCube, narrow);
    let hex = rig.fixture.by_label("Hex color").expect("the hex field");
    let blue = rig.fixture.by_label("Blue").expect("the readout's last field");
    assert!(blue.rect.top() >= hex.rect.bottom(), "the readout folds in {narrow:?} ({:?}, {:?})", hex.rect, blue.rect);
    assert!(blue.rect.right() <= narrow.x + 0.5, "the folded readout fits the width ({:?})", blue.rect);
}

/// The slider modes show each channel on one line: its slider and its number field side by side, every slider starting
/// at one x past the channels' letters. The rows come first and stay in view in a short group; the ramp under them
/// takes the room they leave. In a group shorter than the rows and the band the body scrolls.
#[trial]
fn the_slider_modes_show_a_channel_on_one_line() {
    let (rgb, cmyk, hsb) = ((ColorPanelMode::RgbSliders, 3), (ColorPanelMode::CmykSliders, 4), (ColorPanelMode::HsbSliders, 3));
    // A Pro Color group's default height holds three rows and a band of the ramp.
    let short = Vec2::new(280.0, 96.0);
    for (room, (mode, channels)) in [(COLOR_ROOM, rgb), (COLOR_ROOM, cmyk), (COLOR_ROOM, hsb), (short, rgb), (short, hsb)] {
        let case = format!("{mode:?} in {room:?}");
        let rig = PanelRig::in_room(mode, room);
        let sliders = rig.fixture.by_role(Role::SLIDER);
        let fields = rig.fixture.by_role(Role::SPIN_BUTTON);
        assert_eq!((sliders.len(), fields.len()), (channels, channels), "{case}");
        for (slider, field) in sliders.iter().zip(&fields) {
            let line = slider.rect.y_range();
            assert!(
                line.contains(field.rect.center().y) && slider.rect.right() <= field.rect.left(),
                "{case}: {slider:?} then {field:?} on one line"
            );
            assert!((slider.rect.left() - sliders[0].rect.left()).abs() < 0.5, "{case}: the sliders start at one x ({slider:?}, {:?})", sliders[0]);
            assert!((slider.rect.right() - sliders[0].rect.right()).abs() < 0.5, "{case}: the sliders end at one x ({slider:?}, {:?})", sliders[0]);
            assert!(field.rect.bottom() <= room.y + 0.5, "{case}: every row in view ({field:?})");
        }
        let last = fields.iter().map(|field| field.rect.bottom()).fold(0.0, f32::max);
        let ramp = rig.fixture.by_label("Color Ramp").expect("the ramp").rect;
        assert!(ramp.top() >= last && ramp.height() > 0.0, "{case}: the ramp under the rows ({last}, {ramp:?})");
        assert!(ramp.bottom() <= room.y + 0.5, "{case}: the ramp in view ({ramp:?})");
        if room == COLOR_ROOM {
            assert!(ramp.bottom() > room.y - 40.0, "{case}: the ramp takes the room the rows leave ({ramp:?})");
        }
    }
    // Four rows and the band do not fit the short group: the body scrolls, and the K row comes into view.
    let mut rig = PanelRig::in_room(ColorPanelMode::CmykSliders, short);
    let k = |rig: &PanelRig| rig.fixture.by_role(Role::SPIN_BUTTON).last().expect("the K field").rect;
    assert!(k(&rig).bottom() > short.y + 0.5, "CMYK in {short:?}: the K row starts below the view ({:?})", k(&rig));
    rig.fixture.frame(vec![moved(egui::pos2(short.x / 2.0, short.y / 2.0))]);
    rig.fixture.frame(vec![craft_ui::testing::pointer::wheel(-200.0)]).settle();
    assert!(k(&rig).bottom() <= short.y + 0.5 && k(&rig).top() >= 0.0, "CMYK in {short:?}: the K row scrolls into view ({:?})", k(&rig));
}

/// A step of one channel leaves the others as they were: the fields round what they show, the edit does not.
#[trial]
fn a_channel_step_keeps_the_other_channels_unrounded() {
    let start = Srgba::rgb(0.2, 0.5, 0.7);
    let mut rig = PanelRig::new(ColorPanelMode::HsbSliders);
    rig.set_colors([start, BLUE]);
    let hue = rig.fixture.by_role(Role::SLIDER).into_iter().next().expect("the hue slider");
    rig.fixture.access(AccessActionKind::Focus, &hue).settle();
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let edits = rig.edits.borrow();
    let edited = edits.iter().rev().find_map(|(_, edit)| edit.value()).expect("the step's edit").color;
    let [before, after] = [start, edited].map(|color| HsbModel.from_srgb(color).values);
    assert_ne!(before[0], after[0], "the hue moved");
    for channel in [1, 2] {
        assert!((before[channel] - after[channel]).abs() < 0.01, "channel {channel} kept ({before:?}, {after:?})");
    }
}

/// Slider `n` of the panel: the channel rows come first.
fn slider(rig: &PanelRig, n: usize) -> Target {
    rig.fixture.by_role(Role::SLIDER).into_iter().nth(n).expect("the channel slider")
}

/// The model values of the last committed gesture: before and after.
fn committed(rig: &PanelRig) -> (Vec<f32>, Vec<f32>) {
    let edits = rig.edits.borrow();
    edits
        .iter()
        .rev()
        .find_map(|(_, edit)| match edit {
            EditEvent::Commit { before: Mixed::Same(before), after, .. } => Some((before.model?.values.to_vec(), after.model?.values.to_vec())),
            _ => None,
        })
        .expect("a committed drag")
}

/// The model values of the last edit.
fn last_values(rig: &PanelRig) -> Vec<f32> {
    let edits = rig.edits.borrow();
    edits
        .iter()
        .rev()
        .find_map(|(_, edit)| match edit {
            EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } => value.model,
            _ => None,
        })
        .expect("an edit")
        .values
        .to_vec()
}

/// Whether the first `channels` of `values` keep the proportions of `anchor` to channel `channel`, and a channel at
/// zero moved as far as it.
fn in_proportion(anchor: &[f32], values: &[f32], channel: usize, channels: usize) -> bool {
    let (anchor, values) = (&anchor[..channels], &values[..channels]);
    let scale = 1.0 + anchor.iter().chain(values).fold(0.0f32, |a, b| a.max(b.abs()));
    let moved = values[channel] - anchor[channel];
    anchor.iter().zip(values).all(|(a, v)| {
        if *a == 0.0 { (v - moved.max(0.0)).abs() <= scale * 0.01 } else { (v * anchor[channel] - a * values[channel]).abs() <= scale * 0.01 }
    })
}

/// A CMYK slider dragged with Shift held moves the other inks with it, in proportion.
#[trial]
fn a_shift_drag_moves_the_other_inks_in_proportion() {
    let mut rig = PanelRig::new(ColorPanelMode::CmykSliders);
    rig.set_colors([Srgba::rgb(0.3, 0.5, 0.6), BLUE]);
    let cyan = slider(&rig, 0);
    rig.fixture.hold(Modifiers::SHIFT).drag(&cyan, Vec2::new(-30.0, 0.0)).settle();
    let (before, after) = committed(&rig);
    assert!(after[0] < before[0], "the cyan fell ({before:?}, {after:?})");
    assert!((1..4).any(|ink| before[ink] > 0.0 && after[ink] < before[ink]), "another ink fell with it ({before:?}, {after:?})");
    assert!(in_proportion(&before, &after, 0, 4), "the inks kept their proportions ({before:?}, {after:?})");
}

/// With the host applying each update, a CMYK Shift drag keeps every step in proportion to the colour it began on,
/// not to the last step's colour, and the commit lands where the last step was.
#[trial]
fn an_applied_shift_drag_keeps_each_step_in_proportion() {
    let mut rig = PanelRig::applying(ColorPanelMode::CmykSliders, Srgba::rgb(0.3, 0.5, 0.6));
    let from = slider(&rig, 0).center();
    rig.fixture.hold(Modifiers::SHIFT).drag_hold_at(from, Vec2::new(-10.0, 0.0));
    let mut steps = vec![last_values(&rig)];
    for step in 2..=4 {
        rig.fixture.frame(vec![moved(from + Vec2::new(-10.0 * step as f32, 0.0))]);
        steps.push(last_values(&rig));
    }
    let last = last_values(&rig);
    rig.fixture.release_at(from + Vec2::new(-40.0, 0.0)).settle();
    let (before, after) = committed(&rig);
    assert!(after[0] < before[0], "the cyan fell ({before:?}, {after:?})");
    for values in &steps {
        assert!(in_proportion(&before, values, 0, 4), "each step kept the proportions ({before:?}, {values:?})");
    }
    assert!(after.iter().zip(&last).all(|(a, l)| (a - l).abs() < 0.01), "the commit is the last step ({after:?}, {last:?})");
}

/// Dragged with Command held to zero and back, an RGB slider brings the other channels back in proportion: they
/// scale from where they stood when the modifier went down, not from the zero they passed through.
#[trial]
fn a_command_drag_through_zero_keeps_the_proportions() {
    let mut rig = PanelRig::applying(ColorPanelMode::RgbSliders, Srgba::rgb(0.6, 0.3, 0.0));
    let red = slider(&rig, 0);
    let from = red.center();
    rig.fixture.hold(Modifiers::COMMAND).drag_hold_at(from, Vec2::new(-400.0, 0.0));
    let floor = last_values(&rig);
    assert!(floor[..3].iter().all(|v| *v == 0.0), "at zero red, every channel is at zero ({floor:?})");
    rig.fixture.frame(vec![moved(from + Vec2::new(-20.0, 0.0))]);
    rig.fixture.release_at(from + Vec2::new(-20.0, 0.0)).settle();
    let (before, after) = committed(&rig);
    assert!(after[0] > 0.0 && after[1] > 0.0, "red and green came back ({after:?})");
    assert!(in_proportion(&before, &after, 0, 3), "green and blue kept their proportion to red ({before:?}, {after:?})");
}

/// A Web Color drag with Command held, through zero and back to where it began, gives back the starting colour, even
/// when a channel it moved with it was off the web levels.
#[trial]
fn a_web_color_drag_back_to_its_start_keeps_an_off_level_channel() {
    let mut rig = PanelRig::applying(ColorPanelMode::WebColorSliders, Srgba::rgb(0.6, 200.0 / 255.0, 0.0));
    let red = slider(&rig, 0);
    let from = red.center();
    rig.fixture.hold(Modifiers::COMMAND).drag_hold_at(from, Vec2::new(-400.0, 0.0));
    rig.fixture.frame(vec![moved(from)]);
    rig.fixture.release_at(from).settle();
    let (before, after) = committed(&rig);
    assert_eq!(after, before, "red is back where it began, and so is green ({before:?}, {after:?})");
}

/// The same with a Float32 working RGB model, whose channels the slider reads back at f32 precision: green, off the
/// web levels, is back where it began.
#[trial]
fn a_web_color_drag_back_to_its_start_keeps_an_off_level_channel_of_a_float_model() {
    let state = ColorPanelState { mode: ColorPanelMode::WebColorSliders, ..Default::default() };
    let mut rig = PanelRig::with_model(state, COLOR_ROOM, true, true, Some(FloatRgbModel::bounded()));
    let start = Srgba::rgb(0.6, 200.0 / 255.0, 0.0);
    rig.set_colors([start, BLUE]);
    let red = slider(&rig, 0);
    let from = red.center();
    rig.fixture.hold(Modifiers::COMMAND).drag_hold_at(from, Vec2::new(-400.0, 0.0));
    rig.fixture.frame(vec![moved(from)]);
    rig.fixture.release_at(from).settle();
    let moved_to = rig.edits.borrow().iter().filter_map(|(_, e)| e.value().map(|v| v.color)).collect::<Vec<_>>();
    assert!(moved_to.iter().any(|c| c.r < start.r), "the drag moved red away first ({moved_to:?})");
    let end = rig.colors.get()[0];
    assert_eq!(end, start, "red is back where it began, and so is green");
}

/// Dragged up with Shift held, an RGB slider lifts a channel at zero by as much as it moved, and scales the others.
#[trial]
fn a_shift_drag_lifts_a_channel_at_zero_by_the_same_amount() {
    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    rig.set_colors([Srgba::rgb(0.4, 0.2, 0.0), BLUE]);
    let red = slider(&rig, 0);
    rig.fixture.hold(Modifiers::SHIFT).drag(&red, Vec2::new(30.0, 0.0)).settle();
    let (before, after) = committed(&rig);
    assert!(after[0] > before[0] && after[1] > before[1] && after[2] > 0.0, "every channel rose ({before:?}, {after:?})");
    assert!(in_proportion(&before, &after, 0, 3), "green in proportion, blue by red's rise ({before:?}, {after:?})");
}

/// Shift pressed in the middle of a drag moves the other channels from the colour at that moment.
#[trial]
fn a_shift_pressed_mid_drag_anchors_on_the_colour_then() {
    let start = Srgba::rgb(0.6, 0.4, 0.2);
    let mut rig = PanelRig::applying(ColorPanelMode::RgbSliders, start);
    let red = slider(&rig, 0);
    let from = red.center();
    rig.fixture.drag_hold_at(from, Vec2::new(-15.0, 0.0));
    let anchor = last_values(&rig);
    let rgb = RgbModel.from_srgb(start).values;
    assert!((anchor[1] - rgb[1]).abs() < 0.5 && (anchor[2] - rgb[2]).abs() < 0.5, "a plain drag moves red alone ({anchor:?})");
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![moved(from + Vec2::new(-40.0, 0.0))]);
    rig.fixture.release_at(from + Vec2::new(-40.0, 0.0)).settle();
    let (_, after) = committed(&rig);
    assert!(after[1] < anchor[1] && after[2] < anchor[2], "green and blue fell with red ({anchor:?}, {after:?})");
    assert!(in_proportion(&anchor, &after, 0, 3), "in proportion to the colour when Shift went down ({anchor:?}, {after:?})");
}

/// Shift let go in the middle of a drag leaves the other channels where they were and moves the dragged one alone; the
/// commit's before is the colour the drag started on, so undo goes back to it.
#[trial]
fn a_shift_let_go_mid_drag_moves_the_channel_alone_and_undoes_to_the_start() {
    let start = Srgba::rgb(0.6, 0.4, 0.2);
    let mut rig = PanelRig::applying(ColorPanelMode::RgbSliders, start);
    let red = slider(&rig, 0);
    let from = red.center();
    rig.fixture.hold(Modifiers::SHIFT).drag_hold_at(from, Vec2::new(-30.0, 0.0));
    let scaled = last_values(&rig);
    rig.fixture.hold(Modifiers::NONE).frame(vec![moved(from + Vec2::new(-10.0, 0.0))]);
    rig.fixture.release_at(from + Vec2::new(-10.0, 0.0)).settle();
    let (before, after) = committed(&rig);
    let rgb = RgbModel.from_srgb(start).values;
    assert!(scaled[1] < rgb[1], "Shift moved green with red ({rgb:?}, {scaled:?})");
    assert!(after[0] > scaled[0], "red moved back on its own ({scaled:?}, {after:?})");
    assert!((after[1] - scaled[1]).abs() < 0.5 && (after[2] - scaled[2]).abs() < 0.5, "green and blue stayed ({scaled:?}, {after:?})");
    assert!(before[..3].iter().zip(&rgb[..3]).all(|(b, s)| (b - s).abs() < 0.5), "undo goes back to the start ({rgb:?}, {before:?})");
}

/// Without the modifier, and in HSB even with it, a dragged slider moves its own channel alone.
#[trial]
fn a_drag_moves_one_channel_without_the_modifier_or_in_hsb() {
    for (mode, held) in [(ColorPanelMode::RgbSliders, Modifiers::NONE), (ColorPanelMode::HsbSliders, Modifiers::SHIFT)] {
        let mut rig = PanelRig::new(mode);
        rig.set_colors([Srgba::rgb(0.6, 0.4, 0.2), BLUE]);
        let first = slider(&rig, 0);
        rig.fixture.hold(held).drag(&first, Vec2::new(-30.0, 0.0)).settle();
        let (before, after) = committed(&rig);
        assert_ne!(before[0], after[0], "{mode:?}: the dragged channel moved");
        for channel in [1, 2] {
            assert!((before[channel] - after[channel]).abs() < 0.01, "{mode:?}: channel {channel} kept ({before:?}, {after:?})");
        }
    }
}

/// Only a pointer drag moves the channels together: a Shift key step on the slider, or a value typed into the
/// field with Shift held, changes its own channel alone.
#[trial]
fn a_shift_key_step_or_typed_value_moves_one_channel() {
    let start = Srgba::rgb(0.6, 0.4, 0.2);
    let kept = |rig: &PanelRig, what: &str| {
        let edits = rig.edits.borrow();
        let edited = edits.iter().rev().find_map(|(_, edit)| edit.value()).expect("the edit").color;
        let [before, after] = [start, edited].map(|color| RgbModel.from_srgb(color).values);
        assert_ne!(before[0], after[0], "{what}: red moved");
        for channel in [1, 2] {
            assert!((before[channel] - after[channel]).abs() < 0.01, "{what}: channel {channel} kept ({before:?}, {after:?})");
        }
    };

    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    rig.set_colors([start, BLUE]);
    let red = slider(&rig, 0);
    rig.fixture.access(AccessActionKind::Focus, &red).settle();
    rig.fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    kept(&rig, "a Shift key step");

    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    rig.set_colors([start, BLUE]);
    let field = rig.fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the red field");
    rig.fixture.access(AccessActionKind::Focus, &field).settle();
    rig.fixture.hold(Modifiers::SHIFT).key(Key::A, Modifiers::COMMAND).type_text("200").key(Key::Enter, Modifiers::NONE).settle();
    kept(&rig, "a value typed with Shift held");

    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    rig.set_colors([start, BLUE]);
    let red = slider(&rig, 0);
    rig.fixture.access(AccessActionKind::Focus, &red).settle();
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![moved(red.center())]);
    // The fixture's held modifiers reach button events only, so the wheel event carries Shift itself.
    let shift_wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -40.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::SHIFT,
        source: egui::MouseWheelSource::Wheel,
    };
    rig.fixture.frame(vec![shift_wheel]).settle();
    kept(&rig, "a wheel turn with Shift held");
}

/// A quick Shift drag, released in the pass that carries its only move, still moves the other channels with it.
#[trial]
fn a_quick_shift_drag_released_with_its_move_moves_the_channels_together() {
    let start = Srgba::rgb(0.6, 0.4, 0.2);
    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    rig.set_colors([start, BLUE]);
    let from = slider(&rig, 0).center();
    let to = from + Vec2::new(-30.0, 0.0);
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![moved(from)]);
    rig.fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
    rig.fixture.frame(vec![moved(to), craft_ui::testing::pointer::release(to)]).settle();
    let (before, after) = committed(&rig);
    assert!(after[0] < before[0] && after[1] < before[1] && after[2] < before[2], "every channel fell with red ({before:?}, {after:?})");
    assert!(in_proportion(&before, &after, 0, 3), "in proportion to the start ({before:?}, {after:?})");
}

/// A Shift drag the host's colour change cancels reports no before: the document moved, so there is nothing to undo to.
#[trial]
fn a_shift_drag_cancelled_by_the_host_reports_no_before() {
    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    rig.set_colors([Srgba::rgb(0.6, 0.4, 0.2), BLUE]);
    let red = slider(&rig, 0);
    rig.fixture.hold(Modifiers::SHIFT).drag_hold_at(red.center(), Vec2::new(-30.0, 0.0));
    rig.set_colors([Srgba::rgb(0.1, 0.8, 0.3), BLUE]);
    let edits = rig.edits.borrow();
    let cancel = edits.iter().rev().find_map(|(_, edit)| match edit {
        EditEvent::Cancel { reason, before, .. } => Some((reason.document_moved(), before.is_some())),
        _ => None,
    });
    assert_eq!(cancel, Some((true, false)), "the host change cancels the drag with no before");
}

/// A point in the units cell right of `field`, on its line.
fn right_of(field: &craft_ui::testing::Target) -> egui::Pos2 {
    egui::pos2(field.rect.right() + 6.0, field.rect.center().y)
}

/// The number fields' values, top to bottom, and the end of the first one's range.
fn field_values(fixture: &Fixture) -> (Vec<f64>, f64) {
    let tree = fixture.tree();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let numbers: Vec<_> = fields.iter().map(|field| tree.numeric_of(field.node).expect("a field's value and range")).collect();
    let values = numbers.iter().map(|number| number.value.expect("a field's value")).collect();
    (values, *numbers[0].range.end())
}

/// A double click right of the R, G or B field switches all three rows between 0 to 255 and percent, and the next one
/// switches them back. The colour does not change.
#[trial]
fn a_double_click_right_of_an_rgb_field_switches_the_rgb_units() {
    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    rig.set_colors([Srgba::rgb(1.0, 0.5, 0.0), BLUE]);
    let (bytes, end) = field_values(&rig.fixture);
    assert!(!rig.state.borrow().rgb_percent && end > 100.0, "the rows start at 0 to 255 ({bytes:?}, to {end})");

    let fields = rig.fixture.by_role(Role::SPIN_BUTTON);
    let at = right_of(&fields[0]);
    let _ = craft_ui::runtime::frame::take_output(rig.fixture.ctx());
    rig.fixture.click_at(at).click_at(at).settle();
    assert!(rig.state.borrow().rgb_percent, "a double click right of R switches to percent");
    assert!(announced(&rig.fixture, "Red units: Percent"), "the switch announces the new units");
    let (percents, end) = field_values(&rig.fixture);
    assert_eq!(end, 100.0, "the fields count to 100 %");
    for (percent, byte) in percents.iter().zip(&bytes) {
        assert!((percent - byte / 2.55).abs() < 0.51, "every row shows its percent ({percents:?}, {bytes:?})");
    }

    rig.fixture.advance(1.0);
    let fields = rig.fixture.by_role(Role::SPIN_BUTTON);
    let at = right_of(&fields[2]);
    rig.fixture.click_at(at).click_at(at).settle();
    assert!(!rig.state.borrow().rgb_percent, "a double click right of B switches back");
    assert!(announced(&rig.fixture, "Blue units: 0 to 255"), "the switch back announces the range");
    assert_eq!(field_values(&rig.fixture).0, bytes, "the rows count 0 to 255 again");
    assert!(rig.edits.borrow().is_empty(), "switching the units changes no colour: {:?}", rig.edits.borrow());
}

/// The name of the focused node.
fn focused_name(fixture: &Fixture) -> Option<String> {
    let tree = fixture.tree();
    tree.name_of(craft_ui::testing::access::focused_key(tree)).map(str::to_owned)
}

/// Whether `text` was announced since the last call, which takes the announcements.
fn announced(fixture: &Fixture, text: &str) -> bool {
    let said = craft_ui::runtime::frame::take_output(fixture.ctx()).announcements;
    said.iter().any(|said| said.trim_end_matches('\u{200b}') == text)
}

/// The accessible value of the units cell named `name`.
fn units_value(fixture: &Fixture, name: &str) -> Option<String> {
    let cell = fixture.by_label(name)?;
    fixture.tree().value_of(cell.node).map(str::to_owned)
}

/// The units cell after an RGB field is the next stop after the field: a button named after its row whose value is
/// the units the rows count in. Enter and Space switch the units as the double click does, and so does an
/// assistive-technology click.
#[trial]
fn the_rgb_units_cell_switches_from_the_keyboard_and_assistive_technology() {
    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    let cell = rig.fixture.by_label("Red units").expect("the Red row's units cell has a node");
    assert!(rig.fixture.by_role(Role::BUTTON).iter().any(|button| button.node == cell.node), "the units cell is a button");
    assert_eq!(units_value(&rig.fixture, "Red units").as_deref(), Some("0 to 255"), "its value is the units the row counts in");

    let field = rig.fixture.by_role(Role::SPIN_BUTTON).remove(0);
    rig.fixture.click(&field).settle();
    rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused_name(&rig.fixture).as_deref(), Some("Red units"), "Tab from the Red field reaches its units cell");
    let (cell_id, _) = rig.fixture.focused_stop().expect("the focused stop");
    for action in [Declared::Focus, Declared::Click] {
        assert!(rig.fixture.tree().declares(cell_id, action), "the units cell's node offers {action:?}");
    }
    rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(rig.state.borrow().rgb_percent, "Enter on the units cell switches to percent");
    for name in ["Red units", "Blue units"] {
        assert_eq!(units_value(&rig.fixture, name).as_deref(), Some("Percent"), "{name} reads the new units");
    }
    assert_eq!(focused_name(&rig.fixture).as_deref(), Some("Red units"), "the cell keeps the focus");
    rig.fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(!rig.state.borrow().rgb_percent, "Space switches back");
    assert_eq!(units_value(&rig.fixture, "Green units").as_deref(), Some("0 to 255"), "every cell reads the range again");
    let said = craft_ui::runtime::frame::take_output(rig.fixture.ctx()).announcements;
    assert!(!said.iter().any(|text| text.contains("units:")), "the focused cell's own value is read, not announced: {said:?}");

    let green = rig.fixture.by_label("Green units").expect("the Green row's units cell");
    rig.fixture.access(AccessActionKind::Click, &green).settle();
    assert!(rig.state.borrow().rgb_percent, "an assistive-technology click switches the units");
    assert_eq!(focused_name(&rig.fixture).as_deref(), Some("Green units"), "the clicked cell takes the focus");
    assert_eq!(units_value(&rig.fixture, "Green units").as_deref(), Some("Percent"), "and reads the new units");
    let blue = rig.fixture.by_label("Blue units").expect("the Blue row's units cell");
    rig.fixture.access(AccessActionKind::Focus, &blue).settle();
    assert_eq!(focused_name(&rig.fixture).as_deref(), Some("Blue units"), "assistive technology can focus the cell");
    assert!(rig.edits.borrow().is_empty(), "switching the units changes no colour: {:?}", rig.edits.borrow());
}

/// A single click right of an RGB field, and a double click on the field itself, leave the units as they are.
#[trial]
fn only_a_double_click_on_the_units_cell_switches_the_rgb_units() {
    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    let fields = rig.fixture.by_role(Role::SPIN_BUTTON);
    rig.fixture.click_at(right_of(&fields[1])).settle();
    assert!(!rig.state.borrow().rgb_percent, "a single click right of G switches nothing");
    rig.fixture.advance(1.0);
    let field = rig.fixture.by_role(Role::SPIN_BUTTON).remove(1);
    rig.fixture.click(&field).click(&field).settle();
    assert!(!rig.state.borrow().rgb_percent, "a double click on the G field switches nothing");
}

/// A click at the right edge of an RGB field followed at once by a click on the units cell beside it is not a double
/// click on the cell, though the two presses are close enough to count as one, nor are two clicks on the cell with a
/// click on the field between them.
#[trial]
fn a_click_on_the_field_then_one_on_the_units_cell_switches_nothing() {
    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    let field = rig.fixture.by_role(Role::SPIN_BUTTON).remove(0);
    let (edge, cell) = (egui::pos2(field.rect.right() - 0.4, field.rect.center().y), egui::pos2(field.rect.right() + 2.4, field.rect.center().y));
    rig.fixture.click_at(cell).click_at(cell).settle();
    assert!(rig.state.borrow().rgb_percent, "a double click at {cell:?} is on the units cell");
    rig.fixture.advance(1.0);
    rig.fixture.click_at(edge).click_at(cell).settle();
    assert!(rig.state.borrow().rgb_percent, "a click on the field's edge and one on the cell switch nothing");
    rig.fixture.advance(1.0);
    rig.fixture.click_at(cell).click_at(edge).click_at(cell).settle();
    assert!(rig.state.borrow().rgb_percent, "two clicks on the cell with one on the field between them switch nothing");
}

/// Two clicks on the units cell with a click on the field between them switch nothing when the field click is too far
/// from the first to continue its click run, and the second cell click is close enough to the field click to count as
/// its second click.
#[trial]
fn a_field_click_that_starts_a_new_run_between_two_units_cell_clicks_switches_nothing() {
    let mut rig = PanelRig::new(ColorPanelMode::RgbSliders);
    let field = rig.fixture.by_role(Role::SPIN_BUTTON).remove(0);
    let (top, bottom) = (field.rect.top() + 1.0, field.rect.bottom() - 1.0);
    let (first, edge, second) =
        (egui::pos2(field.rect.right() + 2.4, top), egui::pos2(field.rect.right() - 0.4, bottom), egui::pos2(field.rect.right() + 2.4, bottom));
    rig.fixture.click_at(second).click_at(second).settle();
    assert!(rig.state.borrow().rgb_percent, "a double click at {second:?} is on the units cell");
    rig.fixture.advance(1.0);
    rig.fixture.click_at(first).click_at(edge).click_at(second).settle();
    assert!(rig.state.borrow().rgb_percent, "a field click that starts a new run between two cell clicks switches nothing");
}

/// Rows of other modes have no units cell, nor do the RGB rows of a panel whose host did not ask for them, and Web
/// Color keeps 0 to 255 while the RGB rows show percent.
#[trial]
fn rows_other_than_rgb_keep_their_units() {
    let rgb = ColorPanelState { mode: ColorPanelMode::RgbSliders, ..Default::default() };
    let mut rigs = vec![("RGB without units cells".to_owned(), PanelRig::with_state(rgb, COLOR_ROOM, false, false))];
    for mode in [ColorPanelMode::CmykSliders, ColorPanelMode::HsbSliders, ColorPanelMode::WebColorSliders] {
        rigs.push((format!("{mode:?}"), PanelRig::new(mode)));
    }
    for (case, mut rig) in rigs {
        let fields = rig.fixture.by_role(Role::SPIN_BUTTON);
        let at = right_of(&fields[0]);
        rig.fixture.click_at(at).click_at(at).settle();
        assert!(!rig.state.borrow().rgb_percent, "{case}: a double click right of a field switches nothing");
        let cells: Vec<_> =
            rig.fixture.by_role(Role::BUTTON).into_iter().filter_map(|b| rig.fixture.tree().name_of(b.node).map(str::to_owned)).collect();
        assert!(!cells.iter().any(|name| name.ends_with(" units")), "{case}: no units cell is a button: {cells:?}");
    }
    let start = ColorPanelState { mode: ColorPanelMode::WebColorSliders, rgb_percent: true, ..Default::default() };
    let rig = PanelRig::with_state(start, COLOR_ROOM, true, false);
    let (_, end) = field_values(&rig.fixture);
    assert!(end > 100.0, "Web Color counts 0 to 255 while the RGB rows show percent (to {end})");
}

/// The FillStroke layout's RGB rows switch their units the same way, and not while a mixed selection disables them.
#[trial]
fn a_disabled_fill_stroke_rgb_row_does_not_switch_its_units() {
    let state = Rc::new(RefCell::new(ColorPanelState::default()));
    let edited = Rc::new(Cell::new(Some(PickedColor::rgb(RED))));
    let (s, e) = (state.clone(), edited.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = *s.borrow();
        let _ = ColorPanel::new(Bind::bound(&mut current), [RED, BLUE])
            .layout(ColorPanelLayout::FillStroke)
            .shown(ColorPanelShown::Mode(ColorPanelMode::RgbSliders))
            .rgb_units_cell(true)
            .edited(e.get())
            .show(ui);
        *s.borrow_mut() = current;
    });
    fixture.room(COLOR_ROOM).settle();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    let at = right_of(&fields[0]);
    fixture.click_at(at).click_at(at).settle();
    assert!(state.borrow().rgb_percent, "a double click right of R switches the FillStroke rows to percent");

    edited.set(None);
    fixture.settle().advance(1.0);
    fixture.click_at(at).click_at(at).settle();
    assert!(state.borrow().rgb_percent, "with the rows disabled a double click switches nothing");
    let cell = fixture.by_label("Red units").expect("the disabled row's units cell");
    fixture.access(AccessActionKind::Click, &cell).settle();
    assert!(state.borrow().rgb_percent, "with the rows disabled an assistive-technology click switches nothing");
}

/// The panel's number fields and hex fields as a host that gives `edited` with a well of `well` shows them.
struct ShownFields {
    /// The number fields' values.
    numbers: Vec<Option<f64>>,
    /// The hex fields' text, in capitals.
    hex: Vec<String>,
    /// How many of those fields are disabled.
    disabled: usize,
    /// Whether the out-of-gamut chip shows.
    gamut_chip: bool,
}

fn shown_fields(layout: ColorPanelLayout, mode: ColorPanelMode, well: Srgba, edited: Option<PickedColor>) -> ShownFields {
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState { mode, ..Default::default() };
        let _ = ColorPanel::new(Bind::bound(&mut state), [well, BLUE]).layout(layout).shown(ColorPanelShown::Mode(mode)).edited(edited).show(ui);
    });
    fixture.room(COLOR_ROOM).settle();
    let tree = fixture.tree();
    let (spins, texts) = (fixture.by_role(Role::SPIN_BUTTON), fixture.by_role(Role::TEXT_INPUT));
    ShownFields {
        numbers: spins.iter().filter_map(|field| tree.numeric_of(field.node)).map(|number| number.value).collect(),
        hex: texts.iter().filter_map(|field| tree.value_of(field.node)).map(str::to_ascii_uppercase).collect(),
        disabled: spins.iter().chain(&texts).filter(|field| tree.is_disabled_key(field.node)).count(),
        gamut_chip: fixture.by_label("Out of gamut for printing: click for the nearest printable color").is_some(),
    }
}

/// A host's `edited(None)` (a mixed selection, None or a pattern) leaves the rows, the hex field and the readout
/// without a value and disabled, and shows no out-of-gamut chip, in both layouts, rather than showing the well the
/// host passed (the first object's colour). With the colour given, the same fields show it and take edits. The well is
/// a printable-out teal, so the chip shows for it.
#[trial]
fn a_mixed_color_shows_no_value_in_the_rows_the_hex_field_or_the_readout() {
    let well = Srgba::from_hex("#12D994").expect("a colour");
    let cases = [
        (ColorPanelLayout::FillStroke, ColorPanelMode::RgbSliders, true),
        (ColorPanelLayout::ForegroundBackground, ColorPanelMode::RgbSliders, false),
        (ColorPanelLayout::ForegroundBackground, ColorPanelMode::HueCube, true),
    ];
    for (layout, mode, has_hex) in cases {
        let given = shown_fields(layout, mode, well, Some(PickedColor::rgb(well)));
        let numbers = &given.numbers;
        assert!(numbers.contains(&Some(18.0)) && numbers.contains(&Some(217.0)), "{mode:?}: the colour's R and G show: {numbers:?}");
        assert_eq!(given.hex.iter().any(|text| text.contains("12D994")), has_hex, "{mode:?}: the hex shows the colour: {:?}", given.hex);
        assert_eq!(given.disabled, 0, "{mode:?}: the fields take edits");
        assert!(given.gamut_chip, "{mode:?}: the colour's out-of-gamut chip shows");
        let mixed = shown_fields(layout, mode, well, None);
        let numbers = &mixed.numbers;
        assert!(!numbers.is_empty() && numbers.iter().all(Option::is_none), "{mode:?}: no number shows for a mixed colour: {numbers:?}");
        assert!(mixed.hex.iter().all(|text| !text.contains("12D994")), "{mode:?}: the hex is not the well's: {:?}", mixed.hex);
        assert_eq!(mixed.disabled, mixed.numbers.len() + mixed.hex.len(), "{mode:?}: every field is disabled");
        assert!(!mixed.gamut_chip, "{mode:?}: no chip for a mixed colour");
    }
}

/// A Color panel whose host supplies authoritative native CMYK components.
fn native_cmyk_panel(picked: PickedColor) -> (Fixture, Rc<RefCell<PickedColor>>, Edits) {
    native_panel_in(picked, ColorPanelLayout::FillStroke, ColorPanelMode::CmykSliders)
}

/// A Color panel in `layout` and `mode` whose host supplies authoritative native CMYK components.
fn native_panel_in(picked: PickedColor, layout: ColorPanelLayout, mode: ColorPanelMode) -> (Fixture, Rc<RefCell<PickedColor>>, Edits) {
    let host = Rc::new(RefCell::new(picked));
    let edits: Edits = Default::default();
    let (color, output) = (host.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let picked = *color.borrow();
        let mut state = ColorPanelState { mode, ..Default::default() };
        let shown = ColorPanel::new(Bind::bound(&mut state), [picked.color; 2])
            .layout(layout)
            .edited(Some(picked))
            .shown(ColorPanelShown::Mode(mode))
            .show(ui);
        for (_, event) in &shown.edits {
            if let Some(picked) = event.landed() {
                *color.borrow_mut() = *picked;
            }
        }
        output.borrow_mut().extend(shown.edits);
    });
    fixture.room(COLOR_ROOM).settle();
    (fixture, host, edits)
}

fn step_cyan(fixture: &mut Fixture) {
    let cyan = fixture.by_role(Role::SLIDER).into_iter().next().expect("the Cyan slider");
    fixture.access(AccessActionKind::Focus, &cyan).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
}

fn last_native_pick(edits: &Edits) -> PickedColor {
    edits.borrow().iter().rev().find_map(|(_, event)| event.value().copied()).expect("the channel edit")
}

/// A host may render its native CMYK through a different working-space transform. Editing one ink still keeps
/// the other explicit components, rather than deriving them from the rendered RGB.
#[trial]
fn a_channel_edit_keeps_native_host_components_with_a_different_transform() {
    let native = craft_theme::ModelValues::new("cmyk", &[12.345, 45.678, 78.912, 23.456]);
    let picked = PickedColor::in_model(Srgba::rgb(0.2, 0.4, 0.6), native);
    let (mut fixture, _, edits) = native_cmyk_panel(picked);
    step_cyan(&mut fixture);
    let after = last_native_pick(&edits).model.expect("native component values");
    assert!(after.values[0] > native.values[0], "Cyan changed");
    assert_eq!(&after.values[1..4], &native.values[1..4], "the other native inks stay exact");
}

/// Fresh host components win over remembered components even when both still give the same display pixel.
#[trial]
fn fresh_host_components_replace_the_panels_remembered_components() {
    let model = craft_color_ui::CmykModel::new(craft_cms::convert::CmykConverter::coated().clone());
    let native = craft_theme::ModelValues::new("cmyk", &[12.345, 45.678, 78.912, 23.456]);
    let picked = PickedColor::in_model(model.to_srgb(&native.values), native);
    let (mut fixture, host, edits) = native_cmyk_panel(picked);
    step_cyan(&mut fixture);
    let kept = last_native_pick(&edits);
    let mut fresh = kept.model.expect("remembered native values");
    fresh.values[1] += 0.001;
    assert!(model.to_srgb(&fresh.values).same_rgb8(kept.color), "the host update keeps the display pixel");
    *host.borrow_mut() = PickedColor::in_model(kept.color, fresh);
    fixture.settle();
    step_cyan(&mut fixture);
    let after = last_native_pick(&edits).model.expect("the next channel edit");
    assert!(after.values[0] > fresh.values[0], "Cyan changed again");
    assert_eq!(&after.values[1..4], &fresh.values[1..4], "fresh host inks replace the older cache");
}

/// Cancel restores both the native inks and the host's display colour, even after the host applies live updates.
#[trial]
fn a_canceled_native_channel_drag_restores_the_hosts_original_color() {
    let native = craft_theme::ModelValues::new("cmyk", &[12.345, 45.678, 78.912, 23.456]);
    let picked = PickedColor::in_model(Srgba::new(0.2, 0.4, 0.6, 0.7), native);
    let (mut fixture, host, edits) = native_cmyk_panel(picked);
    let cyan = fixture.by_role(Role::SLIDER).into_iter().next().expect("the Cyan slider");
    fixture.drag_hold_at(cyan.center(), Vec2::new(25.0, 0.0)).settle();
    assert_ne!(*host.borrow(), picked, "the host applies the live channel preview");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let canceled = edits
        .borrow()
        .iter()
        .rev()
        .find_map(|(_, event)| match event {
            EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } => Some(*before),
            _ => None,
        })
        .expect("the channel drag cancels");
    assert_eq!(canceled, picked, "Cancel carries the host's exact opening colour and model");
    assert_eq!(*host.borrow(), picked, "the host restores the complete opening colour");
    fixture.release_at(cyan.center() + Vec2::new(25.0, 0.0)).settle();
    assert_eq!(*host.borrow(), picked, "release after Cancel cannot reapply the preview");
}

/// The color the last finished edit reports it started from: the `before` of its Commit or Set.
fn last_before(edits: &Edits) -> PickedColor {
    edits
        .borrow()
        .iter()
        .rev()
        .find_map(|(_, event)| match event {
            EditEvent::Commit { before: Mixed::Same(before), .. } | EditEvent::Set { before: Mixed::Same(before), .. } => Some(*before),
            _ => None,
        })
        .expect("a finished edit")
}

/// A ramp drag starts from the host's complete color: Cancel restores the native inks and Undo of a committed drag
/// returns to them, even after the host applies the drag's live updates.
#[trial]
fn a_ramp_drag_restores_and_undoes_to_the_hosts_native_color() {
    let native = ModelValues::new("cmyk", &[12.345, 45.678, 78.912, 23.456]);
    let picked = PickedColor::in_model(Srgba::new(0.2, 0.4, 0.6, 0.7), native);
    let (mut fixture, host, edits) = native_cmyk_panel(picked);
    let ramp = fixture.by_label("Color Ramp").expect("the ramp");
    let from = ramp.rect.left_center() + Vec2::new(10.0, 0.0);
    fixture.drag_hold_at(from, Vec2::new(60.0, 0.0)).settle();
    assert_ne!(*host.borrow(), picked, "the host applies the live ramp preview");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let canceled = edits
        .borrow()
        .iter()
        .rev()
        .find_map(|(_, event)| match event {
            EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } => Some(*before),
            _ => None,
        })
        .expect("the ramp drag cancels");
    assert_eq!(canceled, picked, "Cancel carries the host's exact opening color and model");
    assert_eq!(*host.borrow(), picked, "the host restores the complete opening color");
    fixture.release_at(from + Vec2::new(60.0, 0.0)).settle();
    fixture.drag_at(from, Vec2::new(60.0, 0.0)).settle();
    assert_ne!(*host.borrow(), picked, "the ramp drag lands a new color");
    assert_eq!(last_before(&edits), picked, "the committed drag undoes to the host's color and model");
}

/// Without an `edited` color, a canceled ramp drag restores the well's color from before the drag, after the host
/// applies the drag's live updates to its wells.
#[trial]
fn a_canceled_ramp_drag_restores_the_wells_color() {
    let start = Srgba::new(0.2, 0.4, 0.6, 0.7);
    let wells = Rc::new(Cell::new([start, BLUE]));
    let edits: Edits = Default::default();
    let (colors, output) = (wells.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState { mode: ColorPanelMode::CmykSliders, ..Default::default() };
        let shown = ColorPanel::new(Bind::bound(&mut state), colors.get()).show(ui);
        for (target, event) in &shown.edits {
            if let Some(picked) = event.landed() {
                let mut now = colors.get();
                now[usize::from(*target == PanelTarget::Background)] = picked.color;
                colors.set(now);
            }
        }
        output.borrow_mut().extend(shown.edits);
    });
    fixture.room(COLOR_ROOM).settle();
    let ramp = fixture.by_label("Color Ramp").expect("the ramp");
    let from = ramp.rect.left_center() + Vec2::new(10.0, 0.0);
    fixture.drag_hold_at(from, Vec2::new(60.0, 0.0)).settle();
    assert_ne!(wells.get()[0], start, "the host applies the live ramp preview");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let canceled = edits.borrow().iter().rev().find_map(|(_, event)| match event {
        EditEvent::Cancel { before, .. } => Some(*before),
        _ => None,
    });
    assert_eq!(canceled, Some(Some(Mixed::Same(PickedColor { color: start, model: None }))), "Cancel carries the well's color");
    assert_eq!(wells.get(), [start, BLUE], "the host restores the well's color");
}

/// A hex entry, in the cubes' readout and in the FillStroke layout's hex field, undoes to the host's complete color,
/// its native inks included.
#[trial]
fn a_hex_entry_undoes_to_the_hosts_native_color() {
    let native = ModelValues::new("cmyk", &[12.345, 45.678, 78.912, 23.456]);
    let picked = PickedColor::in_model(Srgba::new(0.2, 0.4, 0.6, 0.7), native);
    for (layout, mode) in
        [(ColorPanelLayout::ForegroundBackground, ColorPanelMode::HueCube), (ColorPanelLayout::FillStroke, ColorPanelMode::CmykSliders)]
    {
        let (mut fixture, host, edits) = native_panel_in(picked, layout, mode);
        let hex = fixture.by_label("Hex color").expect("the hex field");
        fixture.click(&hex);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text("996633");
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.settle();
        assert_ne!(*host.borrow(), picked, "{layout:?}: the hex entry lands a new color");
        assert_eq!(last_before(&edits), picked, "{layout:?}: the hex entry undoes to the host's color and model");
    }
}

/// A click on the FillStroke layout's White well undoes to the host's complete color, its native inks included.
#[trial]
fn a_white_well_pick_undoes_to_the_hosts_native_color() {
    let native = ModelValues::new("cmyk", &[12.345, 45.678, 78.912, 23.456]);
    let picked = PickedColor::in_model(Srgba::new(0.2, 0.4, 0.6, 0.7), native);
    let (mut fixture, host, edits) = native_cmyk_panel(picked);
    let white = fixture.by_label("White").expect("the White well");
    fixture.click(&white).settle();
    assert_ne!(*host.borrow(), picked, "the White well lands white");
    assert_eq!(last_before(&edits), picked, "the White well's pick undoes to the host's color and model");
}

/// Whether `shapes` hold a line across the middle of `well`, as the No Color face's diagonal runs.
fn has_no_color_diagonal(shapes: &[egui::Shape], well: egui::Rect) -> bool {
    shapes.iter().any(|shape| match shape {
        egui::Shape::Path(path) if path.points.len() == 2 => {
            let line = egui::Rect::from_points(&path.points);
            line.center().distance(well.center()) < 0.5 && line.width() > well.width() * 0.5 && line.height() > well.height() * 0.5
        }
        _ => false,
    })
}

/// The FillStroke layout's None well shows the No Color face, the diagonal across the well, and reads "None" rather
/// than a transparent color's hex, in both themes. A click sets the edited color to none, and Alt the other color.
#[trial]
fn the_none_well_shows_no_color_and_sets_none() {
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&pressed);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState { mode: ColorPanelMode::RgbSliders, ..Default::default() };
        let out = ColorPanel::new(Bind::bound(&mut state), [RED, BLUE]).layout(ColorPanelLayout::FillStroke).show(ui);
        seen.borrow_mut().extend(out.none);
    });
    for theme in ["craft.pro", "craft.adwaita"] {
        fixture.theme_id(craft_theme::ThemeId::parse(theme).expect("a theme id")).room(COLOR_ROOM).settle();
        let well = fixture.by_label("None").unwrap_or_else(|| panic!("{theme}: the None well"));
        assert_eq!(fixture.tree().value_of(well.node), Some("None"), "{theme}: the None well reads as no color");
        assert!(has_no_color_diagonal(&flat(fixture.frame_shapes()), well.rect), "{theme}: the None well shows the No Color diagonal");
    }
    let well = fixture.by_label("None").expect("the None well");
    fixture.click(&well).settle();
    fixture.hold(Modifiers::ALT);
    fixture.click(&well);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(*pressed.borrow(), [PanelTarget::Foreground, PanelTarget::Background], "a click sets the edited color to none, Alt the other");
}

/// A None swatch in the Swatches panel shows the No Color face, the diagonal across its thumbnail, and its name
/// says it holds no color whatever the swatch is called.
#[trial]
fn a_none_swatch_shows_no_color() {
    use craft_color_ui::palette::SwatchPaint;
    let groups = vec![SwatchGroup {
        name: "Basics".to_owned(),
        entries: vec![SwatchEntry::new("Red".to_owned(), SwatchColor::Rgb([1.0, 0.0, 0.0])), SwatchEntry::with_paint("Knockout", SwatchPaint::None)],
    }];
    let mut state = SwatchesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED).show(ui);
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();
    let swatch = fixture.by_label("Knockout, No Color").expect("the None swatch, named with its value");
    let shapes = flat(fixture.frame_shapes());
    assert!(has_no_color_diagonal(&shapes, swatch.rect), "the None swatch shows the No Color diagonal");
    let red = fixture.by_label("Red, #ff0000").expect("the Red swatch");
    assert!(!has_no_color_diagonal(&shapes, red.rect), "a color swatch has no diagonal");
}

/// A click on the out-of-gamut chip undoes to the host's complete color, its native inks included.
#[trial]
fn a_gamut_chip_pick_undoes_to_the_hosts_native_color() {
    let native = ModelValues::new("cmyk", &[12.345, 45.678, 78.912, 23.456]);
    let picked = PickedColor::in_model(Srgba::rgb(0.0, 0.0, 1.0), native);
    let (mut fixture, host, edits) = native_cmyk_panel(picked);
    let chip = fixture.by_label("Out of gamut for printing: click for the nearest printable color").expect("the out-of-gamut chip");
    fixture.click(&chip).settle();
    assert_ne!(*host.borrow(), picked, "the chip lands the nearest printable color");
    assert_eq!(last_before(&edits), picked, "the chip's pick undoes to the host's color and model");
}

/// The RGB Spectrum ramp picks the full-strength hue on its middle row, as the reference application shows it; only
/// the CMYK Spectrum maps it into the CMYK gamut (photocraft#24952).
#[trial]
fn the_rgb_spectrum_ramp_is_not_clipped_to_the_cmyk_gamut() {
    let pick = |ramp: ColorPanelRamp| {
        let mut rig = PanelRig::with_state(ColorPanelState { mode: ColorPanelMode::RgbSliders, ramp, ..Default::default() }, COLOR_ROOM, true, false);
        let bar = rig.fixture.by_label("Color Ramp").expect("the ramp").rect;
        // A blue on the middle row, well inside the bar and clear of the end boxes.
        rig.fixture.click_at(egui::pos2(bar.left() + bar.width() * 0.6, bar.center().y)).settle();
        rig.edits.borrow().iter().rev().find_map(|(_, e)| e.value().map(|v| v.color)).expect("a picked colour")
    };
    let (rgb, cmyk) = (pick(ColorPanelRamp::RgbSpectrum), pick(ColorPanelRamp::CmykSpectrum));
    let (high, low) = (rgb.r.max(rgb.g).max(rgb.b), rgb.r.min(rgb.g).min(rgb.b));
    assert!(high > 0.95 && low < 0.05, "the RGB Spectrum picks a full-strength hue: {rgb:?}");
    assert!(rgb.b > rgb.r, "the pick is a blue: {rgb:?}");
    assert!((cmyk.r - rgb.r).abs() + (cmyk.g - rgb.g).abs() + (cmyk.b - rgb.b).abs() > 0.1, "the CMYK Spectrum stays in the CMYK gamut: {cmyk:?}");
}

/// The rect of the FillStroke spectrum in Web Color for a foreground of `color`.
fn spectrum_rect(color: Srgba) -> egui::Rect {
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState { mode: ColorPanelMode::WebColorSliders, ..Default::default() };
        let _ = ColorPanel::new(Bind::bound(&mut state), [color, BLUE]).layout(ColorPanelLayout::FillStroke).show(ui);
    });
    fixture.room(COLOR_ROOM).settle();
    for tip in ["Out of gamut for printing: click for the nearest printable color", "Not a web color: click for the nearest web color"] {
        assert_eq!(fixture.by_label(tip).is_some(), color != Srgba::rgb(0.0, 0.0, 0.0), "{tip} for {color:?}");
    }
    fixture.by_label("Color Ramp").expect("the spectrum").rect
}

/// After a click on the background well's uncovered corner makes it the edited one, which well is drawn in front and
/// which one takes a click where the two overlap.
fn front_well_after_activating_the_background(layout: ColorPanelLayout) -> (bool, bool, Well) {
    let state = Rc::new(RefCell::new(ColorPanelState::default()));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&state), Rc::clone(&clicks));
    let mut fixture = Fixture::new(move |ui| {
        let mut current = *held.borrow();
        let output = ColorPanel::new(Bind::bound(&mut current), [RED, BLUE]).layout(layout).show(ui);
        if let Some(well) = output.pair.as_ref().and_then(|pair| pair.clicked) {
            seen.borrow_mut().push(well);
        }
        *held.borrow_mut() = current;
    });
    fixture.room(COLOR_ROOM).settle();
    let fore = fixture.by_label("Foreground color").expect("the foreground well").rect;
    let back = fixture.by_label("Background color").expect("the background well").rect;
    let corner = back.min + back.size() * 0.9;
    assert!(!fore.contains(corner), "the corner clicked {corner:?} is outside the foreground well {fore:?}");
    fixture.click_at(corner);
    fixture.settle();
    assert_eq!(clicks.borrow().as_slice(), &[Well::Secondary], "the corner click reports the background well in {layout:?}");
    let activated = state.borrow().background;

    let fill = |color: Srgba| egui::Color32::from_rgb((color.r * 255.0) as u8, (color.g * 255.0) as u8, (color.b * 255.0) as u8);
    let last_fill = |shapes: &[egui::Shape], well: egui::Rect, color: Srgba| {
        shapes
            .iter()
            .rposition(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == fill(color) && well.expand(0.5).contains_rect(rect.rect)))
    };
    let shapes = flat(fixture.frame_shapes());
    let (fore_at, back_at) = (last_fill(&shapes, fore, RED), last_fill(&shapes, back, BLUE));
    assert!(fore_at.is_some() && back_at.is_some(), "both wells are filled: {fore_at:?} {back_at:?}");
    let back_in_front = back_at > fore_at;

    let overlap = fore.intersect(back);
    assert!(overlap.is_positive(), "the wells overlap: {fore:?} {back:?}");
    clicks.borrow_mut().clear();
    fixture.click_at(overlap.center());
    fixture.settle();
    let clicks = clicks.borrow();
    assert_eq!(clicks.len(), 1, "the overlap click reports exactly one well in {layout:?}: {clicks:?}");
    let hit = clicks[0];
    assert_eq!(state.borrow().background, hit == Well::Secondary, "the overlap click edits the reported well in {layout:?}");
    (activated, back_in_front, hit)
}

/// A click on the FillStroke layout's second well brings it to the front, drawn over the first well and taking the
/// pointer where they overlap; the ForegroundBackground layout keeps its framed chips with the foreground in front.
#[trial]
fn a_fill_stroke_panel_draws_the_edited_well_in_front() {
    let (activated, back_in_front, hit) = front_well_after_activating_the_background(ColorPanelLayout::FillStroke);
    assert!(activated, "the click on the second well edits it");
    assert!(back_in_front, "the edited second well is drawn over the first well");
    assert_eq!(hit, Well::Secondary, "the edited second well takes a click where the wells overlap");

    let (activated, back_in_front, hit) = front_well_after_activating_the_background(ColorPanelLayout::ForegroundBackground);
    assert!(activated, "the click on the background chip edits it");
    assert!(!back_in_front, "the foreground chip stays in front");
    assert_eq!(hit, Well::Primary, "the foreground chip takes a click where the chips overlap");
}

/// Every shape of the frame, groups opened.
fn flat(shapes: Vec<egui::Shape>) -> Vec<egui::Shape> {
    shapes.into_iter().flat_map(|shape| if let egui::Shape::Vec(inner) = shape { flat(inner) } else { vec![shape] }).collect()
}

/// The warnings of the FillStroke layout keep their room: the spectrum is where it was whether the colour has no
/// warning (black) or both (a printable-out, non-web teal), so a drag across white and black does not move it.
#[trial]
fn a_fill_stroke_panels_warnings_keep_their_room_so_the_spectrum_holds_still() {
    let (clean, warned) = (spectrum_rect(Srgba::rgb(0.0, 0.0, 0.0)), spectrum_rect(Srgba::rgb(0.07, 0.85, 0.58)));
    assert_eq!(clean, warned, "the spectrum with no warning and with both");
}

/// The spectrum of the FillStroke layout grows with its panel up to a limit, and in a panel taller than that the Recent
/// Colors stay next to it, with the empty room under them.
#[trial]
fn a_fill_stroke_panels_spectrum_stops_growing_in_a_tall_panel() {
    let shown = |height: f32| {
        let mut fixture = Fixture::new(|ui| {
            let mut state = ColorPanelState::default();
            let _ = ColorPanel::new(Bind::bound(&mut state), [RED, BLUE]).layout(ColorPanelLayout::FillStroke).recent(&[BLUE]).show(ui);
        });
        fixture.room(Vec2::new(300.0, height)).settle();
        let ramp = fixture.by_label("Color Ramp").expect("the spectrum").rect;
        let chip = fixture.by_label(&BLUE.to_hex()).expect("the recent color's chip").rect;
        (ramp, chip)
    };
    let [short, tall, taller] = [260.0, 600.0, 900.0].map(shown);
    assert!(tall.0.height() > short.0.height(), "the spectrum grows with its panel: {:?} then {:?}", short.0, tall.0);
    assert_eq!(taller, tall, "the spectrum and the chip under it keep their places in a taller panel");
    assert!((tall.1.top() - tall.0.bottom() - (short.1.top() - short.0.bottom())).abs() < 0.5, "the chip stays next to it: {tall:?}");
}

/// The out-of-gamut and web-color chips a panel shows, by their tips.
fn shown_chips(fixture: &Fixture) -> (bool, bool) {
    let gamut = fixture.by_label("Out of gamut for printing: click for the nearest printable color").is_some();
    let web = fixture.by_label("Not a web color: click for the nearest web color").is_some();
    (gamut, web)
}

/// The rect of the first row's slider in `mode` and `layout`, laid out in `direction`, for a foreground that the host
/// sets to `start` and then to `end` in one fixture, with the chips each color shows.
fn first_slider_rects(
    layout: ColorPanelLayout,
    mode: ColorPanelMode,
    direction: Direction,
    start: Srgba,
    end: Srgba,
) -> ([egui::Rect; 2], [(bool, bool); 2]) {
    let color = Rc::new(Cell::new(start));
    let shown = Rc::clone(&color);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState { mode, ..Default::default() };
        let _ = ColorPanel::new(Bind::bound(&mut state), [shown.get(), BLUE]).layout(layout).shown(ColorPanelShown::Mode(mode)).show(ui);
    });
    fixture.direction(direction).room(COLOR_ROOM).settle();
    let slider = |fixture: &Fixture| fixture.by_role(Role::SLIDER).into_iter().next().expect("the first row's slider").rect;
    let (before, before_chips) = (slider(&fixture), shown_chips(&fixture));
    color.set(end);
    fixture.settle();
    ([before, slider(&fixture)], [before_chips, shown_chips(&fixture)])
}

/// The rows beside the wells hold still while a warning chip comes and goes. The host turns the color from one with no
/// warning (black) to one with a warning in one panel, and from that color to black in another, and the first row's
/// slider stays where it was: in both layouts and both directions, for the out-of-gamut chip in CMYK, and in Web
/// Color for both chips (a teal) and for the web-color chip alone (a mid gray).
#[trial]
fn the_rows_beside_the_wells_hold_still_when_a_warning_chip_comes_and_goes() {
    let black = Srgba::rgb(0.0, 0.0, 0.0);
    let (teal, gray) = (Srgba::rgb(0.07, 0.85, 0.58), Srgba::rgb(0.5, 0.5, 0.5));
    let cases = [
        (ColorPanelMode::CmykSliders, teal, (true, false)),
        (ColorPanelMode::WebColorSliders, teal, (true, true)),
        (ColorPanelMode::WebColorSliders, gray, (false, true)),
    ];
    for layout in [ColorPanelLayout::FillStroke, ColorPanelLayout::ForegroundBackground] {
        for direction in [Direction::Ltr, Direction::Rtl] {
            for (mode, color, warned) in cases {
                let case = format!("{layout:?} {direction:?} {mode:?} {color:?}");
                for (start, end) in [(black, color), (color, black)] {
                    let ([before, after], chips) = first_slider_rects(layout, mode, direction, start, end);
                    let expected = if start == black { [(false, false), warned] } else { [warned, (false, false)] };
                    assert_eq!(chips, expected, "{case}: the chips each color shows");
                    assert_eq!(before, after, "{case}: the first row's slider before and after the chips change");
                }
            }
        }
    }
}

/// A chip's space is as large as the chip in each arrangement, has no node in the accessibility tree, and a click on
/// it reports nothing.
#[trial]
fn a_warning_chips_space_matches_the_chip_and_takes_no_click() {
    use craft_color_ui::ui::{ColorWarning, ColorWarningArrangement, ColorWarningChip};
    for arrangement in [ColorWarningArrangement::Stacked, ColorWarningArrangement::Beside] {
        let seen = Rc::new(RefCell::new((egui::Rect::NOTHING, egui::Rect::NOTHING, false)));
        let held = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            Row::new().show(ui, |ui, _| {
                let warning = ColorWarning::new("Out of gamut for printing", Srgba::rgb(0.2, 0.4, 0.5));
                let chip = ColorWarningChip::new(&warning).arrangement(arrangement).show(ui);
                let space = ColorWarningChip::space().arrangement(arrangement).show(ui);
                let mut seen = held.borrow_mut();
                seen.0 = chip.response.rect;
                seen.1 = space.response.rect;
                seen.2 |= space.clicked;
            });
        });
        fixture.room(COLOR_ROOM).settle();
        let (chip, space, _) = *seen.borrow();
        assert_eq!(chip.size(), space.size(), "{arrangement:?}: the space is the chip's size");
        assert!(chip.right() <= space.left(), "{arrangement:?}: the space stands after the chip");
        let groups: Vec<egui::Rect> = fixture.by_role(Role::GROUP).into_iter().map(|group| group.rect).collect();
        assert!(groups.contains(&chip), "{arrangement:?}: the chip is a group: {groups:?}");
        assert!(!groups.contains(&space), "{arrangement:?}: the space has no node: {groups:?}");
        fixture.click_at(space.center()).settle();
        assert!(!seen.borrow().2, "{arrangement:?}: a click on the space reports nothing");
    }
}

/// A host's names for the FillStroke layout's swap and default buttons replace the panel's words, so a host can name
/// its keys there; without them the buttons keep the words.
#[trial]
fn a_fill_stroke_panel_names_its_buttons_as_the_host_asks() {
    let names = |given: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let mut state = ColorPanelState::default();
            let panel = ColorPanel::new(Bind::bound(&mut state), [RED, BLUE]).layout(ColorPanelLayout::FillStroke);
            let panel = if given { panel.buttons("Swap (Shift+X)", "Default (D)") } else { panel };
            let _ = panel.show(ui);
        });
        fixture.room(COLOR_ROOM).settle();
        ["Swap (Shift+X)", "Default (D)", "Swap fill and stroke", "Default fill and stroke"].map(|name| fixture.by_label(name).is_some())
    };
    assert_eq!(names(true), [true, true, false, false], "the host's names");
    assert_eq!(names(false), [false, false, true, true], "the panel's words");
}

/// The default button of the FillStroke layout shows the default fill in front of the default stroke, as the wells
/// stand: white over black, or the colors the host gives.
#[trial]
fn a_fill_stroke_panels_default_button_shows_the_fill_over_the_stroke() {
    let (fill, stroke) = (Srgba::rgb(0.9, 0.1, 0.3), Srgba::rgb(0.1, 0.7, 0.3));
    for (given, [front, back]) in [(None, [Srgba::WHITE, Srgba::BLACK]), (Some([Some(fill), Some(stroke)]), [fill, stroke])] {
        let mut fixture = Fixture::new(move |ui| {
            let mut state = ColorPanelState::default();
            let panel = ColorPanel::new(Bind::bound(&mut state), [RED, BLUE]).layout(ColorPanelLayout::FillStroke);
            let panel = if let Some(colors) = given { panel.default_colors(colors) } else { panel };
            let _ = panel.show(ui);
        });
        fixture.room(COLOR_ROOM).settle();
        let button = fixture.by_label("Default fill and stroke").expect("the default button").rect;
        let shapes = fixture.frame_clipped_shapes();
        let square = |color: Srgba| {
            let square = shapes.iter().find_map(|(clip, shape)| match shape {
                egui::Shape::Rect(rect) if rect.fill == egui::Color32::from(color) && button.contains_rect(rect.rect) => {
                    rect.rect.intersect(*clip).is_positive().then_some(rect.rect)
                }
                _ => None,
            });
            square.unwrap_or_else(|| panic!("the button shows {color:?}"))
        };
        let (front, back) = (square(front), square(back));
        assert!(front.min.x < back.min.x && front.min.y < back.min.y, "the fill is the top-left square: {front:?} {back:?}");
    }
}

/// The FillStroke layout shows the host's preset button and reports its press in the pair's output. A panel whose host
/// asks for none, and the foreground and background layout, have no such button.
#[trial]
fn a_fill_stroke_panel_shows_the_hosts_preset_button() {
    let (fill_stroke, foreground) = (ColorPanelLayout::FillStroke, ColorPanelLayout::ForegroundBackground);
    for (layout, asked, has) in [(fill_stroke, true, true), (fill_stroke, false, false), (foreground, true, false)] {
        let pressed = Rc::new(Cell::new(false));
        let seen = Rc::clone(&pressed);
        let mut fixture = Fixture::new(move |ui| {
            let mut state = ColorPanelState::default();
            let panel = ColorPanel::new(Bind::bound(&mut state), [RED, BLUE]).layout(layout);
            let panel = if asked { panel.preset_button("White and black", [Some(Srgba::WHITE), Some(Srgba::BLACK)]) } else { panel };
            let out = panel.show(ui);
            if out.pair.is_some_and(|pair| pair.preset) {
                seen.set(true);
            }
        });
        fixture.room(COLOR_ROOM).settle();
        let button = fixture.by_label("White and black").map(|node| node.rect);
        assert_eq!(button.is_some(), has, "{layout:?}");
        assert!(!pressed.get(), "{layout:?}: nothing is reported before a press");
        if let Some(button) = button {
            fixture.click_at(button.center()).settle();
        }
        assert_eq!(pressed.get(), has, "{layout:?}: the press is reported");
    }
}

/// The spectrum's tooltip is the shown mode's name, and a Shift click on it moves the state to the next mode without
/// editing a paint.
#[trial]
fn the_fill_stroke_spectrums_tooltip_names_the_shown_mode_and_shift_click_cycles_the_mode() {
    let state = Rc::new(RefCell::new(ColorPanelState::default()));
    let edits: Edits = Default::default();
    let mode = Rc::new(Cell::new(ColorPanelMode::RgbSliders));
    let (held, seen, shown) = (Rc::clone(&state), Rc::clone(&edits), Rc::clone(&mode));
    let mut fixture = Fixture::new(move |ui| {
        let mut current = *held.borrow();
        let out = ColorPanel::new(Bind::bound(&mut current), [RED, BLUE])
            .layout(ColorPanelLayout::FillStroke)
            .shown(ColorPanelShown::Mode(shown.get()))
            .show(ui);
        *held.borrow_mut() = current;
        seen.borrow_mut().extend(out.edits);
    });
    fixture.room(COLOR_ROOM).settle();
    let tip_of = |fixture: &mut Fixture| {
        let ramp = fixture.by_label("Color Ramp").expect("the spectrum");
        fixture.frame(vec![moved(egui::pos2(1.0, 1.0))]);
        fixture.frame(vec![moved(ramp.center())]);
        fixture.advance(DELAY);
        fixture.settle();
        ["RGB Sliders", "HSB Sliders"].map(|name| fixture.texts().iter().any(|run| run.text == name))
    };
    assert_eq!(tip_of(&mut fixture), [true, false], "the RGB mode's name");
    mode.set(ColorPanelMode::HsbSliders);
    fixture.settle();
    assert_eq!(tip_of(&mut fixture), [false, true], "the HSB mode's name");

    let ramp = fixture.by_label("Color Ramp").expect("the spectrum");
    fixture.hold(Modifiers::SHIFT);
    fixture.click(&ramp).settle();
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(state.borrow().mode, ColorPanelMode::HsbSliders.fill_stroke_next(), "the next mode of the shown one");
    assert!(edits.borrow().is_empty(), "a Shift click picks nothing: {:?}", edits.borrow());
}

/// A Recent Colors pick in the FillStroke layout reports the chip's model values with its color, also when the chip
/// shows the edited color's sRGB in another model or without one; a chip whose values the edited color already has
/// sets nothing.
#[trial]
fn a_fill_stroke_recent_pick_keeps_the_chips_model() {
    let chip = RECENT[0];
    let cmyk = ModelValues::new("cmyk", &[60.0, 90.0, 0.0, 0.0]);
    let pick = |edited: PickedColor| {
        let edits: Edits = Default::default();
        let seen = Rc::clone(&edits);
        let mut fixture = Fixture::new(move |ui| {
            let mut state = ColorPanelState::default();
            let out = ColorPanel::new(Bind::bound(&mut state), [edited.color, BLUE])
                .layout(ColorPanelLayout::FillStroke)
                .edited(Some(edited))
                .recent(&RECENT)
                .recent_models(&[Some(cmyk)])
                .show(ui);
            seen.borrow_mut().extend(out.edits);
        });
        fixture.room(COLOR_ROOM).settle();
        let recent = fixture.by_label(&chip.to_hex()).expect("the recent chip is named by its hex");
        fixture.click(&recent).settle();
        edits.take()
    };
    let rgb_of = |color: Srgba| ModelValues::new("rgb", &[color.r * 255.0, color.g * 255.0, color.b * 255.0]);
    for edited in [PickedColor::in_model(RED, rgb_of(RED)), PickedColor::in_model(chip, rgb_of(chip)), PickedColor::rgb(chip)] {
        let edits = pick(edited);
        assert!(
            matches!(edits.as_slice(), [(PanelTarget::Foreground, EditEvent::Set { after, .. })]
                if after.model == Some(cmyk) && after.color.to_rgba() == chip.to_rgba()),
            "one Set to the chip in CMYK from {edited:?}: {edits:?}"
        );
    }
    let edits = pick(PickedColor::in_model(chip, cmyk));
    assert!(edits.is_empty(), "the chip's own values set nothing: {edits:?}");
}

/// A Recent Colors chip in the FillStroke layout has the host's name in its tooltip and in the accessibility tree; a
/// chip the host gives no name, or past the end of the host's names, has the hex of its sRGB.
#[trial]
fn a_fill_stroke_recent_chip_is_named_as_the_host_asks() {
    let recent = [RECENT[0], Srgba::rgb(0.1, 0.2, 0.3), Srgba::rgb(0.9, 0.8, 0.7)];
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState::default();
        let _ = ColorPanel::new(Bind::bound(&mut state), [RED, BLUE])
            .layout(ColorPanelLayout::FillStroke)
            .recent(&recent)
            .recent_labels(&[Some("C=60 M=90 Y=0 K=0".into()), None])
            .show(ui);
    });
    fixture.room(COLOR_ROOM).settle();
    assert!(fixture.by_label(&recent[0].to_hex()).is_none(), "the host's name replaces the hex");
    for color in &recent[1..] {
        assert!(fixture.by_label(&color.to_hex()).is_some(), "{} keeps its hex", color.to_hex());
    }
    let named = fixture.by_label("C=60 M=90 Y=0 K=0").expect("the chip has the host's name");
    fixture.frame(vec![moved(named.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "C=60 M=90 Y=0 K=0"), "the tooltip is the host's name");
}

/// A Recent Colors pick drops the HSB values the rows kept for a grey: after a host that keeps only sRGB applies a grey
/// chip with HSB values, the Hue row reads the grey afresh instead of the hue of the earlier row edits.
#[trial]
fn a_fill_stroke_recent_pick_drops_the_rows_kept_hue() {
    let grey = Srgba::rgb(0.5, 0.5, 0.5);
    let chip = [grey];
    let chip_hsb = ModelValues::new("hsb", &[0.0, 0.0, 50.0]);
    let host = Rc::new(RefCell::new(grey));
    let color = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let current = *color.borrow();
        let mut state = ColorPanelState { mode: ColorPanelMode::HsbSliders, ..Default::default() };
        let shown = ColorPanel::new(Bind::bound(&mut state), [current, BLUE])
            .layout(ColorPanelLayout::FillStroke)
            .edited(Some(PickedColor::rgb(current)))
            .shown(ColorPanelShown::Mode(ColorPanelMode::HsbSliders))
            .recent(&chip)
            .recent_models(&[Some(chip_hsb)])
            .show(ui);
        for (_, event) in &shown.edits {
            if let Some(picked) = event.landed() {
                *color.borrow_mut() = picked.color;
            }
        }
    });
    fixture.room(COLOR_ROOM).settle();
    let hue = fixture.by_role(Role::SLIDER).into_iter().next().expect("the hue slider");
    fixture.access(AccessActionKind::Focus, &hue).settle();
    for _ in 0..20 {
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    }
    let hue_value = |fixture: &mut Fixture| {
        let hue = fixture.by_role(Role::SLIDER).into_iter().next().expect("the hue slider");
        fixture.access(AccessActionKind::Focus, &hue).settle();
        let id = fixture.focused().expect("the hue slider takes the focus");
        fixture.tree().value(id).expect("the hue slider reports its value").to_owned()
    };
    let stepped = hue_value(&mut fixture);
    assert_ne!(stepped, "0", "the steps moved the kept hue of the grey");
    let recent = fixture.by_label(&grey.to_hex()).expect("the recent chip is named by its hex");
    fixture.click(&recent).settle();
    assert_eq!(hue_value(&mut fixture), "0", "the pick drops the kept hue {stepped}");
}

/// The FillStroke panel in a host sized by its content (a floating Color panel) with `count` Recent Colors chips at
/// `scale`: the right edge and height of the hex field, and the rects of the chips.
fn recent_row(count: usize, scale: f32) -> (f32, f32, Vec<egui::Rect>) {
    let recent: Vec<Srgba> = (0..count).map(|i| Srgba::rgb(i as f32 / count as f32, 0.3, 0.6)).collect();
    let chips = recent.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState::default();
        let _ = Row::new().show(ui, |ui, _| {
            let _ = Stack::new().show(ui, |ui, _| {
                let _ = ColorPanel::new(Bind::bound(&mut state), [RED, BLUE]).layout(ColorPanelLayout::FillStroke).recent(&chips).show(ui);
            });
        });
    });
    fixture.scale(Scale::new(scale)).in_room(Room::Window).settle();
    let hex = fixture.by_label("Hex color").expect("the hex field").rect;
    let cells = recent.iter().map(|color| fixture.by_label(&color.to_hex()).expect("a recent chip is named by its hex").rect).collect();
    (hex.right(), hex.height(), cells)
}

/// The FillStroke panel's Recent Colors are small swatch cells, shorter than the hex field's control height, and a
/// long list wraps them in rows under the panel's other controls instead of widening a panel sized by its content.
#[trial]
fn a_fill_stroke_panels_recent_colors_are_small_cells_that_wrap_without_widening_the_panel() {
    for scale in [1.0, 2.0] {
        let (right, control, one) = recent_row(1, scale);
        let (wide_right, _, many) = recent_row(30, scale);
        assert!((wide_right - right).abs() <= 0.5, "x{scale}: 30 chips leave the panel as wide as one ({right} then {wide_right})");
        assert!(one[0].height() < control - 0.5, "x{scale}: a chip ({:?}) is shorter than a control ({control})", one[0]);
        assert!(many.iter().all(|cell| cell.right() <= right + 0.5), "x{scale}: every chip fits left of {right}: {many:?}");
        assert!(many.last().is_some_and(|last| last.top() > many[0].bottom() - 0.5), "x{scale}: the chips wrap to a second row: {many:?}");
    }
}

/// In a host sized by its content (a floating Color panel) the FillStroke spectrum is as tall as its end boxes stacked,
/// each at least as tall as it is wide, not a thin band; in a short group it keeps that height and the body scrolls.
#[trial]
fn a_fill_stroke_spectrum_keeps_its_end_boxes_square_in_a_content_sized_host() {
    for (room, content_sized) in [(COLOR_ROOM, true), (Vec2::new(280.0, 96.0), false)] {
        let mut fixture = Fixture::new(move |ui| {
            let mut state = ColorPanelState::default();
            let show = |ui: &mut egui::Ui, state: &mut ColorPanelState| {
                let _ = ColorPanel::new(Bind::bound(state), [RED, BLUE]).layout(ColorPanelLayout::FillStroke).show(ui);
            };
            if content_sized {
                let _ = Stack::new().show(ui, |ui, _| show(ui, &mut state));
            } else {
                show(ui, &mut state);
            }
        });
        fixture.room(room).settle();
        let bar = fixture.by_label("Color Ramp").expect("the spectrum").rect;
        let ends: Vec<_> = fixture
            .by_role(Role::BUTTON)
            .into_iter()
            .filter(|button| button.rect.left() >= bar.right() - 0.5 && button.rect.y_range().intersects(bar.y_range()))
            .collect();
        assert_eq!(ends.len(), 2, "{room:?}: the white and black boxes beside the bar ({bar:?})");
        for end in ends {
            assert!(end.rect.height() >= end.rect.width() - 0.5, "{room:?}: an end box at least square ({:?} beside {bar:?})", end.rect);
        }
    }
}

const SWATCHES: [(&str, [f32; 3]); 6] = [
    ("Red", [0.90, 0.28, 0.30]),
    ("Orange", [0.97, 0.42, 0.08]),
    ("Green", [0.19, 0.64, 0.42]),
    ("Teal", [0.07, 0.65, 0.58]),
    ("Blue", [0.24, 0.39, 0.87]),
    ("Violet", [0.56, 0.31, 0.78]),
];

/// A palette over `SWATCHES` choosing the colour the test sets.
struct PaletteRig {
    fixture: Fixture,
    events: Rc<Cell<usize>>,
}

impl PaletteRig {
    fn new(start: Srgba, room: Vec2) -> Self {
        let swatches: Vec<(Label, Srgba)> = SWATCHES.iter().map(|(name, [r, g, b])| (Label::from(*name), Srgba::rgb(*r, *g, *b))).collect();
        let events = Rc::new(Cell::new(0));
        let (c, e) = (Rc::new(Cell::new(start)), events.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut current = c.get();
            let shown = SwatchPalette::new("Swatches", Bind::bound(&mut current), &swatches).show(ui);
            // A second Tab stop for the Tab that leaves the palette to land on.
            let _ = craft_ui::buttons::Button::new("After").show(ui);
            c.set(current);
            e.set(e.get() + usize::from(shown.edit.is_some()));
        });
        fixture.room(room);
        fixture.settle();
        PaletteRig { fixture, events }
    }

    fn focused(&self) -> Option<String> {
        let tree = self.fixture.tree();
        tree.name_of(craft_ui::testing::access::focused_key(tree)).map(str::to_owned)
    }
}

/// Up and Down walk the wrapped rows of the palette to the swatch in the same column.
#[trial]
fn the_palette_arrows_walk_the_wrapped_grid() {
    // Three to a row: Red Orange Green / Teal Blue Violet. The room is three cells and the gaps the wide rig lays out.
    let wide = PaletteRig::new(Srgba::rgb(0.19, 0.64, 0.42), PALETTE_WIDE);
    let (first, third) = (wide.fixture.by_label("Red").expect("red").rect, wide.fixture.by_label("Green").expect("green").rect);
    let narrow = Vec2::new(third.max.x + first.min.x, PALETTE_WIDE.y);
    let mut rig = PaletteRig::new(Srgba::rgb(0.19, 0.64, 0.42), narrow);
    let (red, teal) = (rig.fixture.by_label("Red").expect("red").rect, rig.fixture.by_label("Teal").expect("teal").rect);
    assert!(teal.min.y > red.min.y, "the palette wrapped");
    rig.fixture.key(Key::Tab, Modifiers::NONE);
    let steps = [
        (Key::ArrowDown, "Violet"),
        (Key::ArrowUp, "Green"),
        (Key::ArrowUp, "Green"),
        (Key::ArrowRight, "Teal"),
        (Key::ArrowLeft, "Green"),
        (Key::ArrowLeft, "Orange"),
        (Key::ArrowDown, "Blue"),
        (Key::ArrowRight, "Violet"),
        (Key::ArrowRight, "Violet"),
    ];
    for (key, expected) in steps {
        rig.fixture.key(key, Modifiers::NONE);
        assert_eq!(rig.focused().as_deref(), Some(expected), "{key:?}");
    }
    assert_eq!(rig.events.get(), 0);
}

/// A secondary-button click on an unselected palette swatch still picks that swatch.
#[trial]
fn a_secondary_click_on_an_unselected_palette_swatch_picks_it() {
    let swatches = palette_swatches();
    let green = swatch("Green");
    let blue = swatch("Blue");
    let bound = Rc::new(Cell::new(green));
    let reports = Reports::default();
    let (c, r) = (bound.clone(), reports.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = c.get();
        let shown = SwatchPalette::new("Swatches", Bind::bound(&mut current), &swatches).show(ui);
        c.set(current);
        collect(&r, shown);
    });
    fixture.room(PALETTE_WIDE).settle();
    let pos = fixture.by_label("Blue").expect("blue swatch").center();
    fixture.frame(vec![moved(pos), pointer::secondary(pos, true)]);
    fixture.frame(vec![pointer::secondary(pos, false)]).settle();
    assert_eq!(bound.get().to_rgba(), blue.to_rgba(), "secondary click updates the bound colour");
    let reported = reports.borrow();
    assert_eq!(reported.picked.iter().copied().map(Srgba::to_rgba).collect::<Vec<_>>(), vec![blue.to_rgba()]);
    assert_eq!(reported.swatches, vec![4]);
}

/// A palette with cell keys keys each swatch by its index under the prefix, so a script clicks a colour by key and
/// picks that swatch.
#[trial]
fn a_keyed_palette_swatch_is_found_and_picked_by_its_key() {
    let swatches = palette_swatches();
    let bound = Rc::new(Cell::new(swatch("Green")));
    let c = bound.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut current = c.get();
        let _ = SwatchPalette::new("Swatches", Bind::bound(&mut current), &swatches).cell_keys("menu.color").show(ui);
        c.set(current);
    });
    fixture.room(PALETTE_WIDE).settle();
    let blue = SWATCHES.iter().position(|(name, _)| *name == "Blue").expect("a blue swatch");
    let node = *fixture.tree().find_key(&format!("menu.color{blue}")).first().expect("the blue swatch is keyed by its index");
    let target = fixture.target(node).expect("the keyed swatch's bounds");
    fixture.click(&target).settle();
    assert_eq!(bound.get().to_rgba(), swatch("Blue").to_rgba(), "a click on the keyed swatch picks it");
}

/// What a palette reported over the passes since the last `take`.
#[derive(Default)]
struct PaletteReports {
    edits: Vec<EditEvent<Srgba>>,
    requests: Vec<ColorRequest>,
    picked: Vec<Srgba>,
    cells: Vec<PaletteCell>,
    swatches: Vec<usize>,
}

type Reports = Rc<RefCell<PaletteReports>>;

/// Collects what one pass of a palette reported.
fn collect(reports: &Reports, shown: craft_color_ui::ui::SwatchPaletteOutput) {
    let mut reports = reports.borrow_mut();
    reports.edits.extend(shown.edit);
    reports.requests.extend(shown.pick_color);
    reports.picked.extend(shown.picked);
    reports.cells.extend(shown.cell);
    reports.swatches.extend(shown.picked_swatch);
}

fn palette_swatches() -> Vec<(Label, Srgba)> {
    SWATCHES.iter().map(|(name, [r, g, b])| (Label::from(*name), Srgba::rgb(*r, *g, *b))).collect()
}

/// The colour of `SWATCHES` named `name`.
fn swatch(name: &str) -> Srgba {
    SWATCHES.iter().find(|(n, _)| *n == name).map(|(_, [r, g, b])| Srgba::rgb(*r, *g, *b)).unwrap_or_else(|| panic!("no swatch {name}"))
}

const RECENT: [Srgba; 1] = [Srgba::rgb(0.40, 0.10, 0.50)];

/// The filled corner triangle (a Draw polygon mesh) and dot inside a cell, independent of their token sizes.
fn palette_kind_marks(shapes: &[egui::Shape], cell: egui::Rect) -> (bool, bool) {
    let mut triangle = false;
    let mut dot = false;
    for shape in shapes {
        match shape {
            egui::Shape::Mesh(mesh) => {
                let points: Vec<_> = mesh.vertices.iter().filter(|vertex| vertex.color.a() > 0).map(|vertex| vertex.pos).collect();
                if points.len() == 3 {
                    let bounds = egui::Rect::from_points(&points);
                    triangle |= cell.contains_rect(bounds)
                        && bounds.width() < cell.width()
                        && bounds.height() < cell.height()
                        && bounds.center().distance(cell.center()) > cell.width() * 0.1;
                }
            }
            egui::Shape::Circle(circle) => {
                let bounds = egui::Rect::from_center_size(circle.center, Vec2::splat(circle.radius * 2.0));
                dot |= circle.fill.a() > 0 && circle.radius > 0.0 && cell.contains_rect(bounds) && bounds.width() < cell.width();
            }
            _ => {}
        }
    }
    (triangle, dot)
}

/// Same displayed color in every cell, including recent, so kind metadata must distinguish the faces by index.
fn kind_palette_marks(optional: bool, kinds: Option<&'static [SwatchKind]>) -> [(bool, bool); 4] {
    let mut fixture = Fixture::new(move |ui| {
        let swatches = [(Label::from("Plain"), BLUE), (Label::from("Linked"), BLUE), (Label::from("Ink"), BLUE)];
        let palette = if optional {
            SwatchPalette::optional("Swatches", Bind::given(Some(RED)), &swatches)
        } else {
            SwatchPalette::new("Swatches", Bind::given(RED), &swatches)
        };
        let palette = match kinds {
            Some(kinds) => palette.swatch_kinds(kinds),
            None => palette,
        };
        let _ = palette.recent("Recent", &[BLUE]).show(ui);
    });
    fixture.room(PALETTE_WIDE).settle();
    let shapes = flat(fixture.frame_shapes());
    ["Plain", "Linked", "Ink", BLUE.to_hex().as_str()].map(|name| {
        let cell = fixture.by_label(name).expect("the named palette option");
        palette_kind_marks(&shapes, cell.rect)
    })
}

#[trial]
fn a_palette_paints_a_global_corner_only_on_the_global_swatch() {
    assert_eq!(kind_palette_marks(false, None), [(false, false); 4], "the original constructor paints plain colors");
    let marks = kind_palette_marks(false, Some(&[SwatchKind::Process, SwatchKind::Global]));
    assert_eq!(marks[0], (false, false), "the process swatch is plain");
    assert_eq!(marks[2], (false, false), "a swatch without metadata is plain");
    assert_eq!(marks[3], (false, false), "a recent cell is plain even with the same color");
    assert_eq!(marks[1], (true, false), "the global swatch has a corner triangle");
}

#[trial]
fn an_optional_palette_paints_a_spot_dot_only_on_the_spot_swatch() {
    let marks = kind_palette_marks(true, Some(&[SwatchKind::Process, SwatchKind::Global, SwatchKind::Spot]));
    assert!(!marks[0].1 && !marks[1].1 && !marks[3].1, "only the spot swatch has a dot");
    assert!(marks[2].1, "the spot swatch has a filled dot");
}

#[trial]
fn rich_palette_picks_keep_duplicate_swatch_and_recent_indices() {
    let reports = Reports::default();
    let out = reports.clone();
    let mut fixture = Fixture::new(move |ui| {
        let swatches = [(Label::from("Plain"), BLUE), (Label::from("Linked"), BLUE), (Label::from("Ink"), BLUE)];
        collect(
            &out,
            SwatchPalette::new("Swatches", Bind::given(BLUE), &swatches)
                .swatch_kinds(&[SwatchKind::Process, SwatchKind::Global, SwatchKind::Spot])
                .selected_swatch(Some(1))
                .recent("Recent", &[BLUE])
                .show(ui),
        );
    });
    fixture.room(PALETTE_WIDE).settle();
    let linked = fixture.by_label("Linked").expect("the linked swatch");
    assert_eq!(fixture.tree().role_of(linked.node), Some(Role::LIST_BOX_OPTION));
    assert_eq!(fixture.tree().value_of(linked.node), Some(BLUE.to_hex().as_str()));
    assert_eq!(fixture.tree().selected_of(linked.node), Some(true));
    assert_eq!(fixture.by_role(Role::LIST_BOX_OPTION).len(), 4);
    fixture.key(Key::Tab, Modifiers::NONE);
    let tree = fixture.tree();
    assert_eq!(tree.name_of(craft_ui::testing::access::focused_key(tree)), Some("Linked"));
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    assert!(reports.borrow().picked.is_empty(), "moving focus does not pick");
    let tree = fixture.tree();
    assert_eq!(tree.name_of(craft_ui::testing::access::focused_key(tree)), Some("Ink"));
    fixture.key(Key::Space, Modifiers::NONE).settle();
    let picked = std::mem::take(&mut *reports.borrow_mut());
    assert_eq!(picked.swatches, [2]);
    assert_eq!(picked.cells, [PaletteCell::Swatch(2)]);
    assert_eq!(picked.picked.iter().map(|color| color.to_rgba()).collect::<Vec<_>>(), [BLUE.to_rgba()]);
    assert!(picked.edits.is_empty());
    fixture.key(Key::Tab, Modifiers::NONE);
    let tree = fixture.tree();
    assert_eq!(tree.name_of(craft_ui::testing::access::focused_key(tree)), Some(BLUE.to_hex().as_str()));
    fixture.key(Key::Space, Modifiers::NONE).settle();
    let picked = std::mem::take(&mut *reports.borrow_mut());
    assert_eq!(picked.cells, [PaletteCell::Recent(0)]);
    assert!(picked.swatches.is_empty() && picked.edits.is_empty());
}

/// What a host shows under a palette with room for a number of swatches stays in place from the empty palette to the
/// full one, with wells and with small cells, touching or spaced.
#[trial]
fn a_palette_with_room_keeps_what_is_under_it_in_place_while_it_fills() {
    const ROOM: usize = 20;
    for (wells, spacing) in [(true, SwatchSpacing::Touching), (false, SwatchSpacing::Spaced)] {
        let under = |count: usize| {
            let swatches: Vec<(Label, Srgba)> = (0..count).map(|at| (Label::from(format!("Swatch {at}")), BLUE)).collect();
            let mut fixture = Fixture::new(move |ui| {
                let mut current = RED;
                let palette = SwatchPalette::new("Swatches", Bind::bound(&mut current), &swatches);
                let _ = palette.wells(wells).spacing(spacing).follow_width(true).room_for(ROOM).show(ui);
                let _ = Button::new("Under").show(ui);
            });
            fixture.room(Vec2::new(150.0, 400.0)).settle();
            fixture.by_label("Under").expect("the button under the palette").rect.top()
        };
        let [empty, one, full, over] = [0, 1, ROOM, ROOM * 2].map(under);
        assert!(empty > 0.0 && over > full, "{spacing:?}: more swatches than the room take more height: {empty} {full} {over}");
        assert_eq!([empty, one], [full, full], "{spacing:?}: none, one and {ROOM} swatches take the same height");
    }
}

/// Activating the Other… cell files a request keyed by the host's key at the bound colour and sets nothing; a pick in
/// the recent row is one `Set` of its colour; a click on the swatch of the bound colour reports `picked` and no edit.
#[trial]
fn the_other_cell_files_a_request_at_the_colour_and_a_recent_pick_sets_it() {
    let swatches = palette_swatches();
    let green = swatch("Green");
    let bound = Rc::new(Cell::new(green));
    let reports = Reports::default();
    let (c, r) = (bound.clone(), reports.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = c.get();
        let shown = SwatchPalette::new("Swatches", Bind::bound(&mut current), &swatches)
            .other("custom", "Other colour…")
            .recent("Recent colours", &RECENT)
            .show(ui);
        c.set(current);
        collect(&r, shown);
    });
    fixture.room(PALETTE_WIDE).settle();
    let other = fixture.by_label("Other colour…").expect("the Other… cell is named by its label");
    let palette = fixture.by_label("Swatches").expect("the palette's list box");
    assert!(palette.rect.contains_rect(other.rect), "the Other… cell is a cell of the palette's table: {other:?} in {palette:?}");

    fixture.click(&other).settle();
    let taken = std::mem::take(&mut *reports.borrow_mut());
    assert_eq!(taken.requests.len(), 1, "one request for one activation");
    assert_eq!(taken.requests[0].key, "custom", "the request carries the host's key");
    assert_eq!(taken.requests[0].color.map(Srgba::to_rgba), Some(green.to_rgba()), "the picker opens at the bound colour");
    assert!(taken.edits.is_empty() && taken.picked.is_empty(), "the Other… cell sets nothing");
    assert_eq!(bound.get().to_rgba(), green.to_rgba(), "the bound colour stays");

    let recent = fixture.by_label(&RECENT[0].to_hex()).expect("a recent colour is named by its hex");
    fixture.click(&recent).settle();
    let taken = std::mem::take(&mut *reports.borrow_mut());
    assert!(taken.requests.is_empty() && taken.swatches.is_empty(), "a recent pick is not a palette entry");
    assert_eq!(taken.edits.len(), 1, "one edit for one recent pick");
    assert!(
        matches!(&taken.edits[0], EditEvent::Set { before: Mixed::Same(before), after, .. }
            if before.to_rgba() == green.to_rgba() && after.to_rgba() == RECENT[0].to_rgba()),
        "a Set from the bound colour to the recent one: {:?}",
        taken.edits[0]
    );
    assert_eq!(bound.get().to_rgba(), RECENT[0].to_rgba(), "the recent pick is written");
    assert_eq!(taken.cells, [PaletteCell::Recent(0)], "the pick names its cell in the recent row");

    let violet = fixture.by_label("Violet").expect("violet");
    fixture.click(&violet).settle();
    let taken = std::mem::take(&mut *reports.borrow_mut());
    assert_eq!(bound.get().to_rgba(), swatch("Violet").to_rgba());
    assert_eq!(taken.cells, [PaletteCell::Swatch(5)], "the pick names its swatch");
    // Past the double-click time, so the repeat is a single click of its own.
    fixture.advance(1.0);
    let violet = fixture.by_label("Violet").expect("violet");
    fixture.click(&violet).settle();
    let taken = std::mem::take(&mut *reports.borrow_mut());
    assert!(taken.edits.is_empty(), "a click on the bound colour changes nothing: {:?}", taken.edits);
    assert_eq!(taken.picked.iter().map(|c| c.to_rgba()).collect::<Vec<_>>(), [swatch("Violet").to_rgba()], "and still reports the pick");
}

#[trial]
fn a_palette_reports_the_actual_swatch_when_its_color_matches_the_bound_color() {
    let color = swatch("Green");
    let swatches = [(Label::from("First green"), color), (Label::from("Second green"), color), (Label::from("Third green"), color)];
    let selected = Rc::new(Cell::new(2));
    let preferred = Rc::clone(&selected);
    let reports = Reports::default();
    let out = reports.clone();
    let mut fixture = Fixture::new(move |ui| {
        collect(&out, SwatchPalette::new("Swatches", Bind::given(color), &swatches).selected_swatch(Some(preferred.get())).show(ui));
        let _ = Button::new("Next control").show(ui);
    });
    fixture.room(PALETTE_WIDE).settle();
    let third = fixture.by_label("Third green").expect("the linked entry");
    assert_eq!(fixture.tree().selected_of(third.node), Some(true), "the linked entry stays selected");
    let second = fixture.by_label("Second green").expect("the second entry");
    fixture.hold(Modifiers::SHIFT).click(&second).hold(Modifiers::NONE).settle();
    let click = std::mem::take(&mut *reports.borrow_mut());
    assert_eq!(click.swatches, [1]);
    assert_eq!(click.picked.iter().map(|picked| picked.to_rgba()).collect::<Vec<_>>(), [color.to_rgba()]);
    assert!(click.edits.is_empty(), "the color binding has not changed");

    fixture.key(Key::ArrowRight, Modifiers::NONE).key(Key::Space, Modifiers::NONE).settle();
    let keys = std::mem::take(&mut *reports.borrow_mut());
    assert_eq!(keys.swatches, [2], "Space picks the already selected swatch");
    assert!(keys.edits.is_empty());

    let focused = |fixture: &Fixture| {
        let tree = fixture.tree();
        tree.name_of(craft_ui::testing::access::focused_key(tree)).map(str::to_owned)
    };
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture).as_deref(), Some("Next control"));
    selected.set(0);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(focused(&fixture).as_deref(), Some("First green"));
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(reports.borrow().swatches, [0], "Tab returns to the host's current swatch");
}

/// With `select_by_color` off, a swatch of the bound color is not selected: no index selects none, an index out of
/// range selects none, and an index selects only its swatch. On by default, the swatch of the bound color is selected.
#[trial]
fn a_palette_with_select_by_color_off_selects_no_swatch_of_the_bound_color() {
    let swatches = palette_swatches();
    let green = swatch("Green");
    let selected = |by_color: Option<bool>, index: Option<usize>| {
        let swatches = swatches.clone();
        let mut fixture = Fixture::new(move |ui| {
            let palette = SwatchPalette::new("Swatches", Bind::given(green), &swatches).selected_swatch(index);
            let palette = match by_color {
                Some(on) => palette.select_by_color(on),
                None => palette,
            };
            let _ = palette.show(ui);
        });
        fixture.room(PALETTE_WIDE).settle();
        SWATCHES
            .iter()
            .filter(|(name, _)| {
                let cell = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} cell"));
                fixture.tree().selected_of(cell.node) == Some(true)
            })
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
    };
    assert_eq!(selected(None, None), ["Green"], "by default the swatch of the bound color is selected");
    assert_eq!(selected(Some(true), Some(99)), ["Green"], "an index out of range falls back to the bound color");
    assert!(selected(Some(false), None).is_empty(), "off, the swatch of the bound color is not selected");
    assert!(selected(Some(false), Some(99)).is_empty(), "off, an index out of range selects no swatch");
    assert_eq!(selected(Some(false), Some(4)), ["Blue"], "off, the index alone selects its swatch");
}

/// The FillStroke layout shows its Recent Colors caption while the host's list is empty, as it does with colors in
/// it; a host that gives no recent colors gets no row.
#[trial]
fn a_fill_stroke_panel_shows_its_recent_colors_row_while_the_list_is_empty() {
    let caption = |recent: Option<&'static [Srgba]>| {
        let mut fixture = Fixture::new(move |ui| {
            let mut state = ColorPanelState::default();
            let panel = ColorPanel::new(Bind::bound(&mut state), [RED, BLUE]).layout(ColorPanelLayout::FillStroke);
            let _ = match recent {
                Some(colors) => panel.recent(colors),
                None => panel,
            }
            .show(ui);
        });
        fixture.room(COLOR_ROOM).settle();
        fixture.texts().iter().any(|run| run.text == "Recent Colors")
    };
    assert!(caption(Some(&[])), "an empty list shows the row's caption");
    assert!(caption(Some(&RECENT)), "a list with a color shows it");
    assert!(!caption(None), "a host with no recent colors shows no row");
}

/// A palette over a colour that may be none, bound to no colour: no swatch is selected and Tab enters on the first;
/// a click writes `Same(Some(colour))` and reports one `Set` from `Mixed`.
#[trial]
fn an_optional_palette_bound_to_no_colour_selects_nothing_and_a_pick_writes_a_colour() {
    let swatches = palette_swatches();
    let bound = Rc::new(Cell::new(Mixed::<Option<Srgba>>::Same(None)));
    let reports = Reports::default();
    let (c, r) = (bound.clone(), reports.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = c.get();
        let shown = SwatchPalette::optional("Swatches", Bind::bound_mixed(&mut current), &swatches).show(ui);
        let _ = craft_ui::buttons::Button::new("After").show(ui);
        c.set(current);
        collect(&r, shown);
    });
    fixture.room(PALETTE_WIDE).settle();
    for (name, _) in SWATCHES {
        let cell = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} cell"));
        assert_ne!(fixture.tree().selected_of(cell.node), Some(true), "no colour selects no swatch, {name} is selected");
    }
    fixture.key(Key::Tab, Modifiers::NONE);
    let tree = fixture.tree();
    assert_eq!(tree.name_of(craft_ui::testing::access::focused_key(tree)), Some("Red"), "Tab enters on the first swatch");

    let blue = fixture.by_label("Blue").expect("blue");
    fixture.click(&blue).settle();
    let written = bound.get();
    assert!(matches!(written, Mixed::Same(Some(color)) if color.to_rgba() == swatch("Blue").to_rgba()), "the pick is written: {written:?}");
    let taken = std::mem::take(&mut *reports.borrow_mut());
    assert_eq!(taken.edits.len(), 1, "one edit for one pick");
    assert!(
        matches!(&taken.edits[0], EditEvent::Set { before: Mixed::Mixed, after, .. } if after.to_rgba() == swatch("Blue").to_rgba()),
        "a Set from no colour, reported as from Mixed: {:?}",
        taken.edits[0]
    );
    let blue = fixture.by_label("Blue").expect("blue");
    assert_eq!(fixture.tree().selected_of(blue.node), Some(true), "the written colour's swatch is selected");
}

/// The Swatches panel over two groups, collecting the edits it reports and never applying them.
fn swatches_rig(groups: Vec<SwatchGroup>, state: SwatchesState) -> (Fixture, Rc<RefCell<Vec<SwatchEdit>>>) {
    let edits = Rc::new(RefCell::new(Vec::new()));
    let state = Rc::new(RefCell::new(state));
    let (seen, held) = (Rc::clone(&edits), state);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = held.borrow().clone();
        let out = SwatchesPanel::new(&groups, Bind::bound(&mut current), RED).show(ui);
        *held.borrow_mut() = current;
        seen.borrow_mut().extend(out.edits);
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();
    (fixture, edits)
}

fn palette_color_count(groups: &[SwatchGroup]) -> usize {
    groups.iter().flat_map(|group| &group.entries).filter(|entry| entry.color().is_some()).count()
}

/// Our own swatches cross ACT's 256-colour limit, with groups and a non-RGB colour that ACT cannot retain.
fn act_export_groups() -> Vec<SwatchGroup> {
    let mut entries = vec![SwatchEntry::new("Gray", SwatchColor::Gray(0.5))];
    entries.extend((0..257).map(|i| SwatchEntry::new(format!("Color {i}"), SwatchColor::Rgb([i as f32 / 256.0, 0.0, 0.0]))));
    let second = entries.split_off(129);
    vec![SwatchGroup { name: "First".into(), entries }, SwatchGroup { name: "Second".into(), entries: second }]
}

#[trial]
fn the_act_menu_export_reports_its_palette_losses_only_after_a_successful_save() {
    use craft_ui::patterns::presets::PresetFileRequest;

    let groups = act_export_groups();
    let mut state = SwatchesState::default();
    let words = SwatchesWords::default();
    let format = craft_i18n::Format::from_tag("en-US");
    let empty = [SwatchGroup { name: "Empty".into(), entries: Vec::new() }];
    for (command, state) in SwatchesMenu::states(&empty) {
        if matches!(command, SwatchesCommand::Export | SwatchesCommand::ExportAct | SwatchesCommand::ExportExchange) {
            assert!(!state.is_enabled(), "{command:?} needs at least one swatch");
        }
    }
    let output = SwatchesMenu::run_command(&groups, &mut state, SwatchesCommand::ExportAct, RED, &words);
    assert!(output.edit.is_none() && output.status.is_none(), "asking for a file neither edits the library nor reports a completed export");
    let request = output.file.expect("the ACT export asks for a file");
    let PresetFileRequest::Save { file_name, extensions, bytes, .. } = &request else { panic!("a save request") };
    assert_eq!(extensions, &["act".to_owned()]);
    let (back, _) = read_swatches(bytes, file_name).expect("the menu's bytes are a readable ACT palette");
    assert_eq!(palette_color_count(&back), 256, "ACT holds at most 256 colours");
    assert_eq!(back.len(), 1, "ACT has no groups");
    assert!(back[0].entries.iter().all(|entry| matches!(entry.color(), Some(SwatchColor::Rgb(_)))), "ACT stores RGB colours");

    let saved = request.saved(file_name).unwrap();
    let done = SwatchesPanel::apply_file(&mut state, &saved, &words, &Default::default(), &format);
    assert!(done.edit.is_none(), "saving never edits the swatch library");
    let report = done.report.expect("the saved file carries the menu's loss report");
    assert!(report.notes.contains(&SwatchNote::GroupsFlattened));
    assert!(report.notes.contains(&SwatchNote::ConvertedToRgb(1)));
    assert!(report.notes.contains(&SwatchNote::Truncated(palette_color_count(&groups) - palette_color_count(&back))));
    let status = done.status.expect("a successful lossy export explains what was lost");
    for line in SwatchesPanel::note_lines(&report, true, &words, &format) {
        assert!(status.text.as_str().contains(&line), "the status includes every export note: {line}");
    }
    let repeated = SwatchesPanel::apply_file(&mut state, &saved, &words, &Default::default(), &format);
    assert!(repeated.report.is_none() && repeated.status.is_none(), "the saved report is consumed once");
}

#[trial]
fn failed_or_abandoned_act_exports_do_not_leak_loss_notes_into_the_next_export() {
    use craft_ui::patterns::presets::{PresetFileFailure, PresetFileRequest};

    let groups = act_export_groups();
    let mut state = SwatchesState::default();
    let words = SwatchesWords::default();
    let format = craft_i18n::Format::from_tag("en-US");
    let failed = SwatchesMenu::run_command(&groups, &mut state, SwatchesCommand::ExportAct, RED, &words).file.unwrap();
    let error = SwatchesPanel::apply_file(&mut state, &failed.failed("Palette.act", PresetFileFailure::Denied), &words, &Default::default(), &format);
    assert!(error.edit.is_none() && error.report.is_none());
    assert_eq!(error.status.expect("a write failure is reported").tone, craft_theme::variant::Tone::Bad);
    let late = SwatchesPanel::apply_file(&mut state, &failed.saved("Palette.act").unwrap(), &words, &Default::default(), &format);
    assert!(late.report.is_none() && late.status.is_none(), "a failed write clears its success notes");

    for command in [SwatchesCommand::Export, SwatchesCommand::ExportExchange] {
        // Cancelling the host's picker sends no Saved event. Its notes must not reach a later ACO or ASE save.
        let abandoned = SwatchesMenu::run_command(&groups, &mut state, SwatchesCommand::ExportAct, RED, &words);
        assert!(abandoned.file.is_some() && abandoned.status.is_none());
        let next = SwatchesMenu::run_command(&groups, &mut state, command, RED, &words);
        assert!(next.edit.is_none() && next.status.is_none());
        let request = next.file.unwrap();
        let PresetFileRequest::Save { file_name, bytes, .. } = &request else { panic!("a save request") };
        let (back, _) = read_swatches(bytes, file_name).unwrap();
        assert_eq!(palette_color_count(&back), palette_color_count(&groups), "{command:?} retains every colour");
        let done = SwatchesPanel::apply_file(&mut state, &request.saved(file_name).unwrap(), &words, &Default::default(), &format);
        let report = done.report.expect("the current export's report");
        assert!(
            !report.notes.iter().any(|note| matches!(note, SwatchNote::Truncated(_) | SwatchNote::ConvertedToRgb(_))),
            "no stale ACT loss notes: {report:?}"
        );
        if command == SwatchesCommand::ExportExchange {
            assert_eq!(back.len(), groups.len(), "ASE retains the groups");
            assert!(done.status.is_none(), "a lossless ASE export has no loss warning");
        }
    }
}

#[trial]
fn default_swatches_fit_the_ten_grays_in_a_narrow_dock_and_still_zoom() {
    let grays = SwatchLibrary::default().groups.into_iter().find(|group| group.name == "Grays").expect("the factory Grays group");
    let groups = vec![grays];
    let names: Vec<_> = swatch_rows(&groups, &SwatchesWords::default()).into_iter().filter_map(|row| row.accessible_name).collect();
    assert_eq!(names.len(), 10);

    let (mut fixture, _) = swatches_rig(groups.clone(), SwatchesState::default());
    fixture.os(Os::Windows).scale(Scale::new(1.25)).room(Vec2::new(220.0, 150.0)).settle();
    let visible_grays =
        |fixture: &Fixture| names.iter().filter_map(|name| fixture.by_label(name).and_then(|tile| fixture.visible(&tile))).collect::<Vec<_>>();
    let defaults = visible_grays(&fixture);
    assert_eq!(defaults.len(), 10, "all ten Grays are visible in the default dock");
    let first = defaults[0].rect;
    assert!(defaults.iter().all(|tile| tile.rect.top() == first.top()), "all ten Grays fit on one row");

    let larger = fixture.by_label("Larger Thumbnails").expect("the larger thumbnail button");
    fixture.click(&larger).settle();
    let after_click = visible_grays(&fixture)[0].rect.width();
    assert!(after_click > first.width(), "the zoom button enlarges the tiles");

    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the thumbnail slider");
    fixture.access(AccessActionKind::Focus, &slider).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(visible_grays(&fixture)[0].rect.width() > after_click, "the slider enlarges the tiles with the keyboard");
    fixture.click(&slider).click(&slider).settle();
    assert_eq!(visible_grays(&fixture)[0].rect.width(), first.width(), "double-click resets to the compact default");

    let mut larger_state = SwatchesState::default();
    larger_state.browser.zoom = 1.75;
    let (mut fixture, _) = swatches_rig(groups, larger_state);
    fixture.room(Vec2::new(220.0, 310.0)).settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the reopened thumbnail slider");
    let shown = fixture.tree().numeric_of(slider.node).expect("the slider's accessible value and range");
    assert_eq!(shown.value, Some(1.75), "a previously chosen larger zoom is still displayed");
    assert_eq!(*shown.range.end(), 5.0, "the larger end of the zoom range stays available");
}

#[trial]
fn a_host_zoom_range_lets_swatches_draw_smaller_than_the_default_floor() {
    use craft_ui::tile_grid::TileZoom;

    let grays = SwatchLibrary::default().groups.into_iter().find(|group| group.name == "Grays").expect("the factory Grays group");
    let groups = vec![grays];
    let first_name = swatch_rows(&groups, &SwatchesWords::default()).into_iter().find_map(|row| row.accessible_name).expect("a named gray swatch");
    let width = |zoom: f64, range: Option<TileZoom>| {
        let mut state = SwatchesState::default();
        state.browser.zoom = zoom;
        let held = Rc::new(RefCell::new(state));
        let groups = groups.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut current = held.borrow().clone();
            let mut panel = SwatchesPanel::new(&groups, Bind::bound(&mut current), RED);
            if let Some(range) = range {
                panel = panel.thumb_range(range);
            }
            let _ = panel.show(ui);
            *held.borrow_mut() = current;
        });
        fixture.room(Vec2::new(320.0, 400.0)).settle();
        let tile = fixture.by_label(&first_name).and_then(|tile| fixture.visible(&tile)).expect("the first gray is visible");
        tile.rect.width()
    };
    let small = TileZoom::bounded(0.25, 5.0, 1.0 / 12.0, 1.0 / 3.0);
    assert!(width(0.25, Some(small)) < width(1.0 / 3.0, Some(small)), "a range that reaches 0.25 draws smaller swatches at 0.25");
    assert_eq!(width(0.1, Some(small)), width(0.25, Some(small)), "a zoom below the host's floor draws at the floor");
    assert_eq!(width(0.25, None), width(1.0 / 3.0, None), "the default range keeps its floor of a third");
}

/// Through the panel, a selected swatch deleted reports one `Delete`, and a swatch dragged onto another group's header
/// reports one `MoveTo` the host can run; New Swatch from the menu reports an `Add` in the selected swatch's group under
/// the next free numbered name. The slots of multi-swatch moves are checked in library.rs.
#[trial]
fn swatches_panel_reports_each_edit_and_leaves_the_library() {
    let red = SwatchColor::Rgb([1.0, 0.0, 0.0]);
    let blue = SwatchColor::Rgb([0.0, 0.0, 1.0]);
    let entry = |name: &str, color: SwatchColor| craft_color_ui::palette::SwatchEntry::new(name.to_owned(), color);
    let groups = vec![
        SwatchGroup { name: "Basics".to_owned(), entries: vec![entry("Red", red), entry("Color Swatch 1", blue)] },
        SwatchGroup { name: "Other".to_owned(), entries: vec![entry("Blue", blue)] },
    ];
    let (mut fixture, edits) = swatches_rig(groups.clone(), SwatchesState::default());
    let row = fixture.by_label("Red, #ff0000").expect("the Red swatch is named with its value");
    fixture.click(&row).settle();
    assert!(edits.borrow().is_empty(), "a click selects and uses, it edits nothing: {:?}", edits.borrow());
    fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert_eq!(*edits.borrow(), [SwatchEdit::delete("Red".to_owned())], "one resolved edit, once");

    let (mut fixture, edits) = swatches_rig(groups.clone(), SwatchesState::default());
    let row = fixture.by_label("Red, #ff0000").expect("the Red swatch");
    let header = fixture.by_label("Other").expect("the Other group's header").center();
    fixture.drag(&row, header - row.center()).settle();
    let reported = edits.borrow().clone();
    assert_eq!(reported.len(), 1, "one edit for one dragged swatch: {reported:?}");
    assert!(matches!(&reported[0], SwatchEdit::MoveTo { swatch, group, .. } if swatch == "Red" && group == "Other"), "{reported:?}");
    let mut library = SwatchLibrary::new(groups.clone());
    assert!(library.apply(&reported[0]), "the host can run it");
    assert!(library.find("Red").is_some_and(|at| library.groups[at.group].name == "Other"), "Red is in Other");

    let mut state = SwatchesState::default();
    state.selection = Selection::single(SwatchKey::Swatch("Red".to_owned()));
    let made = SwatchesMenu::run_command(&groups, &mut state, SwatchesCommand::NewSwatch, RED, &Default::default());
    assert_eq!(
        made.edit,
        Some(SwatchEdit::add(Some("Basics".to_owned()), "Color Swatch 2".to_owned(), red)),
        "the next free number, in the selected swatch's group, with the foreground"
    );
    assert_eq!(state.rename, Some(SwatchKey::Swatch("Color Swatch 2".to_owned())), "the new swatch opens for renaming");
}

#[trial]
fn an_opted_in_panel_reports_one_edit_for_a_drag_of_two_swatches() {
    use craft_ui::contract::SelectMode;

    let entry = |name: &str, color| SwatchEntry::new(name.to_owned(), SwatchColor::Rgb(color));
    let groups = vec![
        SwatchGroup { name: "Basics".into(), entries: vec![entry("Red", [1.0, 0.0, 0.0]), entry("Blue", [0.0, 0.0, 1.0])] },
        SwatchGroup { name: "Other".into(), entries: vec![entry("Green", [0.0, 1.0, 0.0])] },
    ];
    let shown = groups.clone();
    let edits = Rc::new(RefCell::new(Vec::new()));
    let seen = edits.clone();
    let mut state = SwatchesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let out = SwatchesPanel::new(&shown, Bind::bound(&mut state), RED).select(SelectMode::Multi).bulk_reorders(2).show(ui);
        seen.borrow_mut().extend(out.edits);
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();

    let red = fixture.by_label("Red, #ff0000").expect("the Red swatch");
    let blue = fixture.by_label("Blue, #0000ff").expect("the Blue swatch");
    let target = fixture.by_label("Other").expect("the destination group").center();
    fixture.click(&red).hold(Modifiers::COMMAND).click(&blue).hold(Modifiers::NONE).settle();
    fixture.drag(&red, target - red.center()).settle();

    let reported = edits.borrow();
    assert!(matches!(&reported[..], [SwatchEdit::Reorder(_)]), "one bulk edit from the drag: {reported:?}");
    let mut result = SwatchLibrary::new(groups);
    assert!(result.apply(&reported[0]));
    assert!(result.groups[0].entries.is_empty());
    let names: Vec<_> = result.groups[1].entries.iter().map(|swatch| swatch.name.as_str()).collect();
    let moved = names.windows(2).find(|pair| *pair == ["Red", "Blue"]);
    assert!(moved.is_some(), "the swatches stay together in the destination group: {names:?}");
}

#[trial]
fn a_mixed_swatches_selection_rejects_reorder_and_deletes_each_entry_once() {
    use craft_ui::contract::SelectMode;

    let entry = |name: &str, color| craft_color_ui::palette::SwatchEntry::new(name.to_owned(), SwatchColor::Rgb(color));
    let groups = vec![
        SwatchGroup { name: "Basics".to_owned(), entries: vec![entry("Red", [1.0, 0.0, 0.0])] },
        SwatchGroup { name: "Other".to_owned(), entries: vec![entry("Blue", [0.0, 0.0, 1.0])] },
    ];
    let state = Rc::new(RefCell::new(SwatchesState::default()));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let reorders = Rc::new(Cell::new(0));
    let (seen, moves, held) = (edits.clone(), reorders.clone(), state.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = SwatchesPanel::new(&groups, Bind::bound(&mut *held.borrow_mut()), RED).select(SelectMode::Multi).select_groups(true).show(ui);
        seen.borrow_mut().extend(out.edits);
        for event in out.events {
            if matches!(event, craft_ui::patterns::presets::PresetEvent::Reorder(_)) {
                moves.set(moves.get() + 1);
            }
        }
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();
    let group = |name: &str| {
        let tree = fixture.tree();
        tree.with_role(Role::LIST_BOX_OPTION)
            .into_iter()
            .find(|&key| tree.name_of(key).is_some_and(|label| label == name || label.starts_with(&format!("{name},"))))
            .and_then(|key| fixture.target(key))
            .unwrap_or_else(|| panic!("the {name} group"))
    };
    let basics = group("Basics");
    let red = fixture.by_label("Red, #ff0000").expect("the Red swatch");
    let blue = fixture.by_label("Blue, #0000ff").expect("the Blue swatch");
    let other = group("Other");
    fixture.click(&basics).hold(Modifiers::COMMAND).click(&red).click(&blue).hold(Modifiers::NONE).settle();
    let keys = [SwatchKey::Group("Basics".to_owned()), SwatchKey::Swatch("Red".to_owned()), SwatchKey::Swatch("Blue".to_owned())];
    assert_eq!(state.borrow().selection.items, keys, "the group and swatch keys are selected together");
    fixture.drag(&red, other.center() - red.center()).settle();
    assert!(edits.borrow().is_empty());
    assert_eq!(reorders.get(), 0, "the swatch source refuses a mixed reorder");
    fixture.key(Key::Delete, Modifiers::NONE).settle();
    let reported = edits.borrow();
    assert_eq!(reported.len(), 2, "the group delete already includes Red: {reported:?}");
    assert!(reported.contains(&SwatchEdit::DeleteGroup { group: "Basics".to_owned() }));
    assert!(reported.contains(&SwatchEdit::delete("Blue".to_owned())));
}

/// A group with an empty name holds the swatches outside every group: they show at the top with no header, so no
/// heading or disclosure button of the panel is left without a name, and a named group keeps its header.
#[trial]
fn swatches_outside_every_group_show_without_a_header() {
    let entry = |name: &str, rgb: [f32; 3]| craft_color_ui::palette::SwatchEntry::new(name.to_owned(), SwatchColor::Rgb(rgb));
    let groups = vec![
        SwatchGroup { name: String::new(), entries: vec![entry("Red", [1.0, 0.0, 0.0]), entry("Blue", [0.0, 0.0, 1.0])] },
        SwatchGroup { name: "Other".to_owned(), entries: vec![entry("Green", [0.0, 1.0, 0.0])] },
    ];
    let (fixture, _) = swatches_rig(groups, SwatchesState::default());
    let tree = fixture.tree();
    let unnamed: Vec<_> = tree
        .keys()
        .into_iter()
        .filter(|&key| matches!(tree.role_of(key), Some(Role::HEADING | Role::BUTTON)))
        .filter(|&key| tree.name_of(key).is_none_or(|name| name.is_empty() || name.starts_with(',')))
        .map(|key| (tree.role_of(key), tree.name_of(key), tree.bounds_of(key)))
        .collect();
    assert!(unnamed.is_empty(), "every heading and button is named, starting with a label: {unnamed:?}");
    assert!(fixture.by_label("Red, #ff0000").is_some(), "the ungrouped swatches show");
    let headings: Vec<_> = tree.with_role(Role::HEADING).into_iter().filter_map(|key| tree.name_of(key)).collect();
    assert!(headings.iter().any(|name| name.starts_with("Other")), "a named group keeps its header: {headings:?}");
}

#[trial]
fn a_swatches_folder_picks_its_group_and_opens_only_that_groups_rows() {
    use craft_ui::patterns::presets::{PresetEvent, PresetView};

    for view in [PresetView::Grid, PresetView::List] {
        let entry = |name: &str| SwatchEntry::new(name.to_owned(), SwatchColor::Rgb([1.0, 0.0, 0.0]));
        let groups = vec![
            SwatchGroup { name: String::new(), entries: vec![entry("Root Red")] },
            SwatchGroup { name: "First".to_owned(), entries: vec![entry("Inside Red")] },
            SwatchGroup { name: "Second".to_owned(), entries: vec![entry("Other Red")] },
        ];
        let mut state = SwatchesState::default();
        state.browser.view = view;
        let open = Rc::new(Cell::new(false));
        let picked = Rc::new(RefCell::new(Vec::new()));
        let (scope, events) = (Rc::clone(&open), Rc::clone(&picked));
        let mut fixture = Fixture::new(move |ui| {
            let out = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED).folder_navigation(scope.get().then_some("First")).show(ui);
            for event in out.events {
                match event {
                    PresetEvent::Select { key: SwatchKey::Group(name), .. } | PresetEvent::Activate { key: SwatchKey::Group(name), .. } => {
                        scope.set(name == "First");
                        events.borrow_mut().push(name);
                    }
                    _ => {}
                }
            }
        });
        fixture.room(Vec2::new(320.0, 400.0)).settle();
        assert!(fixture.by_label("Root Red, #ff0000").is_some(), "{view:?}: the root swatch shows");
        assert!(fixture.by_label("Inside Red, #ff0000").is_none(), "{view:?}: the folder's swatches stay hidden");
        let first = fixture.by_label("First, 1 preset").expect("a named, selectable folder with its count");
        if view == PresetView::Grid {
            fixture.click(&first).settle();
        } else {
            fixture.access(AccessActionKind::Focus, &first).key(Key::Enter, Modifiers::NONE).settle();
        }
        assert_eq!(*picked.borrow(), ["First"], "{view:?}: opening reports the group key once");
        assert!(fixture.by_label("Inside Red, #ff0000").is_some(), "{view:?}: the opened folder shows its swatches");
        assert!(fixture.by_label("Root Red, #ff0000").is_none() && fixture.by_label("Other Red, #ff0000").is_none());
    }
}

#[trial]
fn a_swatch_dropped_on_a_folder_reaches_the_host_as_an_onto_drop() {
    use craft_ui::contract::{DropAt, DropPlace, ListDrag};
    use craft_ui::patterns::presets::{PresetEvent, PresetView};

    #[derive(Clone)]
    struct DraggedSwatch(String);

    for view in [PresetView::Grid, PresetView::List] {
        let red = SwatchEntry::new("Red", SwatchColor::Rgb([1.0, 0.0, 0.0]));
        let groups = vec![SwatchGroup { name: String::new(), entries: vec![red] }, SwatchGroup { name: "Basics".to_owned(), entries: Vec::new() }];
        let mut state = SwatchesState::default();
        state.browser.view = view;
        let received = Rc::new(RefCell::new(Vec::new()));
        let drops = Rc::clone(&received);
        let mut fixture = Fixture::new(move |ui| {
            let out = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED)
                .folder_navigation(None)
                .drag_payload(|drag: &ListDrag<SwatchKey>| match &drag.grabbed {
                    SwatchKey::Swatch(name) => Some(DraggedSwatch(name.clone())),
                    _ => None,
                })
                .takes_drop::<DraggedSwatch>(DropPlace::Onto, |_, at| matches!(at, DropAt::Onto(SwatchKey::Group(_))))
                .show(ui);
            for event in out.events {
                if let PresetEvent::Dropped { at: DropAt::Onto(SwatchKey::Group(group)), payload, .. } = event
                    && let Some(swatch) = payload.get::<DraggedSwatch>()
                {
                    drops.borrow_mut().push((swatch.0.clone(), group));
                }
            }
        });
        fixture.room(Vec2::new(480.0, 400.0)).settle();
        let red = fixture.by_label("Red, #ff0000").expect("the root swatch");
        let folder = fixture.by_label("Basics, 0 presets").expect("the foldout's target");
        fixture.drag(&red, folder.center() - red.center()).settle();
        assert_eq!(*received.borrow(), [("Red".to_owned(), "Basics".to_owned())], "{view:?}: a folder accepts the swatch");
    }
}

#[trial]
fn swatches_search_keeps_the_children_of_a_matching_group() {
    use craft_ui::patterns::presets::PresetView;
    use std::collections::BTreeMap;

    for open_folder in [false, true] {
        for query in ["Grays", "Translated group"] {
            let groups = [
                SwatchGroup { name: "Grays".into(), entries: vec![SwatchEntry::new("Studio Ink", SwatchColor::Rgb([1.0, 0.0, 0.0]))] },
                SwatchGroup { name: "Other colors".into(), entries: vec![SwatchEntry::new("Other Ink", SwatchColor::Rgb([0.0, 0.0, 1.0]))] },
            ];
            let labels = BTreeMap::from([(SwatchKey::Group("Grays".into()), "Translated group".to_owned())]);
            let mut state = SwatchesState::default();
            state.browser.view = PresetView::List;
            state.browser.filter = query.to_owned();
            let mut fixture = Fixture::new(move |ui| {
                let panel = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED).labels(&labels).search(true);
                let panel = if open_folder { panel.folder_navigation(Some("Grays")) } else { panel };
                let _ = panel.show(ui);
            });
            fixture.room(Vec2::new(480.0, 400.0)).settle();
            assert!(fixture.by_label("Studio Ink, #ff0000").is_some(), "{query}, folder {open_folder}");
            assert!(fixture.by_label("Other Ink, #0000ff").is_none(), "{query}, folder {open_folder}");
        }
    }
}

#[trial]
fn a_swatches_folder_footer_deletes_only_rows_in_the_current_group() {
    use craft_ui::contract::SelectMode;
    use craft_ui::patterns::presets::{PresetEvent, PresetView};

    let groups = [SwatchGroup { name: "Basics".to_owned(), entries: vec![SwatchEntry::new("Red", SwatchColor::Rgb([1.0, 0.0, 0.0]))] }];
    let mut state = SwatchesState::default();
    state.browser.view = PresetView::List;
    let open = Rc::new(Cell::new(false));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (scope, reported) = (Rc::clone(&open), Rc::clone(&edits));
    let mut fixture = Fixture::new(move |ui| {
        let out = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED)
            .select(SelectMode::Multi)
            .folder_navigation(scope.get().then_some("Basics"))
            .show(ui);
        if out.events.iter().any(|event| matches!(event, PresetEvent::Select { key: SwatchKey::Group(name), .. } if name == "Basics")) {
            scope.set(true);
        }
        reported.borrow_mut().extend(out.edits);
    });
    fixture.room(Vec2::new(480.0, 400.0)).settle();
    let group = fixture.by_label("Basics, 1 preset").expect("the folder");
    fixture.click(&group).settle();
    let delete = fixture.by_label("Delete").expect("the delete footer button");
    let red = fixture.by_label("Red, #ff0000").expect("the opened folder's swatch");
    assert!(fixture.tree().is_disabled_key(delete.node), "the folder itself is outside the current view");
    fixture.click(&delete).settle();
    assert!(edits.borrow().is_empty(), "clicking a disabled Delete emits no edit");

    fixture.hold(Modifiers::COMMAND).click(&red).hold(Modifiers::NONE).settle();
    let delete = fixture.by_label("Delete").expect("the enabled delete footer button");
    assert!(!fixture.tree().is_disabled_key(delete.node));
    fixture.click(&delete).settle();
    assert_eq!(*edits.borrow(), [SwatchEdit::delete("Red".to_owned())]);
}

#[trial]
fn a_swatches_folder_drag_reports_the_same_move_in_events_and_edits() {
    use craft_ui::patterns::presets::{PresetEvent, PresetView};

    let group = |name: &str, swatches: &[&str]| SwatchGroup {
        name: name.to_owned(),
        entries: swatches.iter().map(|swatch| SwatchEntry::new(*swatch, SwatchColor::Gray(0.5))).collect(),
    };
    let groups = vec![group("A", &["A1", "A2"]), group("B", &["B1"]), group("C", &["C1"]), group("D", &["D1"])];
    let shown = groups.clone();
    let mut state = SwatchesState::default();
    state.browser.view = PresetView::List;
    let actions = Rc::new(RefCell::new((Vec::new(), Vec::new())));
    let seen = Rc::clone(&actions);
    let mut fixture = Fixture::new(move |ui| {
        let out = SwatchesPanel::new(&shown, Bind::bound(&mut state), RED).folder_navigation(None).show(ui);
        let mut seen = seen.borrow_mut();
        seen.0.extend(out.edits);
        seen.1.extend(out.events.into_iter().filter_map(|event| match event {
            PresetEvent::Reorder(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => Some(after),
            _ => None,
        }));
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();
    let from = fixture.by_label("D, 1 preset").expect("the D folder");
    let c = fixture.by_label("C, 1 preset").expect("the C folder");
    let to = egui::pos2(c.center().x, c.rect.top() + 1.0);
    fixture.drag(&from, to - from.center()).settle();

    let (edits, events) = &*actions.borrow();
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(events.len(), 1, "{events:?}");
    let mut via_edits = SwatchLibrary::new(groups);
    let mut via_events = via_edits.clone();
    assert!(via_edits.apply(&edits[0]) && via_events.apply_reorder(&events[0]));
    assert_eq!(via_edits, via_events);
    assert_eq!(via_events.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["A", "B", "D", "C"]);
}

/// Tb-8 (5): a click uses any swatch, as production applied every one: a colour swatch reports its colour, and a
/// gradient, pattern or None swatch reports where it is with no colour, for the host to apply its paint. The panel
/// reported only colour swatches.
#[trial]
fn a_click_uses_every_kind_of_swatch() {
    use craft_color_ui::palette::{SwatchEntry, SwatchPaint};
    let groups = vec![SwatchGroup {
        name: "Basics".to_owned(),
        entries: vec![
            SwatchEntry::new("Red".to_owned(), SwatchColor::Rgb([1.0, 0.0, 0.0])),
            SwatchEntry::with_paint("Fade", SwatchPaint::Gradient),
            SwatchEntry::with_paint("Dots", SwatchPaint::Pattern),
            SwatchEntry::with_paint("None", SwatchPaint::None),
        ],
    }];
    let used = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&used);
    let mut state = SwatchesState::default();
    let shown = groups.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = SwatchesPanel::new(&shown, Bind::bound(&mut state), RED).show(ui);
        seen.borrow_mut().extend(out.used.map(|(at, color, _)| (at.index, color.is_some())));
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();
    for name in ["Red, #ff0000", "Fade", "Dots", "None, No Color"] {
        let swatch = fixture.by_label(name).expect("the swatch");
        fixture.click(&swatch).settle();
    }
    assert_eq!(*used.borrow(), [(0, true), (1, false), (2, false), (3, false)], "each click uses its swatch, a colour only where it holds one");
}

/// `count` entries of a colour table, each named by its index.
/// A swatch dragged out of the panel carries the host's payload to the host's drop target (the app's paint, which a
/// gradient's stops take), and the panel's own drag still moves a swatch onto another group.
#[trial]
fn a_dragged_swatch_carries_the_hosts_payload_beside_the_panels_own_move() {
    use craft_ui::contract::{ListDrag, ShowContainer as _};
    use craft_ui::display::Text;
    use craft_ui::sections::DropAction;
    use egui::{Pos2, Rect, UiBuilder};
    #[derive(Clone, Debug, PartialEq)]
    struct Paint(String);
    const PANEL: Rect = Rect { min: Pos2::new(0.0, 0.0), max: Pos2::new(320.0, 300.0) };
    const TARGET: Rect = Rect { min: Pos2::new(0.0, 320.0), max: Pos2::new(320.0, 400.0) };
    let entry = |name: &str| craft_color_ui::palette::SwatchEntry::new(name.to_owned(), SwatchColor::Rgb([1.0, 0.0, 0.0]));
    let groups = vec![
        SwatchGroup { name: "Basics".to_owned(), entries: vec![entry("Red"), entry("Rose")] },
        SwatchGroup { name: "Other".to_owned(), entries: vec![entry("Blue")] },
    ];
    let edits = Rc::new(RefCell::new(Vec::new()));
    let dropped = Rc::new(RefCell::new(Vec::new()));
    let (seen, taken) = (Rc::clone(&edits), Rc::clone(&dropped));
    let mut state = SwatchesState::default();
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(PANEL), |ui| {
            let out = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED)
                .drag_payload(|drag: &ListDrag<SwatchKey>| match &drag.grabbed {
                    SwatchKey::Swatch(name) => Some(Paint(name.clone())),
                    _ => None,
                })
                .show(ui);
            seen.borrow_mut().extend(out.edits);
        });
        ui.scope_builder(UiBuilder::new().max_rect(TARGET), |ui| {
            let out = DropAction::<Paint>::new(|_| true).show(ui, |ui, _| {
                Text::new("Gradient").show(ui);
            });
            taken.borrow_mut().extend(out.output.dropped);
        });
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();
    let red = fixture.by_label("Red, #ff0000").expect("the Red swatch").center();
    let other = fixture.by_label("Other").expect("the Other group's header").center();
    fixture.drag_at(red, other - red);
    fixture.settle();
    let reported = edits.borrow().clone();
    assert!(matches!(&reported[..], [SwatchEdit::MoveTo { swatch, group, .. }] if swatch == "Red" && group == "Other"), "{reported:?}");
    assert!(dropped.borrow().is_empty(), "the move within the panel reaches no host target");

    let rose = fixture.by_label("Rose, #ff0000").expect("the Rose swatch").center();
    let target = fixture.by_label("Gradient").expect("the host's drop target").center();
    fixture.drag_at(rose, target - rose);
    fixture.settle();
    assert_eq!(*dropped.borrow(), [Paint("Rose".to_owned())], "the host's target takes the swatch's paint");
    assert_eq!(edits.borrow().len(), 1, "a drop outside the panel edits nothing: {:?}", edits.borrow());
}

#[trial]
fn swatches_keep_both_host_drop_places() {
    use craft_color_ui::palette::SwatchEntry;
    use craft_ui::contract::{DropAt, DropPlace, ListDrag, ShowCollection as _};
    use craft_ui::list::{List, ListRow};
    use craft_ui::patterns::presets::{PresetEvent, PresetView};
    use egui::{Pos2, Rect, UiBuilder};

    #[derive(Clone)]
    struct Art;

    const SWATCHES: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(300.0, 300.0) };
    const LAYERS: Rect = Rect { min: Pos2::new(320.0, 0.0), max: Pos2::new(460.0, 120.0) };
    let groups = vec![SwatchGroup {
        name: String::new(),
        entries: vec![SwatchEntry::new("Red", SwatchColor::Rgb([1.0, 0.0, 0.0])), SwatchEntry::new("Blue", SwatchColor::Rgb([0.0, 0.0, 1.0]))],
    }];
    let received = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&received);
    let mut state = SwatchesState::default();
    state.browser.view = PresetView::List;
    let mut fixture = Fixture::new(move |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(LAYERS), |ui| {
            let ids = [7_u32];
            let source = craft_behavior::keyed(&ids, |id: &u32| *id);
            List::<u32>::new("Layers").drag_payload(|_: &ListDrag<u32>| Some(Art)).show_items(ui, &source, &mut |_, _| ListRow::new("Art"));
        });
        ui.scope_builder(UiBuilder::new().max_rect(SWATCHES), |ui| {
            let out = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED)
                .takes_drop::<Art>(DropPlace::Between, |_, _| true)
                .takes_drop::<Art>(DropPlace::Onto, |_, _| true)
                .show(ui);
            seen.borrow_mut().extend(
                out.events
                    .into_iter()
                    .filter_map(|event| if let PresetEvent::Dropped { at, payload, .. } = event { payload.get::<Art>().map(|_| at) } else { None }),
            );
        });
    });
    fixture.room(Vec2::new(480.0, 320.0)).settle();
    let blue = fixture.by_label("Blue, #0000ff").expect("the Blue swatch").rect;
    let gap = Pos2::new(blue.center().x, blue.min.y + 2.0);
    for to in [gap, blue.center()] {
        let from = fixture.by_label("Art").expect("the layer row").center();
        fixture.drag_at(from, to - from).settle();
    }
    let blue = SwatchKey::Swatch("Blue".into());
    assert_eq!(*received.borrow(), [DropAt::gap(Some(blue.clone()), 1), DropAt::Onto(blue)]);
}

/// A panel shown for one document after another keeps a rename left open with its document: the other document's
/// swatch of the same name opens no field, and Enter there renames nothing.
#[trial]
fn a_rename_left_open_stays_with_its_document() {
    let entry = |name: &str| craft_color_ui::palette::SwatchEntry::new(name.to_owned(), SwatchColor::Rgb([1.0, 0.0, 0.0]));
    let groups = vec![SwatchGroup { name: "Basics".to_owned(), entries: vec![entry("Red"), entry("Rose")] }];
    let document = Rc::new(Cell::new(1_u32));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (Rc::clone(&document), Rc::clone(&edits));
    let mut state = SwatchesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let out = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED).document(shown.get()).show(ui);
        seen.borrow_mut().extend(out.edits);
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();
    let red = fixture.by_label("Red, #ff0000").expect("the Red swatch");
    fixture.click(&red).key(Key::F2, Modifiers::NONE).type_text("X").settle();
    let typed = |fixture: &Fixture, text: &str| {
        let tree = fixture.tree();
        tree.keys().into_iter().any(|key| tree.value_of(key) == Some(text))
    };
    assert!(typed(&fixture, "X"), "the rename field is open in the first document");
    document.set(2);
    fixture.settle();
    fixture.type_text("Y").key(Key::Enter, Modifiers::NONE).settle();
    assert!(!edits.borrow().iter().any(|edit| matches!(edit, SwatchEdit::Rename { .. })), "nothing is renamed: {:?}", edits.borrow());
}

/// A panel in a popover, which takes its width from its content, with `columns` set is as tall as its swatches at
/// that width: the popover ends well above the bottom of a tall window, and a taller window does not make it taller.
#[trial]
fn a_swatches_popover_with_columns_is_as_tall_as_its_swatches() {
    use craft_ui::popover::Popover;
    let entries = (0..60_u8).map(|i| SwatchEntry::new(format!("Swatch {i}"), SwatchColor::Rgb([f32::from(i) / 60.0, 0.5, 0.5]))).collect();
    let groups = vec![SwatchGroup { name: "Basics".to_owned(), entries }];
    let mut state = SwatchesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Swatches").show(ui).response;
        let _ = Popover::new("Swatch popover", Bind::given(true)).opened_by(&opener).collection_body().show(ui, |ui, _| {
            let _ = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED).columns(8).show(ui);
        });
    });
    let popover = |fixture: &Fixture| {
        let tree = fixture.tree();
        fixture.by_role(Role::DIALOG).into_iter().find(|t| tree.name_of(t.node) == Some("Swatch popover")).map(|t| t.rect)
    };
    let mut heights = Vec::new();
    for tall in [900.0, 1800.0] {
        fixture.room(Vec2::new(600.0, tall)).settle();
        let rect = popover(&fixture).expect("the popover shows");
        assert!(rect.bottom() < tall / 2.0, "the popover {rect:?} ends well above the bottom of a window {tall} tall");
        heights.push(rect.height());
    }
    assert!((heights[0] - heights[1]).abs() < 1.0, "a taller window leaves the popover's height alone: {heights:?}");
}

/// With the host's tools at the start, the panel shows them, the view buttons at the end of the same row, the host's
/// band under that row and the swatches under the band, in either reading direction, and the band's controls work.
#[trial]
fn a_host_band_stands_between_the_toolbar_and_the_swatches() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let groups = vec![SwatchGroup { name: String::new(), entries: vec![SwatchEntry::new("Red", SwatchColor::Rgb([1.0, 0.0, 0.0]))] }];
        let clicks = Rc::new(Cell::new(0));
        let counted = Rc::clone(&clicks);
        let mut state = SwatchesState::default();
        let mut fixture = Fixture::new(move |ui| {
            let _ = SwatchesPanel::new(&groups, Bind::bound(&mut state), RED)
                .search(false)
                .tools(|ui| {
                    Button::new("Host Tool").show(ui);
                })
                .tools_at_start(true)
                .band(|ui| {
                    if Button::new("Host Band").show(ui).clicked() {
                        counted.set(counted.get() + 1);
                    }
                })
                .show(ui);
        });
        fixture.direction(direction).room(Vec2::new(320.0, 300.0)).settle();
        let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows")).rect;
        let (tool, grid, list, band, red) = (rect("Host Tool"), rect("Grid View"), rect("List View"), rect("Host Band"), rect("Red, #ff0000"));
        assert!(tool.y_range().contains(grid.center().y), "{direction:?}: the view buttons share the tool's row: {tool:?}, {grid:?}");
        assert!(band.top() >= tool.bottom().max(grid.bottom()), "{direction:?}: the band {band:?} is under the toolbar");
        assert!(red.top() >= band.bottom(), "{direction:?}: the swatches {red:?} are under the band {band:?}");
        let follows = |next: egui::Rect, first: egui::Rect| match direction {
            Direction::Rtl => next.right() <= first.left(),
            _ => next.left() >= first.right(),
        };
        let after = follows(grid, tool) && follows(list, grid);
        assert!(after, "{direction:?}: the tool leads and the view buttons follow: {tool:?}, {grid:?}, {list:?}");
        let target = fixture.by_label("Host Band").expect("the band's button");
        fixture.click(&target).settle();
        assert_eq!(clicks.get(), 1, "{direction:?}: a click on the band reaches the host once");
    }
}

#[trial]
fn opt_in_reports_only_rejected_swatch_and_group_renames() {
    use craft_ui::patterns::presets::{PresetEvent, PresetView};

    let entry = |name: &str| craft_color_ui::palette::SwatchEntry::new(name.to_owned(), SwatchColor::Rgb([1.0, 0.0, 0.0]));
    let groups = vec![
        SwatchGroup { name: "Basics".to_owned(), entries: vec![entry("Red"), entry("Rose")] },
        SwatchGroup { name: "Other".to_owned(), entries: Vec::new() },
    ];
    let red = SwatchKey::Swatch("Red".to_owned());
    let basics = SwatchKey::Group("Basics".to_owned());
    for (opt_in, key, name, accepted) in [
        (false, &red, "Rose", false),
        (false, &basics, "Other", false),
        (true, &red, "Rose", false),
        (true, &basics, "Other", false),
        (true, &red, " Red ", false),
        (true, &red, "Red", false),
        (true, &basics, "Basics", false),
        (true, &red, "Coral", true),
        (true, &basics, "Favorites", true),
    ] {
        let mut start = SwatchesState::default();
        start.browser.view = PresetView::List;
        let state = Rc::new(RefCell::new(start));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let renames = Rc::new(RefCell::new(Vec::new()));
        let (held, seen_edits, seen_renames) = (Rc::clone(&state), Rc::clone(&edits), Rc::clone(&renames));
        let groups = groups.clone();
        let translated = matches!(name, "Red" | "Basics");
        let labels = std::collections::BTreeMap::from([(red.clone(), "Translated Red".into()), (basics.clone(), "Translated Basics".into())]);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = held.borrow_mut();
            let mut panel = SwatchesPanel::new(&groups, Bind::bound(&mut *current), RED);
            if translated {
                panel = panel.labels(&labels);
            }
            if opt_in {
                panel = panel.report_invalid_renames(true);
            }
            let out = panel.show(ui);
            seen_edits.borrow_mut().extend(out.edits);
            seen_renames.borrow_mut().extend(out.events.into_iter().filter_map(|event| match event {
                PresetEvent::Rename { key, text, .. } => Some((key, text)),
                _ => None,
            }));
        });
        fixture.room(Vec2::new(320.0, 400.0)).settle();
        let label = match (key == &red, translated) {
            (true, false) => "Red",
            (false, false) => "Basics",
            (true, true) => "Translated Red",
            (false, true) => "Translated Basics",
        };
        let tree = fixture.tree();
        let row = tree
            .with_role(Role::TREE_ITEM)
            .into_iter()
            .find(|&node| tree.name_of(node).is_some_and(|actual| actual == label || actual.starts_with(&format!("{label},"))))
            .and_then(|node| fixture.target(node))
            .unwrap_or_else(|| {
                panic!("the {label} row is shown, names: {:?}", tree.keys().into_iter().filter_map(|key| tree.name_of(key)).collect::<Vec<_>>())
            });
        fixture.click(&row).key(Key::F2, Modifiers::NONE).type_text(name).settle();
        let tree = fixture.tree();
        assert!(tree.keys().into_iter().any(|key| tree.value_of(key) == Some(name)), "the rename field shows {name}");
        let selection = state.borrow().selection.clone();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let rejected = opt_in && matches!(name, "Rose" | "Other");
        if rejected {
            assert_eq!(*renames.borrow(), [(key.clone(), name.to_owned())]);
        } else {
            assert!(renames.borrow().is_empty(), "{name}");
        }
        if accepted {
            let reported = edits.borrow();
            assert!(
                match &reported[..] {
                    [SwatchEdit::Rename { swatch, name: new }] => key == &SwatchKey::Swatch(swatch.clone()) && new == name,
                    [SwatchEdit::RenameGroup { group, name: new }] => key == &SwatchKey::Group(group.clone()) && new == name,
                    _ => false,
                },
                "{name}: {reported:?}",
            );
        } else {
            assert!(edits.borrow().is_empty(), "{name}");
            assert_eq!(state.borrow().selection, selection, "{name}");
        }
    }
}

fn table_entries(count: usize) -> Vec<(Label, Srgba)> {
    (0..count).map(|i| (Label::from(format!("Index {i}")), Srgba::rgb(i as f32 / count as f32, 0.5, 0.25))).collect()
}

/// The component runs of a settled pass of a table of `count` entries.
fn settled_table_runs(count: usize) -> u32 {
    let entries = table_entries(count);
    let mut fixture = Fixture::new(move |ui| {
        let _ = SwatchTable::new("Color Table", &entries).per_row(8).show_all(ui);
    });
    fixture.room(Vec2::new(400.0, 400.0)).settle().idle(1);
    craft_ui::testing::last_pass_runs(fixture.ctx()).iter().map(|(_, runs)| runs).sum()
}

/// A table's cells are members of its run: a settled pass runs as many components for 64 cells as for 4.
#[trial]
fn a_swatch_table_runs_as_many_components_for_many_cells_as_for_few() {
    let (few, many) = (settled_table_runs(4), settled_table_runs(64));
    assert!(few > 0, "the table runs");
    assert_eq!(few, many, "the runs grow with the cells: {few} for 4 cells, {many} for 64");
}

/// A spanning table of 4 cells to a row: the cells of a row cover the table's width edge to edge, each next to the one
/// before without overlap, and the second row starts under the first.
#[trial]
fn a_spanning_swatch_table_divides_its_width_among_a_rows_cells() {
    let entries = table_entries(8);
    let mut fixture = Fixture::new(move |ui| {
        let _ = SwatchTable::new("Color Table", &entries).per_row(4).span(true).show_all(ui);
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    let table = fixture.by_role(Role::LIST_BOX).first().expect("the table").rect;
    let cell = |i: usize| fixture.by_label(&format!("Index {i}")).unwrap_or_else(|| panic!("cell {i}")).rect;
    let row: Vec<_> = (0..4).map(cell).collect();
    assert!((row[0].left() - table.left()).abs() < 0.5, "the first cell starts at the table's edge: {row:?} in {table:?}");
    assert!((row[3].right() - table.right()).abs() < 0.5, "the last cell ends at the table's edge: {row:?} in {table:?}");
    for pair in row.windows(2) {
        assert!(pair[1].left() >= pair[0].right() - 0.5 && pair[1].left() <= pair[0].right() + 0.5, "cells touch without overlap: {pair:?}");
    }
    assert!(row[0].width() > row[0].height(), "a spanning cell is wider than the square cell: {:?}", row[0]);
    assert!(cell(4).top() >= row[0].bottom() - 0.5 && (cell(4).left() - row[0].left()).abs() < 0.5, "the fifth cell starts the second row");
}

/// A table's cell is a list box option named by its entry with the colour as its value; a click selects it, and the
/// pointer's rest shows its name.
#[trial]
fn a_swatch_table_cell_reports_its_colour_selects_on_click_and_shows_its_name() {
    let entries: Vec<(Label, Srgba)> = [("Red", RED), ("Blue", BLUE)].into_iter().map(|(name, color)| (Label::from(name), color)).collect();
    let chosen = Rc::new(RefCell::new(Selection::<usize>::default()));
    let held = Rc::clone(&chosen);
    let mut fixture = Fixture::new(move |ui| {
        let mut selection = held.borrow().clone();
        let _ = SwatchTable::new("Color Table", &entries).tips(true).selection(Bind::bound(&mut selection)).show_all(ui);
        *held.borrow_mut() = selection;
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    let options = fixture.by_role(Role::LIST_BOX_OPTION);
    assert_eq!(options.len(), 2, "one option per entry");
    let blue = fixture.by_label("Blue").expect("the Blue cell is named by its entry");
    assert_eq!(fixture.tree().value_of(blue.node), Some(BLUE.to_hex().as_str()), "the cell's value is its colour");
    fixture.click(&blue).settle();
    assert_eq!(chosen.borrow().items, [1], "a click selects the cell");
    let blue = fixture.by_label("Blue").expect("blue");
    assert_eq!(fixture.tree().selected_of(blue.node), Some(true), "the selected cell reports it");
    assert!(!fixture.texts().iter().any(|run| run.text == "Red"), "no tooltip before the rest");
    let red = fixture.by_label("Red").expect("red");
    fixture.frame(vec![moved(red.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Red"), "the pointer's rest on a cell shows its name");
}

/// Whether the Info panel over `measure` shows each of the names "A", "L", "L1", "L2".
fn measure_names(measure: Option<craft_color_ui::ui::InfoMeasure>) -> [bool; 4] {
    let mut fixture = Fixture::new(move |ui| {
        let readings = craft_color_ui::ui::InfoReadings::new().measure(measure.clone()).document(Some([640, 480]));
        let _ = craft_color_ui::ui::InfoPanel::new("Info", &readings).show(ui);
    });
    fixture.settle();
    ["A", "L", "L1", "L2"].map(|name| fixture.by_label(name).is_some())
}

/// The painted run whose text is `text`, without a colon.
fn run(fixture: &Fixture, text: &str) -> egui::Rect {
    fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == text).unwrap_or_else(|| panic!("no run \"{text}\"")).rect
}

#[trial]
fn the_info_panel_shows_rgb_and_cmyk_as_two_aligned_columns() {
    let mut fixture = Fixture::new(|ui| {
        let color = craft_color_ui::ui::InfoColor::from_parts([10, 200, 30], [1, 22, 33, 44]);
        let readings = craft_color_ui::ui::InfoReadings::new().color(Some(color)).document(Some([640, 480]));
        let _ = craft_color_ui::ui::InfoPanel::new("Info", &readings).show(ui);
    });
    fixture.settle();
    let [r, g, b] = ["10", "200", "30"].map(|value| run(&fixture, value));
    let [c, m, y, k] = ["1%", "22%", "33%", "44%"].map(|value| run(&fixture, value));
    assert!(c.left() > r.right().max(g.right()).max(b.right()), "CMYK starts right of RGB: {r:?} {c:?}");
    assert!(r.left() == g.left() && g.left() == b.left(), "the RGB values share a column");
    assert!(c.left() == m.left() && m.left() == y.left() && y.left() == k.left(), "the CMYK values share a column");
    let [rn, gn, bn] = ["R", "G", "B"].map(|name| run(&fixture, name));
    assert!(rn.right() == gn.right() && gn.right() == bn.right(), "the RGB labels end at one x");
    assert!(rn.right() < r.left(), "the labels sit left of their values");
    assert!(fixture.texts().iter().any(|run| run.text == ":"), "a label carries its colon");
}

/// The Info panel over a colour, with its first readout set to `gray`, settled.
fn info_gray(gray: Option<Option<u8>>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let color = craft_color_ui::ui::InfoColor::from_parts([10, 200, 30], [1, 22, 33, 44]);
        let readings = craft_color_ui::ui::InfoReadings::new().color(Some(color)).gray(gray).document(Some([640, 480]));
        let _ = craft_color_ui::ui::InfoPanel::new("Info", &readings).show(ui);
    });
    fixture.settle();
    fixture
}

/// The leftmost painted "K" name of `fixture`.
fn first_k(fixture: &Fixture) -> egui::Rect {
    fixture
        .texts()
        .iter()
        .filter(|run| run.text.trim_end_matches(':') == "K")
        .map(|run| run.rect)
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("a K")
}

/// A gray first readout (Quick Mask's channel) is one K row in the left half, in percent, in place of R, G and B; the
/// CMYK half beside it stays.
#[trial]
fn the_info_panel_shows_a_single_k_first_readout_when_given_a_gray_value() {
    let fixture = info_gray(Some(Some(73)));
    for gone in ["R", "G", "B", "10", "200", "30"] {
        assert!(!fixture.texts().iter().any(|run| run.text.trim_end_matches(':') == gone), "no {gone} in the first readout");
    }
    let names = fixture.texts().iter().filter(|run| run.text.trim_end_matches(':') == "K").count();
    assert_eq!(names, 2, "a K in each half");
    let (k, c, value) = (first_k(&fixture), run(&fixture, "C"), run(&fixture, "73%"));
    assert!(k.right() < c.left(), "the gray K sits in the left half: {k:?} {c:?}");
    assert!(value.left() > k.right() && (value.center().y - k.center().y).abs() < 2.0, "its value sits beside it: {value:?}");
    assert!(value.right() < c.left(), "its value is in the left half: {value:?} {c:?}");
    assert!(fixture.by_label("44%").is_some(), "the CMYK half beside it stays");
    let blank = info_gray(Some(None));
    let k = first_k(&blank);
    let dash =
        blank.texts().iter().any(|run| run.text == "\u{2013}" && run.rect.left() > k.right() && (run.rect.center().y - k.center().y).abs() < 2.0);
    assert!(dash, "off the canvas the gray K shows a dash");
    assert!(info_gray(Some(Some(200))).by_label("100%").is_some(), "a gray value above 100 reads as 100%");
}

/// Without a gray value the first readout stays R, G and B.
#[trial]
fn the_info_panel_keeps_rgb_first_without_a_gray_value() {
    let fixture = info_gray(None);
    for kept in ["R", "G", "B", "10", "200", "30"] {
        assert!(fixture.texts().iter().any(|run| run.text.trim_end_matches(':') == kept), "{kept} shows");
    }
    assert_eq!(fixture.texts().iter().filter(|run| run.text.trim_end_matches(':') == "K").count(), 1, "one K, the CMYK one");
}

#[trial]
fn the_info_panel_shows_the_rulers_measure_while_it_has_one() {
    use craft_color_ui::ui::InfoMeasure;
    assert_eq!(measure_names(Some(InfoMeasure::line("-36.9°", "250.00"))), [true, true, false, false], "a ruler: A and L");
    assert_eq!(measure_names(Some(InfoMeasure::protractor("45.0°", "200.00", "141.42"))), [true, false, true, true], "a protractor: A, L1 and L2");
    assert_eq!(measure_names(Some(InfoMeasure::angle("17.4°"))), [true, false, false, false], "an angle alone: A, no length");
    assert_eq!(measure_names(None), [false; 4], "no ruler, no measure names");
    let mut fixture = Fixture::new(|ui| {
        let readings =
            craft_color_ui::ui::InfoReadings::new().measure(Some(InfoMeasure::protractor("45.0°", "200.00", "141.42"))).document(Some([640, 480]));
        let _ = craft_color_ui::ui::InfoPanel::new("Info", &readings).show(ui);
    });
    fixture.settle();
    for value in ["45.0°", "200.00", "141.42"] {
        assert!(fixture.by_label(value).is_some(), "the protractor's {value} shows");
    }
}

/// The Info panel over white and the palette index `index`, settled.
fn info_runs(index: Option<Option<u8>>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let color = craft_color_ui::ui::InfoColor::from_parts([255, 255, 255], [0, 0, 0, 0]);
        let readings = craft_color_ui::ui::InfoReadings::new().color(Some(color)).index(index).document(Some([640, 480]));
        let _ = craft_color_ui::ui::InfoPanel::new("Info", &readings).show(ui);
    });
    fixture.settle();
    fixture
}

/// An Indexed Color document's palette index shows as an Idx row under R, G and B, its value right of its label; a
/// dash off the canvas.
#[trial]
fn the_info_panel_shows_a_palette_index_under_rgb_when_given_one() {
    let fixture = info_runs(Some(Some(7)));
    let [b, idx, c] = ["B", "Idx", "C"].map(|name| run(&fixture, name));
    let value = run(&fixture, "7");
    assert!(idx.top() > b.top(), "the Idx row sits under B: {b:?} {idx:?}");
    assert!(idx.right() < c.left(), "the Idx row is in the RGB half: {idx:?} {c:?}");
    assert!(value.left() > idx.right() && (value.center().y - idx.center().y).abs() < 2.0, "the index sits beside its label: {value:?}");
    let blank = info_runs(Some(None));
    let idx = run(&blank, "Idx");
    let dash =
        blank.texts().iter().any(|run| run.text == "\u{2013}" && run.rect.left() > idx.right() && (run.rect.center().y - idx.center().y).abs() < 2.0);
    assert!(dash, "off the canvas the Idx row shows a dash");
}

/// Without a palette index the Info panel has no Idx row.
#[trial]
fn the_info_panel_has_no_idx_row_without_a_palette_index() {
    let fixture = info_runs(None);
    assert!(!fixture.texts().iter().any(|run| run.text.trim_end_matches(':') == "Idx"), "no Idx row");
    assert!(fixture.by_label("Idx").is_none(), "no Idx field");
}

/// While a transform box is open its scale, angle and skew take the CMYK half's place, beside the RGB names that keep
/// no values; without it the colour values come back.
#[trial]
fn the_info_panel_shows_a_transforms_scale_angle_and_skew_in_place_of_cmyk() {
    use craft_color_ui::ui::{InfoColor, InfoMeasure, InfoPanel, InfoReadings};

    let painted = |measure: Option<InfoMeasure>| {
        let mut fixture = Fixture::new(move |ui| {
            let color = InfoColor::from_parts([10, 200, 30], [1, 22, 33, 44]);
            let readings = InfoReadings::new().color(Some(color)).measure(measure.clone()).document(Some([640, 480]));
            let _ = InfoPanel::new("Info", &readings).show(ui);
        });
        fixture.room(COLOR_ROOM).settle();
        fixture.texts().iter().map(|run| (run.text.trim_end_matches(':').to_owned(), run.rect)).collect::<Vec<_>>()
    };
    let find = |runs: &[(String, egui::Rect)], text: &str| runs.iter().find(|(run, _)| run == text).map(|(_, rect)| *rect);

    let runs = painted(Some(InfoMeasure::transform(["109.4%", "108.3%"], "10.9°", "-2.5°")));
    let values: Vec<_> =
        ["109.4%", "108.3%", "10.9°", "-2.5°"].iter().map(|text| find(&runs, text).unwrap_or_else(|| panic!("{text} shows"))).collect();
    let r = find(&runs, "R").expect("the RGB names stay");
    assert!(values.iter().all(|value| value.left() > r.right()), "the transform sits right of the RGB names: {values:?} {r:?}");
    assert!(values[2].top() >= values[0].bottom(), "the angle sits below the scale: {values:?}");
    assert!(runs.iter().filter(|(text, _)| text == "H").count() >= 2, "the scale's H and the skew's H both show");
    for hidden in ["10", "200", "30", "1%", "22%", "33%", "44%"] {
        assert!(find(&runs, hidden).is_none(), "{hidden} gives way to the transform");
    }
    let idle = painted(None);
    assert!(find(&idle, "22%").is_some() && find(&idle, "200").is_some(), "without a transform the colour values come back");
    assert!(find(&idle, "10.9°").is_none(), "without a transform no angle shows");
}

/// A click on a harmony wheel's marker reports that marker, as the disc under it does.
#[trial]
fn a_click_on_a_harmony_wheel_marker_reports_it() {
    let colors = [Srgba::rgb(0.86, 0.24, 0.16), Srgba::rgb(0.16, 0.86, 0.24)];
    let clicked = Rc::new(Cell::new(None));
    let seen = Rc::clone(&clicked);
    let mut fixture = Fixture::new(move |ui| {
        let out = HarmonyWheel::new("Harmony", &colors).selected_marker(Some(0)).base(Some(0)).show(ui);
        if let Some(hit) = out.clicked {
            seen.set(Some(hit.marker));
        }
    });
    fixture.settle();
    let marker = fixture.by_label(&colors[1].to_hex()).expect("the second marker is in the tree");
    fixture.click(&marker).idle(1);
    assert_eq!(clicked.get(), Some(Some(1)), "the click names the second marker");
}

/// Whether a filled rectangle inside `target` is painted in `color`.
fn paints(shapes: &[egui::Shape], target: &Target, color: Srgba) -> bool {
    let fill = egui::Color32::from(color);
    shapes.iter().any(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == fill && target.rect.expand(0.5).contains_rect(rect.rect)))
}

/// The color a test host draws in place of any color, as a preview of how it prints.
const DRAWN: Srgba = Srgba::rgb(0.3, 0.35, 0.4);

/// A palette draws the host's colors on its swatches and on its recent row, and a click on either still picks the
/// cell's own color, which stays its accessible value and the color that selects it.
#[trial]
fn a_palette_draws_the_hosts_colors_and_picks_its_own() {
    let reports = Reports::default();
    let out = reports.clone();
    let mut fixture = Fixture::new(move |ui| {
        let swatches = [(Label::from("Outside"), BLUE), (Label::from("Inside"), RED)];
        let palette = SwatchPalette::new("Swatches", Bind::given(BLUE), &swatches).recent("Recent", &RECENT);
        let drawn = |cell| matches!(cell, PaletteCell::Swatch(0) | PaletteCell::Recent(0)).then_some(DRAWN);
        collect(&out, palette.drawn(drawn).show(ui));
    });
    fixture.room(PALETTE_WIDE).settle();
    let shapes = flat(fixture.frame_shapes());
    let recent = RECENT[0].to_hex();
    let [outside, inside, recent] = ["Outside", "Inside", recent.as_str()].map(|name| fixture.by_label(name).expect("the cell is shown"));
    assert!(paints(&shapes, &outside, DRAWN) && !paints(&shapes, &outside, BLUE), "the swatch draws the host's color");
    assert!(paints(&shapes, &inside, RED) && !paints(&shapes, &inside, DRAWN), "a swatch the host gives no color draws its own");
    assert!(paints(&shapes, &recent, DRAWN) && !paints(&shapes, &recent, RECENT[0]), "so does the recent cell");
    assert_eq!(fixture.tree().value_of(outside.node), Some(BLUE.to_hex().as_str()));
    assert_eq!(fixture.tree().selected_of(outside.node), Some(true), "the bound color selects the swatch by its own color");
    fixture.click(&outside).settle();
    fixture.click(&recent).settle();
    let picked: Vec<_> = reports.borrow().picked.iter().map(|color| color.to_rgba()).collect();
    assert_eq!(picked, [BLUE.to_rgba(), RECENT[0].to_rgba()]);
}

/// A Recent Colors chip draws the host's color, stays the selected chip of the edited color and sets its own color; a
/// chip past the end of the host's colors draws its own.
#[trial]
fn a_fill_stroke_recent_chip_draws_the_hosts_color_and_sets_its_own() {
    let edits: Edits = Default::default();
    let seen = Rc::clone(&edits);
    let recent = [BLUE, RECENT[0]];
    let edited = Rc::new(Cell::new(BLUE));
    let shown = Rc::clone(&edited);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = ColorPanelState::default();
        let out = ColorPanel::new(Bind::bound(&mut state), [DRAWN, RED])
            .layout(ColorPanelLayout::FillStroke)
            .edited(Some(PickedColor::rgb(shown.get())))
            .recent(&recent)
            .recent_drawn(&[DRAWN])
            .show(ui);
        seen.borrow_mut().extend(out.edits);
    });
    fixture.room(COLOR_ROOM).settle();
    let shapes = flat(fixture.frame_shapes());
    let [first, second] = recent.map(|color| fixture.by_label(&color.to_hex()).expect("a chip is named by its own hex"));
    assert!(paints(&shapes, &first, DRAWN) && !paints(&shapes, &first, BLUE), "the chip draws the host's color");
    assert!(paints(&shapes, &second, RECENT[0]), "a chip without one draws its own");
    assert_eq!(fixture.tree().selected_of(first.node), Some(true), "the chip of the edited color stays selected");
    edited.set(RED);
    fixture.settle();
    fixture.click(&first).settle();
    let edits = edits.take();
    assert!(
        matches!(edits.as_slice(), [(PanelTarget::Foreground, EditEvent::Set { after, .. })] if after.color.to_rgba() == BLUE.to_rgba()),
        "one Set to the chip's own color: {edits:?}"
    );
}

/// What a test drags from a plain swatch of the Color Guide.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlainDrag(PlainColor);

const PLAIN_SWATCHES: [(&str, PlainColor); 3] = [("None", PlainColor::None), ("Black", PlainColor::Black), ("White", PlainColor::White)];

/// Shows the guide in a panel's body with the test's state and collects plain swatch clicks. White drags nothing.
fn plain_guide(state: &Rc<RefCell<(HarmonyPanelState, HarmonyPicked)>>, plain: &Rc<RefCell<Vec<PlainColor>>>) -> Fixture {
    let (held, seen) = (Rc::clone(state), Rc::clone(plain));
    Fixture::new(move |ui| {
        let mut held = held.borrow_mut();
        let (state, picked) = &mut *held;
        let shown = craft_ui::sections::Panel::new("Color Guide").show(ui, |ui, _| {
            HarmonyPanel::new(Bind::bound(&mut *state), Bind::bound(&mut *picked), RED)
                .plain_colors()
                .plain_payload(|plain| (plain != PlainColor::White).then_some(PlainDrag(plain)))
                .show(ui)
        });
        let Some(out) = shown.inner else { return };
        if let Some(plain) = out.plain {
            assert!(!out.set_base && out.chosen.is_none(), "a plain swatch click reports only the swatch");
            seen.borrow_mut().push(plain);
        }
    })
}

/// A click, or Space on the focused swatch, reports the plain swatch once and leaves the rule and the picked cells as
/// they were.
#[trial]
fn the_color_guides_plain_swatches_report_their_color_and_keep_the_guide() {
    let state = Rc::new(RefCell::new((HarmonyPanelState::default(), HarmonyPicked::default())));
    let plain = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = plain_guide(&state, &plain);
    fixture.room(COLOR_ROOM).settle();
    let grid = fixture.by_label("Variations").expect("the variation grid");
    let cell =
        fixture.by_role(Role::LIST_BOX_OPTION).into_iter().find(|cell| grid.rect.contains(cell.center())).expect("a variation cell inside the grid");
    fixture.click(&cell).settle();
    assert_eq!(state.borrow().1.cells().len(), 1, "the click picks a variation cell");
    let before = state.borrow().clone();
    for (name, color) in PLAIN_SWATCHES {
        let swatch = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} swatch"));
        fixture.click(&swatch).settle();
        assert_eq!(plain.take(), [color], "a click on {name}");
    }
    tab_to(&mut fixture, Modifiers::SHIFT, "Black");
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(plain.take(), [PlainColor::Black], "Shift+Tab from the grid reaches Black, and Space applies it");
    assert_eq!(*state.borrow(), before);
}

/// Presses Tab with `mods` until the focus is on `name`.
fn tab_to(fixture: &mut Fixture, mods: Modifiers, name: &str) {
    for _ in 0..8 {
        fixture.key(Key::Tab, mods);
        if focused_name(fixture).as_deref() == Some(name) {
            return;
        }
    }
    panic!("Tab does not reach {name}");
}

/// With a library limit, None shows its diagonal, Black draws the host's color and White draws its own.
/// All three keep their accessible values.
#[trial]
fn the_color_guides_plain_swatches_draw_the_hosts_colors_and_report_their_own() {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&asked);
    let mut fixture = Fixture::new(move |ui| {
        let (mut state, mut picked) = (HarmonyPanelState::default(), HarmonyPicked::default());
        let library = [BLUE];
        let _ = HarmonyPanel::new(Bind::bound(&mut state), Bind::bound(&mut picked), RED)
            .plain_colors()
            .limit(&library)
            .plain_drawn(|plain| {
                seen.borrow_mut().push(plain);
                (plain == PlainColor::Black).then_some(DRAWN)
            })
            .show(ui);
    });
    fixture.room(COLOR_ROOM).settle();
    let asked = asked.take();
    assert!(asked.contains(&PlainColor::Black) && asked.contains(&PlainColor::White), "the host is asked for Black and White");
    assert!(!asked.contains(&PlainColor::None), "the host is never asked for None");
    let shapes = flat(fixture.frame_shapes());
    let [none, black, white] = ["None", "Black", "White"].map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("the {name} swatch")));
    assert!(has_no_color_diagonal(&shapes, none.rect) && !paints(&shapes, &none, DRAWN), "None shows no color");
    assert!(paints(&shapes, &black, DRAWN), "Black draws the host's color");
    assert!(paints(&shapes, &white, Srgba::rgb(1.0, 1.0, 1.0)), "White draws its own color");
    let tree = fixture.tree();
    assert_eq!([&none, &black, &white].map(|swatch| tree.value_of(swatch.node)), [Some("None"), Some("#000000"), Some("#ffffff")]);
}

/// A plain swatch drags the payload the host gives it; one without a payload starts no drag.
#[trial]
fn the_color_guides_plain_swatches_drag_the_hosts_payload() {
    use craft_ui::runtime::drag;

    let state = Rc::new(RefCell::new((HarmonyPanelState::default(), HarmonyPicked::default())));
    let mut fixture = plain_guide(&state, &Rc::default());
    fixture.room(COLOR_ROOM).settle();
    let by = Vec2::new(0.0, 80.0);
    for (name, carried) in [("None", Some(PlainDrag(PlainColor::None))), ("Black", Some(PlainDrag(PlainColor::Black))), ("White", None)] {
        let from = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} swatch")).center();
        let before = drag::started(fixture.ctx());
        fixture.drag_hold_at(from, by);
        let held = drag::active::<PlainDrag>(fixture.ctx());
        assert_eq!(held.as_deref().copied(), carried, "{name}");
        fixture.release_at(from + by).settle();
        if carried.is_none() {
            assert_eq!(drag::started(fixture.ctx()), before, "{name} starts no drag session");
        }
    }
}

/// The plain swatches follow the rule at the end of its row or sit below it. The swatches stay inside the panel and
/// apart from each other. A click still reaches them.
#[trial]
fn the_color_guides_plain_swatches_end_the_rules_row_or_take_their_own() {
    for (scale, width, one_line) in [(1.0, 480.0, true), (1.0, 280.0, true), (1.0, 140.0, false), (2.0, 640.0, true)] {
        let state = Rc::new(RefCell::new((HarmonyPanelState::default(), HarmonyPicked::default())));
        let plain = Rc::new(RefCell::new(Vec::new()));
        let mut fixture = plain_guide(&state, &plain);
        fixture.scale(Scale::new(scale)).room(Vec2::new(width, 600.0)).settle();
        let mut find = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} at {width}"));
        let [base, rule, none, black, white, strip] =
            ["Set base color to the current color", "Rule", "None", "Black", "White", "Harmony colors"].map(&mut find);
        let order = if one_line { vec![&base, &rule, &none, &black, &white] } else { vec![&none, &black, &white] };
        for pair in order.windows(2) {
            let (left, right) = (pair[0].rect, pair[1].rect);
            assert!(left.right() < right.left(), "controls of a row do not touch at {width}: {left:?}, {right:?}");
            assert!((left.center().y - right.center().y).abs() < 1.0, "one line at {width}: {left:?}, {right:?}");
        }
        if one_line {
            let rule_gap = none.rect.left() - rule.rect.right();
            let swatch_gap = black.rect.left() - none.rect.right();
            assert!((rule_gap - swatch_gap).abs() <= 1.0, "Rule and the swatches have equal gaps at {width}: {rule_gap}, {swatch_gap}");
            assert!((white.rect.right() - strip.rect.right()).abs() <= 1.0, "White ends where the strip does at {width}");
            assert!(width - white.rect.right() < white.rect.width(), "the row spans the panel at {width}: {:?}", white.rect);
        } else {
            assert!(rule.rect.bottom() < none.rect.top() && none.rect.bottom() < strip.rect.top(), "a row between the two at {width}");
        }
        assert!((white.rect.width() - base.rect.width()).abs() < 1.0, "the swatches are as wide as the base at {width}");
        assert!(white.rect.right() <= width, "White is inside the panel at {width}: {:?}", white.rect);
        fixture.click(&white).settle();
        assert_eq!(plain.take(), [PlainColor::White], "a click on White at {width}");
    }
}

/// The plain swatches wrap inside a panel too narrow for all three and each still takes a click.
#[trial]
fn the_color_guides_plain_swatches_wrap_and_take_clicks_in_a_very_narrow_panel() {
    let state = Rc::new(RefCell::new((HarmonyPanelState::default(), HarmonyPicked::default())));
    let plain = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = plain_guide(&state, &plain);
    fixture.room(COLOR_ROOM).settle();
    let widths: f32 = PLAIN_SWATCHES.iter().map(|(name, _)| fixture.by_label(name).expect("the swatch").rect.width()).sum();
    let width = widths - 1.0;
    fixture.room(Vec2::new(width, COLOR_ROOM.y)).settle();
    let none = fixture.by_label("None").expect("the None swatch");
    let white = fixture.by_label("White").expect("the White swatch");
    assert!(none.rect.bottom() < white.rect.top(), "White wraps below None");
    for (name, color) in PLAIN_SWATCHES {
        let swatch = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} swatch"));
        assert!(swatch.rect.left() >= 0.0 && swatch.rect.right() <= width, "{name} is inside the panel at {width}: {:?}", swatch.rect);
        fixture.click(&swatch).settle();
        assert_eq!(plain.take(), [color], "a click on {name} reaches the swatch");
    }
}

/// The rule and a plain swatch keep the keyboard focus when the panel's width moves them to another row.
#[trial]
fn the_color_guides_rule_row_keeps_the_focus_when_it_breaks() {
    let state = Rc::new(RefCell::new((HarmonyPanelState::default(), HarmonyPicked::default())));
    let mut fixture = plain_guide(&state, &Rc::default());
    let (wide, narrow) = (COLOR_ROOM, Vec2::new(140.0, COLOR_ROOM.y));
    fixture.room(wide).settle();
    for name in ["Rule", "White"] {
        tab_to(&mut fixture, Modifiers::NONE, name);
        for room in [narrow, wide] {
            fixture.room(room).settle();
            assert_eq!(focused_name(&fixture).as_deref(), Some(name), "at {room:?}");
        }
    }
}

/// The panel menu's Show None, Black and White is checked at first, and hides and shows the swatches. A panel whose
/// host does not take them has neither the swatches nor the menu entry.
#[trial]
fn the_color_guide_menu_shows_and_hides_the_plain_swatches() {
    let state = Rc::new(RefCell::new((HarmonyPanelState::default(), HarmonyPicked::default())));
    let mut fixture = plain_guide(&state, &Rc::default());
    fixture.room(COLOR_ROOM).settle();
    let checked = |state: &(HarmonyPanelState, HarmonyPicked)| {
        let states = HarmonyMenu::states_with_plain_colors(&state.0, &state.1);
        states.into_iter().find(|(command, _)| *command == HarmonyCommand::PlainColors).expect("the entry's state").1
    };
    for shown in [true, false, true] {
        for (name, _) in PLAIN_SWATCHES {
            assert_eq!(fixture.by_label(name).is_some(), shown, "{name}");
        }
        assert_eq!(checked(&state.borrow()), CommandState::new().checked(shown));
        {
            let mut held = state.borrow_mut();
            let (state, picked) = &mut *held;
            assert_eq!(HarmonyMenu::run_command(state, picked, HarmonyCommand::PlainColors), None);
        }
        fixture.settle();
    }

    let id = CommandRef::from(HarmonyCommand::PlainColors).id;
    let listed = |rows: Vec<PanelRow>| rows.iter().any(|row| matches!(row, PanelRow::Command(command) if command.id == id));
    assert!(listed(HarmonyMenu::rows_with_plain_colors()) && !listed(HarmonyMenu::rows()));
    let plain_states: Vec<_> = HarmonyMenu::states(&HarmonyPanelState::default(), &HarmonyPicked::default())
        .into_iter()
        .filter_map(|(command, state)| (command == HarmonyCommand::PlainColors).then_some(state))
        .collect();
    assert_eq!(plain_states, [CommandState::new().enabled(false)]);
    let mut fixture = Fixture::new(|ui| {
        let (mut state, mut picked) = (HarmonyPanelState::default(), HarmonyPicked::default());
        let _ = HarmonyPanel::new(Bind::bound(&mut state), Bind::bound(&mut picked), RED).show(ui);
    });
    fixture.room(COLOR_ROOM).settle();
    for (name, _) in PLAIN_SWATCHES {
        assert!(fixture.by_label(name).is_none(), "the host did not ask for {name}");
    }
}

/// Settings saved before the plain swatches existed show them, and a saved choice to hide them is kept.
#[trial]
fn saved_color_guide_settings_without_the_plain_swatches_show_them() {
    let legacy = r#"{"rule":"triad","options":{"variation":"warmCool","steps":3,"amount":65}}"#;
    let hidden = r#"{"rule":"triad","options":{"variation":"warmCool","steps":3,"amount":65},"plainColors":false}"#;
    for (json, shown) in [(legacy, true), (hidden, false)] {
        let saved: HarmonyPanelState = serde_json::from_str(json).expect("the saved settings");
        assert_eq!(saved.rule, Harmony::Triad);
        assert_eq!(saved.options, GuideOptions { variation: Variation::WarmCool, steps: 3, amount: 65.0 });
        assert_eq!(saved.plain_colors, shown);
        let state = Rc::new(RefCell::new((saved, HarmonyPicked::default())));
        let mut fixture = plain_guide(&state, &Rc::default());
        fixture.room(COLOR_ROOM).settle();
        for (name, _) in PLAIN_SWATCHES {
            assert_eq!(fixture.by_label(name).is_some(), shown, "{name}");
        }
    }
}

/// The Color Guide draws the host's colors on its base, its strip and its grid. The chosen and picked cells and the
/// cells' names keep the guide's colors.
#[trial]
fn the_color_guide_draws_the_hosts_colors_and_reports_its_own() {
    let state = Rc::new(RefCell::new((HarmonyPanelState::default(), HarmonyPicked::default())));
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&state), Rc::clone(&chosen));
    let mut fixture = Fixture::new(move |ui| {
        let mut held = held.borrow_mut();
        let (state, picked) = &mut *held;
        // Every cell but the pure base color is drawn as the host asks.
        let out = HarmonyPanel::new(Bind::bound(state), Bind::bound(picked), RED)
            .base_drawn(DRAWN)
            .cell_drawn(|cell| if cell.color.to_rgba() == RED.to_rgba() { BLUE } else { DRAWN })
            .show(ui);
        seen.borrow_mut().extend(out.chosen);
    });
    fixture.room(COLOR_ROOM).settle();
    let shapes = flat(fixture.frame_shapes());
    let base = fixture.by_label("Set base color to the current color").expect("the base swatch");
    assert!(paints(&shapes, &base, DRAWN) && !paints(&shapes, &base, RED), "the base draws the host's color");
    for table in ["Harmony colors", "Variations"] {
        let rect = fixture.by_label(table).expect("the table").rect;
        let cells: Vec<Target> = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().filter(|cell| rect.contains(cell.center())).collect();
        let named = |cell: &Target| fixture.tree().name_of(cell.node).map(str::to_owned).expect("a cell is named");
        let red = cells.iter().find(|cell| named(cell) == RED.to_hex()).expect("the base color's cell");
        assert!(paints(&shapes, red, BLUE) && !paints(&shapes, red, RED), "{table}: the base color's cell draws its color of the host");
        let other = cells.iter().find(|cell| named(cell) != RED.to_hex()).expect("another cell");
        assert!(paints(&shapes, other, DRAWN), "{table}: another cell draws the host's color");
        let own = named(other);
        fixture.click(other).settle();
        let reported = chosen.take();
        assert!(!reported.is_empty() && reported.iter().all(|cell| cell.color.to_hex() == own), "{table}: {own} is chosen: {reported:?}");
        if table == "Variations" {
            let held = state.borrow();
            let picked = held.1.cells();
            assert_eq!(picked.len(), 1, "the click picked one variation: {picked:?}");
            assert_eq!(picked[0].color.to_hex(), own, "the picked variation keeps its guide color");
        }
    }
}

/// The Color Guide's variation end labels sit at the two sides of the grid: Shades at its left edge and Tints at its
/// right edge.
#[trial]
fn the_color_guide_end_labels_sit_at_the_two_sides_of_the_grid() {
    let mut fixture = Fixture::new(|ui| {
        let (mut state, mut picked) = (HarmonyPanelState::default(), HarmonyPicked::default());
        let _ = HarmonyPanel::new(Bind::bound(&mut state), Bind::bound(&mut picked), RED).show(ui);
    });
    fixture.room(COLOR_ROOM).settle();
    let grid = fixture.by_label("Variations").expect("the variations grid").rect;
    let run = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text} is painted"));
    let (shades, tints) = (run("Shades"), run("Tints"));
    assert!(shades.left() <= grid.left() + 1.0 && shades.right() < grid.center().x, "Shades {shades:?} starts at the left edge of {grid:?}");
    assert!(tints.right() >= grid.right() - 1.0 && tints.left() > grid.center().x, "Tints {tints:?} ends at the right edge of {grid:?}");
}

/// Canceling the Rule popup retains the guide and the cells picked before the popup opened.
#[trial]
fn a_harmony_rule_popup_cancels_without_losing_the_rule_or_picked_cells() {
    for select_cell in [true, false] {
        let state = Rc::new(RefCell::new((HarmonyPanelState::default(), HarmonyPicked::default())));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let mut held = shown.borrow_mut();
            let (state, picked) = &mut *held;
            let _ = HarmonyPanel::new(Bind::bound(state), Bind::bound(picked), RED).show(ui);
        });
        fixture.room(COLOR_ROOM).settle();
        if select_cell {
            let grid = fixture.by_label("Variations").expect("the variation grid");
            let cell = fixture
                .by_role(Role::LIST_BOX_OPTION)
                .into_iter()
                .find(|cell| grid.rect.contains(cell.center()))
                .expect("a variation cell inside the grid");
            fixture.click(&cell).settle();
            assert!(!state.borrow().1.cells().is_empty(), "the click picked a real variation cell");
        }
        let before = state.borrow().clone();
        let rule = fixture.by_label("Rule").expect("the Rule picker");
        fixture.click(&rule).key(Key::ArrowDown, Modifiers::NONE).idle(2);
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(*state.borrow(), before, "Escape preserves the rule and complete picked-cell state");
        let rule = fixture.by_label("Rule").expect("the Rule picker remains available");
        fixture.click(&rule).key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
        assert_ne!(state.borrow().0.rule, before.0.rule, "Enter commits the chosen rule");
        assert!(state.borrow().1.cells().is_empty(), "a committed rule change clears the old cells");
    }
}

/// The Color Guide's variation cells stand apart: each cell's left edge lies right of the cell before it on its row,
/// and each row's top lies below the row above it.
#[trial]
fn the_color_guide_variation_cells_stand_apart() {
    let mut fixture = Fixture::new(|ui| {
        let (mut state, mut picked) = (HarmonyPanelState::default(), HarmonyPicked::default());
        let _ = HarmonyPanel::new(Bind::bound(&mut state), Bind::bound(&mut picked), RED).show(ui);
    });
    fixture.room(COLOR_ROOM).settle();
    let grid = fixture.by_label("Variations").expect("the variations grid");
    let cells: Vec<egui::Rect> =
        fixture.tree().children_of(grid.node).into_iter().filter_map(|key| fixture.target(key)).map(|cell| cell.rect).collect();
    assert!(cells.len() >= 4, "the grid holds its cells: {cells:?}");
    let (first, next) = (cells[0], cells[1]);
    assert!((first.center().y - next.center().y).abs() < 0.5, "the first two cells share a row: {cells:?}");
    assert!(next.left() >= first.right() + 1.0, "a gap lies between two cells of a row: {first:?}, {next:?}");
    let below = cells.iter().find(|cell| cell.top() > first.center().y).expect("a second row of cells");
    assert!(below.top() >= first.bottom() + 1.0, "a gap lies between two rows: {first:?}, {below:?}");
}

#[trial]
fn the_info_panel_shows_memory_sizes_only_for_a_document_that_supplies_them() {
    use craft_color_ui::ui::{InfoDocumentSizes, InfoPanel, InfoReadings};

    let sizes = Some(InfoDocumentSizes::new("351.6K", "468.8K"));
    let cases = [(Some([400, 300]), sizes.clone(), "Doc: 351.6K/468.8K"), (Some([400, 300]), None, "Doc: 400 x 300"), (None, sizes, "No document")];
    for (document, sizes, expected) in cases {
        let mut fixture = Fixture::new(move |ui| {
            let readings = InfoReadings::new().document(document).document_sizes(sizes.clone());
            let _ = InfoPanel::new("Info", &readings).show(ui);
        });
        fixture.room(COLOR_ROOM).settle();
        let lines: Vec<_> =
            fixture.texts().iter().map(|run| run.text.as_str()).filter(|text| text.starts_with("Doc:") || *text == "No document").collect();
        assert_eq!(lines, [expected]);
        assert!(fixture.by_label(expected).is_some(), "the readout is available to assistive technology");
    }
}

/// The fixture of [`marking_panel`] with the panel state and the two wells it writes.
type MarkingPanel = (Fixture, Rc<Cell<ColorPanelState>>, Rc<Cell<[Srgba; 2]>>);

/// The Color panel on a state and two wells the test can change; each pick lands in the well it is for, as a host
/// sets it.
fn marking_panel(start: ColorPanelState) -> MarkingPanel {
    let state = Rc::new(Cell::new(start));
    let wells = Rc::new(Cell::new([RED, BLUE]));
    let (s, w) = (state.clone(), wells.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = s.get();
        let shown = ColorPanel::new(Bind::bound(&mut current), w.get()).show(ui);
        s.set(current);
        for (target, event) in &shown.edits {
            if let Some(picked) = event.value() {
                let mut now = w.get();
                now[usize::from(*target == PanelTarget::Background)] = picked.color;
                w.set(now);
            }
        }
    });
    fixture.room(COLOR_ROOM).settle();
    (fixture, state, wells)
}

/// Whether the frame marks `point` with a ring.
fn ring_at(fixture: &mut Fixture, point: egui::Pos2) -> bool {
    flat(fixture.frame_shapes()).iter().any(|shape| matches!(shape, egui::Shape::Circle(circle) if circle.center.distance(point) < 0.5))
}

/// The point at the cells (`x`, `y`) of a ramp's 48 by 8 grid, off the cells' centres where the focused bar's cursor
/// is marked.
fn ramp_point(bar: egui::Rect, x: f32, y: f32) -> egui::Pos2 {
    bar.lerp_inside(Vec2::new((x + 0.1) / 48.0, (y + 0.1) / 8.0))
}

/// A ramp pick stays marked after its release (photocraft#10508), an Alt pick also after Alt is released; another
/// colour, the web-safe ramp or the next ramp drops the mark.
#[trial]
fn a_ramp_pick_stays_marked_while_its_colour_is_current() {
    let (mut fixture, state, wells) = marking_panel(ColorPanelState { mode: ColorPanelMode::RgbSliders, ..Default::default() });
    let bar = fixture.by_label("Color Ramp").expect("the ramp").rect;
    let point = ramp_point(bar, 14.0, 2.0);
    fixture.click_at(point).settle();
    assert_ne!(wells.get()[0], RED, "the ramp picked the foreground");
    assert!(ring_at(&mut fixture, point), "the pick is marked after the release");

    wells.set([Srgba::rgb(0.2, 0.3, 0.4), BLUE]);
    fixture.settle();
    assert!(!ring_at(&mut fixture, point), "another foreground drops the mark");
    fixture.click_at(point).settle();
    assert!(ring_at(&mut fixture, point), "a new pick is marked");
    state.set(ColorPanelState { web_safe_ramp: true, ..state.get() });
    fixture.settle();
    assert!(!ring_at(&mut fixture, point), "the web-safe ramp drops the mark");
    state.set(ColorPanelState { web_safe_ramp: false, ..state.get() });
    fixture.settle();

    let (foreground, background) = (wells.get()[0], wells.get()[1]);
    let alt_point = ramp_point(bar, 6.0, 5.0);
    fixture.hold(Modifiers::ALT).click_at(alt_point);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(wells.get()[0], foreground, "Alt keeps the foreground");
    assert_ne!(wells.get()[1], background, "Alt picks the background");
    assert!(ring_at(&mut fixture, alt_point), "the background pick stays marked after Alt is released");
    assert!(!ring_at(&mut fixture, point), "the older foreground pick is not marked");

    let (colors, ramp) = (wells.get(), state.get().ramp);
    fixture.hold(Modifiers::SHIFT).click_at(alt_point);
    fixture.hold(Modifiers::NONE).settle();
    assert_ne!(state.get().ramp, ramp, "Shift cycles the ramp");
    assert_eq!(wells.get(), colors, "Shift picks nothing");
    assert!(!ring_at(&mut fixture, alt_point), "the next ramp has no mark of the last one's pick");
}

/// On the Current Colors ramp a held drag marks where it is; after the release the picked colour is an end of the
/// ramp, and the mark moves there: the left end for the foreground, the right end for an Alt pick.
#[trial]
fn a_current_colors_pick_is_marked_at_the_end_it_moved() {
    for alt in [false, true] {
        let start = ColorPanelState { mode: ColorPanelMode::RgbSliders, ramp: ColorPanelRamp::CurrentColors, ..Default::default() };
        let (mut fixture, _, _) = marking_panel(start);
        let bar = fixture.by_label("Color Ramp").expect("the ramp").rect;
        let (from, picked) = (bar.center(), ramp_point(bar, 12.0, 3.0));
        fixture.hold(if alt { Modifiers::ALT } else { Modifiers::NONE });
        fixture.drag_hold_at(from, picked - from);
        assert!(ring_at(&mut fixture, picked), "Alt {alt}: the held drag is marked on the ramp it began on");
        fixture.release_at(picked);
        fixture.hold(Modifiers::NONE).settle();
        let end = egui::pos2(if alt { bar.right() } else { bar.left() }, picked.y);
        assert!(ring_at(&mut fixture, end), "Alt {alt}: the picked colour is marked at the end it moved");
        assert!(!ring_at(&mut fixture, picked), "Alt {alt}: the drag's point no longer shows the picked colour");
    }
}

/// Kind marks describe the swatch even when all the palette's colours are identical.
#[trial]
fn a_palette_describes_global_and_spot_swatches() {
    use craft_ui::choice::CellMarks;

    let mut fixture = Fixture::new(|ui| {
        let swatches = [(Label::from("Plain"), BLUE), (Label::from("Linked"), BLUE), (Label::from("Ink"), BLUE)];
        let _ = SwatchPalette::new("Swatches", Bind::given(RED), &swatches)
            .swatch_kinds(&[SwatchKind::Process, SwatchKind::Global, SwatchKind::Spot])
            .show(ui);
        // Palette kinds cannot carry an inverted flag. The shared table can combine both on the same cell.
        let combined = [(Label::from("Reversed"), BLUE)];
        let _ = SwatchTable::new("Combined marks", &combined).marks(|_| CellMarks::default().spot(true).inverted(true)).show_all(ui);
    });
    let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), "@id\tchoice.inverted\tInvertiert\n".to_owned(), String::new())], &["de"]);
    assert!(problems.is_empty(), "{problems:?}");
    let german = i18n.from_code("de").expect("the test language");
    let host = craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" })
        .i18n(std::sync::Arc::new(i18n))
        .build()
        .with_lang(german);
    fixture.host(std::sync::Arc::new(host)).room(PALETTE_WIDE).settle();

    let tree = fixture.tree();
    let [plain, global, spot, combined] = ["Plain", "Linked", "Ink", "Reversed"].map(|name| {
        let cell = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} swatch is in the tree"));
        assert_eq!(tree.role_of(cell.node), Some(Role::LIST_BOX_OPTION));
        assert_eq!(tree.value_of(cell.node), Some(BLUE.to_hex().as_str()));
        tree.description_of(cell.node).unwrap_or_default().to_lowercase()
    });
    assert!(!plain.contains("global") && !plain.contains("spot"), "the ordinary swatch has no kind mark: {plain:?}");
    assert!(global.contains("global") && !global.contains("spot"), "the linked swatch describes its global kind: {global:?}");
    assert!(spot.contains("spot") && !spot.contains("global"), "the ink swatch describes its spot kind: {spot:?}");
    assert!(combined.contains("spot") && combined.contains("invertiert"), "both the spot kind and translated inverted mark are read: {combined:?}");
}
