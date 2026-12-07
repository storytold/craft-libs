//! The look and the comparisons of the theme workspaces' preview: the modes it shows, its contrast and density, what
//! it shows in place of the document, the theme it is compared with, its zoom and its highlights. The context bar binds
//! these values and the View commands set them, so a control and its command always agree.

use super::appearance::{CONTRASTS, DENSITIES};
use super::commands::ViewCommands;
use craft_behavior::dock::SplitSize;
use craft_theme::{Contrast, ContrastChoice, Mode, Size, ThemeDef, ThemeId, Variants};
use craft_theme_editor::UseGroup;
use craft_ui::contract::ThemeScope;
use craft_ui::runtime::commands::{CommandState, CommandStates, FirePhase};
use std::sync::Arc;

/// Which modes the preview shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PreviewModes {
    /// The light mode.
    #[default]
    Light,
    /// The dark mode.
    Dark,
    /// Both, side by side, light at the start.
    Both,
}

impl PreviewModes {
    /// The modes shown of a theme with `variants`, in order: a theme with one variant shows that one.
    pub fn of(self, variants: Variants) -> Vec<Mode> {
        match (self, variants) {
            (PreviewModes::Both, Variants::Both) => vec![Mode::Light, Mode::Dark],
            (PreviewModes::Dark, _) => vec![variants.mode_for(Mode::Dark)],
            _ => vec![variants.mode_for(Mode::Light)],
        }
    }
}

/// What the preview shows in place of the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Against {
    /// The saved theme: Before and After.
    Saved,
    /// The theme the document is based on: Compare with Base.
    Base,
}

/// The zoom steps, in shares of the preview's room. Fit is 1.
pub const ZOOM_STEPS: [f32; 7] = [0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0];
/// The step of [`ZOOM_STEPS`] that fits the preview's room.
const FIT: usize = 3;
/// The even split between two sides.
const EVEN: SplitSize = SplitSize::Ratio(0.5);

/// The preview's own state.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PreviewState {
    /// The modes shown.
    pub modes: PreviewModes,
    /// The contrast the preview resolves under.
    pub contrast: Contrast,
    /// The density the preview resolves at.
    pub density: Size,
    /// Shown in place of the document until turned off: the menu item or the context bar's button.
    pub latched: Option<Against>,
    /// Shown in place of the document while its key is held.
    pub held: Option<Against>,
    /// The theme shown beside the document.
    pub other: Option<ThemeId>,
    /// Compare with Theme… asked for its picker.
    pub picking: bool,
    /// The step of [`ZOOM_STEPS`] the preview shows at.
    pub zoom: usize,
    /// Whether the places of the selection are outlined.
    pub uses: bool,
    /// The one Used by row whose places are outlined in place of all of the selection's, while it is the selection's.
    pub uses_of: Option<UseGroup>,
    /// The pick tool is on: hover outlines the element under the pointer and a click selects it.
    pub pick: bool,
    /// Whether the places whose colour differs from the saved theme are outlined.
    pub changes: bool,
    /// The share of the light side when both modes show.
    pub modes_split: SplitSize,
    /// The share of the document's row when another theme shows below it.
    pub themes_split: SplitSize,
}

impl Default for PreviewState {
    fn default() -> Self {
        PreviewState {
            modes: PreviewModes::default(),
            contrast: Contrast::Standard,
            density: Size::default(),
            latched: None,
            held: None,
            other: None,
            picking: false,
            zoom: FIT,
            uses: true,
            uses_of: None,
            pick: false,
            changes: false,
            modes_split: EVEN,
            themes_split: EVEN,
        }
    }
}

/// What the View commands' states read beyond the preview's own state.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct PreviewFacts {
    /// The document's variants; `None` without a document.
    pub variants: Option<Variants>,
    /// The document differs from its saved theme.
    pub changed: bool,
    /// The document's base theme is listed.
    pub has_base: bool,
}

impl PreviewFacts {
    /// The facts of a document with `variants` (`None` without one), `changed` since saved, whose base `has_base`.
    pub fn new(variants: Option<Variants>, changed: bool, has_base: bool) -> Self {
        PreviewFacts { variants, changed, has_base }
    }
}

impl PreviewState {
    /// What the preview shows in place of the document: a held key first, then the latched comparison.
    pub fn against(&self) -> Option<Against> {
        self.held.or(self.latched)
    }

    /// The theme the document's row shows: the saved theme or the base in place of the draft while the preview
    /// compares with one (the draft when the base is not listed); `None` for the draft itself.
    pub fn in_place(&self, saved: &Arc<ThemeDef>, base: Option<&Arc<ThemeDef>>) -> Option<Arc<ThemeDef>> {
        match self.against()? {
            Against::Saved => Some(Arc::clone(saved)),
            Against::Base => base.cloned(),
        }
    }

    /// The zoom, as a share of the preview's room.
    pub fn zoom(&self) -> f32 {
        ZOOM_STEPS.get(self.zoom).copied().unwrap_or(1.0)
    }

    /// The mode the panels show while the preview shows `variants`' modes: the first one shown.
    pub fn shown_mode(&self, variants: Variants) -> Mode {
        self.modes.of(variants)[0]
    }

    /// Runs `command` with the `value` its parameters name. `key` is the phase of the key that fired it, `None` for a
    /// menu row, a button or the palette: Before and After and Compare with Base show while their key is held, and
    /// toggle from anywhere else. False for a command the preview does not own.
    pub fn run(&mut self, command: ViewCommands, value: &str, key: Option<FirePhase>) -> bool {
        match command {
            ViewCommands::Light => self.modes = PreviewModes::Light,
            ViewCommands::Dark => self.modes = PreviewModes::Dark,
            ViewCommands::SideBySide => self.modes = PreviewModes::Both,
            ViewCommands::Contrast => {
                self.contrast = match CONTRASTS.parse(value) {
                    Some(ContrastChoice::High) => Contrast::High,
                    Some(ContrastChoice::Standard) => Contrast::Standard,
                    _ => self.contrast,
                }
            }
            ViewCommands::Density => self.density = DENSITIES.parse(value).unwrap_or(self.density),
            ViewCommands::BeforeAfter => self.compare(Against::Saved, key),
            ViewCommands::CompareBase => self.compare(Against::Base, key),
            // While another theme shows, the item is checked and ends the compare.
            ViewCommands::CompareTheme if self.other.is_some() => self.other = None,
            ViewCommands::CompareTheme => self.picking = true,
            ViewCommands::ShowUses => self.show_uses(!self.uses),
            ViewCommands::PickTool => self.pick = !self.pick,
            ViewCommands::HighlightChanges => self.changes = !self.changes,
            ViewCommands::ZoomIn => self.zoom = (self.zoom + 1).min(ZOOM_STEPS.len() - 1),
            ViewCommands::ZoomOut => self.zoom = self.zoom.saturating_sub(1),
            ViewCommands::ZoomFit => self.zoom = FIT,
            _ => return false,
        }
        true
    }

    /// Outlines the selection's places, or stops; either way every place of the selection, not one Used by row.
    pub fn show_uses(&mut self, on: bool) {
        self.uses = on;
        self.uses_of = None;
    }

    fn compare(&mut self, against: Against, key: Option<FirePhase>) {
        match key {
            Some(FirePhase::Press) => self.held = Some(against),
            Some(FirePhase::Release) if self.held == Some(against) => self.held = None,
            Some(_) => {}
            None => self.latched = if self.latched == Some(against) { None } else { Some(against) },
        }
    }

    /// The states of the commands the preview owns: the shown values checked, a mode the document lacks off, Before
    /// and After only for a changed document and Compare with Base only for a listed base.
    pub fn states(&self, states: &mut CommandStates, facts: PreviewFacts) {
        let has = |mode: Variants| facts.variants.is_none_or(|variants| variants == Variants::Both || variants == mode);
        let modes = [
            (ViewCommands::Light, PreviewModes::Light, has(Variants::LightOnly)),
            (ViewCommands::Dark, PreviewModes::Dark, has(Variants::DarkOnly)),
            (ViewCommands::SideBySide, PreviewModes::Both, facts.variants.is_none_or(|variants| variants == Variants::Both)),
        ];
        for (command, modes, enabled) in modes {
            states.set(command, CommandState::new().enabled(enabled).checked(self.modes == modes));
        }
        let contrast = if self.contrast == Contrast::High { ContrastChoice::High } else { ContrastChoice::Standard };
        for (command, shown) in [(ViewCommands::Contrast, CONTRASTS.name(contrast)), (ViewCommands::Density, DENSITIES.name(self.density))] {
            for (name, _) in ViewCommands::choices(command) {
                states.set(ViewCommands::choice(command, name), CommandState::new().checked(name == shown));
            }
        }
        states.set(ViewCommands::BeforeAfter, CommandState::new().enabled(facts.changed).checked(self.against() == Some(Against::Saved)));
        states.set(ViewCommands::CompareBase, CommandState::new().enabled(facts.has_base).checked(self.against() == Some(Against::Base)));
        states.set(ViewCommands::CompareTheme, CommandState::new().checked(self.other.is_some()));
        states.set(ViewCommands::ShowUses, CommandState::new().checked(self.uses));
        states.set(ViewCommands::PickTool, CommandState::new().checked(self.pick));
        states.set(ViewCommands::HighlightChanges, CommandState::new().enabled(facts.changed).checked(self.changes));
        states.set(ViewCommands::ZoomIn, CommandState::new().enabled(self.zoom + 1 < ZOOM_STEPS.len()));
        states.set(ViewCommands::ZoomOut, CommandState::new().enabled(self.zoom > 0));
        states.set(ViewCommands::ZoomFit, CommandState::new().enabled(self.zoom != FIT));
    }

    /// The values [`PreviewState::states`] reads, for the key of the command states.
    pub fn command_key(&self) -> [u8; 9] {
        let against = |against: Option<Against>| against.map_or(0, |against| against as u8 + 1);
        [
            self.modes as u8,
            u8::from(self.contrast == Contrast::High),
            u8::from(self.density == Size::Compact),
            against(self.latched),
            against(self.held),
            u8::from(self.other.is_some()),
            u8::from(self.uses) | u8::from(self.changes) << 1,
            u8::from(self.pick),
            self.zoom as u8,
        ]
    }

    /// The sides of the preview: one column per mode shown, one row per theme (`document`, then `other` when set),
    /// each under its own scope. `document` and `other` are the scopes of their themes, without a mode.
    pub fn sides(&self, document: Row, other: Option<Row>) -> Vec<Side> {
        let columns = self.modes.of(document.variants);
        let rows = std::iter::once(document).chain(other);
        rows.enumerate()
            .flat_map(|(row, theme)| {
                columns.iter().enumerate().map(move |(column, &mode)| Side {
                    row,
                    column,
                    mode,
                    scope: theme.scope.clone().mode(mode).contrast(self.contrast).density(self.density),
                })
            })
            .collect()
    }
}

/// One theme the preview shows: its scope and its variants.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Row {
    /// The scope of the theme, without a mode, contrast or density.
    pub scope: ThemeScope,
    /// Its variants.
    pub variants: Variants,
}

impl Row {
    /// The row of `theme` under `scope`.
    pub fn new(scope: ThemeScope, theme: &Arc<ThemeDef>) -> Self {
        Row { scope, variants: theme.variants }
    }
}

/// One picture of the scene: a theme in a mode.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Side {
    /// Its row: 0 for the document, 1 for the compared theme.
    pub row: usize,
    /// Its column: one per mode shown.
    pub column: usize,
    /// The mode it shows.
    pub mode: Mode,
    /// What it resolves its tokens under.
    pub scope: ThemeScope,
}

impl Side {
    /// The inspected region the side's scene shows in: the pick tool and the highlights read its record.
    pub fn region(&self) -> egui::Id {
        preview_region(self.row, self.mode)
    }
}

/// The inspected region of the side of theme row `row` showing `mode`. Keyed by mode, not by column, so a pick in one
/// mode never resolves to the element of another mode's scene when the columns change.
pub fn preview_region(row: usize, mode: Mode) -> egui::Id {
    egui::Id::NULL.with("gallery.preview.side").with(row).with(mode == Mode::Dark)
}
