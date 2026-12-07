//! Where the editor's edits go: the scope (all apps or one app, standard or high contrast) and the modes, and the
//! compound edits that write a role, a seed or a shape field there as one undo step.

use crate::session::Compound;
use craft_theme::edit::{Edit, PinSlot, Seed, ShapeValue};
use craft_theme::{AppId, Contrast, Mode, Rgba, ThemeDef, Variants};
use craft_ui::contract::PlainData;

/// The pin map the editor writes: the theme's (all apps) or one app's, standard or high contrast. The app is the
/// workspace's ([`ThemeWorkspace::app`](crate::ThemeWorkspace::app)); the contrast is the one the preview shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub struct Scope {
    /// The app whose values edits write; `None` writes the theme's, which every app shows.
    pub app: Option<AppId>,
    /// High contrast writes the high-contrast pins.
    pub contrast: Contrast,
}

impl Scope {
    /// The scope of `app` (`None`: all apps) in `contrast`.
    pub fn new(app: Option<AppId>, contrast: Contrast) -> Self {
        Scope { app, contrast }
    }

    /// The pin map the scope writes.
    pub fn slot(&self) -> PinSlot {
        PinSlot { app: self.app.clone(), high_contrast: self.contrast == Contrast::High }
    }

    /// The scope as a code: `all apps` or the app's id, with `◑ hc` in high contrast.
    pub fn code(&self) -> String {
        let mut code = self.app.as_ref().map_or_else(|| "all apps".to_owned(), |app| app.as_str().to_owned());
        if self.contrast == Contrast::High {
            code.push_str(" ◑ hc");
        }
        code
    }
}

/// Whether an edit writes every mode of the theme (the ☀☾ link, on by default) or the one it is made in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum ModeLink {
    /// Edits write every mode.
    #[default]
    Linked,
    /// Edits write the mode they are made in.
    Unlinked,
}

/// The modes one edit writes: every mode the theme has (the ☀☾ link on), or one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum Modes {
    /// Every mode of the theme.
    Linked,
    /// One mode.
    One(Mode),
}

impl Modes {
    /// The modes an edit made in `mode` writes under `link`.
    pub fn of(link: ModeLink, mode: Mode) -> Modes {
        match link {
            ModeLink::Linked => Modes::Linked,
            ModeLink::Unlinked => Modes::One(mode),
        }
    }

    /// The modes of `theme` an edit writes: a one-mode theme has one whichever is asked for.
    pub fn in_theme(self, theme: &ThemeDef) -> Vec<Mode> {
        match (self, theme.variants) {
            (Modes::Linked, Variants::Both) => vec![Mode::Light, Mode::Dark],
            (Modes::Linked, variants) => vec![variants.mode_for(Mode::Light)],
            (Modes::One(mode), variants) => vec![variants.mode_for(mode)],
        }
    }

    /// The modes as a code: `☀☾`, `☀` or `☾`.
    pub fn code(self) -> &'static str {
        match self {
            Modes::Linked => "☀☾",
            Modes::One(Mode::Light) => "☀",
            Modes::One(Mode::Dark) => "☾",
        }
    }
}

/// What a role edit writes in each mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum RoleWrite {
    /// A colour set by hand.
    Color(Rgba),
    /// The value of another role.
    Reference(craft_theme::ColorToken),
    /// No pin: the role follows its source again.
    Follow,
}

/// `write` of `token` in `scope`, in each of `modes` the theme has: one undo step. A first value in an app's scope adds
/// the app's section with it, and following the source again in its last value removes the section ([`craft_theme::edit`]).
pub fn role_edit(theme: &ThemeDef, scope: &Scope, modes: Modes, token: craft_theme::ColorToken, write: RoleWrite) -> Compound {
    let edits: Vec<Edit> = modes
        .in_theme(theme)
        .into_iter()
        .map(|mode| {
            let slot = scope.slot();
            match write {
                RoleWrite::Color(color) => Edit::SetPin { slot, mode, token, color },
                RoleWrite::Reference(target) => Edit::SetReference { slot, mode, token, target },
                RoleWrite::Follow => Edit::ClearPin { slot, mode, token },
            }
        })
        .collect();
    edits.into()
}

/// `seed` set to `color` in `modes`: linked sets the seed and drops each mode's own value, so every mode shows `color`;
/// one mode sets that mode's own value. A one-mode theme sets the seed. Seeds belong to the theme: no app or contrast
/// has its own.
pub fn seed_edit(theme: &ThemeDef, modes: Modes, seed: Seed, color: Rgba) -> Compound {
    match (modes, theme.variants) {
        (Modes::One(mode), Variants::Both) => Edit::SetModeSeed { mode, seed, color: Some(color) }.into(),
        _ => {
            let mut edits = vec![Edit::SetSeed { seed, color }];
            for mode in [Mode::Light, Mode::Dark] {
                if craft_theme::edit::read(theme, &craft_theme::edit::Key::ModeSeed(mode, seed)).is_some() {
                    edits.push(Edit::SetModeSeed { mode, seed, color: None });
                }
            }
            edits.into()
        }
    }
}

/// One shape field set in `scope`: the theme's shape for all apps, the app's own shape (merged over the theme's) in an
/// app's scope. Shape has no high-contrast value.
pub fn shape_edit(scope: &Scope, value: ShapeValue) -> Compound {
    match &scope.app {
        None => Edit::SetShape(value).into(),
        Some(app) => Edit::SetAppShape { app: app.clone(), value }.into(),
    }
}
