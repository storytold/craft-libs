//! The token browser: every colour and size of the subject theme as a list of groups, with filters
//! over it.

use super::chip::chip;
use super::rows::{Filters, Row, TokenRows};
use super::selection::Selection as EditorSelection;
use super::words::{layer_words, value_words};
use craft_behavior::{Selection, SelectionChange};
use craft_theme::{ColorToken, Explained, Mode};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, CollectionEvent, Held, Pattern, Props, SelectMode, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row as Line, Stack};
use craft_ui::list::{List, ListRow, OpenSet, ThumbSize};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::TypeRole;
use craft_ui::text::TextField;
use egui::Ui;
use std::collections::HashSet;

/// What the browser keeps between passes: the filters and which groups are open.
#[derive(Clone, Default)]
struct Session {
    filters: Filters,
    open: OpenSet<Row>,
}

/// The list of tokens of an explanation, in groups that open and close, with a filter by path and by pins, moves
/// and failing pairs.
///
/// - The selected row follows the bound selection. Selecting or activating a token or size row writes it there.
/// - [`reveal`](TokenBrowser::reveal) opens a selection's group and scrolls its row into view in the pass it is given,
///   as often as the host gives it, whether or not the selection changes.
/// - A filter on shows every group's matches, open.
#[derive(Pattern, Props)]
pub struct TokenBrowser<'a> {
    explained: &'a Explained,
    pick: Held<'a, EditorSelection>,
    /// The row to bring into view in this pass.
    #[prop]
    reveal: Option<&'a EditorSelection>,
    /// The tokens the draft changed from the saved theme: their rows carry the edited mark.
    #[prop]
    changed: Option<&'a HashSet<ColorToken>>,
}

impl<'a> TokenBrowser<'a> {
    /// A browser over `explained` that shows and edits the selection `pick`.
    pub fn new(explained: &'a Explained, pick: Bind<'a, EditorSelection>) -> Self {
        TokenBrowser { explained, pick: Held::new(pick), reveal: None, changed: None }
    }

    /// Shows the browser across the room offered.
    pub fn show(self, ui: &mut Ui) {
        let TokenBrowser { explained, mut pick, reveal, changed } = self;
        Stack::new()
            .fill()
            .header(|ui, cx| {
                let filters = &mut cx.memory::<Session>().filters;
                Text::new(overview(explained)).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                TextField::search("Filter by path", Bind::bound(&mut filters.query)).placeholder("Filter by path").show(ui);
                Line::new().wrap(true).show(ui, |ui, _| {
                    Checkbox::new(Bind::bound(&mut filters.pinned)).label("Pinned").show(ui);
                    Checkbox::new(Bind::bound(&mut filters.moved)).label("Moved by contrast").show(ui);
                    Checkbox::new(Bind::bound(&mut filters.failing)).label("Failing pairs only").show(ui);
                });
            })
            .show(ui, |ui, cx| {
                let current = pick.read(cx).unwrap_or_default();
                let revealed = reveal.and_then(|pick| Row::of(pick, explained));
                let session = cx.memory::<Session>();
                if let Some(group) = revealed.and_then(|row| row.group(explained)) {
                    session.open.set(&Row::Group(group), true);
                }
                let rows = TokenRows::of(explained, &session.filters, &session.open);
                let mut selection = Row::of(&current, explained).map_or_else(Selection::default, Selection::single);
                let mut list = List::<Row>::new("Tokens")
                    .select(SelectMode::Single)
                    .type_ahead(true)
                    .tree(true)
                    .empty("No token matches the filters")
                    .selection(Bind::bound(&mut selection));
                if let Some(row) = revealed.filter(|row| rows.contains(row)) {
                    list = list.reveal(row);
                }
                let events = list.show_items(ui, &rows, &mut |key, _| row_of(explained, &rows, changed, key)).events;
                let session = cx.memory::<Session>();
                let mut picked = None;
                for event in events {
                    match event {
                        CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => {
                            picked = keys.last().and_then(|row| row.pick(explained))
                        }
                        CollectionEvent::Activate(row) => match row.pick(explained) {
                            Some(pick) => picked = Some(pick),
                            None => session.open.set(&row, !rows.is_open(&row)),
                        },
                        CollectionEvent::Open(change) => session.open.apply(&change.key, change.open, change.all, rows.headings()),
                        _ => {}
                    }
                }
                if let Some(picked) = picked.filter(|picked| *picked != current) {
                    pick.write(cx, &current, picked, "Pick token");
                }
            });
    }
}

/// The line over the list: how many pairs the explanation measured and how many fall short.
fn overview(explained: &Explained) -> String {
    let variant = if explained.resolved.variant_used == Mode::Dark { "dark" } else { "light" };
    let failing = explained.pairs.iter().filter(|pair| !pair.pair.passes()).count();
    format!(
        "{variant} variant: {} pairs measured, {failing} below their minimum, {} reported",
        explained.pairs.len(),
        explained.resolved.warnings.len()
    )
}

/// The list row of `key`: a heading, or a token with its colour chip and value, or a size with its value and layer.
fn row_of(explained: &Explained, rows: &TokenRows, changed: Option<&HashSet<ColorToken>>, key: &Row) -> ListRow<'static> {
    let depth = rows.depth_of(key);
    match key {
        Row::Group(name) => ListRow::new(*name).heading().depth(depth).group(rows.is_open(key)),
        Row::Token(token) => {
            let value = explained.resolved.tokens.color(*token);
            let row = ListRow::new(token.path()).depth(depth).thumb(ThumbSize::Small, chip(value));
            let row = if changed.is_some_and(|changed| changed.contains(token)) { row.trailing_named("\u{25cf}", "edited") } else { row };
            row.trailing(value.to_hex())
        }
        Row::Size(at) => match explained.sizes.get(*at) {
            Some(origin) => {
                ListRow::new(origin.path.clone()).depth(depth).trailing(format!("{} · {}", value_words(origin.value), layer_words(origin.layer)))
            }
            None => ListRow::spacer(),
        },
    }
}
