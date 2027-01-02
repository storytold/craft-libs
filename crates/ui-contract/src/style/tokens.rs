//! `UiTokens`: the runtime's egui-ready view of one resolved token set.

use super::{AddedIcons, AppIconSet, AppIconSets, IconPacks, Icons, TextWeight};
use crate::fonts::{SEMIBOLD, StackFacts, TAB_TITLE};
use crate::primitives::IconSet;
use craft_theme::{
    AppIconSetId, AppId, AppSizes, Appearance, Contrast, GroupValues, IconPackId, Mode, Size, ThemeDef, Tokens, TypeRole, resolve_sized,
};
use egui::{CornerRadius, FontFamily, FontId};
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

/// Runs `log` the first time `key` is seen: lookups repeat on every repaint and every resolve.
pub(crate) fn log_once(key: String, log: impl FnOnce()) {
    static REPORTED: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
    let mut reported = REPORTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if reported.get_or_insert_with(Default::default).insert(key) {
        log();
    }
}

/// What SVG icons draw from under a theme that names `pack`, with the library packs `packs`: a built-in pack's set; the
/// default set with a library pack in `packs` over it; the default set when the theme names none, and, with a log line
/// the first time, when it names one that is not installed.
fn theme_icons(pack: Option<&IconPackId>, packs: &IconPacks) -> Icons {
    let Some(pack) = pack else { return Icons::default() };
    if let Some(set) = IconSet::of_pack(pack) {
        return Icons { set, ..Icons::default() };
    }
    match packs.get(pack) {
        Some(library) => Icons { set: library.base, pack: Some(Arc::clone(library)), ..Icons::default() },
        None => {
            log_once(format!("pack:{pack}"), || log::warn!("icon pack {pack:?} is not installed; the default icons are drawn"));
            Icons::default()
        }
    }
}

/// The library app-icon set a theme naming `set` draws its apps' icons from: the one in `sets`; none, so every app
/// shows its shipped icon, when the theme names none, names a `craft.` id (no built-in sets exist) or, with a log line
/// the first time, names one that is not loaded.
fn theme_app_icons(set: Option<&AppIconSetId>, sets: &AppIconSets) -> Option<Arc<AppIconSet>> {
    let set = set.filter(|set| !set.is_builtin())?;
    let found = sets.get(set).cloned();
    if found.is_none() {
        log_once(format!("app-icons:{set}"), || log::warn!("app-icon set {set:?} is not installed; the apps' shipped icons are drawn"));
    }
    found
}

/// One resolved token set with the theme's token-group values and a key of their content. Each theme scope
/// (mode, contrast, theme, density, text size) resolves its own; equal sets share a key, so the caches keyed by
/// it hold one entry per distinct set however often a set is rebuilt. The set remembers the mode, contrast and density
/// it was resolved under and the icons its theme draws, and the key covers them. It derefs to the craft-theme tokens, which
/// only `style` reads.
#[derive(Clone, Debug)]
pub struct UiTokens {
    tokens: Arc<Tokens>,
    groups: Arc<GroupValues>,
    mode: Mode,
    contrast: Contrast,
    density: Size,
    icons: Icons,
    /// The library app-icon set the theme names.
    app_icons: Option<Arc<AppIconSet>>,
    /// All solid scroll bars on these tokens share the same contrast-adjusted thumb colours.
    pub(super) solid_thumb: OnceLock<craft_theme::States<super::look::StyleColor>>,
    key: u64,
}

/// Two sets are equal when their content keys are: equal sets share a key.
impl PartialEq for UiTokens {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for UiTokens {}

impl UiTokens {
    /// A token set resolved in `mode` under `contrast` and `density`, with no theme values for token groups, drawing
    /// the default icon set.
    pub fn new(tokens: Arc<Tokens>, mode: Mode, contrast: Contrast, density: Size) -> Self {
        Self::with_icons(tokens, mode, contrast, density, Icons::default(), None)
    }

    /// The tokens `theme` resolves to under `appearance` and `sizes`, with the pins of `app` (`None`: no app's), drawing
    /// the icon pack the theme names (a built-in one, or a library one from `packs`) and the apps' icons from the
    /// app-icon set it names in `app_icons`.
    pub fn of_theme(
        theme: &ThemeDef,
        appearance: Appearance,
        app: Option<&AppId>,
        sizes: &AppSizes,
        packs: &IconPacks,
        app_icons: &AppIconSets,
    ) -> Self {
        Self::of_theme_with_added(theme, appearance, app, sizes, packs, app_icons, None)
    }

    /// [`of_theme`](Self::of_theme), also drawing the icons `added` holds, each with its drawing for the theme's mode.
    pub(crate) fn of_theme_with_added(
        theme: &ThemeDef,
        appearance: Appearance,
        app: Option<&AppId>,
        sizes: &AppSizes,
        packs: &IconPacks,
        app_icons: &AppIconSets,
        added: Option<&Arc<AddedIcons>>,
    ) -> Self {
        let tokens = Arc::new(resolve_sized(theme, appearance, app, sizes).tokens);
        let mode = theme.variants.mode_for(appearance.mode);
        let mut icons = theme_icons(theme.icon_pack.as_ref(), packs);
        icons.added = added.filter(|icons| !icons.is_empty()).map(|icons| (Arc::clone(icons), mode));
        Self::with_icons(tokens, mode, appearance.contrast, appearance.size, icons, theme_app_icons(theme.app_icons.as_ref(), app_icons))
    }

    fn with_icons(tokens: Arc<Tokens>, mode: Mode, contrast: Contrast, density: Size, icons: Icons, app_icons: Option<Arc<AppIconSet>>) -> Self {
        let groups = Arc::new(GroupValues::new());
        let key = content_key(&tokens, &groups, mode, contrast, density, &icons, app_icons.as_deref());
        UiTokens { key, tokens, groups, mode, contrast, density, icons, app_icons, solid_thumb: OnceLock::new() }
    }

    /// This set with `changes` run on it, in order.
    pub(crate) fn changed(&self, changes: &[super::TokenChange]) -> Self {
        let mut tokens = (*self.tokens).clone();
        let cx = super::TokenCx::new(self.mode, self.contrast, self.density);
        for change in changes {
            change.run(&mut tokens, &cx);
        }
        Self::with_icons(Arc::new(tokens), self.mode, self.contrast, self.density, self.icons.clone(), self.app_icons.clone())
    }

    /// This set drawing the app's own icons of `lists`.
    pub(crate) fn with_own_icons(&self, lists: &super::OwnLists) -> Self {
        let icons = Icons { own: lists.clone(), ..self.icons.clone() };
        Self::with_icons(self.tokens.clone(), self.mode, self.contrast, self.density, icons, self.app_icons.clone())
    }

    /// What SVG icons are drawn from.
    pub(crate) fn icons(&self) -> &Icons {
        &self.icons
    }

    /// The library app-icon set the theme names, if it is loaded.
    pub(crate) fn app_icons(&self) -> Option<&Arc<AppIconSet>> {
        self.app_icons.as_ref()
    }

    /// The light or dark mode the set was resolved in: the one the theme shows for the mode asked for.
    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    /// The contrast setting the set was resolved under.
    pub(crate) fn contrast(&self) -> Contrast {
        self.contrast
    }

    /// The density preset the set was resolved under.
    pub(crate) fn density(&self) -> Size {
        self.density
    }

    /// The source tokens.
    pub fn tokens(&self) -> &Arc<Tokens> {
        &self.tokens
    }

    /// Whether the resolved source tokens used by text layout are equal.
    pub(crate) fn same_source_tokens(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.tokens, &other.tokens) || self.tokens == other.tokens
    }

    /// The theme's token-group values.
    pub fn groups(&self) -> &GroupValues {
        &self.groups
    }

    /// Equal for equal sets and distinct for different ones; the token-group and style caches key on it.
    pub fn key(&self) -> u64 {
        self.key
    }

    /// The font of `role`, or the mono face for a mono run. The semibold slot draws in the `semibold` family when the font
    /// stack of `facts` has one, and in the proportional family otherwise, so text never lands in a family with no
    /// faces. The condensed slot draws in the [`TAB_TITLE`] family when the stack has one, and as the semibold slot
    /// otherwise.
    #[cfg(all(feature = "testing", any(test, feature = "suite")))]
    pub(crate) fn font(&self, facts: StackFacts, role: TypeRole, mono: bool) -> FontId {
        self.font_weighted(facts, role, mono, None)
    }

    /// The font of `role` as [`Self::font`] gives it, in the slot of `weight` when there is one and the run is not mono: the
    /// text keeps its role's size. A condensed face is semibold already.
    pub(crate) fn font_weighted(&self, facts: StackFacts, role: TypeRole, mono: bool, weight: Option<TextWeight>) -> FontId {
        let style = if mono { self.typography.mono } else { self.typography.get(role) };
        let slot = match (weight, style.font) {
            (Some(TextWeight::Regular), craft_theme::FontSlot::UiSemibold | craft_theme::FontSlot::UiCondensed) => craft_theme::FontSlot::Ui,
            (Some(TextWeight::Semibold), craft_theme::FontSlot::Ui) => craft_theme::FontSlot::UiSemibold,
            (_, slot) => slot,
        };
        let family = match slot {
            craft_theme::FontSlot::Mono => FontFamily::Monospace,
            craft_theme::FontSlot::Ui => FontFamily::Proportional,
            craft_theme::FontSlot::UiCondensed if facts.tab_title => FontFamily::Name(TAB_TITLE.into()),
            craft_theme::FontSlot::UiSemibold | craft_theme::FontSlot::UiCondensed => {
                if facts.semibold {
                    FontFamily::Name(SEMIBOLD.into())
                } else {
                    FontFamily::Proportional
                }
            }
        };
        FontId::new(style.size, family)
    }

    /// The optical size (`opsz`) a run of `role` is set at, in points: its text size, when the OS interface face draws in
    /// the font stack of `facts`. `None` for mono runs and for the suite's faces, which keep their default.
    pub(crate) fn optical_size(&self, facts: StackFacts, role: TypeRole, mono: bool) -> Option<f32> {
        let style = if mono { self.typography.mono } else { self.typography.get(role) };
        (style.font != craft_theme::FontSlot::Mono && facts.system_ui).then_some(style.size)
    }

    /// `px` as a corner radius, the same at every corner. A radius above 255 clamps; egui clamps a corner to half the shape.
    #[doc(hidden)]
    pub fn corner(px: f32) -> CornerRadius {
        CornerRadius::same(px.round().clamp(0.0, 255.0) as u8)
    }
}

/// The key of a token set: the hash of its resolved values, which are all `f32` and so have no `Hash`.
fn content_key(
    tokens: &Tokens,
    groups: &GroupValues,
    mode: Mode,
    contrast: Contrast,
    density: Size,
    icons: &Icons,
    app_icons: Option<&AppIconSet>,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{tokens:?}{groups:?}").hash(&mut hasher);
    mode.hash(&mut hasher);
    contrast.hash(&mut hasher);
    density.hash(&mut hasher);
    icons.set.hash(&mut hasher);
    icons.pack.as_ref().map(|pack| pack.key()).hash(&mut hasher);
    app_icons.map(AppIconSet::key).hash(&mut hasher);
    if let Some((added, _)) = &icons.added {
        added.key().hash(&mut hasher);
    }
    for lists in [&*icons.own.app, &*icons.own.scopes] {
        lists.len().hash(&mut hasher);
        lists.iter().for_each(|list| list.key().hash(&mut hasher));
    }
    hasher.finish()
}

impl Deref for UiTokens {
    type Target = Tokens;

    fn deref(&self) -> &Tokens {
        &self.tokens
    }
}
