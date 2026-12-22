//! `PathRow`: a path typed in a text field, with a Browse button that asks the host to pick one.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::buttons::{Button, IconButton};
use crate::contract::{Bind, NoValue, Outcome, Props as _, Remember as _, Show as _, ShowContainer as _, Sizing, Tooltip, TooltipSpec, clicked};
use crate::layout_components::Row;
use crate::runtime::env::{Env, Label};
use crate::text::TextField;
use craft_behavior::{EditEvents, IconId};
use craft_host::{PickId, PickRequest};
use egui::{Response, Ui};
use std::sync::Arc;

craft_ui::words! {
    /// The words of the path row.
    pub struct PathRowWords {
        browse: "pathRow.browse" = "Browse…";
        open: "pathRow.open" = "Open";
        reset: "pathRow.reset" = "Default";
    }
}

/// What a path row reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PathRowOutput {
    /// The row's response.
    pub response: Response,
    /// The actual path field or Browse child under the pointer in this pass.
    pub hovered_child: Option<egui::Id>,
    /// The text field's edits of the path in this pass; a given value is applied by the caller.
    pub edit: EditEvents<String>,
    /// Browse was pressed this pass: the host asks for a path by its own route and writes the answer into the value.
    /// With [`PathRow::pick`] the row has asked the host's file service itself.
    pub browse: bool,
    /// With [`PathRow::pick`]: Browse filed this pick through the host's file service this pass.
    pub browsing: Option<PickId>,
    /// With [`PathRow::pick`]: the path the host's file service answered, on the pass the answer arrived. The caller
    /// writes it into the value as a set.
    pub picked: Option<String>,
    /// The action button ([`PathRow::actions`]) pressed this pass.
    pub action: Option<PathAction>,
}

/// How a path row shows its path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PathRowLook {
    /// The path in a text field the user edits.
    #[default]
    Field,
    /// The path as a read-only readout clipped at its end, with the full path as its value and tooltip, then the row's
    /// actions, then Browse only when [`PathRow::pick`] is set.
    Location,
}

/// An action button after a path row's readout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PathAction {
    /// Opens the path.
    Open,
    /// Resets the path to its default.
    Reset,
}

impl Outcome for PathRowOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// How a path row's Browse button looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BrowseLook {
    /// A text button with the button's words.
    #[default]
    Text,
    /// A folder icon button; the button's words are its name and tooltip.
    Icon,
}

/// How a path row takes its path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PathEntry {
    /// Typed in the field, or picked with Browse.
    #[default]
    Typed,
    /// Picked only, for a path no one should type (an output folder): the field shows the path read-only, whole in its
    /// tooltip, and a click on it browses as Browse does. The field stays a Tab stop, so the path can be read and
    /// copied; Browse is the keyboard's way to pick.
    Picked,
}

/// A text field with the path, taking the row's room, and a Browse button after it, for a row whose enclosing `Field`
/// shows the label. Typing edits the bound path, unless [`entry`](Self::entry) is `Picked`; the binding's check shows
/// under the field (a file that is not there). A press on Browse is reported, and the host files its pick request: a
/// `PathRequest` in a form dialog. With [`pick`](Self::pick) the row files the pick through the host's file service
/// itself, keeps the ticket while it is shown and reports the answer in [`PathRowOutput::picked`] (rows match tickets,
/// so several can browse in turn). With [`PathRowLook::Location`] the path is a read-only readout and Browse shows only
/// with a pick. Tab order: the field, the [`actions`](Self::actions) in order, then Browse.
#[must_use = "show the row with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct PathRow<'a> {
    name: Label,
    value: Bind<'a, String>,
    /// The button's text; the words' "Browse…" without one.
    #[prop(into)]
    button: Option<Label>,
    /// Shown in the empty field.
    #[prop(into)]
    placeholder: Option<Label>,
    /// What Browse asks the host's file service to pick; without it the caller files the request.
    #[prop(into)]
    pick: Option<PickRequest>,
    /// Browse is disabled and this tells why.
    #[prop(into)]
    browse_reason: Option<Label>,
    /// Help for the path and Browse accessibility nodes. An unavailable Browse keeps its own explanation.
    /// Unset by default and independent of painted tooltips.
    #[prop(into)]
    child_help: Option<Tooltip>,
    /// Gives the text field the automation key `key` and the Browse button `<key>.browse`. Without a key nothing is keyed.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
    /// Gives the Browse button the automation key `key`, in place of `<key>.browse` under the field's key.
    #[prop(into)]
    browse_key: Option<Arc<str>>,
    /// How the row takes its width: across the room it is given (`Sizing::FillWidth`, the default), or the field length
    /// (`size.length.field`) with Browse after it (`Sizing::Content`), for a row that shares its line with controls
    /// beside it.
    #[prop]
    sizing: Sizing,
    /// Whether Browse shows its words or a folder icon.
    #[prop]
    browse_look: BrowseLook,
    /// How the path shows: an editable field (the default) or a read-only location.
    #[prop]
    look: PathRowLook,
    /// Text buttons after the readout, in order, keyed `<key>.open` and `<key>.default`; the one pressed is reported
    /// in [`PathRowOutput::action`].
    #[prop(into)]
    actions: Vec<PathAction>,
    /// What Browse does here ("Keep the backups in another folder"), as its tooltip; a disabled Browse adds its
    /// reason after it.
    #[prop(into)]
    browse_tooltip: Option<Label>,
    /// What each action button does here ("Show this folder in the file manager"), as its tooltip
    /// ([`action_tooltip`](Self::action_tooltip)).
    action_tooltips: Vec<(PathAction, Label)>,
    /// Whether the path is typed or only picked.
    #[prop]
    entry: PathEntry,
    /// The target of the text field's edit ([`TextField::edit_target`]), set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
    /// Optional UTF-16 budget for edits to the text field. Defaults remain unbounded; picker answers stay whole paths.
    #[prop]
    max_utf16_units: Option<usize>,
}

/// The pick the row is waiting for, kept in the row's container while it is shown.
#[derive(Clone, Copy, Default)]
struct Ticket(Option<PickId>);

impl<'a> PathRow<'a> {
    /// A row over the path `value`, its field named `name`.
    pub fn new(name: impl Into<Label>, value: Bind<'a, String>) -> Self {
        PathRow {
            name: name.into(),
            value,
            button: None,
            placeholder: None,
            pick: None,
            browse_reason: None,
            child_help: None,
            automation_key: None,
            browse_key: None,
            sizing: Sizing::FillWidth,
            browse_look: BrowseLook::Text,
            look: PathRowLook::Field,
            actions: Vec::new(),
            browse_tooltip: None,
            action_tooltips: Vec::new(),
            entry: PathEntry::Typed,
            edit_target: None,
            max_utf16_units: None,
        }
    }

    /// Gives the action button `action` the tooltip `tooltip`: what it does here.
    pub fn action_tooltip(mut self, action: PathAction, tooltip: impl Into<Label>) -> Self {
        self.action_tooltips.retain(|(held, _)| *held != action);
        self.action_tooltips.push((action, tooltip.into()));
        self
    }

    /// Identifies the target of the text field's edit ([`TextField::edit_target`]): changing the key discards text
    /// typed and not yet committed, with the field's editor Undo history.
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// Shows the row.
    pub fn show(self, ui: &mut Ui) -> PathRowOutput {
        let PathRow {
            name,
            mut value,
            button,
            placeholder,
            pick,
            browse_reason,
            child_help,
            automation_key,
            browse_key,
            sizing,
            browse_look,
            look,
            actions,
            browse_tooltip,
            action_tooltips,
            entry,
            edit_target,
            max_utf16_units,
        } = self;
        let picked_only = entry == PathEntry::Picked;
        let browse_key = browse_key.or_else(|| automation_key.as_deref().map(|key| crate::runtime::access::part_key(key, "browse")));
        let env = Env::of(ui);
        let words = env.words::<PathRowWords>();
        let button = button.unwrap_or_else(|| words.browse.clone());
        let location = look == PathRowLook::Location;
        // A location row with no pick of its own offers no Browse: its actions are the row's whole set of buttons.
        let shows_browse = !location || pick.is_some();
        // The full path, which the readout may clip at its end, is the readout's tooltip.
        let full_path = value.value().filter(|path| location && !path.is_empty()).cloned();
        let child_description = child_help.as_ref().map(|help| {
            let spec = help.spec();
            let text = if env.enabled { &spec.text } else { spec.disabled_text.as_ref().unwrap_or(&spec.text) };
            env.view().resolve(text).as_str().to_owned()
        });
        let browse_description = child_description.as_ref().map(|description| match &browse_reason {
            Some(reason) => env.view().resolve(reason).as_str().to_owned(),
            None => description.clone(),
        });
        let mut edit = EditEvents::new();
        let mut browse = false;
        let mut browsing = None;
        let mut picked = None;
        let mut action = None;
        let mut hovered_child = None;
        let mut observe = |response: &Response| {
            if crate::runtime::pointer::hovers(&response.ctx, response.id) {
                hovered_child = Some(response.id);
            }
        };
        let shown = Row::new().sizing(sizing).show(ui, |ui, cx| {
            if pick.is_some()
                && let Some(ticket) = cx.memory::<Ticket>().0
                && let Some(answer) = cx.take_pick_answer(ticket)
            {
                cx.memory::<Ticket>().0 = None;
                picked = answer.first_path().map(|path| path.to_string_lossy().into_owned());
            }
            // A picked-only path may be longer than the field: its tooltip shows it whole.
            let whole = value.value().filter(|path| picked_only && !path.is_empty()).cloned();
            let mut field = TextField::new(name.clone(), value.reborrowed()).limit(None).id_salt("path").read_only(picked_only);
            // A filling row's field takes the row's room; a content-sized row's field asks for the field length.
            if sizing != Sizing::Content {
                field = field.sizing(sizing);
            }
            if let Some(target) = edit_target {
                field = field.edit_target(target);
            }
            if let Some(limit) = max_utf16_units {
                field = field.max_utf16_units(limit);
            }
            if let Some(key) = &automation_key {
                field = field.automation_key(key.clone());
            }
            if let Some(placeholder) = placeholder.clone() {
                field = field.placeholder(placeholder);
            }
            if let Some(description) = &child_description {
                field = field.description(description.clone());
            }
            if let Some(whole) = whole {
                field = field.tooltip(whole);
            }
            if location {
                field = field.read_only(true);
                if let Some(path) = full_path.clone() {
                    field = field.tooltip(path);
                }
            }
            let typed = field.show(ui);
            observe(typed.response());
            edit = typed.events;
            let enabled = browse_reason.is_none();
            // A read-only field reports no click, so a picked-only path reads the pointer's own click on it; by key,
            // Browse is the next Tab stop.
            let field_pressed = picked_only && enabled && typed.response.contains_pointer() && ui.input(|input| input.pointer.primary_clicked());
            for &shown_action in &actions {
                let (label, part) = match shown_action {
                    PathAction::Open => (words.open.clone(), "open"),
                    PathAction::Reset => (words.reset.clone(), "default"),
                };
                let mut shown = Button::new(label).id_salt(part);
                if let Some((_, tooltip)) = action_tooltips.iter().find(|(held, _)| *held == shown_action) {
                    shown = shown.tooltip(tooltip.clone());
                }
                if let Some(key) = &automation_key {
                    shown = shown.automation_key(crate::runtime::access::part_key(key, part));
                }
                if clicked(&shown.show(ui)) {
                    action = Some(shown_action);
                }
            }
            if !shows_browse {
                browse = field_pressed;
                return;
            }
            // A disabled button with a reason stays focusable, so the reason is reachable without a pointer. An icon
            // button tells its words in a tooltip, unless the host says what Browse does here.
            let told = browse_tooltip.clone().unwrap_or_else(|| button.clone());
            let tooltip = match &browse_reason {
                Some(reason) => Some(TooltipSpec::new(told).disabled_text(reason.clone())),
                None => (browse_look == BrowseLook::Icon || browse_tooltip.is_some()).then(|| TooltipSpec::new(told)),
            };
            let button_pressed = match browse_look {
                BrowseLook::Text => {
                    let mut shown = Button::new(button.clone()).id_salt("browse").enabled(enabled);
                    if let Some(tooltip) = tooltip {
                        shown = shown.tooltip(tooltip);
                    }
                    if let Some(key) = &browse_key {
                        shown = shown.automation_key(key.clone());
                    }
                    if let Some(description) = &browse_description {
                        shown = shown.description(description.clone());
                    }
                    let shown = shown.show(ui);
                    observe(shown.response());
                    clicked(&shown)
                }
                BrowseLook::Icon => {
                    let mut shown = IconButton::new(IconId::new("folder_open")).label(button.clone()).id_salt("browse").enabled(enabled);
                    if let Some(tooltip) = tooltip {
                        shown = shown.tooltip(tooltip);
                    }
                    if let Some(key) = &browse_key {
                        shown = shown.automation_key(key.clone());
                    }
                    if let Some(description) = &browse_description {
                        shown = shown.description(description.clone());
                    }
                    let shown = shown.show(ui);
                    observe(shown.response());
                    clicked(&shown)
                }
            };
            browse = button_pressed || field_pressed;
            if browse
                && let Some(request) = &pick
                && let Some(host) = cx.env.host().cloned()
            {
                let id = host.files().pick(request.clone());
                cx.memory::<Ticket>().0 = Some(id);
                browsing = Some(id);
            }
        });
        PathRowOutput { response: shown.output, hovered_child, edit, browse, browsing, picked, action }
    }
}
