//! `Adjust` and `TokenAdjust`: an app's changes to a component's style and to the tokens of a scope, starting from the
//! shared ones.

use super::cx::StyleCx;
use super::look::ComponentStyle;
use crate::contract::MemoProps;
use crate::runtime::env::EnvValue;
use std::any::{Any, TypeId};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// A named change to the style `S` of a component. It runs after the component's own style function, so whatever it
/// leaves alone keeps following the theme, the density and later changes to the shared look. Values taken from the
/// tokens follow the theme, dark mode and high contrast. A fixed value stays the same in every theme.
///
/// An app declares it once, as a `static`, and applies it where it needs it:
///
/// - `Looks::adjust(&TIGHT)`: every component with that style, in the whole app.
/// - `Overrides::adjust(&TIGHT)` in `with_env`: everything shown inside, the parts of composites included.
/// - `Props::adjust(&TIGHT)`: one instance, which may take several.
///
/// They run in that order, each on what the one before it made.
///
/// It runs after the contrast pass, so high contrast does not bring back what it takes away: a change that removes an edge
/// or a fill, or makes a line thinner, asks [`StyleCx::contrast`] first.
///
/// An app value (`RootEnv::values`, `Overrides::values`) that picks between looks, such as `ScrollBarRest`,
/// `SectionRhythm` or `FloatingGroupLook`, sets what the style starts from. An `Adjust` runs on top of it and wins,
/// wherever each of them is set.
///
/// The looks that components share are styles as well: `ScrollStyle` (scroll bars and the marks at scrolled edges) and
/// `ContainerStyle` (the rules, the header's band and the room between a container's regions). They take an app's and
/// an area's changes; for one component the area is that component.
///
/// ```ignore
/// static TIGHT: Adjust<ButtonStyle> = Adjust::new("myapp.tight-button", |style, _| {
///     style.metrics.gap = 2.0;
/// });
/// ```
pub struct Adjust<S: 'static> {
    id: &'static str,
    apply: fn(&mut S, &StyleCx<'_>),
}

impl<S: ComponentStyle> Adjust<S> {
    /// The change `apply`, named `id`: `"app.name"`, which a search finds. Styles are cached by the adjustment, so
    /// `apply` reads nothing but the style and the `StyleCx`.
    pub const fn new(id: &'static str, apply: fn(&mut S, &StyleCx<'_>)) -> Self {
        Adjust { id, apply }
    }
}

impl<S> std::fmt::Debug for Adjust<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Adjust({})", self.id)
    }
}

/// The style field `value` where an adjustment made it larger than the `token` it copies, else 0: what a measure takes the
/// largest of, so a component grows with a part an app enlarged and keeps its size while the field is the token, however
/// large an app's own `sizes.json` makes that. A [`TokenAdjust`] changes both.
#[inline]
pub fn grown(value: f32, token: f32) -> f32 {
    if value > token { value } else { 0.0 }
}

/// The side a part is drawn at in a place of the side `room` that does not grow with it: the style field `value`, held to
/// `room` where an adjustment made it larger than the `token` it copies, but never below that token. So a part can be larger
/// than a place that is smaller than the token, as it is there without an adjustment.
pub fn held(value: f32, token: f32, room: f32) -> f32 {
    if value > token { value.min(room.max(token)) } else { value }
}

/// `value` held to `least..=most`, for bounds a style field gives: as `f32::clamp`, but where an app's numbers cross,
/// `least` stands, and one that is not a number holds nothing, instead of the panic.
pub fn within(value: f32, least: f32, most: f32) -> f32 {
    let value = if value > most { most } else { value };
    if value < least { least } else { value }
}

/// A named change to the resolved tokens of a scope: everything shown in it, the layers opened from it and the styles
/// whose fields are closed read the changed tokens. It runs after the theme, the density and the contrast pass.
///
/// ```ignore
/// static QUIET: TokenAdjust = TokenAdjust::new("myapp.quiet", |tokens| tokens.color.text.normal = tokens.color.text.muted);
/// with_env(ui, |o| { o.adjust_tokens(&QUIET); }, |ui| status.show(ui));
/// ```
pub struct TokenAdjust {
    id: &'static str,
    apply: fn(&mut craft_theme::Tokens),
}

impl TokenAdjust {
    /// The change `apply`, named `id`: `"app.name"`, which a search finds. Tokens are cached by the adjustment, so
    /// `apply` reads nothing but the tokens.
    pub const fn new(id: &'static str, apply: fn(&mut craft_theme::Tokens)) -> Self {
        TokenAdjust { id, apply }
    }
}

impl PartialEq for TokenAdjust {
    fn eq(&self, other: &Self) -> bool {
        (self.id, self.apply as usize) == (other.id, other.apply as usize)
    }
}

impl std::fmt::Debug for TokenAdjust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TokenAdjust({})", self.id)
    }
}

/// A change a scope makes to the resolved tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TokenChange {
    /// The set a message box reads in (`ThemeScope::message_box`): body, strong body and label text at the message text's
    /// size (`typography.message_body`), the heading in the message title's style (`typography.message_title`) and the
    /// footer buttons `size.dialog.message_button` high.
    MessageBox,
    /// `ThemeScope::adjust`.
    Adjust(&'static TokenAdjust),
}

impl TokenChange {
    /// Runs the change on `tokens`.
    pub(crate) fn run(self, tokens: &mut craft_theme::Tokens) {
        match self {
            TokenChange::Adjust(adjust) => (adjust.apply)(tokens),
            TokenChange::MessageBox => {
                let t = &mut tokens.typography;
                let body = t.message_body;
                t.body = body;
                t.body_strong = craft_theme::TypeStyle { size: body.size, line_height: body.line_height, ..t.body_strong };
                t.label = craft_theme::TypeStyle { size: body.size, line_height: body.line_height, ..t.label };
                t.heading = t.message_title;
                tokens.size.dialog.button_height = tokens.size.dialog.message_button;
            }
        }
    }
}

mod sealed {
    pub trait Sealed {}
    impl<S: super::ComponentStyle> Sealed for super::Adjust<S> {}
}

/// An `Adjust` of any style, which the scopes and the pipeline hold. Only `Adjust` implements it.
pub trait AnyAdjust: sealed::Sealed + std::fmt::Debug + Send + Sync + 'static {
    /// The id.
    fn id(&self) -> &'static str;
    /// The style type it changes.
    #[doc(hidden)]
    fn style_type(&self) -> TypeId;
    /// Where its function is: two adjustments that share an id by mistake stay apart.
    #[doc(hidden)]
    fn address(&self) -> usize;
    #[doc(hidden)]
    fn apply_to(&self, style: &mut dyn Any, cx: &StyleCx<'_>);
}

impl<S: ComponentStyle> AnyAdjust for Adjust<S> {
    fn id(&self) -> &'static str {
        self.id
    }

    fn style_type(&self) -> TypeId {
        TypeId::of::<S>()
    }

    fn address(&self) -> usize {
        self.apply as usize
    }

    fn apply_to(&self, style: &mut dyn Any, cx: &StyleCx<'_>) {
        if let Some(style) = style.downcast_mut::<S>() {
            (self.apply)(style, cx);
        }
    }
}

impl PartialEq for dyn AnyAdjust {
    fn eq(&self, other: &Self) -> bool {
        (self.id(), self.style_type(), self.address()) == (other.id(), other.style_type(), other.address())
    }
}

impl Hash for dyn AnyAdjust {
    fn hash<H: Hasher>(&self, state: &mut H) {
        (self.id(), self.style_type(), self.address()).hash(state);
    }
}

/// Adjustments in the order they run: those the scopes around a component set, outermost first, or an instance's own.
#[derive(Clone, Debug, Default, PartialEq, Hash, EnvValue, MemoProps)]
#[env(style)]
pub(crate) struct Adjustments {
    #[memo_props(hash = "an adjustment is a static: its id, its style type and its function")]
    list: Arc<Vec<&'static dyn AnyAdjust>>,
}

impl Adjustments {
    /// Puts `added` after these.
    pub(crate) fn extend(&mut self, added: impl IntoIterator<Item = &'static dyn AnyAdjust>) {
        Arc::make_mut(&mut self.list).extend(added);
    }

    /// What an instance's adjustments fold into its style key.
    pub(crate) fn key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }

    /// Whether one of them is for `S`.
    pub(crate) fn has<S: ComponentStyle>(&self) -> bool {
        has::<S>(&self.list)
    }

    /// Runs those for `S` on `style`.
    pub(crate) fn run<S: ComponentStyle>(&self, style: &mut S, cx: &StyleCx<'_>) {
        run(&self.list, style, cx);
    }
}

/// Whether a member of `list` is for `S`.
pub(crate) fn has<S: ComponentStyle>(list: &[&'static dyn AnyAdjust]) -> bool {
    list.iter().any(|adjust| adjust.style_type() == TypeId::of::<S>())
}

/// Runs the members of `list` for `S` on `style`, in order.
pub(crate) fn run<S: ComponentStyle>(list: &[&'static dyn AnyAdjust], style: &mut S, cx: &StyleCx<'_>) {
    for adjust in list.iter().filter(|adjust| adjust.style_type() == TypeId::of::<S>()) {
        adjust.apply_to(style, cx);
    }
}
