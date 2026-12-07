//! The editor's one selection, which every panel shows at once, and its back and forward history.

use crate::uses::UseGroup;
use craft_theme::app_icons::SmallSize;
use craft_theme::edit::Seed;
use craft_theme::{AppId, ColorToken, Mode};
use craft_ui::contract::PlainData;
use egui::Id;

/// One shape field, as the Basics panel lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum ShapeKey {
    /// The radius offset of controls.
    Controls,
    /// The radius offset of popups.
    Popups,
    /// The radius offset of windows.
    Windows,
    /// The radius offset of panels.
    Panels,
    /// The button radius.
    Buttons,
    /// The edge style.
    Edge,
    /// The slider knob shape.
    Knob,
    /// The well shape.
    Wells,
}

/// Which drawing of an app's icon: the source the others derive from, or a small size's own drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum IconSlot {
    /// The source drawing.
    Source,
    /// The drawing of one small size.
    Small(SmallSize),
}

/// A contrast pair of the suite's rules: a foreground role on a background role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub struct ContrastPair {
    /// The foreground.
    pub fg: ColorToken,
    /// The background.
    pub bg: ColorToken,
}

impl ContrastPair {
    /// `fg` on `bg`.
    pub fn new(fg: ColorToken, bg: ColorToken) -> Self {
        ContrastPair { fg, bg }
    }
}

/// One element of a preview side, as the Inspector's part view shows it: the side's inspected region, the mode the side
/// shows and the component's id in the region's record. The record resolves it each frame, so it follows re-layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub struct PickedPart {
    /// The inspected region of the side the part is in.
    #[plain_data(assume = "an id is a hash")]
    pub region: Id,
    /// The mode the side shows.
    pub mode: Mode,
    /// The component's id.
    #[plain_data(assume = "an id is a hash")]
    pub element: Id,
}

impl PickedPart {
    /// The part `element` of the side showing `mode` in `region`.
    pub fn new(region: Id, mode: Mode, element: Id) -> Self {
        PickedPart { region, mode, element }
    }
}

/// What the editor has selected.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub enum Selection {
    /// Nothing.
    #[default]
    None,
    /// A seed.
    Seed(Seed),
    /// A colour role.
    Role(ColorToken),
    /// An element of the preview.
    Part(PickedPart),
    /// A shape field.
    Shape(ShapeKey),
    /// A size, read-only, by its path such as `size.control.md`.
    Size(String),
    /// An icon of the theme's pack, by its name.
    Icon(String),
    /// A drawing of an app's icon in the theme's app-icon set.
    AppIcon(AppId, IconSlot),
    /// A contrast pair; the Inspector shows its foreground.
    Issue(ContrastPair),
}

impl Selection {
    /// The preview element the selection is.
    pub fn part(&self) -> Option<&PickedPart> {
        match self {
            Selection::Part(part) => Some(part),
            _ => None,
        }
    }

    /// The colour role the selection shows: a role, or a contrast pair's foreground.
    pub fn role(&self) -> Option<ColorToken> {
        match self {
            Selection::Role(token) => Some(*token),
            Selection::Issue(pair) => Some(pair.fg),
            _ => None,
        }
    }
}

/// The most entries back or forward the history keeps.
const HISTORY: usize = 100;

/// The selection and the ones before and after it, which the Inspector's ◀ ▶ step through.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PlainData)]
pub struct Selected {
    now: Selection,
    outlined: Option<Outlined>,
    back: Vec<Selection>,
    forward: Vec<Selection>,
}

/// What the preview outlines because Show Uses asked for it: one role, and the one Used by row of it when a row was
/// chosen. It belongs to the selection it was asked for: every change of the selection ends it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PlainData)]
#[non_exhaustive]
pub struct Outlined {
    /// The role whose places are outlined.
    pub token: ColorToken,
    /// The one Used by row whose places are outlined in place of every place of the role.
    #[plain_data(assume = "a role, a component name, a slot and a state: plain values")]
    pub group: Option<UseGroup>,
}

impl Outlined {
    /// Every place of `token`.
    pub fn role(token: ColorToken) -> Self {
        Outlined { token, group: None }
    }

    /// The places of one Used by row.
    pub fn group(group: UseGroup) -> Self {
        Outlined { token: group.token, group: Some(group) }
    }
}

impl Selected {
    /// What Show Uses outlines now.
    pub fn outlined(&self) -> Option<&Outlined> {
        self.outlined.as_ref()
    }

    /// Outlines `outlined` for the current selection, or stops outlining.
    pub fn outline(&mut self, outlined: Option<Outlined>) {
        self.outlined = outlined;
    }

    /// The selection.
    pub fn get(&self) -> &Selection {
        &self.now
    }

    /// Selects `selection`: the current one goes into the back history and the forward history is dropped. Selecting
    /// the current one again changes nothing; nothing selected is not kept in the history.
    pub fn select(&mut self, selection: Selection) {
        if selection == self.now {
            return;
        }
        self.outlined = None;
        let before = std::mem::replace(&mut self.now, selection);
        if before != Selection::None {
            self.back.push(before);
            if self.back.len() > HISTORY {
                self.back.remove(0);
            }
        }
        self.forward.clear();
    }

    /// The mode the Inspector puts first: the mode of the picked part, or of the part the selection was followed from
    /// (the one just before it in the history).
    pub fn first_mode(&self) -> Option<Mode> {
        match (&self.now, self.back.last()) {
            (Selection::Part(part), _) | (_, Some(Selection::Part(part))) => Some(part.mode),
            _ => None,
        }
    }

    /// Steps back to the selection before; false when there is none.
    pub fn back(&mut self) -> bool {
        let Some(before) = self.back.pop() else { return false };
        self.outlined = None;
        let now = std::mem::replace(&mut self.now, before);
        if now != Selection::None {
            self.forward.push(now);
        }
        true
    }

    /// Steps forward to the selection a step back left; false when there is none.
    pub fn forward(&mut self) -> bool {
        let Some(after) = self.forward.pop() else { return false };
        self.outlined = None;
        let now = std::mem::replace(&mut self.now, after);
        if now != Selection::None {
            self.back.push(now);
        }
        true
    }

    /// There is a selection to step back to.
    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    /// There is a selection to step forward to.
    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}
