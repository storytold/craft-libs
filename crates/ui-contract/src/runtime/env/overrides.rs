//! Changes to the inherited values for a stretch of code: Overrides, with_env and ThemeScope, and a region that is a
//! layout room of its own (in_room).

use super::app_values::AppValues;
use super::host_words::overlaid_words;
use super::tokens::{same_def, tokens_for};
use super::{Env, Restore, Scoped};
use crate::runtime::egui::child;
use crate::style::TokenChange;
use craft_behavior::MotionMode;
use craft_i18n::{Direction, WordRows, Words};
use craft_theme::{AccentSeeds, Contrast, ControlSize, Mode, Size, ThemeDef};
use egui::{Context, Rect, Ui, UiBuilder};
use std::sync::Arc;

/// Token-changing values for a container: the container itself (its surface, header, rules, scroll bars, pads and
/// focus ring), its regions and body, and every layer opened from them resolve their tokens from another theme
/// definition, accent, mode, contrast or density. Each value left unset is inherited.
///
/// The token cache keys a definition by its `Arc` first: a caller keeps one `Arc` per definition (a draft replaced on
/// each committed edit) and the scope resolves it once, however many frames show it.
#[derive(Clone, Default)]
pub struct ThemeScope {
    theme: Option<Arc<ThemeDef>>,
    accent: Option<AccentSeeds>,
    mode: Option<Mode>,
    contrast: Option<Contrast>,
    density: Option<Size>,
    message: bool,
    adjustments: Vec<&'static crate::style::TokenAdjust>,
    own_icons: Vec<&'static crate::style::OwnIcons>,
}

impl ThemeScope {
    /// A scope that changes nothing: every value is inherited.
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolves from `def`: a draft in a theme editor, a theme in a preview card.
    pub fn theme(mut self, def: Arc<ThemeDef>) -> Self {
        self.theme = Some(def);
        self
    }

    /// Seeds the accent with `seeds` over whichever theme resolves, as the root's accent does: an app's brand colour on
    /// its update prompt.
    pub fn accent(mut self, seeds: AccentSeeds) -> Self {
        self.accent = Some(seeds);
        self
    }

    /// Resolves in `mode`: a plot that is dark in every theme, a preview of the other mode.
    pub fn mode(mut self, mode: Mode) -> Self {
        self.mode = Some(mode);
        self
    }

    /// Resolves under `contrast`.
    pub fn contrast(mut self, contrast: Contrast) -> Self {
        self.contrast = Some(contrast);
        self
    }

    /// Resolves at the density preset `density`.
    pub fn density(mut self, density: Size) -> Self {
        self.density = Some(density);
        self
    }

    /// Resolves the set a message box reads in: FilmCraft's message prompts' text, title and answers
    /// (`typography.message_body`, `typography.message_title`, `size.dialog.message_button`), as the changes of the
    /// scopes around this one leave them.
    pub fn message_box(mut self, on: bool) -> Self {
        self.message = on;
        self
    }

    /// Changes the scope's resolved tokens with `adjust`, after the changes of the scopes around it.
    pub fn adjust(mut self, adjust: &'static crate::style::TokenAdjust) -> Self {
        self.adjustments.push(adjust);
        self
    }

    /// Draws the app's own icons of `list` in the scope, over those of the scopes around it.
    pub fn own_icons(mut self, list: &'static crate::style::OwnIcons) -> Self {
        self.own_icons.push(list);
        self
    }

    /// Puts the scope's tokens into `scoped`.
    pub(crate) fn apply(&self, ctx: &Context, scoped: &mut Scoped) {
        let mut inputs = (*scoped.token_inputs).clone();
        if let Some(def) = &self.theme {
            inputs.theme = def.id.clone();
            inputs.theme_def = Some(def.clone());
        }
        if let Some(accent) = self.accent {
            inputs.accent = Some(accent);
        }
        if let Some(mode) = self.mode {
            inputs.mode = mode;
        }
        if let Some(contrast) = self.contrast {
            inputs.contrast = contrast;
        }
        if let Some(density) = self.density {
            inputs.density = density;
        }
        if self.message && inputs.changes.last() != Some(&TokenChange::MessageBox) {
            inputs.changes.push(TokenChange::MessageBox);
        }
        inputs.changes.extend(self.adjustments.iter().copied().map(TokenChange::Adjust));
        inputs.own_icons.scopes.extend(&self.own_icons);
        let inherited = scoped.inherited_mut();
        inherited.tokens = tokens_for(ctx, &inputs);
        inherited.token_inputs = Arc::new(inputs);
    }
}

impl PartialEq for ThemeScope {
    fn eq(&self, other: &Self) -> bool {
        same_def(&self.theme, &other.theme)
            && self.accent == other.accent
            && self.mode == other.mode
            && self.contrast == other.contrast
            && self.density == other.density
            && self.message == other.message
            && self.adjustments == other.adjustments
            && self.own_icons == other.own_icons
    }
}

impl std::fmt::Debug for ThemeScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThemeScope")
            .field("theme", &self.theme.as_ref().map(|def| &def.id))
            .field("accent", &self.accent)
            .field("mode", &self.mode)
            .field("contrast", &self.contrast)
            .field("density", &self.density)
            .field("message", &self.message)
            .field("adjustments", &self.adjustments)
            .field("own_icons", &self.own_icons)
            .finish()
    }
}

/// How the wheel takers of a scope take the wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WheelScope {
    /// A value control takes the wheel only while focused or armed; every other taker whenever the pointer is over it.
    #[default]
    Plain,
    /// A value control that senses the wheel takes it without focus: the sliders of an adjustment dialog. A focused text
    /// field (a number field) takes it only with the pointer over it. A control that a scroll or another layout
    /// change brings under a still pointer takes it only once the pointer moves or presses; a focused control under the
    /// pointer takes it anyway. A control that first shows under the pointer where nothing scrolled takes it at once.
    Free,
    /// Every taker takes the wheel only while focused or armed: a card in a scrolling overview. Wins over a `Free` set
    /// inside it, so a scroll of the overview never stops on a story's slider.
    Gated,
    /// Value controls that sense the wheel edit on a dominant horizontal swipe or Shift-wheel
    /// under the pointer. Vertical scrolling edits only after an explicit press and only until
    /// the pointer leaves; keyboard focus survives but never rearms wheel editing. Other takers
    /// are unchanged. An outer `Gated` scope still wins.
    Directional,
    /// An options bar: a value control that senses the wheel takes it without focus, as in `Free`, except a text
    /// field (a number field), which takes it only while focused, and then only with the pointer over the part of
    /// the scope [`with_env`] showed (`Scoped::wheel_area`); with the pointer outside it (over the canvas), the field's
    /// share of the wheel (a vertical wheel, or Shift's) goes to neither the field nor the view. A plain horizontal wheel
    /// is not that share and still reaches the view. The area is the clip and `max_rect` of the `Ui` that opens the
    /// scope, so open it in a `Ui` limited to the bar's own space (not a panel or column that also holds the canvas),
    /// or the canvas is inside the area.
    Bar,
    /// No value control takes the wheel, focused, armed or not: the wheel and a trackpad's swipe scroll the region
    /// around them (a develop workspace's column of settings, where a scroll must never move a value). Other takers
    /// are unchanged.
    Scroll,
}

/// Changes to the inherited values for a stretch of code.
#[derive(Default)]
#[non_exhaustive]
pub struct Overrides {
    /// The ambient control size.
    pub size: Option<ControlSize>,
    /// Only `false` has an effect.
    pub enabled: Option<bool>,
    /// Only `true` has an effect.
    pub read_only: Option<bool>,
    /// Has no effect inside a `WheelScope::Gated` scope.
    pub wheel: Option<WheelScope>,
    /// Can only lower the mode.
    pub motion: Option<MotionMode>,
    /// Also the child `Ui`'s direction and layout.
    pub direction: Option<Direction>,
    /// The flow direction alone (layout order, arrow keys and roving, and the child `Ui`'s layout): the paragraph
    /// direction of text stays the inherited one. A strip mirrored to follow something physical (the macOS traffic
    /// lights at the right end) keeps its labels reading as the interface does. Wins over `direction`'s flow.
    pub flow: Option<Direction>,
    /// The words of the scope and everything inside it.
    pub words: Option<WordsOverride>,
    /// App values set for the scope.
    pub values: AppValues,
    /// The tokens the scope resolves: a theme, a mode, a density or a change of its own.
    pub theme: Option<ThemeScope>,
    /// The token changes `adjust_tokens` added; they run after those of `theme`.
    token_adjustments: Vec<&'static crate::style::TokenAdjust>,
    /// The lists `own_icons` added; they go over those of `theme`.
    own_icons: Vec<&'static crate::style::OwnIcons>,
    /// The changes `change` added.
    changes: Vec<&'static dyn super::changes::AnyChange>,
    /// The adjustments `adjust` added.
    adjustments: Vec<&'static dyn crate::style::AnyAdjust>,
    /// The child `Ui`'s id salt, as `ui.push_id` gives it: the ids of what it shows derive from it.
    pub id_salt: Option<egui::Id>,
    /// The child `Ui`'s scope id itself, whatever holds it: what it shows keeps its ids, and the focus, when the caller
    /// moves it from one body to another (a `Row` to a `Stack`). Wins over `id_salt`. One scope of an id shows at a time.
    pub scope_id: Option<egui::Id>,
}

/// How a scope changes the built-in text: the only override path for words.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum WordsOverride {
    /// These words stand in for the inherited ones.
    Replace(Arc<Words>),
    /// These rows win over the inherited words; every other word reads as before.
    Overlay(WordRows),
}

impl Overrides {
    /// Changes the options of every component of the change's type in the scope, those composites build inside
    /// included.
    pub fn change(&mut self, change: &'static dyn super::changes::AnyChange) -> &mut Self {
        self.changes.push(change);
        self
    }

    /// Changes the resolved tokens of the scope with `adjust`, after those of the scopes around this one.
    pub fn adjust_tokens(&mut self, adjust: &'static crate::style::TokenAdjust) -> &mut Self {
        self.token_adjustments.push(adjust);
        self
    }

    /// Draws the app's own icons of `list` in the scope, over those of `theme` and of the scopes around this one.
    pub fn own_icons(&mut self, list: &'static crate::style::OwnIcons) -> &mut Self {
        self.own_icons.push(list);
        self
    }

    /// Changes the styles of the adjustment's type in the scope, the components composites are made of included. It
    /// runs after the app's adjustments and those of the scopes around this one.
    pub fn adjust(&mut self, adjust: &'static dyn crate::style::AnyAdjust) -> &mut Self {
        self.adjustments.push(adjust);
        self
    }

    fn apply(self, ctx: &Context, scoped: &mut Scoped) {
        if self.theme.is_some() || !self.token_adjustments.is_empty() || !self.own_icons.is_empty() {
            let mut theme = self.theme.unwrap_or_default();
            theme.adjustments.extend(self.token_adjustments);
            theme.own_icons.extend(self.own_icons);
            theme.apply(ctx, scoped);
        }
        if let Some(size) = self.size {
            scoped.size = size;
        }
        if self.enabled == Some(false) {
            scoped.enabled = false;
        }
        if self.read_only == Some(true) {
            scoped.read_only = true;
        }
        if let Some(wheel) = self.wheel
            && scoped.wheel != WheelScope::Gated
        {
            scoped.wheel = wheel;
        }
        if let Some(motion) = self.motion {
            let inherited = scoped.inherited_mut();
            inherited.motion.mode = inherited.motion.mode.lowered_by(motion);
        }
        if let Some(direction) = self.direction {
            scoped.direction = direction;
            scoped.text_direction = direction;
        }
        if let Some(flow) = self.flow {
            scoped.direction = flow;
        }
        match self.words {
            Some(WordsOverride::Replace(words)) => scoped.inherited_mut().words = words,
            Some(WordsOverride::Overlay(rows)) => {
                let words = overlaid_words(ctx, &scoped.words, rows);
                scoped.inherited_mut().words = words;
            }
            None => {}
        }
        scoped.extend_values(&self.values);
        if !self.changes.is_empty() {
            let mut values = AppValues::default();
            values.set(scoped.values.get::<super::changes::Changes>().with(&self.changes));
            scoped.extend_values(&values);
            scoped.has_changes = true;
        }
        if !self.adjustments.is_empty() {
            let mut values = AppValues::default();
            let mut adjustments = scoped.values.get::<crate::style::Adjustments>();
            adjustments.extend(self.adjustments);
            values.set(adjustments);
            scoped.extend_values(&values);
        }
    }
}

/// Runs `body` in a child `Ui` with `set`'s changes applied to the inherited values. A scope that disables
/// disables its child `Ui`; one that changes direction builds the child with an explicit layout and never
/// inherits the parent's.
///
/// The components the child `Ui` shows are children of the body around `ui` as those shown in `ui` itself are, on its
/// line and in its cells. It is the craft form of `ui.scope` and
/// `ui.push_id` (`Overrides::id_salt`) around craft content: what a body sets up for its children in flow does not
/// reach a `Ui` egui code makes below the body's own (`Env::of`). Content laid out along the other axis goes in a
/// craft `Row` or `Stack`, a body of its own.
pub fn with_env<R>(ui: &mut Ui, set: impl FnOnce(&mut Overrides), body: impl FnOnce(&mut Ui) -> R) -> R {
    let mut overrides = Overrides::default();
    set(&mut overrides);
    let id = match (overrides.scope_id.take(), overrides.id_salt.take()) {
        (Some(scope), _) => child::ScopeId::Own(scope),
        (None, Some(salt)) => child::ScopeId::Salted(salt),
        (None, None) => child::ScopeId::Unsalted,
    };
    let outer = Env::of(ui);
    let ctx = ui.ctx().clone();
    // A bar scope's focused text fields take the wheel over what of the scope shows: the clip at its start.
    let bar = overrides.wheel == Some(WheelScope::Bar);
    let shown = ui.clip_rect().intersect(ui.max_rect());
    let mut opens_bar = false;
    let inner = outer.derive(|scoped| {
        overrides.apply(&ctx, scoped);
        if bar && scoped.wheel == WheelScope::Bar {
            scoped.wheel_area = Some(shown);
            opens_bar = true;
        }
    });
    if opens_bar {
        // The area is where the scope shows now: a record open around it replays only here.
        crate::runtime::replay::note_bar(&ctx);
    }
    let direction = (inner.direction != outer.direction).then(|| inner.direction.is_rtl());
    let disabled = !inner.enabled;
    child::scope(ui, id, disabled, direction, |child| {
        let _restore = Restore { ctx: &ctx, installed: Some(Env::install_for(child, inner)) };
        body(child)
    })
}

/// Runs `body` in `ui` itself with `set`'s app values over the inherited ones. No child `Ui` is made, so what `body`
/// shows takes its place in `ui`'s own flow as it would without them: for values that change no layout
/// (`PressKeepsFocus` around a header's items). A change of size, direction or enablement goes through [`with_env`].
pub fn with_values<R>(ui: &mut Ui, set: impl FnOnce(&mut AppValues), body: impl FnOnce(&mut Ui) -> R) -> R {
    let mut values = AppValues::default();
    set(&mut values);
    let inner = Env::of(ui).derive(|scoped| scoped.extend_values(&values));
    Env::run_in(ui, inner, body)
}

/// Runs `body` in a child `Ui` held to `rect` and clipped to it, as a layout room of its own: the flow grid, content
/// column and fill sharing of the body around it do not reach in, so a child that fills takes `rect`, whatever else
/// that body holds. A split pane's body and a dock group's view show here.
pub fn in_room<R>(ui: &mut Ui, rect: Rect, body: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let room = Env::of(ui).new_room();
    ui.scope_builder(UiBuilder::new().max_rect(rect), |child| {
        child.shrink_clip_rect(rect);
        let _restore = Restore { ctx: &ctx, installed: Some(Env::install_for(child, room)) };
        body(child)
    })
    .inner
}
