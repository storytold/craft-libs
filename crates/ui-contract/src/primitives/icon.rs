//! `IconSpec`: an icon to paint, and the icon sets a theme's icon pack picks among.

use super::Draw;
use super::svg_set;
use super::textures::TextureCache;
use crate::contract::{MemoKey, MemoProps};
use crate::style::{AddedDrawing, DataColor, Ink, StyleColor, UiTokens, ink_color, log_once};
use craft_behavior::IconId;
use craft_i18n::Direction;
use craft_theme::{IconPackId, Srgba};
use egui::emath::GuiRounding as _;
use egui::{Color32, Painter, Rect, Vec2, pos2, vec2};
use std::any::Any;
use std::sync::Arc;

pub use super::svg_set::IconSet;

/// Whether a directional icon flips under right-to-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum Mirror {
    /// Flips a directional icon under right-to-left.
    #[default]
    Auto,
    /// Never flips.
    Never,
}

/// A value glyph: an icon drawn from a value. It is `Sync` because container props that show one are kept with a
/// body's measurement in layout memory. It is props ([`MemoProps`]): an icon keys a memoized view by the glyph's type,
/// then by what the glyph feeds, so a glyph owns what it draws from (`'static`).
pub trait Glyph: Any + MemoProps + Sync {
    /// Whether the glyph has a reading direction (an arrow) and so flips under right-to-left.
    fn directional(&self) -> bool {
        false
    }

    /// Paints the glyph into `rect` in `color`, with the strokes of `tokens`. `mirrored` is set when a directional
    /// glyph is painted under right-to-left: the glyph draws itself flipped.
    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, mirrored: bool);

    /// Paints the glyph into `rect` in `color` with `draw`, the content painter of the component that shows the icon
    /// ([`Draw::icon`](super::Draw::icon)). A glyph that lays out text implements it, so the text is a
    /// [`TextRun`](super::TextRun) in the theme's fonts. The default calls [`paint`](Self::paint) with the painter and
    /// tokens `draw` paints with. [`paint_icon`] has no `Draw`, so it always calls `paint`.
    fn paint_draw(&self, draw: &Draw<'_>, rect: Rect, color: Color32, mirrored: bool) {
        let (painter, tokens) = draw.painter_and_tokens();
        self.paint(painter, tokens, rect, color, mirrored);
    }
}

/// Where an icon's drawing comes from.
#[derive(Clone)]
#[non_exhaustive]
pub enum IconSource<'a> {
    /// An SVG-set or tool icon, by its egui-free key.
    Svg(IconId),
    /// A value glyph.
    Glyph(&'a (dyn Glyph + 'static)),
    /// A colour from data, painted as a swatch (a guide colour, a matte colour); `None` paints the empty swatch of a
    /// colour the theme decides.
    Swatch(Option<Srgba>),
    /// A swatch with a diagonal mark for an explicit choice of no colour.
    NoColorSwatch,
    /// A colour from data painted as a round swatch, a circle as wide as the icon's square (a label colour); `None`
    /// paints the sunken round well with the muted dash, for a colour the theme decides or a mixed one.
    DiscSwatch(Option<Srgba>),
    /// A round swatch with a diagonal mark for an explicit choice of no colour, beside [`DiscSwatch`](Self::DiscSwatch)
    /// rows.
    NoColorDisc,
    /// A filled circle as wide as the icon's square, in the spec's colour or ink (`IconSpec::data_color` for a colour
    /// from data).
    Disc,
    /// A letter in an outlined box, in the spec's colour or ink: the icon of something that has none, from the first
    /// letter of its name. Painted by [`Draw::icon`](super::Draw::icon) as text, in the theme's fonts.
    Initial(char),
    /// The mark of a cursor badge, painted by the cursor-badge painter in the spec's colour or ink.
    Mark(craft_behavior::CursorBadge),
}

/// By variant, then what it draws: a glyph by its type, then by what it feeds.
impl MemoProps for IconSource<'_> {
    fn key(&self, key: &mut MemoKey) {
        match self {
            IconSource::Svg(id) => {
                key.write_u32(0);
                id.key(key);
            }
            IconSource::Glyph(glyph) => {
                key.write_u32(1);
                let any: &dyn Any = *glyph;
                key.feed_hash(&any.type_id());
                glyph.key(key);
            }
            IconSource::Swatch(color) => {
                key.write_u32(2);
                color.key(key);
            }
            IconSource::Disc => key.write_u32(3),
            IconSource::NoColorSwatch => key.write_u32(6),
            IconSource::DiscSwatch(color) => {
                key.write_u32(7);
                color.key(key);
            }
            IconSource::NoColorDisc => key.write_u32(8),
            IconSource::Initial(letter) => {
                key.write_u32(4);
                letter.key(key);
            }
            IconSource::Mark(badge) => {
                key.write_u32(5);
                key.feed_hash(badge);
            }
        }
    }
}

impl std::fmt::Debug for IconSource<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IconSource::Svg(id) => f.debug_tuple("Svg").field(id).finish(),
            IconSource::Glyph(_) => f.write_str("Glyph(..)"),
            IconSource::Swatch(color) => f.debug_tuple("Swatch").field(color).finish(),
            IconSource::Disc => f.write_str("Disc"),
            IconSource::NoColorSwatch => f.write_str("NoColorSwatch"),
            IconSource::DiscSwatch(color) => f.debug_tuple("DiscSwatch").field(color).finish(),
            IconSource::NoColorDisc => f.write_str("NoColorDisc"),
            IconSource::Initial(letter) => f.debug_tuple("Initial").field(letter).finish(),
            IconSource::Mark(badge) => f.debug_tuple("Mark").field(badge).finish(),
        }
    }
}

/// Two sources are equal when they name the same SVG icon, hold the same glyph object or the same swatch colour.
impl PartialEq for IconSource<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (IconSource::Svg(a), IconSource::Svg(b)) => a == b,
            (IconSource::Glyph(a), IconSource::Glyph(b)) => std::ptr::addr_eq(*a, *b),
            (IconSource::Swatch(a), IconSource::Swatch(b)) | (IconSource::DiscSwatch(a), IconSource::DiscSwatch(b)) => a == b,
            (IconSource::Disc, IconSource::Disc)
            | (IconSource::NoColorSwatch, IconSource::NoColorSwatch)
            | (IconSource::NoColorDisc, IconSource::NoColorDisc) => true,
            (IconSource::Initial(a), IconSource::Initial(b)) => a == b,
            (IconSource::Mark(a), IconSource::Mark(b)) => a == b,
            _ => false,
        }
    }
}

/// An icon to paint.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
pub struct IconSpec<'a> {
    /// The drawing.
    pub source: IconSource<'a>,
    /// The ink the icon reads in.
    pub ink: Ink,
    /// A colour a style resolved from the state set (hover, disabled, tone); it replaces the ink's colour.
    pub color: Option<StyleColor>,
    /// Mirroring under right-to-left.
    pub mirror: Mirror,
    /// A data-colour mark on the icon: a dot at the bottom-trailing corner (see [`badge`](Self::badge)) or a bar across
    /// the bottom (see [`with_mark`](Self::with_mark)).
    pub badge: Option<IconMark>,
}

/// A data-colour mark on an icon.
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum IconMark {
    /// A dot at the icon's bottom-trailing corner, ringed in the icon's colour.
    Dot(DataColor),
    /// A bar across the bottom of the icon square, inside it; `weight` is its thickness in points, else `StrokeWidth::Thick`.
    #[non_exhaustive]
    Bar {
        /// The bar's colour.
        color: DataColor,
        /// The thickness in points; `None` takes `StrokeWidth::Thick`.
        weight: Option<f32>,
    },
}

impl IconMark {
    /// A bar of `color` with the default thickness.
    pub const fn bar(color: DataColor) -> Self {
        IconMark::Bar { color, weight: None }
    }

    /// A bar of `color` `weight` points thick.
    pub const fn weighted_bar(color: DataColor, weight: f32) -> Self {
        IconMark::Bar { color, weight: Some(weight) }
    }
}

impl<'a> IconSpec<'a> {
    /// An icon of the SVG set or a tool icon, in the panel ink.
    pub fn svg(id: IconId) -> Self {
        IconSpec { source: IconSource::Svg(id), ink: Ink::OnPanel, color: None, mirror: Mirror::Auto, badge: None }
    }

    /// An icon whose glyph is the mark of the cursor `badge` (the plus or minus drawn at the cursor), painted by the
    /// one cursor-badge painter.
    pub fn mark(badge: craft_behavior::CursorBadge) -> IconSpec<'a> {
        IconSpec { source: IconSource::Mark(badge), ink: Ink::OnPanel, color: None, mirror: Mirror::Auto, badge: None }
    }

    /// An icon of `glyph` in the panel ink.
    pub fn glyph(glyph: &'a (dyn Glyph + 'static)) -> Self {
        IconSpec { source: IconSource::Glyph(glyph), ink: Ink::OnPanel, color: None, mirror: Mirror::Auto, badge: None }
    }

    /// A swatch of `color`, painted as [`Draw::swatch_well`](super::Draw::swatch_well) paints a well.
    pub fn swatch(color: Srgba) -> Self {
        IconSpec { source: IconSource::Swatch(Some(color)), ink: Ink::OnPanel, color: None, mirror: Mirror::Never, badge: None }
    }

    /// The empty swatch of a colour the theme decides (a "Default" pasteboard colour): it keeps a swatch's place, so
    /// the labels after a column of swatches line up.
    pub fn empty_swatch() -> Self {
        IconSpec { source: IconSource::Swatch(None), ..IconSpec::swatch(Srgba::rgb(0.0, 0.0, 0.0)) }
    }

    /// A swatch crossed by a diagonal to show an explicit choice of no colour.
    pub fn no_color_swatch() -> Self {
        IconSpec { source: IconSource::NoColorSwatch, ..IconSpec::empty_swatch() }
    }

    /// A round swatch of `color`: a circle as wide as the icon's square, its well painted as
    /// [`Draw::swatch_disc_well`](super::Draw::swatch_disc_well) paints one, with an edge in the panel ink.
    pub fn disc_swatch(color: Srgba) -> Self {
        IconSpec { source: IconSource::DiscSwatch(Some(color)), ..IconSpec::swatch(color) }
    }

    /// A round swatch crossed by a diagonal to show an explicit choice of no colour, the no-colour row beside
    /// [`disc_swatch`](Self::disc_swatch) rows.
    pub fn no_color_disc() -> Self {
        IconSpec { source: IconSource::NoColorDisc, ..IconSpec::empty_swatch() }
    }

    /// The first letter of `name` in capitals, in an outlined box, in the panel ink: the icon of something that has
    /// none. A blank name shows an empty box.
    pub fn initial(name: &str) -> Self {
        let letter = name.trim_start().chars().next().map_or(' ', |first| first.to_uppercase().next().unwrap_or(first));
        IconSpec { source: IconSource::Initial(letter), ink: Ink::OnPanel, color: None, mirror: Mirror::Never, badge: None }
    }

    /// A filled circle in the panel ink, or in the colour [`color`](Self::color) or [`data_color`](Self::data_color)
    /// sets (a status dot, a person's dot).
    pub fn disc() -> Self {
        IconSpec { source: IconSource::Disc, ink: Ink::OnPanel, color: None, mirror: Mirror::Never, badge: None }
    }

    /// Sets the ink.
    pub fn ink(mut self, ink: Ink) -> Self {
        self.ink = ink;
        self
    }

    /// Sets the colour, in place of the ink's.
    pub fn color(mut self, color: StyleColor) -> Self {
        self.color = Some(color);
        self
    }

    /// Sets the colour from data, in place of the ink's: an icon drawn in document content (an annotation pictogram),
    /// whose colour belongs to the document and not to a state. It fills the colour slot of [`color`](Self::color), so
    /// a style that resolves a colour for an icon without one leaves it.
    pub fn data_color(mut self, color: DataColor) -> Self {
        self.color = Some(StyleColor(color.0));
        self
    }

    /// Sets the mirroring.
    pub fn mirror(mut self, mirror: Mirror) -> Self {
        self.mirror = mirror;
        self
    }

    /// Adds a dot of `color` at the bottom-trailing corner of an SVG or glyph icon, ringed in the icon's colour: the
    /// tone a point picker sets. The dot is a data colour (`Draw::data_fill`); the ring follows the icon's colour.
    pub fn badge(mut self, color: DataColor) -> Self {
        self.badge = Some(IconMark::Dot(color));
        self
    }

    /// Puts `mark` on the icon in place of any mark it has.
    pub fn with_mark(mut self, mark: IconMark) -> Self {
        self.badge = Some(mark);
        self
    }
}

impl IconSpec<'_> {
    /// The colour the spec names, else its ink's colour: what the glyph, a swatch's edge and the badge's ring paint in.
    pub(crate) fn color_in(&self, tokens: &UiTokens) -> Color32 {
        self.color.map_or_else(|| ink_color(tokens, self.ink), StyleColor::egui)
    }
}

impl From<IconId> for IconSpec<'_> {
    fn from(id: IconId) -> Self {
        IconSpec::svg(id)
    }
}

impl crate::runtime::drag::NameBeside {
    /// Puts `icon` before the name; `None` shows the name alone.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Option<IconSpec<'static>>>) -> Self {
        self.icon = icon.into().map(crate::runtime::drag::ChipIcon::new);
        self
    }

    /// The icon before the name, which [`icon`](Self::icon) set.
    pub(crate) fn icon_spec(&self) -> Option<&IconSpec<'static>> {
        self.icon.as_ref().and_then(|icon| icon.get::<IconSpec<'static>>())
    }
}

/// Whether the built-in catalog or a registered app icon set has an icon named `id`.
pub fn has_icon(id: &IconId) -> bool {
    svg_set::lookup(id.name(), &crate::style::Icons::default()).is_some()
}

/// Whether the catalog, a registered app set, or the runtime icons in `tokens` supply `id` for a column header.
pub(crate) fn draws_icon(tokens: &UiTokens, id: &IconId) -> bool {
    has_icon(id) || tokens.icons().added_drawing(id.name()).is_some()
}

/// The names of the built-in catalog's icons, sorted; app icon sets registered with [`register_app_icons`](super::register_app_icons) are not
/// listed.
pub fn icon_names() -> &'static [&'static str] {
    svg_set::names()
}

/// Whether the catalog marks `id` as directional: it flips under right-to-left, and so does a library pack's drawing
/// of it. App icons never flip.
pub fn is_directional(id: &IconId) -> bool {
    svg_set::is_directional(id.name())
}

/// The app's own icon in place of the shared icon `name`: that of a scope's list, else that of a list for the whole app
/// where the theme's icons have no drawing of their own. With the name it is found under.
fn own_icon(icons: &crate::style::Icons, name: &str) -> Option<(&'static str, svg_set::Entry)> {
    listed(icons, &icons.own.scopes, name).or_else(|| listed(icons, &icons.own.app, name).filter(|_| !svg_set::theme_draws(name, icons)))
}

/// The app's own icon in place of the [mark](crate::style::marks) `name`, which no theme draws, with the name it is found
/// under.
fn own_mark(icons: &crate::style::Icons, name: &str) -> Option<(&'static str, svg_set::Entry)> {
    listed(icons, &icons.own.scopes, name).or_else(|| listed(icons, &icons.own.app, name))
}

/// The icon that `lists` give in place of the icon or mark `name`: that of the last list whose icon there is. A name that
/// is no icon is logged the first time and passed over.
fn listed(icons: &crate::style::Icons, lists: &[&crate::style::OwnIcons], name: &str) -> Option<(&'static str, svg_set::Entry)> {
    lists.iter().rev().filter_map(|list| list.of(name)).find_map(|own| {
        let entry = svg_set::lookup(own, icons);
        if entry.is_none() {
            log_once(format!("own-icon:{own}"), || log::error!("own icon {own:?} is not in the catalog"));
        }
        entry.map(|entry| (own, entry))
    })
}

/// Paints the app's own icon for the [mark](crate::style::marks) `name` centred in the square of `rect`'s shorter side,
/// in the one colour `color`, flipped when `mirrored`; `false` when the app gave none, so the caller draws the shared
/// mark.
pub fn paint_own_mark(painter: &Painter, tokens: &UiTokens, rect: Rect, name: &'static str, color: Color32, mirrored: bool) -> bool {
    let Some((own, entry)) = own_mark(tokens.icons(), name) else { return false };
    let side = rect.width().min(rect.height());
    // Only a mark that points along the line flips.
    let icon = SvgIcon::of_entry(tokens, side, (own, entry), mirrored && crate::style::marks::flips(name)).unfilled();
    icon.paint_layers(painter, Rect::from_center_size(rect.center(), vec2(side, side)), LayerInks::Single(color));
    true
}

/// Paints `spec` centred in `rect` as components do, so a [`Glyph`] (which gets a raw `Painter`) can draw a set icon
/// inside its own drawing: in its enabled inks, on the surface its own `ink` names. `Draw::icon` adds the badge.
pub fn paint_icon(painter: &Painter, tokens: &UiTokens, direction: Direction, rect: Rect, spec: &IconSpec<'_>) {
    paint(painter, tokens, direction, rect, spec, false, false);
}

/// Paints `spec`'s glyph centred in the square of `rect`'s shorter side; `Draw::icon` adds the badge. `single_ink` paints
/// every layer of an app icon in the one colour: the icon of a component in its disabled state. `on_dark` is whether
/// the icon stands on an accent fill or scrim (the surface's ink is `Ink::OnDark` or `Ink::OnAccentFill`): its accent parts then paint in the
/// icon's colour, since `accent.indicator` would vanish on the brand fill.
pub(crate) fn paint(painter: &Painter, tokens: &UiTokens, direction: Direction, rect: Rect, spec: &IconSpec<'_>, single_ink: bool, on_dark: bool) {
    let color = spec.color_in(tokens);
    let side = rect.width().min(rect.height());
    let square = Rect::from_center_size(rect.center(), vec2(side, side));
    match &spec.source {
        // `Draw::icon` paints swatches with the data-colour fill and initials as text.
        IconSource::Swatch(_) | IconSource::NoColorSwatch | IconSource::DiscSwatch(_) | IconSource::NoColorDisc | IconSource::Initial(_) => {}
        IconSource::Disc => {
            painter.circle_filled(square.center(), side / 2.0, color);
        }
        IconSource::Glyph(glyph) => glyph.paint(painter, tokens, square, color, glyph_mirrored(*glyph, spec, direction)),
        IconSource::Svg(id) => {
            if let Some(icon) = SvgIcon::of(tokens, direction, side, id, spec.mirror) {
                let on_fill = on_dark || spec.ink.on_fill();
                // Draw added icons in one ink on an accent fill or scrim.
                let single_ink = single_ink || (on_fill && icon.added.is_some());
                icon.paint_layers(painter, square, LayerInks::of(tokens, color, single_ink, on_fill));
            }
        }
        IconSource::Mark(badge) => super::pointer_art::paint_badge(painter, tokens, direction, square, *badge, color),
    }
}

/// Whether `glyph`, the glyph of `spec`, paints flipped under `direction`: a directional glyph under right-to-left,
/// unless the spec never mirrors.
pub(crate) fn glyph_mirrored(glyph: &dyn Glyph, spec: &IconSpec<'_>, direction: Direction) -> bool {
    direction == Direction::Rtl && glyph.directional() && spec.mirror == Mirror::Auto
}

impl IconSet {
    /// The built-in set a theme's `icon_pack` names: `craft.` and the set's [`id`](IconSet::id), such as
    /// `craft.tabler`; `None` for any other id.
    pub fn of_pack(id: &IconPackId) -> Option<IconSet> {
        let name = id.as_str().strip_prefix(craft_theme::RESERVED_PREFIX)?;
        IconSet::ALL.into_iter().find(|set| set.id() == name)
    }
}

/// A catalog, app, pack or added icon as it is drawn: its entry and set, the pack a pack entry comes from, the drawing of
/// an added icon, whether it is mirrored, and its stroke width in points.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SvgIcon {
    entry: svg_set::Entry,
    set: IconSet,
    /// The pack of a pack entry; `None` for every other entry.
    pack: Option<Arc<crate::style::IconPack>>,
    /// The drawing of an added icon; `None` for every other entry.
    added: Option<Arc<AddedDrawing>>,
    mirrored: bool,
    stroke: f32,
    /// What a one-ink drawing of the icon shows: its silhouette, or the marks [`marks`](SvgIcon::marks) leaves.
    one_ink: svg_set::Layer,
    /// Whether an app icon's fill (`AppIcons::with_fills`) paints under it.
    filled: bool,
}

impl SvgIcon {
    /// The icon `id` as `tokens` draw it (the app's own icon where [`own_icon`] gives one, else the theme's library pack,
    /// then its set), at `side` points under `direction` and `mirror`; `None`, with a log line the first time, for a name
    /// the pack, the catalog, the registered app sets and the added icons lack.
    pub(crate) fn of(tokens: &UiTokens, direction: Direction, side: f32, id: &IconId, mirror: Mirror) -> Option<SvgIcon> {
        let icons = tokens.icons();
        let own = own_icon(icons, id.name());
        let Some((found, entry)) = own.or_else(|| svg_set::lookup(id.name(), icons).map(|entry| (id.name(), entry))) else {
            let name = id.name();
            log_once(format!("icon:{name}"), || log::error!("icon {name:?} is not in the catalog"));
            return None;
        };
        let directional = match own {
            // Nothing says whether an app's icon, registered or added, points along the line: it flips as the icon it
            // replaces does.
            Some((_, svg_set::Entry::App { .. } | svg_set::Entry::Added { .. })) => svg_set::is_directional(id.name()),
            _ => svg_set::directional(entry, icons),
        };
        Some(Self::of_entry(tokens, side, (found, entry), direction == Direction::Rtl && directional && mirror == Mirror::Auto))
    }

    /// The icon `entry`, found under `name` in `tokens`' icons, at `side` points.
    fn of_entry(tokens: &UiTokens, side: f32, (name, entry): (&str, svg_set::Entry), mirrored: bool) -> SvgIcon {
        let icons = tokens.icons();
        let pack = matches!(entry, svg_set::Entry::Pack { .. }).then(|| icons.pack.clone()).flatten();
        let added = matches!(entry, svg_set::Entry::Added { .. }).then(|| icons.added_drawing(name).cloned()).flatten();
        let stroke = stroke(tokens, side);
        SvgIcon { entry, set: icons.set, pack, added, mirrored, stroke, one_ink: svg_set::Layer::Silhouette, filled: true }
    }

    /// The icon's `layer` at `px` x `px` physical pixels, its strokes `stroke_px` 64ths of a pixel wide.
    fn rasterised(&self, px: u32, stroke_px: u32, layer: svg_set::Layer) -> egui::ColorImage {
        match &self.added {
            Some(drawing) => svg_set::rasterise_added(drawing, px, self.mirrored, layer),
            None => svg_set::rasterise_entry(self.entry, self.set, self.pack.as_deref(), px, stroke_px as f32 / 64.0, self.mirrored, layer),
        }
    }

    /// The paint order of the icon's color runs.
    fn runs(&self) -> Arc<[(u16, svg_set::Class)]> {
        match &self.added {
            Some(drawing) => svg_set::runs_of_added(drawing),
            None => svg_set::runs_of(self.entry),
        }
    }

    /// The icon without its white parts or its fill, to draw in one ink over the whole icon in a second one; `None` for an
    /// icon with no white part, or whose white is its ink.
    pub(crate) fn marks(&self) -> Option<SvgIcon> {
        let one_ink = svg_set::marks_of(self.entry, self.pack.as_deref())?;
        Some(SvgIcon { one_ink, filled: false, ..self.clone() })
    }

    /// The icon without the fill under it, so a translucent ink shows what is behind the icon.
    pub(crate) fn unfilled(self) -> SvgIcon {
        SvgIcon { filled: false, ..self }
    }

    /// The icon for a square `factor` times the side it was made for: its stroke stays the same share of the side.
    pub(crate) fn scaled(self, factor: f32) -> SvgIcon {
        SvgIcon { stroke: self.stroke * factor, ..self }
    }

    /// The drawing's working point (a pen's nib) in the 24-unit icon box, as painted: flipped across the box when the
    /// icon is mirrored. `None` for an icon the manifest names no tip for in this set.
    pub(crate) fn tip(&self) -> Option<Vec2> {
        let [x, y] = svg_set::entry_tip(self.entry, self.set)?;
        let x = if self.mirrored { super::pointer_art::ICON_UNITS - x } else { x };
        Some(vec2(x, y))
    }

    /// The image's side in pixels and its stroke in 64ths of a pixel for a square of `side` points at `ppp`: the
    /// texture key, so requests that draw the same pixels share an entry. A document drawn with fills ignores the
    /// stroke, so all its requests share one.
    fn pixels(&self, side: f32, ppp: f32) -> (u32, u32) {
        let px = (side * ppp).round().max(1.0) as u32;
        self.pixels_of(px, px, ppp)
    }

    /// The image's side `px` and its stroke in 64ths of a pixel at `ppp`, for an icon whose side was `full` pixels
    /// before it was fitted to `px`. The stroke shrinks with the side, so it stays the same share of it.
    fn pixels_of(&self, px: u32, full: u32, ppp: f32) -> (u32, u32) {
        let scale = px as f32 / full.max(1) as f32;
        let stroke_px = if svg_set::entry_stroke_width(self.entry, self.set, self.pack.as_deref()).is_some() {
            (self.stroke * ppp * scale * 64.0).round() as u32
        } else {
            0
        };
        (px, stroke_px)
    }

    /// The icon's silhouette, less its white parts for the icon of [`marks`](SvgIcon::marks), in white for a square of
    /// `side` points at `ppp`, its alpha from the drawing.
    pub(crate) fn mask(&self, side: f32, ppp: f32) -> egui::ColorImage {
        self.layer(side, ppp, self.one_ink)
    }

    /// The icon's body for a square of `side` points at `ppp`: its silhouette in white with every pocket the drawing
    /// walls in filled too, so an outline icon is one solid shape.
    pub(crate) fn body(&self, side: f32, ppp: f32) -> egui::ColorImage {
        filled(self.layer(side, ppp, svg_set::Layer::Silhouette))
    }

    /// Paints [`body`](SvgIcon::body) in `color` where [`paint`](SvgIcon::paint) paints the icon.
    pub(crate) fn paint_body(&self, painter: &Painter, square: Rect, color: Color32) {
        let ctx = painter.ctx();
        let ppp = ctx.pixels_per_point();
        let (rect, px) = centred(square, ppp);
        let (px, stroke_px) = self.pixels_of(px, px, ppp);
        let key = (self.entry, self.set, px, stroke_px, self.mirrored, "body");
        let drawn = || Some(filled(self.rasterised(px, stroke_px, svg_set::Layer::Silhouette)));
        if let Some(tex) = TextureCache::packed_if(ctx, key, drawn) {
            crate::runtime::egui::textures::paint(painter, tex.id, rect, tex.uv(), color, egui::CornerRadius::ZERO);
        }
    }

    /// The icon's `layer` for a square of `side` points at `ppp`.
    pub(crate) fn layer(&self, side: f32, ppp: f32, layer: svg_set::Layer) -> egui::ColorImage {
        let (px, stroke_px) = self.pixels(side, ppp);
        self.rasterised(px, stroke_px, layer)
    }

    /// Paints every layer of the icon in `color` centred in `square`, on whole pixels: a one-ink silhouette (a
    /// cursor's icon), or its marks for the icon of [`marks`](SvgIcon::marks). The icon keeps its side in pixels
    /// wherever `square` starts, so it can reach past a `square` with fractional bounds by up to a pixel.
    pub(crate) fn paint(&self, painter: &Painter, square: Rect, color: Color32) {
        self.paint_in(painter, square, LayerInks::Single(color), false);
    }

    /// Paints the icon centered in `square`, on whole pixels inside it. Layered app and added icons paint consecutive
    /// color runs in document order. Single-ink, catalog, and pack icons paint one silhouette. Empty runs paint no quad.
    /// An app icon's fill (`AppIcons::with_fills`) paints underneath in its own color when the fill is enabled.
    pub(crate) fn paint_layers(&self, painter: &Painter, square: Rect, inks: LayerInks) {
        self.paint_in(painter, square, inks, true);
    }

    /// Paints the icon as `paint_layers` does. With `fit` the icon stays inside `square`; without it, it keeps the
    /// side `square`'s width rounds to.
    fn paint_in(&self, painter: &Painter, square: Rect, inks: LayerInks, fit: bool) {
        let ctx = painter.ctx();
        let ppp = ctx.pixels_per_point();
        let (rect, px) = if fit { snapped(square, ppp) } else { centred(square, ppp) };
        let full = (square.width() * ppp).round().max(1.0) as u32;
        let (px, stroke_px) = self.pixels_of(px, full, ppp);
        if self.filled
            && let Some((svg, [r, g, b, a])) = svg_set::fill_of(self.entry)
        {
            // The fill's key type keeps its texture apart from the layers'.
            let key = (self.entry, self.set, px, stroke_px, self.mirrored, true);
            if let Some(tex) = TextureCache::packed_if(ctx, key, || Some(svg_set::rasterise_fill(svg, px, self.mirrored))) {
                let tint = Color32::from_rgba_unmultiplied(r, g, b, a);
                crate::runtime::egui::textures::paint(painter, tex.id, rect, tex.uv(), tint, egui::CornerRadius::ZERO);
            }
        }
        let paint = |layer, color| {
            let key = (self.entry, self.set, px, stroke_px, self.mirrored, layer);
            let drawn = || {
                let image = self.rasterised(px, stroke_px, layer);
                (!image.pixels.iter().all(|pixel| pixel.a() == 0)).then_some(image)
            };
            let Some(tex) = TextureCache::packed_if(ctx, key, drawn) else {
                return;
            };
            crate::runtime::egui::textures::paint(painter, tex.id, rect, tex.uv(), color, egui::CornerRadius::ZERO);
        };
        match inks {
            LayerInks::Single(color) => paint(self.one_ink, color),
            LayerInks::Layered { ink, .. } if matches!(self.entry, svg_set::Entry::Catalog(_) | svg_set::Entry::Pack { .. }) => {
                paint(svg_set::Layer::Silhouette, ink)
            }
            LayerInks::Layered { ink, accent } => {
                for &(run, class) in self.runs().iter() {
                    let color = match class {
                        svg_set::Class::Ink => ink,
                        svg_set::Class::Accent => accent,
                        // design: allow[raw-colour/const](a white tint preserves a fixed run's own colours)
                        svg_set::Class::Fixed => Color32::WHITE,
                    };
                    paint(svg_set::Layer::Run { run, class }, color);
                }
            }
        }
    }
}

/// `mask` with every pixel its drawing walls in made opaque white: those that cannot be reached from the border through
/// pixels less than half covered, side by side.
fn filled(mut mask: egui::ColorImage) -> egui::ColorImage {
    let [w, h] = mask.size;
    let mut outside = vec![false; mask.pixels.len()];
    let border = (0..w).flat_map(|x| [(x, 0), (x, h.saturating_sub(1))]).chain((0..h).flat_map(|y| [(0, y), (w.saturating_sub(1), y)]));
    let mut next: Vec<(usize, usize)> = border.collect();
    while let Some((x, y)) = next.pop() {
        // Off the image: a step past the left or the top wraps far beyond it.
        if x >= w || y >= h {
            continue;
        }
        let at = y * w + x;
        match (mask.pixels.get(at), outside.get_mut(at)) {
            (Some(pixel), Some(seen)) if !*seen && pixel.a() < 128 => *seen = true,
            _ => continue,
        }
        next.extend([(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)]);
    }
    for (pixel, outside) in mask.pixels.iter_mut().zip(outside) {
        if !outside {
            *pixel = Color32::WHITE;
        }
    }
    mask
}

/// The whole-pixel square centred on `square` at `ppp` whose side is `square`'s width rounded to pixels, with that
/// side in pixels.
fn centred(square: Rect, ppp: f32) -> (Rect, u32) {
    let px = (square.width() * ppp).round().max(1.0);
    let side = px / ppp;
    let min = (square.center() - vec2(side, side) / 2.0).round_to_pixels(ppp);
    (Rect::from_min_size(min, vec2(side, side)), px as u32)
}

/// The whole-pixel square an icon paints in for `square` at `ppp`, with its side in pixels. The side is `square`'s
/// width rounded to pixels, but no more than the whole pixels inside `square` on either axis, and the square is
/// centred and then moved so it stays inside them. A `square` that holds no whole pixel still paints one pixel, the one nearest its centre.
fn snapped(square: Rect, ppp: f32) -> (Rect, u32) {
    let (lo, hi) = ((square.min.to_vec2() * ppp).ceil(), (square.max.to_vec2() * ppp).floor());
    let room = (hi - lo).min_elem().max(1.0);
    let px = (square.width() * ppp).round().clamp(1.0, room);
    let place = |center: f32, lo: f32, hi: f32| {
        let at = (center * ppp - px / 2.0).round();
        if hi - px >= lo { at.clamp(lo, hi - px) } else { at }
    };
    let center = square.center();
    let min = pos2(place(center.x, lo.x, hi.x), place(center.y, lo.y, hi.y)) / ppp;
    (Rect::from_min_size(min, vec2(px, px) / ppp), px as u32)
}

/// The inks an icon paints in; fixed parts retain their drawn colours in the layered look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LayerInks {
    /// Every part paints in one ink.
    Single(Color32),
    /// Ink and accent parts take their own inks; fixed parts paint as drawn.
    Layered {
        /// The ink of unclassed parts.
        ink: Color32,
        /// The ink of accent parts.
        accent: Color32,
    },
}

impl LayerInks {
    /// The inks of an icon painted in `color`: the accent parts in `colors.accent.indicator` and the fixed parts as drawn,
    /// except that with `single_ink` (a disabled component) every layer paints in `color`, and with `on_dark` (an accent
    /// fill or scrim, where the accent colour would vanish) the accent parts paint in `color` and the fixed parts stay
    /// as drawn.
    pub(crate) fn of(tokens: &UiTokens, color: Color32, single_ink: bool, on_dark: bool) -> Self {
        if on_dark && !single_ink {
            return LayerInks::Layered { ink: color, accent: color };
        }
        if single_ink {
            return LayerInks::Single(color);
        }
        LayerInks::Layered { ink: color, accent: crate::style::rgba_color(tokens.color.accent.indicator) }
    }
}

/// The stroke of a stroke-set icon `side` wide: `stroke.icon` of its side, so every glyph has the same weight.
fn stroke(tokens: &UiTokens, side: f32) -> f32 {
    tokens.stroke.icon * side
}
