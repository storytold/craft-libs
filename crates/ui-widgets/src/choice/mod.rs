//! `Checkbox`, `Switch`, `RadioGroup`, `Segmented` and `Rating`.

pub mod check;
pub mod radio;
pub(crate) mod rating;
pub(crate) mod segmented;
pub(crate) mod switch;
mod words;

pub(crate) mod swatch;
pub(crate) mod swatch_table;

pub use check::{Checkbox, CheckboxStyle};
pub use radio::{GroupStyle, Radio, RadioGroup, RadioKind, RadioStyle};
pub use rating::{Rating, RatingStyle};
pub use segmented::{Segmented, SegmentedLayout, SegmentedStyle};
pub use switch::{Switch, SwitchStyle};
pub use words::ChoiceWords;

#[allow(deprecated, reason = "the old name stays until no app uses it")]
pub use swatch::ring_band;
pub use swatch::{
    CellMarks, RING_SHARE, RingWell, Swatch, SwatchCorners, SwatchFace, SwatchFill, SwatchImage, SwatchMetrics, SwatchOutput, SwatchShape,
    SwatchStyle, SwatchWidth, WIDE_WELL, paint_ring, paint_ring_edges,
};
pub use swatch_table::{
    RowDrawn, RowMarks, SwatchArrangement, SwatchRoom, SwatchRoomStyle, SwatchRows, SwatchSpacing, SwatchTable, SwatchTableOutput, SwatchTableStyle,
};

/// How a check box, radio button or switch track that is on fills. An app sets it once at its root
/// (`RootEnv::values`); the default is the accent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ChoiceLook {
    /// `accent.indicator` with a `text.on_accent_indicator` mark.
    #[default]
    Accent,
    /// `accent.fill` with a white `text.on_accent_fill` mark: VectorCraft's.
    Fill,
    /// No on fill: the sunken well in both states, edged with `line.control_edge` in a hairline as a field is, and the mark in
    /// `text.normal`, so the mark alone tells the state; a switch's track lights in `text.normal` while on, under a knob
    /// of the panel's colour that is ringed while off: FilmCraft's.
    Well,
    /// The mark alone as in [`Well`](ChoiceLook::Well), in a smaller box filled as a button is, with no edge: a property
    /// sheet's check boxes and radio buttons.
    Button,
    /// [`Button`](ChoiceLook::Button)'s box with an edge in a quiet ink, for a box that has to stand out among them.
    ButtonEdged,
    /// A smaller box outlined in a quiet ink on a fill between the panel and the sunken surface, filled with that ink
    /// while on under a mark of the sunken colour: the check boxes of a dialog's long list.
    Outline,
}

impl ChoiceLook {
    /// Whether the mark alone tells the state.
    pub(crate) const fn bare(self) -> bool {
        matches!(self, ChoiceLook::Well | ChoiceLook::Button | ChoiceLook::ButtonEdged)
    }

    /// The side of a check box or radio button in a control whose icon side is `icon`.
    pub(crate) fn side(self, cx: &crate::style::StyleCx<'_>, icon: f32) -> f32 {
        match self {
            ChoiceLook::Button | ChoiceLook::ButtonEdged => icon - 2.0 * cx.tokens.stroke.thin,
            ChoiceLook::Outline => icon - 3.0 * cx.tokens.stroke.thin,
            ChoiceLook::Accent | ChoiceLook::Fill | ChoiceLook::Well => icon,
        }
    }

    /// The width a check box takes, where a small box gives up the room it leaves, and the room an outlined one keeps
    /// after it before its label.
    pub(crate) fn slot(self, cx: &crate::style::StyleCx<'_>, icon: f32) -> [f32; 2] {
        match self {
            ChoiceLook::Button | ChoiceLook::ButtonEdged => [self.side(cx, icon), 0.0],
            ChoiceLook::Outline => [self.side(cx, icon), cx.tokens.space.gap.row + cx.tokens.stroke.thin],
            ChoiceLook::Accent | ChoiceLook::Fill | ChoiceLook::Well => [icon, 0.0],
        }
    }

    /// The corners of a check box, where the look sets its own.
    pub(crate) fn corners(self) -> Option<egui::CornerRadius> {
        (self == ChoiceLook::Outline).then(|| egui::CornerRadius::same(2))
    }
}

/// The well of a check box, radio button or switch track with `radius` corners: the sunken surface, so a bevelled theme
/// draws its bevel, filled with the off fill or the on accent. A flat theme draws the outline as its edge. The edge takes
/// the failure colour while the value is invalid, over a bevel too.
fn indicator(cx: &crate::style::StyleCx<'_>, radius: egui::CornerRadius) -> crate::style::SurfaceLook {
    use crate::style::{Flags, SurfaceKind, SurfaceLook};
    let well_only = cx.env::<ChoiceLook>().bare();
    let fill = if well_only { well(cx) } else { well(cx).on(on_fill(cx).off) };
    // The bare well is edged as a field is, in a field's hairline; the outline beside an on fill is the standard line.
    if cx.env::<ChoiceLook>() == ChoiceLook::Outline {
        let line = on_fill(cx).when(Flags::INVALID, cx.tone(craft_theme::variant::Tone::Bad));
        return SurfaceLook::new(fill)
            .kind(SurfaceKind::Sunken)
            .radius(radius)
            .border(cx.kind_edge(SurfaceKind::Sunken, line), cx.tokens.stroke.thin)
            .border_replaces_edge();
    }
    let (line, width) = if well_only { (field_edge(cx), cx.tokens.stroke.thin) } else { (outline(cx).on(on_fill(cx).off), cx.tokens.stroke.medium) };
    let line = line.when(Flags::INVALID, cx.tone(craft_theme::variant::Tone::Bad));
    SurfaceLook::new(fill).kind(SurfaceKind::Sunken).radius(radius).border(cx.kind_edge(SurfaceKind::Sunken, line), width).border_replaces_edge()
}

/// The track of a switch with `radius` corners under [`ChoiceLook::Well`]: the bare well edged as a field while off,
/// and filled with the mark's ink while on, so the track itself shows the state as production's switches did. The edge
/// takes the failure colour while the value is invalid, over a bevel too.
fn lit_track(cx: &crate::style::StyleCx<'_>, radius: egui::CornerRadius) -> crate::style::SurfaceLook {
    use crate::style::{Flags, SurfaceKind, SurfaceLook};
    let ink = mark(cx).off;
    let line = field_edge(cx).on(ink).when(Flags::INVALID, cx.tone(craft_theme::variant::Tone::Bad));
    SurfaceLook::new(well(cx).on(ink))
        .kind(SurfaceKind::Sunken)
        .radius(radius)
        .border(cx.kind_edge(SurfaceKind::Sunken, line), cx.tokens.stroke.thin)
        .border_replaces_edge()
}

/// The well of a quiet check box: dark in either state with a thin faint edge, so the box reads over a picture and
/// its checked state is told by the mark alone.
fn quiet_indicator(cx: &crate::style::StyleCx<'_>, radius: egui::CornerRadius) -> crate::style::SurfaceLook {
    use crate::style::{SurfaceKind, SurfaceLook};
    use craft_theme::{Stateful, States};
    let dark = cx.color(cx.tokens.color.surface.scrim);
    let edge = cx.color(cx.tokens.color.text.faint);
    let fill = Stateful::new(dark).off(States::new(dark, dark, dark, dark));
    SurfaceLook::new(fill).kind(SurfaceKind::Sunken).radius(radius).border(Stateful::new(edge), cx.tokens.stroke.thin)
}

/// The mark of a quiet check box: `text.on_picture`, white in every theme, in both states: the well under it is the
/// scrim, dark in every theme.
fn quiet_mark(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    craft_theme::Stateful::new(cx.color(cx.tokens.color.text.on_picture))
}

/// The fill of a check box, radio button or switch track while off: the sunken well, the state layer's press fill while
/// pressed, and the panel while disabled, so a disabled off control is an empty frame.
fn well(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Stateful, States};
    let colors = &cx.tokens.color;
    if matches!(cx.env::<ChoiceLook>(), ChoiceLook::Button | ChoiceLook::ButtonEdged) {
        let (button, hover) = (cx.color(colors.surface.control), cx.color(colors.state.hover));
        let faint = cx.color(craft_theme::Rgba::from(craft_theme::Mix::mix(button.egui(), cx.color(colors.surface.panel).egui(), 0.5)));
        return Stateful::new(button).off(States::new(button, hover, hover, faint));
    }
    if cx.env::<ChoiceLook>() == ChoiceLook::Outline {
        let (sunken, panel) = (cx.color(colors.surface.sunken), cx.color(colors.surface.panel));
        let between = cx.color(craft_theme::Rgba::from(craft_theme::Mix::mix(sunken.egui(), panel.egui(), 0.5)));
        return Stateful::new(between).off(States::new(between, between, sunken, between));
    }
    let (well, pressed, disabled) = (cx.color(colors.surface.sunken), cx.color(colors.state.pressed), cx.color(colors.state.disabled_fill));
    Stateful::new(well).off(States::new(well, well, pressed, disabled))
}

/// The fill of a check box, radio button or switch track while on: the accent of the [`ChoiceLook`], its pressed shade
/// while pressed, and `text.disabled` while disabled.
fn on_fill(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Stateful, States};
    let accent = &cx.tokens.color.accent;
    let (solid, pressed) = match cx.env::<ChoiceLook>() {
        ChoiceLook::Accent | ChoiceLook::Well | ChoiceLook::Button | ChoiceLook::ButtonEdged => (accent.indicator, accent.indicator_pressed),
        ChoiceLook::Fill => (accent.fill, accent.fill_pressed),
        ChoiceLook::Outline => (dim(cx), cx.tokens.color.text.normal),
    };
    let disabled = match cx.env::<ChoiceLook>() {
        // As much quieter than the box at rest as that is than the normal ink
        ChoiceLook::Outline => {
            craft_theme::Rgba::from(craft_theme::Mix::mix(cx.color(solid).egui(), cx.color(cx.tokens.color.surface.panel).egui(), 0.6))
        }
        _ => cx.tokens.color.text.disabled,
    };
    let (solid, pressed, disabled) = (cx.color(solid), cx.color(pressed), cx.color(disabled));
    Stateful::new(solid).off(States::new(solid, solid, pressed, disabled))
}

/// The mark on the on fill (check, dash, dot): the text colour paired with the [`ChoiceLook`]'s accent, and the panel
/// while disabled, cut into the disabled box. On the bare well ([`ChoiceLook::Well`]) the mark is the normal ink, and
/// the disabled ink while disabled.
fn mark(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Stateful, States};
    let colors = &cx.tokens.color;
    let (mark, disabled) = match cx.env::<ChoiceLook>() {
        ChoiceLook::Accent => (colors.text.on_accent_indicator, colors.state.disabled_fill),
        ChoiceLook::Fill => (colors.text.on_accent_fill, colors.state.disabled_fill),
        ChoiceLook::Outline => (colors.surface.sunken, colors.state.disabled_fill),
        ChoiceLook::Well | ChoiceLook::Button | ChoiceLook::ButtonEdged => (colors.text.normal, colors.text.disabled),
    };
    let (mark, disabled) = (cx.color(mark), cx.color(disabled));
    Stateful::new(mark).off(States::new(mark, mark, mark, disabled))
}

/// The ink of a box that says less than its label: `text.faint`, dimmed toward the panel.
fn dim(cx: &crate::style::StyleCx<'_>) -> craft_theme::Rgba {
    craft_theme::dim_ink(cx.tokens.color.text.faint, cx.tokens.color.surface.panel, cx.contrast())
}

/// The edge of a bare well ([`ChoiceLook::Well`]) in either state: `line.control_edge`, a field's edge, `text.muted`
/// under the pointer and `line.divider` while disabled.
fn field_edge(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Stateful, States};
    let colors = &cx.tokens.color;
    if cx.env::<ChoiceLook>() == ChoiceLook::Button {
        let (rest, lit) = (cx.color(colors.surface.control), cx.color(colors.line.control_edge));
        return Stateful::new(rest).off(States::new(rest, lit, lit, cx.color(craft_theme::Rgba::TRANSPARENT)));
    }
    if cx.env::<ChoiceLook>() == ChoiceLook::ButtonEdged {
        let (rest, lit) = (cx.color(dim(cx)), cx.color(colors.text.normal));
        return Stateful::new(rest).off(States::new(rest, lit, lit, cx.color(colors.line.divider)));
    }
    let (rest, lit, disabled) = (cx.color(colors.line.control_edge), cx.color(colors.text.muted), cx.color(colors.line.divider));
    Stateful::new(rest).off(States::new(rest, lit, lit, disabled))
}

/// The outline of a check box, radio button or switch track: `text.faint`, moved only as far as it needs to be
/// identifiable on the sunken fill and on the panel and raised surfaces; `text.muted` under the pointer.
fn outline(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Contrast, Stateful, States};
    let colors = &cx.tokens.color;
    let high = cx.contrast() == Contrast::High;
    let rest =
        cx.color(craft_theme::identifiable_outline(colors.text.faint, colors.surface.sunken, &[colors.surface.panel, colors.surface.raised], high));
    let (muted, disabled) = (cx.color(colors.text.muted), cx.color(colors.text.disabled));
    Stateful::new(rest).off(States::new(rest, muted, muted, disabled))
}
