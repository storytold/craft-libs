//! The Appearance group's theme list (design 1.3): Built-in and Installed sections, a row per theme with its
//! thumbnail, the mode tags, who uses it, the favourite star and the row menu.

use super::group::{AppearanceWords, keyed};
use super::thumbnail::ThemeThumbnails;
use crate::buttons::Button;
use crate::contract::{
    ActivateOn, BodyCx, CollectionEvent, Entry, LabelKind, Pad, Props as _, Remember as _, SelectMode, Show as _, ShowCollection as _,
    ShowContainer as _, SideLabel, WrapWidth, clicked,
};
use crate::display::{Shade, Text};
use crate::form::Field;
use crate::layout_components::Row;
use crate::list::{List, ListRow, RowEvent, RowInk, ThumbSize, TrailingFace, TrailingPart};
use crate::menu::Menu;
use crate::style::{SurfaceKind, TypeRole};
use craft_behavior::{DisplayOrder, IconId, ItemSource};
use craft_theme::{ModeChoice, SUITE_DEFAULT, SuiteChoice, ThemeDef, ThemeId, Variants, builtins};
use craft_theme_store::{AppearanceAction, AppearanceDraft, FileKind, Problem, Scope, SelectionChange, Snapshot, SuiteView};
use egui::Ui;
use std::borrow::Cow;
use std::sync::Arc;

/// The list shows at most this many rows at their natural height and scrolls the rest, so Size and the rows after
/// it stay near the top of the page.
const MAX_ROWS: u16 = 9;

/// The favourite star of a row.
const STAR: TrailingPart = TrailingPart::new(0);

/// What the list keeps between passes.
#[derive(Clone, Default)]
struct ListMemory {
    /// The theme the list last scrolled into view: the list reveals the theme shown now whenever it differs.
    revealed: Option<ThemeId>,
    /// The snapshot the thumbnails were made from.
    snapshot: Option<Arc<Snapshot>>,
    thumbnails: ThemeThumbnails,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    /// The heading of the built-in (`false`) or installed (`true`) themes.
    Heading(bool),
    /// The note under the Installed heading while nothing is installed.
    NoneInstalled,
    Theme(ThemeId),
}

/// The rows in display order, with the themes they show.
struct Rows<'a> {
    keys: Vec<Key>,
    themes: Vec<&'a ThemeDef>,
}

impl Rows<'_> {
    fn theme(&self, id: &ThemeId) -> Option<&ThemeDef> {
        self.themes.iter().copied().find(|theme| theme.id == *id)
    }
}

impl DisplayOrder<Key> for Rows<'_> {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> Key {
        self.keys[at].clone()
    }

    fn is_section(&self, at: usize) -> bool {
        matches!(self.keys[at], Key::Heading(_))
    }

    fn enabled(&self, at: usize) -> bool {
        !matches!(self.keys[at], Key::NoneInstalled)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        match &self.keys[at] {
            Key::Theme(id) => self.theme(id).map(|theme| Cow::Borrowed(theme.name.as_str())),
            Key::Heading(_) | Key::NoneInstalled => None,
        }
    }
}

impl ItemSource<Key> for Rows<'_> {}

/// A pick of a row's menu.
#[derive(Clone, Debug, PartialEq)]
enum MenuPick {
    LightOnly,
    DarkOnly,
    Favorite(bool),
    Remove,
}

/// The theme list and the unreadable files under it: edits `now` and returns the action asked for.
/// `edited` is the choice the rows show, `dark` the mode in effect, `key` the list's automation key.
pub(super) fn theme_list(
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    suite: &SuiteView,
    now: &mut AppearanceDraft,
    (edited, dark): (&SuiteChoice, bool),
    words: &AppearanceWords,
    key: Option<Arc<str>>,
) -> Option<AppearanceAction> {
    let snapshot = &suite.snapshot;
    let builtins = builtins();
    let app_themes = snapshot.app_themes();
    let installed = &app_themes[builtins.len().min(app_themes.len())..];
    let mut keys = vec![Key::Heading(false)];
    keys.extend(builtins.iter().map(|theme| Key::Theme(theme.id.clone())));
    if snapshot.listed || !installed.is_empty() {
        keys.push(Key::Heading(true));
        keys.extend(installed.iter().map(|theme| Key::Theme(theme.id.clone())));
        if installed.is_empty() {
            keys.push(Key::NoneInstalled);
        }
    }
    let rows = Rows { keys, themes: builtins.iter().chain(installed).collect() };

    let memory = cx.memory_at::<ListMemory>("themes");
    if memory.snapshot.as_ref().is_none_or(|kept| !Arc::ptr_eq(kept, snapshot)) {
        memory.thumbnails = ThemeThumbnails::of(rows.themes.iter().copied(), &memory.thumbnails);
        memory.snapshot = Some(Arc::clone(snapshot));
    }
    let thumbnails = memory.thumbnails.clone();
    // The theme in each slot, the suite's default where nothing is chosen; the theme the app shows now is the slot of
    // the mode in effect.
    let default = ThemeId::parse(SUITE_DEFAULT).ok();
    let (light, dark_slot) = (edited.theme_light.clone().or_else(|| default.clone()), edited.theme_dark.clone().or(default));
    let shown_now = if dark { dark_slot.clone() } else { light.clone() };
    let reveal = (memory.revealed != shown_now).then(|| shown_now.clone()).flatten();
    memory.revealed = shown_now.clone();

    let accepted = &snapshot.accepted;
    let drafted = now.change.clone();
    let picked_here = |id: &ThemeId| drafted.theme_light.as_ref() == Some(id) || drafted.theme_dark.as_ref() == Some(id);
    let mut list = List::<Key>::new(words.theme.clone())
        .select(SelectMode::None)
        .activate(ActivateOn::Click)
        .row_menu()
        .surface(SurfaceKind::Sunken)
        .pad(Pad::Control)
        .max_rows(MAX_ROWS);
    if let Some(id) = reveal {
        list = list.reveal(Key::Theme(id));
    }
    let out = keyed(list, key).show_items(ui, &rows, &mut |key, item| {
        let id = match key {
            Key::Heading(installed) => return ListRow::new(if *installed { words.installed.clone() } else { words.built_in.clone() }).caption_head(),
            Key::NoneInstalled => return ListRow::new(words.none_installed.clone()).check(false).ink(RowInk::Dimmed),
            Key::Theme(id) => id,
        };
        let Some(theme) = rows.theme(id) else { return ListRow::new(id.as_str().to_owned()) };
        let thumbnail = thumbnails.get(id.as_str()).cloned();
        let row = ListRow::new(theme.name.clone()).check(shown_now.as_ref() == Some(id)).thumb(ThumbSize::Medium, move |cx, rect| {
            if let Some(thumbnail) = &thumbnail {
                thumbnail.paint(cx, rect);
            }
        });
        // The first trailing item added is the outermost: star, used by, then the mode tags.
        let favorite = accepted.favorites.contains(id);
        let row = match favorite {
            true => row.trailing_part(STAR, TrailingFace::Icon(IconId::new("star_filled").into()), words.remove_favorite.clone()),
            false => row.trailing_part_revealed(STAR, TrailingFace::Icon(IconId::new("star").into()), words.add_favorite.clone()),
        };
        let users = accepted.users(id);
        let row = match id.is_builtin() || users.is_empty() {
            true => row,
            false => {
                let (short, tip) = used_by_words(&users, words);
                row.trailing_named(short, tip)
            }
        };
        let row = match dark_slot.as_ref() == Some(id) {
            true => row.trailing_short(words.tag_dark.clone(), IconId::new("moon"), words.tag_dark.clone(), dark),
            false => row,
        };
        let row = match light.as_ref() == Some(id) {
            true => row.trailing_short(words.tag_light.clone(), IconId::new("sun"), words.tag_light.clone(), !dark),
            false => row,
        };
        match (item.row.menu_open, remove_refusal(&users, picked_here(id), words)) {
            (true, Some(reason)) if !id.is_builtin() => row.below(Text::new(reason).role(TypeRole::Caption).shade(Shade::Muted), |_| {}),
            _ => row,
        }
    });

    let mut action = None;
    let mode = edited.mode.unwrap_or(ModeChoice::System);
    for event in &out.events {
        match event {
            CollectionEvent::Activate(Key::Theme(id)) => {
                if let Some(theme) = rows.theme(id) {
                    now.change = now.change.clone().then(SelectionChange::pick_theme(theme).showing(mode));
                }
            }
            CollectionEvent::Item(Key::Theme(id), RowEvent::Trailing { part, .. }) if *part == STAR => {
                action = Some(AppearanceAction::Favorite(id.clone(), !accepted.favorites.contains(id)));
            }
            _ => {}
        }
    }
    if let Some(request) = &out.menu
        && let Key::Theme(id) = &request.key
        && let Some(theme) = rows.theme(id)
    {
        let favorite = accepted.favorites.contains(id);
        let mut entries = Vec::new();
        if theme.variants == Variants::Both {
            entries.push(Entry::new(MenuPick::LightOnly, words.use_light_only.clone()));
            entries.push(Entry::new(MenuPick::DarkOnly, words.use_dark_only.clone()));
        }
        let star = if favorite { &words.remove_favorite } else { &words.add_favorite };
        entries.push(Entry::new(MenuPick::Favorite(!favorite), star.clone()));
        if !id.is_builtin() {
            let remove = Entry::new(MenuPick::Remove, words.remove.clone());
            let remove = match remove_refusal(&accepted.users(id), picked_here(id), words) {
                Some(reason) => remove.enabled(false).disabled_reason(reason),
                None => remove,
            };
            entries.extend([Entry::separator(), remove]);
        }
        match Menu::context(words.theme_menu.clone(), &out.response).pick(ui, &entries).picked {
            Some(MenuPick::LightOnly) => now.change.theme_light = Some(id.clone()),
            Some(MenuPick::DarkOnly) => now.change.theme_dark = Some(id.clone()),
            Some(MenuPick::Favorite(on)) => action = Some(AppearanceAction::Favorite(id.clone(), on)),
            Some(MenuPick::Remove) => action = Some(AppearanceAction::Remove(id.clone())),
            None => {}
        }
    }

    if !snapshot.listed {
        Text::new(words.loading.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
    }
    let unreadable: Vec<String> =
        snapshot.problems.iter().filter(|problem| matches!(problem, Problem::File { kind: FileKind::Theme, .. })).map(ToString::to_string).collect();
    if !unreadable.is_empty() {
        let n = unreadable.len() as u64;
        Text::new(words.unreadable.text(n, &n.to_string())).role(TypeRole::Caption).shade(Shade::Muted).tooltip(unreadable.join("\n")).show(ui);
    }
    action
}

/// Import Theme… and the drop hint after it, in the control column under the list: whether Import was pressed.
pub(super) fn import_row(ui: &mut Ui, suite: &SuiteView, words: &AppearanceWords, key: Option<Arc<str>>) -> bool {
    let mut pressed = false;
    uncaptioned(words.import.clone()).id_salt("import_row").show(ui, |ui, _| {
        Row::new().wrap(true).wrap_width(WrapWidth::Room).show(ui, |ui, _| {
            let import = Button::new(words.import.clone()).id_salt("import").enabled(!suite.importing);
            pressed = clicked(&keyed(import, key.clone()).show(ui));
            Text::new(words.drop_hint.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        });
    });
    pressed
}

/// A field named `name` whose caption is hidden: its control starts in the control column of the rows around it.
pub(super) fn uncaptioned<'f>(name: impl Into<crate::runtime::env::Label>) -> Field<'f> {
    Field::new(name).side(SideLabel::new().kind(LabelKind::Hidden))
}

/// Why Remove… is disabled for a theme: who uses it, or that the draft picks it; `None` while nothing does.
fn remove_refusal(users: &[Scope], picked_here: bool, words: &AppearanceWords) -> Option<String> {
    let name = |scope: &Scope| match scope {
        Scope::Suite => words.all_apps.as_str().to_owned(),
        Scope::App(app) => app.display_name(),
    };
    match (users.is_empty(), picked_here) {
        (false, _) => Some(words.in_use_by.fill(&[("users", &words.joined(&users.iter().map(name).collect::<Vec<_>>()))])),
        (true, true) => Some(words.in_use_here.as_str().to_owned()),
        (true, false) => None,
    }
}

/// Who uses a theme, short for its row: "All", "All +2", the app's name or "3 apps"; and the tooltip that names them
/// all. ThemeCraft's Library shows the same words.
pub fn used_by_words(users: &[Scope], words: &AppearanceWords) -> (String, String) {
    let name = |scope: &Scope| match scope {
        Scope::Suite => words.used_all_apps.as_str().to_owned(),
        Scope::App(app) => app.display_name(),
    };
    let all = users.iter().map(name).collect::<Vec<_>>().join(", ");
    let apps = users.iter().filter(|scope| matches!(scope, Scope::App(_))).count();
    let short = match (users.contains(&Scope::Suite), apps) {
        (true, 0) => words.used_all.as_str().to_owned(),
        (true, count) => words.used_all_plus.fill(&[("n", &count.to_string())]),
        (false, 1) => users.iter().map(name).next().unwrap_or_default(),
        (false, count) => words.used_apps.fill(&[("n", &count.to_string())]),
    };
    (short, words.used_by.fill(&[("names", &all)]))
}
