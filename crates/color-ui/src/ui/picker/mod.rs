//! `ColorPicker`: the colour picker's body, the area and strip with the channel rows, the hex field and the hooks a
//! host adds. A container: its body lays the parts out with the form layouts, the "Field shows" choice is a
//! `RadioGroup` and the channel rows share one label column.

pub(crate) mod channel;
mod compact;
mod full;
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod hex_case_tests;
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod hex_short_input_tests;
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod hue_wrap_tests;
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod range_alert_tests;
pub(crate) mod screen_pick;
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod shift_step_tests;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod system_panel;
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod test_rig;
pub(crate) mod value;
#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod web_hex_tests;

use std::sync::Arc;

use craft_behavior::{EditEvent, EditEvents, GestureId, Mixed, Value};
use craft_theme::{ColorModel, HsbModel, LabModel, ModelValues, Srgba, builtin_models};
use craft_ui::contract::{Bind, BindMut, BodyCx, EditResponse, Outcome, Props as _, Remember as _, ShowContainer};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::overlay;
use craft_ui::text::RangeAlert;
use egui::{Pos2, Response, Ui};

use super::{AreaMode, ColorWarning};
pub(crate) use channel::channel_name;
pub use channel::{ChannelRow, ChannelRowOutput, ChannelRule, ChannelUnit, InkDecimals, TrackRamp, TrackRampStyle, UnitsCellStyle};
pub(crate) use full::TWO_COLUMNS;
pub use screen_pick::ScreenPickButtonStyle;
pub use system_panel::{PanelSession, SystemPanel};
pub use value::ColorConstraint;
use value::Rules;

/// What a [`ColorPicker`] reports: the colour, and the values of the model the user edited it in while they still
/// give it, so a host can keep a CMYK colour CMYK.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PickedColor {
    /// Encoded sRGB with straight alpha, after the host's [`constrain`](ColorPicker::constrain).
    pub color: Srgba,
    /// The values of the model edited, as the user set them: a typed Lab or CMYK colour outside sRGB stays as typed.
    /// `None` for a colour set as such (hex, a sample) and for one the constraint moved away from its values.
    pub model: Option<ModelValues>,
}

impl PickedColor {
    /// A colour set as such (hex, a sample): `color` is encoded sRGB with straight alpha and no model values stay
    /// with it.
    pub fn rgb(color: Srgba) -> PickedColor {
        PickedColor { color, model: None }
    }

    /// A colour picked in the model of `values`, which stay with it as typed. `color` is what `values` give in
    /// encoded sRGB; the caller converts it, as the model decides.
    pub fn in_model(color: Srgba, values: ModelValues) -> PickedColor {
        PickedColor { color, model: Some(values) }
    }

    /// A colour picked as CMYK `inks` in percent (cyan, magenta, yellow, black, each 0 to 100, the units of the
    /// picker's fields). `color` is the sRGB the inks convert to under the host's CMYK converter.
    pub fn cmyk(color: Srgba, inks: [f32; 4]) -> PickedColor {
        PickedColor::in_model(color, ModelValues::new("cmyk", &inks))
    }
}

/// How a [`ColorPicker`] lays out its parts. Each layout has one arrangement, the same in every room, theme and
/// density; the host's options choose what fills its cells, never where they stand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColorPickerLayout {
    /// The compact popup of a colour well (Photoshop's and Illustrator's Color panel in a popover): the area at plot
    /// proportions and the strip, which set the width, over the channel slider rows of one model, the opacity row, a
    /// model switch and the hex row with the screen-pick button at its end.
    #[default]
    Compact,
    /// The Color Picker dialog every app's "choose a colour" modal shows (Photoshop's): the square area and the strip
    /// over Only Web Colors; beside them the compare block with its warnings column and the actions cell (the dialog's
    /// buttons), over two field groups, every model's channels at once with radios choosing what the area shows.
    Full,
    /// The swatch, the hex row and a "Choose Color…" button in one row, which opens the system colour panel (see
    /// [`SystemPanel`]). With no support or after an error it draws the Compact layout plus an error line.
    SystemPanel,
}

/// The screen-pick button's press, for the host that samples the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ScreenPickGesture {
    /// The button was clicked: the host starts sampling and answers with [`ColorPicker::sampled`].
    Clicked,
    /// The button is held and the pointer moved to `at`: Photoshop's press and drag.
    #[non_exhaustive]
    Held {
        /// The pointer, in the picker's points.
        at: Pos2,
    },
    /// The held button was released at `at`.
    #[non_exhaustive]
    Released {
        /// The pointer, in the picker's points.
        at: Pos2,
    },
}

impl ScreenPickGesture {
    /// A press of the host's own (a canvas tool's), let go at `at`, in the points of the window it was made in, for
    /// [`ScreenPick::hold`](super::ScreenPick::hold): outside the window the color on the screen there is picked.
    pub fn released(at: Pos2) -> Self {
        Self::Released { at }
    }
}

/// The space the Compact picker's channel rows show and edit in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ShownSpace {
    /// The encoded values, as the colour is held.
    #[default]
    Encoded,
    /// The linear triplet; the bound colour stays encoded.
    Linear,
}

/// Input a field of the picker held to its range and replaced with the closest value, which the host reports with the
/// reference image editor's "Closest value inserted" alert ([`ColorPickerDialog::take_range_alert`](super::ColorPickerDialog::take_range_alert)).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HeldInput {
    /// The Full layout's hex field took more than six digits and inserted `ffffff`.
    Hex,
    /// A Full layout channel field took a number outside its range and inserted the closest value; the alert names the
    /// range without the unit, as the reference does ("An integer between 0 and 360 is required.").
    Number(RangeAlert),
}

/// What [`ColorPicker`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edit event"]
pub struct ColorPickerOutput {
    /// The picker's response.
    pub response: Response,
    /// The picker's edits of its colour in this pass, in order, each with the whole colour as its value; empty when
    /// nothing was edited. A colour bound by reference has taken them; a given one needs the host to apply them.
    pub events: EditEvents<PickedColor>,
    /// The screen-pick button's press this pass.
    pub screen_pick: Option<ScreenPickGesture>,
    /// The Choose Color press this pass.
    pub choose: bool,
    /// Input a field committed in this pass that was held to its range: the host shows the range alert.
    pub held: Option<HeldInput>,
    /// The compare block's current half was activated this pass.
    pub restored: bool,
    /// The space the user switched to this pass.
    pub space: Option<ShownSpace>,
    /// The model the user switched to this pass.
    pub model: Option<&'static str>,
}

impl Outcome for ColorPickerOutput {
    type Value = PickedColor;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        craft_ui::testing::StoryOutput {
            id: Some(self.response.id),
            clicked: craft_ui::contract::clicked(&self.response),
            edits: self.events.iter().filter_map(craft_ui::testing::EditKind::of).collect(),
            ..Default::default()
        }
    }
}

craft_ui::words! {
    /// The picker's words, English by default. The words of the colour models and their channels are the models'.
    #[non_exhaustive]
    pub struct ColorPickerWords {
        /// The opacity row's name.
        opacity: "colorPicker.opacity" = "Opacity";
        /// The hex field's accessible name.
        hex: "colorPicker.hex" = "Hex color";
        /// The model switch's accessible name; `{model}` is the model's name.
        color_model: template "colorPicker.colorModel" = "Color model: {model}";
        /// The Full layout's radios.
        field_shows: "colorPicker.fieldShows" = "Field shows";
        /// The caption over the compare swatch's new half.
        new_caption: "colorPicker.newCaption" = "new";
        /// The caption under the compare swatch's current half.
        current_caption: "colorPicker.currentCaption" = "current";
        /// The new half's accessible name.
        new_color: "colorPicker.newColor" = "New color";
        /// The current half's accessible name and tooltip.
        restore: "colorPicker.restore" = "Restore current color";
        /// A channel's label in the Full grid; `{label}` is the channel's short label.
        grid_label: template "colorPicker.gridLabel" = "{label}:";
        /// The check box under the Full strip.
        only_web_colors: "colorPicker.onlyWebColors" = "Only Web Colors";
        /// The screen-pick button's name and tooltip.
        sample_screen: "colorPicker.sampleScreen" = "Sample color from the screen";
        /// The channel rows' group name.
        channels: "colorPicker.channels" = "Channels";
        /// The space choice's accessible name.
        space: "colorPicker.space" = "Space";
        /// The encoded space's name.
        srgb: "colorPicker.srgb" = "sRGB";
        /// The linear space's name.
        linear: "colorPicker.linear" = "Linear";
        /// The working-values line's name.
        working_space: "colorPicker.workingSpace" = "Working values";
        /// The "More" menu's name.
        more: "colorPicker.more" = "More";
        /// The menu entry that copies the RGB values.
        copy_rgb: "colorPicker.copyRgb" = "Copy RGB values";
        /// The menu entry that copies the hex colour.
        copy_hex: "colorPicker.copyHex" = "Copy hex color";
        /// Opens the system colour panel.
        choose_color: "colorPicker.chooseColor" = "Choose Color…";
        /// A channel row's units cell's accessible name; `{channel}` is the row's name.
        units: template "colorPicker.units" = "{channel} units";
        /// A units cell's value while its row counts percents.
        units_percent: "colorPicker.unitsPercent" = "Percent";
        /// A units cell's value while its row counts degrees.
        units_degrees: "colorPicker.unitsDegrees" = "Degrees";
        /// A units cell's value while its row counts plain numbers; `{min}` and `{max}` are the ends of its range.
        units_range: template "colorPicker.unitsRange" = "{min} to {max}";
        /// The announcement after a units cell switched the units away from the focus; `{name}` is the cell's name and
        /// `{units}` its new value.
        units_changed: template "colorPicker.unitsChanged" = "{name}: {units}";
    }
}

/// What the picker keeps between passes.
#[derive(Clone, Default)]
struct Memo {
    /// The model of the Compact rows while the host binds none ([`ColorPicker::shown_model`]).
    model: Option<&'static str>,
    /// What the area and strip show while the host holds no mode.
    mode: AreaMode,
    /// Only Web Colors while the host holds none.
    web: bool,
    /// The colour at the picker's first show: the compare block's current half when the host gives none.
    first: Option<PickedColor>,
    /// `first`, when the host gave it with its model values ([`ColorPicker::given`]).
    first_given: Option<PickedColor>,
    /// The picker has shown since its dialog or popover opened, and taken the focus for the hex field.
    opened: bool,
    /// The running gesture of a child and the colour when it began, for the `before` of its end.
    gesture: Option<(GestureId, PickedColor)>,
    /// The last colour the picker's edits made, with its model values.
    emitted: Option<PickedColor>,
}

impl Memo {
    /// The picker's memory. It stays for a moment after the dialog or popover around the picker closes, so the pass in
    /// which that layer opens starts it anew. A popover that its host shows in every pass has not closed: a host may
    /// keep it open after an Escape, and the picker then keeps its memory, as a list there keeps its lead.
    fn of(ctx: &egui::Context, body: &mut BodyCx<'_>) -> Memo {
        let memo = body.memory::<Memo>();
        if overlay::drawing_parent(ctx).is_some_and(|layer| overlay::opening(ctx, layer)) {
            *memo = Memo::default();
        }
        memo.clone()
    }
}

/// How far apart, per channel, a host's colour may be from the one the picker emitted and still be that colour: a host
/// that stores it in other units (linear light) gives it back a few float steps off.
const SAME_AS_EMITTED: f32 = 1e-4;

/// What the children of one pass reported.
#[derive(Default)]
struct Collected {
    choose: bool,
    /// The children's edits as edits of the colour shown, in the order they were made.
    edits: EditEvents<PickedColor>,
    /// Colours the compare swatch and the warning chips set.
    clicks: Vec<PickedColor>,
    restored: bool,
    screen_pick: Option<ScreenPickGesture>,
    model_pick: Option<&'static str>,
    /// The space the space choice picked.
    space_pick: Option<ShownSpace>,
    /// The mode the "Field shows" group picked.
    mode_pick: Option<AreaMode>,
    /// The Only Web Colors check box was set to this.
    web_pick: Option<bool>,
    /// The picker held no colour when the pass began: its edits begin from Mixed.
    empty: bool,
    /// The hex field holds text that is no colour.
    hex_unparsed: bool,
    /// Input a field committed held to its range.
    held: Option<HeldInput>,
}

impl Collected {
    /// Adopts `edit` of a child as an edit of the picker's colour: `map` applies the child's value to a copy of `shown`,
    /// the colour the pass showed.
    fn adopt<V: Value>(&mut self, edit: EditResponse<V>, shown: PickedColor, map: impl Fn(&V, &mut PickedColor)) {
        self.adopt_typed(edit, shown, &map, &map);
    }

    /// Adopts `edit` as [`adopt`](Self::adopt) does, mapping the values of a running edit (`Update`) through `typing` and
    /// the value it ends on (`Commit`, `Set`) through `done`.
    fn adopt_typed<V: Value>(
        &mut self,
        edit: EditResponse<V>,
        shown: PickedColor,
        typing: &dyn Fn(&V, &mut PickedColor),
        done: &dyn Fn(&V, &mut PickedColor),
    ) {
        let before = if self.empty { Mixed::Mixed } else { Mixed::Same(shown) };
        let made = |map: &dyn Fn(&V, &mut PickedColor), value: &V| {
            let mut colour = shown;
            map(value, &mut colour);
            colour
        };
        for event in &edit.events {
            let adopted = match event {
                EditEvent::Begin { id, label, doc_key, .. } => EditEvent::begin(*id, before, label.clone(), *doc_key),
                EditEvent::Update { id, value, .. } => EditEvent::update(*id, made(typing, value)),
                EditEvent::Commit { id, after, .. } => EditEvent::commit(*id, before, made(done, after)),
                EditEvent::Cancel { id, reason, .. } => EditEvent::cancel(*id, *reason, Some(before)),
                EditEvent::Set { after, label, doc_key, .. } => EditEvent::set(before, made(done, after), label.clone(), *doc_key),
                _ => continue,
            };
            self.edits.push(adopted);
        }
    }
}

/// What the body settled before it showed its children: the colour shown and the rules its edits go through.
#[derive(Clone)]
struct Pass<'a> {
    shown: PickedColor,
    /// The bound value is Mixed: no colour yet. The fields and the new half of the compare swatch show Mixed until the
    /// first edit; `shown` is the base the edit starts from.
    empty: bool,
    rules: Rules<'a>,
    mode: AreaMode,
    /// The model of the Compact rows.
    model: Option<&'static str>,
    /// The space the host holds, when it binds one: the Compact layout then shows the space choice and the
    /// working-values line. The rows convert through `rules.space`.
    space: Option<ShownSpace>,
    /// Only Web Colors, as the host or the picker holds it.
    web: bool,
    /// The compare block's current half: the host's colour, or the colour at the first show.
    compare: Mixed<PickedColor>,
    /// Whether a field takes the initial focus in this pass.
    initial_focus: bool,
    /// Whether the Lab lightness field is the initial field instead of hex.
    lab_lightness_first: bool,
    /// Whether the HSB brightness field is the initial field instead of hex.
    hsb_brightness_first: bool,
    /// Whether a typed Lab channel keeps the other Lab channels as their fields show them.
    lab_as_shown: bool,
}

impl Pass<'_> {
    /// `value`, or Mixed while the picker holds no colour yet.
    fn shows<T>(&self, value: T) -> Mixed<T> {
        if self.empty { Mixed::Mixed } else { Mixed::Same(value) }
    }
}

/// A colour picker's body: a [`ColorArea`](super::ColorArea) and a [`ColorStrip`](super::ColorStrip), the channel
/// fields of its [`ColorModel`]s, the hex field and the host's hooks, in the compact popup layout
/// ([`ColorPickerLayout::Compact`]) or the Color Picker dialog's ([`ColorPickerLayout::Full`]). Every size comes from
/// tokens and content, never from the room, so neither layout wraps, stacks or stretches.
///
/// - Compact: the area at plot proportions and the strip, then rows as wide as they are: the channel rows of one
///   model (a label that scrubs, a slider whose track shows the channel's colours, a number field), with
///   [`alpha`](ColorPicker::alpha) an "Opacity" row over the checkerboard, a model switch when there is more than one
///   model, and the hex row with the screen-pick button at its end.
/// - Full: the square area and the strip at its reading end, over Only Web Colors with the screen-pick button at the
///   row's end. Beside them the [`CompareSwatch`](super::CompareSwatch) (new over current: the
///   [`compare`](ColorPicker::compare) colour, else the colour at the first show) with the host's
///   [`warnings`](ColorPicker::warnings) in its column, and the actions cell, a `FooterSlot` where a dialog that puts
///   its buttons in its body (`ButtonPlace::Body`) shows them; under both the two field groups: H S B, R G B, then "#"
///   and the hex field; L a b, OKLCH when the host offers it, and the host's other models (CMYK). A radio before a
///   channel's letter chooses the [`AreaMode`]; it edits no colour. Full has no opacity row.
/// - The hex field takes the focus, its text selected, when the picker first shows.
/// - Edits: every child's gesture is the picker's, with the whole colour as its value: an area or strip drag, a slider
///   drag, a scrub or a typing run is one Begin to Commit (or Cancel); keys, the wheel, Enter, a sample, a compare or
///   warning click are `Set`s.
/// - Kept components: the picker keeps the values the user last edited, in that model, while they still give the
///   colour's 8-bit sRGB: greys keep their hue, black its hue and saturation, a typed Lab colour outside sRGB its
///   values. [`PickedColor::model`] carries them, and the host's binding holds them between passes. A host that gives
///   back the colour alone, or the colour a few float steps off (it stores it in other units), gets no model values
///   back: while the host holds the color the picker last emitted without model values (within 1e-4 per channel
///   and the same 8-bit RGBA, exactly where the picker works in exact float RGB), the picker shows its own copy, model
///   values included. [`host_echo`](ColorPicker::host_echo) lets the host identify an echo across an 8-bit boundary
///   or distinguish a new host value from an echo within that boundary. A host that returns model values keeps them
///   itself; a subsequent color without those values is shown as a host change.
/// - Only Web Colors ([`web_colors`](ColorPicker::web_colors), else kept by the picker): every colour reported has each
///   of red, green and blue on a multiple of 0x33, whichever child made it. The Full layout shows the check box. A hex
///   value typed meanwhile (`123456`) commits snapped per channel (`003366`); while it is typed, its draft shows as is.
///
/// AccessKit: a `Group` named by the label; channel fields and sliders are named by the channel's name ("Hue"), or
/// `<model> <channel>` ("OKLCH hue") while another shown model has a channel of that name.
#[must_use = "show the picker with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct ColorPicker<'a> {
    label: Label,
    value: Bind<'a, PickedColor>,
    /// Whether the bound value echoes the picker's latest edit. Set true while the host holds that echo, including
    /// later passes with no new edit; set false for an independent host change. True permits an echo across an 8-bit
    /// channel boundary within 1e-4 per channel. Exact float RGB still requires exact equality. False discards the
    /// cached edit. Without this signal, both the tolerance and the same 8-bit RGBA are required. Values with model
    /// components, and mixed values, always discard the cached edit.
    #[prop]
    host_echo: Option<bool>,
    /// A stable script name for the picker and its parts.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
    /// The layout; Compact by default.
    #[prop]
    layout: ColorPickerLayout,
    models: Option<Vec<&'a dyn ColorModel>>,
    /// What the area and the strip show, held by the host; kept per picker without it.
    #[prop]
    mode: Option<Bind<'a, AreaMode>>,
    /// Only Web Colors, held by the host (kept across opens); the picker keeps it itself without one. The Full layout
    /// shows its check box; the Compact layout has none, the host sets it.
    #[prop]
    web_colors: Option<Bind<'a, bool>>,
    /// The `SystemPanel` layout's session slot, held by the host: a plain field, not a prop (the slot holds a
    /// main-thread session).
    system_panel: Option<&'a mut SystemPanel>,
    /// Whether the system panel is offered, where the host holds the panel itself and lends no slot (`system_panel`):
    /// the `SystemPanel` layout shows Choose Color while it is, and a press reports [`ColorPickerOutput::choose`] for
    /// the host to open its panel.
    #[prop]
    hosted_panel: Option<bool>,
    /// Compact only: whether the picker edits the alpha, with an "Opacity" row and eight hex digits.
    #[prop]
    alpha: bool,
    /// Compact only: whether the channel sliders' tracks show the channel's colours with the others fixed (the Color
    /// panel's Dynamic Color Sliders).
    #[prop]
    dynamic_tracks: bool,
    /// Shows the screen-pick button.
    #[prop]
    eyedropper: bool,
    /// Disables the screen-pick button while the host samples.
    #[prop]
    eyedropper_busy: bool,
    /// Whether the hex field also takes a colour written as `0x` digits, `rgb(r, g, b)` or three channel values
    /// (`HexCodec::notations`); off by default.
    #[prop]
    hex_notations: bool,
    /// Incomplete hex digits stay in the hex field when it loses the focus, marked invalid, and the colour stays the
    /// last valid one typed, instead of the field putting back the colour it started from.
    #[prop]
    keeps_incomplete_hex: bool,
    /// A line in the bad tone under the hex field while its text is no colour ("Enter six hex digits, for example
    /// FF80C0."), as FilmCraft's colour editor said; without it the reason shows only as the field's tooltip.
    #[prop(into)]
    incomplete_hex_note: Option<Label>,
    /// The picker's first show leaves the keyboard focus where it is instead of on the hex field with its text
    /// selected: FilmCraft's colour editors opened with nothing focused.
    #[prop]
    hex_unfocused: bool,
    /// The Full layout's compare block: the colour being edited over this one, the colour the host started from; a
    /// click on it sets it again, with the model values it carries. Without it the block shows the colour at the
    /// picker's first show.
    #[prop(into)]
    compare: Option<Mixed<PickedColor>>,
    /// The compare block's current half shows no colour (the "no colour" diagonal) and is not a restore button; the
    /// host has no colour to go back to.
    #[prop]
    compare_none: bool,
    warnings: Vec<ColorWarning>,
    /// Applied to every colour before it is reported, after Only Web Colors' snap.
    #[prop(func = "Fn(Srgba) -> Srgba")]
    constrain: Option<ColorConstraint<'a>>,
    /// The host's answer to a screen or canvas pick, for this pass; a `Set` that keeps the picker's alpha.
    #[prop]
    sampled: Option<Srgba>,
    /// The Compact rows' model, held by the host; kept per picker without it.
    #[prop]
    shown_model: Option<Bind<'a, Option<&'static str>>>,
    /// Compact: the space the channel rows show, held by the host. When bound, a space choice and a working-values
    /// line show; `Linear` edits the linear triplet while the bound colour stays encoded.
    #[prop]
    space: Option<Bind<'a, ShownSpace>>,
    /// Compact: a "More" menu at the hex row's end with "Copy RGB values" and "Copy hex color".
    #[prop]
    copy: bool,
    /// Focuses Lab lightness on the first show of a full picker that has a Lab model.
    #[prop]
    focus_lab_lightness: bool,
    /// Focuses HSB brightness on the first show of a full picker that has an HSB model; Lab lightness wins when both are set.
    #[prop]
    focus_hsb_brightness: bool,
    /// In the Full layout, a typed Lab channel keeps the other Lab channels as their fields show them (whole numbers),
    /// not the unrounded values the colour converts to, so the Lab values the person sees are the ones kept: `L: 50` on
    /// ff8000 keeps a 45 and b 75. For a host whose document is Lab. The Compact layout's channel rows do not use it.
    #[prop]
    lab_values_as_shown: bool,
    /// Colors whose model values the host gave with them ([`ColorPicker::given`]).
    given: [Option<PickedColor>; 2],
}

impl<'a> ColorPicker<'a> {
    /// A picker named `label` editing `value`.
    pub fn new(label: impl Into<craft_ui::runtime::env::Label>, value: Bind<'a, PickedColor>) -> Self {
        ColorPicker {
            label: label.into(),
            value,
            host_echo: None,
            automation_key: None,
            layout: ColorPickerLayout::default(),
            models: None,
            mode: None,
            web_colors: None,
            system_panel: None,
            hosted_panel: None,
            alpha: false,
            dynamic_tracks: true,
            eyedropper: false,
            eyedropper_busy: false,
            hex_notations: false,
            keeps_incomplete_hex: false,
            incomplete_hex_note: None,
            hex_unfocused: false,
            compare: None,
            compare_none: false,
            warnings: Vec::new(),
            constrain: None,
            sampled: None,
            shown_model: None,
            space: None,
            copy: false,
            focus_lab_lightness: false,
            focus_hsb_brightness: false,
            lab_values_as_shown: false,
            given: [None; 2],
        }
    }

    /// Colors whose model values the host gave with them. While the picker holds one of them, the fields of that model
    /// show its values, also when the picker's own model converts them to another sRGB color.
    pub(crate) fn given(mut self, given: [Option<PickedColor>; 2]) -> Self {
        self.given = given;
        self
    }

    /// Every key a picker offering `models` may ask the host's catalogue for, each once: the area's names
    /// ([`AreaMode::name`]), and for the built-in models and `models` the model's name and each channel's name,
    /// qualified name ("OKLCH hue") and short label.
    pub fn keys<'m>(models: impl IntoIterator<Item = &'m dyn ColorModel>) -> Vec<&'static str> {
        let builtin: [&dyn ColorModel; 4] = builtin_models();
        let models: Vec<&dyn ColorModel> = builtin.into_iter().chain(models).collect();
        let words = models.iter().flat_map(|m| std::iter::once(m.name()).chain(m.channels().iter().flat_map(|ch| [ch.name, ch.qualified, ch.label])));
        let mut keys: Vec<&'static str> = Vec::new();
        for key in AreaMode::ALL.map(AreaMode::name).into_iter().chain(words) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    /// The models offered, in order, the host's own among them; the built-in models on by default in the layout
    /// without it.
    pub fn models(mut self, models: impl IntoIterator<Item = &'a dyn ColorModel>) -> Self {
        self.models = Some(models.into_iter().collect());
        self
    }

    /// The warnings in the column beside the Full layout's compare block (out-of-gamut and web-colour warnings); a
    /// click on one sets its nearest passing colour. The host gives this pass's warnings for the colour it shows.
    pub fn warnings(mut self, warnings: impl IntoIterator<Item = ColorWarning>) -> Self {
        self.warnings = warnings.into_iter().collect();
        self
    }

    /// The modes the Full layout's radios offer.
    pub(super) fn offered(models: &[&dyn ColorModel]) -> Vec<AreaMode> {
        AreaMode::PHOTOSHOP.into_iter().chain(AreaMode::OKLCH).filter(|mode| models.iter().any(|m| m.id() == mode.model().id())).collect()
    }
}

impl<'a> ColorPicker<'a> {
    /// The session slot of the `SystemPanel` layout, held by the host.
    pub fn system_panel(mut self, slot: &'a mut SystemPanel) -> Self {
        self.system_panel = Some(slot);
        self
    }

    /// Shows the picker.
    pub fn show(self, ui: &mut Ui) -> ColorPickerOutput {
        let ColorPicker {
            label,
            mut value,
            host_echo,
            automation_key,
            layout,
            models,
            mut mode,
            mut web_colors,
            alpha,
            dynamic_tracks,
            eyedropper,
            eyedropper_busy,
            hex_notations,
            keeps_incomplete_hex,
            incomplete_hex_note,
            hex_unfocused,
            compare,
            compare_none,
            warnings,
            constrain,
            sampled,
            mut shown_model,
            mut space,
            copy,
            system_panel,
            hosted_panel,
            focus_lab_lightness,
            focus_hsb_brightness,
            lab_values_as_shown,
            given,
        } = self;
        // A host that holds the panel itself says whether it is offered; a lent slot opens the platform's panel or a
        // scripted one.
        let available = match hosted_panel {
            Some(offered) => offered,
            None => craft_window::color_panel::available() || system_panel.as_ref().is_some_and(|slot| slot.scripted),
        };
        let panel_error = if layout == ColorPickerLayout::SystemPanel {
            system_panel
                .as_ref()
                .and_then(|slot| slot.error.clone())
                .or_else(|| (!available).then(|| craft_window::color_panel::SystemPanelError::Unsupported.to_string()))
        } else {
            None
        };
        let layout =
            if layout == ColorPickerLayout::SystemPanel && (!available || panel_error.is_some()) { ColorPickerLayout::Compact } else { layout };
        let full = layout == ColorPickerLayout::Full;
        let models: Vec<&'a dyn ColorModel> = models
            .unwrap_or_else(|| builtin_models().into_iter().filter(|m| if full { m.default_on().full } else { m.default_on().compact }).collect());
        let parts = compact::Body {
            layout,
            models: models.clone(),
            warnings,
            compare: compare.is_some(),
            no_current: compare_none,
            alpha,
            dynamic_tracks,
            eyedropper,
            eyedropper_busy,
            copy,
            hex_notations,
            keeps_incomplete_hex,
            incomplete_hex_note,
            hex_unfocused,
            key: automation_key.as_ref().map(|key| key.to_string()),
            retry_panel: layout == ColorPickerLayout::Compact && available && panel_error.is_some(),
            panel_error: panel_error.map(Label::from),
        };
        let mut run = Run {
            name: Arc::from(label.as_str()),
            full,
            models: &models,
            value: value.reborrow(),
            host_echo,
            mode: mode.as_mut().map(|held| held.reborrow()),
            web: web_colors.as_mut().map(|held| held.reborrow()),
            shown_model: shown_model.as_mut().map(|held| held.reborrow()),
            space: space.as_mut().map(|held| held.reborrow()),
            focus_lab_lightness,
            focus_hsb_brightness,
            lab_values_as_shown,
            given,
            constrain,
            sampled,
            compare,
            parts: &parts,
            latest: PickedColor::rgb(Srgba::BLACK),
            empty: false,
            events: EditEvents::new(),
            system_panel,
        };
        let mut stack = Stack::new().label(label);
        if let Some(key) = automation_key {
            stack = stack.automation_key(key);
        }
        let shown = stack.show(ui, |ui, body| run.show(ui, body));
        let Got { events, screen_pick, choose, held, restored, space, model } = shown.inner.unwrap_or_default();
        ColorPickerOutput { response: shown.output, events, screen_pick, choose, held, restored, space, model }
    }
}

/// What one pass of the body reports to the output.
#[derive(Default)]
struct Got {
    events: EditEvents<PickedColor>,
    screen_pick: Option<ScreenPickGesture>,
    /// The Choose Color press.
    choose: bool,
    /// Input a field committed held to its range.
    held: Option<HeldInput>,
    restored: bool,
    /// The space the user switched to in this pass; a given binding does not show it to the host otherwise.
    space: Option<ShownSpace>,
    /// The model the user switched to in this pass.
    model: Option<&'static str>,
}

/// One pass of the picker: its body settles the rules, shows the children and applies each child's output to the
/// bound colour in the same pass.
struct Run<'s, 'a> {
    system_panel: Option<&'s mut SystemPanel>,
    /// The picker's name, the label of the edits it makes itself.
    name: Arc<str>,
    full: bool,
    models: &'s [&'a dyn ColorModel],
    value: BindMut<'s, PickedColor>,
    host_echo: Option<bool>,
    mode: Option<BindMut<'s, AreaMode>>,
    web: Option<BindMut<'s, bool>>,
    /// The host's model of the Compact rows; without it `Memo.model` holds it.
    shown_model: Option<BindMut<'s, Option<&'static str>>>,
    /// The host's space of the Compact rows; without it the rows show the encoded colour.
    space: Option<BindMut<'s, ShownSpace>>,
    focus_lab_lightness: bool,
    focus_hsb_brightness: bool,
    lab_values_as_shown: bool,
    /// Colors whose model values the host gave with them.
    given: [Option<PickedColor>; 2],
    constrain: Option<ColorConstraint<'a>>,
    sampled: Option<Srgba>,
    /// The host's compare colour.
    compare: Option<Mixed<PickedColor>>,
    parts: &'s compact::Body<'a>,
    /// The colour after the edits landed so far.
    latest: PickedColor,
    /// No edit has landed on a colour-less picker yet.
    empty: bool,
    /// The edits landed, in order.
    events: EditEvents<PickedColor>,
}

impl<'a> Run<'_, 'a> {
    fn poll_panel(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>, rules: &Rules<'_>) {
        // Each pass polls its own reading; AppKit does not wake egui while its panel changes.
        let mut panel_color = None;
        if let Some(slot) = self.system_panel.as_mut() {
            match slot.poll(ui.ctx()) {
                Some(Ok(state)) => {
                    if !state.open && (state.color.is_none() || ui.input(|input| input.focused)) {
                        slot.close();
                    }
                    if let Some([r, g, b]) = state.color {
                        panel_color = Some(craft_theme::Rgba([r, g, b, self.latest.color.to_rgba().0[3]]).into());
                    }
                }
                Some(Err(error)) => {
                    slot.error = Some(error);
                    slot.close();
                    ui.ctx().request_repaint();
                }
                None => {}
            }
        }
        if let Some(color) = panel_color {
            let next = self.latest.with_color(color, rules);
            self.set(body, next);
        }
    }

    fn show(&mut self, ui: &mut Ui, body: &mut BodyCx<'_>) -> Got {
        let memo = Memo::of(ui.ctx(), body);
        // Only the Compact rows show a space; the Full layout's fields stay encoded whatever the host binds.
        let space = match self.space.as_ref() {
            Some(held) if !self.full => Some(held.read(&mut *body).and_then(|held| held.same().copied()).unwrap_or_default()),
            _ => None,
        };
        let shown_space = space.unwrap_or_default();
        let held_mode = self.mode.as_ref().and_then(|held| held.read(&mut *body)).and_then(|held| held.same().copied());
        let mut mode = held_mode.unwrap_or(memo.mode);
        let held_web = match self.web.as_ref() {
            Some(held) => held.read(&mut *body).and_then(|held| held.same().copied()).unwrap_or(false),
            None => memo.web,
        };
        let exact_rgb =
            self.models.iter().copied().find(|model| model.id() == "rgb" && model.channel_precision() == craft_theme::ChannelPrecision::Float32);
        let [opening, last] = self.given;
        let given = [opening, last, memo.first_given];
        let mut rules = Rules { web: held_web, constrain: self.constrain.clone(), exact_rgb, space: shown_space, given };

        // The Full layout shows a mode its models offer.
        if self.full {
            let offered = ColorPicker::offered(self.models);
            let wanted = offered.first().copied().filter(|first| !offered.contains(&mode) && *first != mode);
            if let Some(next) = wanted {
                self.write_mode(body, mode, next);
                mode = next;
            }
        }

        let first_show = !memo.opened;
        let held_model = self.shown_model.as_ref().and_then(|held| held.read(&mut *body)).and_then(|held| held.same().copied()).flatten();
        let wanted = if self.shown_model.is_some() { held_model } else { memo.model };
        let model = wanted.filter(|id| self.models.iter().any(|m| m.id() == *id)).or_else(|| self.models.first().map(|m| m.id()));
        let initial_focus = first_show && body.resolved.enabled && !self.parts.hex_unfocused;
        let lab_lightness_first = self.full && self.focus_lab_lightness && self.models.iter().any(|model| model.id() == LabModel.id());
        let hsb_brightness_first =
            self.full && self.focus_hsb_brightness && !lab_lightness_first && self.models.iter().any(|model| model.id() == HsbModel.id());
        let held = self.value.read(&mut *body).and_then(|held| held.same().copied());
        // A host that stores the colour alone gives back neither the model values (the hue of a grey) nor, through its
        // own units, the exact colour the picker emitted; showing that instead would read to the children as the host
        // changing the value under their gesture and cancel it. While the host holds what the picker emitted, the
        // picker shows its own copy. The host can identify an echo across an RGBA8 boundary, or explicitly reject one.
        // Drop the copy once the host supplies its own model, a different color or a mixed value, so returning to a
        // previously emitted color cannot restore stale model values.
        let echoed = held.filter(|held| held.model.is_none());
        let emitted = memo.emitted.filter(|mine| echoed.is_some_and(|held| same_color(&rules, mine.color, held.color, self.host_echo)));
        let held = emitted.or(held);
        let first = if first_show { held } else { memo.first };
        if first_show {
            rules.given[2] = first.filter(|first| rules.is_given(first));
        }
        {
            let memo = body.memory::<Memo>();
            memo.mode = mode;
            if self.shown_model.is_none() {
                memo.model = model;
            }
            memo.opened = true;
            memo.first = first;
            memo.first_given = rules.given[2];
            memo.emitted = emitted;
        }
        let compare = self.compare.unwrap_or_else(|| first.map_or(Mixed::Mixed, Mixed::Same));
        let empty = held.is_none();
        self.empty = empty;
        self.latest = held.unwrap_or(PickedColor::rgb(Srgba::BLACK));
        self.poll_panel(ui, body, &rules);
        if let Some(color) = self.sampled {
            let next = self.latest.with_color(color.with_alpha(self.latest.color.a), &rules);
            self.set(body, next);
        }

        let pass = Pass {
            shown: self.latest,
            empty,
            rules: rules.clone(),
            mode,
            model,
            space,
            web: held_web,
            compare,
            initial_focus,
            lab_lightness_first,
            hsb_brightness_first,
            lab_as_shown: self.lab_values_as_shown,
        };
        let mut got = Collected { empty, ..Collected::default() };
        self.parts.run(ui, &pass, &mut got);

        let before_children = self.latest.color.to_rgba();
        for edit in got.edits {
            self.land(body, edit);
        }
        for picked in got.clicks {
            self.set(body, picked.through(&rules));
        }
        if self.latest.color.to_rgba() != before_children
            && let Some(slot) = self.system_panel.as_mut().filter(|slot| slot.is_open())
        {
            let [r, g, b, _] = self.latest.color.to_rgba().0;
            if let Err(error) = slot.set([r, g, b]) {
                if !matches!(slot.poll(ui.ctx()), Some(Ok(state)) if !state.open && state.color.is_none()) {
                    slot.error = Some(error);
                }
                slot.close();
                ui.ctx().request_repaint();
            }
        }
        if got.choose
            && let Some(slot) = self.system_panel.as_mut()
        {
            let [r, g, b, _] = self.latest.color.to_rgba().0;
            let _ = slot.open([r, g, b]);
            ui.ctx().request_repaint();
        }
        if let Some(next) = got.mode_pick.filter(|next| *next != mode) {
            self.write_mode(body, mode, next);
            body.memory::<Memo>().mode = next;
        }
        if let Some(on) = got.web_pick.filter(|on| *on != held_web) {
            match self.web.as_mut() {
                Some(held) => {
                    let event = EditEvent::set(Mixed::Same(held_web), on, Arc::from("Only Web Colors"), None);
                    let _ = held.write(&mut *body, &event);
                }
                None => body.memory::<Memo>().web = on,
            }
            if on {
                let snapped_rules = Rules { web: true, ..rules.clone() };
                let snapped = snapped_rules.apply(self.latest.color);
                if !snapped_rules.same(snapped, self.latest.color) {
                    let next = self.latest.with_color(snapped, &snapped_rules);
                    self.set(body, next);
                }
            }
        }
        if let Some(next) = got.model_pick {
            match self.shown_model.as_mut() {
                Some(held) => {
                    let event = EditEvent::set(Mixed::Same(model), Some(next), Arc::from("Color model"), None);
                    let _ = held.write(&mut *body, &event);
                }
                None => body.memory::<Memo>().model = Some(next),
            }
        }
        // A given binding never writes (`BindMut::write`), so a switch is also reported on the output; only a switch
        // made in this pass, so a host that applies it does not see it again.
        let space_switch = got.space_pick.filter(|next| *next != shown_space);
        if let (Some(next), Some(held)) = (space_switch, self.space.as_mut()) {
            let event = EditEvent::set(Mixed::Same(shown_space), next, Arc::from("Color space"), None);
            let _ = held.write(&mut *body, &event);
        }
        Got {
            events: std::mem::take(&mut self.events),
            screen_pick: got.screen_pick,
            choose: got.choose,
            held: got.held,
            restored: got.restored,
            space: space_switch,
            model: got.model_pick.filter(|next| Some(*next) != model),
        }
    }

    /// Lands `event`, an edit of the colour: a gesture's end takes the colour it began from, the binding takes the
    /// event, and the pass reports it.
    fn land(&mut self, body: &mut BodyCx<'_>, mut event: EditEvent<PickedColor>) {
        match &mut event {
            EditEvent::Begin { id, before: Mixed::Same(start), .. } => body.memory::<Memo>().gesture = Some((*id, *start)),
            EditEvent::Commit { id, before, .. } => {
                if let Some((_, start)) = body.memory::<Memo>().gesture.take().filter(|(running, _)| *running == *id) {
                    *before = Mixed::Same(start);
                }
            }
            EditEvent::Cancel { id, before, .. } => {
                if let Some((_, start)) = body.memory::<Memo>().gesture.take().filter(|(running, _)| *running == *id) {
                    *before = Some(Mixed::Same(start));
                }
            }
            _ => {}
        }
        match &event {
            EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } | EditEvent::Set { after: value, .. } => self.latest = *value,
            EditEvent::Cancel { before: Some(Mixed::Same(start)), .. } => self.latest = *start,
            _ => {}
        }
        body.memory::<Memo>().emitted = Some(self.latest);
        let _ = self.value.write(&mut *body, &event);
        self.empty = false;
        self.events.push(event);
    }

    /// A one-shot change of the colour to `next`.
    fn set(&mut self, body: &mut BodyCx<'_>, next: PickedColor) {
        if next == self.latest {
            return;
        }
        let before = if self.empty { Mixed::Mixed } else { Mixed::Same(self.latest) };
        let event = EditEvent::set(before, next, self.name.clone(), None);
        self.land(body, event);
    }

    /// Sets the mode the host holds, if it holds one.
    fn write_mode(&mut self, body: &mut BodyCx<'_>, from: AreaMode, to: AreaMode) {
        if let Some(held) = self.mode.as_mut() {
            let event = EditEvent::set(Mixed::Same(from), to, Arc::from("Field shows"), None);
            let _ = held.write(&mut *body, &event);
        }
    }
}

/// Whether `a` and `b` are the same color but for the float steps a host's own units add. Where the picker works in
/// exact float RGB no step is allowed: the rules compare exactly. Without a host signal, an 8-bit RGBA change is
/// treated as a new color; an explicit echo may cross that boundary within the tolerance.
fn same_color(rules: &Rules<'_>, a: Srgba, b: Srgba, host_echo: Option<bool>) -> bool {
    if host_echo == Some(false) {
        return false;
    }
    if rules.exact_rgb.is_some() {
        return rules.same(a, b) && a.a == b.a;
    }
    (host_echo == Some(true) || a.to_rgba() == b.to_rgba())
        && [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a].iter().all(|step| step.abs() <= SAME_AS_EMITTED)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn a_close_host_color_in_a_different_rgb8_bucket_does_not_reuse_the_picker_color() {
        let rules = Rules { web: false, constrain: None, exact_rgb: None, space: ShownSpace::Encoded, given: [None; 3] };
        let original = Srgba::rgb(0.50004, 0.25, 0.8);
        let rounded_trip = Srgba::rgb(0.50005, 0.25, 0.8);
        let host_changed = Srgba::rgb(0.49996, 0.25, 0.8);
        assert!(same_color(&rules, original, rounded_trip, None));
        assert!(!original.same_rgb8(host_changed));
        assert!(!same_color(&rules, original, host_changed, None));
    }

    #[trial]
    fn host_echo_signals_respect_channel_tolerance_and_exact_rgb() {
        let float_rgb = craft_theme::FloatRgbModel::raw();
        let ordinary = Rules { web: false, constrain: None, exact_rgb: None, space: ShownSpace::Encoded, given: [None; 3] };
        let exact = Rules { exact_rgb: Some(&float_rgb), ..ordinary.clone() };
        let original = Srgba::rgb(0.50004, 0.50004, 0.50004).with_alpha(0.50004);
        for channel in 0..4 {
            let mut nearby = original;
            match channel {
                0 => nearby.r = 0.49996,
                1 => nearby.g = 0.49996,
                2 => nearby.b = 0.49996,
                _ => nearby.a = 0.49996,
            }
            assert!(same_color(&ordinary, original, nearby, Some(true)), "an identified echo keeps channel {channel}");
            assert!(!same_color(&ordinary, original, nearby, None), "an unmarked change crosses channel {channel}'s displayed boundary");
            assert!(!same_color(&ordinary, original, nearby, Some(false)), "an independent change discards channel {channel}");
            assert!(!same_color(&exact, original, nearby, Some(true)), "exact RGB does not accept a changed channel {channel}");
            let mut distant = original;
            match channel {
                0 => distant.r -= 0.001,
                1 => distant.g -= 0.001,
                2 => distant.b -= 0.001,
                _ => distant.a -= 0.001,
            }
            assert!(!same_color(&ordinary, original, distant, Some(true)), "even an identified echo must respect channel {channel}'s tolerance");
        }
        let rounded_trip = Srgba::rgb(0.50005, 0.50005, 0.50005).with_alpha(0.50005);
        assert!(same_color(&ordinary, original, rounded_trip, None), "small round trips within every displayed channel's bucket remain echoes");
        assert!(same_color(&exact, original, original, Some(true)));
        assert!(same_color(&exact, original, original, None));
        assert!(!same_color(&exact, original, original, Some(false)));
        assert!(!same_color(&ordinary, original, original, Some(false)));
        assert!(!same_color(&ordinary, original, Srgba { r: f32::NAN, ..original }, Some(true)));
    }
}
