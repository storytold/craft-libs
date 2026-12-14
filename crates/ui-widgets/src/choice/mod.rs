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
pub use segmented::{Segmented, SegmentedLayout, SegmentedLook, SegmentedStyle};
pub use switch::{Switch, SwitchLook, SwitchStyle};
pub use words::ChoiceWords;

#[allow(deprecated, reason = "the old name stays until no app uses it")]
pub use swatch::ring_band;
pub use swatch::{
    CellMarks, RING_SHARE, RingWell, Swatch, SwatchCorners, SwatchFace, SwatchFill, SwatchImage, SwatchMetrics, SwatchOutput, SwatchShape,
    SwatchStyle, SwatchWidth, WIDE_WELL, paint_ring, paint_ring_edges,
};
pub use swatch_table::{
    RowMarks, SwatchArrangement, SwatchRoom, SwatchRoomStyle, SwatchRows, SwatchSpacing, SwatchTable, SwatchTableOutput, SwatchTableStyle,
};

/// How a check box, radio button or switch track that is on fills. An app sets it once at its root
/// (`RootEnv::values`); the default is the accent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ChoiceLook {
    /// `accent.solid` with a `text.on_accent` mark.
    #[default]
    Accent,
    /// `accent.strong` with a white `text.on_strong` mark: VectorCraft's.
    Strong,
    /// No on fill: the sunken well in both states, edged with `line.control_edge` in a hairline as a field is, and the mark in
    /// `text.normal`, so the mark alone tells the state; a switch's track lights in `text.normal` while on, under a knob
    /// of the panel's colour that is ringed while off: FilmCraft's.
    Well,
}

/// The well of a check box, radio button or switch track with `radius` corners: the sunken surface, so a bevelled theme
/// draws its bevel, filled with the off fill or the on accent. A flat theme draws the outline as its edge, in the failure
/// colour while the value is invalid.
fn indicator(cx: &crate::style::StyleCx<'_>, radius: egui::CornerRadius) -> crate::style::SurfaceLook {
    use crate::style::{Flags, SurfaceKind, SurfaceLook};
    let well_only = cx.env::<ChoiceLook>() == ChoiceLook::Well;
    let fill = if well_only { well(cx) } else { well(cx).on(on_fill(cx).off) };
    let mut look = SurfaceLook::new(fill).kind(SurfaceKind::Sunken).radius(radius).border_replaces_edge();
    if matches!(cx.surface(SurfaceKind::Sunken).edge, crate::style::SurfaceEdge::Border(_)) {
        // The bare well is edged as a field is, in a field's hairline; the outline beside an on fill is the standard line.
        let (edge, width) =
            if well_only { (field_edge(cx), cx.tokens.stroke.thin) } else { (outline(cx).on(on_fill(cx).off), cx.tokens.stroke.medium) };
        let edge = edge.when(Flags::INVALID, cx.tone(craft_theme::variant::Tone::Bad));
        look = look.border(edge, width);
    }
    look
}

/// The track of a switch with `radius` corners under [`ChoiceLook::Well`]: the bare well edged as a field while off,
/// and filled with the mark's ink while on, so the track itself shows the state as production's switches did.
fn lit_track(cx: &crate::style::StyleCx<'_>, radius: egui::CornerRadius) -> crate::style::SurfaceLook {
    use crate::style::{Flags, SurfaceKind, SurfaceLook};
    let ink = mark(cx).off;
    let mut look = SurfaceLook::new(well(cx).on(ink)).kind(SurfaceKind::Sunken).radius(radius).border_replaces_edge();
    if matches!(cx.surface(SurfaceKind::Sunken).edge, crate::style::SurfaceEdge::Border(_)) {
        let edge = field_edge(cx).on(ink).when(Flags::INVALID, cx.tone(craft_theme::variant::Tone::Bad));
        look = look.border(edge, cx.tokens.stroke.thin);
    }
    look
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

/// The mark of a quiet check box: `text.on_strong`, white in every theme, in both states: the well under it is the
/// scrim, dark in every theme.
fn quiet_mark(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    craft_theme::Stateful::new(cx.color(cx.tokens.color.text.on_strong))
}

/// The fill of a check box, radio button or switch track while off: the sunken well, the state layer's press fill while
/// pressed, and the panel while disabled, so a disabled off control is an empty frame.
fn well(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Stateful, States};
    let colors = &cx.tokens.color;
    let (well, pressed, disabled) = (cx.color(colors.surface.sunken), cx.color(colors.state.pressed), cx.color(colors.state.disabled_fill));
    Stateful::new(well).off(States::new(well, well, pressed, disabled))
}

/// The fill of a check box, radio button or switch track while on: the accent of the [`ChoiceLook`], its pressed shade
/// while pressed, and `text.disabled` while disabled.
fn on_fill(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Stateful, States};
    let accent = &cx.tokens.color.accent;
    let (solid, pressed) = match cx.env::<ChoiceLook>() {
        ChoiceLook::Accent | ChoiceLook::Well => (accent.solid, accent.pressed),
        ChoiceLook::Strong => (accent.strong, accent.strong_pressed),
    };
    let (solid, pressed, disabled) = (cx.color(solid), cx.color(pressed), cx.color(cx.tokens.color.text.disabled));
    Stateful::new(solid).off(States::new(solid, solid, pressed, disabled))
}

/// The mark on the on fill (check, dash, dot): the text colour paired with the [`ChoiceLook`]'s accent, and the panel
/// while disabled, cut into the disabled box. On the bare well ([`ChoiceLook::Well`]) the mark is the normal ink, and
/// the disabled ink while disabled.
fn mark(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Stateful, States};
    let colors = &cx.tokens.color;
    let (mark, disabled) = match cx.env::<ChoiceLook>() {
        ChoiceLook::Accent => (colors.text.on_accent, colors.state.disabled_fill),
        ChoiceLook::Strong => (colors.text.on_strong, colors.state.disabled_fill),
        ChoiceLook::Well => (colors.text.normal, colors.text.disabled),
    };
    let (mark, disabled) = (cx.color(mark), cx.color(disabled));
    Stateful::new(mark).off(States::new(mark, mark, mark, disabled))
}

/// The edge of a bare well ([`ChoiceLook::Well`]) in either state: `line.control_edge`, a field's edge, `text.muted`
/// under the pointer and `line.divider` while disabled.
fn field_edge(cx: &crate::style::StyleCx<'_>) -> craft_theme::Stateful<crate::style::StyleColor> {
    use craft_theme::{Stateful, States};
    let colors = &cx.tokens.color;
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
