//! `ThemeChip`: a miniature of a theme, a member of a row's radio group.

use super::page::AppearanceWords;
use craft_behavior::{Flow, IconId, Insets, Metrics, PartKey, Sense, Value};
use craft_theme::{Appearance, Contrast, Mode, Size, Stateful, States, TextSize, ThemeDef, ThemeId, TypeRole};
use craft_ui::choice::RadioKind;
use craft_ui::contract::{
    Access, Common, Component, Cx, GroupHandle, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Props as _, Remember as _, Role, Styled as _,
    WordSetCx as _,
};
use craft_ui::primitives::{Draw, HAlign, IconSpec, PaintShape, StrokeWidth, TextRun};
use craft_ui::style::{ComponentStyle, DataColor, Flags, FocusLook, StyleColor, StyleCx, SurfaceKind, grown};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2};

/// The favourite star on the chip's corner.
const STAR: PartKey = PartKey::new("favorite");

/// The steps in the Sequencer miniature's well: one bar of a four-step pattern.
const STEPS: usize = 4;

/// Why the star has no keyboard path of its own.
const STAR_REASON: &str = "The chip's context menu has Add to Favorites";

/// What a chip reported.
#[derive(Debug)]
#[non_exhaustive]
pub struct ThemeChipOutput {
    /// The chip's response; a context menu hangs from it.
    pub response: Response,
    /// The star badge was clicked.
    pub favorite_clicked: bool,
}

impl Outcome for ThemeChipOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The look of a theme chip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ThemeChipStyle {
    /// The least size, and the padding: the shared one is room inside the outline, and what an app adds to it stands
    /// around the outline.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// `Swatch`: the chip's size inside its padding, a medium control's height across, a small control's height down. A
    /// `Sequencer` is as large as its parts.
    pub size: Vec2,
    /// The outline: the card border, the muted ink under the pointer, the accent when chosen.
    pub outline: Stateful<StyleColor>,
    /// The corner radius of the outline and of the miniature.
    pub radius: CornerRadius,
    /// The room between the outline and the miniature.
    pub inset: f32,
    /// The height of the chrome strip along the miniature's top.
    pub strip: f32,
    /// The diameter of the accent dot.
    pub dot: f32,
    /// `Sequencer`: the height of the well of steps.
    pub well: f32,
    /// `Sequencer`: the corner radius of the well and of its steps, a sunken area's.
    pub well_radius: CornerRadius,
    /// `Sequencer`: the width of one step.
    pub step: f32,
    /// `Sequencer`: the room between neighbouring steps, under the strip and above the name line.
    pub step_gap: f32,
    /// `Sequencer`: the room between the well's edge and its steps.
    pub well_pad: f32,
    /// `Sequencer`: the type role of the theme's name.
    pub name: TypeRole,
    /// The diameter of the favourite badge, and the side of its press area: a standard icon's side. It holds a `star` an
    /// app enlarged.
    pub badge: f32,
    /// The badge's fill: the raised surface.
    pub badge_fill: StyleColor,
    /// The badge's edge: the card border.
    pub badge_edge: StyleColor,
    /// The side of the star in the badge: a small icon's.
    pub star: f32,
    /// The star of a favourite: the accent.
    pub star_on: StyleColor,
    /// The star of a theme that is not a favourite: the muted ink.
    pub star_off: StyleColor,
}

/// The sampled theme's colours a miniature paints, resolved in the chip's mode: never the interface's own theme, so
/// a chip shows the same miniature whatever theme the app wears.
#[derive(Clone, Copy, Default)]
struct Miniature {
    /// The body (`surface.panel`).
    panel: Color32,
    /// The strip and the off steps (`surface.chrome`).
    chrome: Color32,
    /// The Sequencer's well (`surface.sunken`).
    sunken: Color32,
    /// The dot and the Sequencer's on steps (`accent.indicator`).
    accent: Color32,
    /// The Sequencer's name (`text.normal`).
    text: Color32,
}

/// The miniature's colours, kept while the theme and the mode stay the same.
#[derive(Clone, Default)]
struct Sampled {
    theme: Option<ThemeDef>,
    dark: bool,
    colors: Miniature,
}

impl Sampled {
    /// `theme` resolved in the mode.
    fn of(theme: &ThemeDef, dark: bool) -> Self {
        let appearance = Appearance {
            mode: if dark { Mode::Dark } else { Mode::Light },
            contrast: Contrast::Standard,
            size: Size::Compact,
            text_size: TextSize::Small,
            reduced_motion: false,
        };
        let color = craft_theme::resolve(theme, appearance, None).tokens.color;
        let egui = |rgba: craft_theme::Rgba| {
            let [r, g, b, a] = rgba.0;
            Color32::from_rgba_unmultiplied(r, g, b, a)
        };
        let colors = Miniature {
            panel: egui(color.surface.panel),
            chrome: egui(color.surface.chrome),
            sunken: egui(color.surface.sunken),
            accent: egui(color.accent.indicator),
            text: egui(color.text.normal),
        };
        Sampled { theme: Some(theme.clone()), dark, colors }
    }
}

/// A miniature of a theme, after PhotoCraft's theme swatch.
///
/// The outline holds a fill of the theme's panel colour with a strip of its chrome colour along the top and an accent
/// dot near the bottom end corner, all resolved for the row's mode. The outline is the accent when chosen, the muted
/// ink under the pointer, else the card border. A round badge in the top end corner holds a star, filled in the accent
/// for a favourite and as a muted outline while the pointer is over the chip; its tooltip says what a click does, and a
/// click on the badge reports `favorite_clicked` and does not pick the theme. The chip is a member of the
/// [`RadioGroup`](craft_ui::choice::RadioGroup) it is shown in: the group picks it on a click or Space, moves between
/// chips with the arrow keys and takes Tab to the chosen one. [`member`](ThemeChip::member) makes it stand for another
/// value of the group than the theme's id (the Dark and the Light chip of one theme), and
/// [`look`](ThemeChip::look) draws it as another [`ThemeChipLook`].
#[must_use = "show the chip with `show`"]
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(probe(ThemeChip<'static>))]
pub struct ThemeChip<'a, V: Value + 'static = Option<ThemeId>> {
    #[common]
    common: Common,
    theme: &'a ThemeDef,
    dark: bool,
    /// The value the chip stands for in the enclosing radio group.
    value: V,
    /// How the chip is drawn; `Swatch` unless set.
    #[style_key]
    #[prop]
    look: ThemeChipLook,
    /// Whether the chip shows the favourite star.
    #[prop]
    favorite: bool,
    /// Whether the chip offers the favourite star (default on). Off, for an app that keeps no favourites, the chip has
    /// no badge and says nothing of favourites.
    #[prop]
    can_favorite: bool,
    checked: bool,
    sampled: Miniature,
    /// The outline's rect, from the parts step to the paint.
    outline: Rect,
    star: Option<Rect>,
    toggled: bool,
}

/// The look of a theme chip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThemeChipLook {
    /// The miniature of the Appearance page: a panel fill with a chrome strip and an accent dot.
    #[default]
    Swatch,
    /// A raised miniature of the theme and mode: a chrome strip, a well with four steps alternating accent and chrome,
    /// a lamp dot in the theme's accent at the top end, and the name centred at the bottom; taller than `Swatch`.
    Sequencer,
}

impl<'a, V: Value + 'static> ThemeChip<'a, V> {
    /// The chip standing for `value` in the enclosing `RadioGroup<W>`, in place of the theme's id.
    pub fn member<W: Value + 'static>(self, value: W) -> ThemeChip<'a, W> {
        ThemeChip {
            common: self.common,
            theme: self.theme,
            dark: self.dark,
            value,
            look: self.look,
            favorite: self.favorite,
            can_favorite: self.can_favorite,
            checked: false,
            sampled: self.sampled,
            outline: self.outline,
            star: None,
            toggled: false,
        }
    }
}

impl<'a> ThemeChip<'a> {
    /// The chip of `theme` in its dark variant when `dark`, else its light one.
    pub fn new(theme: &'a ThemeDef, dark: bool) -> Self {
        ThemeChip {
            common: Common::new(),
            theme,
            dark,
            value: Some(theme.id.clone()),
            look: ThemeChipLook::default(),
            favorite: false,
            can_favorite: true,
            checked: false,
            sampled: Miniature::default(),
            outline: Rect::NOTHING,
            star: None,
            toggled: false,
        }
        .label(theme.name.clone())
    }
}

impl<V: Value + 'static> ThemeChip<'_, V> {
    /// The `Swatch` miniature in `inner`: the panel fill, the chrome strip along the top and the accent dot near the
    /// bottom end corner.
    fn paint_swatch(&self, draw: &Draw<'_>, inner: Rect, cx: &Cx<'_, Self>) {
        let (style, colors) = (cx.style, self.sampled);
        draw.data_fill(&PaintShape::Rect(inner, style.radius), DataColor::new(colors.panel));
        let strip = Rect::from_min_size(inner.min, Vec2::new(inner.width(), style.strip));
        draw.data_fill(&PaintShape::Rect(strip, CornerRadius::ZERO), DataColor::new(colors.chrome));
        let toward_end = style.strip;
        let x = if cx.flow.is_rtl() { inner.left() + toward_end } else { inner.right() - toward_end };
        draw.data_fill(&PaintShape::Circle(Pos2::new(x, inner.bottom() - toward_end), style.dot / 2.0), DataColor::new(colors.accent));
    }

    /// The `Sequencer` miniature in `inner`: the panel fill, the chrome strip along the top with the accent dot, a lit
    /// lamp, at its end, the sunken well with its steps from the start edge, on and off by turns, and the name centred in the
    /// line under the well.
    fn paint_sequencer(&self, draw: &Draw<'_>, inner: Rect, cx: &Cx<'_, Self>) {
        let (style, colors) = (cx.style, self.sampled);
        let rtl = cx.flow.is_rtl();
        draw.data_fill(&PaintShape::Rect(inner, style.radius), DataColor::new(colors.panel));
        let strip = Rect::from_min_size(inner.min, Vec2::new(inner.width(), style.strip));
        let top = CornerRadius { nw: style.radius.nw, ne: style.radius.ne, sw: 0, se: 0 };
        draw.data_fill(&PaintShape::Rect(strip, top), DataColor::new(colors.chrome));
        // The dot sits on the strip's centre line, as far in from the end edge as from the top.
        let half = style.strip / 2.0;
        let x = if rtl { strip.left() + half } else { strip.right() - half };
        draw.data_fill(&PaintShape::Circle(Pos2::new(x, strip.center().y), style.dot / 2.0), DataColor::new(colors.accent));
        let well = Rect::from_min_size(Pos2::new(inner.left(), strip.bottom() + style.step_gap), Vec2::new(inner.width(), style.well));
        draw.data_fill(&PaintShape::Rect(well, style.well_radius), DataColor::new(colors.sunken));
        let steps = well.shrink(style.well_pad);
        for n in 0..STEPS {
            let along = n as f32 * (style.step + style.step_gap);
            let x = if rtl { steps.right() - along - style.step } else { steps.left() + along };
            let key = Rect::from_min_size(Pos2::new(x, steps.top()), Vec2::new(style.step, steps.height()));
            let fill = if n % 2 == 0 { colors.accent } else { colors.chrome };
            draw.data_fill(&PaintShape::Rect(key, style.well_radius), DataColor::new(fill));
        }
        let line = Rect::from_min_max(Pos2::new(inner.left(), well.bottom() + style.step_gap), inner.max);
        let name = TextRun::new(cx.resolved.label).role(style.name).data_color(DataColor::new(colors.text)).align(HAlign::Center).elide();
        let _ = draw.text(line, &name);
    }
}

impl<V: Value + 'static> Component for ThemeChip<'_, V> {
    const ROLE: Role = Role::RADIO_BUTTON;
    const OVERLAYS: bool = false;
    const SHOWS_LABEL: bool = false;
    type Style = ThemeChipStyle;
    type Output = ThemeChipOutput;

    fn style(cx: &StyleCx<'_>, key: ThemeChipStyleKey<V>) -> ThemeChipStyle {
        let tokens = cx.tokens;
        let (colors, size, space) = (&tokens.color, &tokens.size, &tokens.space);
        let rest = cx.color(colors.line.border);
        let muted = cx.color(colors.text.muted);
        let accent = cx.color(colors.accent.indicator);
        let disabled = cx.color(colors.text.disabled);
        let mut metrics = Metrics::new();
        metrics.padding = Insets::uniform(space.pad.control);
        let (inset, strip) = match key.look {
            ThemeChipLook::Swatch => (space.gap.tight, space.gap.inline),
            ThemeChipLook::Sequencer => (space.pad.chip, size.icon.md),
        };
        ThemeChipStyle {
            metrics,
            focus: cx.focus_look(),
            size: Vec2::new(size.control.md, size.control.sm),
            outline: Stateful::new(rest).off(States::new(rest, muted, muted, disabled)).on(States::new(accent, accent, accent, disabled)),
            radius: cx.surface(SurfaceKind::Raised).radius,
            inset,
            strip,
            dot: size.handle.sm,
            well: size.thumb.lg,
            well_radius: cx.surface(SurfaceKind::Sunken).radius,
            step: size.control.sm,
            step_gap: space.gap.stack,
            well_pad: space.gap.item,
            name: TypeRole::Label,
            badge: size.icon.md,
            badge_fill: cx.color(colors.surface.raised),
            badge_edge: rest,
            star: size.icon.sm,
            star_on: accent,
            star_off: muted,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        match self.look {
            ThemeChipLook::Swatch => style.size,
            ThemeChipLook::Sequencer => {
                // Across: the steps with their gaps inside the well's pads. Down: the strip, the well and the name line,
                // a step gap apart.
                let across = STEPS as f32 * style.step + (STEPS - 1) as f32 * style.step_gap + 2.0 * style.well_pad;
                let down = style.strip + style.step_gap + style.well + style.step_gap + cx.tokens.typography.get(style.name).line_height;
                Vec2::new(across, down) + Vec2::splat(2.0 * style.inset)
            }
        }
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let (padding, own) = (cx.style.metrics.padding, cx.tokens.space.pad.control);
        let added = |side: f32| (grown(side, own) - own).max(0.0);
        let rect = cx.flow.inset(Insets::new(added(padding.start), added(padding.end), added(padding.top), added(padding.bottom)));
        self.outline = rect;
        self.star = None;
        if !self.can_favorite || !(self.favorite || cx.hovered()) {
            return;
        }
        // The badge sits in the chip's top end corner, inside its outline: overhanging it would reach into the next chip.
        let side = cx.style.badge.max(grown(cx.style.star, cx.tokens.size.icon.sm));
        let (slot, _) = Flow::new(rect, cx.flow.is_rtl()).take_end(side);
        let badge = Rect::from_min_size(Pos2::new(slot.min.x, rect.top()), Vec2::splat(side));
        let words = cx.words::<AppearanceWords>();
        let action = if self.favorite { words.remove_favorite.clone() } else { words.add_favorite.clone() };
        let _ = cx.part(STAR, badge).sense(Sense::CLICK).pointer_only(STAR_REASON).tooltip(action);
        self.star = Some(badge);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let group = cx.env.get::<GroupHandle<RadioKind<V>>>();
        let member = self.value.clone();
        group.register(member.clone(), cx.id, cx.resolved.enabled);
        cx.join_roving();
        self.checked = group.is(&member);
        self.toggled = cx.part_activated(STAR).is_some();
        let kept = cx.memory::<Sampled>();
        if kept.theme.as_ref() != Some(self.theme) || kept.dark != self.dark {
            *kept = Sampled::of(self.theme, self.dark);
        }
        self.sampled = kept.colors;
    }

    fn flags(&self) -> Flags {
        let mut flags = Flags::empty();
        flags.set(Flags::CHECKED, self.checked);
        flags
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<AppearanceWords>();
        if self.favorite && self.can_favorite {
            access.value(words.favorite.as_str());
        }
        if self.star.is_some() {
            let action = if self.favorite { &words.remove_favorite } else { &words.add_favorite };
            access.node(STAR, Role::BUTTON).name = Name::Text(format!("{}: {}", action.as_str(), cx.resolved.label));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (style, rect) = (cx.style, self.outline);
        let inner = rect.shrink(style.inset);
        let draw = ui.draw();
        match self.look {
            ThemeChipLook::Swatch => self.paint_swatch(&draw, inner, cx),
            ThemeChipLook::Sequencer => self.paint_sequencer(&draw, inner, cx),
        }
        let width = if self.checked { StrokeWidth::Medium } else { StrokeWidth::Thin };
        draw.stroke(&PaintShape::Rect(rect, style.radius), width, cx.resolve(&style.outline));
        if let Some(badge) = self.star {
            let disc = PaintShape::Circle(badge.center(), badge.width() / 2.0);
            draw.fill(&disc, style.badge_fill);
            draw.stroke(&disc, StrokeWidth::Thin, style.badge_edge);
            let (icon, ink) = if self.favorite { ("star_filled", style.star_on) } else { ("star", style.star_off) };
            draw.icon(Rect::from_center_size(badge.center(), Vec2::splat(style.star)), &IconSpec::svg(IconId::new(icon)).color(ink));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> ThemeChipOutput {
        ThemeChipOutput { response: cx.response.clone(), favorite_clicked: self.toggled }
    }
}
