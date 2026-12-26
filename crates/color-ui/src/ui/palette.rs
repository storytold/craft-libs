//! `SwatchPalette`: a wrapping grid of colour cells that chooses one colour. Its table of cells is
//! `craft_ui::choice::SwatchTable`.

use crate::palette::SwatchKind;
use craft_behavior::{EditEvent, IconId, Mixed, Selection};
use craft_theme::Srgba;
use craft_ui::choice::{CellMarks, SwatchRoom, SwatchSpacing, SwatchTable, SwatchTableOutput};
use craft_ui::contract::{ActivateOn, Bind, Held, LeadOnOpen, ListDrag, NoValue, Outcome, Pattern, Show as _, ShowContainer as _, SpaceAction};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::memory::StageAccess;
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::style::TypeRole;
use egui::{PointerButton, Response, Ui};
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The table's drag mapper, type-erased so the palette needs no payload parameter.
type TableMap = Arc<dyn for<'t> Fn(SwatchTable<'t>) -> SwatchTable<'t>>;

/// The color a cell draws in place of its own (`SwatchPalette::drawn`).
type DrawnFn<'a> = Box<dyn Fn(PaletteCell) -> Option<Srgba> + 'a>;

/// What a [`SwatchPalette`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host reads the pick"]
pub struct SwatchPaletteOutput {
    /// The palette's response.
    pub response: Response,
    /// The pick of this pass as one `Set` of the swatch's colour; `None` when nothing was picked or the pick was the
    /// colour already bound. The palette has already written it to its binding.
    pub edit: Option<EditEvent<Srgba>>,
    /// The request of the Other… cell for the host's colour picker, at the bound colour and keyed by the key given to
    /// [`SwatchPalette::other`], when it was activated this pass.
    pub pick_color: Option<ColorRequest>,
    /// Every swatch click of this pass, also a click on the colour already bound, which files no `edit`.
    pub picked: Option<Srgba>,
    /// The picked entry's index in the palette, including a swatch with the bound colour or a duplicate colour.
    /// The recent row and the Other… cell do not report a swatch index.
    pub picked_swatch: Option<usize>,
    /// The cell `picked` came from, so a host can tell apart cells that show the same color.
    pub cell: Option<PaletteCell>,
}

/// A cell of a [`SwatchPalette`] by its place in the host's lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PaletteCell {
    /// The swatch at this index of the palette's swatches.
    Swatch(usize),
    /// The color at this index of the recent row's colors.
    Recent(usize),
}

impl Outcome for SwatchPaletteOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A wrapping grid of colour cells from the host's list of named colours that chooses one colour.
///
/// - The swatch equal to the colour (compared in 8 bits, the first when several are) is selected; the name is its
///   tooltip. An [`optional`](Self::optional) palette bound to no color, or to a mixed one, selects none, and so does
///   a palette with [`select_by_color`](Self::select_by_color) off and no [`selected_swatch`](Self::selected_swatch).
/// - A click, Space or Enter on a swatch, or a screen reader's click, sets its colour as one `Set`; a click on the
///   colour already bound sets nothing and still reports `picked`.
/// - The palette is one Tab stop: Tab enters on the selected swatch (the first when none is) and the next Tab leaves.
///   Arrows move the focus through the cells as the rows lie, Up and Down to the cell above or below; they choose
///   nothing.
/// - [`other`](Self::other) adds an Other… cell after the swatches, in the same Tab stop and arrow walk: activating it
///   files `pick_color` and sets nothing. [`recent`](Self::recent) adds a captioned row of recent colours under the
///   grid, its own Tab stop, whose pick sets the colour as a swatch's does.
/// - AccessKit: a list box named by the label; each cell a list box option named by its name, with the hex colour as
///   its value.
#[must_use = "show the palette with `show`"]
#[derive(Pattern)]
pub struct SwatchPalette<'a> {
    label: Label,
    color: PaletteColor<'a>,
    swatches: &'a [(Label, Srgba)],
    swatch_kinds: Option<&'a [SwatchKind]>,
    selected_swatch: Option<usize>,
    /// Whether the bound color selects a swatch when `selected_swatch` selects none.
    select_by_color: bool,
    spacing: SwatchSpacing,
    /// Whether the cells are wells at the control height, or small swatch cells.
    wells: bool,
    /// Whether the tables wrap to the width the host's other content sets instead of asking for every cell in a row.
    follow_width: bool,
    /// The number of cells the grid keeps height for.
    room_for: usize,
    drag: Option<TableMap>,
    /// The Other… cell: the key of its colour request and its name.
    other: Option<(String, Label)>,
    /// The recent row: its caption and colours.
    recent: Option<(Label, &'a [Srgba])>,
    /// A fixed number of cells to a row, passed on to its `SwatchTable`.
    per_row: Option<usize>,
    /// The prefix of the swatches' automation keys, passed on to its `SwatchTable` as `cell_keys`.
    cell_keys: Option<Arc<str>>,
    drawn: Option<DrawnFn<'a>>,
}

/// What a palette binds: a colour, or a colour that may be none.
enum PaletteColor<'a> {
    Color(Held<'a, Srgba>),
    Optional(Bind<'a, Option<Srgba>>),
}

impl PaletteColor<'_> {
    /// The bound colour as the palette shows it: `Same(None)` for no colour (or an optional binding that holds
    /// nothing), `Mixed` for several. `None` while a plain colour's binding holds no single colour, and the palette
    /// shows nothing.
    fn read(&mut self, cx: &mut impl StageAccess) -> Option<Mixed<Option<Srgba>>> {
        match self {
            PaletteColor::Color(held) => held.read(cx).map(|color| Mixed::Same(Some(color))),
            PaletteColor::Optional(bind) => Some(bind.reborrow().read(cx).unwrap_or(Mixed::Same(None))),
        }
    }

    /// Writes `after` over `before` as one `Set` named `name`.
    fn write(&mut self, cx: &mut impl StageAccess, before: Mixed<Option<Srgba>>, after: Srgba, name: &str) {
        match self {
            PaletteColor::Color(held) => {
                if let Mixed::Same(Some(before)) = before {
                    held.write(cx, &before, after, name);
                }
            }
            PaletteColor::Optional(bind) => {
                let _ = bind.reborrow().write(cx, &EditEvent::set(before, Some(after), Arc::from(name), None));
            }
        }
    }
}

/// What the body picked in its pass.
#[derive(Clone, Copy)]
enum Pick {
    /// A swatch or a recent color, and its cell.
    Color(Srgba, PaletteCell),
    /// The Other… cell.
    Other,
}

/// The cell of `swatches` whose colour is `color`, compared in 8 bits: the first when several are.
fn cell_of(swatches: &[(Label, Srgba)], color: Option<Srgba>) -> Selection<usize> {
    color.and_then(|color| swatches.iter().position(|(_, c)| c.to_rgba() == color.to_rgba())).map_or_else(Selection::default, Selection::single)
}

/// A completed activation, or the table's existing secondary-button pick.
fn picked_cell(table: &SwatchTableOutput, ui: &Ui) -> Option<usize> {
    table.open.or_else(|| {
        table.selected.filter(|_| {
            ui.input(|input| input.pointer.button_pressed(PointerButton::Secondary) || input.pointer.button_released(PointerButton::Secondary))
        })
    })
}

impl<'a> SwatchPalette<'a> {
    /// A palette named `label` of `swatches`, each a name and a colour, choosing the colour bound to `color`.
    pub fn new(label: impl Into<Label>, color: Bind<'a, Srgba>, swatches: &'a [(Label, Srgba)]) -> Self {
        SwatchPalette {
            label: label.into(),
            color: PaletteColor::Color(Held::new(color)),
            swatches,
            swatch_kinds: None,
            selected_swatch: None,
            select_by_color: true,
            spacing: SwatchSpacing::Touching,
            wells: true,
            follow_width: false,
            room_for: 0,
            drag: None,
            other: None,
            recent: None,
            per_row: None,
            cell_keys: None,
            drawn: None,
        }
    }

    /// A palette over a colour that may be none: a host binds its `Mixed<Option<Srgba>>` with `Bind::bound_mixed`.
    /// No swatch is selected for `Same(None)` or `Mixed`, and a pick writes `Mixed::Same(Some(colour))` and reports
    /// the same `edit` as [`new`](Self::new), its `before` the colour or `Mixed` when there was none.
    pub fn optional(label: impl Into<Label>, color: Bind<'a, Option<Srgba>>, swatches: &'a [(Label, Srgba)]) -> Self {
        SwatchPalette {
            label: label.into(),
            color: PaletteColor::Optional(color),
            swatches,
            swatch_kinds: None,
            selected_swatch: None,
            select_by_color: true,
            spacing: SwatchSpacing::Touching,
            wells: true,
            follow_width: false,
            room_for: 0,
            drag: None,
            other: None,
            recent: None,
            per_row: None,
            cell_keys: None,
            drawn: None,
        }
    }

    /// Keys each swatch for automation as `prefix` followed by its index (`menu.color5`), passed on to its
    /// `SwatchTable` as `cell_keys`.
    pub fn cell_keys(mut self, prefix: impl Into<Arc<str>>) -> Self {
        self.cell_keys = Some(prefix.into());
        self
    }

    /// Supplies the kind of each swatch by its index in the palette. Entries without a kind use
    /// `SwatchKind::Process`.
    pub fn swatch_kinds(mut self, kinds: &'a [SwatchKind]) -> Self {
        self.swatch_kinds = Some(kinds);
        self
    }

    /// Selects the entry at `index` when the host knows the swatch's identity. The palette uses the
    /// bound colour to find a selection when the index is absent or out of range.
    pub fn selected_swatch(mut self, index: Option<usize>) -> Self {
        self.selected_swatch = index;
        self
    }

    /// Whether the bound color selects a swatch when no [`selected_swatch`](Self::selected_swatch) index selects one;
    /// on by default. Turned off, the grid selects only the swatch at that index, and none without one, so a host
    /// whose color is linked to no swatch shows no swatch selected while a swatch has the same color. The recent row
    /// still selects the color it holds.
    pub fn select_by_color(mut self, on: bool) -> Self {
        self.select_by_color = on;
        self
    }

    /// The gap between the cells, passed on to its `SwatchTable`.
    pub fn spacing(mut self, spacing: SwatchSpacing) -> Self {
        self.spacing = spacing;
        self
    }

    /// Whether the cells, the recent row's included, are wells at the control height (on by default) or small swatch
    /// cells, passed on to its `SwatchTable`s.
    pub fn wells(mut self, on: bool) -> Self {
        self.wells = on;
        self
    }

    /// Whether the grid and the recent row ask for the width of one cell where they take their width from their
    /// content (off by default), passed on to its `SwatchTable`s as `follow_width`: in a host sized by its content the
    /// host's other content sets the width and the cells wrap to it.
    pub fn follow_width(mut self, on: bool) -> Self {
        self.follow_width = on;
        self
    }

    /// The grid holds `columns` cells per row, passed on to its `SwatchTable` as `per_row`.
    pub fn per_row(mut self, columns: usize) -> Self {
        self.per_row = Some(columns);
        self
    }

    /// The number of cells the grid keeps height for (none by default), passed on to its `SwatchTable` as `room_for`:
    /// a list that fills up, from an empty one, does not make the palette taller until it holds more. The recent row
    /// keeps none.
    pub fn room_for(mut self, cells: usize) -> Self {
        self.room_for = cells;
        self
    }

    /// The payload a cell drags, passed on to its `SwatchTable`.
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&ListDrag<usize>) -> Option<P> + Send + Sync + 'static) -> Self {
        let map = Arc::new(map);
        self.drag = Some(Arc::new(move |table| {
            let map = Arc::clone(&map);
            table.drag_payload(move |drag| map(drag))
        }));
        self
    }

    /// An Other… cell after the swatches, named `label`: activating it files a `ColorRequest` keyed `key` at the bound
    /// colour as `pick_color`, for the host's own picker, and sets nothing.
    pub fn other(mut self, key: impl Into<String>, label: impl Into<Label>) -> Self {
        self.other = Some((key.into(), label.into()));
        self
    }

    /// A row of recent `colors` under `caption`, below the grid, each named by its hex; an empty slice shows no row.
    pub fn recent(mut self, caption: impl Into<Label>, colors: &'a [Srgba]) -> Self {
        self.recent = Some((caption.into(), colors));
        self
    }

    /// The color each cell draws, the recent row's included, in place of its own: a host previews how a color comes out
    /// (its nearest printable one). `None` draws the cell's own color. Display only: a pick, the selection, the names
    /// and the accessible values keep the host's colors.
    pub fn drawn(mut self, drawn: impl Fn(PaletteCell) -> Option<Srgba> + 'a) -> Self {
        self.drawn = Some(Box::new(drawn));
        self
    }

    /// Shows the palette.
    pub fn show(self, ui: &mut Ui) -> SwatchPaletteOutput {
        let SwatchPalette {
            label,
            mut color,
            swatches,
            swatch_kinds,
            selected_swatch,
            select_by_color,
            spacing,
            wells,
            follow_width,
            room_for,
            drag,
            other,
            recent,
            per_row,
            cell_keys,
            drawn,
        } = self;
        let recent = recent.filter(|(_, colors)| !colors.is_empty());
        let recent_cells: Vec<(Label, Srgba)> =
            recent.iter().flat_map(|(_, colors)| colors.iter()).map(|color| (Label::from(color.to_hex()), *color)).collect();
        let name = label.clone();
        // Tables that follow the width take the width of the palette, so the palette takes its column's: sized by its
        // content it would stay one cell wide in a host that measures its content first, with a row for every cell.
        let stack = if follow_width { Stack::new().fill_width() } else { Stack::new() };
        let mut shown = stack.show(ui, |ui, cx| {
            let before = color.read(cx)?;
            let bound = before.same().copied().flatten();
            let preferred = selected_swatch.filter(|&index| index < swatches.len());
            let by_color = if select_by_color { bound } else { None };
            let mut current = preferred.map_or_else(|| cell_of(swatches, by_color), Selection::single);
            // A palette of recent colours alone has no grid: an empty table would be an empty list box in the tree.
            let mut pick = None;
            if !swatches.is_empty() || other.is_some() {
                // Every click activates, so a click on the swatch already selected, which changes no selection, still picks.
                let mut table = SwatchTable::new(label.clone(), swatches)
                    .tips(true)
                    .wells(wells)
                    .follow_width(follow_width)
                    .room_for(room_for)
                    .spacing(spacing)
                    .activate(ActivateOn::Click)
                    .space(SpaceAction::ActivateLead)
                    .primary_picks(false)
                    .selection(Bind::bound(&mut current));
                if let Some(prefix) = &cell_keys {
                    table = table.cell_keys(Arc::clone(prefix));
                }
                if let Some(columns) = per_row {
                    table = table.per_row(columns);
                }
                if let Some(kinds) = swatch_kinds {
                    table = table.marks(move |&at| {
                        let marks = CellMarks::default();
                        match kinds.get(at).filter(|_| at < swatches.len()) {
                            Some(SwatchKind::Global) => marks.global(true),
                            Some(SwatchKind::Spot) => marks.spot(true),
                            _ => marks,
                        }
                    });
                }
                if let Some(drawn) = &drawn {
                    table = table.drawn(move |&at| drawn(PaletteCell::Swatch(at)));
                }
                if let Some(index) = preferred {
                    table = table.rows_stamp(index as u64).lead_on_open(LeadOnOpen::Selected);
                }
                if let Some(map) = &drag {
                    table = map(table);
                }
                if let Some((_, other_label)) = &other {
                    table = table.trailing(other_label.clone(), IconId::new("plus"));
                }
                let table = table.show_all(ui);
                // The Other… cell is keyed `swatches.len()`, past the swatches. A click selects on its press and activates
                // on its release, so only the activation files the request: one request for one click.
                pick = picked_cell(&table, ui).and_then(|at| match swatches.get(at) {
                    Some((_, picked)) => Some(Pick::Color(*picked, PaletteCell::Swatch(at))),
                    None => (other.is_some() && table.open == Some(at) && at == swatches.len()).then_some(Pick::Other),
                });
            } else if room_for > 0 {
                let _ = SwatchRoom::new(room_for).wells(wells).spacing(spacing).show(ui);
            }
            if let Some((caption, _)) = &recent {
                Text::new(caption.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
                let mut current = cell_of(&recent_cells, bound);
                let mut row = SwatchTable::new(caption.clone(), &recent_cells)
                    .tips(true)
                    .wells(wells)
                    .follow_width(follow_width)
                    .activate(ActivateOn::Click)
                    .space(SpaceAction::ActivateLead)
                    .primary_picks(false)
                    .selection(Bind::bound(&mut current));
                if let Some(drawn) = &drawn {
                    row = row.drawn(move |&at| drawn(PaletteCell::Recent(at)));
                }
                let row = row.show_all(ui);
                if let Some((at, (_, picked))) = picked_cell(&row, ui).and_then(|at| recent_cells.get(at).map(|cell| (at, cell))) {
                    pick = Some(Pick::Color(*picked, PaletteCell::Recent(at)));
                }
            }
            Some((before, pick))
        });
        // Once per pass, after the real run: a changed colour is stored and reported, every pick is reported.
        let settled = shown
            .settle(|cx, result| {
                let (before, pick) = result.take()?;
                let bound = before.same().copied().flatten();
                match pick? {
                    Pick::Other => {
                        let key = other.as_ref().map(|(key, _)| key.clone())?;
                        Some((None, None, Some(ColorRequest::new(key, bound).title(name.clone())), None))
                    }
                    Pick::Color(after, cell) => {
                        let unchanged = bound.is_some_and(|bound| bound.to_rgba() == after.to_rgba());
                        let edit = (!unchanged).then(|| {
                            color.write(cx, before, after, name.as_str());
                            let reported = bound.map_or(Mixed::Mixed, Mixed::Same);
                            EditEvent::set(reported, after, Arc::from(name.as_str()), None)
                        });
                        Some((Some(after), edit, None, Some(cell)))
                    }
                }
            })
            .flatten();
        let (picked, edit, pick_color, cell) = settled.unwrap_or((None, None, None, None));
        let picked_swatch = match cell {
            Some(PaletteCell::Swatch(at)) => Some(at),
            _ => None,
        };
        SwatchPaletteOutput { response: shown.output, edit, pick_color, picked, picked_swatch, cell }
    }
}
