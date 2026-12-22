//! `IconButton`: a ghost button with an icon and an optional popup mark.

use super::button::ButtonOutput;
use super::face::{self, tinted};
use crate::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Pointer as _, PopupKind, Props, Role, Styled as _};
use crate::controls::disclosure::{DisclosureGlyph, DropdownArrow};
use crate::primitives::{Draw, IconSpec, PaintShape, StrokeWidth};
use crate::runtime::commands::{CommandRef, ResolvedCommand};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, FocusLook, IconLook, StyleColor, StyleCx, SurfaceLook, UiTokens};
use craft_behavior::{Metrics, PointerButton, PressPhase, Sense};
use craft_i18n::Direction;
use craft_theme::{
    Stateful, States, Variant,
    variant::{Emphasis, Tone},
};
use egui::{Color32, CornerRadius, Pos2, Vec2};

const OVER_PICTURE_LOOK: craft_theme::CustomVariant =
    craft_theme::CustomVariant::new::<IconButtonStyleKey>("craft_ui.over-picture", over_picture_look);
const OVER_PICTURE: Variant = Variant::Custom(OVER_PICTURE_LOOK);

fn over_picture_look(tokens: &craft_theme::Tokens) -> craft_theme::VariantLook {
    let fill = tokens.color.surface.scrim;
    let ink = tokens.color.text.on_picture;
    craft_theme::VariantLook::new(craft_theme::States::new(fill, fill, fill, fill), craft_theme::States::new(ink, ink, ink, ink))
        .radius(craft_theme::RadiusStep::Full)
}

/// The marker dot's look: the one reading of the tokens that `IconButton` and `Tab` paint it from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MarkerStyle {
    /// The dot's diameter.
    pub(crate) side: f32,
    /// The dot's fill.
    pub(crate) color: StyleColor,
    /// The dot's edge.
    pub(crate) edge: StyleColor,
}

impl MarkerStyle {
    /// The marker look from the tokens.
    pub(crate) fn of(cx: &StyleCx<'_>) -> MarkerStyle {
        MarkerStyle { side: cx.tokens.size.handle.sm, color: cx.color(cx.tokens.color.accent.indicator), edge: cx.color(cx.tokens.color.line.mark) }
    }
}

/// Paints the marker dot centred on `center`.
pub(crate) fn paint_marker(draw: &Draw<'_>, center: Pos2, style: &MarkerStyle) {
    let dot = PaintShape::Circle(center, style.side / 2.0);
    draw.fill(&dot, style.color);
    draw.stroke(&dot, StrokeWidth::Thin, style.edge);
}

/// Paints the marker dot of an icon: inside `glyph`, at its bottom end corner.
pub(crate) fn paint_marker_on(draw: &Draw<'_>, glyph: egui::Rect, rtl: bool, style: &MarkerStyle) {
    let radius = style.side / 2.0;
    let x = if rtl { glyph.left() + radius } else { glyph.right() - radius };
    paint_marker(draw, Pos2::new(x, glyph.bottom() - radius), style);
}

/// The style of an icon button.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[style(variants = [
    Variant::GHOST,
    Variant::look(Emphasis::Ghost, Tone::Accent),
    Variant::look(Emphasis::Ghost, Tone::Info),
    Variant::look(Emphasis::Ghost, Tone::Good),
    Variant::look(Emphasis::Ghost, Tone::Warn),
    Variant::look(Emphasis::Ghost, Tone::Bad),
    OVER_PICTURE,
    Variant::SECONDARY,
])]
#[non_exhaustive]
pub struct IconButtonStyle {
    #[style(surface)]
    surface: SurfaceLook,
    #[style(metrics)]
    metrics: Metrics,
    #[style(focus)]
    focus: FocusLook,
    /// The glyph: its side, and its colour per state (the on look takes the accent text).
    #[style(icon)]
    glyph: IconLook,
    /// The marker dot's diameter.
    marker: f32,
    /// The marker dot of a marked command.
    marker_color: StyleColor,
    /// The ring around the marker dot.
    marker_edge: StyleColor,
    /// The side of the tool group's triangle at the end-bottom corner.
    mark: f32,
    /// The triangle's inset from the corner.
    mark_inset: f32,
    /// The side of the square the menu arrow is drawn in.
    arrow: f32,
    /// The color of the menu arrow.
    mark_color: StyleColor,
    /// The tool group's triangle uses the selected face's ink while selected and tool rail ink otherwise.
    /// Its ink stays enabled when the shown tool is disabled.
    group_mark_color: Stateful<StyleColor>,
    /// The state layer over the scrim, below the glyph.
    overlay: Option<Stateful<StyleColor>>,
    /// The fill and edge of the button while its menu hangs from it as from a tab: [`ActiveLook::Tab`](super::ActiveLook::Tab).
    tab: Option<(Color32, Color32)>,
}

/// The width of a tab's edge, in points.
const TAB_EDGE: f32 = 1.0;

/// How far a tab's chevron box reaches over its glyph's, in points.
const TAB_OVERLAP: f32 = 8.0;

/// How much larger a tab's chevron box is than its glyph's, in points.
const TAB_ARROW: f32 = 2.0;

/// The mark an icon button shows for the popup it opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PopupMark {
    /// No mark.
    #[default]
    None,
    /// A rail button that stands for a group of tools: a filled triangle at its end-bottom corner.
    ToolGroup,
    /// A button that opens a menu: the dropdown arrow under the end edge of its glyph.
    Menu,
    /// A dropdown arrow beside the icon, within the same button's hit area.
    Beside,
}

impl PopupMark {
    /// The side of a tool group's corner triangle: about a third of a medium icon, and never under 4 points.
    pub fn tool_group_side(cx: &StyleCx<'_>) -> f32 {
        (cx.tokens.size.icon.md * 0.3).round().max(4.0)
    }

    /// The side of the glyph an icon button styled in `cx` draws, which a corner mark's press area stays clear of.
    pub fn glyph_side(cx: &StyleCx<'_>) -> f32 {
        face::icon_face(cx).glyph.side
    }
}

/// The shape an icon button's fill takes under the pointer and while pressed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum IconButtonShape {
    /// A square with the control corners.
    #[default]
    Square,
    /// Fully rounded corners: a circle on a square button, such as a title row's bare close x, and a capsule on a wider
    /// one.
    Round,
}

/// How an icon button's pointer press affects the focused control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PressFocus {
    /// Follow the standard focus policy.
    #[default]
    Standard,
    /// Leave focus with the current control on press.
    Keep,
}

type DragSource<'a> = Box<dyn Fn(&mut Cx<'_, IconButton<'a>>) + 'a>;

/// A square button showing only an icon. A popup arrow can extend the button at the reading end.
/// Its label is its accessible name. A selected
/// button (`selected(true)`) shows the on look: the host owns the state and a click is reported in the response.
/// [`ButtonOutput::held`] reports the press from its start to its end. A button whose menu picks one of its rows (an
/// Align To button) gives the picked row as its [`choice`](Self::choice): it then reads as a combo box named by its
/// label, with the choice as its value.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct IconButton<'a> {
    #[common]
    common: Common,
    icon: IconSpec<'a>,
    /// Whether the button is a Tab stop; off for a button that repeats a key of the control it sits in, as a search
    /// field's clear button repeats Escape.
    #[prop]
    focusable: bool,
    /// The focus policy for a pointer press.
    #[prop]
    press_focus: PressFocus,
    /// The shape of the fill.
    #[style_key]
    #[prop]
    shape: IconButtonShape,
    /// The kind of popup the button opens: AccessKit reports it, and [`popup_mark`](Self::popup_mark) shows it.
    #[prop(into)]
    popup: Option<PopupKind>,
    /// The mark that tells the button opens more than it shows: a rail button with a flyout and a panel footer button
    /// that opens a menu have one.
    #[prop]
    popup_mark: PopupMark,
    /// Whether the popup the button opens is open, as the host knows it. A button with a [`choice`](Self::choice)
    /// reports, without it, whether the container hung from it is open.
    #[prop(into)]
    expanded: Option<bool>,
    /// The row the menu it opens has picked, for a button that picks one of its menu's rows.
    #[prop(into)]
    choice: Option<Label>,
    drag_source: Option<DragSource<'a>>,
}

impl<'a> IconButton<'a> {
    /// Round scrim fill at full radius with an `text.on_picture` glyph in every state.
    pub const OVER_PICTURE: Variant = OVER_PICTURE;

    /// An icon button showing `icon`; `label` it with the accessible name.
    pub fn new(icon: impl Into<IconSpec<'a>>) -> Self {
        IconButton {
            common: Common::new(),
            icon: icon.into(),
            focusable: true,
            press_focus: PressFocus::Standard,
            shape: IconButtonShape::Square,
            popup: None,
            popup_mark: PopupMark::None,
            expanded: None,
            choice: None,
            drag_source: None,
        }
    }

    /// Makes the button a drag source: a primary drag past the slop starts one session carrying `payload`, shown as
    /// `preview`, at most once per press. The button senses drags, not clicks, so a press never activates it.
    #[must_use]
    pub fn drag_source<P: Clone + Send + Sync + 'static>(mut self, payload: P, preview: crate::contract::DragPreview) -> Self {
        self.drag_source = Some(Box::new(move |cx| cx.start_drag(payload.clone(), preview.clone())));
        self
    }

    /// An icon button bound to `command`: its label, enabled state and activation follow the command.
    pub fn command(icon: impl Into<IconSpec<'a>>, command: impl Into<CommandRef>) -> Self {
        <IconButton as Props>::command(IconButton::new(icon), command)
    }

    /// Whether `command`'s marker shows: it is marked and its content is not shown. A mark tells that the command's
    /// content has something to show, so it shows while that content is not shown: a rail's panel that is closed.
    pub fn shows_marker(command: &ResolvedCommand) -> bool {
        command.marked && command.checked != Some(true)
    }
}

impl Component for IconButton<'_> {
    const ROLE: Role = Role::BUTTON;
    const ALT_ROLES: &'static [Role] = &[Role::COMBO_BOX];
    const PARTS: bool = false;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = IconButtonStyle;
    type Output = ButtonOutput;

    fn style(cx: &StyleCx<'_>, key: IconButtonStyleKey) -> IconButtonStyle {
        // PLAN: assumed face::icon_face preserves RadiusStep::Full (widgets-w2)
        let cx = &super::over_picture(cx);
        let face = face::icon_face(cx);
        let over_picture = cx.variant == OVER_PICTURE;
        // A picture control keeps the scrim and its ink while selected or in a rail with muted icons.
        let (mut surface, mut glyph) = if over_picture {
            let parts = cx.variant_look();
            (SurfaceLook::new(parts.fill).radius(face.surface.radius), IconLook::new(face.glyph.side, parts.text))
        } else {
            (face.surface, face.glyph)
        };
        let mut metrics = face.metrics;
        let (mut mark_inset, mut arrow) = (cx.tokens.space.gap.tight, cx.tokens.size.icon.glyph_sm);
        let look = cx.env::<super::ActiveLook>();
        let tab = look.is_tab().then(|| {
            let (space, colors) = (&cx.tokens.space, &cx.tokens.color);
            // The glyph and a slightly larger chevron stand close, with room around them for the tab's edge.
            let height = metrics.min_size.y + space.gap.tight;
            let wide = if look == super::ActiveLook::WideTab { space.gap.tight } else { 0.0 };
            metrics = metrics.min_size(Vec2::new(height + space.gap.inline + wide, height));
            glyph.side = (cx.tokens.size.icon.sm + cx.tokens.size.icon.md) / 2.0;
            (mark_inset, arrow) = (wide, glyph.side + TAB_ARROW);
            surface = surface.clone().radius(UiTokens::corner(cx.tokens.shape.radius.surface + 1.0));
            let opaque = |color: craft_theme::Rgba| crate::style::rgba_color(color);
            (opaque(colors.surface.background), opaque(colors.line.control_edge))
        });
        let marker = MarkerStyle::of(cx);
        // On a side menu's brand surface the glyph reads in the menu's ink and its bands lie over the brand colour, as a
        // `Button` row's do.
        if cx.env::<super::ControlPlace>() == super::ControlPlace::SideMenu {
            let (ink, fill) = super::button::side_menu_ink(cx);
            glyph.color = ink;
            surface.fill = fill;
        }
        if key.shape == IconButtonShape::Round {
            surface = surface.radius(UiTokens::corner(craft_theme::Radius::Full.px()));
        }
        let group_mark_ink = glyph.color.on.as_ref().map_or(glyph.color.off.rest, |ink| ink.rest);
        let group_mark_on = States::new(group_mark_ink, group_mark_ink, group_mark_ink, group_mark_ink);
        // The triangle keeps the glyph's resting ink, so it reads wherever the glyph does (on a picture's scrim too), and
        // keeps it while the shown tool is unavailable, since the flyout still opens.
        let group_mark_rest = glyph.color.off.rest;
        let group_mark_off = States::new(group_mark_rest, group_mark_rest, group_mark_rest, group_mark_rest);
        IconButtonStyle {
            surface,
            metrics,
            focus: face::focus(cx),
            glyph,
            marker: marker.side,
            marker_color: marker.color,
            marker_edge: marker.edge,
            mark: PopupMark::tool_group_side(cx),
            mark_inset,
            arrow,
            mark_color: cx.color(cx.tokens.color.text.faint),
            group_mark_color: Stateful::new(group_mark_rest).off(group_mark_off).on(group_mark_on),
            overlay: over_picture.then(|| cx.state_layer()),
            tab,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let mut size = Vec2::splat(cx.style.glyph.side);
        if self.popup.is_some() && self.popup_mark == PopupMark::Beside {
            size.x += cx.style.mark_inset + cx.style.arrow;
        }
        size
    }

    fn sense(&self) -> Sense {
        let sense = if self.drag_source.is_some() { Sense::DRAG } else { Sense::CLICK };
        let sense = if self.focusable { sense | Sense::FOCUS } else { sense };
        if self.press_focus == PressFocus::Keep { sense | Sense::KEEP_FOCUS } else { sense }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        if matches!(cx.press().phase, PressPhase::DragStart { start, .. } if start.button == PointerButton::Primary)
            && let Some(start) = &self.drag_source
        {
            start(cx);
        }
    }

    fn activated(&self, cx: &Cx<'_, Self>) -> bool {
        self.drag_source.is_none() && cx.activation().is_some()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let mark = self.popup.map(|_| self.popup_mark);
        let rtl = cx.flow.is_rtl();
        let mut glyph = egui::Rect::from_center_size(cx.rect.center(), Vec2::splat(cx.style.glyph.side.min(cx.rect.width()).min(cx.rect.height())));
        let draw = ui.draw();
        if let Some(overlay) = &cx.style.overlay {
            draw.fill(&PaintShape::Rect(cx.rect, cx.style.surface.radius), cx.resolve(overlay));
        }
        let tab = cx.style.tab.filter(|_| crate::contract::overlay::opened_from(&cx.core.ctx, cx.id));
        if let Some((fill, edge)) = tab {
            let top = |radius| CornerRadius { sw: 0, se: 0, ..UiTokens::corner(radius) };
            let radius = f32::from(cx.style.surface.radius.nw);
            let inside = egui::Rect::from_min_max(cx.rect.min + Vec2::splat(TAB_EDGE), Pos2::new(cx.rect.right() - TAB_EDGE, cx.rect.bottom()));
            draw.fill(&PaintShape::Rect(cx.rect, top(radius)), StyleColor(edge));
            draw.fill(&PaintShape::Rect(inside, top(radius - TAB_EDGE)), StyleColor(fill));
        }
        let ink = cx.resolve(&cx.style.glyph.color);
        if mark == Some(PopupMark::Beside) {
            let side = glyph.width();
            // The chevron's box overlaps its glyph's in a tab: its arms take the middle half of the box.
            let gap = cx.style.mark_inset;
            let arrow = if cx.style.tab.is_some() { cx.style.arrow - TAB_OVERLAP } else { cx.style.arrow };
            let fit = (cx.rect.width() / (side + gap + arrow)).min(1.0);
            let direction = if rtl { -1.0 } else { 1.0 };
            let center = cx.rect.center();
            let icon_center = center - Vec2::new(direction * (gap + arrow) * fit / 2.0, 0.0);
            let arrow_center = center + Vec2::new(direction * (side + gap) * fit / 2.0, 0.0);
            glyph = egui::Rect::from_center_size(icon_center, Vec2::splat(side * fit));
            let arrow_rect = egui::Rect::from_center_size(arrow_center, Vec2::splat(cx.style.arrow * fit));
            match cx.env.get::<DropdownArrow>() {
                DropdownArrow::Chevron => {
                    let points = DisclosureGlyph::dropdown_form().path(arrow_rect, cx.env.direction());
                    draw.stroke(&PaintShape::Path(points), StrokeWidth::Thin, ink);
                }
                DropdownArrow::Triangle | DropdownArrow::Strong => {
                    let points = DisclosureGlyph::new(1.0).path(arrow_rect, cx.env.direction());
                    draw.fill(&PaintShape::Polygon(points), ink);
                }
            }
        }
        draw.icon(glyph, &tinted(&self.icon, ink));
        match mark {
            Some(PopupMark::ToolGroup) => {
                // The corner square takes at most a third of the button's side. The inset shrinks before the triangle does.
                let third = (cx.rect.width().min(cx.rect.height()) / 3.0).max(0.0);
                let side = cx.style.mark.min(third);
                let inset = cx.style.mark_inset.min((third - side) / 2.0);
                let (end, bottom) =
                    if rtl { (cx.rect.left() + inset, cx.rect.bottom() - inset) } else { (cx.rect.right() - inset, cx.rect.bottom() - inset) };
                let reach = if rtl { side } else { -side };
                let corner = Pos2::new(end, bottom);
                let triangle = PaintShape::Polygon(vec![corner, Pos2::new(end, bottom - side), Pos2::new(end + reach, bottom)]);
                draw.fill(&triangle, cx.resolve(&cx.style.group_mark_color));
            }
            Some(PopupMark::Menu) => {
                // The arrow hangs from the glyph's bottom edge, centred on its end edge, so it never covers the glyph.
                let end = if rtl { glyph.left() } else { glyph.right() };
                let square = egui::Rect::from_center_size(Pos2::new(end, glyph.bottom()), Vec2::splat(cx.style.arrow));
                let arrow = DisclosureGlyph::dropdown_form();
                let points = arrow.path(square, if rtl { Direction::Rtl } else { Direction::Ltr });
                let top = points.iter().map(|point| point.y).fold(f32::INFINITY, f32::min);
                let points = points.into_iter().map(|point| point + Vec2::new(0.0, glyph.bottom() - top)).collect();
                draw.stroke(&PaintShape::Path(points), StrokeWidth::Thin, cx.style.mark_color);
            }
            _ => {}
        }
        if cx.command.as_ref().is_some_and(|command| IconButton::shows_marker(command)) {
            let marker = MarkerStyle { side: cx.style.marker, color: cx.style.marker_color, edge: cx.style.marker_edge };
            paint_marker_on(&draw, glyph, rtl, &marker);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(kind) = self.popup {
            access.has_popup(kind);
        }
        if self.choice.is_some() {
            access.role(Role::COMBO_BOX);
        }
        // Every opener reports its popup's open state the one way the overlay keeps it; an explicit `expanded` wins.
        let opens = self.popup.is_some() || self.choice.is_some();
        let shown = || opens.then(|| crate::contract::overlay::opened_from(&cx.ctx, cx.response.id));
        if let Some(open) = self.expanded.or_else(shown) {
            access.expanded(open);
        }
    }

    fn value_text(&self, cx: &Cx<'_, Self>) -> Option<String> {
        self.choice.as_ref().map(|choice| cx.env.resolve(choice).as_str().to_owned())
    }

    fn finish(self, cx: Cx<'_, Self>) -> ButtonOutput {
        ButtonOutput::of(&cx, self.activated(&cx))
    }
}
