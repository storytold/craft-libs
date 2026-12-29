//! The `Layout::CommandLists` body: Word's Customize Keyboard.

use craft_behavior::{ColumnWidth, Selection, SelectionChange};
use craft_keymap::CommandRef;
use craft_ui::buttons::Button;
use craft_ui::contract::{
    Bind, BodyCx, CollectionEvent, Props as _, Scroll, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing, clicked,
};
use craft_ui::display::{Shade, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::list::{List, ListRow};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::motion::Animate as _;
use craft_ui::text::TextField;
use egui::Ui;

use super::Titles;
use super::detail::{binding_text, new_shortcut};
use super::table::{areas_stamp, row_keys, stamp_of};
use crate::shortcuts::rows::Line;
use crate::shortcuts::state::{DialogState, Env, join_names, shared_labels};

/// The lists' share of the width beside the command's keys.
const LISTS_SHARE: f32 = 0.5;
/// The detail column's share of the width beside the lists.
const DETAIL_SHARE: f32 = 0.5;
/// The fewest Categories rows shown before the list scrolls, in a dialog with little room.
const CATEGORY_ROWS: u16 = 6;
/// The share of the room under the Categories caption that list may take; the Commands list and its caption keep the rest.
const CATEGORY_SHARE: f32 = 0.6;
const PANES: [ColumnWidth; 2] = [ColumnWidth::fill(LISTS_SHARE), ColumnWidth::fill(DETAIL_SHARE)];

/// One frame of the command-lists body: a search field, the Categories list beside the Commands
/// list, then the command's keys, the New Shortcut recorder, the holder line and the Assign and
/// Remove buttons.
pub(super) fn show(ui: &mut Ui, cx: &mut BodyCx<'_>, env: &mut Env<'_>, state: &mut DialogState) {
    let now = cx.now();
    search(ui, env, state);
    Grid::new(&PANES).fill().show(ui, |ui, _| {
        Stack::new().fill().show(ui, |ui, _| {
            categories(ui, env, state);
            commands(ui, env, state);
        });
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| detail(ui, now, env, state));
    });
}

/// The search field over the commands, the same query the table's search edits.
fn search(ui: &mut Ui, env: &Env<'_>, state: &mut DialogState) {
    let label = env.text.words().search.clone();
    let mut query = state.query.clone();
    Field::new(label.clone()).id_salt("shortcuts.search").sizing(Sizing::Content).show(ui, |ui, _| {
        let mut field = TextField::search(label.clone(), Bind::bound(&mut query)).id_salt("search");
        if let Some(hint) = super::header::search_hint(env, state) {
            field = field.placeholder(hint);
        }
        field.show(ui);
    });
    if query != state.query {
        state.set_query(query);
    }
}

/// The Categories list over the dialog's areas.
fn categories(ui: &mut Ui, env: &Env<'_>, state: &mut DialogState) {
    let words = env.text.words();
    Text::new(words.categories.clone()).show(ui);
    // lean: rows are counted at the control height; the cap follows the room, so a taller dialog shows more categories.
    let row = craft_ui::style::StyleCx::of_env(ui.ctx(), &craft_ui::runtime::env::Env::of(ui)).control().height;
    let rows = ((ui.available_height() * CATEGORY_SHARE / row.max(1.0)).floor() as u16).max(CATEGORY_ROWS);
    let labels: Vec<String> = state.areas.iter().map(|area| area.label.clone()).collect();
    let at = state.areas.iter().position(|area| area.id == state.area);
    let mut selection = Selection::new(at.into_iter().collect(), at, at);
    let out = List::<usize>::new(words.categories.clone())
        .id_salt("categories")
        // Bounded by the room, so the Commands list under it keeps its share and this list scrolls past it.
        .max_rows(rows)
        .select(SelectMode::Single)
        .selection(Bind::bound(&mut selection))
        .rows_stamp(areas_stamp(&state.areas))
        .show_items(ui, &Titles(&labels), &mut |key, _| ListRow::new(labels[*key].clone()));
    for event in out.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(area) = keys.last().and_then(|key| state.areas.get(*key))
        {
            let id = area.id.clone();
            state.set_area(id);
        }
    }
}

/// The Commands list over the rows of the selected category and the search.
fn commands(ui: &mut Ui, env: &Env<'_>, state: &mut DialogState) {
    let words = env.text.words();
    Text::new(words.commands.clone()).show(ui);
    let (commands, rows): (Vec<CommandRef>, Vec<(String, Option<String>)>) = state
        .lines(env)
        .lines
        .iter()
        .filter_map(|line| match line {
            Line::Row(row) => Some((row.command.clone(), (row.label.clone(), row.icon.clone()))),
            _ => None,
        })
        .unzip();
    let labels: Vec<String> = rows.iter().map(|(label, _)| label.clone()).collect();
    // Rows of one label show their menus under it.
    let shared = shared_labels(commands.iter().zip(labels.iter().map(String::as_str)));
    let at = state.selected.as_ref().and_then(|selected| commands.iter().position(|command| command == selected));
    let mut selection = Selection::new(at.into_iter().collect(), at, at);
    // The list shows the rows only, without the table's headers: a row's position is its place among the rows.
    let order = row_keys(&state.lines(env).lines).map(|(_, key, _)| key.to_owned()).collect::<Vec<_>>();
    let stamp =
        stamp_of(&state.area, &state.query, &format!("{:?}", state.filter), order.iter().enumerate().map(|(at, key)| (at, key.as_str(), None)));
    // A category of the app's own that holds no command says so; a search that found nothing says that instead.
    let empty = if state.lines(env).category_empty { words.no_commands_in_this_category_yet.clone() } else { words.no_matching_commands.clone() };
    let out = List::<usize>::new(words.commands.clone())
        .id_salt("commands")
        .select(SelectMode::Single)
        .selection(Bind::bound(&mut selection))
        .empty(empty)
        .rows_stamp(stamp)
        .show_items(ui, &Titles(&labels), &mut |key, _| {
            // An area that shows icons (`Area::with_icons`) puts the command's icon before its label, as the table does.
            let (label, icon) = &rows[*key];
            let mut row = ListRow::new(label.clone());
            if shared.contains(label.as_str()) {
                let menus = env.menus(&commands[*key]);
                if !menus.is_empty() {
                    row = row.lines(menus.clone()).description(menus);
                }
            }
            match icon {
                Some(icon) => row.icon(IconSpec::svg(craft_behavior::IconId::from(std::borrow::Cow::Owned(icon.clone())))),
                None => row,
            }
        });
    for event in out.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(command) = keys.last().and_then(|key| commands.get(*key))
        {
            state.select_row(command);
        }
    }
}

/// The selected command's keys, the New Shortcut field, who holds it, and Assign and Remove.
fn detail(ui: &mut Ui, now: f64, env: &mut Env<'_>, state: &mut DialogState) {
    let words = env.text.words();
    let selected = state.selected.clone().filter(|command| env.keymap.bindable(command).is_some());
    let Some(command) = selected else {
        Text::new(words.select_a_command_to_see_and.clone()).shade(Shade::Muted).show(ui);
        return;
    };
    let Some(home) = env.keymap.bindable(&command).map(|b| b.scope.clone()) else { return };

    Text::new(words.current_shortcuts.clone()).show(ui);
    let texts: Vec<String> = env.keymap.bindings(&command).iter().map(|binding| binding_text(env, binding, &home)).collect();
    let pick = state.keys_pick.filter(|at| *at < texts.len());
    let mut selection = Selection::new(pick.into_iter().collect(), pick, pick);
    let out = List::<usize>::new(words.current_shortcuts.clone())
        .id_salt("keys")
        .select(SelectMode::Single)
        .sizing(Sizing::Content)
        .natural_height(true)
        .selection(Bind::bound(&mut selection))
        .empty(words.none.clone())
        .show_items(ui, &Titles(&texts), &mut |key, _| ListRow::new(texts[*key].clone()));
    for event in out.events {
        match event {
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => state.keys_pick = keys.last().copied(),
            CollectionEvent::Selection { change: SelectionChange::Toggle(key), .. } => {
                state.keys_pick = (state.keys_pick != Some(key)).then_some(key)
            }
            CollectionEvent::Selection { change: SelectionChange::Clear, .. } => state.keys_pick = None,
            _ => {}
        }
    }
    if !env.options.editable {
        return;
    }

    new_shortcut(ui, now, env, state, &command, &home);
    let already_assigned = state.field.as_ref().is_some_and(|field| env.field_already_assigned(field));
    if let Some(field) = &state.field {
        let (held, shadowed) = env.field_names(field);
        let names = join_names(field.commands().zip(held.into_iter().chain(shadowed)));
        let line = if !names.is_empty() {
            words.now_used_by_command.fill(&[("command", &names)])
        } else if already_assigned {
            words.now_used_by_command.fill(&[("command", &env.text.label_of(env.keymap, &command))])
        } else {
            words.not_used_by_any_command.as_str().to_owned()
        };
        Text::new(line).shade(Shade::Muted).show(ui);
    }
    // A chord the command already holds is not assigned twice.
    let assignable = state.field.is_some() && !already_assigned;
    Row::new().show(ui, |ui, _| {
        if clicked(&Button::new(words.assign.clone()).id_salt("assign").enabled(assignable).show(ui)) {
            state.assign_field(env);
        }
        if clicked(&Button::new(words.remove.clone()).id_salt("remove").enabled(pick.is_some()).show(ui)) {
            state.remove_picked(env);
        }
    });
}
