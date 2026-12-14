//! `RecentList`: the recent files as rows with their age and thumbnail, and the body every recent view of the start
//! page shares.

use super::recent::{RecentFile, RecentSort, RecentView, ThumbKey};
use super::start::{
    HOME_RECENT_PICTURE_ASPECT, Leads, PICTURE_HIGH, PICTURE_WIDE, Page, REMOVE, StartAction, StartOutput, StartRecentCommands, ThumbHost, folder_of,
    paint_thumb, read_events,
};
use super::words::ShellWords;
use crate::buttons::Button;
use crate::contract::overlay::Opener;
use crate::contract::{
    ActivateOn, BodyCx, CollectionEvent, CollectionResponse, ColumnSort, ColumnSpec, Gap, Props as _, Remember as _, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Sizing, clicked,
};
use crate::display::{Shade, Text};
use crate::list::{List, ListRow, RowEvent, RowInk, ThumbAspect, ThumbSize, TrailingFace};
use crate::menu::{Menu, MenuItem};
use crate::notices::{Notice, NoticeLayout};
use crate::primitives::{IconSpec, ThumbSource, Thumbnails};
use crate::runtime::commands::{self, CommandSet as _, Commands as _, FireSource};
use crate::runtime::env::{Env, Label};
use crate::table::Table;
use crate::tile_grid::{BadgeKind, BadgeSlot, Tile, TileBadge, TilePartEvent};
use craft_behavior::{ColumnKey, ColumnWidth, IconId, keyed};
use craft_theme::variant::Tone;
use egui::Ui;
use std::borrow::Cow;
use std::cell::RefCell;
use std::path::PathBuf;

type HeaderControls<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// When a recent row of a list shows its remove button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RecentRemove {
    /// On a hovered or selected row, or while the button has focus: a quiet list.
    #[default]
    Revealed,
    /// On every row, so the list says at a glance that each file can be taken off it: DeckCraft's File page.
    Always,
}

/// How a recent file's row of a list draws the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RecentRows {
    /// Two lines: the name, with the folder under it in the caption role, and the picture when there are thumbnails.
    #[default]
    TwoLines,
    /// One line: the icon, the name in the accent ink and the folder after it on the same line in the detail's look.
    /// The row shows no picture, so a list of them stays one control row per file.
    OneLine,
    /// One line, as `OneLine` but the name in the row's plain text: the icon, the name, then its folder on the same
    /// line in the detail's look, smaller and dimmer. A [`RecentList`] of them stands under its heading in the heading
    /// strength with no rule above it, as the rows read as one block with it. The row shows no picture. FilmCraft's
    /// Import page.
    Inline,
    /// A table under a header row of Name, Type, Recent and Size: the picture, the name without its extension and the
    /// extension in capitals after it; the file's format (`RecentFile::kind`, else the extension); how long ago it was
    /// last opened; and its size (`RecentFile::size`). The header marks the column the files are sorted by; its cells
    /// do not sort, the page's Sort choice does, and Name orders by the name as shown, then by the extension. A file's
    /// note (`RecentFile::note`) is not shown. In a narrow room the Recent column narrows to leave the name more room.
    Columns,
}

/// The columns of `RecentRows::Columns`.
const NAME_COLUMN: ColumnKey = ColumnKey::new("name");
const TYPE_COLUMN: ColumnKey = ColumnKey::new("type");
const RECENT_COLUMN: ColumnKey = ColumnKey::new("recent");
const SIZE_COLUMN: ColumnKey = ColumnKey::new("size");

/// The header of `RecentRows::Columns`, in the page's words, in a room `room` control heights wide. Name fills what the
/// others leave. Where that would be under 8 control heights the Recent column gives up room, from 5 down to 3; the
/// columns never run past the room, as the table does not scroll sideways.
fn recent_columns(words: &ShellWords, room: f32) -> Vec<ColumnSpec> {
    let (name, other) = (8.0, 3.0);
    let recent = (room - name - 2.0 * other).clamp(other, 5.0);
    vec![
        ColumnSpec::new(NAME_COLUMN, words.column_name.clone(), ColumnWidth::fill(1.0)),
        ColumnSpec::new(TYPE_COLUMN, words.column_type.clone(), ColumnWidth::Controls(other)),
        ColumnSpec::new(RECENT_COLUMN, words.column_recent.clone(), ColumnWidth::Controls(recent)),
        ColumnSpec::new(SIZE_COLUMN, words.column_size.clone(), ColumnWidth::Controls(other)).numeric(),
    ]
}

/// The header's mark for the files' order: Last Opened is the Recent column newest first, Name the Name column. Created
/// has no column, so no header is marked.
fn column_sort(sort: Option<RecentSort>) -> Option<ColumnSort> {
    match sort? {
        RecentSort::Opened => Some(ColumnSort::descending(RECENT_COLUMN)),
        RecentSort::Name => Some(ColumnSort::ascending(NAME_COLUMN)),
        _ => None,
    }
}

/// The recent files as rows, with the commands of a recent file and its context menu. The files arrive in the order
/// the app wants them shown; the list does not sort.
#[must_use = "show the list with `show`"]
#[derive(crate::contract::Pattern)]
pub struct RecentList<'a> {
    recent: &'a [RecentFile],
    heading: Option<Label>,
    controls: Option<HeaderControls<'a>>,
    max_recent: usize,
    empty: Option<Label>,
    now: Option<i64>,
    thumbnails: Option<ThumbHost<'a>>,
    picture: (u16, u16),
    remove: RecentRemove,
    rows: RecentRows,
    icon: Option<IconId>,
    heading_sections: bool,
}

impl<'a> RecentList<'a> {
    /// A list of `recent` files.
    pub fn new(recent: &'a [RecentFile]) -> Self {
        RecentList {
            recent,
            heading: None,
            controls: None,
            max_recent: usize::MAX,
            empty: None,
            now: None,
            thumbnails: None,
            picture: (PICTURE_WIDE, PICTURE_HIGH),
            remove: RecentRemove::default(),
            rows: RecentRows::default(),
            icon: None,
            heading_sections: false,
        }
    }

    /// When a row shows its remove button (default `RecentRemove::Revealed`).
    pub fn remove(mut self, remove: RecentRemove) -> Self {
        self.remove = remove;
        self
    }

    /// How a row draws its file (default `RecentRows::TwoLines`).
    pub fn rows(mut self, rows: RecentRows) -> Self {
        self.rows = rows;
        self
    }

    /// The icon of a row that shows no picture, a catalogue name, in place of `file`.
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The title of the existing section, in place of its localized Recent title.
    pub fn heading(mut self, heading: impl Into<Label>) -> Self {
        self.heading = Some(heading.into());
        self
    }

    /// The heading in the heading strength with no rule above it, as `StartScreen::heading_sections` shows its
    /// sections: a list that is a page's own section (DeckCraft's Open page). By default the heading is a panel
    /// section's, under a rule.
    pub fn heading_sections(mut self) -> Self {
        self.heading_sections = true;
        self
    }

    /// The trailing header controls of the section, which keep their own input and focus.
    /// The callback runs per pass; controls apply only the input delivered to that pass.
    pub fn controls(mut self, controls: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.controls = Some(Box::new(controls));
        self
    }

    /// At most this many recent files show.
    pub fn max_recent(mut self, max_recent: usize) -> Self {
        self.max_recent = max_recent;
        self
    }

    /// The text shown when there are no recent files.
    pub fn empty(mut self, empty: impl Into<Label>) -> Self {
        self.empty = Some(empty.into());
        self
    }

    /// The time the age lines count from, in seconds since the Unix epoch. Without it the rows show no age.
    pub fn now(mut self, now: Option<i64>) -> Self {
        self.now = now;
        self
    }

    /// Rows ask `thumbnails.state(..)` for what they show; `source` gives each key's revision.
    pub fn thumbnails(mut self, thumbnails: &'a Thumbnails<ThumbKey>, source: &'a dyn ThumbSource<ThumbKey>) -> Self {
        self.thumbnails = Some((thumbnails, source));
        self
    }

    /// The shape of the row pictures, wide to high (default 16:9). A zero part keeps the default.
    pub fn picture_aspect(mut self, wide: u16, high: u16) -> Self {
        if wide > 0 && high > 0 {
            self.picture = (wide, high);
        }
        self
    }

    /// Shows the rows in their own section and reports what the user did.
    pub fn show(self, ui: &mut Ui) -> StartOutput {
        let RecentList { recent, heading, controls, max_recent, empty, now, thumbnails, picture, remove, rows, icon, heading_sections } = self;
        let env = Env::of(ui);
        // An inline list stands under a quiet heading, as the line rows read as one block with it.
        let heading_sections = heading_sections || rows == RecentRows::Inline;
        let words = env.words::<ShellWords>();
        let actions = RefCell::new(Vec::new());
        let page = Page {
            env: &env,
            words: &words,
            thumbnails,
            picture,
            card_zoom: None,
            paper: None,
            drop_hint: None,
            now,
            actions: &actions,
            offers_new: true,
            offers_open: true,
            pinned_title: None,
            templates_title: None,
            new_label: None,
            open_label: None,
            heading_sections,
            remove,
            recent_title: heading.as_ref(),
            recent_rows: rows,
            recent_icon: icon.as_ref(),
            recent_type_badges: false,
        };
        let files: Vec<RecentFile> = recent.iter().take(max_recent).cloned().collect();
        let empty = empty.unwrap_or_else(|| words.no_recent.clone());
        let section = page.section(page.recent_title()).header_gap(Gap::Section).command_scope(StartRecentCommands::SCOPE);
        let section = match controls {
            Some(controls) => section.controls(controls),
            None => section,
        };
        let shown = section.show(ui, |ui, cx| {
            // A list on a page says it is empty in a muted line at the reading start under its heading, where its
            // rows would begin; the start screen's empty state stays the centred notice of `recent_body`.
            if files.is_empty() {
                let _ = Text::new(empty.clone()).shade(Shade::Muted).show(ui);
            } else {
                recent_body(&page, ui, cx, &files, (RecentView::List, None, false), &empty, false);
            }
        });
        StartOutput { response: shown.output.response, actions: actions.into_inner() }
    }
}

/// The body of a recent section: the commands of the recent files, the rows as a grid or a list, the events as
/// actions and the context menu. `empty` is the text of the no-files state when the page has no drop card.
/// `desktop_home` gives the grid's cards the desktop Home page's wider pictures and regular padding. `sort` is the
/// order the files are in when the page chose it, which a table's header marks.
pub(super) fn recent_body(
    page: &Page<'_>,
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    files: &[RecentFile],
    (current, sort, shortcuts_require_focus): (RecentView, Option<RecentSort>, bool),
    empty: &Label,
    desktop_home: bool,
) {
    let words = page.words;
    let mut lead = cx.keep::<Leads>().recent.clone().filter(|path| files.iter().any(|file| &file.path == path));
    // One rule for the menu row, the palette and the keys: where the platform cannot reveal a file, the command is disabled.
    cx.publish(StartRecentCommands::Reveal, commands::CommandState::new().enabled(craft_platform::open::CAN_REVEAL));
    while let Some((command, fired)) = cx.take_command::<StartRecentCommands>() {
        if shortcuts_require_focus && fired.source == FireSource::Key && fired.target.is_none_or(|id| !commands::focus_within(ui.ctx(), id)) {
            continue;
        }
        let action = match (command, lead.clone()) {
            (StartRecentCommands::Clear, _) => Some(StartAction::ClearRecent),
            (StartRecentCommands::Open, Some(path)) => Some(StartAction::OpenRecent(path)),
            (StartRecentCommands::Remove, Some(path)) => Some(StartAction::RemoveRecent(path)),
            (StartRecentCommands::Reveal, Some(path)) => Some(StartAction::RevealRecent(path)),
            _ => None,
        };
        if let Some(action) = action {
            page.push(action);
        }
    }
    if files.is_empty() {
        match page.drop_hint {
            Some(hint) => {
                // The card is a button, so a click, Enter and Space open a file and it has its own Tab stop.
                let card = Button::new(hint.clone()).id_salt("drop").icon(IconId::new("image")).sizing(Sizing::FillWidth).show(ui);
                if clicked(&card) {
                    page.push(StartAction::Open);
                }
            }
            None => {
                let _ = Notice::new(Tone::Neutral, empty.clone()).layout(NoticeLayout::Centred).show(ui);
            }
        }
        return;
    }
    let file_of = |path: &PathBuf| files.iter().find(|file| &file.path == path);
    let source = keyed(files, |file: &RecentFile| file.path.clone()).with_text(|file| Cow::Borrowed(file.name.as_str()));
    // Where a table's rows begin: its response takes in the header above them.
    let mut rows_top = None;
    let (response, (opened, removed)) = if current == RecentView::Grid {
        let grid = page.grid::<PathBuf>(page.recent_title(), true);
        // An app that set its own picture shape keeps it; the 3:2 Home picture is for the default 16:9.
        let grid = match (desktop_home, page.picture == (PICTURE_WIDE, PICTURE_HIGH)) {
            (true, true) => grid.aspect(HOME_RECENT_PICTURE_ASPECT).regular_card_padding(),
            (true, false) => grid.regular_card_padding(),
            _ => grid,
        };
        let out = grid.show_items(ui, &source, &mut |path, _| {
            let Some(file) = file_of(path) else { return Tile::new(Label::Empty) };
            let (name, extension) = if page.recent_type_badges { file.name_and_extension() } else { (file.name.as_str(), None) };
            let tile = page
                .tile(name, page.recent_detail(file), ThumbKey::Recent(file.path.clone()))
                .action(IconId::new("close"), StartRecentCommands::Remove)
                .tooltip(file.path.display().to_string());
            match extension {
                Some(extension) => {
                    let tip = Label::from(words.file_type.fill(&[("type", extension.as_str())]));
                    tile.badge(TileBadge::new(BadgeSlot::StartBottom, BadgeKind::Text(Label::from(extension)), Tone::Neutral, Some(tip)))
                }
                None => tile,
            }
        });
        let corner: Vec<PathBuf> = out
            .response
            .events
            .iter()
            .filter_map(|event| match event {
                // The card's one action, its remove button, is action 0.
                CollectionEvent::Item(key, TilePartEvent::Action(0)) => Some(key.clone()),
                _ => None,
            })
            .collect();
        let (opened, mut removed) = read_events(out.response.events, &mut lead);
        removed.extend(corner);
        (out.response.response, (opened, removed))
    } else {
        let icon = page.recent_icon.cloned().unwrap_or_else(|| IconId::new("file"));
        let pictured = |row, file, size| pictured(page, row, file, &icon, size);
        let out: CollectionResponse<PathBuf, RowEvent> = if page.recent_rows == RecentRows::Columns {
            let units = page.env.units();
            let room = ui.available_width() / page.env.tokens.size.control.md;
            let table = Table::<PathBuf>::new(page.recent_title(), recent_columns(words, room))
                // No column can be hidden, resized or moved, so the header opens no menu.
                .plain_header_menu(true)
                .select(SelectMode::Single)
                .deletable(true)
                .activate(ActivateOn::Click)
                .sort(column_sort(sort))
                .sizing(Sizing::FillWidth)
                .natural_height(true)
                .show_items(ui, &source, &mut |path, icx| {
                    let Some(file) = file_of(path) else { return ListRow::new(Label::Empty) };
                    let (name, extension) = file.name_and_extension();
                    let mut row = ListRow::new(Label::from(name.to_owned())).cells(icx.cells()).tooltip(file.path.display().to_string());
                    if let Some(extension) = &extension {
                        row = row.detail(extension.clone()).detail_after();
                    }
                    if let Some(kind) = file.kind.clone().filter(|kind| !kind.trim().is_empty()).or(extension) {
                        row = row.cell(TYPE_COLUMN, kind).cell_muted(TYPE_COLUMN);
                    }
                    if let Some(age) = page.age(file.opened) {
                        row = row.cell(RECENT_COLUMN, age).cell_muted(RECENT_COLUMN);
                    }
                    if let Some(size) = file.size {
                        row = row.cell(SIZE_COLUMN, units.file_size(size)).cell_muted(SIZE_COLUMN);
                    }
                    let (face, remove) =
                        (TrailingFace::Icon(IconSpec::svg(IconId::new("close"))), words.remove_recent.fill(&[("name", file.name.as_str())]));
                    let row = match page.remove {
                        RecentRemove::Revealed => row.trailing_part_revealed(REMOVE, face, remove),
                        RecentRemove::Always => row.trailing_part(REMOVE, face, remove),
                    };
                    pictured(row, file, ThumbSize::Small)
                });
            rows_top = table.shown.first().map(|row| row.rect.top());
            table
        } else {
            List::<PathBuf>::new(page.recent_title())
                .select(SelectMode::Single)
                .deletable(true)
                .activate(ActivateOn::Click)
                .sizing(Sizing::FillWidth)
                .natural_height(true)
                .show_items(ui, &source, &mut |path, _| {
                    let Some(file) = file_of(path) else { return ListRow::new(Label::Empty) };
                    let row = ListRow::new(Label::from(file.name.clone())).detail(folder_of(&file.path));
                    let row = match page.recent_rows {
                        // The folder follows the name on its line in the detail's look; the one-line rows differ only in
                        // the name's ink.
                        RecentRows::OneLine => row.ink(RowInk::Accent).detail_after(),
                        RecentRows::Inline => row.detail_after(),
                        RecentRows::TwoLines | RecentRows::Columns => row,
                    };
                    let row = row.tooltip(file.path.display().to_string());
                    let detail = page.recent_detail(file);
                    let (face, name) =
                        (TrailingFace::Icon(IconSpec::svg(IconId::new("close"))), words.remove_recent.fill(&[("name", file.name.as_str())]));
                    // The first trailing item is the outermost: an always-shown remove part comes first, so every row's
                    // remove keeps the end column and a row's age or note stands before it.
                    let row = match page.remove {
                        RecentRemove::Revealed => with_detail(row, detail).trailing_part_revealed(REMOVE, face, name),
                        RecentRemove::Always => with_detail(row.trailing_part(REMOVE, face, name), detail),
                    };
                    match page.recent_rows {
                        RecentRows::OneLine | RecentRows::Inline => row.icon(IconSpec::svg(file.icon.clone().unwrap_or_else(|| icon.clone()))),
                        RecentRows::TwoLines | RecentRows::Columns => pictured(row, file, ThumbSize::Medium),
                    }
                })
        };
        // The revealed remove part reports `RowEvent::Trailing`, which `read_events` does not read.
        let part: Vec<PathBuf> = out
            .events
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) if *part == REMOVE => Some(key.clone()),
                _ => None,
            })
            .collect();
        let (opened, mut removed) = read_events(out.events, &mut lead);
        removed.extend(part);
        (out.response, (opened, removed))
    };
    for path in opened {
        page.push(StartAction::OpenRecent(path));
    }
    for path in removed {
        page.push(StartAction::RemoveRecent(path));
    }
    // A right-click on a table's header has no file under it, so it opens no file's menu.
    let on_header = rows_top.is_some_and(|top| Opener::context_release_at(&response).is_some_and(|at| at.y < top));
    if lead.is_some() && !on_header {
        let _ = Menu::context(words.recent_menu.clone(), &response).show(ui, |ui, _| {
            let _ = MenuItem::command(StartRecentCommands::Open).label(words.recent_open.clone()).show(ui);
            let _ = MenuItem::command(StartRecentCommands::Remove).label(words.recent_remove.clone()).show(ui);
            let _ = MenuItem::command(StartRecentCommands::Clear).label(words.recent_clear.clone()).show(ui);
            let _ = MenuItem::command(StartRecentCommands::Reveal).label(words.recent_reveal.clone()).show(ui);
        });
    }
    cx.keep::<Leads>().recent = lead;
}

/// `row` with the picture of `file` at `size`, else `icon`.
fn pictured<'r>(page: &Page<'r>, row: ListRow<'r>, file: &RecentFile, icon: &IconId, size: ThumbSize) -> ListRow<'r> {
    match page.thumbnails {
        Some((thumbnails, source)) => {
            let (key, icon, paper) = (ThumbKey::Recent(file.path.clone()), icon.clone(), page.paper);
            row.thumb_aspect(size, ThumbAspect::new(page.picture.0, page.picture.1), move |cx, rect| {
                paint_thumb(cx, rect, thumbnails, source, &key, paper, &icon);
            })
        }
        None => row.icon(IconSpec::svg(file.icon.clone().unwrap_or_else(|| icon.clone()))),
    }
}

/// `row` with its age or note, when it has one, as its next trailing text.
fn with_detail(row: ListRow<'_>, detail: Option<String>) -> ListRow<'_> {
    match detail {
        Some(detail) => row.trailing(detail),
        None => row,
    }
}
