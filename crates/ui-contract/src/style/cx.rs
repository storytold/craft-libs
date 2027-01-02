//! `StyleCx`: what `style` and the app colour hooks get. Tokens are readable only through it.

use super::key::{EnvKey, Ink};
use super::look::{DataColor, FocusLook, StyleColor, SurfaceKind, SurfaceLook, TrackFill, TrackLook};
use super::paint::{
    AutoScrollMarkLook, HandleLook, MarkerLook, ResetMarkLook, RuleKind, RuleLook, ScrollBarKind, ScrollBarLook, auto_scroll_mark_look, handle_look,
    marker_look, reset_mark_look, rule_look,
};
use super::surface::{SurfaceStyle, surface_style};
use super::tokens::UiTokens;
use crate::fonts::stack_facts;
use crate::runtime::env::{AppValues, MotionPolicy, Scale, StyleValue};
use crate::runtime::motion::{MotionSpec, Presence};
use crate::runtime::pass_state;
use craft_behavior::ControlMetrics;
use craft_host::target::Os;
use craft_i18n::Direction;
use craft_theme::Stroke as StrokeStep;
use craft_theme::{BySize, Contrast, ControlSize, Flags, RadiusStep, Rgba, Size, Stateful, States, TokenGroup, Variant, VariantLook, variant::Tone};
use egui::{Color32, Context, CornerRadius, Id};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// How the icon-only buttons of a scope show their glyph, set by the container that holds them
/// (`ContainerProps::child_glyphs`) or on one component (`Props::glyphs`). Each role reads size tokens only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GlyphRole {
    /// A glyph inside a control: `size.icon.glyph_sm` or `glyph_md` by the control size, in the variant's ink.
    #[default]
    Control,
    /// A command strip of tool icons (align and distribute) or a panel footer's actions: `size.icon.md`, in the
    /// variant's ink.
    Tool,
    /// A primary toolbar command in a normal control square, with the larger glyph in the variant's ink.
    LargeTool,
    /// A tool rail: `size.icon.lg`, resting in `text.muted` and in the variant's ink under the pointer.
    ToolRail,
    /// A list row's trailing icon button: the control glyph, resting in `text.faint` and in the variant's ink under the pointer.
    PanelRail,
    /// A stack of small arrow buttons (a gallery's scroll arrows): `size.icon.glyph_sm` whatever the control size, and
    /// a ribbon's small icon side does not widen it.
    Compact,
    /// The control in a field's lead slot before its label (`ContainerProps::lead`, an inspector's keyframe toggle):
    /// `size.icon.glyph_sm`, and the button is that glyph's square, so the slot stays a glyph wide; a toggle there
    /// shows on by lighting its glyph in the accent ink.
    Lead,
    /// The quick actions at the end of an app's header bar, roomier than a control's (FilmCraft's): `size.icon.md`,
    /// and the button is that glyph's square with `space.pad.control` round it, `space.gap.tight` wider than high so
    /// neighbours an item gap apart keep FilmCraft's 38-point pitch.
    Header,
    /// A media transport's buttons (FilmCraft's monitors): a glyph halfway between `size.icon.md` and `size.icon.lg`,
    /// resting in `text.faint` and in the variant's ink under the pointer, on a button of a header's quick action's
    /// square (`size.icon.md` with `space.pad.control` round it).
    Transport,
    /// The same size as [`Self::Transport`], with normal text contrast at rest for primary playback controls.
    PrimaryTransport,
}

/// The opacity of the host's ink in the hover fill of a ghost button on a fill of its host (`StyleCx::on_fill`), as a
/// side menu's rows tint under the pointer.
const ON_FILL_HOVER_ALPHA: u8 = 26;
/// The opacity of the host's ink in that button's pressed fill.
const ON_FILL_PRESSED_ALPHA: u8 = 46;

/// What `fn style` gets. Tokens are read here and nowhere else.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct StyleCx<'a> {
    /// The resolved tokens of the scope.
    pub tokens: &'a UiTokens,
    /// The control size.
    pub size: ControlSize,
    /// The variant, one the component accepts.
    pub variant: Variant,
    /// The layout direction.
    pub direction: Direction,
    /// The interface scale.
    pub scale: Scale,
    /// The operating system.
    pub os: Os,
    /// Whether the window is active, so selection and focus looks dim in an inactive window.
    pub active: bool,
    /// The inherited surface ink, for controls that read against their containing surface.
    pub surface_ink: Ink,
    /// The key of everything above that the style cache depends on.
    pub key: EnvKey,
    /// The glyph role of the scope; the key folds it in when it is not `Control`.
    glyphs: GlyphRole,
    /// The text colour of the part this component is shown as the face of.
    host: Option<&'a Stateful<StyleColor>>,
    /// The muted text colour of the host part, when the host has one.
    host_muted: Option<&'a Stateful<StyleColor>>,
    /// Whether this component is a face on a fill of its host that `host` reads on (`PaintUi::face_on_fill`).
    on_fill: bool,
    /// The line height per point of text of the interface face, as the scope's frame began.
    line_ratio: f32,
    pub(crate) ctx: &'a Context,
    values: &'a AppValues,
    /// The adjustments of the instance the style is for; the key folds them in.
    adjust: Option<&'a super::Adjustments>,
    /// The component whose motion memory `exiting` reads, and the motion policy it runs under; set by the collection
    /// hook for the layout it asks of the component.
    owner: Option<(Id, MotionPolicy)>,
    /// The `Ui` a collection's layout hook measures faces in; none elsewhere.
    pub(crate) measuring: Option<&'a egui::Ui>,
    /// The shared styles being resolved, in whose adjustments this context is; the key folds them in.
    within: Option<&'a Within<'a>>,
}

/// A shared style that is being resolved ([`shared_style`](super::shared_style)), and those around it.
pub(super) struct Within<'a> {
    style: std::any::TypeId,
    outer: Option<&'a Within<'a>>,
}

impl<'a> Within<'a> {
    /// `S` inside what `cx` is within.
    pub(super) fn new<S: super::ComponentStyle>(cx: &StyleCx<'a>) -> Self {
        Within { style: std::any::TypeId::of::<S>(), outer: cx.within }
    }
}

/// A variant's look as style parts.
#[derive(Clone, Debug, PartialEq)]
pub struct VariantParts {
    /// The fill per state.
    pub fill: Stateful<StyleColor>,
    /// The text and icon colour per state.
    pub text: Stateful<StyleColor>,
    /// The colour of secondary glyphs per state.
    pub muted: Stateful<StyleColor>,
    /// The edge per state.
    pub edge: Option<Stateful<StyleColor>>,
    /// The corner radius.
    pub radius: CornerRadius,
}

/// Token groups built for a token set, and the type behind each group path.
#[derive(Default)]
pub(crate) struct GroupCache {
    built: HashMap<(TypeId, u64), Arc<dyn Any + Send + Sync>>,
    paths: Vec<(&'static str, TypeId)>,
}

/// A hash of every colour and flag mask of `ink`.
fn ink_hash(ink: &Stateful<StyleColor>) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut put = |color: &StyleColor| color.egui().to_array().hash(&mut hasher);
    let mut states = |states: &States<StyleColor>| [states.rest, states.hover, states.pressed, states.disabled].iter().for_each(&mut put);
    states(&ink.off);
    ink.on.iter().for_each(&mut states);
    for (mask, color) in &ink.when {
        mask.0.hash(&mut hasher);
        color.egui().to_array().hash(&mut hasher);
    }
    hasher.finish()
}

fn egui_color(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

impl<'a> StyleCx<'a> {
    /// The frame's context, for the gate on effects in a measuring run.
    #[doc(hidden)]
    pub fn frame_ctx(&self) -> &Context {
        self.ctx
    }

    /// The light or dark mode of the scope, for a style whose fixed colours differ between modes.
    pub fn mode(&self) -> craft_theme::Mode {
        self.tokens.mode()
    }

    /// The contrast setting of the scope, for a style that adds a cue at high contrast.
    pub fn contrast(&self) -> Contrast {
        self.tokens.contrast()
    }

    /// The density preset of the scope, for a style whose shape differs between presets.
    pub fn density(&self) -> Size {
        self.tokens.density()
    }

    /// The component set of the scope, for a component that maps it to one of its named variants.
    pub fn set(&self) -> craft_theme::ComponentSet {
        self.env::<craft_theme::ComponentSet>()
    }

    /// A style context for the scope the pipeline or an app colour hook runs in.
    #[expect(clippy::too_many_arguments, reason = "one argument per input the style cache key covers")]
    #[doc(hidden)]
    pub fn new(
        ctx: &'a Context,
        tokens: &'a UiTokens,
        values: &'a AppValues,
        size: ControlSize,
        variant: Variant,
        direction: Direction,
        scale: Scale,
        os: Os,
        active: bool,
        key: EnvKey,
        line_ratio: f32,
    ) -> Self {
        StyleCx {
            tokens,
            size,
            variant,
            direction,
            scale,
            os,
            active,
            surface_ink: Ink::default(),
            key,
            glyphs: GlyphRole::Control,
            host: None,
            host_muted: None,
            on_fill: false,
            line_ratio,
            ctx,
            values,
            adjust: None,
            owner: None,
            measuring: None,
            within: None,
        }
    }

    /// Supplies the inherited surface ink and includes it in the style cache key.
    pub fn surface_ink(self, ink: Ink) -> Self {
        let key = self.key.folded(ink.key());
        StyleCx { surface_ink: ink, key, ..self }
    }

    /// The style context of the scope `env` describes, in the secondary variant: for code outside a style function
    /// that works out a layout from a component's style or the scope's tokens.
    pub fn of_env(ctx: &'a Context, env: &'a crate::runtime::env::Env) -> Self {
        StyleCx::new(
            ctx,
            &env.tokens,
            &env.values,
            env.size,
            Variant::SECONDARY,
            env.direction,
            env.scale,
            env.os,
            env.active,
            env.key,
            env.line_ratio,
        )
    }

    /// Runs `f` with the style context of the root scope (`Env::of_root(ctx)`), for code with no `Ui` that reads a
    /// component's style, such as the dock's sizes outside a style pass.
    pub fn with_root<R>(ctx: &Context, f: impl FnOnce(&StyleCx<'_>) -> R) -> R {
        Self::with_root_scoped(ctx, &crate::runtime::env::ThemeScope::new(), f)
    }

    /// Runs `f` with the style context `scope` makes inside the scope `ui` is in: for code that works out the size of a
    /// container with a `ThemeScope` of its own before it shows it.
    pub fn with_scoped<R>(ui: &egui::Ui, scope: &crate::runtime::env::ThemeScope, f: impl FnOnce(&StyleCx<'_>) -> R) -> R {
        let ctx = ui.ctx();
        let env = crate::runtime::env::Env::of(ui).derive(|scoped| scope.apply(ctx, scoped));
        f(&StyleCx::of_env(ctx, &env))
    }

    /// Runs `f` with the root style at the tokens `scope` resolves, for code that has a context and no `Ui`.
    pub fn with_root_scoped<R>(ctx: &Context, scope: &crate::runtime::env::ThemeScope, f: impl FnOnce(&StyleCx<'_>) -> R) -> R {
        let env = crate::runtime::env::Env::of_root(ctx).derive(|scoped| scope.apply(ctx, scoped));
        f(&StyleCx::of_env(ctx, &env))
    }

    /// The one link look: body role, underlined, `accent.text`, `text.disabled` when not `enabled`.
    ///
    /// The theme holds `accent.text` to the text minimum on the panel, raised and sunken surfaces at every contrast.
    pub fn link_look(&self, enabled: bool) -> super::look::TextLook {
        let colors = &self.tokens.color;
        let (ink, off) = (self.color(colors.accent.text), self.color(colors.text.disabled));
        let rest = if enabled { ink } else { off };
        super::look::TextLook::new(craft_theme::TypeRole::Body, Stateful::new(rest).off(States::new(rest, rest, rest, off)))
    }

    /// The same context measuring faces in `ui`; the collection hook calls it before it asks for a layout.
    pub(crate) fn measured_by<'b>(&self, ui: &'b egui::Ui) -> StyleCx<'b>
    where
        'a: 'b,
    {
        StyleCx { measuring: Some(ui), ..*self }
    }

    /// The same context scoped to the component `id`, whose keyed presences `exiting` reads under `policy`.
    pub(crate) fn owned_by(&self, id: Id, policy: MotionPolicy) -> StyleCx<'a> {
        StyleCx { owner: Some((id, policy)), ..*self }
    }

    /// The same context in the direction of `env`. The key of `env` is folded in, so a style cached for one direction
    /// does not serve the other.
    pub(crate) fn directed_by(&self, env: &crate::runtime::env::Env) -> StyleCx<'a> {
        StyleCx { direction: env.direction, key: self.key.with_env(env.key), ..*self }
    }

    /// The keyed presences of `name` in the motion memory of the component this context is scoped to, for the keys
    /// not among `listed` (the keys its source lists now): each is still fading out, with the payload it was last
    /// given and the presence it has at this pass's clock, as `Animate::exiting` computes it. It reads without
    /// driving, so a collection's `item_layout` can keep the room of an item that is leaving until its exit ends.
    /// Empty outside a collection's layout.
    pub fn exiting<P: Clone + Send + Sync + 'static>(&self, name: &'static str, spec: MotionSpec, listed: &[impl Hash]) -> Vec<(Presence, P)> {
        let Some((id, policy)) = self.owner else { return Vec::new() };
        let listed: Vec<Id> = listed.iter().map(crate::runtime::motion::key_id).collect();
        crate::runtime::motion::peek_exiting(self.ctx, id, policy, name, spec, &listed)
    }

    /// Makes this the context of an instance whose own adjustments are `adjust`, in place of those it has. The key tells
    /// the two apart, also where the new instance has none.
    #[inline]
    pub(crate) fn set_adjust(&mut self, adjust: Option<&'a super::Adjustments>) {
        if self.adjust != adjust {
            (self.adjust, self.key) = (adjust, self.key.folded(adjust.map_or(0, super::Adjustments::key)));
        }
    }

    /// Fills in what the pipeline knows of one instance: its surface ink, the glyph role its icon-only buttons show and
    /// its adjustments. In place, since the context is built for every component shown.
    #[inline]
    pub(crate) fn of_instance(&mut self, ink: Ink, glyphs: GlyphRole, adjust: Option<&'a super::Adjustments>) {
        (self.surface_ink, self.key) = (ink, self.key.folded(ink.key()));
        if glyphs != GlyphRole::Control {
            (self.glyphs, self.key) = (glyphs, self.key.folded(glyphs as u64 + 1));
        }
        self.set_adjust(adjust);
    }

    /// `style` with the app's adjustments and those of the scopes around the component run on it. The pipeline runs them
    /// on every component's style; a style function that takes values from another component's style passes what that
    /// function returned through here, `cx.adjusted_style(ListRow::style(cx, key))`, so an adjustment reaches both. An
    /// `Adjust` that branches on `cx.variant` sees the variant of the component this context is for, not the other one's.
    /// A style function never passes its own component's style through it, or the adjustments run twice.
    pub fn adjusted_style<S: super::ComponentStyle>(&self, mut style: S) -> S {
        #[cfg(feature = "suite")]
        crate::testing::suite::adjusted::fields::saw(&style);
        super::adjust::run(&super::replacements::Frozen::adjustments(self.ctx), &mut style, self);
        self.values.get::<super::Adjustments>().run(&mut style, self);
        style
    }

    /// Whether an adjustment of the app, of the scopes around or of the instance changes the style `S` here. Code that
    /// builds another component's style only to compare it with the adjusted one asks this first and builds nothing where
    /// the answer is no: a style built outside the pipeline is not cached, so it would cost that work in every frame.
    pub fn adjusts<S: super::ComponentStyle>(&self) -> bool {
        // The suite learns from `adjusted_style` which styles reach a story, before it adjusts any.
        #[cfg(feature = "suite")]
        if crate::testing::suite::adjusted::fields::watching() {
            return true;
        }
        self.adjust.is_some_and(super::Adjustments::has::<S>)
            || self.values.get::<super::Adjustments>().has::<S>()
            || super::adjust::has::<S>(&super::replacements::Frozen::adjustments(self.ctx))
    }

    /// Runs the adjustments of the instance the style is for on `style`.
    pub(crate) fn adjust_instance<S: super::ComponentStyle>(&self, style: &mut S) {
        if let Some(adjust) = self.adjust {
            adjust.run(style, self);
        }
    }

    /// Whether this context is that of an adjustment of the shared style `S`, or of a style one asked for.
    pub(super) fn is_within<S: super::ComponentStyle>(&self) -> bool {
        std::iter::successors(self.within, |within| within.outer).any(|within| within.style == std::any::TypeId::of::<S>())
    }

    /// The same context inside `within`. The key folds in both that and the tokens, which a replaced style may have put
    /// in place of the scope's: a style resolved here can differ from the one elsewhere.
    pub(super) fn within<'b>(&'b self, within: &'b Within<'b>) -> StyleCx<'b> {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        within.style.hash(&mut hasher);
        let mut cx: StyleCx<'b> = *self;
        cx.key = self.key.with_tokens(self.tokens.key()).folded(hasher.finish());
        cx.within = Some(within);
        cx
    }

    /// The same context with another variant.
    #[doc(hidden)]
    pub fn with_variant(&self, variant: Variant) -> StyleCx<'a> {
        StyleCx { variant, ..*self }
    }

    /// The same context for a component shown as the face of a part whose text colour is `ink` and whose muted text
    /// colour is `muted`. The key folds both in, so a face's cached styles are per host look.
    pub(crate) fn hosted(&self, ink: &'a Stateful<StyleColor>, muted: Option<&'a Stateful<StyleColor>>) -> StyleCx<'a> {
        let key = self.key.folded(ink_hash(ink));
        let key = muted.map_or(key, |muted| key.folded(ink_hash(muted)));

        StyleCx { host: Some(ink), host_muted: muted, key, ..*self }
    }

    /// The same context for a face on a fill of its host, `ink` being the ink the host pairs with that fill
    /// (`PaintUi::face_on_fill`). The key tells it from a face `hosted` in the same ink.
    pub(crate) fn hosted_on_fill(&self, ink: &'a Stateful<StyleColor>) -> StyleCx<'a> {
        let hosted = self.hosted(ink, Some(ink));
        StyleCx { on_fill: true, key: hosted.key.folded(1), ..hosted }
    }

    /// Whether this component is shown as a face on a fill of its host, such as a button on a selected row
    /// (`PaintUi::face_on_fill`). The neutral ghost look and `quiet_ink` read in the host's ink there; a style that sets
    /// a panel ink of its own leaves it out.
    pub fn on_fill(&self) -> bool {
        self.on_fill
    }

    /// An app value set by a scope. Its hash is part of the style cache key.
    pub fn env<T: StyleValue>(&self) -> T {
        debug_assert!(
            T::AFFECTS_STYLE,
            "{} is read by style but does not set AFFECTS_STYLE, so cached styles would go stale",
            std::any::type_name::<T>()
        );
        self.values.get::<T>()
    }

    /// The constructor of `StyleColor` for styles: a semantic token read or a token-group field becomes a style colour
    /// here. Content paint picks a role through `Draw::role`.
    pub fn color(&self, color: Rgba) -> StyleColor {
        StyleColor(egui_color(color))
    }

    /// The ink for text and icons on a colour the user or the data chose: white or black, whichever reads better on it,
    /// as a theme derives text on its solid fills. No theme colour enters it, so a label chip, avatar or node header
    /// looks the same under every theme, and its ink reaches the text minimum wherever any ink can.
    pub fn ink_on(&self, fill: DataColor) -> StyleColor {
        self.color(craft_theme::extreme_ink([Rgba::from(fill.0)]))
    }

    /// The ink of a glyph or label in `hue` on the surface `on`, pushed to the contrast the text needs: the one path for
    /// every hue consumer.
    pub fn hue_ink(&self, hue: super::look::Hue, on: Rgba) -> StyleColor {
        let color = match hue {
            super::look::Hue::Data(color) => color,
            super::look::Hue::Channel(channel) => DataColor::new(crate::style::rgba_color(channel.token(&self.tokens.color.data))),
        };
        self.ink_of(color, on)
    }

    /// The ink of a glyph or label in the data colour `color` on the surface `on`, pushed to the contrast the text
    /// needs: the inverse of [`ink_on`](Self::ink_on).
    pub fn ink_of(&self, color: DataColor, on: Rgba) -> StyleColor {
        self.color(craft_theme::ensure_contrast(Rgba::from(color.0), on, craft_theme::text_contrast_min(self.contrast())))
    }

    /// The shared focus ring: the line's focus colour at the medium stroke, on the shape's edge.
    pub fn focus_look(&self) -> FocusLook {
        super::paint::focus_look(self.tokens)
    }

    /// The colour text and icons of `tone` read in.
    pub fn tone(&self, tone: Tone) -> StyleColor {
        self.color(tone.ink(self.tokens))
    }

    /// The tinted background text and icons of `tone` sit on: the status or accent background, and the sunken surface
    /// for no status.
    pub fn tone_fill(&self, tone: Tone) -> StyleColor {
        self.color(tone.soft_fill(self.tokens))
    }

    /// The colour text and icons read in on [`tone_fill`](Self::tone_fill): `accent.on_soft`, the status foreground,
    /// and the normal text for no status.
    pub fn tone_on_fill(&self, tone: Tone) -> StyleColor {
        self.color(tone.on_soft(self.tokens))
    }

    /// A text or icon colour that is `base` when the component stands alone and the text colour of the host part
    /// when it is shown as that part's face, so a face reads on whatever fill the host draws under it.
    pub fn host_ink(&self, base: Stateful<StyleColor>) -> Stateful<StyleColor> {
        self.host.cloned().unwrap_or(base)
    }

    /// A muted text colour that is `base` when the component stands alone and the muted text colour of the host part
    /// when it is shown as that part's face and the host has one.
    pub fn host_muted_ink(&self, base: Stateful<StyleColor>) -> Stateful<StyleColor> {
        self.host_muted.cloned().unwrap_or(base)
    }

    /// The ink of a glyph that acts on a click without a face of its own (a disclosure, a list row's toggle cell):
    /// `text.muted` at rest, `text.normal` under the pointer and while pressed, `text.disabled` when disabled, on or off.
    /// On a fill of its host ([`on_fill`](Self::on_fill)) it is the host's ink.
    pub fn quiet_ink(&self) -> Stateful<StyleColor> {
        if let Some(ink) = self.host.filter(|_| self.on_fill) {
            return ink.clone();
        }
        let text = &self.tokens.color.text;
        let (muted, normal, off) = (self.color(text.muted), self.color(text.normal), self.color(text.disabled));
        Stateful::new(muted).off(States::new(muted, normal, normal, off))
    }

    /// The colour of an accent graphic that carries no text (a dial needle, a progress fill): the accent indicator at
    /// rest, with its hover and pressed shades, and the disabled fill when disabled.
    pub fn accent_indicator(&self) -> Stateful<StyleColor> {
        let (accent, state) = (&self.tokens.color.accent, &self.tokens.color.state);
        let rest = self.color(accent.indicator);
        Stateful::new(rest).off(States::new(
            rest,
            self.color(accent.indicator_hover),
            self.color(accent.indicator_pressed),
            self.color(state.disabled_fill),
        ))
    }

    /// The fill of an accent control that carries text or a glyph and is on or filled: the accent fill at rest, with
    /// its hover and pressed shades, and the disabled fill when disabled.
    pub fn accent_fill(&self) -> Stateful<StyleColor> {
        let (accent, state) = (&self.tokens.color.accent, &self.tokens.color.state);
        let rest = self.color(accent.fill);
        Stateful::new(rest).off(States::new(rest, self.color(accent.fill_hover), self.color(accent.fill_pressed), self.color(state.disabled_fill)))
    }

    /// A track fill keeps its base colour while hovered or pressed and uses disabled text ink when disabled.
    pub fn track_fill(&self, base: StyleColor) -> Stateful<StyleColor> {
        Stateful::new(base).off(States::new(base, base, base, self.color(self.tokens.color.text.disabled)))
    }

    /// The look of a value track: a groove of `size.groove` with the part a value fills over it, in the scope's
    /// [`TrackFill`], and its marks.
    pub fn track(&self) -> TrackLook {
        let colors = &self.tokens.color;
        let (groove, fill) = match self.env::<TrackFill>() {
            TrackFill::Muted => (colors.line.control_edge, colors.text.muted),
            TrackFill::Accent => (colors.line.button_edge, colors.accent.indicator),
            TrackFill::Plain => (colors.line.control_edge, colors.line.control_edge),
        };
        let (groove, fill) = (self.color(groove), self.color(fill));
        TrackLook {
            unfilled: Stateful::new(groove),
            filled: self.track_fill(fill),
            thickness: self.tokens.size.groove,
            ramp: self.tokens.size.ramp.groove,
            radius: UiTokens::corner(self.tokens.shape.radius.pill),
            mark_length: self.tokens.space.gap.tight,
            mark_width: self.tokens.stroke.thin,
            mark_color: Stateful::new(self.color(colors.line.mark)),
            snap: self.control().icon / 2.0,
        }
    }

    /// The colour text and icons on a surface read in.
    pub fn ink(&self, ink: Ink) -> StyleColor {
        let c = &self.tokens.color.text;
        self.color(match ink {
            Ink::OnPanel => c.normal,
            Ink::OnDark => c.on_picture,
            Ink::OnAccentFill => c.on_accent_fill,
            Ink::Accent => self.tokens.color.accent.text,
            Ink::Muted => c.muted,
            Ink::Tone(tone) => tone.ink(self.tokens),
        })
    }

    /// The colour of text on `surface`: the ink of its kind, or of the surface around the component where it has none, and
    /// `text.disabled` when disabled.
    pub fn text_on(&self, surface: &SurfaceLook) -> Stateful<StyleColor> {
        let ink = self.ink(surface.kind.map_or(self.surface_ink, |kind| kind.ink()));
        Stateful::new(ink).off(States::new(ink, ink, ink, self.color(self.tokens.color.text.disabled)))
    }

    /// The height, icon side, padding, gap and field widths of a control at the ambient size.
    pub fn control(&self) -> ControlMetrics {
        self.control_of(self.size)
    }

    /// The side of a mark inside a control at the ambient size (`size.icon.glyph_sm`, `glyph_md`): an icon-only
    /// button's glyph, a slider's thumb. Smaller than the icon side, so it reads below the cap height of text beside it.
    pub fn glyph(&self) -> f32 {
        let icon = &self.tokens.size.icon;
        BySize { sm: icon.glyph_sm, md: icon.glyph_md }.get(self.size)
    }

    /// The height of a push button at the ambient size: `size.button` at the medium size, grown as a control's height
    /// is; a small button stands a small control high.
    pub fn button_height(&self) -> f32 {
        match self.size {
            ControlSize::Sm => self.control().height,
            ControlSize::Md => grown(self.tokens, self.tokens.size.button, self.line_ratio),
        }
    }

    /// The height of a row the user picks from in a list, tree or table at the ambient size: `size.row.item` at the
    /// medium size, grown as a control's height is; a small collection's row stands a small control high.
    pub fn item_row_height(&self) -> f32 {
        match self.size {
            ControlSize::Sm => self.control().height,
            ControlSize::Md => grown(self.tokens, self.tokens.size.row.item, self.line_ratio),
        }
    }

    /// The height of a row of a tree at the ambient size: `size.row.tree` at the medium size, grown as a
    /// control's height is; a small collection's row stands a small control high.
    pub fn tree_row_height(&self) -> f32 {
        match self.size {
            ControlSize::Sm => self.control().height,
            ControlSize::Md => grown(self.tokens, self.tokens.size.row.tree, self.line_ratio),
        }
    }

    /// The height of a dialog's footer button at the ambient size: `size.dialog.button_height` at the medium size, grown
    /// as a control's height is; a small button stands a small control high.
    pub fn dialog_button_height(&self) -> f32 {
        match self.size {
            ControlSize::Sm => self.control().height,
            ControlSize::Md => grown(self.tokens, self.tokens.size.dialog.button_height, self.line_ratio),
        }
    }

    /// The height of a menu row at the ambient size: `size.row.menu` at the medium size, grown as a control's height
    /// is; a small row stands a small control high.
    pub fn menu_row_height(&self) -> f32 {
        match self.size {
            ControlSize::Sm => self.control().height,
            ControlSize::Md => grown(self.tokens, self.tokens.size.row.menu, self.line_ratio),
        }
    }

    /// How the icon-only buttons of the scope show their glyph.
    pub fn glyph_role(&self) -> GlyphRole {
        self.glyphs
    }

    /// `control` at `size`, whatever the ambient size: the part of a control that keeps its own size (a field's
    /// adornment button) reads its height here.
    pub fn control_of(&self, size: ControlSize) -> ControlMetrics {
        control_metrics(self.tokens, size, self.line_ratio)
    }

    /// `control`, with the side padding of a segment of a segmented control: `space.pad.control` at the small size
    /// and `space.pad.segment` at the medium one.
    pub fn segment_control(&self) -> ControlMetrics {
        let pads = &self.tokens.space.pad;
        let mut control = self.control();
        control.pad_x = BySize { sm: pads.control, md: pads.segment }.get(self.size);
        control
    }

    /// The width of `text` set in the face of `role`: the sizes that follow the text (a row header's digit) read it
    /// here instead of borrowing an icon or control size.
    pub fn text_width(&self, role: craft_theme::TypeRole, text: &str) -> f32 {
        super::text_measure::line_width(self.ctx, self.tokens, stack_facts(self.ctx), self.direction, role, text)
    }

    /// What a surface of `kind` draws.
    pub fn surface(&self, kind: SurfaceKind) -> SurfaceStyle {
        surface_style(self.tokens, kind)
    }

    /// The surface of content over a picture: a pill scrim, shared by `BarLook::OverPicture` bars and hints painted
    /// with `Draw::surface_look`. Its Scrim kind resolves on-dark ink for what it holds.
    pub fn over_picture_surface(&self) -> SurfaceLook {
        SurfaceLook::new(Stateful::new(self.color(self.tokens.color.surface.scrim)))
            .kind(SurfaceKind::Scrim)
            .radius(UiTokens::corner(self.tokens.shape.radius.pill))
    }

    /// The state border of a [`SurfaceLook`] of `kind`: `line` while the kind's edge is a line, so the component keeps
    /// its own colours (usually with [`SurfaceLook::border_replaces_edge`]); clear in its off and on states while the
    /// kind bevels, so the bevel shows, or has no edge. Flag looks (`when`) draw under every edge style: a focus or
    /// selection edge shows over a bevel too.
    pub fn kind_edge(&self, kind: SurfaceKind, line: Stateful<StyleColor>) -> Stateful<StyleColor> {
        if matches!(self.surface(kind).edge, super::surface::SurfaceEdge::Border(_)) {
            return line;
        }
        let clear = self.color(Rgba::TRANSPARENT);
        let none = States::new(clear, clear, clear, clear);
        let mut edge = line;
        edge.off = none;
        edge.on = edge.on.map(|_| none);
        edge
    }

    /// The surface of a part a component paints itself (a knob, a fader's cap) while disabled, from its enabled `style`.
    /// At standard contrast it is [`SurfaceStyle::disabled`](super::SurfaceStyle::disabled) with a line edge in `edge`. At
    /// high contrast the part is hollow: the disabled fill in a hairline of the disabled ink, whatever its fill and edge
    /// are while enabled.
    pub fn disabled_surface(&self, style: &super::SurfaceStyle, edge: Rgba) -> super::SurfaceStyle {
        let colors = &self.tokens.color;
        let fill = self.color(colors.state.disabled_fill).egui();
        if self.contrast() == Contrast::Standard {
            return style.disabled(fill, self.color(edge).egui());
        }
        let line = egui::Stroke::new(self.tokens.stroke.thin, self.color(colors.text.disabled).egui());
        super::SurfaceStyle { fill, edge: super::SurfaceEdge::Border(line), shadow: None, ..*style }
    }

    /// The ink of a disabled label on `fill` over the panel: `text.disabled`, moved at high contrast where it does not
    /// read there, such as on a selection's fill.
    pub fn disabled_ink_on(&self, fill: Rgba) -> StyleColor {
        let colors = &self.tokens.color;
        self.color(match self.contrast() {
            Contrast::High => {
                let ground = craft_theme::over(fill, colors.surface.panel);
                craft_theme::ensure_contrast(colors.text.disabled, ground, craft_theme::non_text_contrast_min(Contrast::High))
            }
            Contrast::Standard => colors.text.disabled,
        })
    }

    /// The look of a text well: the well surface with an edge that takes the focus colour while the well holds
    /// focus, in any modality, and the quieter divider colour while it is disabled. The edge replaces the surface's
    /// flat stroke; a bevelled well keeps its bevel and draws an edge only while it holds focus. A component that carries no value, so
    /// is never invalid, uses it as it is.
    pub fn text_well(&self) -> SurfaceLook {
        let well = self.surface(SurfaceKind::Well);
        let colors = &self.tokens.color;
        let (rest, disabled) = (self.color(colors.line.control_edge), self.color(colors.line.divider));
        let line = Stateful::new(rest).off(States::new(rest, rest, rest, disabled));
        let edge = self.kind_edge(SurfaceKind::Well, line).when(Flags::FOCUSED, self.color(colors.line.focus));
        let (fill, off) = (StyleColor(well.fill), self.color(self.tokens.color.state.disabled_fill));
        SurfaceLook::new(Stateful::new(fill).off(States::new(fill, fill, fill, off)))
            .kind(SurfaceKind::Well)
            .radius(well.radius)
            .border(edge, StrokeStep::W1.width(1.0))
            .border_replaces_edge()
    }

    /// The look of a text or value field: the text well with the failure colour on its edge while its value is
    /// invalid. A focused invalid field keeps the focus colour on its edge and draws the failure colour as a line
    /// inside it. While its value is written live (`Live::Recording`) its edge is `status.bad.solid`; focused, it keeps
    /// the focus colour on its edge and draws that line inside it, as an invalid field does.
    pub fn field(&self) -> SurfaceLook {
        let mut look = self.text_well();
        if self.tokens.shape.field_line {
            // A line under the field instead of a frame: quiet at rest, the focus colour (doubled by the inner line) while focused.
            let colors = &self.tokens.color;
            let (rest, off, focus) = (self.color(colors.text.muted), self.color(colors.line.divider), self.color(colors.line.focus));
            let bad = self.tone(Tone::Bad);
            look.border = Some(Stateful::new(rest).off(States::new(rest, rest, rest, off)).when(Flags::FOCUSED, focus).when(Flags::INVALID, bad));
            look.inner = Some(Stateful::new(self.color(Rgba::TRANSPARENT)).when(Flags::FOCUSED, focus).when(Flags::INVALID, bad));
            look.border_bottom_only = true;
            return look;
        }
        let bad = self.tone(Tone::Bad);
        if let Some(edge) = &mut look.border {
            edge.when.push((Flags::INVALID.into(), bad));
            edge.when.push((Flags::RECORDING.into(), self.recording_edge()));
            let clear = self.color(Rgba::TRANSPARENT);
            look.inner =
                Some(Stateful::new(clear).when(Flags::INVALID | Flags::FOCUSED, bad).when(Flags::RECORDING | Flags::FOCUSED, self.recording_edge()));
        }
        look
    }

    /// The edge of a field-like frame whose value is written live (`Flags::RECORDING`): `status.bad.solid`.
    pub fn recording_edge(&self) -> StyleColor {
        self.color(self.tokens.color.status.bad.solid)
    }

    /// The look of a field that sits in a bar (a title bar's search box,
    /// [`FieldLook::Quiet`](crate::style::FieldLook::Quiet)): [`field`](Self::field) filled with the window background
    /// (`surface.background`) at rest and with the field fill under the pointer and while it holds focus, and with
    /// the quieter `line.border` edge at rest. The focus and invalid edges are the field's own. A bevelled well keeps
    /// its bevel; only its fill changes. At high contrast, and in a theme whose `line.border` is the window background
    /// itself, the field keeps its own edge, so it still shows at rest.
    pub fn quiet_field(&self) -> SurfaceLook {
        let mut look = self.field();
        let (surface, line) = (&self.tokens.color.surface, &self.tokens.color.line);
        let (bar, sunken) = (self.color(surface.background), self.color(surface.sunken));
        let off = self.color(self.tokens.color.state.disabled_fill);
        look.fill = Stateful::new(bar).off(States::new(bar, sunken, sunken, off)).when(Flags::FOCUSED, sunken);
        let quiet_edge_shows = self.contrast() == Contrast::Standard && line.border != surface.background;
        if let Some(edge) = &mut look.border
            && edge.off.rest != self.color(Rgba::TRANSPARENT)
            && quiet_edge_shows
        {
            let (rest, disabled) = (self.color(line.border), self.color(line.divider));
            edge.off = States::new(rest, rest, rest, disabled);
        }
        look
    }

    /// The look of a field set in running text ([`FieldLook::Inline`](crate::style::FieldLook::Inline)): no fill and
    /// no edge at rest, so its text reads as the text around it; the hover fill under the pointer; the field fill and
    /// the field's focus and invalid edges while it holds focus or its value is invalid. No well bevel. Under
    /// [`InlineHover::Plain`](crate::style::InlineHover::Plain) there is no hover fill either.
    pub fn inline_field(&self) -> SurfaceLook {
        let mut look = self.field();
        let clear = self.color(Rgba::TRANSPARENT);
        let hover = match self.env::<crate::style::InlineHover>() {
            crate::style::InlineHover::Fill => self.color(self.tokens.color.state.hover),
            crate::style::InlineHover::Plain => clear,
        };
        let fill = look.fill.off.rest;
        look.kind = None;
        look.fill = Stateful::new(clear).off(States::new(clear, hover, hover, clear)).when(Flags::FOCUSED, fill);
        if let Some(edge) = &mut look.border {
            edge.off = States::new(clear, clear, clear, clear);
        }
        look
    }

    /// The look of the closed box of a dropdown picker: the field, filled with the hover fill under the pointer and
    /// while its list is open.
    pub fn dropdown(&self) -> SurfaceLook {
        let mut look = self.field();
        let hover = self.color(self.tokens.color.state.hover);
        look.fill.off.hover = hover;
        look.fill.off.pressed = hover;
        look
    }

    /// The line a rule of `kind` draws.
    pub fn rule(&self, kind: RuleKind) -> RuleLook {
        rule_look(self.tokens, kind)
    }

    /// The look of a canvas handle, at the app's [`HandleHover`](crate::style::HandleHover).
    pub fn handle(&self) -> HandleLook {
        handle_look(self.tokens, self.env::<crate::style::HandleHover>())
    }

    /// The look of a colour marker.
    pub fn marker(&self) -> MarkerLook {
        marker_look(self.tokens)
    }

    /// The look of a scroll area's bar ([`scroll_style`](Self::scroll_style)).
    pub fn scroll_bar(&self) -> ScrollBarLook {
        self.scroll_style().floating.clone()
    }

    /// The look of a scroll bar of `kind`, at the app's `ScrollBarRest` and `ScrollBarSize`: a docked bar's, or that of
    /// a canvas's floating bar, which is thin at rest whatever the app's `ScrollBarRest`.
    pub fn scroll_bar_of(&self, kind: ScrollBarKind) -> ScrollBarLook {
        match kind {
            ScrollBarKind::Docked => self.scroll_style().docked.clone(),
            ScrollBarKind::Floating => self.canvas_scroll_bar(kind, false),
        }
    }

    /// The state layer: the theme's hover and press fills, clear at rest and while disabled. A part declared
    /// `PartBuilder::state_layer` gets it from the paint step; a look built over it reads it here.
    pub fn state_layer(&self) -> Stateful<StyleColor> {
        super::paint::state_layer_look(self.tokens)
    }

    /// The look of the auto-scroll mark.
    pub fn auto_scroll_mark(&self) -> AutoScrollMarkLook {
        auto_scroll_mark_look(self.tokens)
    }

    /// The look of the reset mark.
    pub fn reset_mark(&self) -> ResetMarkLook {
        reset_mark_look(self.tokens)
    }

    /// The look of the instance's variant as style parts. On a fill of its host ([`on_fill`](Self::on_fill)) the
    /// neutral ghost look takes the host's ink, and its hover and pressed fills are translucent tints of that ink, so the
    /// host's fill shows through them. At high contrast every filled variant takes the disabled fill and ink while
    /// disabled, whatever its tone.
    pub fn variant_look(&self) -> VariantParts {
        let mut look: VariantLook = self.variant.resolve(self.tokens);
        if let craft_theme::Variant::Look { emphasis: craft_theme::variant::Emphasis::Solid | craft_theme::variant::Emphasis::Primary, .. } =
            self.variant
            && self.env::<super::look::DisabledSolidLook>() == super::look::DisabledSolidLook::Neutral
        {
            let neutral =
                craft_theme::Variant::look(craft_theme::variant::Emphasis::Filled, craft_theme::variant::Tone::Neutral).resolve(self.tokens);
            look.fill.disabled = neutral.fill.disabled;
            look.text.disabled = neutral.text.disabled;
            look.muted.disabled = neutral.muted.disabled;
        }
        // A dimmed tone is taken for an enabled one at high contrast: a filled variant loses its fill while disabled,
        // and its label reads in the disabled ink on the disabled fill.
        if self.contrast() == Contrast::High && look.fill.disabled.a() > 0 {
            let colors = &self.tokens.color;
            look.fill.disabled = colors.state.disabled_fill;
            look.text.disabled = colors.text.disabled;
            look.muted.disabled = colors.text.disabled;
        }
        let states = |s: States<Rgba>| {
            let c = |c: Rgba| self.color(c);
            Stateful::new(c(s.rest)).off(States::new(c(s.rest), c(s.hover), c(s.pressed), c(s.disabled)))
        };
        let radius = &self.tokens.shape.radius;
        let px = match look.radius {
            RadiusStep::Button => radius.button,
            RadiusStep::Pill => radius.pill,
            RadiusStep::Full => craft_theme::Radius::Full.px(),
            _ => radius.control,
        };
        let mut parts = VariantParts {
            fill: states(look.fill),
            text: states(look.text),
            muted: states(look.muted),
            edge: look.edge.map(states),
            radius: UiTokens::corner(px),
        };
        if let Some(ink) = self.host.filter(|_| self.on_fill && self.variant == Variant::GHOST) {
            let tint = |alpha: u8| self.color(Rgba::from(ink.off.rest.egui()).with_alpha(alpha));
            let clear = self.color(Rgba::TRANSPARENT);
            parts.fill = Stateful::new(clear).off(States::new(clear, tint(ON_FILL_HOVER_ALPHA), tint(ON_FILL_PRESSED_ALPHA), clear));
            parts.text = ink.clone();
            parts.muted = ink.clone();
        }
        parts
    }

    /// The token group `G` for this token set: derived from the tokens with the theme's values under `G::PATH` laid
    /// over it, built on the first read and cached by `(TypeId::of::<G>(), UiTokens::key)`.
    pub fn token_group<G: TokenGroup>(&self) -> G {
        let cache_key = (TypeId::of::<G>(), self.tokens.key());
        let hit = pass_state::with::<GroupCache, _>(self.ctx, |cache| cache.built.get(&cache_key).cloned());
        if let Some(hit) = hit.and_then(|entry| entry.downcast::<G>().ok()) {
            return (*hit).clone();
        }
        let clash = pass_state::with::<GroupCache, _>(self.ctx, |cache| {
            let clash = cache.paths.iter().any(|(path, ty)| *path == G::PATH && *ty != TypeId::of::<G>());
            if !clash && !cache.paths.iter().any(|(_, ty)| *ty == TypeId::of::<G>()) {
                cache.paths.push((G::PATH, TypeId::of::<G>()));
            }
            clash
        });
        debug_assert!(!clash, "two token group types share the path {}", G::PATH);
        let mut group = G::derive(self.tokens);
        group.overlay(self.tokens.groups());
        // The clone is app code, so it runs before the service lock is taken.
        let shared: Arc<dyn Any + Send + Sync> = Arc::new(group.clone());
        pass_state::with::<GroupCache, _>(self.ctx, |cache| cache.built.insert(cache_key, shared));
        group
    }
}

/// The height, icon side, padding, gap and field widths of a control of `size`.
///
/// The height is the size token, or more when the face that leads the interface stack sets taller rows than the
/// token's type line: the control's vertical padding (the token height less the label role's line height, which
/// the token already holds) around the leading face's line height at the label size. `line_ratio` is that face's
/// line height per point of text (`0` with no stack installed: the token alone).
/// A control height token grown by what a label line under `line_ratio` takes beyond the label's line height.
fn grown(tokens: &UiTokens, token: f32, line_ratio: f32) -> f32 {
    let label = tokens.typography.label;
    token + (line_ratio * label.size - label.line_height).max(0.0)
}

pub(crate) fn control_metrics(tokens: &UiTokens, size: ControlSize, line_ratio: f32) -> ControlMetrics {
    let sizes = &tokens.size;
    let grown = |token: f32| grown(tokens, token, line_ratio);
    let pad = tokens.space.pad.control;
    let gap = tokens.space.gap.inline;
    ControlMetrics::at(
        size,
        &BySize { sm: grown(sizes.control.sm), md: grown(sizes.control.md) },
        &BySize { sm: sizes.icon.sm, md: sizes.icon.md },
        &BySize { sm: pad, md: pad },
        &BySize { sm: gap, md: gap },
        &BySize { sm: sizes.length.field.sm, md: sizes.length.field.md },
        &BySize { sm: sizes.length.number.sm, md: sizes.length.number.md },
    )
}
