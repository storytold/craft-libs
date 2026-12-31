//! [`SwatchPair`]: two overlapping colour wells, foreground over background or fill over stroke.

use craft_behavior::{EditEvents, Flow, HitLevel, HitPriority, HitShape, Metrics, Mixed, NavShape, PartKey, PressPhase, Proposal, Roving, Sense};
use craft_theme::{Srgba, WellShape};
use craft_ui::buttons::IconButton;
use craft_ui::choice::{ChoiceWords, RingWell, Swatch, SwatchMetrics, SwatchStyle};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DragPreview, DropMark, DropOperation, DropTarget, Edit as _, EditResponse, Focus as _, MeasureCx,
    Meta as _, Name, Outcome, Overlay, OverlayUi, Overlays as _, PaintUi, PartsCx, Pointer as _, Props as _, Remember as _, Role, WordSetCx as _,
};
use craft_ui::primitives::{DataWidth, Glyph, IconSpec, MixedMark, PaintShape, StrokeWidth};
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, Flags, FocusLook, GlyphRole, State, StyleColor, StyleCx, SurfaceEdge, SurfaceStyle, UiTokens, grown, within};
use egui::emath::GuiRounding as _;
use egui::{Color32, CornerRadius, Painter, Pos2, Rangef, Rect, Response, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use std::f32::consts::FRAC_1_SQRT_2;

use super::paint_chip::{WellLook, paint_mixed_ring_well, paint_well};
use super::popover::compact_picker;
use super::{ColorPicker, Paint, PaintWords, PickedColor, ScreenPickGesture};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// One of the wells, `WELL.at(0)` the primary and `WELL.at(1)` the secondary.
const WELL: PartKey = PartKey::new("well");
/// The Default Colours button.
const DEFAULT: PartKey = PartKey::new("default");
/// The preset button.
const PRESET: PartKey = PartKey::new("preset");
/// The Swap Colours button.
const SWAP: PartKey = PartKey::new("swap");

/// The largest side of a well that grows with its room. Half of it, with the outline, the frame and the widest gap a
/// theme may set (32 points) round the well, stays under the 255 points a [`CornerRadius`] holds, so a round well and
/// the lines round it are circles at every size.
const MOST_WELL: f32 = 400.0;

/// One of a [`SwatchPair`]'s wells. The primary one is at the start, top, the secondary one is
/// offset towards the end and down: foreground and background, or fill and stroke.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Well {
    #[default]
    /// The primary well: at the start, top.
    Primary,
    /// The secondary well: offset towards the end and down.
    Secondary,
}

impl Well {
    /// The other well.
    pub fn other(self) -> Well {
        match self {
            Well::Primary => Well::Secondary,
            Well::Secondary => Well::Primary,
        }
    }

    fn index(self) -> u64 {
        match self {
            Well::Primary => 0,
            Well::Secondary => 1,
        }
    }

    fn of(index: u64) -> Well {
        if index == 0 { Well::Primary } else { Well::Secondary }
    }
}

/// What a [`SwatchPair`] shows for one well.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PairWell {
    label: Label,
    paint: Mixed<Paint>,
    ring: bool,
    mixed_mark: MixedMark,
}

impl PairWell {
    /// A well named `label` (its accessible name and tooltip, translated: "Foreground colour") of the host's `color`;
    /// `Mixed::Mixed` for a selection whose fills differ, shown as the mixed well.
    pub fn new(label: impl Into<Label>, color: impl Into<Mixed<Srgba>>) -> Self {
        let paint = match color.into() {
            Mixed::Same(color) => Mixed::Same(Paint::Solid(color)),
            Mixed::Mixed => Mixed::Mixed,
        };
        Self { label: label.into(), paint, ring: false, mixed_mark: MixedMark::default() }
    }

    /// A well named `label` showing any paint through `paint_well`; `Mixed::Mixed` for a selection whose paints differ.
    /// A ring well clips the face to its band; the popover picker starts from the solid colour or the first stop.
    pub fn paint(label: impl Into<Label>, paint: impl Into<Mixed<Paint>>) -> Self {
        Self { label: label.into(), paint: paint.into(), ring: false, mixed_mark: MixedMark::default() }
    }

    /// Draws the well as a ring (a stroke, as DesignCraft's stroke well) instead of a filled square. The middle shows
    /// what is behind it. A mixed well is a neutral ring with its [`mixed_mark`](Self::mixed_mark) in the middle.
    #[must_use]
    pub fn ring(mut self, ring: bool) -> Self {
        self.ring = ring;
        self
    }

    /// The mark the well shows while its paint is `Mixed`: the dash (the default), or a question mark. It is in the middle
    /// of the well in front, and in the part of the well behind that the front one leaves in view.
    #[must_use]
    pub fn mixed_mark(mut self, mark: MixedMark) -> Self {
        self.mixed_mark = mark;
        self
    }
}

/// The style of a swatch pair.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SwatchPairStyle {
    /// The least size and the padding. The wells and the buttons stand at the start edge inside the padding, spaced by
    /// `step`, at the size the room the padding leaves gives them; `gap` is the front well's.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The side of a well: `size.icon.lg`.
    pub well: f32,
    /// The offset of the secondary well from the primary one on both axes: `size.icon.sm`.
    pub step: f32,
    /// The corners of a square well: the swatch's. A round one (`round`) is a circle whatever they are.
    pub radius: CornerRadius,
    /// Whether the wells are round (`shape.wells`): they take the pointer inside their circle only.
    pub round: bool,
    /// The gap in the panel's colour round the front well, and between a framed well and its frame: `space.gap.tight`.
    pub gap: f32,
    /// `gap` by the tokens.
    #[style(closed = "it is what `gap` starts from, which tells a gap an adjustment enlarged")]
    own_gap: f32,
    /// The side of a button, the icon slot of a control; its glyph keeps the icon button's size.
    pub buttons: f32,
    /// The outline just outside a well.
    pub edge: StyleColor,
    /// The outline's width: `stroke.thin`.
    pub outline: f32,
    /// The frame round the active well where the pair frames it (`frame_active`).
    pub frame: StyleColor,
    /// The light line just inside a well's edge, so any colour reads against the surface.
    pub mark: StyleColor,
    /// A swatch's look, for the lines that stand out from a ring well's colour.
    #[style(closed = "it is the swatch's own style; an `Adjust` of `SwatchStyle` changes both")]
    swatch: SwatchStyle,
    /// The No Color well's fill: the paint chip's.
    pub none_fill: StyleColor,
    /// The No Color well's diagonal: the paint chip's.
    pub none_mark: StyleColor,
}

impl SwatchPairStyle {
    /// The corners of a well drawn `side` wide: half of it where the wells are round, so a well that fits its room stays
    /// a circle, else the swatch's.
    fn corners(&self, side: f32) -> CornerRadius {
        if self.round { UiTokens::corner(side / 2.0) } else { self.radius }
    }
}

/// What a [`SwatchPair`]'s wells take of a dragged payload: `SwatchPair::accepts`.
pub struct DropAccepts<'a, P>(Box<AcceptsFn<'a, P>>);

/// The host's test of a payload over a well.
type AcceptsFn<'a, P> = dyn Fn(Well, &P) -> bool + 'a;

impl<'a, P> DropAccepts<'a, P> {
    /// A test that runs `accepts` on the well and the payload.
    pub fn new(accepts: impl Fn(Well, &P) -> bool + 'a) -> Self {
        DropAccepts(Box::new(accepts))
    }
}

/// A closure that sets up the picker of the popup.
pub struct PickerSetup<'a>(Box<dyn Fn(ColorPicker<'a>) -> ColorPicker<'a> + 'a>);

impl<'a> PickerSetup<'a> {
    /// A setup that runs `setup` on the popup's picker.
    pub fn new(setup: impl Fn(ColorPicker<'a>) -> ColorPicker<'a> + 'a) -> Self {
        PickerSetup(Box::new(setup))
    }
}

/// The well whose popup is open.
#[derive(Clone, Copy, Default)]
struct Opened(Option<u64>);

/// The start time of the last press that began a payload drag. Kept to that press's release, whose own phase does not
/// say that it dragged; the time tells it from the release of a later press.
#[derive(Clone, Copy, Default)]
struct Dragged(Option<f64>);

/// What a swatch pair reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct SwatchPairOutput<P = ()> {
    /// The pair's response.
    pub response: Response,
    /// The active well after this pass: the host's, or the one the user chose.
    pub active: Well,
    /// The user made another well active in this pass.
    pub activated: bool,
    /// The well clicked in this pass, by the pointer or by Enter or Space on the focused well (with the popup on,
    /// Enter opens the popup instead). Reported whether or not the click made the well active.
    pub clicked: Option<Well>,
    /// The well double-clicked in this pass.
    pub double_clicked: Option<Well>,
    /// The well whose press ended in this pass away from it, over the other well or outside both, and was no click. A
    /// press let go within the click tolerance of where it went down can be a click wherever that is: it then reports
    /// `clicked`, not this. A press that dragged the well's payload (`drags`) reports none.
    pub released_away: Option<Well>,
    /// The edits of the picker in the popup, in order; empty while no popup is open.
    pub events: EditEvents<PickedColor>,
    /// The well `events` belong to: the one whose popup is open.
    pub well: Well,
    /// The swap button was pressed.
    pub swap: bool,
    /// The default button was pressed.
    pub defaults: bool,
    /// The preset button ([`SwatchPair::preset_button`]) was pressed.
    pub preset: bool,
    /// The picker's screen eyedropper press: the host answers through [`SwatchPair::sampled`].
    pub screen_pick: Option<ScreenPickGesture>,
    /// The well whose popup is open after this pass.
    pub open: Option<Well>,
    /// The edit of the active well: another well made active is one `Set`.
    pub choice: EditResponse<Well>,
    /// A payload released on a well that accepts it: the well and the payload.
    pub dropped: Option<(Well, P)>,
    /// The well a dragged payload that it accepts is over.
    pub over: Option<Well>,
}

impl<P> Outcome for SwatchPairOutput<P> {
    type Value = Well;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.choice.story_facts()
    }
}

/// Two overlapping colour wells, the active one in front, as PhotoCraft's foreground and background chips and
/// DesignCraft's fill and stroke proxy.
///
/// - The host holds the active well and the colours. A click on a well, or an arrow key while one has the focus,
///   makes it active and returns it as [`SwatchPairOutput::active`]; it is drawn in front with a gap in the colour the
///   pair sits on round it. The wells keep their places.
/// - [`frame_active(true)`](SwatchPair::frame_active), as Photoshop's Color panel: the primary well stays in front
///   and the active well, whichever it is, has a frame round it.
/// - A double-click, or Enter on the focused well, opens a popup with the Compact picker, which edits that well's
///   colour (`edit`, `well`, `open`); a click outside closes it.
/// - Host-picker mode, as PhotoCraft's tool rail: [`popover(false)`](SwatchPair::popover) turns the popup off, so a
///   click, or Enter or Space on the focused well, reports `clicked` and a double-click `double_clicked` for the host
///   to open its own picker. `click_activates(false)` keeps the host's active well in front whatever is clicked; the
///   arrow keys then move the focus between the wells without changing it.
/// - The optional buttons ([`swap_button`](SwatchPair::swap_button), [`default_button`](SwatchPair::default_button))
///   are icons in a row over the wells, the default one at the start and the swap one at the end, as Photoshop's. A
///   [`preset_button`](SwatchPair::preset_button) stands after the default one.
/// - A pair in a room narrower than its wells draws smaller wells and buttons that fit it. With
///   [`fill_width(true)`](SwatchPair::fill_width), as under a two-column tool rail, the wells also grow to take a wider
///   room, and the buttons keep their size at its two ends.
/// - The wells are one roving group: Tab arrives at the active well; Left and Up go to the primary one, Right and
///   Down to the secondary one (mirrored right to left).
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(overlay, content_painter, probe(SwatchPair<'static, u8>))]
pub struct SwatchPair<'a, P: Clone + Send + Sync + 'static = ()> {
    #[common]
    common: Common,
    wells: [PairWell; 2],
    active: Bind<'a, Well>,
    /// The Swap Colours button's name; without it there is no button.
    #[prop(into)]
    swap_button: Option<Label>,
    /// The Default Colours button's name; without it there is no button.
    #[prop(into)]
    default_button: Option<Label>,
    /// The front and back colours of the Default Colours button's glyph. A missing colour draws a No Color mark.
    /// Without this prop, the glyph shows the traditional black square over white.
    #[prop]
    default_button_colors: Option<[Option<Srgba>; 2]>,
    /// The preset button's name and the front and back colours of its glyph; without it there is no button.
    preset_button: Option<(Label, [Option<Srgba>; 2])>,
    /// Whether a double-click or Enter opens the popup; off, the pair is in host-picker mode.
    #[prop]
    popover: bool,
    /// Whether a click or an arrow makes a well active.
    #[prop]
    click_activates: bool,
    /// Whether the active well is shown by a frame round it, the primary well staying in front, instead of by being
    /// in front.
    #[prop]
    frame_active: bool,
    /// Whether the wells grow, in proportion, to take the width of a room wider than their full size, which makes the
    /// pair taller too; the buttons and the widths of the outlines, the gap and the frame stay. Off, the pair is never
    /// wider than its full size. Where the layout offers no definite width the pair keeps its full size, and a well
    /// stops growing at 400 points. When height limits growth, the wells stay at the start edge and the buttons at the
    /// ends of their width.
    ///
    /// Under a tool rail, use it with [`footer_scrolls`](craft_ui::rails::ToolRail::footer_scrolls): the rail measures
    /// a footer it keeps in view before it knows its width, with the pair at its full size.
    #[prop]
    fill_width: bool,
    /// The host's answer to the picker's screen eyedropper.
    #[prop]
    sampled: Option<Srgba>,
    /// Sets up the popup's picker.
    #[prop(func = "Fn(ColorPicker<'a>) -> ColorPicker<'a>")]
    picker: Option<PickerSetup<'a>>,
    /// The payload each well drags past the slop (`None`: that well drags nothing).
    drags: Option<[Option<P>; 2]>,
    /// What each well accepts of a dragged payload: the well is a drop target for the payloads this allows.
    #[prop(func = "Fn(Well, &P) -> bool")]
    accepts: Option<DropAccepts<'a, P>>,
    dropped: Option<(Well, P)>,
    over: Option<Well>,
    clicked: Option<Well>,
    double_clicked: Option<Well>,
    released_away: Option<Well>,
    activated: bool,
    swap: bool,
    defaults: bool,
    preset: bool,
    edit: EditEvents<PickedColor>,
    edited: Option<Well>,
    screen_pick: Option<ScreenPickGesture>,
}

impl<'a> SwatchPair<'a, ()> {
    /// A pair named `label` of `wells`, primary first; `active` is the well in front.
    pub fn new(label: impl Into<Label>, wells: [PairWell; 2], active: Bind<'a, Well>) -> Self {
        SwatchPair {
            common: Common::new(),
            wells,
            active,
            swap_button: None,
            default_button: None,
            default_button_colors: None,
            preset_button: None,
            popover: true,
            click_activates: true,
            frame_active: false,
            fill_width: false,
            sampled: None,
            picker: None,
            drags: None,
            accepts: None,
            dropped: None,
            over: None,
            clicked: None,
            double_clicked: None,
            released_away: None,
            activated: false,
            swap: false,
            defaults: false,
            preset: false,
            edit: EditEvents::new(),
            edited: None,
            screen_pick: None,
        }
        .label(label)
    }

    /// The payload each well drags past the slop, primary first (`None`: that well drags nothing); a mixed well drags
    /// nothing whatever it is given. Set before `accepts`, which is typed by the payload.
    pub fn drags<Q: Clone + Send + Sync + 'static>(self, payloads: [Option<Q>; 2]) -> SwatchPair<'a, Q> {
        SwatchPair {
            common: self.common,
            wells: self.wells,
            active: self.active,
            swap_button: self.swap_button,
            default_button: self.default_button,
            default_button_colors: self.default_button_colors,
            preset_button: self.preset_button,
            popover: self.popover,
            click_activates: self.click_activates,
            frame_active: self.frame_active,
            fill_width: self.fill_width,
            sampled: self.sampled,
            picker: self.picker,
            drags: Some(payloads),
            accepts: None,
            dropped: None,
            over: None,
            clicked: self.clicked,
            double_clicked: self.double_clicked,
            released_away: self.released_away,
            activated: self.activated,
            swap: self.swap,
            defaults: self.defaults,
            preset: self.preset,
            edit: self.edit,
            edited: self.edited,
            screen_pick: self.screen_pick,
        }
    }
}

impl<'a, P: Clone + Send + Sync + 'static> SwatchPair<'a, P> {
    /// Adds a second small button named `label` after the Default Colours one, for a fixed pair of colours beside the
    /// document's own defaults (plain white and black). Its glyph shows `colors`, the front one first; a missing colour
    /// draws a No Color mark. A press is reported as [`SwatchPairOutput::preset`] and changes no well by itself. There
    /// is no such button by default. Like the other buttons it takes the pointer only, so the host offers its action as
    /// a command too.
    ///
    /// Without a Default Colours button it stands at the start of the row. The wells stay where they are in a pair that
    /// has another button; as the only button it adds the row over them. Where the row is too narrow for every button at
    /// its full size, the buttons share its width.
    #[must_use]
    pub fn preset_button(mut self, label: impl Into<Label>, colors: [Option<Srgba>; 2]) -> Self {
        self.preset_button = Some((label.into(), colors));
        self
    }

    /// The payload well `i` drags: none for a well without one or a mixed one.
    fn payload(&self, i: usize) -> Option<&P> {
        self.drags.as_ref()?[i].as_ref().filter(|_| self.wells[i].paint.same().is_some())
    }

    fn has_buttons(&self) -> bool {
        self.swap_button.is_some() || self.default_button.is_some() || self.preset_button.is_some()
    }

    /// The rects of the default, preset and swap buttons in logical coordinates from the pair's start edge: default
    /// colours at the start with the preset after it, swap at the end. The preset stands at the start where there is no
    /// default button. Buttons that do not fit side by side are narrower and keep their height.
    fn button_rects(&self, style: &SwatchPairStyle, size: Vec2) -> [Rect; 3] {
        let (width, height) = (self.width_at(style, size), self.button_side(style, size));
        let shown = [self.default_button.is_some(), self.preset_button.is_some(), self.swap_button.is_some()];
        let count = shown.into_iter().filter(|shown| *shown).count();
        let side = height.min(width / count.max(1) as f32);
        let preset = if self.default_button.is_some() { side } else { 0.0 };
        [0.0, preset, width - side].map(|x| Rect::from_min_size(pos2(x, 0.0), vec2(side, height)))
    }

    /// The height of the button row in `size`, a button's side: it shrinks with the wells and does not grow with them.
    fn button_side(&self, style: &SwatchPairStyle, size: Vec2) -> f32 {
        style.buttons * self.scale(style, size).min(1.0)
    }

    /// What the style's padding leaves of `size`: the wells and the buttons are as large as it lets them be.
    fn inside(style: &SwatchPairStyle, size: Vec2) -> Vec2 {
        let padding = style.metrics.padding;
        size - vec2(padding.start + padding.end, padding.top + padding.bottom)
    }

    /// The pair's width in `room`: the wells' full width, or `room` where it is narrower or the pair fills its width.
    fn width_in(&self, style: &SwatchPairStyle, room: f32) -> f32 {
        if room.is_finite() { within(room, 0.0, self.most_width(style)) } else { self.wells(style).x }
    }

    /// The pair's width in `size`: height limits growth after the buttons and the edges, but never shrinks the wells.
    fn width_at(&self, style: &SwatchPairStyle, size: Vec2) -> f32 {
        let width = self.width_in(style, size.x);
        let full = self.wells(style).x;
        let buttons = if self.has_buttons() { style.buttons } else { 0.0 };
        // A measured height can lose a fraction of a point in layout rounding.
        if width > full && size.y + 0.01 < width + buttons { width.min((size.y - buttons).max(full)) } else { width }
    }

    /// The widest the pair gets: the wells' full width, or, where the pair fills its width, the width at which a well
    /// is [`MOST_WELL`] on a side.
    fn most_width(&self, style: &SwatchPairStyle) -> f32 {
        let full = self.wells(style).x;
        if !self.fill_width || style.well <= 0.0 {
            return full;
        }
        full.max((style.well + style.step) * MOST_WELL / style.well + 2.0 * self.edge(style))
    }

    /// How much the wells and their offset are scaled in `size`: 1 at the wells' full size, less in a narrower room,
    /// and more in a wider one only where the pair fills its width and the height allows it.
    fn scale(&self, style: &SwatchPairStyle, size: Vec2) -> f32 {
        let natural = style.well + style.step;
        let room = self.width_at(style, size) - 2.0 * self.edge(style);
        if natural <= 0.0 { 1.0 } else { (room / natural).max(0.0) }
    }

    /// The side of a well and the secondary well's offset in `size` ([`scale`](Self::scale)).
    fn fitted(&self, style: &SwatchPairStyle, size: Vec2) -> (f32, f32) {
        let scale = self.scale(style, size);
        (style.well * scale, style.step * scale)
    }

    /// The room round a well's edge: its outline, or a gap an app enlarged, and the frame a gap outside the outline where
    /// the pair frames the active well.
    fn edge(&self, style: &SwatchPairStyle) -> f32 {
        if self.frame_active { 2.0 * style.outline + style.gap } else { style.outline.max(grown(style.gap, style.own_gap)) }
    }

    /// The size of the two wells with the room round their edges.
    fn wells(&self, style: &SwatchPairStyle) -> Vec2 {
        Vec2::splat(style.well + style.step + 2.0 * self.edge(style))
    }

    /// The well drawn in front, which takes the pointer where the wells overlap.
    fn front(&self, active: Well) -> Well {
        if self.frame_active { Well::Primary } else { active }
    }

    /// The wells' rects in logical coordinates from the pair's start edge, primary first, inside their outlines.
    fn well_rects(&self, style: &SwatchPairStyle, size: Vec2) -> [Rect; 2] {
        // The buttons' squares hold their glyphs with room round them, so the wells follow without a gap.
        let edge = self.edge(style);
        let top = if self.has_buttons() { self.button_side(style, size) } else { 0.0 } + edge;
        let (well, step) = self.fitted(style, size);
        let square = Vec2::splat(well);
        let primary = Rect::from_min_size(pos2(edge, top), square);
        let end = edge + well + step;
        let secondary = Rect::from_min_size(pos2(end - well, top + step), square);
        [primary, secondary]
    }

    /// The place of the wells and the buttons in the pair's `rect` on screen: what the style's padding leaves of it.
    fn place(style: &SwatchPairStyle, rect: Rect, rtl: bool) -> Flow {
        Flow::new(Flow::new(rect, rtl).inset(style.metrics.padding), rtl)
    }

    /// The wells' rects in the pair's `rect` on screen, primary first.
    fn placed(&self, style: &SwatchPairStyle, rect: Rect, rtl: bool) -> [Rect; 2] {
        let flow = Self::place(style, rect, rtl);
        let place = flow.rect();
        self.well_rects(style, place.size()).map(|logical| flow.to_physical(logical.translate(place.min.to_vec2())))
    }
}

/// The side of one well of a pair: the large icon size.
pub fn well_side(tokens: &UiTokens) -> f32 {
    tokens.size.icon.lg
}

/// The corners of a pair's wells: half the side when the theme's wells are `round`, else `square`.
pub fn well_radius(tokens: &UiTokens, round: bool, square: CornerRadius) -> CornerRadius {
    if round { UiTokens::corner(well_side(tokens) / 2.0) } else { square }
}

impl<P: Clone + Send + Sync + 'static> Component for SwatchPair<'_, P> {
    const ROLE: Role = Role::GROUP;

    type Style = SwatchPairStyle;
    type Output = SwatchPairOutput<P>;

    fn style(cx: &StyleCx<'_>, _: SwatchPairStyleKey<P>) -> SwatchPairStyle {
        let colors = &cx.tokens.color;
        let well = well_side(cx.tokens);
        let round = cx.tokens.shape.wells == WellShape::Round;
        let radius = well_radius(cx.tokens, round, SwatchMetrics::of(cx).radius);
        SwatchPairStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            well,
            step: cx.tokens.size.icon.sm,
            radius,
            round,
            gap: cx.tokens.space.gap.tight,
            own_gap: cx.tokens.space.gap.tight,
            buttons: cx.control().icon,
            edge: cx.color(colors.line.control_edge),
            outline: cx.tokens.stroke.thin,
            frame: cx.color(colors.text.muted),
            mark: cx.color(colors.text.normal),
            none_fill: cx.color(colors.surface.sunken),
            none_mark: cx.color(colors.status.bad.solid),
            swatch: cx.adjusted_style(Swatch::style(cx, Swatch::new(Label::default(), Srgba::BLACK).style_key())),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// A pair that fills its width is as tall as its wells are at that width.
    fn height_follows_width(&self) -> bool {
        self.fill_width
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // A pair in a narrower room (a one-column tool rail) draws smaller wells that fit it; one that fills its width
        // draws larger wells in a wider room, and is as tall as they are at the width its body gives it
        // (`height_follows_width`).
        let style = cx.style;
        let room = match cx.proposal {
            Proposal::Width(width) | Proposal::Size(Vec2 { x: width, .. }) if self.fill_width => Some(Self::inside(style, vec2(width, 0.0)).x),
            _ => cx.room,
        };
        let width = match room {
            Some(room) => self.width_in(style, room),
            // A column sized from its content offers no room in its measuring run: this asks it to measure the pair
            // again at the width it settles on.
            None if self.fill_width => cx.picture_size(self.wells(style).x, self.most_width(style), |width| width).x,
            None => self.width_in(style, f32::INFINITY),
        };
        let size = match cx.proposal {
            Proposal::Size(size) if self.fill_width => Self::inside(style, size),
            _ => vec2(width, f32::INFINITY),
        };
        let width = self.width_at(style, size);
        let (well, step) = self.fitted(style, size);
        let wells = Vec2::splat(well + step + 2.0 * self.edge(style));
        if self.has_buttons() { vec2(width, wells.y + self.button_side(style, size)) } else { vec2(width, wells.y) }
    }

    fn bind(&mut self) -> Option<BindMut<'_, Well>> {
        Some(self.active.reborrow())
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let rects = self.placed(cx.style, rect, cx.flow.is_rtl());
        let active = cx.value().copied().unwrap_or_default();
        let on_top = self.front(active);
        for (i, at) in rects.into_iter().enumerate() {
            let well = Well::of(i as u64);
            let front = well == on_top;
            let sense = if self.payload(i).is_some() { Sense::CLICK | Sense::FOCUS | Sense::DRAG } else { Sense::CLICK | Sense::FOCUS };
            let mut flags = Flags::empty();
            flags.set(Flags::MIXED, self.wells[i].paint.same().is_none());
            flags.set(Flags::CHECKED, well == active);
            let shape = well_shape(cx.style, at);
            let part = cx
                .part(WELL.at(i as u64), shape)
                .sense(sense)
                .priority(HitPriority::new(HitLevel::Body, u8::from(front)))
                .flags(flags)
                .focusable()
                .tooltip(self.wells[i].label.clone());
            // Focus arrives at the active well, so arriving makes no other well active.
            let part = if well == active { part.selected() } else { part };
            if self.popover {
                part.pointer_only("Enter opens the picker");
            }
        }
        let flow = Self::place(cx.style, rect, cx.flow.is_rtl());
        let place = flow.rect();
        let [default, preset, swap] = self.button_rects(cx.style, place.size());
        let preset_name = self.preset_button.as_ref().map(|(name, _)| name);
        for (key, button, name) in
            [(DEFAULT, default, self.default_button.as_ref()), (PRESET, preset, preset_name), (SWAP, swap, self.swap_button.as_ref())]
        {
            if let Some(name) = name {
                let at = flow.to_physical(button.translate(place.min.to_vec2()));
                cx.part(key, at).sense(Sense::CLICK).tooltip(name.clone()).pointer_only("The host's commands of the same names");
            }
        }
        cx.roving(Roving::new(NavShape::Flat));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // Asking registers the popup for this pass, which the overlay hook needs even while it stays closed. A pair in
        // host-picker mode has no popup, so its group offers no Expand.
        if self.popover {
            let _ = cx.popup("picker").is_open(cx);
        }
        let active = cx.value().copied().unwrap_or_default();
        for i in 0..2u64 {
            let well = Well::of(i);
            let press = cx.part(WELL.at(i)).press;
            if let PressPhase::DragStart { start, .. } = press.phase
                && let Some(payload) = self.payload(i as usize)
            {
                cx.memory::<Dragged>().0 = Some(start.time);
                cx.start_drag(payload.clone(), DragPreview::None);
            }
            if let PressPhase::Release { start, pos, click: false, .. } = press.phase
                && cx.memory::<Dragged>().0 != Some(start.time)
            {
                let rects = self.placed(cx.style, cx.rect, cx.flow.is_rtl());
                let front = self.front(active);
                // A well's clipped-away part is off the well, as it is for the press.
                let under =
                    [front, front.other()].into_iter().find(|w| cx.visible.contains(pos) && well_shape(cx.style, rects[w.index() as usize]).hit(pos));
                if under != Some(well) {
                    self.released_away = Some(well);
                }
            }
            if let PressPhase::Release { start, click: true, .. } = press.phase {
                self.clicked = Some(well);
                if start.clicks >= 2 {
                    self.double_clicked = Some(well);
                }
                if self.click_activates && well != active {
                    cx.set(well);
                    self.activated = true;
                }
                if self.popover && start.clicks >= 2 {
                    cx.memory::<Opened>().0 = Some(i);
                    let popup = cx.popup("picker");
                    popup.open(cx);
                }
            }
            if matches!(cx.part_activated(WELL.at(i)), Some(FireSource::Key | FireSource::Access)) {
                if self.popover {
                    cx.memory::<Opened>().0 = Some(i);
                    let popup = cx.popup("picker");
                    popup.open(cx);
                } else {
                    self.clicked = Some(well);
                }
            }
        }
        // An Expand on the pair itself reaches it as a keyed activation of its root, with no well activated: it opens
        // the active well's picker.
        let by_well = (0..2u64).any(|i| cx.part_activated(WELL.at(i)).is_some());
        if self.popover && !by_well && cx.activation().is_some_and(|activation| activation.by_key) {
            cx.memory::<Opened>().0 = Some(active.index());
            let popup = cx.popup("picker");
            popup.open(cx);
        }
        self.defaults |= cx.part_activated(DEFAULT).is_some();
        self.preset |= cx.part_activated(PRESET).is_some();
        self.swap |= cx.part_activated(SWAP).is_some();
        // Focus moving onto a well (an arrow, a click) makes it active; focus resting on a well leaves the host's
        // choice of another one alone.
        if self.click_activates
            && cx.is_focused()
            && let Some(part) = cx.focus_arrived()
            && part.key == WELL
            && let Some(well) = part.index.map(Well::of)
            && well != active
        {
            cx.set(well);
            self.activated = true;
        }
        if cx.resolved.enabled
            && let Some(DropAccepts(accepts)) = &self.accepts
        {
            let target = WellsTarget {
                rects: self.placed(cx.style, cx.rect, cx.flow.is_rtl()),
                front: self.front(active),
                round: cx.style.round,
                mixed: [0, 1].map(|i| self.wells[i].paint.same().is_none()),
                accepts: &**accepts,
            };
            self.over = cx.dragging::<P>().and_then(|(payload, at)| target.takes(&payload, at));
            self.dropped = cx.drop_target(&target);
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        // Without the popover the pair registered no popup this pass.
        if !self.popover {
            return;
        }
        let popup = cx.popup("picker");
        let opened = cx.memory::<Opened>().0.map_or(Well::Primary, Well::of);
        let well = &self.wells[opened.index() as usize];
        let (color, name) = (solid_of(&well.paint), well.label.clone());
        let setup = self.picker.as_ref();
        let sampled = self.sampled;
        let shown = ui.show(popup, Overlay::popover(), |ui, _| {
            let mut picker = compact_picker(name.clone(), Bind::given(PickedColor::rgb(color)), sampled).alpha(true).eyedropper(true);
            if let Some(setup) = setup {
                picker = (setup.0)(picker);
            }
            picker.show(ui)
        });
        if let Some(picked) = shown {
            self.edit = picked.events;
            self.edited = Some(opened);
            self.screen_pick = picked.screen_pick;
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        for (i, well) in self.wells.iter().enumerate() {
            let value = match well.paint.same() {
                Some(paint) => paint_value(&cx.words::<PaintWords>(), paint),
                None => cx.words::<ChoiceWords>().swatch_mixed.as_str().to_owned(),
            };
            // The two wells are a choice of the active colour: radios, the front one checked, with the colour as value,
            // each named by its own label ("Fill", "Stroke"), not the pair's.
            let node = access.node(WELL.at(i as u64), Role::RADIO_BUTTON);
            node.name = Name::Text(cx.env.resolve(&well.label).as_str().to_owned());
            node.value(value);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let rects = self.placed(style, cx.rect, cx.flow.is_rtl());
        let active = cx.value().copied().unwrap_or_default();
        // The back well first, then the front one with a gap round it: being in front, or the frame, shows the active well.
        // The gap is a patch of the surface the pair sits on (a panel, a tool rail's chrome), fill only. The back well's
        // frame is painted before the front well, which covers it where they overlap. A room too narrow for the wells'
        // edges leaves no wells, so their outlines, frame and gap are not drawn either.
        if self.scale(style, Self::inside(style, cx.rect.size())) > 0.0 {
            let corners = style.corners(rects[0].width());
            let halo = UiTokens::corner(f32::from(corners.nw) + style.gap);
            let ground = ui.with_style(cx.resolved.variant, |scope| SurfaceStyle {
                radius: halo,
                edge: SurfaceEdge::None,
                shadow: None,
                ..scope.surface(cx.env.surface())
            });
            let front = self.front(active);
            for well in [front.other(), front] {
                let at = rects[well.index() as usize];
                let shown = &self.wells[well.index() as usize];
                if well == front {
                    ui.draw().surface_styled(at.expand(style.gap), &ground);
                }
                let look = WellLook {
                    none_fill: style.none_fill,
                    none_mark: style.none_mark,
                    edge: style.edge,
                    height: at.height(),
                    radius: corners,
                    ring: shown.ring,
                    swatch: style.swatch.clone(),
                };
                // The back well's mixed mark goes where the front well leaves it whole.
                let pixel = ui.draw().width(StrokeWidth::Hairline);
                let covered = cover(rects[front.index() as usize], style, self.frame_active && front == active, pixel);
                let room = |inside: Rect| if well == front { None } else { mark_room(inside, covered, style.round, shown.mixed_mark) };
                match shown.paint.same() {
                    Some(paint) => paint_well(ui, cx, at, paint, &look),
                    None if shown.ring => {
                        let state = if cx.resolved.enabled { State::Rest } else { State::Disabled };
                        let hole = RingWell::new(&ui.draw(), at).hole;
                        paint_mixed_ring_well(ui, at, shown.mixed_mark, room(hole.unwrap_or(at)), &look, state);
                    }
                    None => match room(at.shrink(style.outline)) {
                        Some(room) => ui.draw().mixed_well_in(at, corners, shown.mixed_mark, room),
                        None => ui.draw().swatch_well(at, corners, shown.mixed_mark.fill()),
                    },
                }
                // A ring well draws its own outlines.
                if !shown.ring {
                    let draw = ui.draw();
                    draw.stroke(&PaintShape::Rect(at, corners), StrokeWidth::Thin, style.mark);
                    draw.stroke(&outline(at, style), DataWidth::points(style.outline), style.edge);
                }
                if self.frame_active && well == active {
                    ui.draw().stroke(&frame(at, style), StrokeWidth::Thin, style.frame);
                }
            }
        }
        // The buttons' glyphs keep the control size whatever glyph role the pair's scope sets (a tool rail's).
        if let Some(name) = self.default_button.clone() {
            let colors = self.default_button_colors.unwrap_or([Some(Srgba::BLACK), Some(Srgba::WHITE)]);
            let glyph = PairGlyph::Defaults(colors);
            ui.face(DEFAULT, IconButton::new(IconSpec::glyph(&glyph)).label(name).glyphs(GlyphRole::Control));
        }
        if let Some((name, colors)) = self.preset_button.clone() {
            ui.face(PRESET, IconButton::new(IconSpec::glyph(&PairGlyph::Defaults(colors))).label(name).glyphs(GlyphRole::Control));
        }
        if let Some(name) = self.swap_button.clone() {
            ui.face(SWAP, IconButton::new(IconSpec::glyph(&PairGlyph::Swap)).label(name).glyphs(GlyphRole::Control));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> SwatchPairOutput<P> {
        let open = cx.recall::<Opened>().0.map(Well::of).filter(|_| !self.edit.is_empty() || self.edited.is_some());
        let (response, active) = (cx.response.clone(), cx.value().copied().unwrap_or_default());
        SwatchPairOutput {
            response,
            active,
            activated: self.activated,
            clicked: self.clicked,
            double_clicked: self.double_clicked,
            released_away: self.released_away,
            events: self.edit,
            well: self.edited.unwrap_or_default(),
            swap: self.swap,
            defaults: self.defaults,
            preset: self.preset,
            screen_pick: self.screen_pick,
            open,
            choice: cx.edit_response(),
            dropped: self.dropped,
            over: self.over,
        }
    }
}

/// Where a well drawn in `at` takes the pointer.
fn well_shape(style: &SwatchPairStyle, at: Rect) -> HitShape {
    if style.round { HitShape::circle(at.center(), at.width() / 2.0) } else { HitShape::Rect(at) }
}

/// The one drop target of a pair: it takes a payload on the well under the pointer, the front well first where they
/// overlap, unless that well is mixed or `accepts` refuses the payload.
struct WellsTarget<'t, P> {
    rects: [Rect; 2],
    front: Well,
    round: bool,
    mixed: [bool; 2],
    accepts: &'t dyn Fn(Well, &P) -> bool,
}

impl<P> WellsTarget<'_, P> {
    fn well_at(&self, at: Pos2) -> Option<Well> {
        [self.front, self.front.other()].into_iter().find(|well| {
            let rect = self.rects[well.index() as usize];
            if self.round { at.distance(rect.center()) <= rect.width() / 2.0 } else { rect.contains(at) }
        })
    }

    /// The well that takes `payload` dropped at `at`.
    fn takes(&self, payload: &P, at: Pos2) -> Option<Well> {
        let well = self.well_at(at)?;
        (!self.mixed[well.index() as usize] && (self.accepts)(well, payload)).then_some(well)
    }
}

impl<P: Clone + Send + Sync + 'static> DropTarget<P> for WellsTarget<'_, P> {
    type Drop = (Well, P);

    fn accept(&self, payload: &P, at: Pos2, _: DropOperation) -> Option<(Well, P)> {
        self.takes(payload, at).map(|well| (well, payload.clone()))
    }

    fn mark(&self, drop: &(Well, P)) -> DropMark {
        DropMark::Into(self.rects[drop.0.index() as usize])
    }
}

/// The colour a picker starts from for `paint`: a solid's colour, a gradient's first stop, else black.
fn solid_of(paint: &Mixed<Paint>) -> Srgba {
    match paint.same() {
        Some(Paint::Solid(color)) => *color,
        Some(Paint::Gradient(gradient)) => gradient.stops.first().map_or(Srgba::BLACK, |stop| stop.1),
        _ => Srgba::BLACK,
    }
}

/// A well's value for a screen reader: the hex of a solid, else the kind of paint.
fn paint_value(words: &PaintWords, paint: &Paint) -> String {
    match paint {
        Paint::None => words.no_color.as_str().to_owned(),
        Paint::Solid(color) => color.to_hex(),
        Paint::Gradient(_) => words.gradient.as_str().to_owned(),
        Paint::Pattern(_) => words.pattern.as_str().to_owned(),
        Paint::Picture(_) => words.picture.as_str().to_owned(),
    }
}

/// The frame round the active well `at`: a gap outside its outline, concentric with its corners.
fn frame(at: Rect, style: &SwatchPairStyle) -> PaintShape {
    let out = style.outline + style.gap;
    PaintShape::Rect(at.expand(out), UiTokens::corner(f32::from(style.corners(at.width()).nw) + out))
}

/// The outline just outside the well `at`, concentric with its corners.
fn outline(at: Rect, style: &SwatchPairStyle) -> PaintShape {
    PaintShape::Rect(at.expand(style.outline), UiTokens::corner(f32::from(style.corners(at.width()).nw) + style.outline))
}

/// The least share of the back well, or of its open middle, that the strip or the crescent beside the front well takes
/// for the back well's mixed mark to move there. A framed pair with a ring behind leaves about a third at the themes'
/// sizes, and less where a fractional display scale rounds the open middle and the gap to whole pixels.
const LEAST_ROOM: f32 = 0.25;

/// What the front well `at` covers of the back one: the gap round it, which is a surface on whole pixels (`pixel` points
/// each), its outline, and its frame where it is `framed`.
fn cover(at: Rect, style: &SwatchPairStyle, framed: bool, pixel: f32) -> Rect {
    let lines = at.expand(if framed { style.outline + style.gap } else { style.outline });
    at.expand(style.gap).round_to_pixels(1.0 / pixel).union(lines)
}

/// The part of `inside`, the back well or its open middle, that holds its mixed `mark` clear of `cover`, what the front
/// well covers. The wells are offset alike on both axes, so a square front well leaves a strip along a side of the back
/// one and a strip along its top or bottom. The upright question mark takes the first and the level dash the second,
/// each as large as in a well of its own where the strip is wide enough. A `round` front well leaves a crescent, and the
/// mark takes the largest square on its middle. `None` where the front well leaves less than [`LEAST_ROOM`], in which the
/// mark could not be read: it stays in the middle, as on a front well.
fn mark_room(inside: Rect, cover: Rect, round: bool, mark: MixedMark) -> Option<Rect> {
    let square_in = |circle: Rect| Rect::from_center_size(circle.center(), circle.size() * FRAC_1_SQRT_2);
    let (inside, cover) = if round { (square_in(inside), square_in(cover)) } else { (inside, cover) };
    let beside = |inside: Rangef, cover: Rangef| {
        if cover.center() < inside.center() {
            Rangef::new(inside.min.max(cover.max), inside.max)
        } else {
            Rangef::new(inside.min, inside.max.min(cover.min))
        }
    };
    let (x, y) = (beside(inside.x_range(), cover.x_range()), beside(inside.y_range(), cover.y_range()));
    let room = match mark {
        _ if round => Rect::from_x_y_ranges(x, y),
        MixedMark::Dash => Rect::from_x_y_ranges(inside.x_range(), y),
        _ => Rect::from_x_y_ranges(x, inside.y_range()),
    };
    (room.is_positive() && room.size().min_elem() >= inside.size().min_elem() * LEAST_ROOM).then_some(room)
}

/// The glyphs of the pair's buttons, drawn on a square grid of `GRID` units; they picture the pair, so they mirror
/// with it.
#[derive(Clone, Copy, craft_ui::contract::MemoProps)]
enum PairGlyph {
    /// Default colours and the preset: overlapping front and back squares, as the wells stand.
    Defaults([Option<Srgba>; 2]),
    /// Swap colours: a shaft curving from the primary well's place to the secondary one's, with a head at each end.
    Swap,
}

/// The side of a pair glyph's grid, in units.
const GRID: f32 = 13.0;
/// Defaults: the front and back squares' start-top corners, and the side of each.
const FRONT_AT: f32 = 1.0;
const BACK_AT: f32 = 5.0;
const SQUARE: f32 = 7.0;
/// Swap: the shaft's ends and its control point (it leaves the start across and ends going down), and each head's
/// length and half width.
const SHAFT: [(f32, f32); 3] = [(4.0, 4.0), (9.0, 4.0), (9.0, 9.0)];
const HEAD_LENGTH: f32 = 3.0;
const HEAD_HALF: f32 = 2.8;
/// The points the swap shaft is drawn through.
const SHAFT_STEPS: usize = 10;

impl Glyph for PairGlyph {
    fn directional(&self) -> bool {
        true
    }

    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, mirrored: bool) {
        // Whole pixels, so the squares' edges stay sharp.
        let rect = Rect::from_min_size(rect.min.round_to_pixels(painter.pixels_per_point()), rect.size());
        let unit = rect.width() / GRID;
        let at = |x: f32, y: f32| rect.min + vec2(if mirrored { GRID - x } else { x }, y) * unit;
        match self {
            PairGlyph::Defaults([front, back]) => {
                let square = |from: f32, to: f32| Rect::from_two_pos(at(from, from), at(to, to));
                let corner = CornerRadius::from(unit);
                let edge = Stroke::new(tokens.stroke.thin, color);
                let draw_square = |painter: &Painter, rect: Rect, paint: Option<Srgba>| {
                    painter.rect(rect, corner, paint.map_or(Color32::TRANSPARENT, Color32::from), edge, StrokeKind::Inside);
                    if paint.is_none() {
                        let points = if mirrored { [rect.right_bottom(), rect.left_top()] } else { [rect.left_bottom(), rect.right_top()] };
                        painter.line_segment(points, edge);
                    }
                };
                let front_rect = square(FRONT_AT, FRONT_AT + SQUARE);
                // The back square shows only outside the front one and a unit's gap round it: two strips, each
                // painted through a clip, so its outline runs along its outer sides only.
                let clear = FRONT_AT + SQUARE + 1.0;
                let back_rect = square(BACK_AT, BACK_AT + SQUARE);
                let strips = [Rect::from_two_pos(at(clear, 0.0), at(GRID, GRID)), Rect::from_two_pos(at(0.0, clear), at(clear, GRID))];
                for strip in strips {
                    let painter = painter.with_clip_rect(strip);
                    draw_square(&painter, back_rect, *back);
                }
                draw_square(painter, front_rect, *front);
            }
            PairGlyph::Swap => {
                let point = |(x, y): (f32, f32)| pos2(x, y);
                let [start, control, end] = SHAFT.map(point);
                let shaft: Vec<Pos2> = (0..=SHAFT_STEPS)
                    .map(|i| {
                        let t = i as f32 / SHAFT_STEPS as f32;
                        let (a, b) = (1.0 - t, t);
                        let p = start.to_vec2() * a * a + control.to_vec2() * 2.0 * a * b + end.to_vec2() * b * b;
                        at(p.x, p.y)
                    })
                    .collect();
                painter.add(Shape::line(shaft, Stroke::new(tokens.stroke.medium, color)));
                for (tip, out) in [(start, -(control - start).normalized()), (end, (end - control).normalized())] {
                    let side = vec2(-out.y, out.x);
                    let head = [tip + out * HEAD_LENGTH, tip + side * HEAD_HALF, tip - side * HEAD_HALF];
                    let mut head: Vec<Pos2> = head.iter().map(|p| at(p.x, p.y)).collect();
                    if mirrored {
                        head.reverse();
                    }
                    painter.add(Shape::convex_polygon(head, color, Stroke::NONE));
                }
            }
        }
    }
}
