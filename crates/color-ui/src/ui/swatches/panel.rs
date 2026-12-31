//! `SwatchesPanel`: the panel body, its state and what it reports.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::IconId;
use craft_cms::convert::CmykConverter;
use craft_i18n::Format;
use craft_theme::Srgba;
use craft_theme::variant::Tone;
use craft_ui::bars::StatusMessage;
use craft_ui::contract::{
    Bind, DropAt, DropPlace, DropZone, Entry, Held, ListDrag, MemoProps, NoValue, Outcome, Pattern, SelectMode, ShowContainer as _,
};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::presets::{
    PresetBrowser, PresetDrop, PresetEvent, PresetFileEvent, PresetFooterOptions, PresetReorder, PresetRowMenu, PresetWords, ThumbFn,
};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Count, Env};
use craft_ui::tile_grid::TileZoom;
use egui::{AsIdSalt, IdSalt, Response, Ui};

use super::library::{GroupView, HostThumb, RowIndex, find_swatch, keep_live, panel_source};
use super::menu::event_edits;
use super::{SWATCH_ZOOM, SwatchAt, SwatchEdit, SwatchKey, SwatchesFileOutput, SwatchesState, SwatchesWords};
use crate::palette::{SwatchGroup, SwatchNote, SwatchReport};

/// What [`SwatchesPanel::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the swatch and runs the edits"]
pub struct SwatchesPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// A swatch was clicked: where it is, its colour (through the document's converter) when it holds one, and whether
    /// it is for the background (Alt held; Ctrl or Cmd too, as PhotoCraft) rather than the foreground. A gradient,
    /// pattern or None swatch reports no colour: the host applies the paint it keeps for the entry.
    pub used: Option<(SwatchAt, Option<Srgba>, bool)>,
    /// The edits the user made this pass, in pass order, for the host to run; the panel never writes the library.
    pub edits: Vec<SwatchEdit>,
    /// The browser events the panel does not turn into `used` or `edits`, in the order they happened: `Activate`,
    /// `Menu`, `DropAt`, `Dropped` and `Reorder`. `Reorder` is also in `edits`; a host runs one of the two.
    /// With [`SwatchesPanel::folder_navigation`], a folder click is forwarded as `Select` and reorder positions
    /// count the full library, including hidden rows.
    /// When enabled by [`SwatchesPanel::report_invalid_renames`], rejected inline renames appear here as `Rename`.
    pub events: Vec<PresetEvent<SwatchKey>>,
    /// The target and command of each host row that ran this pass, in pass order.
    pub menu: Vec<(SwatchKey, String)>,
}

impl Outcome for SwatchesPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

type ToolsFn<'a> = Box<dyn FnMut(&mut Ui) + 'a>;
type RowIconsFn<'a> = Box<dyn Fn(&SwatchKey) -> Vec<(IconSpec<'static>, String)> + 'a>;
type RowItemsFn<'a> = Box<dyn Fn(&SwatchKey) -> Vec<Entry<String>> + 'a>;
type DropMaker<'a> = Box<dyn Fn() -> PresetDrop<'a, SwatchKey> + 'a>;
type PayloadAdder<'a> = Box<dyn for<'b> Fn(PresetBrowser<'b, SwatchKey>) -> PresetBrowser<'b, SwatchKey> + 'a>;

/// The Swatches panel on the library's groups, built on `PresetBrowser`: groups as folders, swatches as flat touching
/// squares with no gap or corner radius (Photoshop), the size the browser's zoom chooses.
///
/// - Click uses the swatch for the foreground; Alt-click (or Ctrl or Cmd) for the background. The swatch is selected,
///   in `SwatchesState::selection`; [`select`](SwatchesPanel::select) chooses one swatch or several.
///   Double-click or F2 renames in place; Delete removes; dragging onto a group moves it. Swatches do not drop onto
///   the canvas.
/// - The footer's + is New Swatch: the foreground colour into the selected swatch's group, named "Color Swatch N", then
///   renamed in place. Its Delete removes every selected swatch and group.
/// - A dragged swatch carries the host's payloads ([`drag_payload`](SwatchesPanel::drag_payload)) to the host's drop
///   targets (a gradient's stops, the canvas), beside the move within the panel.
/// - Every change of the library comes back as a [`SwatchEdit`] with resolved names and positions; the host runs it.
/// - Tooltips name the swatch and its value; AccessKit as the preset browser's grid, each swatch named.
/// - The files of Import, Replace and Export go out as `PresetFileRequest`s from the panel menu; the host answers
///   them with [`SwatchesPanel::apply_file`].
/// - The browser's options [`thumb`](SwatchesPanel::thumb), [`tools`](SwatchesPanel::tools), [`band`](SwatchesPanel::band),
///   [`drop_zone`](SwatchesPanel::drop_zone), [`footer`](SwatchesPanel::footer), [`reveal`](SwatchesPanel::reveal),
///   [`search`](SwatchesPanel::search), [`row_icons`](SwatchesPanel::row_icons), [`takes_drop`](SwatchesPanel::takes_drop),
///   [`row_items`](SwatchesPanel::row_items) and [`columns`](SwatchesPanel::columns) pass through; the events they cause come out in
///   [`SwatchesPanelOutput::events`].
/// - [`thumb_range`](SwatchesPanel::thumb_range) sets the zoom range the browser keeps the swatch size in; a zoom
///   change is written to the state's `browser.zoom` and reports no event.
/// - [`document`](SwatchesPanel::document) keeps the browser's own state (an open rename field, the scroll position)
///   per document, so a host that shows one panel for several documents does not carry it from one to another.
/// - It fills the room it is given, and its browser scrolls the swatches: show it outside a body that scrolls. In a
///   host that takes its width from its content (a popover), [`columns`](SwatchesPanel::columns) sets how many
///   swatches the grid is wide, so the host is as tall as the swatches at that width.
#[must_use = "show the panel with `show`"]
#[derive(Pattern)]
pub struct SwatchesPanel<'a> {
    groups: &'a [SwatchGroup],
    state: Bind<'a, SwatchesState>,
    cmyk: Option<&'a CmykConverter>,
    foreground: Srgba,
    thumb: Option<HostThumb<'a>>,
    tools: Option<ToolsFn<'a>>,
    tools_at_start: bool,
    band: Option<ToolsFn<'a>>,
    drop_zone: Option<DropZone>,
    footer: Option<Option<PresetFooterOptions<'a>>>,
    new_icon: Option<IconId>,
    reveal: Option<SwatchKey>,
    search: bool,
    row_icons: Option<RowIconsFn<'a>>,
    labels: Option<&'a BTreeMap<SwatchKey, String>>,
    select: SelectMode,
    drops: Vec<DropMaker<'a>>,
    report_invalid_renames: bool,
    payloads: Vec<PayloadAdder<'a>>,
    row_items: Option<RowItemsFn<'a>>,
    host_version: Option<u64>,
    document: Option<IdSalt>,
    select_groups: bool,
    group_view: GroupView<'a>,
    bulk_reorder_at: Option<usize>,
    columns: u16,
    thumb_range: TileZoom,
}

/// What the body decided; `show` stores the state and reports the rest after the real run.
struct Settled {
    before_state: SwatchesState,
    st: SwatchesState,
    used: Option<(SwatchAt, Option<Srgba>, bool)>,
    edits: Vec<SwatchEdit>,
    events: Vec<PresetEvent<SwatchKey>>,
    menu: Vec<(SwatchKey, String)>,
}

impl<'a> SwatchesPanel<'a> {
    /// The panel over the library's `groups` and the host-owned `state`; `foreground` is what New Swatch adds.
    pub fn new(groups: &'a [SwatchGroup], state: Bind<'a, SwatchesState>, foreground: Srgba) -> Self {
        SwatchesPanel {
            groups,
            state,
            cmyk: None,
            foreground,
            thumb: None,
            tools: None,
            tools_at_start: false,
            band: None,
            drop_zone: None,
            footer: None,
            new_icon: None,
            reveal: None,
            search: true,
            row_icons: None,
            labels: None,
            select: SelectMode::Single,
            drops: Vec::new(),
            report_invalid_renames: false,
            payloads: Vec::new(),
            row_items: None,
            host_version: None,
            document: None,
            select_groups: false,
            group_view: GroupView::Inline,
            bulk_reorder_at: None,
            columns: 0,
            thumb_range: SWATCH_ZOOM,
        }
    }

    /// Display labels for named swatches and groups. Keys and edit events keep the stored names.
    /// The label map is part of the browser cache input, so changing translations updates the rows.
    pub fn labels(mut self, labels: &'a BTreeMap<SwatchKey, String>) -> Self {
        self.labels = Some(labels);
        self
    }

    /// The document's CMYK converter, which draws CMYK swatches and gives their colours when used; without it they
    /// use the built-in coated CMYK.
    pub fn cmyk(mut self, converter: &'a CmykConverter) -> Self {
        self.cmyk = Some(converter);
        self
    }

    /// Paints each swatch's thumbnail with `paint` over the host's `inputs` in place of the panel's own swatch face
    /// (the host's gradient and pattern previews), as `PresetFns::thumb` does: the inputs are all the painter reads, so
    /// the swatch list keys on them. The painter draws the selected state from `ThumbInfo::selected`.
    pub fn thumb<I: MemoProps + Send + 'a>(mut self, inputs: I, paint: ThumbFn<I, SwatchKey>) -> Self {
        self.thumb = Some(HostThumb::new(inputs, paint));
        self
    }

    /// The host's tools, shown beside the browser's toolbar.
    pub fn tools(mut self, tools: impl FnMut(&mut Ui) + 'a) -> Self {
        self.tools = Some(Box::new(tools));
        self
    }

    /// Places the host's tools at the toolbar's start, the search field after them and the view buttons at its end.
    /// Off by default.
    pub fn tools_at_start(mut self, at_start: bool) -> Self {
        self.tools_at_start = at_start;
        self
    }

    /// The host's content between the browser's toolbar and the swatches (a row of recent colours). The closure can run
    /// more than once a pass, so a host keeps what its last run reports.
    pub fn band(mut self, band: impl FnMut(&mut Ui) + 'a) -> Self {
        self.band = Some(Box::new(band));
        self
    }

    /// Where a drop onto the panel lands.
    pub fn drop_zone(mut self, zone: DropZone) -> Self {
        self.drop_zone = Some(zone);
        self
    }

    /// The footer's options; `None` leaves the footer out. Without it the footer keeps Delete enabled while a swatch
    /// is selected.
    pub fn footer(mut self, footer: Option<PresetFooterOptions<'a>>) -> Self {
        self.footer = Some(footer);
        self
    }

    /// The New button icon when the panel uses its default footer. Explicit `footer` options take precedence.
    pub fn new_icon(mut self, icon: IconId) -> Self {
        self.new_icon = Some(icon);
        self
    }

    /// The swatch to scroll into view.
    pub fn reveal(mut self, key: Option<SwatchKey>) -> Self {
        self.reveal = key;
        self
    }

    /// Whether the browser shows its search field.
    pub fn search(mut self, on: bool) -> Self {
        self.search = on;
        self
    }

    /// The icons trailing each swatch row, through `PresetRow::trailing`.
    pub fn row_icons(mut self, icons: impl Fn(&SwatchKey) -> Vec<(IconSpec<'static>, String)> + 'a) -> Self {
        self.row_icons = Some(Box::new(icons));
        self
    }

    /// How picks select: one swatch, or several with Shift and Cmd.
    pub fn select(mut self, mode: SelectMode) -> Self {
        self.select = mode;
        self
    }

    /// Reports committed inline renames rejected by the panel in [`SwatchesPanelOutput::events`], so the host can
    /// explain the rejection. Accepted renames produce their usual edit. Off by default.
    pub fn report_invalid_renames(mut self, enabled: bool) -> Self {
        self.report_invalid_renames = enabled;
        self
    }

    /// Adds a target for host payloads of type `P` at `place` where `accepts` agrees.
    /// Each drop comes back as `PresetEvent::Dropped`.
    pub fn takes_drop<P: Send + Sync + 'static>(mut self, place: DropPlace, accepts: impl Fn(&P, &DropAt<SwatchKey>) -> bool + 'a) -> Self {
        // The body can run more than once a pass, and a `PresetDrop` is used up by the browser: it is built per run.
        let accepts = Rc::new(accepts);
        self.drops.push(Box::new(move || {
            let accepts = Rc::clone(&accepts);
            PresetDrop::new::<P>(place, move |payload: &P, at: &DropAt<SwatchKey>| accepts(payload, at))
        }));
        self
    }

    /// A swatch drag carries `map` of the dragged swatches too, for the host's drop targets of type `P` (the app's
    /// paint payload), as `PresetBrowser::drag_payload` does.
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&ListDrag<SwatchKey>) -> Option<P> + Send + Sync + 'static) -> Self {
        let map = Arc::new(map);
        self.payloads.push(Box::new(move |browser| {
            let map = Arc::clone(&map);
            browser.drag_payload(move |drag: &ListDrag<SwatchKey>| map(drag))
        }));
        self
    }

    /// The host's rows of the row menu for a swatch, in place of the standard rows; each row run comes out in
    /// [`SwatchesPanelOutput::menu`] with its target, and as `PresetEvent::Menu` in [`SwatchesPanelOutput::events`].
    pub fn row_items(mut self, items: impl Fn(&SwatchKey) -> Vec<Entry<String>> + 'a) -> Self {
        self.row_items = Some(Box::new(items));
        self
    }

    /// The version of everything the host's `row_items`, `takes_drop` and `drag_payload` closures read, as
    /// `PresetBrowser::host_version` takes it: while it holds and nothing reaches the swatches, their view repaints its
    /// last run instead of running in every pass.
    pub fn host_version(mut self, version: u64) -> Self {
        self.host_version = Some(version);
        self
    }

    /// The document whose swatches the panel shows. The browser keeps its own state (an open rename field, the scroll
    /// position) for each document, so a rename left open in one document does not open on another document's
    /// swatch of the same name. Without it the browser keeps that state for the `Ui` it is shown in.
    pub fn document(mut self, document: impl AsIdSalt) -> Self {
        self.document = Some(IdSalt::new(document));
        self
    }

    /// Lets panel interactions select group rows alongside swatches in both views. Off by default.
    pub fn select_groups(mut self, enabled: bool) -> Self {
        self.select_groups = enabled;
        self
    }

    /// Shows each named group as a folder to open, or only the swatches in `open_group` when given. A folder pick
    /// reports `PresetEvent::Select` (click) or `PresetEvent::Activate` (Enter) with the group's key. The host
    /// owns navigation and the button to go back.
    pub fn folder_navigation(mut self, open_group: Option<&'a str>) -> Self {
        self.group_view = open_group.map_or(GroupView::Folders, GroupView::Contents);
        self
    }

    /// The columns of swatches the grid asks for where the panel takes its width from its content (a popover), as
    /// `PresetBrowser::columns` takes them. The count is a width request: the grid asks for this many swatches' width,
    /// and where the host has less room it takes the room it has and measures its height at that narrower width,
    /// showing fewer columns when fewer swatches fit (never fewer than one, which shrinks toward the room). 0 (the
    /// default) asks for one swatch's width. A panel given its width (a dock column) lays the swatches out across it
    /// instead.
    pub fn columns(mut self, columns: u16) -> Self {
        self.columns = columns;
        self
    }

    /// The zoom range of the swatches, as `PresetBrowser::thumb_range` takes it: the browser clamps the state's zoom
    /// to it each pass, and the footer's slider and buttons stay inside it. The default runs from a third of the card
    /// thumbnail to five times it, so a host whose views use a smaller swatch passes a range that reaches it.
    /// [`SwatchesState::default`] starts at a third; a host with another starting size sets `browser.zoom` itself.
    pub fn thumb_range(mut self, range: TileZoom) -> Self {
        self.thumb_range = range;
        self
    }

    /// Emits one [`SwatchEdit::Reorder`] for a move of at least `items`, so a host using
    /// [`SwatchLibrary::apply`](super::SwatchLibrary::apply) can move them together. Single moves still report an
    /// individual edit. Without this option the panel reports one edit per moved item.
    pub fn bulk_reorders(mut self, items: usize) -> Self {
        self.bulk_reorder_at = Some(items.max(2));
        self
    }

    /// Draws the panel and returns the user's actions this pass.
    pub fn show(self, ui: &mut Ui) -> SwatchesPanelOutput {
        let SwatchesPanel {
            groups,
            state,
            cmyk,
            foreground,
            thumb,
            mut tools,
            tools_at_start,
            mut band,
            drop_zone,
            footer,
            new_icon,
            reveal,
            search,
            row_icons,
            labels,
            select,
            drops,
            report_invalid_renames,
            payloads,
            row_items,
            host_version,
            document,
            select_groups,
            group_view,
            bulk_reorder_at,
            columns,
            thumb_range,
        } = self;
        let cmyk = cmyk.unwrap_or_else(|| CmykConverter::coated());
        let words = Env::of(ui).words::<SwatchesWords>();
        let mut held_state = Held::new(state);
        let ctx = ui.ctx().clone();
        // A document's browser has an id of its own; otherwise the browser takes the scope id of the `Ui` it is shown in.
        let document_id = document.map(|document| ui.scope_id().with(document));
        let browser_id = document_id.unwrap_or_else(|| ui.scope_id());
        let icons: BTreeMap<&str, Vec<(IconSpec<'static>, String)>> = match &row_icons {
            Some(icons) => {
                groups.iter().flat_map(|g| g.entries.iter()).map(|e| (e.name.as_str(), icons(&SwatchKey::Swatch(e.name.clone())))).collect()
            }
            None => BTreeMap::new(),
        };
        // Built once: the body can run more than once a pass, and the host's painter is moved into the source.
        let source = panel_source(groups, cmyk, icons, thumb, group_view, true, labels);
        // Events look names up in this index, which reads the rows at the first lookup.
        let rows = RowIndex::new(groups).group_view(group_view);
        let mut shown = Stack::new().fill().show(ui, |ui, cx| {
            let before_state = held_state.read(cx)?;
            let mut st = before_state.clone();
            keep_live(groups, &mut st.selection);
            let footer_options = match &footer {
                Some(host) => host.clone(),
                None => {
                    let mut options = PresetFooterOptions::new().can_delete(st.selection.items.iter().any(|key| rows.in_view(key)));
                    if let Some(icon) = &new_icon {
                        options = options.new_icon(icon.clone());
                    }
                    Some(options)
                }
            };
            let out = {
                let mut browser = PresetBrowser::new(words.title.clone(), Bind::bound(&mut st.browser), &source)
                    .thumb_range(thumb_range)
                    .toolbar(true)
                    .tools_at_start(tools_at_start)
                    .search(search)
                    .reset_on_search_escape(true)
                    .select(select)
                    .select_groups(select_groups)
                    .columns(columns)
                    .reorder(PresetReorder::items_and_groups())
                    .selection(Bind::bound(&mut st.selection));
                if let Some(id) = document_id {
                    browser = browser.browser_id(id);
                }
                if let Some(version) = host_version {
                    browser = browser.host_version(version);
                }
                if let Some(options) = footer_options {
                    browser = browser.footer(options);
                }
                if let Some(zone) = drop_zone {
                    browser = browser.drop_zone(zone);
                }
                if let Some(key) = &reveal {
                    browser = browser.reveal(key.clone());
                }
                if let Some(tools) = tools.as_mut() {
                    browser = browser.tools(|ui: &mut Ui| tools(ui));
                }
                if let Some(band) = band.as_mut() {
                    browser = browser.band(|ui: &mut Ui| {
                        band(ui);
                        Vec::new()
                    });
                }
                if let Some(items) = &row_items {
                    browser = browser.row_menu(PresetRowMenu::Host).row_items(|key: &SwatchKey| items(key));
                }
                for make in &drops {
                    browser = browser.takes_drop(make());
                }
                for add in &payloads {
                    browser = add(browser);
                }
                browser.show(ui)
            };
            let mut used = None;
            let mut edits = Vec::new();
            let mut events = Vec::new();
            let mut menu = Vec::new();
            let activated_folder = (group_view == GroupView::Folders)
                .then(|| {
                    out.events.iter().find_map(|event| match event {
                        PresetEvent::Activate { key: SwatchKey::Group(name), .. } => Some(name.clone()),
                        _ => None,
                    })
                })
                .flatten();
            let deleting_groups: BTreeSet<_> = out
                .events
                .iter()
                .filter_map(|event| match event {
                    PresetEvent::Delete(key @ SwatchKey::Group(_)) if rows.in_view(key) => rows.group_of(key),
                    _ => None,
                })
                .collect();
            for event in out.events {
                let event = match event {
                    PresetEvent::Reorder(reorder) => PresetEvent::Reorder(reorder.map(|edit| rows.library_reorder(edit))),
                    event => event,
                };
                if !deleting_groups.is_empty()
                    && let PresetEvent::Delete(key @ SwatchKey::Swatch(_)) = &event
                    && rows.group_of(key).is_some_and(|group| deleting_groups.contains(&group))
                {
                    continue;
                }
                if let PresetEvent::Select { key: SwatchKey::Swatch(name), mods, .. } = &event
                    && let Some(at) = find_swatch(groups, name)
                    && let Some(entry) = groups.get(at.group).and_then(|g| g.entries.get(at.index))
                {
                    used = Some((at, entry.color().map(|color| color.to_srgb(cmyk)), mods.alt || mods.cmd || mods.ctrl));
                }
                if let PresetEvent::Menu { target, command, .. } = &event {
                    menu.push((target.clone(), command.clone()));
                }
                let folder_pick = group_view == GroupView::Folders
                    && matches!(&event, PresetEvent::Select { key: SwatchKey::Group(name), .. } if activated_folder.as_ref() != Some(name));
                let forwarded = (folder_pick
                    || matches!(
                        event,
                        PresetEvent::Activate { .. }
                            | PresetEvent::Menu { .. }
                            | PresetEvent::DropAt { .. }
                            | PresetEvent::Dropped { .. }
                            | PresetEvent::Reorder { .. }
                    ))
                .then(|| event.clone());
                // A displayed label can differ from the stored name. An attempt to keep the stored name is not
                // invalid; keep only genuinely changed names for diagnostics when translating them into edits fails.
                let attempted_rename = (report_invalid_renames
                    && matches!(&event, PresetEvent::Rename { key: key @ (SwatchKey::Group(name) | SwatchKey::Swatch(name)), text, .. }
                        if rows.has(key) && name.as_str() != text.trim()))
                .then(|| event.clone());
                let resolved = event_edits(&rows, &mut st, event, foreground, &words, bulk_reorder_at);
                if resolved.is_empty() {
                    events.extend(attempted_rename);
                }
                edits.extend(resolved);
                events.extend(forwarded);
            }
            Some(Settled { before_state, st, used, edits, events, menu })
        });
        // Once per pass, after the real run: the rename request and the edited state are stored, the edits reported.
        let (used, edits, events, menu) = shown
            .settle(|cx, settled| {
                let Settled { before_state, mut st, used, edits, events, menu } = settled.take()?;
                if let Some(key) = st.rename.take() {
                    PresetBrowser::request_rename(&ctx, browser_id, &key);
                }
                if st != before_state {
                    held_state.write(cx, &before_state, st, words.title.as_str());
                }
                Some((used, edits, events, menu))
            })
            .flatten()
            .unwrap_or_default();
        SwatchesPanelOutput { response: shown.output, used, edits, events, menu }
    }

    /// Carries out the host's answer to a file request of the panel menu: Import and Replace read the file into an
    /// `Import` edit for the host (which makes names unique), a finished export reports the notes it kept, and a
    /// failure says why. Returns the edit, the report and the status message the host shows, if any.
    pub fn apply_file(
        state: &mut SwatchesState,
        event: &PresetFileEvent,
        words: &SwatchesWords,
        presets: &PresetWords,
        format: &Format,
    ) -> SwatchesFileOutput {
        let mut output = SwatchesFileOutput { edit: None, report: None, status: None };
        match event {
            PresetFileEvent::Loaded { file_name, bytes, replace, .. } => match crate::palette::read_swatches(bytes, file_name) {
                Ok((groups, report)) => {
                    output.edit = Some(SwatchEdit::Import { groups, replace: *replace });
                    output.status = Self::notes_status(&report, false, words, format);
                    output.report = Some(report);
                }
                Err(error) => {
                    output.status = Some(StatusMessage::new(words.import_failed.fill(&[("reason", &error.to_string())])).tone(Tone::Bad));
                }
            },
            PresetFileEvent::Saved { .. } => {
                if let Some(report) = state.export_notes.take() {
                    output.status = Self::notes_status(&report, true, words, format);
                    output.report = Some(report);
                }
            }
            PresetFileEvent::Failed { .. } => {
                state.export_notes = None;
                output.status = Some(StatusMessage::new(event.status(presets)).tone(Tone::Bad));
            }
            _ => {}
        }
        output
    }

    /// The notes of a swatch file read or written as sentences; counts follow the locale's plural rules. `writing`
    /// tells an export's notes from an import's, which word a colour-book colour differently.
    pub fn note_lines(report: &SwatchReport, writing: bool, words: &SwatchesWords, format: &Format) -> Vec<String> {
        let count = |row: &Count, n: usize| row.text(n as u64, &format.integer(n as u64));
        report
            .notes
            .iter()
            .map(|note| match *note {
                SwatchNote::BookColors(n) if writing => count(&words.book_left_out, n),
                SwatchNote::BookColors(n) => count(&words.book_read, n),
                SwatchNote::Skipped(n) => count(&words.skipped, n),
                SwatchNote::GroupsFlattened => words.groups_flattened.as_str().to_owned(),
                SwatchNote::ConvertedToRgb(n) => count(&words.converted, n),
                SwatchNote::KindsDropped(n) => count(&words.kinds_dropped, n),
                SwatchNote::Truncated(n) => count(&words.truncated, n),
                SwatchNote::NamesCut(n) => count(&words.names_cut, n),
                SwatchNote::TransparentKept(n) => count(&words.transparent_kept, n),
                SwatchNote::PaintsSkipped(n) => count(&words.paints_skipped, n),
            })
            .collect()
    }

    /// The status message for the notes of an import (or, with `writing`, an export): the title and the notes in one line, as
    /// a warning; `None` when there is nothing to say.
    fn notes_status(report: &SwatchReport, writing: bool, words: &SwatchesWords, format: &Format) -> Option<StatusMessage> {
        let lines = Self::note_lines(report, writing, words, format);
        if lines.is_empty() {
            return None;
        }
        let title = if writing { &words.notice_export } else { &words.notice_import };
        Some(StatusMessage::new(format!("{}: {}", title.as_str(), lines.join(" "))).tone(Tone::Warn))
    }
}
