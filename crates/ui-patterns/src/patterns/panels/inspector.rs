//! `Inspector` (24.4): the properties of one target in a `Panel`, with the target's icon, name and kind in the header.

use super::words::PanelWords;
use crate::contract::{BodyCx, LabelScheme, Pad, Props as _, Show as _, ShowContainer as _};
use crate::notices::{Notice, NoticeAction, NoticeIcon, NoticeLayout};
use crate::primitives::IconSpec;
use crate::runtime::env::{Env, EnvValue, Label};
use crate::sections::{HeaderAction, HeaderStrength, MenuRows, Panel, PanelOutput};
use craft_theme::variant::Tone;
use egui::{AsIdSalt, IdSalt, Rect, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The closure that shows a control in the room the header's title row keeps, at the rect it is given.
type TitleRoomFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>, Rect) + 'a>;

/// How an inspector with no target shows it. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum InspectorEmptyLook {
    /// The header with the inspector's label over a centred empty-state notice with its picture.
    #[default]
    Notice,
    /// No header; only the notice's quiet message, centred across and down the body. FilmCraft's.
    Caption,
}

/// A properties panel: a `Panel` whose header names the target (icon and name, and the kind at the end), and whose body
/// the caller fills with the target's controls, labelled as inspector rows (`LabelScheme::Inspector`).
///
/// - Target: [`target`](Inspector::target) gives the key of what is inspected. Every control of the body gets its id
///   from the key, so a target keeps its own field state (typing, scrubbing, scroll position) while another is
///   shown. State the host owns (the open state of a `Section` bound with `open` or kept under `remember`) outlives
///   a change of target.
/// - No target: the body is replaced by a centred notice, `empty` or "No properties", and the header shows the label;
///   under `InspectorEmptyLook::Caption` the header is left out and the notice is only its message, in the middle of
///   the body.
/// - The body can hold a `SectionStack` for sections the user reorders.
/// - Padding: none of its own. An inspector is a dock body, docked or floating, and the dock group insets it.
/// - Title room: [`title_room`](Inspector::title_room) keeps room in the header's title row, between the kind
///   and the actions, for one control shown beside the target's name; the name elides before the room narrows.
/// - Title weight: a section heading's by default, as the headings of the sections under it;
///   [`title_strength`](Inspector::title_strength) gives another, such as `Quiet` for a muted kind line over the
///   sections, with no rule under it.
#[derive(crate::contract::Pattern)]
pub struct Inspector<'a> {
    label: Label,
    target: Option<IdSalt>,
    icon: Option<IconSpec<'a>>,
    name: Option<Label>,
    kind: Option<Label>,
    empty: Option<Label>,
    empty_action: Option<NoticeAction>,
    strength: HeaderStrength,
    actions: Vec<HeaderAction>,
    menu: Option<MenuRows<'a>>,
    title_room: f32,
    title_control: Option<TitleRoomFn<'a>>,
    header_key: Option<std::sync::Arc<str>>,
    empty_key: Option<std::sync::Arc<str>>,
}

impl<'a> Inspector<'a> {
    /// An inspector named `label`; with no target it shows the empty notice.
    pub fn new(label: impl Into<Label>) -> Self {
        Inspector {
            label: label.into(),
            target: None,
            icon: None,
            name: None,
            kind: None,
            empty: None,
            empty_action: None,
            strength: HeaderStrength::Section,
            actions: Vec::new(),
            menu: None,
            title_room: 0.0,
            title_control: None,
            header_key: None,
            empty_key: None,
        }
    }

    /// Names the header's title row for automation with `key`, a whole key the host supplies.
    #[must_use]
    pub fn header_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.header_key = Some(key.into());
        self
    }

    /// Names the empty notice, shown while there is no target, for automation with `key`, a whole key the host
    /// supplies.
    #[must_use]
    pub fn empty_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.empty_key = Some(key.into());
        self
    }

    /// Inspects the target `target`: the body shows, and its ids follow the key.
    #[must_use]
    pub fn target(mut self, target: impl AsIdSalt) -> Self {
        self.target = Some(IdSalt::new(target));
        self
    }

    /// The target's name, the header's title (the label without it).
    #[must_use]
    pub fn header(mut self, name: impl Into<Label>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The icon before the target's name.
    #[must_use]
    pub fn icon(mut self, icon: IconSpec<'a>) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The target's kind, at the header's end in faint caption text; a header too narrow for both drops it first.
    #[must_use]
    pub fn kind(mut self, kind: impl Into<Label>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    /// The title's weight in place of `HeaderStrength::Section`.
    #[must_use]
    pub fn title_strength(mut self, strength: HeaderStrength) -> Self {
        self.strength = strength;
        self
    }

    /// What the notice says when there is no target.
    #[must_use]
    pub fn empty(mut self, message: impl Into<Label>) -> Self {
        self.empty = Some(message.into());
        self
    }

    /// An action the empty notice carries when there is no target; a command-bound action fires its command.
    #[must_use]
    pub fn empty_action(mut self, action: NoticeAction) -> Self {
        self.empty_action = Some(action);
        self
    }

    /// The action parts at the end of the header, in reading order.
    #[must_use]
    pub fn actions(mut self, actions: impl IntoIterator<Item = HeaderAction>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }

    /// The rows of the menu the Menu action opens.
    #[must_use]
    pub fn menu(mut self, rows: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.menu = Some(MenuRows::new(rows));
        self
    }

    /// Keeps room `width` points wide in the header's title row while there is a target, a gap before the actions, for
    /// one control of the target that stands beside its name (a strip of tabs), which
    /// [`title_control`](Inspector::title_control) shows; the name elides before the room narrows
    /// ([`Panel::title_room`]). With no target the header keeps no room.
    #[must_use]
    pub fn title_room(mut self, width: f32) -> Self {
        self.title_room = width;
        self
    }

    /// Shows the control in the room [`title_room`](Inspector::title_room) keeps: `content` runs with the room's rect
    /// and shows the control there with `show_at` ([`Panel::title_control`]). It does not run with no target.
    #[must_use]
    pub fn title_control(mut self, content: impl FnMut(&mut Ui, &mut BodyCx<'_>, Rect) + 'a) -> Self {
        self.title_control = Some(Box::new(content));
        self
    }

    /// Shows the panel across the room offered and fills its body with `body`, or the empty notice.
    pub fn show(self, ui: &mut Ui, mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>)) -> PanelOutput {
        let Inspector {
            label,
            target,
            icon,
            name,
            kind,
            empty,
            empty_action,
            strength,
            actions,
            menu,
            title_room,
            title_control,
            header_key,
            empty_key,
        } = self;
        let shown = target.is_some();
        let caption = !shown && Env::of(ui).get::<InspectorEmptyLook>() == InspectorEmptyLook::Caption;
        let title = if shown { name.unwrap_or(label) } else { label };
        let panel = Panel::new(title);
        let panel = if caption { panel } else { panel.titled() };
        let mut panel = panel.strength(strength).actions(actions).labels(LabelScheme::Inspector).pad(Pad::None);
        if let Some(key) = header_key {
            panel = panel.header_key(key);
        }
        if shown {
            if let Some(icon) = icon {
                panel = panel.icon(icon);
            }
            if let Some(kind) = kind {
                panel = panel.subtitle(kind);
            }
            panel = panel.title_room(title_room);
            if let Some(content) = title_control {
                panel = panel.title_control(content);
            }
        }
        if let Some(salt) = target {
            panel = panel.id_salt(salt);
        }
        if let Some(rows) = menu {
            panel.set_menu_rows(rows);
        }
        let message = empty.unwrap_or_else(|| Env::of(ui).words::<PanelWords>().inspector_empty.clone());
        panel
            .show(ui, |ui, cx| {
                if shown {
                    body(ui, cx);
                } else {
                    let mut notice = Notice::new(Tone::Info, message.clone()).layout(NoticeLayout::Centred);
                    if caption {
                        notice = notice.icon(NoticeIcon::None);
                    }
                    if let Some(key) = &empty_key {
                        notice = notice.automation_key(key.clone());
                    }
                    if let Some(action) = &empty_action {
                        notice = notice.action(action.clone());
                    }
                    if caption {
                        // The message's line in the middle of the body: a centred notice stands at the top of its room.
                        let line = Env::of(ui).tokens.typography.body.line_height;
                        // The body scrolls, so its room runs on below the panel: centre in the part that shows.
                        let room = ui.available_rect_before_wrap();
                        let shown = room.intersect(ui.clip_rect());
                        let middle = if shown.is_finite() && shown.height() > 0.0 { shown.center().y } else { room.top() };
                        let top = (middle - line / 2.0).max(room.top());
                        let at = egui::Rect::from_min_max(egui::pos2(room.left(), top), room.max);
                        ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| notice.show(ui));
                    } else {
                        notice.show(ui);
                    }
                }
            })
            .output
    }
}
