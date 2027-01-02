//! The panel's commands and keys, its panel-menu rows, the row menu with its Label Color submenu and the eye's
//! menu.

use craft_behavior::{EditEvent, Mixed};
use craft_theme::{LabelColor, Srgba};
use craft_ui::contract::overlay::Anchor;
use craft_ui::contract::{Bind, CommandSet, Show as _, ShowContainer as _, Trigger};
use craft_ui::display::Divider;
use craft_ui::list::{ListWords, label_color_label};
use craft_ui::menu::{Menu, MenuItem, MenuRow, PanelRow, menu_rows};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::commands::CommandRef;
use egui::emath::TSTransform;
use egui::{Pos2, Rect, Response, Ui, Vec2};
use std::sync::Arc;

use super::LayersPanelWords;
use super::Session;
use super::context::PanelContext;
use super::drag::stacking_event;
use super::events::{LayerColumn, LayerToggle, LayersEvent, MenuTarget};
use super::row::has_effects_disclosure;
use crate::ui::options::LayersSettings;
use crate::ui::thumbs::ThumbContents;
use crate::ui::tree::{LayerRowKey, LayerTree};

/// The commands of the Layers panel: its panel-menu rows and the stacking keys.
///
/// They are the app's commands; the effects keys are the panel's own ([`LayersPanelKeys`]). Settings commands run with
/// [`settings_action`](LayersPanelCommands::settings_action); the others become events with
/// [`event`](LayersPanelCommands::event), which the app applies like the panel's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "layersPanel")]
#[non_exhaustive]
pub enum LayersPanelCommands {
    /// Show or hide the filter bar.
    #[command(label = "Show Filters")]
    ShowFilters,
    /// Open the Panel Options dialog.
    #[command(label = "Panel Options…")]
    PanelOptions,
    /// Close every group.
    #[command(label = "Collapse All Groups")]
    CollapseAll,
    /// Thumbnails show the layer's bounds instead of the document.
    #[command(label = "Clip Thumbnails to Layer Bounds")]
    ClipThumbnails,
    /// Move the selected layers up one place.
    #[command(label = "Bring Forward", default = "Cmd+]")]
    MoveUp,
    /// Move the selected layers down one place.
    #[command(label = "Send Backward", default = "Cmd+[")]
    MoveDown,
    /// Move the selected layers to the top.
    #[command(label = "Bring to Front", default = "Cmd+Shift+]")]
    MoveToTop,
    /// Move the selected layers to the bottom.
    #[command(label = "Send to Back", default = "Cmd+Shift+[")]
    MoveToBottom,
}

/// The effects keys of the Layers panel, on the panel's own scope: they work while focus is anywhere in the panel, and
/// the panel reports them as [`LayersEvent::FxOpen`]. In the rows they are Shift with Left and Right, which the list
/// leaves to the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "layersPanel", scope = "layersPanel")]
#[non_exhaustive]
pub enum LayersPanelKeys {
    /// Open the effects and Smart Filter rows of the active layer.
    #[command(label = "Show Effects", default = "Shift+Right")]
    ShowEffects,
    /// Close the effects and Smart Filter rows of the active layer.
    #[command(label = "Hide Effects", default = "Shift+Left")]
    HideEffects,
    /// Open the effects and Smart Filter rows of every layer.
    #[command(label = "Show All Effects", default = "Shift+Alt+Right")]
    ShowAllEffects,
    /// Close the effects and Smart Filter rows of every layer.
    #[command(label = "Hide All Effects", default = "Shift+Alt+Left")]
    HideAllEffects,
}

/// What a settings command asks the app to do besides the change it made to the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LayersMenuAction {
    /// The settings changed: the app saves them.
    SettingsChanged,
    /// Show the Layers panel options dialog.
    OpenOptions,
    /// Close every group.
    CollapseAll,
}

impl LayersPanelCommands {
    /// Runs a settings command on `settings`; `None` for a command that is not one.
    pub fn settings_action(self, settings: &mut LayersSettings) -> Option<LayersMenuAction> {
        match self {
            LayersPanelCommands::ShowFilters => {
                settings.show_filters = !settings.show_filters;
                Some(LayersMenuAction::SettingsChanged)
            }
            LayersPanelCommands::ClipThumbnails => {
                settings.options.thumbnail_contents = match settings.options.thumbnail_contents {
                    ThumbContents::LayerBounds => ThumbContents::EntireDocument,
                    ThumbContents::EntireDocument => ThumbContents::LayerBounds,
                };
                Some(LayersMenuAction::SettingsChanged)
            }
            LayersPanelCommands::PanelOptions => Some(LayersMenuAction::OpenOptions),
            LayersPanelCommands::CollapseAll => Some(LayersMenuAction::CollapseAll),
            _ => None,
        }
    }

    /// The event a stacking command makes over `tree`'s selection; `None` when there is nothing to do, or when the
    /// tree refuses the place through [`LayerTree::accepts_layer_move`]. `label` names the undo step of a move. The move names its place as a drag does in the list with no filter on: the command
    /// knows the tree, not the panel's filter.
    pub fn event<T: LayerTree>(self, tree: &T, label: impl Into<Arc<str>>) -> Option<LayersEvent<T::Id>> {
        match self {
            LayersPanelCommands::MoveUp | LayersPanelCommands::MoveDown | LayersPanelCommands::MoveToTop | LayersPanelCommands::MoveToBottom => {
                stacking_event(tree, self, label.into())
            }
            _ => None,
        }
    }
}

impl LayersPanelKeys {
    /// The event the key makes over `tree`'s active layer; `None` when its row has no effects disclosure
    /// ([`has_effects_disclosure`]), `effects_parts` being [`LayersPanel::effects_parts`](super::LayersPanel::effects_parts).
    pub(super) fn event<T: LayerTree>(self, tree: &T, effects_parts: bool) -> Option<LayersEvent<T::Id>> {
        let (open, all) = match self {
            LayersPanelKeys::ShowEffects => (true, false),
            LayersPanelKeys::HideEffects => (false, false),
            LayersPanelKeys::ShowAllEffects => (true, true),
            LayersPanelKeys::HideAllEffects => (false, true),
        };
        let layer = tree.selection().active?;
        has_effects_disclosure(&tree.info(&layer), effects_parts).then_some(LayersEvent::FxOpen { layer, open, all })
    }
}

/// The rows the panel adds to its panel menu: Filter Options, Panel Options, Collapse All Groups and
/// Clip Thumbnails to Layer Bounds.
pub fn panel_rows(words: &LayersPanelWords) -> Vec<PanelRow> {
    let command = |command: LayersPanelCommands| PanelRow::Command(CommandRef::from(command));
    vec![
        PanelRow::Submenu(words.filter_options.clone(), vec![command(LayersPanelCommands::ShowFilters)]),
        command(LayersPanelCommands::PanelOptions),
        PanelRow::Separator,
        command(LayersPanelCommands::CollapseAll),
        PanelRow::Separator,
        command(LayersPanelCommands::ClipThumbnails),
    ]
}

/// Where a row menu opened: the place it hangs from and the panel reports as [`LayersOutput::menu_anchor`].
///
/// [`LayersOutput::menu_anchor`]: super::LayersOutput::menu_anchor
#[derive(Clone, Copy, Debug)]
pub(super) enum MenuAt {
    /// The on-screen point a context request opened the menu at (`ContextMenuRequest.at`).
    Point(Pos2),
    /// The empty mask slot a click opened the menu from, in the rows' layer space (`RowEvent::ThumbClicked.rect`).
    Slot(Rect),
}

/// The menu a context request or a click on the empty mask slot opened, kept until the next request.
#[derive(Clone, Debug)]
pub(super) enum OpenMenu<Id> {
    Row {
        target: MenuTarget<Id>,
        at: MenuAt,
    },
    /// The eye's menu of `layer`, which acts on `rows`. When it opened, `colored` of them took a label colour and shared
    /// `current`. The layer's visibility and the rows that take a colour are read from the tree while the menu shows, so
    /// a change while it is open counts at once.
    Eye {
        layer: Id,
        rows: Vec<Id>,
        colored: Vec<Id>,
        current: Option<LabelColor>,
    },
}

/// What the row menus did this pass: the events of a pick, and the rect the shown row menu opened on.
pub(super) struct RowMenus<Id> {
    pub(super) events: Vec<LayersEvent<Id>>,
    /// In the rows' layer space; `None` while no row menu shows.
    pub(super) anchor: Option<Rect>,
}

/// The host's menu for a row: its entries for where it was opened.
pub(super) type RowMenu<'a, Id> = dyn Fn(&MenuTarget<Id>) -> Vec<MenuRow<String>> + 'a;

/// The colour `rows` share, `None` when they have none or differ: the check in the label colour menus.
pub(super) fn shared_label<T: LayerTree>(tree: &T, rows: &[T::Id]) -> Option<LabelColor> {
    let mut labels = rows.iter().map(|id| tree.info(id).label);
    let first = labels.next().flatten();
    if labels.all(|label| label == first) { first } else { None }
}

/// Those of `rows` that take a label colour from the menu on the eye of `layer`; none where `layer` takes none.
pub(super) fn eye_label_rows<T: LayerTree>(tree: &T, layer: &T::Id, rows: &[T::Id]) -> Vec<T::Id> {
    if !tree.label_colors_in_eye_menu(layer) {
        return Vec::new();
    }
    rows.iter().filter(|row| tree.label_colors_in_eye_menu(row)).cloned().collect()
}

/// The label colour rows of the eye column's menu and the row menu's Label Color submenu: No Color with an empty
/// crossed circle, a rule, then each of the panel's `colors` with a filled circle of it before its name, the current
/// one checked. The rows keep the menu's own fill and text. Returns the colour a row picked.
fn color_rows(
    ui: &mut Ui,
    words: &LayersPanelWords,
    list_words: &ListWords,
    colors: &[LabelColor],
    current: Option<LabelColor>,
) -> Option<Option<LabelColor>> {
    let mut picked = None;
    if MenuItem::new(words.no_color.clone()).icon(IconSpec::no_color_disc()).check(current.is_none()).show(ui).ran {
        picked = Some(None);
    }
    Divider::horizontal().show(ui);
    for &color in colors {
        let disc = IconSpec::disc_swatch(Srgba::from(color.swatch()));
        if MenuItem::new(label_color_label(Some(color), list_words)).icon(disc).check(current == Some(color)).show(ui).ran {
            picked = Some(Some(color));
        }
    }
    picked
}

/// What a pick in the eye's menu asks for.
enum EyePick {
    /// Show or hide the row's layer.
    Visibility,
    /// Show or hide every other layer, as Alt-click on the eye does.
    Others,
    /// A label colour.
    Color(Option<LabelColor>),
}

/// The eye's menu: Hide this layer (Show this layer on a hidden row) and Show/Hide all other layers, then, with `colors`
/// (the panel's label colours and the current one), a rule and the colours.
fn eye_rows(
    ui: &mut Ui,
    words: &LayersPanelWords,
    list_words: &ListWords,
    visible: bool,
    colors: Option<(&[LabelColor], Option<LabelColor>)>,
) -> Option<EyePick> {
    let mut picked = None;
    let toggle = if visible { &words.hide_this_layer } else { &words.show_this_layer };
    if MenuItem::new(toggle.clone()).show(ui).ran {
        picked = Some(EyePick::Visibility);
    }
    if MenuItem::new(words.show_hide_others.clone()).show(ui).ran {
        picked = Some(EyePick::Others);
    }
    let Some((colors, current)) = colors else { return picked };
    Divider::horizontal().show(ui);
    color_rows(ui, words, list_words, colors, current).map(EyePick::Color).or(picked)
}

/// What a row menu pick ran: the host's command, or a colour of the Label Color submenu.
enum RowPick {
    Command(String),
    Color(Option<LabelColor>),
}

/// The layers the row menu's Label Color submenu colours: every selected layer when the menu acts on the selection,
/// else the row's layer. `None` where the submenu is not shown: on effects and Smart Filter rows, the empty space, and
/// where the tree leaves it out ([`LayerTree::label_colors_in_menu`]).
fn label_rows<T: LayerTree>(tree: &T, target: &MenuTarget<T::Id>, selected: &[T::Id]) -> Option<Vec<T::Id>> {
    let Some(LayerRowKey::Layer(layer)) = &target.row else { return None };
    if !tree.label_colors_in_menu(target) {
        return None;
    }
    Some(if target.on_selection { selected.to_vec() } else { vec![layer.clone()] })
}

/// Shows the menu the last context request or empty-slot click chose, hanging from `opener` (the list). A right-click
/// on a row opens it at the pointer; a click on the empty mask slot hangs it under the slot, as a thumbnail's menu
/// hangs. A layer row's menu ends with the Label Color submenu where the tree asks for it, under the tree's title for
/// it ([`LayerTree::label_color_menu_title`]).
///
/// A menu that closes forgets its target, so a slot menu does not open again on the next pass, and a right-click the
/// list asks no menu for (one that moved past the click slop) still opens the context menu, and must not bring back the
/// menu of the row asked for before, whose items would act on that row's layers (photocraft#23501).
pub(super) fn show_row_menus<T: LayerTree>(
    ui: &mut Ui,
    cx: &PanelContext<'_, T>,
    opener: &Response,
    row_menu: Option<&RowMenu<'_, T::Id>>,
    session: &mut Session<T::Id>,
) -> RowMenus<T::Id> {
    let (out, closed) = show_open_menu(ui, cx, opener, row_menu, session);
    if closed {
        session.menu = None;
    }
    out
}

/// Shows the menu of `session`'s target, with whether it closed this pass.
fn show_open_menu<T: LayerTree>(
    ui: &mut Ui,
    cx: &PanelContext<'_, T>,
    opener: &Response,
    row_menu: Option<&RowMenu<'_, T::Id>>,
    session: &Session<T::Id>,
) -> (RowMenus<T::Id>, bool) {
    let words = cx.words;
    let mut out = RowMenus { events: Vec::new(), anchor: None };
    let closed = match session.menu.clone() {
        Some(OpenMenu::Row { target, at }) => {
            let Some(menu) = row_menu else { return (out, false) };
            let rows = menu(&target);
            let colored = label_rows(cx.tree, &target, &cx.selection.layers);
            let current = colored.as_deref().and_then(|rows| shared_label(cx.tree, rows));
            let color_title = cx.tree.label_color_menu_title(&target).unwrap_or_else(|| words.label_color_menu.clone());
            let body = |ui: &mut Ui| {
                let ran = menu_rows(ui, &rows);
                let mut color = None;
                if colored.is_some() {
                    let _ = Menu::submenu_row(ui, color_title.clone(), |ui, _| {
                        if let Some(picked) = color_rows(ui, words, cx.list_words, cx.label_colors, current) {
                            color = Some(picked);
                        }
                    });
                }
                ran.map(RowPick::Command).or(color.map(RowPick::Color))
            };
            let (picked, closed) = match at {
                MenuAt::Point(point) => {
                    let shown = Menu::context(words.row_menu.clone(), opener).show(ui, |ui, _| body(ui));
                    // The request's point is on screen; the anchor is reported in the rows' layer space, as a slot's is.
                    let to_layer = ui.ctx().layer_transform_to_global(opener.layer_id).unwrap_or(TSTransform::IDENTITY).inverse();
                    out.anchor = shown.inner.is_some().then(|| Rect::from_min_size(to_layer * point, Vec2::ZERO));
                    let closed = shown.output.closed.is_some();
                    (shown.inner.flatten(), closed)
                }
                MenuAt::Slot(slot) => {
                    let mut open = matches!(session.menu, Some(OpenMenu::Row { at: MenuAt::Slot(_), .. }));
                    let shown = Menu::new(words.row_menu.clone())
                        .opened_by(opener, Trigger::Manual)
                        .anchor(Anchor::Rect(slot))
                        .open(Bind::bound(&mut open))
                        .show(ui, |ui, _| body(ui));
                    out.anchor = shown.inner.is_some().then_some(slot);
                    let closed = !open || shown.output.closed.is_some();
                    (shown.inner.flatten(), closed)
                }
            };
            out.events = match picked {
                Some(RowPick::Command(command)) => vec![LayersEvent::Menu { target, command }],
                Some(RowPick::Color(color)) => colored.map(|rows| LayersEvent::LabelColor { rows, color }).into_iter().collect(),
                None => Vec::new(),
            };
            closed
        }
        Some(OpenMenu::Eye { layer, rows, colored, current }) => {
            let visible = cx.tree.info(&layer).visible;
            let rows = eye_label_rows(cx.tree, &layer, &rows);
            let current = if rows == colored { current } else { shared_label(cx.tree, &rows) };
            let colors = (!rows.is_empty()).then_some((cx.label_colors, current));
            let name = if colors.is_some() { &words.label_color_menu } else { &words.row_menu };
            let shown = Menu::context(name.clone(), opener).show(ui, |ui, _| eye_rows(ui, words, cx.list_words, visible, colors));
            let closed = shown.output.closed.is_some();
            out.events = match shown.inner.flatten() {
                Some(EyePick::Visibility) => {
                    let label = if visible { &words.hide_this_layer } else { &words.show_this_layer };
                    let edit = EditEvent::set(Mixed::Same(visible), !visible, Arc::from(label.as_str()), None);
                    vec![LayersEvent::Toggle(LayerToggle::new(vec![LayerRowKey::Layer(layer)], LayerColumn::Visibility, edit))]
                }
                Some(EyePick::Others) => vec![LayersEvent::ShowOnly(LayerRowKey::Layer(layer))],
                Some(EyePick::Color(color)) => vec![LayersEvent::LabelColor { rows, color }],
                None => Vec::new(),
            };
            closed
        }
        None => false,
    };
    (out, closed)
}
