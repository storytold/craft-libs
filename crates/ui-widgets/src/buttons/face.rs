//! What a push or toggle button shows: a leading icon (or spinner), a label and a trailing icon, centred in the
//! button unless it aligns them to an edge, and the look parts the buttons share.

use super::{ActiveLook, ButtonFrame, ControlPlace, DefaultRing, GroupLevel, RibbonLook};
use crate::contract::{Component, Cx, MeasureCx, PaintUi, Styled as _};
use crate::list::ThumbAspect;
use crate::primitives::{HAlign, IconSpec, PaintShape, TextLayout, TextRun, Wrap};
use crate::style::{
    ComponentStyle as _, DataColor, FocusLook, GlyphRole, IconLook, StyleColor, StyleCx, SurfaceEdge, SurfaceKind, SurfaceLook, TextLook, TypeRole,
    UiTokens, VariantParts,
};
use craft_behavior::{Flow, Insets, Metrics, Proposal};
use craft_theme::{
    Contrast, Flags, Rgba, Stateful, States, Variant, contrast_ratio, identifiable_outline, non_text_contrast_min, over,
    variant::{Emphasis, Tone},
};
use egui::{CornerRadius, Rect, Vec2, pos2};

/// The sizes of a button's face besides those of its text and icon looks.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FaceLook {
    /// The side of a stacked face's leading icon (`stacked_side`).
    pub stacked_icon: f32,
    /// What the gap between the face's parts adds to the gap of the style's metrics ([`gap`](Self::gap)): in a toggle whose
    /// metrics are a square's or a tile's.
    pub extra_gap: f32,
    /// How far under a stacked face's leading icon the split button's parts meet.
    pub divide_gap: f32,
    /// Whether a stacked face lays its block out from its top (`stacked_lines`): in a ribbon.
    pub stacked_top: bool,
    /// The room of a trailing menu arrow where the ribbon sets one (`RibbonLook::arrow`); else the icon side.
    pub arrow: Option<f32>,
    /// Most characters a stacked ribbon label keeps on one line.
    pub one_line: usize,
    /// How far the busy spinner's arc sits inside its square.
    pub busy_inset: f32,
}

impl FaceLook {
    /// The gap between the parts of a face whose style has `metrics`, which the face paints and measures with.
    pub(crate) fn gap(&self, metrics: &Metrics) -> f32 {
        metrics.gap + self.extra_gap
    }

    /// The face sizes at the control size and in the place of `cx`.
    pub(crate) fn of(cx: &StyleCx<'_>) -> FaceLook {
        let control = cx.control();
        FaceLook {
            stacked_icon: stacked_side(cx.tokens, control.icon, cx.env::<ControlPlace>(), cx.env::<RibbonLook>()),
            extra_gap: 0.0,
            divide_gap: cx.tokens.space.gap.tight,
            stacked_top: stacked_lines(cx.env::<ControlPlace>()) > 0,
            arrow: arrow_room(cx.env::<ControlPlace>(), cx.env::<RibbonLook>()),
            one_line: one_line_chars(cx.env::<ControlPlace>(), cx.env::<RibbonLook>()),
            busy_inset: cx.tokens.space.gap.tight,
        }
    }
}

/// The label lines a stacked face keeps room for whatever its label, laying its block out from its top: two in a
/// ribbon, where the large buttons share one height and their icons one line, a one-line label leaving its second line
/// empty, as the ribbon's large buttons always did; none elsewhere, where the face is as high as its content.
fn stacked_lines(place: ControlPlace) -> usize {
    if place == ControlPlace::Ribbon { 2 } else { 0 }
}

/// The side of a stacked face's leading icon: the ribbon's large side where one is set (`RibbonLook`), else the
/// large icon, or the control's own icon when that is larger. The style and the measure both take it from here, so
/// the painted icon is the measured one.
pub(super) fn stacked_side(tokens: &UiTokens, control_icon: f32, place: ControlPlace, icons: RibbonLook) -> f32 {
    if place == ControlPlace::Ribbon && icons.large > 0 { f32::from(icons.large) } else { tokens.size.icon.lg.max(control_icon) }
}

/// The room a trailing menu arrow takes in a ribbon that sets one (`RibbonLook::arrow`).
pub(crate) fn arrow_room(place: ControlPlace, icons: RibbonLook) -> Option<f32> {
    (place == ControlPlace::Ribbon && icons.arrow > 0).then_some(f32::from(icons.arrow))
}

/// The most characters a stacked label keeps on one line, as the ribbon's large buttons always kept them: a longer
/// label breaks at the space nearest its middle.
pub(crate) const DEFAULT_ONE_LINE: usize = 10;

/// The ribbon's explicit line limit, or the framework's limit outside that placement.
fn one_line_chars(place: ControlPlace, look: RibbonLook) -> usize {
    if place == ControlPlace::Ribbon && look.one_line > 0 { usize::from(look.one_line) } else { DEFAULT_ONE_LINE }
}

/// The label and icon looks of the instance's variant: the variant's text colours at the control's icon side.
pub(super) fn ink(cx: &StyleCx<'_>) -> (TextLook, IconLook) {
    let color = cx.variant_look().text;
    (TextLook::new(TypeRole::Label, color.clone()), IconLook::new(super::small_icon(cx, cx.control().icon), color))
}

/// How a button lays out its icon and label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Arrangement {
    /// The icon beside the label; no label where the `GroupLevel` is `Compact`.
    #[default]
    Inline,
    /// The icon over a one- or two-line label.
    Stacked,
}

/// A text a face shows beside its label: its chord, or its detail line.
#[derive(Clone, Copy)]
pub(crate) struct Aside<'a> {
    pub text: &'a str,
    pub ink: &'a Stateful<StyleColor>,
}

/// What a face shows.
#[derive(Clone, Copy)]
pub(crate) struct FaceSpec<'a> {
    /// How the icon and label are laid out.
    pub arrangement: Arrangement,
    pub label: &'a str,
    /// The type role of the label; `None` for the label role.
    pub role: Option<TypeRole>,
    pub lead: Option<&'a IconSpec<'a>>,
    /// A picture in the leading icon's place, as high as the leading icon and this many times as wide. The face
    /// reserves its box and paints nothing there: the button shows the picture in that box (`lead_rect`).
    pub picture: Option<ThumbAspect>,
    pub trail: Option<&'a IconSpec<'a>>,
    /// A spinner takes the place of the leading icon, or of the label when there is no leading icon: the face keeps
    /// the slot empty and the button shows a `Spinner` there.
    pub loading: bool,
    /// The character of `label` underlined as its mnemonic.
    pub mnemonic: Option<usize>,
    /// Where the icons and the label sit along the area when it is wider than they are.
    pub align: HAlign,
    /// The command's chord, shown after the label of an inline face and dropped before the label elides.
    pub chord: Option<Aside<'a>>,
    /// A caption under the icon and label of an inline face, with its wrapping policy.
    pub detail: Option<(Aside<'a>, Wrap)>,
}

impl FaceSpec<'_> {
    fn run(&self) -> TextRun<'_> {
        let run = TextRun::mnemonic(self.label, self.mnemonic).elide();
        match self.role {
            Some(role) => run.role(role),
            None => run,
        }
    }

    /// Whether the face has a leading part: an icon or a picture.
    fn leads(&self) -> bool {
        self.lead.is_some() || self.picture.is_some()
    }

    /// The width of the leading part when it is `side` high: `side` for an icon, the picture's aspect of it for a
    /// picture, 0 without either.
    fn lead_width(&self, side: f32) -> f32 {
        match (self.picture, self.lead) {
            (Some(aspect), _) => aspect.of(side),
            (None, Some(_)) => side,
            (None, None) => 0.0,
        }
    }

    /// The width the leading part of `lead_side` and the trailing icon of `side` take together.
    fn icons_width(&self, lead_side: f32, side: f32) -> f32 {
        self.lead_width(lead_side) + if self.trail.is_some() { side } else { 0.0 }
    }

    /// The gaps between the parts that are shown.
    fn gaps(&self) -> usize {
        (usize::from(self.leads()) + usize::from(self.trail.is_some()) + usize::from(!self.label.is_empty())).saturating_sub(1)
    }

    /// The chord as a run: only after a label, and not while the face is busy. It keeps its left-to-right order under
    /// right-to-left, as `ChordText` lays a chord out.
    fn chord_run(&self) -> Option<TextRun<'_>> {
        self.chord.filter(|chord| !chord.text.is_empty() && !self.loading && !self.label.is_empty()).map(|chord| {
            let mut run = TextRun::new(chord.text).role(TypeRole::Caption);
            run.ltr = true;
            run
        })
    }

    pub(super) fn detail_run(&self) -> Option<TextRun<'_>> {
        self.detail.filter(|(detail, _)| !detail.text.is_empty()).map(|(detail, wrap)| TextRun::new(detail.text).role(TypeRole::Caption).wrap(wrap))
    }
}

/// Whether the chord, `chord` wide after a gap, fits with the whole label (`label` wide) and the icons and gaps (`fixed`)
/// in `room`: the chord is dropped before the label elides.
fn chord_fits(label: f32, chord: f32, fixed: f32, gap: f32, room: f32) -> bool {
    fixed + label + gap + chord <= room
}

/// How far the parts start from the reading start of a row with `free` room to spare.
fn lead_offset(align: HAlign, free: f32) -> f32 {
    match align {
        HAlign::Start => 0.0,
        HAlign::Center => free / 2.0,
        HAlign::End => free,
    }
}

/// The row of icons, label and chord, `row_height` tall: all of `area` without a detail line; with one `detail_height`
/// tall, the top of the block the two make, centred in `area`.
fn row_rect(area: Rect, row_height: f32, detail_height: Option<f32>, gap: f32) -> Rect {
    match detail_height {
        Some(detail) => {
            let block = row_height + gap + detail;
            Rect::from_min_size(pos2(area.min.x, area.center().y - block / 2.0), Vec2::new(area.width(), row_height))
        }
        None => area,
    }
}

impl<'a> FaceSpec<'a> {
    /// Whether the face drops its label under `level`: an inline face beside a leading icon in a compact group. The
    /// icon still shows and the label stays the accessible name and the tooltip. A stacked face keeps its label at
    /// every level, and a face without an icon keeps it, since nothing else would show.
    fn drops_label(&self, level: GroupLevel) -> bool {
        self.arrangement == Arrangement::Inline && level == GroupLevel::Compact && self.leads() && !self.label.is_empty()
    }

    /// The spec as the face shows it under `level`, with the label dropped where `drops_label` says.
    fn at(self, level: GroupLevel) -> FaceSpec<'a> {
        if self.drops_label(level) { FaceSpec { label: "", mnemonic: None, ..self } } else { self }
    }

    /// One line of a stacked label: `text` with its character `at` marked.
    fn line(&self, text: &'a str, at: Option<usize>) -> TextRun<'a> {
        let run = TextRun::mnemonic(text, at).elide();
        match self.role {
            Some(role) => run.role(role),
            None => run,
        }
    }

    /// The lines of a stacked label: broken where the label breaks its line itself (`"Page\nNumber"`, as the ribbon's
    /// large buttons name the break), else whole, or broken at its middle space when it has more than
    /// `one_line` characters (`DEFAULT_ONE_LINE` unless the ribbon sets a limit). The mnemonic stays on its character.
    fn lines(&self, one_line: usize) -> Vec<TextRun<'a>> {
        if self.label.is_empty() {
            return Vec::new();
        }
        let label = self.label;
        let whole = self.line(label, self.mnemonic);
        let split = match label.split_once('\n') {
            Some(lines) => Some(lines),
            None => middle_space(label).filter(|_| label.chars().count() > one_line).and_then(|at| label.split_at_checked(at)),
        };
        let Some((first, rest)) = split else { return vec![whole] };
        let (first, second) = (first.trim_end(), rest.trim_start());
        // A label that ends at its break keeps one line.
        if second.is_empty() {
            return vec![self.line(first, self.mnemonic.filter(|at| *at < first.chars().count()))];
        }
        // The characters before the second line: the first line and the spaces between.
        let skipped = label.chars().count() - second.chars().count();
        let (on_first, on_second) = match self.mnemonic {
            Some(at) if at < first.chars().count() => (Some(at), None),
            Some(at) if at >= skipped => (None, Some(at - skipped)),
            _ => (None, None),
        };
        vec![self.line(first, on_first), self.line(second, on_second)]
    }
}

/// The byte offset of the space nearest the middle of `label` by characters, where a two-line label breaks.
fn middle_space(label: &str) -> Option<usize> {
    let middle = label.chars().count() / 2;
    label.char_indices().enumerate().filter(|(_, (_, c))| *c == ' ').min_by_key(|(n, _)| n.abs_diff(middle)).map(|(_, (at, _))| at)
}

/// The width line `last` or not of a stacked face has in `room`: the last line leaves the trailing icon (a menu
/// button's chevron) its gap and `side`, so the chevron follows it.
fn line_room(spec: &FaceSpec<'_>, last: bool, room: f32, side: f32, gap: f32) -> f32 {
    if last && spec.trail.is_some() { (room - side - gap).max(0.0) } else { room.max(0.0) }
}

/// Where a stacked face's parts sit.
struct Stack {
    /// The content size: the widest row, and the rows' heights with the gap under the icon.
    size: Vec2,
    lead: Option<Rect>,
    /// Each line's text rect.
    lines: Vec<Rect>,
    trail: Option<Rect>,
}

/// Lays a stacked face out in `area` from its lines' sizes: the leading icon of `lead_side` (a picture that high)
/// centred at the top, a gap,
/// then each line centred under it, the trailing icon of `side` after the last line at its reading end (on a row of
/// its own when there is no line). The block is centred vertically, or sits at the area's top when `top`
/// (`FaceLook::stacked_top`); `size` is the block's.
fn stack(spec: &FaceSpec<'_>, sides: (f32, f32), gap: f32, lines: &[Vec2], area: Rect, rtl: bool, top: bool) -> Stack {
    let (lead_side, side) = sides;
    let trail = spec.trail.is_some();
    let last = lines.len().checked_sub(1);
    let mut rows: Vec<Vec2> = lines
        .iter()
        .enumerate()
        .map(|(i, line)| if trail && Some(i) == last { Vec2::new(line.x + gap + side, line.y.max(side)) } else { *line })
        .collect();
    if lines.is_empty() && trail {
        rows.push(Vec2::splat(side));
    }
    let icon = if spec.leads() { lead_side } else { 0.0 };
    let lead_width = spec.lead_width(lead_side);
    let under_icon = if spec.leads() && !rows.is_empty() { gap } else { 0.0 };
    let width = rows.iter().map(|row| row.x).fold(lead_width, f32::max);
    let size = Vec2::new(width, icon + under_icon + rows.iter().map(|row| row.y).sum::<f32>());
    let middle = area.center().x;
    let mut y = if top { area.top() } else { area.top() + (area.height() - size.y).max(0.0) / 2.0 };
    let lead = spec.leads().then(|| Rect::from_min_size(pos2(middle - lead_width / 2.0, y), Vec2::new(lead_width, lead_side)));
    y += icon + under_icon;
    let mut placed = Stack { size, lead, lines: Vec::new(), trail: None };
    for (i, row) in rows.iter().enumerate() {
        let band = Rect::from_min_size(pos2(middle - row.x / 2.0, y), *row);
        match lines.get(i) {
            Some(line) => {
                let (text, rest) = Flow::new(band, rtl).take_start(line.x);
                placed.lines.push(Rect::from_min_size(pos2(text.min.x, y + (row.y - line.y) / 2.0), *line));
                if trail && Some(i) == last {
                    let (icon, _) = rest.take_start(gap).1.take_start(side);
                    placed.trail = Some(Rect::from_center_size(icon.center(), Vec2::splat(side)));
                }
            }
            None => placed.trail = Some(band),
        }
        y += row.y;
    }
    placed
}

/// The sizes of a stacked face's `lines` as `measure` takes them: at their readable least for `Proposal::Min`, else
/// laid out in `room` (`line_room`).
fn stacked_sizes<C: Component>(cx: &MeasureCx<'_, C>, spec: &FaceSpec<'_>, lines: &[TextRun<'_>], room: f32, (side, gap): (f32, f32)) -> Vec<Vec2> {
    let count = lines.len();
    lines
        .iter()
        .enumerate()
        .map(|(i, run)| {
            if cx.proposal == Proposal::Min {
                cx.least(run).size()
            } else {
                cx.layout_at(run, line_room(spec, i + 1 == count, room, side, gap)).size()
            }
        })
        .collect()
}

/// The metrics of a button with a face: a button high (`StyleCx::button_height`), with the control's horizontal padding
/// at least the corner radius plus the gap, so the label and icons of a capsule clear its round ends.
pub(super) fn metrics(cx: &StyleCx<'_>, parts: &VariantParts) -> Metrics {
    let (control, height) = (cx.control(), cx.button_height());
    let round = f32::from(parts.radius.nw).min(height / 2.0);
    // The sides clear the corner round, so an edge never crosses the label. A ribbon's flat button has no edge at rest
    // (`ControlPlace::Ribbon`): its sides take the control's padding, as a ribbon's controls sit close.
    let side = if super::flat_in_ribbon(cx) { control.pad_x } else { control.pad_x.max(round + control.gap) };
    // A ribbon look's row height (`RibbonLook::row`) stands in for the button's.
    Metrics::new().padding(Insets::horizontal(side)).min_size(Vec2::new(0.0, super::row_height(cx, height))).gap(control.gap)
}

/// The metrics of a stacked face: `metrics`, with the control's gap above and below the stack, so its height is the
/// icon, the label lines and that padding, and never less than the control's height.
pub(super) fn stacked_metrics(cx: &StyleCx<'_>, parts: &VariantParts) -> Metrics {
    let gap = cx.control().gap;
    let mut metrics = metrics(cx, parts);
    metrics.padding.top = gap;
    metrics.padding.bottom = gap;
    metrics
}

/// The corners of a face that is a tile rather than a capsule (an icon face, a stacked face): an explicitly
/// full-radius variant keeps its resolved maximal corners; the other variants use the control corners.
fn tile_corners(cx: &StyleCx<'_>, parts: &VariantParts) -> CornerRadius {
    if cx.variant.resolve(cx.tokens).radius == craft_theme::RadiusStep::Full {
        parts.radius
    } else {
        UiTokens::corner(cx.tokens.shape.radius.control)
    }
}

/// The variant's parts for a face of `arrangement`. A stacked face takes the tile corners: a capsule's round ends would
/// cut into the icon and the label lines stacked between them.
pub(super) fn arranged_look(cx: &StyleCx<'_>, arrangement: Arrangement) -> VariantParts {
    arranged(cx, off_parts(cx), arrangement)
}

/// `parts` with the corners of a face of `arrangement`.
fn arranged(cx: &StyleCx<'_>, mut parts: VariantParts, arrangement: Arrangement) -> VariantParts {
    if arrangement == Arrangement::Stacked {
        parts.radius = tile_corners(cx, &parts);
    }
    parts
}

/// The parts of a face of `arrangement` that `tint` covers, and whether the tint stays inside their edge. At high contrast
/// it does where the tinted fill does not show on a panel; those parts then have an edge that shows, or a bevel.
pub(super) fn tinted_look(cx: &StyleCx<'_>, arrangement: Arrangement, tint: Rgba) -> (VariantParts, bool) {
    let mut parts = cx.variant_look();
    let fills = [Rgba::from(parts.fill.off.rest.egui()), tint];
    let inside = shows_bounds(cx) && fills.iter().any(|fill| fill.a() > 0) && !stands_out(cx, &fills);
    let own = parts.edge.as_ref().is_some_and(|edge| stands_out(cx, &[Rgba::from(edge.off.rest.egui())]));
    if inside && !own && !bevelled(cx) {
        parts = with_edge(cx, parts);
    }
    (arranged(cx, parts, arrangement), inside)
}

/// The variant's parts for a button that is off, with the edge `edged` gives them.
pub(super) fn off_parts(cx: &StyleCx<'_>) -> VariantParts {
    edged(cx, cx.variant_look())
}

/// Whether a face of `parts` has no edge at rest and a fill that does not show on a panel at high contrast. A face
/// without a fill is flat and has no bounds to show, and a plate in the ink of its host's fill reads on that fill.
pub(super) fn needs_edge(cx: &StyleCx<'_>, parts: &VariantParts) -> bool {
    let fill = Rgba::from(parts.fill.off.rest.egui());
    let bare = parts.edge.as_ref().is_none_or(|edge| edge.off.rest.egui().a() == 0);
    shows_bounds(cx) && bare && fill.a() > 0 && !stands_out(cx, &[fill])
}

/// Whether `fills`, painted one over the other on each surface a button stands on, make a color that shows on that
/// surface at high contrast.
fn stands_out(cx: &StyleCx<'_>, fills: &[Rgba]) -> bool {
    let least = non_text_contrast_min(Contrast::High);
    grounds(cx).into_iter().all(|ground| {
        let seen = fills.iter().fold(ground, |under, &fill| over(fill, under));
        contrast_ratio(seen, ground) >= least
    })
}

/// Whether high contrast sees to it that a button shows its bounds: on a panel. A row of a side menu shows bands in its
/// ink over the menu's own surface, and a button on its host's fill reads on that fill.
fn shows_bounds(cx: &StyleCx<'_>) -> bool {
    cx.contrast() == Contrast::High && !cx.on_fill() && cx.env::<ControlPlace>() != ControlPlace::SideMenu
}

/// Whether the variant is flat: a ghost, or a custom look with no fill or edge at rest.
fn flat(cx: &StyleCx<'_>) -> bool {
    match cx.variant {
        Variant::Look { emphasis, .. } => emphasis == Emphasis::Ghost,
        _ => {
            let variant = cx.variant.resolve(cx.tokens);
            matches!(cx.variant, Variant::Custom(_)) && variant.edge.is_none() && variant.fill.rest.a() == 0
        }
    }
}

/// Whether a bevel shows the button's bounds: the theme draws a raised surface with one, and the variant is not flat.
fn bevelled(cx: &StyleCx<'_>) -> bool {
    !flat(cx) && matches!(cx.surface(SurfaceKind::Raised).edge, SurfaceEdge::Bevel { .. })
}

/// The surfaces a button stands on.
fn grounds(cx: &StyleCx<'_>) -> [Rgba; 2] {
    let surface = &cx.tokens.color.surface;
    [surface.panel, surface.raised]
}

/// `parts` with an edge where they need one (`needs_edge`). A bevel already shows the bounds.
fn edged(cx: &StyleCx<'_>, parts: VariantParts) -> VariantParts {
    if needs_edge(cx, &parts) && !bevelled(cx) { with_edge(cx, parts) } else { parts }
}

/// `parts` with the neutral outline button's edge, moved in lightness where the theme's own color for it is too faint on
/// a panel. A disabled button keeps its own edge, or none.
fn with_edge(cx: &StyleCx<'_>, mut parts: VariantParts) -> VariantParts {
    if let Some(mut edge) = cx.with_variant(Variant::SECONDARY).variant_look().edge {
        let grounds = grounds(cx);
        let shown = |line: StyleColor| {
            // A translucent line shows as the color it makes on the panel, and that color is what has to stand out.
            let line = over(Rgba::from(line.egui()), grounds[0]);
            cx.color(identifiable_outline(line, line, &grounds, true))
        };
        let disabled = parts.edge.map_or(cx.color(Rgba::TRANSPARENT), |own| own.off.disabled);
        edge.off = States::new(shown(edge.off.rest), shown(edge.off.hover), shown(edge.off.pressed), disabled);
        parts.edge = Some(edge);
    }
    parts
}

/// `metrics` or `stacked_metrics`, by `arrangement`.
pub(super) fn metrics_of(cx: &StyleCx<'_>, parts: &VariantParts, arrangement: Arrangement) -> Metrics {
    match arrangement {
        Arrangement::Stacked => stacked_metrics(cx, parts),
        _ => metrics(cx, parts),
    }
}

/// The surface of a button from its variant: raised unless `flat`, the variant's fill and edge.
pub(super) fn surface(cx: &StyleCx<'_>, parts: &VariantParts) -> SurfaceLook {
    let mut look = SurfaceLook::new(parts.fill.clone()).radius(parts.radius);
    let flat = flat(cx);
    if !flat {
        look = look.kind(SurfaceKind::Raised).kind_down(SurfaceKind::Pressed);
    }
    // A variant without an edge draws none in any state: the kind's own edge would frame a disabled solid button, and
    // a border in a clear colour would still leave an anti-aliased trace at the corners.
    // A neutral outline or a filled tile takes the raised kind's edge (its bevel under a bevel theme); a toned outline
    // keeps its tone ring, which is the variant's identity, and so does every other variant.
    let kind_edge = matches!(cx.variant, Variant::Look { emphasis: Emphasis::Filled, .. })
        || matches!(cx.variant, Variant::Look { emphasis: Emphasis::Outline, tone: Tone::Neutral, .. });
    match parts.edge.clone() {
        Some(edge) if kind_edge && !flat => look.border(cx.kind_edge(SurfaceKind::Raised, edge), cx.tokens.stroke.thin).border_replaces_edge(),
        Some(edge) => look.border(edge, cx.tokens.stroke.thin).border_replaces_edge(),
        None => look.border_replaces_edge(),
    }
}

/// The part of `rect` inside the edge `surface` draws around the control, with `corners` that follow the edge's inner
/// curve: what is painted there does not cover the edge.
pub(super) fn inside_edge<C: Component>(
    ui: &PaintUi<'_>,
    cx: &Cx<'_, C>,
    surface: &SurfaceLook,
    (rect, corners): (Rect, CornerRadius),
) -> PaintShape {
    let inside = surface.content_rect(&ui.env.tokens, &cx.root_state(), cx.rect, cx.response.ctx.pixels_per_point());
    // Rounded down: a corner tighter than the edge's inner curve would lie over the edge.
    PaintShape::Rect(rect.intersect(inside), corners - ((cx.rect.width() - inside.width()) / 2.0 + 0.01).floor() as u8)
}

/// The surface of a push button with the default ring (`line.default_edge`) as `ring` asks: a ring at its edge with
/// the face inside it, in the disabled ink while disabled. `WhileFocused` shows it only on a push face in the standard
/// place, and only while focused. A clear ring (every theme but Classic) leaves the surface as it is.
pub(super) fn default_ring(cx: &StyleCx<'_>, look: SurfaceLook, ring: DefaultRing, frame: ButtonFrame) -> SurfaceLook {
    let edge = cx.tokens.color.line.default_edge;
    let push = frame == ButtonFrame::Face && cx.env::<ControlPlace>() == ControlPlace::Standard;
    if edge.a() == 0 || ring == DefaultRing::Never || (ring == DefaultRing::WhileFocused && !push) {
        return look;
    }
    let (edge, clear) = (cx.color(edge), cx.color(Rgba::TRANSPARENT));
    let shown = match ring {
        DefaultRing::Always => Stateful::new(edge).off(States::new(edge, edge, edge, cx.color(cx.tokens.color.text.disabled))),
        _ => Stateful::new(clear).when(Flags::FOCUSED, edge),
    };
    look.ring(shown, cx.tokens.stroke.thin)
}

/// The surface of a button that shows the on look while on: the variant's surface, with the on plate and edge in
/// place of its fill and edge while on, and a raised surface drawn pressed in while on.
pub(super) fn on_surface(cx: &StyleCx<'_>, off: &VariantParts, on: &VariantParts) -> SurfaceLook {
    let mut look = surface(cx, off);
    if look.kind.is_some() {
        look = look.kind_on(SurfaceKind::Pressed);
    }
    look.fill = off.fill.clone().on(on.fill.off);
    // At high contrast the on look's edge shows on a button without an edge while off. Until it is on, the edge is in the
    // color of an opaque fill, and clear around a translucent one, which a line in its color would darken.
    let bare = off.edge.is_none() && on.edge.is_some() && shows_bounds(cx) && !bevelled(cx);
    let own = off.edge.clone().or_else(|| {
        bare.then(|| if off.fill.off.rest.egui().a() == u8::MAX { off.fill.clone() } else { Stateful::new(cx.color(Rgba::TRANSPARENT)) })
    });
    if own.is_some() {
        look.border_width = cx.tokens.stroke.thin;
    }
    look.border = own.map(|edge| edge.on(on.edge.as_ref().map_or(on.fill.off, |edge| edge.off)));
    if cx.contrast() == Contrast::High {
        let clear = cx.color(Rgba::TRANSPARENT);
        look.inner = Some(Stateful::new(clear).on(States::new(clear, clear, clear, on.text.off.disabled)));
    }
    look
}

/// The on look `on` with what it wears while disabled at high contrast: no plate of its own, and the disabled ink on the
/// disabled fill, or the host's on a fill of its host. An on look without a plate keeps its clear fill.
fn quiet_while_disabled(cx: &StyleCx<'_>, mut on: VariantParts) -> VariantParts {
    if cx.contrast() != Contrast::High || on.fill.off.disabled.egui().a() == 0 {
        return on;
    }
    let colors = &cx.tokens.color;
    (on.fill.off.disabled, on.text.off.disabled) = if cx.on_fill() {
        (cx.color(Rgba::TRANSPARENT), cx.host_ink(cx.variant_look().text).off.disabled)
    } else {
        (cx.color(colors.state.disabled_fill), cx.color(colors.text.disabled))
    };
    on
}

/// The look of a button that shows only its icon: an icon button, or a toggle button that is `icon_only`.
#[non_exhaustive]
pub struct IconFace {
    /// The plate the icon sits on.
    pub surface: SurfaceLook,
    /// The square the face measures.
    pub metrics: Metrics,
    /// The glyph at the side of the scope's glyph role, in the on look's text colour while on.
    pub glyph: IconLook,
}

/// The icon-only look of the instance's variant: a square of the control height with control corners, as a ghost
/// button of the old look (a capsule would round the on plate), showing the on look while on. The scope's glyph role
/// sets the glyph's side and, in a rail, the quieter ink it rests in. An explicitly full-radius variant keeps its
/// resolved maximal corners; the other variants use the control corners.
pub fn icon_face(cx: &StyleCx<'_>) -> IconFace {
    // A lead slot's button is only its glyph, with no room for a plate: it shows on by lighting the glyph.
    let look = if cx.glyph_role() == GlyphRole::Lead { ActiveLook::Ink } else { cx.env::<ActiveLook>() };
    icon_face_on(cx, &active_parts(cx, look))
}

/// The on look of a button on a fill of its host (`StyleCx::on_fill`): the off look inverted, a plate in the host's ink
/// with the glyph in the ink that reads on that plate, whatever the host's fill is.
fn on_fill_parts(cx: &StyleCx<'_>) -> VariantParts {
    let off = cx.variant_look();
    let host = cx.host_ink(off.text.clone()).off;
    let (plate, disabled) = (host.rest, host.disabled);
    let (ink, disabled_ink) = (cx.ink_on(DataColor::new(plate.egui())), cx.ink_on(DataColor::new(disabled.egui())));
    VariantParts {
        fill: Stateful::new(plate).off(States::new(plate, plate, plate, disabled)),
        text: Stateful::new(ink).off(States::new(ink, ink, ink, disabled_ink)),
        edge: None,
        ..off
    }
}

/// The on plate, edge and ink of `look`. On a fill of its host a look that shows on in the accent takes `on_fill_parts`:
/// the accent may be that fill, and the off glyph there reads in the brighter ink.
pub(super) fn active_parts(cx: &StyleCx<'_>, look: ActiveLook) -> VariantParts {
    let parts = match look {
        ActiveLook::Accent | ActiveLook::Indicator | ActiveLook::Ink if cx.on_fill() => on_fill_parts(cx),
        ActiveLook::Accent => on_parts(cx),
        ActiveLook::Pressed => filled_parts(cx, cx.tokens.color.state.pressed, cx.tokens.color.text.normal),
        ActiveLook::Control => filled_parts(cx, cx.tokens.color.surface.control, cx.tokens.color.text.normal),
        ActiveLook::Inverted => filled_parts(cx, cx.tokens.color.surface.inverse, cx.tokens.color.text.on_inverse),
        ActiveLook::Solid => solid_parts(cx),
        ActiveLook::Indicator => VariantParts { text: cx.accent_indicator(), ..cx.variant_look() },
        ActiveLook::Ink => glyph_parts(cx, Some(cx.tokens.color.accent.text)),
        ActiveLook::Bare => glyph_parts(cx, None),
    };
    edged(cx, quiet_while_disabled(cx, parts))
}

/// [`icon_face`] with `on` as its on look in place of the place's (a toggle lit in its meaning's tone).
pub(crate) fn icon_face_on(cx: &StyleCx<'_>, on: &VariantParts) -> IconFace {
    let off = off_parts(cx);
    let (icon, text) = (&cx.tokens.size.icon, &cx.tokens.color.text);
    let (side, rest) = match cx.glyph_role() {
        GlyphRole::Tool | GlyphRole::Header => (icon.md, None),
        GlyphRole::LargeTool => (icon.lg, None),
        GlyphRole::ToolRail => (icon.lg, Some(text.muted)),
        GlyphRole::Transport => ((icon.md + icon.lg) / 2.0, Some(text.faint)),
        GlyphRole::PrimaryTransport => ((icon.md + icon.lg) / 2.0, Some(text.normal)),
        GlyphRole::PanelRail => (cx.glyph(), Some(text.faint)),
        GlyphRole::Compact | GlyphRole::Lead => (icon.glyph_sm, None),
        _ => (cx.glyph(), None),
    };
    let fixed = matches!(cx.glyph_role(), GlyphRole::Compact | GlyphRole::Lead);
    let side = if fixed { side } else { super::small_icon(cx, side) };
    // A lead slot's button is its glyph's square: the slot before a field's label is a glyph wide.
    let square = match cx.glyph_role() {
        GlyphRole::Lead => side,
        // A header's quick action stands its glyph and a control's padding on each side.
        GlyphRole::Header => side + 2.0 * cx.tokens.space.pad.control,
        // A transport's button is a header action's square, its larger glyph filling more of it.
        GlyphRole::Transport | GlyphRole::PrimaryTransport => icon.md + 2.0 * cx.tokens.space.pad.control,
        _ => super::row_height(cx, cx.control().height),
    };
    // A header's quick action is a tight gap wider than high, so neighbours an item apart stand 38 points apart
    // (FilmCraft's header pitch) where their faces keep the glyph's square.
    let header_room = if cx.glyph_role() == GlyphRole::Header { cx.tokens.space.gap.tight } else { 0.0 };
    let mut ink = off.text.clone();
    // On a fill of its host (a selected row) the glyph rests in the ink of that fill: a panel's quiet ink may not read there.
    if let Some(rest) = rest.filter(|_| !cx.on_fill()) {
        ink.off.rest = cx.color(rest);
    }
    let radius = tile_corners(cx, &off);
    IconFace {
        surface: on_surface(cx, &off, on).radius(radius),
        metrics: Metrics::new().min_size(Vec2::new(square + header_room, square)),
        glyph: IconLook::new(side, ink.on(on.text.off)),
    }
}

/// The look of a control that is on: the soft accent variant, its fill kept in every state but disabled at high contrast.
pub(super) fn on_parts(cx: &StyleCx<'_>) -> VariantParts {
    let soft = cx.with_variant(Variant::look(Emphasis::Soft, Tone::Accent)).variant_look();
    quiet_while_disabled(cx, VariantParts { fill: Stateful::new(cx.color(cx.tokens.color.accent.soft)), ..soft })
}

/// The on look of a switch lit in a status `tone` (`SwitchTones::Status`): the tone's solid fill and the ink the solid
/// variant of that tone writes on it, with no edge.
pub(super) fn tone_parts(cx: &StyleCx<'_>, tone: Tone) -> VariantParts {
    let soft = on_parts(cx);
    let solid = cx.with_variant(Variant::look(Emphasis::Solid, tone)).variant_look();
    let (fill, ink) = (solid.fill.off.rest, solid.text.off.rest);
    let text = Stateful::new(ink).off(States::new(ink, ink, ink, soft.text.off.disabled));
    edged(cx, quiet_while_disabled(cx, VariantParts { fill: Stateful::new(fill), text, edge: None, ..soft }))
}

/// The metrics of a labelled switch lit in a status tone (`SwitchTones::Status`): a small tile, a small control high
/// and at least as wide, its letter a small control's gap from each side, as audio editors draw a strip's M, S and R.
pub(super) fn tile_metrics(cx: &StyleCx<'_>) -> Metrics {
    let small = cx.control_of(craft_theme::ControlSize::Sm);
    Metrics::new().padding(Insets::horizontal(small.gap)).min_size(Vec2::splat(small.height)).gap(small.gap)
}

/// The on look of a labelled switch that lights only its glyph (`ActiveLook::Ink`) in a status `tone` under
/// `SwitchTones::Status`: its off face kept, the glyph in the tone's solid, as a player's labelled Record pill lights
/// its dot. The label keeps its colour ([`ToggleButton`](super::ToggleButton) writes it in the off ink).
pub(super) fn tone_glyph_parts(off: &VariantParts, cx: &StyleCx<'_>, tone: Tone) -> VariantParts {
    let lit = cx.color(tone_colors(cx, tone).solid);
    VariantParts { text: Stateful::new(lit).off(States::new(lit, lit, lit, off.text.off.disabled)), ..off.clone() }
}

/// The status colours of `tone`, the bad tone's for a tone that has none of its own.
fn tone_colors<'t>(cx: &'t StyleCx<'_>, tone: Tone) -> &'t craft_theme::StatusColors {
    match tone {
        Tone::Good => &cx.tokens.color.status.good,
        Tone::Warn => &cx.tokens.color.status.warn,
        Tone::Info => &cx.tokens.color.status.info,
        _ => &cx.tokens.color.status.bad,
    }
}

/// The icon face of an icon-only switch lit in a status `tone` (a transport's Record under `SwitchTones::Status`): no
/// plate, the glyph in the tone's quieter step at rest (its edge colour) and in its solid while on, as players light their
/// record dot.
pub(crate) fn tone_icon_face(cx: &StyleCx<'_>, tone: Tone) -> IconFace {
    let off = cx.variant_look();
    let colors = tone_colors(cx, tone);
    let (rest, lit) = (cx.color(colors.border), cx.color(colors.solid));
    let on = VariantParts {
        fill: off.fill.clone(),
        text: Stateful::new(lit).off(States::new(lit, lit, lit, off.text.off.disabled)),
        edge: None,
        ..off.clone()
    };
    let mut face = icon_face_on(cx, &on);
    face.glyph.color.off.rest = rest;
    face.glyph.color.off.hover = rest;
    face
}

/// The on look under `ActiveLook::Pressed`, `ActiveLook::Control` and `ActiveLook::Inverted`: `fill` with no edge, the
/// glyph in `ink`.
fn filled_parts(cx: &StyleCx<'_>, fill: craft_theme::Rgba, ink: craft_theme::Rgba) -> VariantParts {
    let soft = on_parts(cx);
    let (fill, ink) = (cx.color(fill), cx.color(ink));
    VariantParts { fill: Stateful::new(fill), text: Stateful::new(ink).off(States::new(ink, ink, ink, soft.text.off.disabled)), edge: None, ..soft }
}

/// The on look under `ActiveLook::Solid`: the solid accent variant's fill and text, with no edge.
fn solid_parts(cx: &StyleCx<'_>) -> VariantParts {
    VariantParts { edge: None, ..cx.with_variant(Variant::look(Emphasis::Solid, Tone::Accent)).variant_look() }
}

/// The on look under `ActiveLook::Ink` and `ActiveLook::Bare`: no fill and no edge, the glyph in `ink` while on, or
/// in the variant's own text colour.
fn glyph_parts(cx: &StyleCx<'_>, ink: Option<craft_theme::Rgba>) -> VariantParts {
    let off = cx.variant_look();
    let clear = cx.color(craft_theme::Rgba::TRANSPARENT);
    let text = match ink {
        Some(ink) => {
            let ink = cx.color(ink);
            Stateful::new(ink).off(States::new(ink, ink, ink, off.text.off.disabled))
        }
        None => off.text.clone(),
    };
    VariantParts { fill: Stateful::new(clear), text, edge: None, ..off }
}

/// The focus ring of a button.
pub(crate) fn focus(cx: &StyleCx<'_>) -> FocusLook {
    cx.focus_look()
}

/// The size of the face: its parts and the gaps between them, the detail line under them.
/// The chord is dropped before the label elides; the label then elides in the room the icons and gaps leave, so a
/// squeezed face is as wide as its room; at its least the label is at its readable least and the chord is dropped.
/// The group level comes from the env (`GroupLevel` is a style value, so the measurement is keyed on it): a compact
/// group's inline face measures without its label. `icon_side` is the icon side the style paints (`style.icon.side`),
/// so places that widen or shrink the icon (a side menu's large icon, a rack's caption line, a ribbon's small icon)
/// measure with the same fixed width they paint.
pub(crate) fn measure<C: Component>(cx: &MeasureCx<'_, C>, spec: &FaceSpec<'_>, icon_side: f32) -> Vec2 {
    measure_spaced(cx, spec, icon_side, cx.gap())
}

/// [`measure`] with `gap` between the parts that show, the gap the face paints with ([`FaceLook::gap`]), for a style whose
/// own metrics keep less: a toggle's square or tile.
pub(crate) fn measure_spaced<C: Component>(cx: &MeasureCx<'_, C>, spec: &FaceSpec<'_>, icon_side: f32, gap: f32) -> Vec2 {
    let spec = &spec.at(cx.env.get::<GroupLevel>());
    if spec.arrangement == Arrangement::Stacked {
        let side = arrow_room(cx.env.get::<ControlPlace>(), cx.env.get::<RibbonLook>()).unwrap_or(icon_side);
        let lead_side = stacked_side(cx.tokens, cx.icon(), cx.env.get::<ControlPlace>(), cx.env.get::<RibbonLook>());
        let lines = spec.lines(one_line_chars(cx.env.get::<ControlPlace>(), cx.env.get::<RibbonLook>()));
        let sizes = stacked_sizes(cx, spec, &lines, cx.room.unwrap_or(f32::INFINITY), (side, gap));
        let size = stack(spec, (lead_side, side), gap, &sizes, Rect::ZERO, false, false).size;
        // Room for the lines the place keeps (`stacked_lines`) under the icon, whatever the label's own count.
        let keep = stacked_lines(cx.env.get::<ControlPlace>());
        if keep <= lines.len() {
            return size;
        }
        let line = cx.layout_at(&spec.line("Ag", None), f32::INFINITY).size().y;
        // The style's own gap, not `gap`: a face without a label keeps the lines' room and nothing between it and its icon.
        let icon = if spec.leads() { lead_side + cx.gap() } else { 0.0 };
        return Vec2::new(size.x, size.y.max(icon + keep as f32 * line.max(if spec.trail.is_some() { side } else { 0.0 })));
    }
    let icon = icon_side;
    let trail = arrow_room(cx.env.get::<ControlPlace>(), cx.env.get::<RibbonLook>()).unwrap_or(icon);
    let fixed = spec.icons_width(icon, trail) + gap * spec.gaps() as f32;
    let detail = spec.detail_run();
    let wraps = detail.as_ref().is_some_and(|run| run.wrap == Wrap::Wrap);
    let room = cx.room.or_else(|| {
        if !wraps {
            return None;
        }
        let width = match cx.proposal {
            Proposal::Width(width) => width,
            Proposal::Size(size) => size.x,
            _ => return None,
        };
        let pad = cx.style.metrics().padding;
        width.is_finite().then(|| (width - pad.start - pad.end).max(0.0))
    });
    let room = room.unwrap_or(f32::INFINITY);
    let (text, chord) = if spec.label.is_empty() {
        (Vec2::ZERO, None)
    } else if cx.proposal == Proposal::Min {
        (cx.least(&spec.run()).size(), None)
    } else {
        let beside = spec.chord_run().and_then(|chord| {
            let label = cx.layout_at(&spec.run(), f32::INFINITY).size();
            let chord = cx.layout_at(&chord, f32::INFINITY).size();
            chord_fits(label.x, chord.x, fixed, gap, room).then_some((label, chord))
        });
        match beside {
            Some((label, chord)) => (Vec2::new(label.x, label.y.max(chord.y)), Some(chord.x)),
            None => (cx.layout_at(&spec.run(), (room - fixed).max(0.0)).size(), None),
        }
    };
    let row = Vec2::new(text.x + fixed + chord.map_or(0.0, |width| width + gap), text.y.max(icon));
    let Some(detail) = detail else { return row };
    let detail = if cx.proposal == Proposal::Min { cx.least(&detail).size() } else { cx.layout_at(&detail, room).size() };
    Vec2::new(row.x.max(detail.x), row.y + gap + detail.y)
}

/// `icon` in `color`, unless the spec names a colour of its own or asks for the accent ink: an icon that reads as a
/// state readout (a keyframe at the playhead) keeps the accent in every state of the control around it.
pub(super) fn tinted<'a>(icon: &IconSpec<'a>, color: StyleColor) -> IconSpec<'a> {
    let icon = icon.clone();
    if icon.color.is_some() || icon.ink == crate::style::Ink::Accent { icon } else { icon.color(color) }
}

/// The slots of the parts a face shows, placed in an area by the spec's alignment.
struct Slots {
    lead: Option<Rect>,
    text: Option<Rect>,
    chord: Option<Rect>,
    trail: Option<Rect>,
}

/// Places the leading icon (or picture) of `side` and the trailing icon of `trail`, a label `text_width` wide and the
/// chord of `chord` width after the label, with `gap` between them, in `area` by `spec.align`: the leading part at the
/// reading start, the trailing icon after the label. A face aligned to the reading start (a full-width face that names
/// an item, as a mixer's effect slot) keeps its trailing icon at the reading end, as a dropdown keeps its arrow,
/// whatever its label's length or with no label shown.
fn slots(spec: &FaceSpec<'_>, (side, trail): (f32, f32), gap: f32, text_width: f32, chord: Option<f32>, area: Rect, rtl: bool) -> Slots {
    if spec.align == HAlign::Start && spec.trail.is_some() {
        let (end, rest) = Flow::new(area, rtl).take_end(trail);
        let spec = FaceSpec { trail: None, ..*spec };
        let gaps = if spec.leads() || !spec.label.is_empty() { gap } else { 0.0 };
        let (_, rest) = rest.take_end(gaps);
        let (rest, _) = rest.take_start(f32::INFINITY);
        let mut slots = slots(&spec, (side, 0.0), gap, text_width, chord, rest, rtl);
        slots.trail = Some(end);
        return slots;
    }
    let width = spec.icons_width(side, trail) + gap * spec.gaps() as f32 + text_width + chord.map_or(0.0, |width| width + gap);
    let lead = lead_offset(spec.align, (area.width() - width).max(0.0));
    let (_, mut rest) = Flow::new(area, rtl).take_start(lead);
    let mut take = |extent: f32| {
        let (slot, next) = rest.take_start(extent);
        rest = next;
        slot
    };
    let mut slots = Slots { lead: None, text: None, chord: None, trail: None };
    let mut gapped = false;
    if spec.leads() {
        slots.lead = Some(take(spec.lead_width(side)));
        gapped = true;
    }
    if !spec.label.is_empty() {
        if gapped {
            take(gap);
        }
        slots.text = Some(take(text_width));
        gapped = true;
        if let Some(width) = chord {
            take(gap);
            slots.chord = Some(take(width));
        }
    }
    if spec.trail.is_some() {
        if gapped {
            take(gap);
        }
        slots.trail = Some(take(trail));
    }
    slots
}

/// The square an icon of `side` takes in `slot`, vertically centred in `area`.
fn icon_at(slot: Rect, area: Rect, side: f32) -> Rect {
    Rect::from_center_size(pos2(slot.center().x, area.center().y), Vec2::splat(side))
}

/// The top of a label in `area`: its baseline sits where the baseline of centred body text sits, the text of the
/// labels and fields beside a control, so a row of controls shares one baseline whatever the label's own role.
fn text_top(draw: &crate::primitives::Draw<'_>, area: Rect, text: &crate::primitives::TextLayout) -> f32 {
    let body = draw.layout(&TextRun::new("x").role(TypeRole::Body), f32::INFINITY);
    area.center().y - body.size().y / 2.0 + body.first_baseline - text.first_baseline
}

/// Paints the face in `area`, placed by `spec.align`: the leading icon at the reading start, the trailing icon at the
/// reading end, the chord after the label when it fits beside the whole label, the detail line centred in `area` with
/// them as one block. A face that drops its label (`FaceSpec::drops_label`) says so in the paint record, so the
/// tooltip shows the label. Returns where the busy spinner of a loading face goes.
pub(crate) fn paint<C: Component>(
    ui: &PaintUi<'_>,
    cx: &Cx<'_, C>,
    ink: (&TextLook, &IconLook),
    look: &FaceLook,
    spec: &FaceSpec<'_>,
    area: Rect,
) -> Option<Rect> {
    let level = cx.env.get::<GroupLevel>();
    if spec.drops_label(level) {
        ui.draw().drop_label();
    }
    let spec = &spec.at(level);
    if spec.arrangement == Arrangement::Stacked {
        return paint_stacked(ui, cx, ink, look, spec, area);
    }
    let (text_look, icon_look) = ink;
    let (text_color, icon_color, side) = (cx.resolve(&text_look.color), cx.resolve(&icon_look.color), icon_look.side);
    let draw = ui.draw();
    let trail_side = look.arrow.unwrap_or(side);
    let gap = look.gap(&cx.style.metrics());
    let fixed = spec.icons_width(side, trail_side) + gap * spec.gaps() as f32;
    let run = spec.run().color(text_color);
    let ink_of = |aside: Option<Aside<'_>>| aside.map_or(text_color, |aside| cx.resolve(aside.ink));
    let beside = spec.chord_run().and_then(|chord| {
        let label = draw.layout(&run, f32::INFINITY);
        let chord = draw.layout(&chord.color(ink_of(spec.chord)), f32::INFINITY);
        chord_fits(label.size().x, chord.size().x, fixed, gap, area.width()).then_some((label, chord))
    });
    let (text, chord) = match beside {
        Some((label, chord)) => (Some(label), Some(chord)),
        None if spec.label.is_empty() => (None, None),
        None => (Some(draw.layout(&run, (area.width() - fixed).max(0.0))), None),
    };
    let detail = spec.detail_run().map(|detail| draw.layout(&detail.color(ink_of(spec.detail.map(|(detail, _)| detail))), area.width()));
    let height = |layout: &Option<TextLayout>| layout.as_ref().map_or(0.0, |layout| layout.size().y);
    let row = row_rect(area, height(&text).max(height(&chord)).max(side), detail.as_ref().map(|detail| detail.size().y), gap);
    let rtl = cx.flow.is_rtl();
    let text_width = text.as_ref().map_or(0.0, |text| text.size().x);
    let slots = slots(spec, (side, trail_side), gap, text_width, chord.as_ref().map(|chord| chord.size().x), row, rtl);
    if let (Some(lead), Some(slot)) = (spec.lead, slots.lead)
        && !spec.loading
    {
        draw.icon(icon_at(slot, row, side), &tinted(lead, icon_color));
    }
    if let (Some(text), Some(slot)) = (&text, slots.text)
        && !(spec.loading && !spec.leads())
    {
        draw.galley(pos2(slot.min.x, text_top(&draw, row, text)), text);
    }
    if let (Some(chord), Some(slot)) = (&chord, slots.chord) {
        draw.galley(pos2(slot.min.x, text_top(&draw, row, chord)), chord);
    }
    if let (Some(trail), Some(slot)) = (spec.trail, slots.trail) {
        draw.icon(icon_at(slot, row, trail_side), &tinted(trail, icon_color));
    }
    if let Some(detail) = &detail {
        let width = detail.size().x;
        let (_, rest) = Flow::new(area, rtl).take_start(lead_offset(spec.align, (area.width() - width).max(0.0)));
        let (slot, _) = rest.take_start(width);
        draw.galley(pos2(slot.min.x, row.max.y + gap), detail);
    }
    let busy = if spec.leads() { slots.lead } else { slots.text };
    busy.filter(|_| spec.loading).map(|slot| icon_at(slot, row, side))
}

/// Paints a stacked face in `area` (`stack`): the leading icon over the label's lines, the trailing icon after the
/// last line. A loading face leaves the leading icon's slot (the label's, without an icon) to the spinner, and returns
/// it.
fn paint_stacked<C: Component>(
    ui: &PaintUi<'_>,
    cx: &Cx<'_, C>,
    ink: (&TextLook, &IconLook),
    look: &FaceLook,
    spec: &FaceSpec<'_>,
    area: Rect,
) -> Option<Rect> {
    let (text_look, icon_look) = ink;
    let (text_color, icon_color) = (cx.resolve(&text_look.color), cx.resolve(&icon_look.color));
    let side = look.arrow.unwrap_or(icon_look.side);
    let gap = look.gap(&cx.style.metrics());
    let draw = ui.draw();
    let lines = spec.lines(look.one_line);
    let colored: Vec<TextRun<'_>> = lines.into_iter().map(|run| run.color(text_color)).collect();
    let count = colored.len();
    let layouts: Vec<TextLayout> =
        colored.iter().enumerate().map(|(i, run)| draw.layout(run, line_room(spec, i + 1 == count, area.width(), side, gap))).collect();
    let sizes: Vec<Vec2> = layouts.iter().map(TextLayout::size).collect();
    let placed = stack(spec, (look.stacked_icon, side), gap, &sizes, area, cx.flow.is_rtl(), look.stacked_top);
    if let (Some(lead), Some(slot)) = (spec.lead, placed.lead)
        && !spec.loading
    {
        draw.icon(slot, &tinted(lead, icon_color));
    }
    if !(spec.loading && !spec.leads()) {
        for (text, slot) in layouts.iter().zip(&placed.lines) {
            draw.galley(slot.min, text);
        }
    }
    if let (Some(trail), Some(slot)) = (spec.trail, placed.trail) {
        draw.icon(slot, &tinted(trail, icon_color));
    }
    let busy = placed.lead.or(placed.lines.first().copied());
    busy.filter(|_| spec.loading).map(|slot| Rect::from_center_size(slot.center(), Vec2::splat(side)))
}

/// A stacked face placed in `area` as `paint_stacked` places it, its lines laid out for `area`'s width.
fn stacked_in<C: Component>(cx: &MeasureCx<'_, C>, spec: &FaceSpec<'_>, look: &FaceLook, side: f32, area: Rect, rtl: bool) -> Stack {
    let gap = look.gap(&cx.style.metrics());
    let lines = spec.lines(look.one_line);
    let count = lines.len();
    let sizes: Vec<Vec2> =
        lines.iter().enumerate().map(|(i, run)| cx.layout_at(run, line_room(spec, i + 1 == count, area.width(), side, gap)).size()).collect();
    stack(spec, (look.stacked_icon, side), gap, &sizes, area, rtl, look.stacked_top)
}

/// Where a stacked split button's parts meet in `area`: halfway down the gap under the face's leading icon, so the
/// icon is the main part and the label and its chevron are the arrow part. Without an icon the parts meet at the
/// content's top: the whole face is the arrow part.
pub(super) fn stacked_divide<C: Component>(cx: &MeasureCx<'_, C>, spec: &FaceSpec<'_>, look: &FaceLook, side: f32, area: Rect) -> f32 {
    let spec = &spec.at(cx.env.get::<GroupLevel>());
    match stacked_in(cx, spec, look, side, area, false).lead {
        Some(lead) => lead.bottom() + look.divide_gap,
        None => area.top(),
    }
}

/// Where the busy spinner of a loading face goes: the square of the icon side in the leading icon's slot, or in the
/// label's slot when there is no leading icon. `None` when the face has neither.
pub(super) fn spinner_rect<C: Component>(
    cx: &MeasureCx<'_, C>,
    spec: &FaceSpec<'_>,
    look: &FaceLook,
    side: f32,
    area: Rect,
    rtl: bool,
) -> Option<Rect> {
    let spec = &spec.at(cx.env.get::<GroupLevel>());
    if spec.arrangement == Arrangement::Stacked {
        let placed = stacked_in(cx, spec, look, side, area, rtl);
        return match placed.lead {
            Some(lead) => Some(Rect::from_center_size(lead.center(), Vec2::splat(lead.height()))),
            None => placed.lines.first().map(|line| Rect::from_center_size(line.center(), Vec2::splat(side))),
        };
    }
    let (slots, row) = inline_slots(cx, spec, look, side, area, rtl);
    let slot = if spec.leads() { slots.lead } else { slots.text }?;
    Some(icon_at(slot, row, side))
}

/// The slots of an inline face in `area` as `paint` places them, and the row of icons, label and chord they sit on:
/// the chord beside the whole label when it fits, else the label laid out in the room the icons and gaps leave.
fn inline_slots<C: Component>(cx: &MeasureCx<'_, C>, spec: &FaceSpec<'_>, look: &FaceLook, side: f32, area: Rect, rtl: bool) -> (Slots, Rect) {
    let (trail, gap) = (look.arrow.unwrap_or(side), look.gap(&cx.style.metrics()));
    let fixed = spec.icons_width(side, trail) + gap * spec.gaps() as f32;
    let beside = spec.chord_run().and_then(|chord| {
        let label = cx.layout_at(&spec.run(), f32::INFINITY).size();
        let chord = cx.layout_at(&chord, f32::INFINITY).size();
        chord_fits(label.x, chord.x, fixed, gap, area.width()).then_some((label, chord))
    });
    let (text, chord) = match beside {
        Some((label, chord)) => (label, Some(chord)),
        None if spec.label.is_empty() => (Vec2::ZERO, None),
        None => (cx.layout_at(&spec.run(), (area.width() - fixed).max(0.0)).size(), None),
    };
    let detail = spec.detail_run().map(|detail| cx.layout_at(&detail, area.width()).size().y);
    let row = row_rect(area, text.y.max(chord.map_or(0.0, |chord| chord.y)).max(side), detail, gap);
    (slots(spec, (side, trail), gap, text.x, chord.map(|chord| chord.x), row, rtl), row)
}

/// The box of the face's leading part in `area`, as `paint` places it: the leading icon's square, or the picture's
/// box, as high as the leading icon and its aspect times as wide. `None` when the face has neither.
pub(super) fn lead_rect<C: Component>(cx: &MeasureCx<'_, C>, spec: &FaceSpec<'_>, look: &FaceLook, side: f32, area: Rect, rtl: bool) -> Option<Rect> {
    let spec = &spec.at(cx.env.get::<GroupLevel>());
    if spec.arrangement == Arrangement::Stacked {
        return stacked_in(cx, spec, look, look.arrow.unwrap_or(side), area, rtl).lead;
    }
    let (slots, row) = inline_slots(cx, spec, look, side, area, rtl);
    let slot = slots.lead?;
    Some(Rect::from_center_size(pos2(slot.center().x, row.center().y), Vec2::new(slot.width(), side)))
}
