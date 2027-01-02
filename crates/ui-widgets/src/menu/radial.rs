//! `RadialMenu`: a ring of up to eight commands that opens around a point, usually the pointer, with a close button in
//! the middle.
//!
//! The ring knows nothing about commands. The app passes the items it wants in the ring, sets the ring's open point
//! when its shortcut is pressed, and runs the id that [`RadialOutput::picked`] returns as one undo step, the same way
//! it runs a menu pick. Whether the ring is on, which key opens it and which commands fill it are the app's
//! preferences.
//!
//! The ring shows on a menu layer. While it is open the ring takes Escape, Enter, Space, Tab and the arrow keys; other
//! keys reach the app as they do under any open menu. A press outside, Escape, the close button and the window losing
//! focus close it without a pick. In a right-to-left layout the items run counterclockwise from the top, and Tab follows
//! them.

use super::words::MenuWords;
use crate::contract::overlay::{Dismiss, Outside, Overlays as _, layer_room};
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Focus as _, Input, MeasureCx, Mount, Name, NoValue, Outcome, Overlay,
    OverlayUi, PaintUi, PartsCx, Pointer as _, Props as _, Remember as _, Role, SetPosition, Show as _, Styled as _, WordSetCx as _,
};
use crate::primitives::{HAlign, IconSpec, PaintShape, StrokeWidth, TextRun};
use crate::runtime::focus::{ActivateKeys, FocusShape, KeepKeys, KeyUse};
use crate::runtime::overlay::CloseReason;
use crate::style::{ComponentStyle, FocusLook, StyleColor, StyleCx};
use craft_behavior::{HitShape, IconId, Metrics, NavMove, PartKey, PartRef, PressPhase, Sense};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::{Stateful, States};
use egui::{Align2, CornerRadius, Pos2, Rect, Response, Vec2, vec2};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// Most items one ring shows. Items past this are not drawn.
pub const MAX_ITEMS: usize = 8;
/// Default distance from the ring's center to the center of each item, in control heights (72 points at a 24 point
/// control).
pub const RADIUS_IN_CONTROLS: f32 = 3.0;
/// Default diameter of one item, in control heights (40 points at a 24 point control).
pub const BUTTON_IN_CONTROLS: f32 = 5.0 / 3.0;
/// Diameter of the close button in the middle, in control heights.
const CENTER_IN_CONTROLS: f32 = 7.0 / 6.0;
/// Room past the ring's disc, below or above it, kept on screen for a one-line caption, in control heights. A control
/// grows with the label text the caption is drawn in.
const CAPTION_IN_CONTROLS: f32 = 1.0;
/// Room past the outer edge of the items that still counts as the ring, in control heights.
const MARGIN_IN_CONTROLS: f32 = 1.0 / 3.0;
/// Smallest item size the menu accepts, in control heights.
const MIN_BUTTON_IN_CONTROLS: f32 = 2.0 / 3.0;
/// Minimum movement, in control heights, for the opening key's release to pick an item. Movement is measured from
/// the pointer position recorded at opening, or from the bound open point if the pointer moved during the opening
/// pass or no position was recorded. The release must also be outside the close button at the drawn center.
const FLICK_IN_CONTROLS: f32 = 1.0 / 6.0;
/// Largest radius, item size or control height the menu accepts; larger or non-finite values fall back.
const MAX_SIZE: f32 = 1024.0;

/// One item of the ring.
const ITEM: PartKey = PartKey::new("item");
/// The close button in the middle.
const CLOSE: PartKey = PartKey::new("close");
/// The ring's popup.
const RING: &str = "ring";

/// Tab and Shift+Tab step the highlight around the ring.
const TAB: Chord = Chord::plain(Key::Tab);
const BACK_TAB: Chord = Chord::new(Mods::SHIFT, Key::Tab);

/// One command in the ring.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RadialItem {
    /// What [`RadialOutput::picked`] returns for this item. Never shown.
    pub id: String,
    /// Caption and accessible name. Translate it in the app.
    pub label: String,
    /// The accessible description. For a disabled item, the reason it is disabled.
    pub detail: Option<String>,
    /// Painted in the item's ink. Without one, the item shows the label's first letter.
    pub icon: Option<IconId>,
    /// `false`: drawn disabled, skipped by the keyboard, and a click picks nothing.
    pub enabled: bool,
}

impl RadialItem {
    /// An enabled item without an icon.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), detail: None, icon: None, enabled: true }
    }

    /// The icon the item shows in place of the label's first letter.
    #[must_use]
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A second line: the accessible description.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Present but unavailable, with the reason as its description.
    #[must_use]
    pub fn disabled(mut self, why: impl Into<String>) -> Self {
        self.enabled = false;
        self.detail = Some(why.into());
        self
    }
}

/// Where a point lies relative to an open ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RingHit {
    /// Over the sector of the item with this index.
    Slot(usize),
    /// Over the close button in the middle.
    Center,
    /// Past the ring.
    Outside,
}

/// The angle of item `index` of `count`, in radians clockwise from straight up on screen. Item 0 is at the top and the
/// items are spaced evenly. This and the other free functions here describe a left-to-right ring; a right-to-left
/// layout draws it mirrored.
pub fn slot_angle(index: usize, count: usize) -> f32 {
    if count == 0 { 0.0 } else { TAU * (index % count) as f32 / count as f32 }
}

/// The unit vector from the ring's center toward item `index` of `count`, in screen coordinates (y grows downward).
pub fn slot_direction(index: usize, count: usize) -> Vec2 {
    let angle = slot_angle(index, count);
    vec2(angle.sin(), -angle.cos())
}

/// `direction` flipped left for right in a right-to-left layout. Applied to an item's place it gives where the item is
/// drawn; applied to a direction on screen it gives the direction among the items' clockwise angles.
fn mirrored(direction: Vec2, rtl: bool) -> Vec2 {
    if rtl { vec2(-direction.x, direction.y) } else { direction }
}

/// The angle of `direction` in radians clockwise from straight up, in `0..TAU`.
fn angle_of(direction: Vec2) -> f32 {
    let angle = direction.x.atan2(-direction.y);
    if angle < 0.0 { angle + TAU } else { angle }
}

/// The first grapheme of `label` in capitals, the letter an item without an icon shows: a letter with combining marks or
/// an emoji sequence stays whole. A blank label gives an empty string.
fn initial(label: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation as _;

    label.trim_start().graphemes(true).next().map(str::to_uppercase).unwrap_or_default()
}

/// The item whose sector holds `direction`. Each of `count` items owns the `TAU / count` wide sector centered on its
/// angle. `None` for no items or a zero or non-finite direction.
pub fn sector(direction: Vec2, count: usize) -> Option<usize> {
    if count == 0 || !direction.is_finite() || direction.length_sq() <= 0.0 {
        return None;
    }
    let step = TAU / count as f32;
    let index = ((angle_of(direction) + step / 2.0) / step).floor() as usize;
    Some(index % count)
}

/// The enabled item whose angle is nearest `direction`; on a tie, the lower index. `enabled` holds one entry per item.
pub fn nearest_enabled(direction: Vec2, enabled: &[bool]) -> Option<usize> {
    if !direction.is_finite() || direction.length_sq() <= 0.0 {
        return None;
    }
    let want = angle_of(direction);
    let count = enabled.len();
    let mut best: Option<(usize, f32)> = None;
    for (index, _) in enabled.iter().enumerate().filter(|(_, on)| **on) {
        let gap = (slot_angle(index, count) - want).abs();
        let gap = gap.min(TAU - gap);
        if best.is_none_or(|(_, b)| gap < b - 1e-4) {
            best = Some((index, gap));
        }
    }
    best.map(|(index, _)| index)
}

/// Where `pointer` lies relative to a ring of `count` items centered at `center`. Within `inner` of the center is the
/// close button, past `outer` is outside, and between the two each item owns its [`sector`]. With no items, everything
/// outside the close button is outside.
pub fn hit(center: Pos2, pointer: Pos2, count: usize, inner: f32, outer: f32) -> RingHit {
    let offset = pointer - center;
    if !offset.is_finite() {
        return RingHit::Outside;
    }
    let distance = offset.length();
    if distance <= inner {
        return RingHit::Center;
    }
    if distance > outer {
        return RingHit::Outside;
    }
    sector(offset, count).map_or(RingHit::Outside, RingHit::Slot)
}

/// The center that keeps a ring reaching `reach` in every direction inside `screen`, as near `at` as it can be. On a
/// screen too small for the ring, the ring is centered on the screen along that axis. A non-finite `at` gives the
/// screen's center.
pub fn fit_center(at: Pos2, reach: f32, screen: Rect) -> Pos2 {
    let reach = if reach.is_finite() { reach.max(0.0) } else { 0.0 };
    let at = if at.is_finite() { at } else { screen.center() };
    // The bounds themselves are compared: rounding can pass a width test while they cross.
    let axis = |value: f32, low: f32, high: f32| {
        let (from, to) = (low + reach, high - reach);
        if from > to { (low + high) / 2.0 } else { value.clamp(from, to) }
    };
    Pos2::new(axis(at.x, screen.min.x, screen.max.x), axis(at.y, screen.min.y, screen.max.y))
}

/// The caption's box: `size` centered on `anchor`, moved as little as needed to lie inside `screen`. A box larger than
/// the screen starts at the screen's top-left along that axis.
pub fn caption_rect(anchor: Pos2, size: Vec2, screen: Rect) -> Rect {
    let rect = Align2::CENTER_CENTER.anchor_size(anchor, size);
    let shift = |low: f32, high: f32, min: f32, max: f32| {
        if high - low > max - min || low < min {
            min - low
        } else if high > max {
            max - high
        } else {
            0.0
        }
    };
    rect.translate(vec2(shift(rect.min.x, rect.max.x, screen.min.x, screen.max.x), shift(rect.min.y, rect.max.y, screen.min.y, screen.max.y)))
}

/// The geometry of a ring: the radius asked for and the item diameter, as [`RadialMenu::radius`] and
/// [`RadialMenu::button_size`] take them, and the control height the other sizes are measured in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RadialRing {
    radius: f32,
    button: f32,
    control: f32,
}

impl RadialRing {
    /// A ring measured in `control`, the height of a control at the ambient size: [`RADIUS_IN_CONTROLS`] from the
    /// center to each item's center, items [`BUTTON_IN_CONTROLS`] across, and the close button, the caption's room and
    /// the margin past the items in control heights too. A control height that is not finite or below 1 is taken as 1,
    /// and one above 1024 as 1024.
    pub fn new(control: f32) -> Self {
        let control = if control.is_finite() { control.clamp(1.0, MAX_SIZE) } else { 1.0 };
        RadialRing { radius: control * RADIUS_IN_CONTROLS, button: control * BUTTON_IN_CONTROLS, control }
    }

    /// This ring with `radius` from the center to each item's center, held to 0 to 1024. A radius that is not finite
    /// keeps the radius the ring had.
    #[must_use]
    pub fn radius(mut self, radius: f32) -> Self {
        if radius.is_finite() {
            self.radius = radius.clamp(0.0, MAX_SIZE);
        }
        self
    }

    /// This ring with items `button` across, held to 1024 and to at least two thirds of a control height. A size that
    /// is not finite keeps the size the ring had.
    #[must_use]
    pub fn button_size(mut self, button: f32) -> Self {
        if button.is_finite() {
            self.button = button.clamp(self.min_button(), MAX_SIZE);
        }
        self
    }

    fn center(self) -> f32 {
        self.control * CENTER_IN_CONTROLS
    }

    fn caption(self) -> f32 {
        self.control * CAPTION_IN_CONTROLS
    }

    fn margin(self) -> f32 {
        self.control * MARGIN_IN_CONTROLS
    }

    fn min_button(self) -> f32 {
        self.control * MIN_BUTTON_IN_CONTROLS
    }

    /// Minimum movement in points for a pick on release of the opening key. Movement is measured from the pointer
    /// position recorded at opening, or from the bound open point if the pointer moved during the opening pass or
    /// no position was recorded.
    /// The release must also be outside the close button, farther than [`Self::inner_radius`] from the drawn center.
    pub fn flick(self) -> f32 {
        self.control * FLICK_IN_CONTROLS
    }

    /// The height of the caption's box below the disc.
    pub fn caption_height(self) -> f32 {
        self.caption()
    }

    /// The distance from the center to each item's center that the ring uses: the radius asked for, or the smallest at
    /// which eight items clear the close button and each other.
    pub fn ring_radius(self) -> f32 {
        let clear_center = self.center() / 2.0 + self.button / 2.0 + self.margin() / 2.0;
        let clear_neighbors = self.button / (2.0 * (PI / MAX_ITEMS as f32).sin());
        self.radius.max(clear_center).max(clear_neighbors)
    }

    /// The radius past which the pointer is outside the ring. The ring's disc is drawn to here.
    pub fn outer_radius(self) -> f32 {
        self.ring_radius() + self.button / 2.0 + self.margin()
    }

    /// The radius of the close button, inside which the pointer is over it.
    pub fn inner_radius(self) -> f32 {
        self.center() / 2.0
    }

    /// The diameter of one item.
    pub fn button(self) -> f32 {
        self.button
    }

    /// How far the ring and its caption reach from the center in every direction.
    pub fn reach(self) -> f32 {
        self.outer_radius() + self.caption()
    }

    /// This ring as an open ring draws it on `screen`: when its disc and its caption's room are wider or taller than the
    /// screen, the item size and the radius are scaled down together until they fit, but never below an item size of
    /// two thirds of a control height. When the ring still does not fit at that item size, every size, the control
    /// height the close button, margin and caption are measured in included, is scaled down together until the disc and
    /// the caption's room fit. A ring that already fits keeps its sizes.
    pub fn fitted(self, screen: Rect) -> Self {
        let ring = self.fit_items(screen);
        let limit = screen.width().min(screen.height()) / 2.0;
        let reach = ring.reach();
        if !limit.is_finite() || reach <= limit || reach <= 0.0 {
            return ring;
        }
        // Every size is linear in the radius, the item size and the control height, so this scale makes the reach
        // equal the limit; the small slack keeps rounding from leaving it a hair over.
        let scale = (limit / reach * (1.0 - f32::EPSILON * 8.0)).max(0.0);
        RadialRing { radius: ring.radius * scale, button: ring.button * scale, control: ring.control * scale }
    }

    /// The item size and radius scaled down together until the disc and its caption's room fit `screen`, but never
    /// below an item size of two thirds of a control height.
    fn fit_items(self, screen: Rect) -> Self {
        // The caption takes its room past the disc on every side the ring may be kept from.
        let half = screen.width().min(screen.height()) / 2.0 - self.caption();
        if !half.is_finite() || self.outer_radius() <= half {
            return self;
        }
        let button = self.button;
        let bounds =
            [(self.radius, 0.0), (button / 2.0, self.center() / 2.0 + self.margin() / 2.0), (button / (2.0 * (PI / MAX_ITEMS as f32).sin()), 0.0)];
        let room = half - self.margin();
        let scale = bounds.iter().map(|(a, c)| (room - c) / (a + button / 2.0)).fold(1.0_f32, f32::min).max(0.0);
        let button = (button * scale).max(self.min_button()).min(button);
        RadialRing { radius: (self.radius * scale).min(room - button / 2.0).max(0.0), button, control: self.control }
    }

    /// The center of item `index` of `count`'s round button, in a ring drawn at `center`, mirrored in a right-to-left
    /// layout.
    pub fn item_center(self, center: Pos2, index: usize, count: usize, rtl: bool) -> Pos2 {
        center + mirrored(slot_direction(index, count), rtl) * self.ring_radius()
    }

    /// Where `pointer` lies relative to this ring of `count` items drawn at `center`, mirrored in a right-to-left
    /// layout.
    pub fn hit(self, center: Pos2, pointer: Pos2, count: usize, rtl: bool) -> RingHit {
        hit(center, center + mirrored(pointer - center, rtl), count, self.inner_radius(), self.outer_radius())
    }
}

/// The style of a radial menu.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct RadialMenuStyle {
    /// No padding and no least size.
    #[style(metrics)]
    #[style(closed = "the ring is placed by its radius, which `control` sets, before it is shown")]
    metrics: Metrics,
    /// The focus ring, round the highlighted item or the disc. An adjustment of the scope reaches it, and one of the
    /// instance does not.
    #[style(focus)]
    pub focus: FocusLook,
    /// The ring's disc.
    pub disc: Stateful<StyleColor>,
    /// The disc's edge and a disabled item's outline.
    pub edge: Stateful<StyleColor>,
    /// An item at rest.
    pub item: Stateful<StyleColor>,
    /// The highlighted item.
    pub highlight: Stateful<StyleColor>,
    /// An item's letter or icon, and the close cross; a disabled item's in its off state.
    pub ink: Stateful<StyleColor>,
    /// The highlighted item's letter or icon, the text paired with the accent fill.
    pub highlight_ink: Stateful<StyleColor>,
    /// The control height at the ambient size, the unit of the ring's sizes.
    pub control: f32,
}

/// The ring's look from the theme tokens: a raised disc, sunken items, the accent for the highlight.
fn ring_style(cx: &StyleCx<'_>) -> RadialMenuStyle {
    let colors = &cx.tokens.color;
    let flat = |color| {
        let color = cx.color(color);
        Stateful::new(color).off(States::new(color, color, color, color))
    };
    RadialMenuStyle {
        metrics: Metrics::new(),
        focus: cx.focus_look(),
        disc: flat(colors.surface.raised),
        edge: flat(colors.line.control_edge),
        item: flat(colors.surface.sunken),
        highlight: cx.accent_fill(),
        ink: {
            let (normal, off) = (cx.color(colors.text.normal), cx.color(colors.text.disabled));
            Stateful::new(normal).off(States::new(normal, normal, normal, off))
        },
        highlight_ink: flat(colors.text.on_accent_fill),
        control: cx.control().height,
    }
}

/// What a radial menu returns: its response, the item picked in this pass and how the ring closed.
#[derive(Debug)]
#[non_exhaustive]
pub struct RadialOutput {
    /// The menu's response.
    pub response: Response,
    /// The id of the item picked in this pass; the ring closes with it.
    pub picked: Option<String>,
    /// How the ring closed in this pass without a pick; `None` while it stays open or when an item was picked.
    pub closed: Option<CloseReason>,
}

impl Outcome for RadialOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A radial command menu over `open`, the point the ring is open around (`None`: closed). The app sets the point to
/// open the ring; the ring writes `None` back when it closes, by a pick, Escape, a press outside or the close button.
///
/// The ring is kept on screen: a point near an edge moves it in, and a window too small for it shrinks it.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(overlay)]
pub struct RadialMenu<'a> {
    #[common]
    common: Common,
    open: Bind<'a, Option<Pos2>>,
    items: &'a [RadialItem],
    /// Distance in points from the center to each item's center. Default [`RADIUS_IN_CONTROLS`] control heights. A
    /// radius too small for eight items to clear the close button and each other is raised to the smallest that does.
    #[prop(quantity = "a distance in points from the ring's center to each item's center")]
    radius: Option<f32>,
    /// Diameter of one item, from two thirds of a control height to 1024 points. Default [`BUTTON_IN_CONTROLS`] control
    /// heights.
    #[prop(quantity = "an item's diameter in points")]
    button_size: Option<f32>,
    picked: Option<String>,
    closed: Option<CloseReason>,
    /// The point the ring is open around in this pass, from `update`.
    at: Option<Pos2>,
    /// The ring opened in this pass: it starts with the first enabled item highlighted.
    fresh: bool,
    /// The key the ring was opened by, still held down when the ring opens. To pick on release, the pointer must move
    /// at least [`RadialRing::flick`] from the pointer position recorded at opening. If the pointer moved during the
    /// opening pass or no position was recorded, movement is measured from the bound open point instead.
    /// The release must also be outside the close button, aiming at an item from the drawn center. That center can
    /// shift away from the bound open point near an edge.
    /// A release over the close button picks nothing and leaves the ring open unless separately dismissed. The ring
    /// also stays open when that item is disabled, when movement is too short, or when the arrows or Tab moved the
    /// highlight before the release; Enter then picks. A key that is no longer down when the ring opens picks nothing.
    ///
    /// The key is compared with the physical key of the release, named by its position on a US layout, or with the
    /// typed key when the platform reports no physical key. On a layout such as AZERTY, pass the physical key (Q for
    /// the key that types A).
    #[prop(into)]
    held_key: Option<Key>,
}

impl<'a> RadialMenu<'a> {
    /// A ring of `items` (the first [`MAX_ITEMS`]) open around the point `open` holds.
    pub fn new(open: Bind<'a, Option<Pos2>>, items: &'a [RadialItem]) -> Self {
        RadialMenu {
            common: Common::new(),
            open,
            items,
            radius: None,
            button_size: None,
            picked: None,
            closed: None,
            at: None,
            fresh: false,
            held_key: None,
        }
    }

    fn shown_items(&self) -> &'a [RadialItem] {
        &self.items[..self.items.len().min(MAX_ITEMS)]
    }

    /// Writes `None` to the binding; `false` when the binding does not take it.
    fn write_closed(&mut self, cx: &mut Cx<'_, Self>) -> bool {
        let label: Arc<str> = Arc::from(cx.label().as_str());
        let mut open = self.open.reborrow();
        match open.read(cx) {
            Some(craft_behavior::Mixed::Same(Some(at))) => {
                open.write(cx, &craft_behavior::EditEvent::set(craft_behavior::Mixed::Same(Some(at)), None, label, None))
            }
            _ => true,
        }
    }
}

/// The point a ring with a binding it cannot write closed at.
#[derive(Clone, Copy, Debug, Default)]
struct Dismissed(Option<Pos2>);

impl Component for RadialMenu<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = true;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = RadialMenuStyle;
    type Output = RadialOutput;

    fn style(cx: &StyleCx<'_>, _: RadialMenuStyleKey) -> RadialMenuStyle {
        ring_style(cx)
    }

    /// The menu draws nothing where it is shown and takes one point there: a leaf of no size runs no pass.
    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(1.0)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// A binding the ring cannot write (a given one) keeps the point it closed at in the menu's memory, and the ring
    /// stays closed until the bound point changes.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup(RING);
        // A point that is not finite is no point to open around: the ring stays closed.
        let bound = match self.open.reborrow().read(cx) {
            Some(craft_behavior::Mixed::Same(Some(at))) if at.is_finite() => Some(at),
            _ => None,
        };
        let dismissed = cx.memory::<Dismissed>().0;
        if bound != dismissed {
            cx.memory::<Dismissed>().0 = None;
        }
        let mut at = bound.filter(|at| Some(*at) != dismissed);
        let blurred = cx.core.ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(false))));
        if blurred && at.is_some() {
            self.closed.get_or_insert(CloseReason::FocusLeft(crate::runtime::focus::FocusMove::Other));
            popup.close(cx);
            if !self.write_closed(cx) {
                cx.memory::<Dismissed>().0 = at;
            }
            at = None;
        }
        let mut open = at.is_some();
        let now = popup.bind_open(cx, Bind::bound(&mut open).reborrow());
        self.fresh = now && popup.changed(cx);
        if !now && let Some(at) = at {
            // The ring's own closes clear the binding in the pass they happen; a close the runtime made (a command run
            // from a key closes the open popups) is reported here.
            self.closed.get_or_insert(CloseReason::Requested);
            if !self.write_closed(cx) {
                cx.memory::<Dismissed>().0 = Some(at);
            }
            self.at = None;
        } else {
            self.at = at.filter(|_| now);
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup(RING);
        let Some(at) = self.at else {
            ui.show_container(popup, RingLayer::new(Overlay::menu()), |_, _| {});
            return;
        };
        let room = layer_room(&cx.core.ctx);
        let mut size = RadialRing::new(cx.style.control);
        if let Some(radius) = self.radius {
            size = size.radius(radius);
        }
        if let Some(button) = self.button_size {
            size = size.button_size(button);
        }
        let size = size.fitted(room);
        let center = fit_center(at, size.reach(), room);
        let side = 2.0 * size.reach();
        // The point and the room are on the screen; the layer is placed in the space of the layer the menu is shown in.
        let to_screen = cx.core.ctx.layer_transform_to_global(cx.response.layer_id).unwrap_or_default();
        let overlay = Overlay::menu()
            .placed(to_screen.inverse() * Rect::from_center_size(center, Vec2::splat(side)))
            .body_scroll(false)
            .dismiss(Dismiss::new().outside(Outside::Absorb));
        let words = cx.words::<MenuWords>();
        let menu = cx.label();
        let menu = if menu.as_str().is_empty() { words.radial_menu.clone() } else { menu };
        let close = words.radial_close.clone();
        let items = self.shown_items();
        let style = cx.style.clone();
        let fresh = self.fresh;
        let held = self.held_key;
        let shown = ui.show_container(popup, RingLayer::new(overlay), |ui, _| {
            Ring {
                common: Common::new(),
                items,
                size,
                style: style.clone(),
                close: close.as_str().to_owned(),
                pick: None,
                closing: None,
                flick: false,
                fresh,
                held,
                origin: at,
                center,
            }
            .label(menu.clone())
            .show(ui)
        });
        let closing = ui.closing(popup);
        if let Some(why) = closing.filter(|why| *why != CloseReason::Outside) {
            self.closed.get_or_insert(why);
        }
        if let Some(ring) = shown.and_then(|shown| shown.inner) {
            if let Some(index) = ring.pick.filter(|_| {
                self.closed.is_none() || self.closed == Some(CloseReason::Escape) || (ring.flick && self.closed == Some(CloseReason::Outside))
            }) {
                self.picked = items.get(index).map(|item| item.id.clone());
            } else if let Some(why) = ring.close {
                self.closed.get_or_insert(why);
            }
        }
        if let Some(why) = closing {
            self.closed.get_or_insert(why);
        }
        if self.picked.is_some() || self.closed.is_some() {
            popup.close(cx);
            let mut open = false;
            popup.bind_open(cx, Bind::bound(&mut open).reborrow());
            if !self.write_closed(cx) {
                cx.memory::<Dismissed>().0 = Some(at);
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RadialOutput {
        let closed = if self.picked.is_some() { None } else { self.closed };
        RadialOutput { response: cx.response.clone(), picked: self.picked, closed }
    }
}

/// The ring's layer: a popup with no surface of its own, which the ring paints as a disc.
#[derive(crate::contract::Component)]
#[component(container, unregistered)]
struct RingLayer {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'static, bool>,
}

impl RingLayer {
    fn new(overlay: Overlay) -> Self {
        RingLayer { common: Common::new(), props: ContainerProps::new().mount(Mount::Layer(overlay)), open: Bind::given(true) }
    }
}

/// The style of the ring's layer.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "a layer with no look that only places the ring, whose look is `RadialMenuStyle`")]
#[non_exhaustive]
struct RingLayerStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// What the ring's layer reports.
#[derive(Debug)]
struct RingLayerOutput {
    response: Response,
}

impl Outcome for RingLayerOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for RingLayer {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = RingLayerStyle;
    type Output = RingLayerOutput;

    fn style(_: &StyleCx<'_>, _: RingLayerStyleKey) -> RingLayerStyle {
        RingLayerStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> RingLayerOutput {
        RingLayerOutput { response: cx.response.clone() }
    }
}

impl Container for RingLayer {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}

/// What the ring keeps between passes while it is open.
#[derive(Clone, Debug, Default)]
struct RingMemory {
    /// The item the keys move and Enter picks.
    highlight: Option<usize>,
    /// The ring has placed its highlight since it opened.
    placed: bool,
    /// The id of each slot's command in the last pass.
    ids: Vec<String>,
    /// The slot and the command the primary button went down on, while it is down.
    pressed: Option<(usize, String)>,
    /// The arrows or Tab moved the highlight since the pointer last moved: the caption names the highlight.
    keyed: bool,
    /// The enabled item under the pointer in the last pass.
    hovered: Option<usize>,
    /// The last pointer position on the screen.
    pointer: Option<Pos2>,
    capture: Option<(egui::PointerButton, Option<usize>)>,
    /// The key that opened the ring is still down: its release picks by the pointer's direction.
    holding: bool,
    /// The arrows or Tab moved the highlight while the opening key was held: its release leaves the ring open.
    acted: bool,
    /// The arrows the ring saw go down and not yet up, in the order they went down.
    arrows: Vec<Key>,
    /// The key the ring was opened with, kept from the pass it opened in until its release.
    opener: Option<Key>,
    /// Where the pointer was when the ring opened, on the screen: a release flicks only after the pointer left it.
    start: Option<Pos2>,
    /// Assistive technology focused the close button since the highlight last moved: Enter closes the ring.
    close_focused: bool,
    /// Enter or Space was down when the ring opened and has not come up since: its presses are repeats and pick nothing.
    stale_activate: bool,
}

/// The ring reads navigation, activation, and key releases in arrival order.
enum Step {
    Escape,
    Move(NavMove),
    Up(Key, Option<Pos2>),
    Activate(bool),
    Pointer(Option<Pos2>),
    Button {
        at: Pos2,
        button: egui::PointerButton,
        pressed: bool,
    },
    Click(PartRef),
    /// Assistive technology focused the item part.
    Focus(PartRef),
    /// Tab (forward) or Shift+Tab stepped the highlight round the ring.
    Tab(bool),
}

/// The ring's input steps, each with its place among the frame's events.
fn ring_steps(
    ctx: &egui::Context,
    intents: &mut crate::runtime::keys::Intents,
    held: Option<Key>,
    arrows: &[Key],
    events: &[(usize, egui::Event)],
) -> Vec<(Step, Option<usize>)> {
    use craft_behavior::Intent;

    let mut steps = Vec::new();
    while let Some((intent, place)) = intents.take_where_placed(|intent| match intent {
        Intent::Move(_, mods) => !mods.fine && !mods.lead && mods.by != craft_behavior::Granularity::Word,
        Intent::Release { key, .. } => Some(*key) == held || matches!(key, Key::Up | Key::Down | Key::Left | Key::Right) || arrows.contains(key),
        Intent::Activate => true,
        Intent::Access(request) => {
            matches!(request.action, craft_behavior::AccessAction::Focus | craft_behavior::AccessAction::Click)
                && request.target.is_some_and(|part| part.key == ITEM || part == CLOSE.into())
        }
        _ => false,
    }) {
        let step = match intent {
            Intent::Move(mv, _) => Some(Step::Move(mv)),
            Intent::Release { key, pointer, .. } => Some(Step::Up(key, pointer)),
            Intent::Activate => {
                let allowed = place.and_then(|place| crate::runtime::keys::key_without_command_mods(ctx, place)).unwrap_or(true);
                // An auto-repeat comes from an Enter or Space held since before the ring opened: it picks nothing.
                let repeat = place.and_then(|place| crate::runtime::keys::key_repeat_at(ctx, place)).unwrap_or(false);
                Some(Step::Activate(allowed && !repeat))
            }
            Intent::Access(request) if request.action == craft_behavior::AccessAction::Click => request.target.map(Step::Click),
            Intent::Access(request) => request.target.map(Step::Focus),
            _ => None,
        };
        steps.extend(step.map(|step| (step, place)));
    }
    steps.extend(crate::runtime::keys::escape_places(ctx).into_iter().map(|place| (Step::Escape, Some(place))));
    for (place, event) in events {
        let step = match event {
            egui::Event::PointerMoved(at) => Some(Step::Pointer(Some(*at))),
            egui::Event::PointerGone => Some(Step::Pointer(None)),
            egui::Event::PointerButton { pos, button, pressed, .. } => Some(Step::Button { at: *pos, button: *button, pressed: *pressed }),
            _ => None,
        };
        steps.extend(step.map(|step| (step, Some(*place))));
    }
    steps
}

/// Orders `steps` and the claimed Tabs by their places among the frame's events. A Tab with no place (a fired command's
/// claim) comes first, as the runtime lists it before the pressed chords; a step with no place stays right after the
/// step before it.
fn merge_tabs(steps: Vec<(Step, Option<usize>)>, tabs: Vec<(bool, Option<usize>)>) -> Vec<Step> {
    let (placed_tabs, unplaced_tabs): (Vec<_>, Vec<_>) = tabs.into_iter().partition(|(_, place)| place.is_some());
    let mut keyed = Vec::new();
    for (forward, _) in unplaced_tabs {
        keyed.push((0, Step::Tab(forward)));
    }
    let mut last = 0;
    for (step, place) in steps {
        last = place.unwrap_or(last);
        keyed.push((last, step));
    }
    for (forward, place) in placed_tabs {
        keyed.push((place.unwrap_or(0), Step::Tab(forward)));
    }
    keyed.sort_by_key(|(place, _)| *place);
    keyed.into_iter().map(|(_, step)| step).collect()
}

/// What the ring reports to its menu.
#[derive(Debug)]
struct RingOutput {
    response: Response,
    pick: Option<usize>,
    close: Option<CloseReason>,
    flick: bool,
}

impl Outcome for RingOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The ring inside its layer: one part per item and one for the close button, each hit inside its circle.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(unregistered)]
struct Ring<'a> {
    #[common]
    common: Common,
    items: &'a [RadialItem],
    size: RadialRing,
    style: RadialMenuStyle,
    close: String,
    pick: Option<usize>,
    closing: Option<CloseReason>,
    flick: bool,
    /// The ring opened in this pass: its memory starts over.
    fresh: bool,
    /// The key the ring was opened with while it is held.
    held: Option<Key>,
    /// The point the ring was opened around, before it was kept on screen: where the pointer is taken to start when it
    /// moved in the pass the ring opened.
    origin: Pos2,
    /// The ring's center on the screen after it was kept on screen: a flick aims from here.
    center: Pos2,
}

impl Ring<'_> {
    /// The part of item `index`, keyed by its command and how many earlier items carry the same command, so a request
    /// queued for one command never reaches another command that took its slot.
    fn item(&self, index: usize) -> PartRef {
        use std::hash::{Hash as _, Hasher as _};
        let id = &self.items[index].id;
        let repeat = self.items[..index].iter().filter(|item| &item.id == id).count();
        let mut hasher = std::hash::DefaultHasher::new();
        (id, repeat).hash(&mut hasher);
        ITEM.at(hasher.finish())
    }

    fn enabled_items(&self) -> Vec<bool> {
        self.items.iter().map(|item| item.enabled).collect()
    }

    fn first_enabled(&self) -> Option<usize> {
        self.items.iter().position(|item| item.enabled)
    }

    /// Takes each Tab and Shift+Tab of this pass, whether it steps forward, with its place among the frame's events.
    fn take_tabs(&self, cx: &mut Cx<'_, Self>) -> Vec<(bool, Option<usize>)> {
        cx.claim(TAB);
        cx.claim(BACK_TAB);
        let mut tabs = Vec::new();
        while let Some((chord, place)) = crate::runtime::keys::take_first_claimed_placed(&cx.core.ctx, cx.core.id, &[TAB, BACK_TAB]) {
            tabs.push((chord == TAB, place));
        }
        tabs
    }

    /// The enabled item under the screen position `at`, in the ring layer's own coordinates.
    fn item_at(&self, cx: &Cx<'_, Self>, at: Pos2, enabled: &[bool], rtl: bool) -> Option<usize> {
        let at = cx.core.ctx.layer_transform_to_global(cx.response.layer_id).unwrap_or_default().inverse() * at;
        let radius = (self.size.button / 2.0).max(crate::runtime::pointer::frame(&cx.core.ctx).target / 2.0);
        // In a ring shrunk to fit a small window the targets can overlap, so the nearest item takes the pointer.
        (0..self.items.len())
            .filter(|index| enabled.get(*index).copied().unwrap_or(false))
            .map(|index| (index, at.distance(self.size.item_center(cx.rect.center(), index, self.items.len(), rtl))))
            .filter(|(_, distance)| *distance <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    /// Follows the pointer to `pointer`; returns whether the move made an enabled item under it the highlight.
    fn move_pointer(&self, cx: &Cx<'_, Self>, memory: &mut RingMemory, pointer: Option<Pos2>, enabled: &[bool], rtl: bool) -> bool {
        let hovered =
            pointer.and_then(|at| self.item_at(cx, at, enabled, rtl)).filter(|index| memory.capture.is_none_or(|(_, target)| target == Some(*index)));
        let mut highlighted = false;
        if pointer != memory.pointer || hovered != memory.hovered {
            memory.keyed = false;
            if hovered.is_some() {
                memory.highlight = hovered;
                highlighted = true;
            }
        }
        memory.pointer = pointer;
        memory.hovered = hovered;
        highlighted
    }

    fn pointer_button(&self, cx: &Cx<'_, Self>, memory: &mut RingMemory, at: Pos2, button: egui::PointerButton, pressed: bool) -> bool {
        let enabled = self.enabled_items();
        let rtl = cx.flow.is_rtl();
        if pressed && !self.fresh && button == egui::PointerButton::Primary {
            memory.capture.get_or_insert_with(|| (button, self.item_at(cx, at, &enabled, rtl)));
        } else if !pressed && memory.capture.is_some_and(|(held, _)| held == button) {
            memory.capture = None;
        }
        let _ = self.move_pointer(cx, memory, Some(at), &enabled, rtl);
        // The press that opened the ring is not a press on it, also when placement moved the disc off it.
        pressed && !self.fresh && self.outside_disc(cx, at)
    }

    fn initial_close(&self, cx: &mut Cx<'_, Self>, memory: &mut RingMemory, events: &[(usize, egui::Event)]) -> Option<CloseReason> {
        let mut close = None;
        if let PressPhase::Down { start, .. } = cx.press().phase {
            memory.pressed = None;
            // The layer is the ring's square; a press in a corner past the disc is a press outside the ring.
            if !events.iter().any(|(_, event)| matches!(event, egui::Event::PointerButton { pressed: true, .. }))
                && self.outside_disc(cx, start.origin)
            {
                close.get_or_insert(CloseReason::Outside);
            }
        }
        close
    }

    /// Follows a hover change that no pointer event of this pass explains, such as the ring moving under a still pointer.
    /// Pointer events are applied as steps, in arrival order with the keys.
    fn sync_hover(&self, cx: &mut Cx<'_, Self>, memory: &mut RingMemory, enabled: &[bool], events: &[(usize, egui::Event)]) {
        let hovered = (0..self.items.len()).find(|at| enabled.get(*at).copied().unwrap_or(false) && cx.part(self.item(*at)).hovered);
        let pointer_input = events
            .iter()
            .any(|(_, event)| matches!(event, egui::Event::PointerMoved(_) | egui::Event::PointerGone | egui::Event::PointerButton { .. }));
        if !pointer_input {
            if hovered != memory.hovered {
                if hovered.is_some() {
                    memory.highlight = hovered;
                    memory.keyed = false;
                }
                memory.hovered = hovered;
            }
            memory.pointer = crate::runtime::pointer::frame(&cx.core.ctx).pos;
        }
    }

    fn move_highlight(&self, memory: &mut RingMemory, mv: NavMove, enabled: &[bool], rtl: bool) {
        let Some(base) = arrow_direction(mv) else { return };
        let mut direction = base;
        // Another arrow the ring saw go down and not yet up gives a diagonal with this one.
        for other in memory.arrows.iter().filter_map(|key| held_arrow(*key, rtl)) {
            if other != base && other != -base {
                direction += other;
            }
        }
        if let Some(key) = arrow_key(mv, rtl)
            && !memory.arrows.contains(&key)
        {
            memory.arrows.push(key);
        }
        if let Some(next) = nearest_enabled(direction, enabled) {
            memory.highlight = Some(next);
            memory.keyed = true;
            memory.acted = memory.holding;
        }
    }

    /// Whether the screen position `at` lies outside the disc, in the ring layer's own coordinates.
    fn outside_disc(&self, cx: &Cx<'_, Self>, at: Pos2) -> bool {
        let to_layer = cx.core.ctx.layer_transform_to_global(cx.response.layer_id).unwrap_or_default().inverse();
        (to_layer * at).distance(cx.rect.center()) > self.size.outer_radius()
    }

    /// Tracks the press on item `index` and returns whether a pointer click picks it. `live` says the item is enabled and holds
    /// the command it was drawn with.
    fn read_item(&self, cx: &mut Cx<'_, Self>, memory: &mut RingMemory, index: usize, live: bool, ids: &[String]) -> bool {
        let part = cx.part(self.item(index));
        if matches!(part.press.phase, PressPhase::Down { .. }) {
            memory.pressed = live.then(|| (index, ids[index].clone()));
        } else if !live && memory.pressed.as_ref().is_some_and(|(at, _)| *at == index) {
            // A held press whose item the app disabled or replaced picks nothing, also after the item comes back.
            memory.pressed = None;
        }
        // A pointer click picks only the command its press went down on.
        let held = memory.pressed.as_ref().is_some_and(|(at, id)| *at == index && ids.get(index) == Some(id));
        cx.resolved.enabled && !cx.resolved.read_only && live && held && part.press.phase.is_click()
    }

    /// Whether an Escape or a press outside the disc arrived before `release` of the opening key.
    fn dismissed_before(&self, cx: &Cx<'_, Self>, release: &crate::runtime::keys::KeyRelease) -> bool {
        // The recorded presses are on the screen; the ring's rect is in its layer.
        let to_layer = cx.core.ctx.layer_transform_to_global(cx.response.layer_id).unwrap_or_default().inverse();
        release.escape_before || release.presses_before.iter().any(|pos| (to_layer * *pos).distance(cx.rect.center()) > self.size.outer_radius())
    }

    fn released_pick(
        &self,
        cx: &Cx<'_, Self>,
        memory: &mut RingMemory,
        key: Key,
        pointer: Option<Pos2>,
        release: Option<&crate::runtime::keys::KeyRelease>,
        close: Option<CloseReason>,
    ) -> Option<usize> {
        memory.arrows.retain(|arrow| *arrow != key);
        if !memory.holding || Some(key) != memory.opener {
            return None;
        }
        memory.holding = false;
        let dismissed = release.is_some_and(|release| self.dismissed_before(cx, release));
        if !cx.resolved.enabled || cx.resolved.read_only || memory.acted || dismissed || close.is_some() {
            return None;
        }
        let pointer = pointer?;
        // The pointer has to move from where it was when the ring opened; it aims from the drawn center, which a point
        // near an edge moved in, so the release picks the item the pointer points at on the screen.
        if (pointer - memory.start.unwrap_or(self.origin)).length() < self.size.flick() {
            return None;
        }
        // A release over the close button in the middle picks no command.
        let aim = pointer - self.center;
        if aim.length() <= self.size.inner_radius() {
            return None;
        }
        let at = sector(mirrored(aim, cx.flow.is_rtl()), self.items.len())?;
        let item = self.items.get(at)?;
        (item.enabled && memory.ids.get(at) == Some(&item.id)).then_some(at)
    }

    /// The enabled item `step` places from `from` in drawn order, round the ring.
    fn stepped(&self, from: Option<usize>, forward: bool) -> Option<usize> {
        let count = self.items.len();
        if count == 0 {
            return None;
        }
        let start = from.unwrap_or(if forward { count - 1 } else { 0 });
        (1..=count).map(|n| if forward { (start + n) % count } else { (start + count * 2 - n) % count }).find(|at| self.items[*at].enabled)
    }
}

/// Whether Enter or Space is down now.
fn activate_down(ctx: &egui::Context) -> bool {
    crate::runtime::keys::key_down(ctx, Key::Enter) || crate::runtime::keys::key_down(ctx, Key::Space)
}

/// Whether an egui button event and a press record name the same button.
fn same_button(event: egui::PointerButton, press: craft_behavior::PointerButton) -> bool {
    use craft_behavior::PointerButton as B;
    matches!(
        (event, press),
        (egui::PointerButton::Primary, B::Primary)
            | (egui::PointerButton::Secondary, B::Secondary)
            | (egui::PointerButton::Middle, B::Middle)
            | (egui::PointerButton::Extra1, B::Extra1)
            | (egui::PointerButton::Extra2, B::Extra2)
    )
}

/// The direction among the items' clockwise angles an arrow key moves toward. Forward is right in a left-to-right
/// layout and left in a right-to-left one, where the ring is mirrored, so it is always the clockwise side.
fn arrow_direction(mv: NavMove) -> Option<Vec2> {
    match mv {
        NavMove::Up => Some(vec2(0.0, -1.0)),
        NavMove::Down => Some(vec2(0.0, 1.0)),
        NavMove::Forward => Some(vec2(1.0, 0.0)),
        NavMove::Back => Some(vec2(-1.0, 0.0)),
        _ => None,
    }
}

/// The direction among the items' clockwise angles a held arrow key adds to a diagonal; the arrows that run with the
/// text swap sides in a right-to-left layout, as [`arrow_direction`]'s do.
fn held_arrow(key: Key, rtl: bool) -> Option<Vec2> {
    let forward = if rtl { -1.0 } else { 1.0 };
    match key {
        Key::Up => Some(vec2(0.0, -1.0)),
        Key::Down => Some(vec2(0.0, 1.0)),
        Key::Right => Some(vec2(forward, 0.0)),
        Key::Left => Some(vec2(-forward, 0.0)),
        _ => None,
    }
}

/// The arrow key an arrow move came from.
fn arrow_key(mv: NavMove, rtl: bool) -> Option<Key> {
    match mv {
        NavMove::Up => Some(Key::Up),
        NavMove::Down => Some(Key::Down),
        NavMove::Forward => Some(if rtl { Key::Left } else { Key::Right }),
        NavMove::Back => Some(if rtl { Key::Right } else { Key::Left }),
        _ => None,
    }
}

impl Component for Ring<'_> {
    const ROLE: Role = Role::MENU;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows).with_activate(ActivateKeys::Both);
    type Style = RadialMenuStyle;
    type Output = RingOutput;

    fn style(cx: &StyleCx<'_>, _: RingStyleKey) -> RadialMenuStyle {
        ring_style(cx)
    }

    /// The ring with its caption's room below and above it.
    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(2.0 * self.size.reach())
    }

    /// The ring takes the focus, and a press on it past the disc closes it.
    fn sense(&self) -> Sense {
        Sense::FOCUS | Sense::CLICK
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let (center, count, rtl) = (rect.center(), self.items.len(), cx.flow.is_rtl());
        for (index, item) in self.items.iter().enumerate() {
            let at = self.size.item_center(center, index, count, rtl);
            // A disabled item offers no click to the pointer or to assistive technology.
            cx.part(self.item(index), HitShape::circle(at, self.size.button / 2.0))
                .sense(if item.enabled { Sense::CLICK } else { Sense::HOVER })
                .inactive(!item.enabled)
                .pointer_only("the arrows and Tab move the highlight, and Enter or Space picks it");
        }
        cx.part(CLOSE, HitShape::circle(center, self.size.inner_radius())).sense(Sense::CLICK).pointer_only("Escape closes the ring");
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let enabled = self.enabled_items();
        let first = self.first_enabled();
        let ids: Vec<String> = self.items.iter().map(|item| item.id.clone()).collect();
        let mut memory = cx.memory::<RingMemory>().clone();
        let events = crate::runtime::keys::pass_events(&cx.core.ctx);
        if self.fresh || !memory.placed {
            // A pointer that moves in the opening pass is taken to start at the open point.
            let moved = events.iter().any(|(_, event)| matches!(event, egui::Event::PointerMoved(_)));
            let start = if moved { Some(self.origin) } else { crate::runtime::pointer::frame(&cx.core.ctx).pos };
            // The flick is armed only while the opening key is down, or when it went up in this pass: a key that went up
            // before the ring opened leaves no release to wait for.
            let ctx = &cx.core.ctx;
            let holding = self.held.is_some_and(|key| crate::runtime::keys::key_down(ctx, key) || crate::runtime::keys::release(ctx, key).is_some());
            memory = RingMemory {
                highlight: first,
                placed: true,
                ids: ids.clone(),
                holding,
                opener: self.held.filter(|_| holding),
                start,
                stale_activate: activate_down(ctx),
                ..RingMemory::default()
            };
        } else if memory.stale_activate && !activate_down(&cx.core.ctx) {
            memory.stale_activate = false;
        }
        // A highlighted item the app disabled hands the highlight on for the next key; a key in this pass was aimed at
        // the item that is now disabled and picks nothing.
        let moved_on = memory.highlight.is_some_and(|at| !enabled.get(at).copied().unwrap_or(false));
        if moved_on {
            memory.highlight = memory.highlight.and_then(|at| self.stepped(Some(at), true));
        }
        // A ring that had no enabled item highlights the first one the app enables, for the next key.
        let restored = memory.highlight.is_none() && first.is_some();
        if restored {
            memory.highlight = first;
        }
        let mut moved_on = moved_on || restored;
        // The pointer coming onto an enabled item, or moving over it after the keys moved the highlight, makes it the
        // highlight, so the caption and Enter name one command.
        self.sync_hover(cx, &mut memory, &enabled, &events);
        // A slot whose command the app replaced since the last pass picks nothing in this pass: the press or the key
        // was aimed at the command drawn before.
        let drawn = memory.ids.clone();
        let same = |at: usize| drawn.get(at) == ids.get(at);
        let mut pick = None;
        let mut close = self.initial_close(cx, &mut memory, &events);
        let mut pointer_clicks = Vec::new();
        for (index, on) in enabled.iter().enumerate() {
            if self.read_item(cx, &mut memory, index, *on && same(index), &ids) {
                pointer_clicks.push(self.item(index));
            }
        }
        if cx.part(CLOSE).press.phase.is_click() {
            pointer_clicks.push(CLOSE.into());
        }
        // Tab steps among the arrows, Enter and focus requests in the order they arrived. A Tab before the release of
        // the opening key leaves the pick to Enter; a Tab after it does not take back the flick's pick.
        let tabs = self.take_tabs(cx);
        let rtl = cx.flow.is_rtl();
        let key_activation = cx.activation().is_some_and(|activation| activation.by_key);
        if key_activation {
            cx.intents().restore_activation();
        }
        let release = memory.opener.and_then(|key| crate::runtime::keys::release(&cx.core.ctx, key));
        let ctx = cx.core.ctx.clone();
        let mut steps = ring_steps(&ctx, cx.intents(), memory.opener, &memory.arrows, &events);
        for part in pointer_clicks {
            if let PressPhase::Release { start, .. } = cx.part(part).press.phase
                && let Some(place) = events.iter().rev().find_map(|(place, event)| match event {
                    egui::Event::PointerButton { button, pressed: false, .. } if same_button(*button, start.button) => Some(*place),
                    _ => None,
                })
            {
                steps.push((Step::Click(part), Some(place)));
            }
        }
        if self.fresh
            && let Some(key) = memory.opener
            && let Some(release) = &release
            && !steps.iter().any(|(step, _)| matches!(step, Step::Up(up, _) if *up == key))
        {
            steps.insert(0, (Step::Up(key, release.pointer), None));
        }
        for step in merge_tabs(steps, tabs) {
            if pick.is_some() {
                break;
            }
            match step {
                Step::Escape => {
                    close.get_or_insert(CloseReason::Escape);
                }
                Step::Tab(forward) => {
                    memory.close_focused = false;
                    memory.highlight = self.stepped(memory.highlight, forward);
                    if memory.highlight.is_some() {
                        moved_on = false;
                    }
                    memory.keyed = true;
                    memory.acted = memory.holding;
                }
                Step::Activate(allowed) => {
                    let allowed = allowed && !memory.stale_activate;
                    if key_activation && allowed && memory.close_focused {
                        close.get_or_insert(CloseReason::Requested);
                    } else if key_activation && allowed && !moved_on && close.is_none() {
                        pick = memory.highlight.filter(|at| enabled.get(*at).copied().unwrap_or(false) && same(*at));
                    }
                }
                Step::Pointer(pointer) => {
                    // The pointer moving onto an enabled item aims the next Enter at that item, also after the app
                    // disabled the item highlighted before.
                    if self.move_pointer(cx, &mut memory, pointer, &enabled, rtl) {
                        moved_on = false;
                        memory.close_focused = false;
                    }
                }
                Step::Button { at, button, pressed } => {
                    if self.pointer_button(cx, &mut memory, at, button, pressed) {
                        close.get_or_insert(CloseReason::Outside);
                    }
                }
                Step::Click(part) => {
                    if part == CLOSE.into() {
                        close.get_or_insert(CloseReason::Requested);
                    } else if cx.resolved.enabled && !cx.resolved.read_only && close.is_none() {
                        pick = (0..self.items.len()).find(|at| part == self.item(*at) && enabled[*at] && same(*at));
                    }
                }
                Step::Focus(part) => {
                    // Assistive technology focusing an enabled item makes it the highlight, so Enter picks the item that
                    // has focus. A slot whose command the app replaced since the last pass keeps the highlight where it is.
                    // Focus on the close button makes Enter close the ring.
                    if part == CLOSE.into() {
                        memory.close_focused = true;
                    } else if let Some(at) = (0..self.items.len()).find(|at| part == self.item(*at)).filter(|at| enabled[*at] && same(*at)) {
                        memory.highlight = Some(at);
                        memory.close_focused = false;
                        moved_on = false;
                        memory.keyed = true;
                        memory.acted = memory.holding;
                    }
                }
                Step::Move(mv) => {
                    self.move_highlight(&mut memory, mv, &enabled, rtl);
                    if arrow_direction(mv).is_some() && memory.highlight.is_some() {
                        moved_on = false;
                        memory.close_focused = false;
                    }
                }
                Step::Up(key, pointer) => {
                    if let Some(at) = self.released_pick(cx, &mut memory, key, pointer, release.as_ref(), close) {
                        pick = Some(at);
                        self.flick = true;
                    }
                }
            }
        }
        memory.ids = ids;
        // The focus ring, when the keyboard has focus, goes round the highlight Enter picks, or round the disc.
        let center = cx.rect.center();
        let (around, radius) = match memory.highlight.filter(|_| !memory.close_focused) {
            None if memory.close_focused => (center, self.size.inner_radius()),
            Some(at) => (self.size.item_center(center, at, self.items.len(), rtl), self.size.button / 2.0),
            None => (center, self.size.outer_radius()),
        };
        cx.focus_shape(FocusShape::Polygon((0..32).map(|step| around + slot_direction(step, 32) * radius).collect()));
        if pick.is_some() || close.is_some() {
            memory = RingMemory::default();
        }
        *cx.memory::<RingMemory>() = memory;
        self.pick = pick;
        self.closing = close;
    }

    /// The highlighted command, which Enter picks: a screen reader reads it as the menu's value when the arrows or Tab
    /// move it.
    fn value_text(&self, cx: &Cx<'_, Self>) -> Option<String> {
        let memory = cx.recall::<RingMemory>();
        if memory.close_focused {
            return Some(self.close.clone());
        }
        memory.highlight.and_then(|at| self.items.get(at)).map(|item| item.label.clone())
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        use crate::runtime::access::{SubDecl, SubNode, report_sub};

        let count = self.items.len();
        for (index, item) in self.items.iter().enumerate() {
            let part = self.item(index);
            let mut node = SubNode::new(part, Role::MENU_ITEM);
            node.name = Name::Text(item.label.clone());
            node.description = item.detail.clone();
            node.position = Some(SetPosition::new(index).of(count));
            report_sub(
                &cx.core.ctx,
                &SubDecl {
                    owner: cx.core.id,
                    component: "Ring",
                    node: &node,
                    rect: cx.part(part).rect,
                    clip: Rect::EVERYTHING,
                    enabled: cx.resolved.enabled && item.enabled,
                    focusable: cx.resolved.enabled && item.enabled,
                    clickable: cx.resolved.enabled && !cx.resolved.read_only && item.enabled,
                    context_menu: false,
                    active: cx.resolved.enabled
                        && item.enabled
                        && cx.is_focused()
                        && !cx.recall::<RingMemory>().close_focused
                        && cx.recall::<RingMemory>().highlight == Some(index),
                    face: None,
                    label: &item.label,
                    parent: cx.core.id,
                },
            );
        }
        let node = access.node(CLOSE, Role::BUTTON);
        node.name = Name::Text(self.close.clone());
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = &self.style;
        let draw = ui.draw();
        let (center, count, rtl) = (cx.rect.center(), self.items.len(), cx.flow.is_rtl());
        let memory = cx.recall::<RingMemory>();
        let highlight = memory.highlight;
        draw.fill(&PaintShape::Circle(center, self.size.outer_radius()), cx.resolve(&style.disc));
        draw.stroke(&PaintShape::Circle(center, self.size.outer_radius()), StrokeWidth::Thin, cx.resolve(&style.edge));
        // A disabled item under the pointer is not the highlight, so it names no command in the caption.
        let hovered = (0..count).find(|at| self.items[*at].enabled && cx.part(self.item(*at)).hovered);
        // A ring scaled below the smallest item size draws its letters and caption at the same scale.
        let text_scale = (self.size.control / RadialRing::new(style.control).control).min(1.0);
        for (index, item) in self.items.iter().enumerate() {
            let at = self.size.item_center(center, index, count, rtl);
            let shape = PaintShape::Circle(at, self.size.button / 2.0);
            // After the arrows or Tab only the highlight Enter picks is lit, until the pointer moves.
            let lit = item.enabled && (highlight == Some(index) || (!memory.keyed && hovered == Some(index)));
            if item.enabled {
                draw.fill(&shape, cx.resolve(if lit { &style.highlight } else { &style.item }));
            } else if !draw.disabled_outline(
                Rect::from_center_size(at, Vec2::splat(self.size.button)),
                CornerRadius::same(u8::MAX),
                &cx.part_state(self.item(index)),
            ) {
                draw.stroke(&shape, StrokeWidth::Thin, cx.resolve(&style.edge));
            }
            // A disabled item's part is inactive, which resolves the ink in its off state.
            let ink = cx.resolve_part(self.item(index), if lit { &style.highlight_ink } else { &style.ink });
            if let Some(icon) = item.icon.clone() {
                let side = (self.size.button / 2.0).max(1.0);
                draw.icon(Rect::from_center_size(at, Vec2::splat(side)), &IconSpec::svg(icon).color(ink));
            } else {
                let letter = initial(&item.label);
                let run = TextRun::new(letter).color(ink).align(HAlign::Center).size_scale(text_scale);
                draw.text(Rect::from_center_size(at, Vec2::splat(self.size.button)), &run);
            }
        }
        let arm = self.size.inner_radius() * 2.0 / 5.0;
        let ink = cx.resolve(&style.ink);
        draw.stroke(&PaintShape::Path(vec![center - Vec2::splat(arm), center + Vec2::splat(arm)]), StrokeWidth::Thin, ink);
        draw.stroke(&PaintShape::Path(vec![center + vec2(arm, -arm), center + vec2(-arm, arm)]), StrokeWidth::Thin, ink);
        // After the arrows or Tab the caption names the highlight Enter picks, until the pointer moves.
        let captioned = if memory.keyed { highlight } else { hovered.or(highlight) };
        if let Some(item) = captioned.and_then(|at| self.items.get(at)) {
            let caption = self.size.caption_height();
            let below =
                Rect::from_center_size(center + vec2(0.0, self.size.outer_radius() + caption / 2.0), vec2(self.size.outer_radius() * 2.0, caption));
            draw.text(below, &TextRun::new(item.label.as_str()).color(cx.resolve(&style.ink)).size_scale(text_scale).elide());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RingOutput {
        RingOutput { response: cx.response.clone(), pick: self.pick, close: self.closing, flick: self.flick }
    }
}
