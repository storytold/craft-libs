//! The row trials: rows with focusable children, cell selection in a sheet, rows of measured heights and a lead that
//! leaves the source.

use super::kit::{Count, Dismissed, List, Marked, ROW_H, RowOut, Words};
use crate::body::kept_axis::sideways;
use craft_behavior::{
    CancelReason, CanvasTransform, CellAt, CellRange, CellSelection, CellSpace, ColumnKey, DisplayOrder, EditEvent, EditEvents, GestureId,
    ItemSource, LineIndex, Mixed, PartKey, PressPhase, ScrollPos, Selection, SelectionModel as _, Sense, SheetLayout, SizeHint, SpanLayout, keyed,
};
use craft_keymap::Mods;
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, EditResponse, Focus as _,
    MeasureCx, Overlay, OverlayUi, Overlays as _, PartsCx, Pointer as _, Props as _, Role, Scroll, SelectMode, SettledLead, Show as _,
    ShowCollection as _, ShowContainer as _, cancel_rename, commit_rename, request_rename, reset_scroll, scroll_position,
};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::style::{Flags, StyleCx};
use craft_ui::testing::contract::take_reveal;
use craft_ui::testing::focus::{AccessActionKind, access_request_on, is_focused};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, Target, input, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Id, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Places that differ by less are the same place: the rounding of the layout.
const SAME: f32 = 0.5;

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(300.0, 200.0);
const CELL_W: f32 = 50.0;
const TALL: f32 = 3.0;
const CHILD_A: PartKey = PartKey::new("a");
const CHILD_B: PartKey = PartKey::new("b");

/// What the trials' rows and collections saw.
#[derive(Default)]
struct Log {
    /// The row and part that held focus in the last pass that had one.
    focus: RefCell<Vec<(usize, &'static str)>>,
    rects: RefCell<Vec<(usize, Rect)>>,
    /// The component id of each row that ran.
    rows: RefCell<HashMap<usize, Id>>,
    events: RefCell<Vec<CollectionEvent<usize, Dismissed>>>,
    id: Cell<Option<Id>>,
    part_phases: RefCell<Vec<PressPhase>>,
    selected_cells: RefCell<Vec<CellAt<usize>>>,
}

impl Log {
    fn new() -> &'static Log {
        Box::leak(Box::default())
    }

    fn rect(&self, key: usize) -> Rect {
        self.rects.borrow().iter().rev().find(|(row, _)| *row == key).map(|(_, rect)| *rect).expect("the row ran")
    }

    fn leads(&self) -> Vec<usize> {
        self.events.borrow().iter().filter_map(|event| if let CollectionEvent::LeadMoved { key, .. } = event { Some(*key) } else { None }).collect()
    }

    fn take(&self, out: CollectionResponse<usize, Dismissed>) {
        self.id.set(Some(out.response.id));
        self.events.borrow_mut().extend(out.events);
    }

    fn id(&self) -> Id {
        self.id.get().expect("the list ran")
    }
}

/// A row that records its rect and focus, with two focusable parts when it has children and a tall measure for
/// the key 1 of an auto-height list.
#[derive(craft_ui::contract::Component)]
struct ProbeRow {
    #[common]
    common: Common,
    key: usize,
    children: bool,
    tall: bool,
    drag_part: bool,
    cells: Vec<Rect>,
    log: &'static Log,
}

impl ProbeRow {
    fn new(key: usize, log: &'static Log) -> Self {
        ProbeRow { common: Common::new(), key, children: false, tall: false, drag_part: false, cells: Vec::new(), log }
    }

    fn children(mut self) -> Self {
        self.children = true;
        self
    }

    fn tall_when(mut self, tall: bool) -> Self {
        self.tall = tall;
        self
    }

    fn drag_part(mut self) -> Self {
        self.drag_part = true;
        self
    }
}

impl Component for ProbeRow {
    const ROLE: Role = Role::LIST_ITEM;
    type Style = PlainStyle;
    type Output = RowOut;

    fn style(_: &StyleCx<'_>, _: ProbeRowStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(10.0, if self.tall { ROW_H * TALL } else { ROW_H })
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        for (column, rect) in self.cells.iter().enumerate() {
            cx.part(PartKey::CELL.at(column as u64), *rect);
        }
        if self.drag_part {
            cx.part(CHILD_A, rect).sense(Sense::CLICK | Sense::DRAG).focusable();
        }
        if self.children {
            let half = Vec2::new(rect.width() / 2.0, rect.height());
            cx.part(CHILD_A, Rect::from_min_size(rect.min, half)).sense(Sense::CLICK).focusable();
            cx.part(CHILD_B, Rect::from_min_size(rect.min + Vec2::new(half.x, 0.0), half)).sense(Sense::CLICK).focusable();
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        for column in 0..self.cells.len() {
            if cx.part_state(PartKey::CELL.at(column as u64)).flags.contains(Flags::SELECTED) {
                self.log.selected_cells.borrow_mut().push(CellAt::new(self.key, column as u32));
            }
        }
        if self.drag_part {
            self.log.part_phases.borrow_mut().push(cx.part(CHILD_A).press.phase);
        }
        self.log.rects.borrow_mut().push((self.key, cx.rect));
        self.log.rows.borrow_mut().insert(self.key, cx.response.id);
        if cx.is_focused() {
            self.log.focus.borrow_mut().push((self.key, cx.active_part().map_or("row", |part| part.key.name())));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOut {
        RowOut { response: cx.response.clone(), event: None }
    }
}

#[trial]
fn a_collection_part_keeps_its_drag_outside_the_row() {
    let (log, source) = (Log::new(), Count(2));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("drag-part-list");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log).drag_part()));
        });
    };
    frames.idle(3, &mut show);
    let start = log.rect(0).center();
    let outside = start + Vec2::new(0.0, ROW_H * 2.5);
    frames.frame(vec![pointer::moved(start)], &mut show);
    frames.frame(vec![pointer::press(start)], &mut show);
    frames.frame(vec![pointer::moved(outside)], &mut show);
    let further = outside + Vec2::new(0.0, 10.0);
    log.part_phases.borrow_mut().clear();
    frames.frame(vec![pointer::moved(further)], &mut show);
    assert!(
        log.part_phases.borrow().iter().any(|phase| matches!(phase, PressPhase::Drag { pos, .. } if *pos == further)),
        "the original part receives the drag outside its row"
    );
    log.part_phases.borrow_mut().clear();
    frames.frame(vec![pointer::release(further)], &mut show);
    assert!(
        log.part_phases.borrow().iter().any(|phase| matches!(phase, PressPhase::Release { pos, .. } if *pos == further)),
        "the original part receives the release outside its row"
    );
}

/// A row's part opener answers in the pass the row first shows, at the part's place: a view that hangs a menu from it
/// is complete in that pass, so its replay in the next frame shows the menu's opener too.
#[trial]
fn a_part_opener_answers_in_the_first_pass() {
    let (log, source) = (Log::new(), Count(2));
    let answers = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    frames.idle(1, |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut openers = Vec::new();
            let list = Probe::new(SelectMode::Single).id_salt("opener-list");
            let out = list.show_items(ui, &source, &mut |key, item| {
                if *key == 0 {
                    openers.push(item.part_opener(CHILD_A));
                }
                ProbeRow::new(*key, log).children()
            });
            answers.borrow_mut().push(openers.last().and_then(|opener| out.opener(*opener)).map(|response| response.rect));
            log.take(out);
        });
    });
    let first = answers.borrow().first().copied().flatten().expect("the opener answers in the first pass");
    assert!(log.rect(0).expand(SAME).contains_rect(first), "the opener lies on its row: {first:?} in {:?}", log.rect(0));
}

/// What the stub rename editor reports for a typed Enter: the key, the text typed, the modifiers held with it, and how
/// often the editor was shown.
struct Typing {
    enter: Cell<bool>,
    text: Cell<Option<String>>,
    mods: Cell<Mods>,
    shown: Cell<usize>,
}

impl Typing {
    fn new() -> Self {
        Typing { enter: Cell::new(false), text: Cell::new(None), mods: Cell::new(Mods::NONE), shown: Cell::new(0) }
    }

    /// The next pass sees one Enter with `text` typed (none: the proposed draft), with Shift held when `shift`.
    fn press(&self, text: Option<&str>, shift: bool) {
        self.text.set(text.map(str::to_owned));
        self.mods.set(if shift { Mods::SHIFT } else { Mods::NONE });
        self.enter.set(true);
    }
}

/// A list of `ProbeRow`s over `SpanLayout`, rows of the control height or of the heights they measure.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
struct Probe<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    selection: Option<Bind<'a, CellSelection<usize>>>,
    scroll: Option<Bind<'a, ScrollPos>>,
    auto: bool,
    /// The rename draft every row proposes, and whether the rename field reports Enter.
    rename: Option<(&'a str, &'a Cell<bool>)>,
    /// The typed Enter the rename field reports, one per `Typing::press`.
    typing: Option<&'a Typing>,
    rename_conflict: Option<&'a Cell<bool>>,
    section_rename: bool,
    room_rows: bool,
    /// When given, the rename field is a `Suggesting`; once set, it opens its popup and stops asking for the focus.
    suggests: Option<&'a Cell<bool>>,
    /// The row the app asks the list to show (`Collection::reveal`).
    reveal: Option<usize>,
    reveal_column: Option<usize>,
    column_total: usize,
}

impl<'a> Probe<'a> {
    fn new(select: SelectMode) -> Self {
        Probe {
            common: Common::new(),
            props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill),
            items: CollectionProps::new().select(select),
            selection: None,
            scroll: None,
            auto: false,
            rename: None,
            typing: None,
            rename_conflict: None,
            section_rename: false,
            room_rows: false,
            suggests: None,
            reveal: None,
            reveal_column: None,
            column_total: 0,
        }
    }

    /// Rows rename with `draft` proposed; the field reports Enter while `enter` is set.
    fn renaming(mut self, draft: &'a str, enter: &'a Cell<bool>) -> Self {
        self.items = self.items.rename(true);
        self.rename = Some((draft, enter));
        self
    }

    /// Rows rename with `draft` proposed; the field reports the Enters `typing` is given, each once.
    fn typing(mut self, draft: &'a str, typing: &'a Typing) -> Self {
        self = self.renaming(draft, &typing.enter);
        self.typing = Some(typing);
        self
    }

    fn rename_conflict(mut self, conflict: &'a Cell<bool>) -> Self {
        self.rename_conflict = Some(conflict);
        self
    }

    fn auto(mut self) -> Self {
        self.auto = true;
        self
    }

    fn scrolled(mut self, scroll: Bind<'a, ScrollPos>) -> Self {
        self.scroll = Some(scroll);
        self
    }

    /// The host's current items, in the host's order.
    fn current_keys(mut self, keys: Vec<usize>) -> Self {
        self.items = self.items.current_keys(keys);
        self
    }
}

impl Component for Probe<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: ProbeStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn scroll(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        self.scroll.as_mut().map(Bind::reborrow)
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for Probe<'_> {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = CellSelection<usize>;
    type Item<'r> = ProbeRow;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, CellSelection<usize>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        let layout = if self.auto { SpanLayout::sized(source, width, ROW_H) } else { SpanLayout::new(source, width, ROW_H) };
        layout.columns(COLUMNS[..self.column_total].iter().map(|key| (ColumnKey::new(key), CELL_W)).collect())
    }

    fn item_layout_in_room(
        &self,
        _: Option<SpanLayout>,
        source: &dyn ItemSource<usize>,
        room: Vec2,
        _: Option<Vec2>,
        cx: &StyleCx<'_>,
    ) -> SpanLayout {
        if self.room_rows { SpanLayout::new(source, room.x, room.y / source.len().max(1) as f32) } else { self.item_layout(source, room.x, cx) }
    }

    fn reveal(&self) -> Option<&usize> {
        self.reveal.as_ref()
    }

    fn reveal_column(&self) -> Option<usize> {
        self.reveal_column
    }

    fn can_rename_section(&self, _: &usize) -> bool {
        self.section_rename
    }

    fn rename_draft(&self, _: &usize) -> Option<String> {
        self.rename.map(|(draft, _)| draft.to_owned())
    }

    fn rename_problem(&self, _: &usize, name: &str) -> Option<craft_ui::runtime::env::Label> {
        (name == "taken" && self.rename_conflict.is_some_and(Cell::get)).then(|| "Name Taken".into())
    }

    fn rename_editor(&mut self, ui: &mut Ui, _: Bind<'_, String>, label: Rect, _: &str) -> Option<EditResponse<String>> {
        let (draft, enter) = self.rename?;
        let mut events = EditEvents::new();
        let (submitted, mods) = match self.typing {
            Some(typing) => {
                typing.shown.set(typing.shown.get() + 1);
                let pressed = enter.replace(false);
                if pressed && let Some(text) = typing.text.take() {
                    events.push(EditEvent::commit(GestureId::new(0), Mixed::Same(draft.to_owned()), text));
                }
                (pressed, typing.mods.get())
            }
            None => (enter.get(), Mods::NONE),
        };
        let suggesting = self.suggests.map(Cell::get);
        let response = match suggesting {
            Some(open) => ui.scope_builder(egui::UiBuilder::new().max_rect(label), |ui| Suggesting { common: Common::new(), open }.show(ui)).inner,
            None => ui.allocate_rect(label, egui::Sense::hover()),
        };
        let mut editor = EditResponse::lifted(response, events, None);
        // The probe field is no focus stop, so it asks for the focus a real text field keeps: a field that holds the focus
        // and then loses it ends the rename.
        if suggesting != Some(true) {
            request(ui.ctx(), FocusTarget::Id(editor.response.id));
        }
        editor.submitted = submitted;
        editor.submit_mods = mods;
        Some(editor)
    }
}

/// A rename field with a popup of its own that is not its edit menu, as a field with suggestions has.
#[derive(craft_ui::contract::Component)]
#[component(overlay)]
struct Suggesting {
    #[common]
    common: Common,
    open: bool,
}

impl Component for Suggesting {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: SuggestingStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(40.0, 20.0))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("suggestions");
        if self.open && !popup.is_open(cx) {
            popup.open(cx);
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        ui.show(cx.popup("suggestions"), Overlay::menu(), |ui, _| {
            ui.label("Suggestion");
        });
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A sheet of `CELL_W` columns over `SheetLayout`, with the first column frozen.
#[derive(craft_ui::contract::Component)]
#[component(collection)]
struct Sheet<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    selection: Option<Bind<'a, CellSelection<usize>>>,
    scroll: Option<Bind<'a, ScrollPos>>,
    frozen_rows: u32,
    /// How many of `COLUMNS` the sheet has.
    column_total: usize,
    merges: &'a [CellRange<u32>],
    /// The cells that the sheet lets the user select.
    unlocked: &'a dyn Fn(CellAt<u32>) -> bool,
    /// The position of a row that the sheet hides.
    hidden_row: Option<u32>,
    /// A focusable part in the rows' space, from the sheet's top left corner.
    note: Option<Rect>,
    /// Where the pointer of a drag of the sheet's own is.
    drag_at: Option<Pos2>,
}

/// The part of `Sheet::note`.
const NOTE: PartKey = PartKey::new("note");

const COLUMNS: [&str; 6] = ["a", "b", "c", "d", "e", "f"];

impl<'a> Sheet<'a> {
    fn new() -> Self {
        Sheet {
            common: Common::new(),
            props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill),
            items: CollectionProps::new().select(SelectMode::Cells),
            selection: None,
            scroll: None,
            frozen_rows: 0,
            column_total: COLUMNS.len(),
            merges: &[],
            unlocked: &|_| true,
            hidden_row: None,
            note: None,
            drag_at: None,
        }
    }

    fn selection(mut self, selection: Bind<'a, CellSelection<usize>>) -> Self {
        self.selection = Some(selection);
        self
    }

    /// The first `count` rows stay in view while the others scroll by `scroll`.
    fn frozen_rows(mut self, count: u32, scroll: Bind<'a, ScrollPos>) -> Self {
        self.frozen_rows = count;
        self.scroll = Some(scroll);
        self
    }

    /// The sheet has only the first `count` of `COLUMNS`.
    fn column_total(mut self, count: usize) -> Self {
        self.column_total = count;
        self
    }

    /// The merged cells, by position.
    fn merges(mut self, merges: &'a [CellRange<u32>]) -> Self {
        self.merges = merges;
        self
    }
}

impl Component for Sheet<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: SheetStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if let Some(note) = self.note {
            cx.in_body(NOTE, note.translate(rect.min.to_vec2())).sense(Sense::CLICK).focusable();
        }
    }

    fn scroll(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        self.scroll.as_mut().map(Bind::reborrow)
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for Sheet<'_> {
    type Key = usize;
    type ItemLayout = SheetLayout;
    type Selection = CellSelection<usize>;
    type Item<'r> = ProbeRow;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, CellSelection<usize>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, _: f32, _: &StyleCx<'_>) -> SheetLayout {
        if let Some(row) = self.hidden_row {
            let rows = LineIndex::new(&BTreeMap::from([(row, 0.0)]), ROW_H, source.len() as u32);
            return SheetLayout::lines(rows, LineIndex::uniform(CELL_W, self.column_total as u32));
        }
        let columns = COLUMNS[..self.column_total].iter().map(|key| (ColumnKey::new(key), CELL_W)).collect();
        SheetLayout::new(source, ROW_H, columns).frozen(1).frozen_rows(self.frozen_rows)
    }

    fn cell_space<'s>(&'s self, space: CellSpace<'s, usize>) -> CellSpace<'s, usize> {
        space.merges(self.merges).selectable(self.unlocked)
    }

    fn drag_scroll_pointer(&self, _: &Cx<'_, Self>) -> Option<Pos2> {
        self.drag_at
    }
}

/// A section row scrolled under two frozen rows is not painted there, and the bounds the platform gets for its heading
/// stay below the frozen rows' band, as an ordinary scrolled row's do.
#[trial]
fn a_section_row_scrolled_under_frozen_rows_has_no_bounds_over_them() {
    let log = Log::new();
    let mut words = Words::flat(&["Row"; 40]);
    words.words[4] = "Group";
    words.sections.push(4);
    let scroll = Cell::new(ScrollPos { x: 0.0, y: f64::from(2.5 * ROW_H) });
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = scroll.get();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let sheet = Sheet::new().frozen_rows(2, Bind::bound(&mut held)).id_salt("frozen");
            log.take(sheet.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
        scroll.set(held);
    };
    frames.idle(3, &mut show);
    let band = log.rect(1).max.y;
    let next = log.rect(5);
    assert!(next.min.y < band + ROW_H, "the trial scrolls the section row into the frozen rows' band: band ends at {band}, next row {next:?}");
    let tree = frames.platform_tree();
    let heading =
        tree.with_role(Role::HEADING).into_iter().find(|key| tree.name_of(*key) == Some("Group")).unwrap_or_else(|| panic!("the section's heading"));
    let bounds = tree.bounds_of(heading).unwrap_or_else(|| panic!("the platform gets the bounds of the heading's shown part"));
    assert!(bounds.min.y >= band - SAME, "the section heading's bounds {bounds:?} stay below the frozen rows' band, which ends at {band}");
}

/// A scroll body that gets shorter around a focused sheet scrolls to the sheet's lead row, and stays where it is when
/// the lead row lies behind the frozen rows, also in a sheet shown through a zoom. Regression: a lead row behind the
/// frozen rows counted as shown.
#[trial]
fn a_shorter_body_does_not_scroll_to_a_lead_row_behind_the_frozen_rows() {
    const LEAD: usize = 2;
    const ABOVE: f32 = 100.0;
    for zoom in [None, Some(0.5)] {
        for (scrolled, behind) in [(0.0, false), (1.0, true)] {
            let what = format!("zoom {zoom:?}, scrolled {scrolled} rows");
            let (owner, sheet_id) = (Id::unique("body around a sheet"), Id::unique("focused sheet"));
            let log = Log::new();
            let words = Words::flat(&["Row"; 40]);
            let height = Cell::new(ABOVE + VIEW.y + 20.0);
            let mut frames = Frames::new();
            let mut show = |ui: &mut Ui| {
                // Wider than the sheet, so the body's scroll bar covers none of it.
                in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(VIEW.x + 60.0, height.get())), |ui| {
                    let props = ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill).scroll(Scroll::vertical());
                    Slab::new(props).id(owner).show(ui, |ui, _| {
                        Block::new(Vec2::new(100.0, ABOVE)).show(ui);
                        let mut held = ScrollPos { x: 0.0, y: f64::from(scrolled * ROW_H) };
                        let at = Rect::from_min_size(ui.cursor().min, VIEW);
                        in_region(ui, at, |ui| {
                            let mut sheet = Sheet::new().frozen_rows(2, Bind::bound(&mut held)).id(sheet_id);
                            // A sheet with a row count of its own scrolls its rows itself in a scrolling body.
                            sheet.items = sheet.items.keyboard_lead(Some(LEAD)).max_rows(10);
                            if let Some(zoom) = zoom {
                                sheet.props = sheet.props.transform(CanvasTransform::new(zoom, Vec2::ZERO));
                            }
                            log.take(sheet.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
                        });
                        Block::new(Vec2::new(100.0, VIEW.y + 400.0)).show(ui);
                    });
                });
            };
            frames.idle(3, &mut show);
            request(&frames.ctx, FocusTarget::Id(sheet_id));
            frames.idle(3, &mut show);
            assert!(is_focused(&frames.ctx, sheet_id), "{what}: the sheet has the focus");
            assert_eq!(scroll_position(&frames.ctx, owner).y, 0.0, "{what}: the sheet is in view");
            height.set(ABOVE - 40.0);
            frames.idle(10, &mut show);
            let offset = scroll_position(&frames.ctx, owner).y;
            assert_eq!(offset == 0.0, behind, "{what}: the body scrolls only to a lead row that shows: {offset}");
        }
    }
}

/// A scroll body that gets shorter around a zoomed sheet scrolls to the focused part of the rows' space where the zoom
/// shows it, also when the body cut the sheet below the part off before, and stays where it is for a part the sheet's
/// rows view cuts off.
#[trial]
fn a_shorter_body_scrolls_to_a_zoomed_part_where_it_shows() {
    const ABOVE: f32 = 100.0;
    const ZOOM: f32 = 0.5;
    const SHORT: f32 = ABOVE - 40.0;
    const WHOLE: f32 = ABOVE + VIEW.y + 20.0;
    const PART: f32 = 150.0;
    for (top, shows, tall) in [(PART, true, WHOLE), (PART, true, ABOVE + (PART + 40.0) * ZOOM), (VIEW.y / ZOOM + 40.0, false, WHOLE)] {
        let (owner, sheet_id) = (Id::unique("body around a zoomed sheet"), Id::unique("zoomed sheet"));
        let log = Log::new();
        let words = Words::flat(&["Row"; 40]);
        let height = Cell::new(tall);
        let sheet_top = Cell::new(0.0);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            // Wider than the sheet, so the body's scroll bar covers none of it.
            in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(VIEW.x + 60.0, height.get())), |ui| {
                let props = ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill).scroll(Scroll::vertical());
                Slab::new(props).id(owner).show(ui, |ui, _| {
                    Block::new(Vec2::new(100.0, ABOVE)).show(ui);
                    let at = Rect::from_min_size(ui.cursor().min, VIEW);
                    sheet_top.set(at.min.y);
                    in_region(ui, at, |ui| {
                        let mut sheet = Sheet::new().id(sheet_id);
                        sheet.items = sheet.items.max_rows(10);
                        sheet.props = sheet.props.transform(CanvasTransform::new(ZOOM, Vec2::ZERO));
                        sheet.note = Some(Rect::from_min_size(Pos2::new(10.0, top), Vec2::new(40.0, 20.0)));
                        log.take(sheet.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
                    });
                    Block::new(Vec2::new(100.0, VIEW.y + 400.0)).show(ui);
                });
            });
        };
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Part(sheet_id, NOTE.into()));
        frames.idle(3, &mut show);
        assert!(is_focused(&frames.ctx, sheet_id), "part at {top}: the sheet has the focus");
        assert_eq!(scroll_position(&frames.ctx, owner).y, 0.0, "part at {top}: the part is in view, or the sheet cuts it off");
        let end = sheet_top.get() - ORIGIN.y + (top + 20.0) * ZOOM;
        height.set(SHORT);
        frames.idle(10, &mut show);
        let offset = scroll_position(&frames.ctx, owner).y;
        let expected = if shows { f64::from(end - SHORT) } else { 0.0 };
        assert!((offset - expected).abs() <= 1.0, "part at {top} in a body {tall} high: it scrolls {offset}, not {expected}");
    }
}

/// How a row of a list is asked for in `a_row_of_a_capped_list_shows_in_the_body_around_too`.
#[derive(Clone, Copy, Debug)]
enum RowAsk {
    /// End, on the focused list.
    Key,
    /// `Collection::reveal`.
    App,
}

/// A capped list that scrolls its own rows in a scroll body: a key move to a row, or the app's request to show one,
/// scrolls the rows to it and then the body around, which cut the list off before. Regression: only the rows scrolled.
#[trial]
fn a_row_of_a_capped_list_shows_in_the_body_around_too() {
    const LAST: usize = 29;
    for ask in [RowAsk::Key, RowAsk::App] {
        let (log, source) = (Log::new(), Count(LAST + 1));
        let body = Id::unique("body around a capped list");
        let reveal = Cell::new(None);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(body).show(ui, |ui, _| {
                    Block::new(Vec2::new(100.0, VIEW.y - 1.5 * ROW_H)).show(ui);
                    let mut list = Probe::new(SelectMode::Single).id_salt("list");
                    list.items = list.items.max_rows(5);
                    list.reveal = reveal.get();
                    log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
                });
            });
        };
        frames.idle(3, &mut show);
        match ask {
            RowAsk::Key => {
                focus_list(&mut frames, log, &mut show);
                assert_eq!(scroll_position(&frames.ctx, body).y, 0.0, "the body shows the first row of the focused list");
                press(&mut frames, Key::End, Modifiers::NONE, &mut show);
            }
            RowAsk::App => {
                reveal.set(Some(LAST));
                frames.frame(vec![], &mut show);
                reveal.set(None);
            }
        }
        frames.idle(3, &mut show);
        let (row, view) = (log.rect(LAST), Rect::from_min_size(ORIGIN, VIEW));
        assert!(view.expand(SAME).y_range().contains(row.min.y) && row.max.y <= view.max.y + SAME, "{ask:?}: the body shows the row: {row:?}");
    }
}

/// Focus that arrives on a list out of view, by a request or by Tab, scrolls the body around the list to its lead row,
/// or to the start of a list with no lead, however long the list is. It does for a list that scrolls its own rows and
/// for one that leaves them to the body. Regression: the list took the reveal of its focus and asked for none.
#[trial]
fn focus_on_a_list_out_of_view_scrolls_the_body_around_to_it() {
    const ABOVE: f32 = VIEW.y + 100.0;
    for by_tab in [false, true] {
        for capped in [false, true] {
            for lead in [None, Some(3)] {
                let what = format!("by Tab {by_tab}, capped {capped}, lead {lead:?}");
                let (log, source) = (Log::new(), Count(30));
                let body = Id::unique("body around a list out of view");
                let mut frames = Frames::new();
                let mut show = |ui: &mut Ui| {
                    in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                        Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(body).show(ui, |ui, _| {
                            Block::new(Vec2::new(100.0, ABOVE)).show(ui);
                            let mut list = Probe::new(SelectMode::Single).id_salt("list");
                            list.items = list.items.keyboard_lead(lead);
                            if capped {
                                list.items = list.items.max_rows(15);
                            }
                            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
                        });
                    });
                };
                frames.idle(3, &mut show);
                assert_eq!(scroll_position(&frames.ctx, body).y, 0.0, "{what}: the list is out of view");
                if by_tab {
                    press(&mut frames, Key::Tab, Modifiers::NONE, &mut show);
                } else {
                    request(&frames.ctx, FocusTarget::Id(log.id()));
                }
                frames.idle(3, &mut show);
                assert!(is_focused(&frames.ctx, log.id()), "{what}: the list has the focus");
                let (row, view) = (log.rect(lead.unwrap_or(0)), Rect::from_min_size(ORIGIN, VIEW));
                assert!(row.min.y >= view.min.y - SAME && row.max.y <= view.max.y + SAME, "{what}: the body shows the row: {row:?}");
            }
        }
    }
}

/// Rows aligned to the end of a taller list start far below its top: the focus on the list shows the first of them, not
/// the empty room above them.
#[trial]
fn focus_on_a_list_aligned_to_its_end_shows_its_first_row() {
    use craft_ui::contract::ContentAlign;
    let (log, source) = (Log::new(), Count(2));
    let room = Rect::from_min_size(ORIGIN, Vec2::new(VIEW.x, 100.0));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, room, |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).show(ui, |ui, _| {
                let mut list = Probe::new(SelectMode::Single).id_salt("list");
                list.items = list.items.keyboard_lead(None::<usize>).min_rows(10).max_rows(10).content_align(ContentAlign::End);
                log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
            });
        });
    };
    frames.idle(3, &mut show);
    let before = log.rect(0);
    assert!(before.min.y > room.max.y, "the rows stand at the end of the list, below the room: {before:?}");
    request(&frames.ctx, FocusTarget::Id(log.id()));
    frames.idle(3, &mut show);
    assert!(is_focused(&frames.ctx, log.id()), "the list has the focus");
    let row = log.rect(0);
    assert!(row.min.y >= room.min.y - SAME && row.max.y <= room.max.y + SAME, "the body shows the first row: {row:?}");
}

/// A frozen first row stays at the top of rows aligned to the end of a taller sheet: the focus on the sheet does not
/// scroll the body around it away from that row.
#[trial]
fn focus_on_a_sheet_aligned_to_its_end_keeps_its_frozen_row_in_view() {
    use craft_ui::contract::ContentAlign;
    let (log, words) = (Log::new(), Words::flat(&["Row"; 2]));
    let (owner, sheet_id) = (Id::unique("body around an end-aligned sheet"), Id::unique("end-aligned sheet"));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        // Wider than the sheet, so the body's scroll bar covers none of it.
        in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(VIEW.x + 60.0, 2.0 * ROW_H)), |ui| {
            let props = ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill).scroll(Scroll::vertical());
            Slab::new(props).id(owner).show(ui, |ui, _| {
                let mut held = ScrollPos::default();
                let at = Rect::from_min_size(ui.cursor().min, VIEW);
                in_region(ui, at, |ui| {
                    let mut sheet = Sheet::new().frozen_rows(1, Bind::bound(&mut held)).id(sheet_id);
                    sheet.items = sheet.items.keyboard_lead(None::<usize>).min_rows(10).max_rows(10).content_align(ContentAlign::End);
                    log.take(sheet.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
                });
                Block::new(Vec2::new(100.0, VIEW.y)).show(ui);
            });
        });
    };
    frames.idle(3, &mut show);
    let (frozen, last) = (log.rect(0), log.rect(1));
    assert!(last.min.y > frozen.max.y + ROW_H, "the other row stands at the end, away from the frozen one: {frozen:?}, {last:?}");
    request(&frames.ctx, FocusTarget::Id(sheet_id));
    frames.idle(3, &mut show);
    assert!(is_focused(&frames.ctx, sheet_id), "the sheet has the focus");
    assert_eq!(scroll_position(&frames.ctx, owner).y, 0.0, "the frozen row is in view already");
}

/// A row that key moves reach from below shows wholly under the frozen rows, not behind them.
#[trial]
fn a_key_move_shows_the_row_below_the_frozen_rows() {
    let log = Log::new();
    let words = Words::flat(&["Row"; 40]);
    let scroll = Cell::new(ScrollPos::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = scroll.get();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let sheet = Sheet::new().frozen_rows(2, Bind::bound(&mut held)).id_salt("frozen");
            log.take(sheet.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
        scroll.set(held);
    };
    frames.idle(3, &mut show);
    focus_list(&mut frames, log, &mut show);
    for _ in 0..20 {
        press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    }
    let scrolled = scroll.get().y;
    assert!(scrolled > f64::from(4.0 * ROW_H), "the moves down scroll the rows: {scrolled}");
    let band = log.rect(1).max.y;
    for _ in 0..12 {
        press(&mut frames, Key::ArrowUp, Modifiers::NONE, &mut show);
        frames.idle(1, &mut show);
        let lead = *log.leads().last().expect("the moves report the lead");
        let row = log.rect(lead);
        assert!(row.min.y >= band - SAME, "row {lead} at {row:?} shows below the frozen rows, which end at {band}");
    }
    assert!(scroll.get().y < scrolled, "the moves up scroll the rows back");
}

/// The focus on a control in a row half behind the frozen rows scrolls the row out from behind them, also through a
/// zoom; on a control in a frozen row it scrolls nothing.
#[trial]
fn focus_in_a_row_shows_the_row_below_the_frozen_rows() {
    let start = f64::from(2.5 * ROW_H);
    for zoom in [None, Some(0.5)] {
        for (at, frozen) in [(4, false), (1, true)] {
            let what = format!("zoom {zoom:?}, row {at}");
            let log = Log::new();
            let words = Words::flat(&["Row"; 40]);
            let scroll = Cell::new(ScrollPos { x: 0.0, y: start });
            let mut frames = Frames::new();
            let mut show = |ui: &mut Ui| {
                let mut held = scroll.get();
                in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                    let mut sheet = Sheet::new().frozen_rows(2, Bind::bound(&mut held)).id_salt("frozen");
                    if let Some(zoom) = zoom {
                        sheet.props = sheet.props.transform(CanvasTransform::new(zoom, Vec2::ZERO));
                    }
                    log.take(sheet.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log).children()));
                });
                scroll.set(held);
            };
            frames.idle(3, &mut show);
            let band = log.rect(1).max.y;
            assert!(log.rect(4).min.y < band - SAME, "{what}: row 4 starts behind the frozen rows");
            let row = *log.rows.borrow().get(&at).expect("the row ran");
            request(&frames.ctx, FocusTarget::Part(row, CHILD_A.into()));
            frames.idle(3, &mut show);
            assert_eq!(log.focus.borrow().last(), Some(&(at, "a")), "{what}: the control has the focus");
            if frozen {
                assert_eq!(scroll.get().y, start, "{what}: a frozen row shows already");
            } else {
                let row = log.rect(at);
                assert!((row.min.y - band).abs() <= SAME, "{what}: the row at {row:?} starts where the frozen rows end, {band}");
            }
        }
    }
}

fn press(frames: &mut Frames, key: Key, mods: Modifiers, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![input::key_press(key, mods)], &mut *show);
    frames.frame(vec![craft_ui::testing::focus::key_release(key, mods)], &mut *show);
}

/// Section eligibility preserves its identity and selection exclusion; cancellation withdraws starts and ends a live editor.
#[trial]
fn section_renaming_is_opt_in_and_cancellation_allows_a_fresh_request() {
    let (log, typing) = (Log::new(), Typing::new());
    let mut words = Words::flat(&["Group", "Item"]);
    words.sections.push(0);
    let eligible = Cell::new(false);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut list = Probe::new(SelectMode::Multi).id_salt("sections").typing("Group", &typing);
            list.section_rename = eligible.get();
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    frames.idle(3, &mut show);
    request_rename(&frames.ctx, log.id(), &0usize);
    frames.idle(3, &mut show);
    assert_eq!(typing.shown.get(), 0, "sections do not rename without eligibility");
    eligible.set(true);
    request_rename(&frames.ctx, log.id(), &0usize);
    cancel_rename::<usize>(&frames.ctx, log.id());
    frames.idle(3, &mut show);
    assert_eq!(typing.shown.get(), 0, "cancellation also withdraws a pending start");
    request_rename(&frames.ctx, log.id(), &0usize);
    frames.idle(3, &mut show);
    let shown = typing.shown.get();
    assert!(shown > 0, "the eligible section has an editor");
    assert!(!log.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "renaming a section never selects it");
    cancel_rename::<usize>(&frames.ctx, log.id());
    frames.idle(3, &mut show);
    assert_eq!(typing.shown.get(), shown, "a cancelled editor stays closed");
    let reasons: Vec<_> = log
        .events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Cancel { reason, .. }) => Some(*reason),
            _ => None,
        })
        .collect();
    assert_eq!(reasons, [CancelReason::HostChanged], "host cancellation stays distinct from an Escape key");
    request_rename(&frames.ctx, log.id(), &0usize);
    frames.idle(3, &mut show);
    assert!(typing.shown.get() > shown, "a later request starts a fresh lifecycle");
    let begins: Vec<_> = log
        .events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Begin { id, .. }) => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(begins.len(), 2);
    assert_ne!(begins[0], begins[1], "the fresh editor owns its own gesture");
}

/// A disabled collection opens no rename asked for from outside, then or once it is enabled again, and disabling a
/// collection ends the rename it has open.
#[trial]
fn a_disabled_collection_neither_opens_nor_keeps_a_rename() {
    let (log, typing, enabled) = (Log::new(), Typing::new(), Cell::new(false));
    let words = Words::flat(&["a", "b", "c"]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list").typing("b", &typing).enabled(enabled.get());
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    let renames = || {
        let kind = |event: &CollectionEvent<usize, Dismissed>| match event {
            CollectionEvent::Rename(EditEvent::Begin { .. }) => Some(None),
            CollectionEvent::Rename(EditEvent::Cancel { reason, .. }) => Some(Some(*reason)),
            _ => None,
        };
        log.events.borrow().iter().filter_map(kind).collect::<Vec<_>>()
    };
    frames.idle(3, &mut show);
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    enabled.set(true);
    frames.idle(3, &mut show);
    assert!(renames().is_empty(), "the request to the disabled collection is dropped: {:?}", renames());
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    let shown = typing.shown.get();
    assert!(shown > 0, "premise: the enabled collection opens the rename");
    enabled.set(false);
    frames.idle(3, &mut show);
    assert_eq!(typing.shown.get(), shown, "the disabled collection shows no rename field");
    enabled.set(true);
    frames.idle(3, &mut show);
    assert_eq!(typing.shown.get(), shown, "the rename does not come back");
    assert_eq!(renames(), [None, Some(CancelReason::HostChanged)], "one rename began, and disabling ended it");
}

/// A collection that fits its rows to the room must receive height changes before deciding its extent and scroll range.
#[trial]
fn collection_layout_receives_the_current_room_before_scrolling() {
    let log = Log::new();
    let room = Cell::new(VIEW);
    let words = Words::flat(&["One", "Two", "Three"]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, room.get()), |ui| {
            let mut list = Probe::new(SelectMode::Single).id_salt("room");
            list.room_rows = true;
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    frames.idle(3, &mut show);
    let before = log.rect(0);
    room.set(Vec2::new(VIEW.x * 0.75, VIEW.y * 0.6));
    frames.idle(3, &mut show);
    let after = log.rect(0);
    assert!(after.height() < before.height() && after.width() < before.width(), "both current room dimensions reach the layout");
    let last = log.rect(words.words.len() - 1);
    assert!(Rect::from_min_size(ORIGIN, room.get()).expand(SAME).contains_rect(last), "the fitted last row stays in view");
    frames.frame(vec![pointer::moved(last.center()), pointer::wheel(-VIEW.y)], &mut show);
    frames.idle(2, &mut show);
    assert!((log.rect(0).top() - after.top()).abs() <= SAME, "fitting leaves no stale scrolling extent");
}

/// A key press and release with the focus record cleared first, so it holds only what the key's frames saw.
fn tap(frames: &mut Frames, log: &Log, key: Key, show: &mut impl FnMut(&mut Ui)) {
    log.focus.borrow_mut().clear();
    press(frames, key, Modifiers::NONE, show);
}

fn focus_list(frames: &mut Frames, log: &Log, show: &mut impl FnMut(&mut Ui)) {
    request(&frames.ctx, FocusTarget::Id(log.id()));
    frames.idle(2, &mut *show);
}

/// A focused sheet whose rows, columns, merged cells and selection a trial changes between passes.
struct SheetRig {
    frames: Frames,
    log: &'static Log,
    rows: Vec<usize>,
    columns: usize,
    merges: Vec<CellRange<u32>>,
    selection: CellSelection<usize>,
    /// Whether the host keeps the selection that the sheet reports.
    keeps: bool,
    /// The row the host binds the keyboard lead to.
    bound: Option<usize>,
    /// What the sheet reports when the row of its lead leaves.
    settled: SettledLead,
    view: Vec2,
    rtl: bool,
    /// Whether the scroll bar has a gutter of its own beside the cells.
    docked: bool,
    /// Let a secondary click pick cells and move the keyboard lead.
    secondary_picks: bool,
    /// The position of a hidden row. The sheet has no frozen column then.
    hidden_row: Option<u32>,
    /// Where the pointer of a drag of the sheet's own is.
    drag_at: Option<Pos2>,
    /// The cells that the last pass showed, each with its whole rect.
    shown: Vec<(CellAt<usize>, Rect)>,
    /// The part of the first shown row that no gutter cuts.
    clear: Rect,
}

impl SheetRig {
    fn new(rows: std::ops::Range<usize>, active: CellAt<usize>) -> Self {
        let frames = Frames::new();
        craft_ui::testing::windows::set_os(&frames.ctx, craft_host::target::Os::Linux);
        let (log, selection) = (Log::new(), CellSelection::cell(active));
        let mut rig = SheetRig {
            frames,
            log,
            rows: rows.collect(),
            columns: COLUMNS.len(),
            merges: Vec::new(),
            selection,
            keeps: true,
            bound: None,
            settled: SettledLead::Reported,
            view: VIEW,
            rtl: false,
            docked: false,
            secondary_picks: false,
            hidden_row: None,
            drag_at: None,
            shown: Vec::new(),
            clear: Rect::NOTHING,
        };
        rig.idle(3);
        request(&rig.frames.ctx, FocusTarget::Id(log.id()));
        rig.idle(2);
        rig
    }

    /// A sheet of 60 rows with `active` active whose view cuts off the fourth column and the tenth row, read from the
    /// right with `rtl`.
    fn cut_off(active: CellAt<usize>, rtl: bool) -> Self {
        let mut rig = SheetRig::new(0..60, active);
        let direction = if rtl { craft_i18n::Direction::Rtl } else { craft_i18n::Direction::Ltr };
        rig.frames.root(craft_ui::runtime::env::RootEnv::default().direction(direction));
        (rig.view, rig.rtl) = (Vec2::new(3.7 * CELL_W, 9.5 * ROW_H), rtl);
        rig.idle(2);
        rig
    }

    fn pass(&mut self, events: Vec<egui::Event>) {
        let SheetRig {
            frames,
            log,
            rows,
            columns,
            merges,
            selection,
            keeps,
            bound,
            settled,
            view,
            docked,
            secondary_picks,
            hidden_row,
            drag_at,
            shown,
            clear,
            ..
        } = self;
        let (log, source): (&'static Log, _) = (*log, keyed(rows, |row| *row));
        log.selected_cells.borrow_mut().clear();
        frames.frame(events, |ui| {
            shown.clear();
            let mut held = selection.clone();
            in_region(ui, Rect::from_min_size(ORIGIN, *view), |ui| {
                let mut sheet = Sheet::new().column_total(*columns).merges(merges.as_slice()).selection(Bind::bound(&mut held)).id_salt("sheet");
                sheet.items = sheet.items.settled_lead(*settled);
                (sheet.hidden_row, sheet.drag_at) = (*hidden_row, *drag_at);
                if bound.is_some() {
                    sheet.items = sheet.items.keyboard_lead(*bound);
                }
                if *docked {
                    sheet.items = sheet.items.docked_bar(true);
                }
                if *secondary_picks {
                    sheet.items = sheet.items.primary_picks(false).menu_moves_lead(true);
                }
                let out = sheet.show_items(ui, &source, &mut |key, item| {
                    let mut row = ProbeRow::new(*key, log);
                    row.cells = item.cells().iter().map(|(_, rect)| *rect).collect();
                    shown.extend(item.cells().iter().map(|(column, rect)| {
                        let named = |at: &u32| *column == ColumnKey::new(COLUMNS[*at as usize]) || *column == ColumnKey::index(*at);
                        (CellAt::new(*key, (0..COLUMNS.len() as u32).find(named).expect("a column of the sheet")), *rect)
                    }));
                    row
                });
                *clear = out.shown.first().map_or(Rect::NOTHING, |row| row.visible_rect);
                log.take(out);
            });
            if *keeps {
                *selection = held;
            }
        });
    }

    /// How far the last pass scrolled the cells beside the frozen column, across in the reading direction.
    fn scrolled(&self) -> Vec2 {
        let (cell, rect) = self.shown.iter().find(|(cell, _)| cell.column > 0).expect("a column beside the frozen one shows");
        let view = Rect::from_min_size(ORIGIN, self.view);
        let start = if self.rtl { view.right() - rect.right() } else { rect.left() - view.left() };
        Vec2::new(cell.column as f32 * CELL_W - start, cell.row as f32 * ROW_H - (rect.top() - view.top()))
    }

    /// A click at `at`, from the top of the view and across from where a row starts.
    fn click(&mut self, at: Vec2) {
        let at = ORIGIN + Vec2::new(if self.rtl { self.view.x - at.x } else { at.x }, at.y);
        for event in [pointer::moved(at), pointer::press(at), pointer::release(at)] {
            self.pass(vec![event]);
        }
        self.idle(1);
    }

    fn idle(&mut self, passes: usize) {
        for _ in 0..passes {
            self.pass(Vec::new());
        }
    }

    fn press(&mut self, key: Key, mods: Modifiers) {
        self.pass(vec![input::key_press(key, mods)]);
        self.pass(vec![craft_ui::testing::focus::key_release(key, mods)]);
    }

    /// The host selects `cell` alone.
    fn select(&mut self, cell: CellAt<usize>) {
        self.selection = CellSelection::cell(cell);
    }

    fn active(&self) -> CellAt<usize> {
        self.selection.active().copied().expect("a cell is active")
    }
}

/// 17.5: Forward enters a row's first child and moves on through them, Back returns to the row from the first,
/// Up, Down and Escape leave the children for the row, and the collection stays the one egui focus.
#[trial]
fn forward_enters_a_rows_children_and_arrows_and_escape_leave_them() {
    let (log, source) = (Log::new(), Count(4));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log).children()));
        });
    };
    frames.idle(3, &mut show);
    focus_list(&mut frames, log, &mut show);
    let last_focus = || log.focus.borrow().last().copied();

    tap(&mut frames, log, Key::ArrowDown, &mut show);
    assert_eq!(log.leads().last(), Some(&0));
    assert_eq!(last_focus(), None, "the lead row alone holds focus until Forward");
    tap(&mut frames, log, Key::ArrowRight, &mut show);
    assert_eq!(last_focus(), Some((0, "a")), "Forward enters the row's first child");
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), Some(log.id()), "the children are members of the collection's arena");
    tap(&mut frames, log, Key::ArrowRight, &mut show);
    assert_eq!(last_focus(), Some((0, "b")));
    tap(&mut frames, log, Key::ArrowLeft, &mut show);
    assert_eq!(last_focus(), Some((0, "a")));
    tap(&mut frames, log, Key::ArrowLeft, &mut show);
    assert_eq!(last_focus(), None, "Back from the first child returns to the row");
    assert_eq!(log.leads().last(), Some(&0));

    tap(&mut frames, log, Key::ArrowRight, &mut show);
    tap(&mut frames, log, Key::ArrowDown, &mut show);
    assert_eq!((last_focus(), log.leads().last().copied()), (None, Some(1)), "Down leaves the children and moves the lead");
    tap(&mut frames, log, Key::ArrowRight, &mut show);
    assert_eq!(last_focus(), Some((1, "a")));
    tap(&mut frames, log, Key::Escape, &mut show);
    assert_eq!((last_focus(), log.leads().last().copied()), (None, Some(1)), "Escape returns to the row and keeps the lead");
}

/// 17.7: the arrows move the lead cell, Shift extends the range from the anchor cell, and the selection reports
/// the rows and the columns, with the active cell at the anchor. The lead stays with the active cell while the range
/// extends, and a plain arrow then steps from the active cell (Excel), here against the sheet's first column.
#[trial]
fn shift_arrows_extend_a_cell_selection_in_a_sheet() {
    let (log, source) = (Log::new(), Count(5));
    let selection = RefCell::new(CellSelection::<usize>::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            log.take(Sheet::new().selection(Bind::bound(&mut held)).id_salt("sheet").show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
        });
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    focus_list(&mut frames, log, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::ArrowRight, Modifiers::SHIFT, &mut show);
    press(&mut frames, Key::ArrowRight, Modifiers::SHIFT, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::SHIFT, &mut show);
    let held = selection.borrow().clone();
    assert_eq!(held.ranges(), [CellRange::cells(CellAt::new(0, 0), CellAt::new(1, 2))], "the rows and columns between the anchor cell and the head");
    assert_eq!((held.lead(), held.lead_column()), (Some(&0), Some(0)), "the active cell stays at the anchor");
    press(&mut frames, Key::ArrowLeft, Modifiers::NONE, &mut show);
    let held = selection.borrow().clone();
    assert_eq!(
        (held.ranges(), held.lead(), held.lead_column()),
        ([CellRange::cells(CellAt::new(0, 0), CellAt::new(0, 0))].as_slice(), Some(&0), Some(0)),
        "a plain arrow after an extend steps from the active cell, and the lead stays with it"
    );
}

/// 17.7: the lead of a sheet goes with the active cell of the host's selection, so a page key goes on from that cell. A
/// lead that Ctrl+arrow moved alone stays where it went.
#[trial]
fn the_lead_of_a_sheet_goes_with_the_active_cell() {
    let mut rig = SheetRig::new(0..60, CellAt::new(1, 5));
    rig.press(Key::PageDown, Modifiers::NONE);
    let page = rig.active().row - 1;
    assert!(page > 1, "premise: a page has several rows");
    assert_eq!(rig.active().column, 5, "from the cell that was active at the first pass");
    rig.select(CellAt::new(3, 4));
    rig.press(Key::PageDown, Modifiers::NONE);
    assert_eq!(rig.active(), CellAt::new(3 + page, 4), "from the cell the host made active");
    rig.press(Key::ArrowDown, Modifiers::COMMAND);
    rig.idle(2);
    assert_eq!(rig.active(), CellAt::new(3 + page, 4), "premise: Ctrl+Down moved the lead alone");
    rig.press(Key::PageDown, Modifiers::NONE);
    assert_eq!(rig.active(), CellAt::new(4 + 2 * page, 4), "from the row the lead went to alone");

    rig.select(CellAt::new(3, 4));
    rig.keeps = false;
    rig.press(Key::ArrowDown, Modifiers::NONE);
    rig.keeps = true;
    rig.press(Key::PageDown, Modifiers::NONE);
    assert_eq!(rig.active(), CellAt::new(3 + page, 4), "from the cell that stayed active when the host kept its selection");

    let (all, active) = (rig.rows.clone(), CellAt::new(20, 2));
    for (before, row) in [(active, "left and came back"), (CellAt::new(0, 0), "came after the host had made the cell active")] {
        rig.select(before);
        rig.idle(1);
        rig.rows.retain(|row| *row != active.row);
        rig.idle(1);
        rig.select(active);
        rig.idle(1);
        rig.rows.clone_from(&all);
        rig.press(Key::PageDown, Modifiers::NONE);
        assert_eq!(rig.active(), CellAt::new(active.row + page, active.column), "from the active cell, whose row {row}");
    }
}

/// 17.7: the lead of a sheet that loses the lead's column goes to the last column, and to the first cell of a merged cell
/// that is there. It goes back when the column does. A lead that the host binds stays in its row.
#[trial]
fn the_lead_of_a_sheet_goes_to_the_last_column_left() {
    let merged = [CellRange::cells(CellAt::new(12, 1), CellAt::new(13, 2))];
    let cases = [
        ([].as_slice(), None, 3, CellAt::new(13, 2)),
        (merged.as_slice(), None, 3, CellAt::new(12, 1)),
        (merged.as_slice(), None, COLUMNS.len(), CellAt::new(13, 5)),
        (merged.as_slice(), Some(13), 3, CellAt::new(13, 2)),
        (merged.as_slice(), Some(13), COLUMNS.len(), CellAt::new(13, 5)),
    ];
    for (merges, bound, columns, lead) in cases {
        let mut rig = SheetRig::new(0..60, CellAt::new(0, 5));
        rig.press(Key::PageDown, Modifiers::NONE);
        let page = rig.active().row;
        rig.select(CellAt::new(13, 5));
        rig.bound = bound;
        rig.idle(1);
        (rig.columns, rig.merges) = (3, merges.to_vec());
        rig.idle(1);
        rig.columns = columns;
        rig.press(Key::PageDown, Modifiers::NONE);
        let what = format!("{} merged cells, a lead bound to {bound:?} and {columns} columns", merges.len());
        assert_eq!(rig.active(), CellAt::new(lead.row + page, lead.column), "{what}");
    }
}

/// 17.7: a selected cell whose column a sheet lost shows as selected in the last column, and in its own column when that
/// comes back. The host's selection stays as it is.
#[trial]
fn a_selected_cell_shows_in_the_last_column_left() {
    let mut rig = SheetRig::new(0..8, CellAt::new(1, 5));
    let stored = rig.selection.clone();
    for (columns, shown) in [(6, CellAt::new(1, 5)), (3, CellAt::new(1, 2)), (6, CellAt::new(1, 5))] {
        rig.columns = columns;
        rig.idle(2);
        let selected = rig.log.selected_cells.borrow();
        assert!(!selected.is_empty() && selected.iter().all(|cell| *cell == shown), "{selected:?} with {columns} columns");
        assert_eq!(rig.selection, stored, "with {columns} columns");
    }
    rig.columns = 3;
    rig.idle(2);
    let row = rig.log.rect(1);
    let shown = Pos2::new(row.left() + 2.5 * CELL_W, row.center().y);
    rig.frames.hold(Modifiers { ctrl: true, command: true, ..Modifiers::NONE });
    rig.pass(vec![pointer::moved(shown)]);
    rig.pass(vec![pointer::press(shown)]);
    rig.pass(vec![pointer::release(shown)]);
    rig.frames.hold(Modifiers::NONE);
    rig.idle(2);
    assert!(rig.log.selected_cells.borrow().is_empty(), "Ctrl+click takes out the cell shown as selected");
}

/// 17.7: after the row of the active cell left a sheet, an arrow starts at the lead's cell in the row now in its place.
/// At the edge of the sheet, where no step is left, it selects the lead's cell and scrolls to it.
#[trial]
fn an_arrow_goes_on_after_the_row_of_the_active_cell_left() {
    let cases = [
        (4, Modifiers::NONE, CellRange::cells(CellAt::new(6, 1), CellAt::new(6, 1))),
        (4, Modifiers::SHIFT, CellRange::cells(CellAt::new(5, 1), CellAt::new(6, 1))),
        (7, Modifiers::NONE, CellRange::cells(CellAt::new(6, 1), CellAt::new(6, 1))),
        (7, Modifiers::SHIFT, CellRange::cells(CellAt::new(6, 1), CellAt::new(6, 1))),
    ];
    for (left, mods, range) in cases {
        let mut rig = SheetRig::new(0..8, CellAt::new(left, 1));
        rig.rows.retain(|row| *row != left);
        rig.idle(2);
        assert_eq!(rig.active(), CellAt::new(left, 1), "premise: the selection is the host's");
        rig.press(Key::ArrowDown, mods);
        assert_eq!((rig.selection.ranges(), rig.active()), ([range.clone()].as_slice(), CellAt::new(range.first, 1)), "row {left} left, {mods:?}");
    }
    let mut rig = SheetRig::new(0..60, CellAt::new(59, 1));
    rig.rows.pop();
    rig.idle(2);
    assert_eq!(rig.scrolled(), Vec2::ZERO, "premise: the last row is below the view");
    rig.press(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.active(), CellAt::new(58, 1), "the last row that is left");
    assert!((rig.scrolled().y - (59.0 * ROW_H - rig.view.y)).abs() < SAME, "the view ends with the last row: {:?}", rig.scrolled());
    // Every row left, and the lead with them, before other rows came.
    let mut rig = SheetRig::new(0..8, CellAt::new(4, 1));
    rig.rows.clear();
    rig.idle(2);
    rig.rows = (10..18).collect();
    rig.press(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.active(), CellAt::new(10, 1), "the first row");
}

/// 17.7: an arrow scrolls a sheet sideways by what shows the active cell whole beside the frozen column, in both reading
/// directions. A cell that shows whole scrolls nothing, and neither does a frozen one.
#[trial]
fn an_arrow_scrolls_a_sheet_sideways_to_the_active_cell() {
    for rtl in [false, true] {
        let (forward, back) = if rtl { (Key::ArrowLeft, Key::ArrowRight) } else { (Key::ArrowRight, Key::ArrowLeft) };
        let mut rig = SheetRig::cut_off(CellAt::new(1, 0), rtl);
        let mut offset = 0.0_f32;
        for (key, column) in (1..6).map(|column| (forward, column)).chain((0..5).rev().map(|column| (back, column))) {
            rig.press(key, Modifiers::NONE);
            assert_eq!(rig.active(), CellAt::new(1, column), "right to left {rtl}");
            if column > 0 {
                let start = column as f32 * CELL_W;
                offset = offset.clamp(start + CELL_W - rig.view.x, start - CELL_W);
            }
            let scrolled = rig.scrolled();
            assert!((scrolled - Vec2::new(offset, 0.0)).length() < SAME, "{key:?} to column {column}: {scrolled:?}, not {offset}");
        }
    }
}

/// 17.7: an arrow scrolls the active cell clear of a docked scroll bar, which cuts the cells under it.
#[trial]
fn an_arrow_shows_a_cell_clear_of_a_docked_bar() {
    let across = |docked: bool| {
        let mut rig = SheetRig::cut_off(CellAt::new(1, 2), false);
        rig.docked = docked;
        rig.idle(2);
        rig.press(Key::ArrowRight, Modifiers::NONE);
        assert_eq!(rig.active(), CellAt::new(1, 3), "docked {docked}");
        rig.scrolled().x
    };
    let (floating, docked) = (across(false), across(true));
    assert!((floating - 0.3 * CELL_W).abs() < SAME, "{floating}");
    assert!(docked > floating + 1.0 && docked < CELL_W, "scrolled {docked} beside the docked bar and {floating} without it");
}

/// 17.7: the wheel and an arrow scroll the last column of a sheet until it is clear of a docked scroll bar, and it stays
/// there. An arrow does so in both reading directions, and also when the columns fit the view and only the gutter cuts
/// them.
#[trial]
fn the_last_column_scrolls_clear_of_a_docked_bar() {
    let last = COLUMNS.len() as u32 - 1;
    for (rtl, columns_in_view, wheel) in [(false, 3.7, false), (true, 3.7, false), (false, 6.0, false), (true, 6.0, false), (false, 3.7, true)] {
        let what = format!("right to left {rtl}, {columns_in_view} columns in view, by the wheel {wheel}");
        let mut rig = SheetRig::cut_off(CellAt::new(1, if wheel { 1 } else { last - 1 }), rtl);
        (rig.docked, rig.view.x) = (true, columns_in_view * CELL_W);
        rig.idle(2);
        if wheel {
            rig.pass(vec![pointer::moved(Rect::from_min_size(ORIGIN, rig.view).center())]);
            rig.pass(vec![sideways(-1000.0)]);
            rig.idle(60);
        } else {
            rig.press(if rtl { Key::ArrowLeft } else { Key::ArrowRight }, Modifiers::NONE);
            rig.idle(3);
            assert_eq!(rig.active(), CellAt::new(1, last), "{what}");
        }
        let (_, cell) = rig.shown.iter().find(|(cell, _)| cell.column == last).unwrap_or_else(|| panic!("{what}: the last column shows"));
        assert!(rig.clear.width() < rig.view.x - 1.0, "premise: {what}: the gutter cuts the rows: {:?}", rig.clear);
        let (end, edge) = if rtl { (cell.left(), rig.clear.left()) } else { (cell.right(), rig.clear.right()) };
        assert!((end - edge).abs() < SAME, "{what}: the last column ends at {end}, and the gutter starts at {edge}");
    }
}

/// A revealed cell shows clear of a docked scroll bar that appears only when the revealed row is measured.
#[trial]
fn a_cell_reveal_clears_the_gutter_that_appears_after_measuring() {
    let log = Log::new();
    let source = Count(3);
    let view = Rect::from_min_size(ORIGIN, Vec2::new(3.7 * CELL_W, 3.5 * ROW_H));
    let column = 3;
    let mut frames = Frames::new();
    frames.frame(Vec::new(), |ui| {
        // The initial offset leaves row 0 out of the layout's measurement pass.
        let mut scroll = ScrollPos { x: 0.0, y: f64::from(2.0 * ROW_H) };
        in_region(ui, view, |ui| {
            let mut list = Probe::new(SelectMode::Cells).auto().scrolled(Bind::bound(&mut scroll)).id_salt("reveal-auto-cell");
            list.items = list.items.docked_bar(true);
            list.column_total = COLUMNS.len();
            list.reveal = Some(0);
            list.reveal_column = Some(column);
            let out = list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log).tall_when(*key == 0));
            let row = out.shown.iter().find(|row| row.key == 0).expect("the revealed row is shown in the first pass");
            let (_, cell) = row.cells.iter().find(|(key, _)| *key == ColumnKey::new(COLUMNS[column])).expect("the revealed column is shown");
            assert!(row.rect.height() > ROW_H && row.visible_rect.right() < view.right() - SAME, "measuring the tall row adds a gutter");
            assert!(cell.right() <= row.visible_rect.right() + SAME, "{cell:?} is clipped by the gutter in {:?}", row.visible_rect);
        });
    });
}

/// 17.7: a part of a merged cell that a range holds shows as selected after Ctrl+click takes out a cell outside the merged
/// cell, though no range holds the first part.
#[trial]
fn an_unrelated_toggle_keeps_the_selected_part_of_a_merge() {
    let mut rig = SheetRig::new(0..4, CellAt::new(0, 1));
    rig.merges = vec![CellRange::cells(CellAt::new(0, 0), CellAt::new(0, 1))];
    rig.selection = CellSelection::range(CellRange::cells(CellAt::new(0, 1), CellAt::new(3, 1)));
    rig.idle(2);
    let covered = CellAt::new(0, 1);
    assert!(rig.log.selected_cells.borrow().contains(&covered));

    rig.frames.hold(Modifiers { ctrl: true, command: true, ..Modifiers::NONE });
    rig.click(Vec2::new(1.5 * CELL_W, 1.5 * ROW_H));
    assert_eq!(rig.selection.toggled(), [CellAt::new(1, 1)]);
    assert!(rig.log.selected_cells.borrow().contains(&covered), "the column still selects the covered cell");
}

/// 17.7: a secondary click on the last part of a selected merged cell leaves the lead at the first one.
#[trial]
fn a_secondary_release_keeps_the_lead_at_the_start_of_a_merge() {
    let first = CellAt::new(0, 0);
    let mut rig = SheetRig::new(0..60, first);
    rig.merges = vec![CellRange::cells(CellAt::new(0, 0), CellAt::new(1, 1))];
    rig.selection = CellSelection::range(CellRange::cells(first, CellAt::new(1, 1)));
    rig.secondary_picks = true;
    rig.idle(2);
    let point = ORIGIN + Vec2::new(1.5 * CELL_W, 1.5 * ROW_H);
    rig.pass(vec![pointer::moved(point)]);
    rig.log.events.borrow_mut().clear();
    rig.pass(vec![pointer::secondary(point, true)]);
    rig.pass(vec![pointer::secondary(point, false)]);
    assert!(rig.log.events.borrow().iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_))));
    assert_eq!(rig.log.leads(), [first.row], "the lead is on the first part");
}

/// 17.7: a press of either button on a merged cell whose first row is hidden moves the lead to the row that it hits.
#[trial]
fn a_press_leaves_the_lead_on_a_row_that_shows() {
    check_lead_on_a_shown_row(|at| [pointer::press(at), pointer::release(at)]);
    check_lead_on_a_shown_row(|at| [pointer::secondary(at, true), pointer::secondary(at, false)]);
}

/// Checks the lead after `click` at the shown part of a merged cell whose first row is hidden.
fn check_lead_on_a_shown_row(click: fn(Pos2) -> [egui::Event; 2]) {
    let (log, source) = (Log::new(), Count(8));
    let merges = [CellRange::cells(CellAt::new(0, 0), CellAt::new(1, 1))];
    let selection = RefCell::new(CellSelection::range(CellRange::cells(CellAt::new(0, 0), CellAt::new(1, 1))));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut sheet = Sheet::new().merges(&merges).selection(Bind::bound(&mut held)).id_salt("sheet");
            sheet.hidden_row = Some(0);
            sheet.items = sheet.items.menu_moves_lead(true);
            log.take(sheet.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
        });
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    let point = Pos2::new(ORIGIN.x + 1.5 * CELL_W, log.rect(1).center().y);
    for event in std::iter::once(pointer::moved(point)).chain(click(point)) {
        frames.frame(vec![event], &mut show);
    }
    assert_eq!(log.leads().last(), Some(&1));
}

/// 17.7: the lead stays on the first part of a merged cell that shows after the press on it, so a key goes on from there.
/// It follows a selection that the host changes afterwards.
#[trial]
fn the_lead_stays_on_the_shown_part_of_a_merged_cell() {
    let pressed = || {
        let mut rig = SheetRig::new(0..8, CellAt::new(5, 4));
        (rig.hidden_row, rig.merges) = (Some(0), vec![CellRange::cells(CellAt::new(0, 0), CellAt::new(2, 1))]);
        rig.idle(2);
        rig.click(Vec2::new(1.5 * CELL_W, 1.5 * ROW_H));
        rig.idle(2);
        assert_eq!(rig.active(), CellAt::new(0, 0), "premise: the press in row 2 selected the merged cell");
        assert_eq!(rig.log.leads().last(), Some(&1), "the lead is on the first row that shows");
        rig
    };
    let mut rig = pressed();
    rig.press(Key::ArrowDown, Modifiers::COMMAND);
    assert_eq!(rig.log.leads().last(), Some(&2), "Ctrl+Down moves the lead alone from row 1");
    let mut rig = pressed();
    rig.press(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(rig.active(), CellAt::new(1, 2), "Right leaves the merged cell along a row that shows");
    let mut rig = pressed();
    rig.select(CellAt::new(4, 2));
    rig.press(Key::ArrowDown, Modifiers::COMMAND);
    assert_eq!(rig.log.leads().last(), Some(&5), "the lead went to the cell that the host selected");
}

/// Page Down and Page Up move the active cell by the rows that fit the view less one, also in a sheet whose first row is
/// hidden.
#[trial]
fn a_page_key_moves_by_a_view_of_rows_past_a_hidden_first_row() {
    for hidden_row in [None, Some(0), Some(1)] {
        let mut rig = SheetRig::new(0..60, CellAt::new(2, 1));
        (rig.hidden_row, rig.view.y) = (hidden_row, 9.5 * ROW_H);
        rig.idle(2);
        rig.press(Key::PageDown, Modifiers::NONE);
        assert_eq!(rig.active(), CellAt::new(10, 1), "hidden row {hidden_row:?}: Page Down moves by 8 of the 9 rows that fit");
        rig.press(Key::PageUp, Modifiers::NONE);
        assert_eq!(rig.active(), CellAt::new(2, 1), "hidden row {hidden_row:?}: Page Up moves back by as many");
    }
}

/// A drag held past the end of the rows scrolls a sheet whose first row is hidden as fast as one that shows them all, and
/// a drag over the middle scrolls neither.
#[trial]
fn a_drag_at_the_edge_scrolls_a_sheet_whose_first_row_is_hidden() {
    let scrolled = |hidden_row: Option<u32>, y: f32| {
        let mut rig = SheetRig::new(0..60, CellAt::new(2, 1));
        rig.hidden_row = hidden_row;
        rig.idle(2);
        let before = rig.scrolled().y;
        rig.drag_at = Some(ORIGIN + Vec2::new(1.5 * CELL_W, y));
        rig.idle(20);
        rig.scrolled().y - before
    };
    let (all, hidden) = (scrolled(None, VIEW.y + 5.0), scrolled(Some(0), VIEW.y + 5.0));
    assert!(all > 1.0, "premise: a drag past the end scrolls the sheet: {all}");
    assert!((hidden - all).abs() < SAME, "the sheet with a hidden first row scrolls by {hidden}, and the other by {all}");
    assert_eq!(scrolled(Some(0), VIEW.y / 2.0), 0.0, "a drag over the middle scrolls nothing");
}

/// 17.7: a click on a part of a merged cell that the view cuts off scrolls by what shows the merged cell whole. One that
/// does not fit the view stays where it is while the clicked part shows, and so does one that starts in a frozen column.
#[trial]
fn a_click_on_a_part_of_a_merged_cell_shows_all_that_fits() {
    let (top, right, low) = (CellAt::new(0, 0), CellAt::new(1, 4), CellAt::new(20, 1));
    for rtl in [false, true] {
        let forward = if rtl { Key::ArrowLeft } else { Key::ArrowRight };
        for (what, start, key, merge, click, scrolled) in [
            ("the last column is cut", top, None, ((3, 2), (3, 3)), (2.5, 3.5), (0.3, 0.0)),
            ("the first column is cut", right, Some(forward), ((3, 3), (3, 4)), (2.2, 3.5), (2.0, 0.0)),
            ("wider than the view", top, None, ((3, 1), (3, 5)), (2.5, 3.5), (0.0, 0.0)),
            ("from the frozen column", right, Some(forward), ((3, 0), (3, 1)), (0.5, 3.5), (2.3, 0.0)),
            ("the last row is cut", top, None, ((8, 1), (9, 1)), (1.5, 8.5), (0.0, 0.5)),
            ("the first row is cut", low, Some(Key::ArrowDown), ((12, 1), (14, 1)), (1.5, 1.0), (0.0, 12.0)),
            ("higher than the view", top, None, ((2, 1), (20, 1)), (1.5, 4.5), (0.0, 0.0)),
        ] {
            let mut rig = SheetRig::cut_off(start, rtl);
            if let Some(key) = key {
                rig.press(key, Modifiers::NONE);
            }
            let ((first_row, first_column), (last_row, last_column)) = merge;
            let first = CellAt::new(first_row, first_column);
            rig.merges = vec![CellRange::cells(first, CellAt::new(last_row, last_column))];
            rig.idle(1);
            rig.click(Vec2::new(click.0 * CELL_W, click.1 * ROW_H));
            assert_eq!(rig.active(), CellAt::new(first_row as usize, first_column), "{what}, right to left {rtl}");
            let wanted = Vec2::new(scrolled.0 * CELL_W, scrolled.1 * ROW_H);
            assert!((rig.scrolled() - wanted).length() < SAME, "{what}, right to left {rtl}: {:?}, not {wanted:?}", rig.scrolled());
        }
    }
}

/// 17.7: a press on any part of a merged cell leaves the lead at its first cell, where Page Down starts. Ctrl+click takes
/// every part out of what the sheet shows as selected, and puts them back.
#[trial]
fn a_press_on_a_part_of_a_merged_cell_acts_on_all_of_it() {
    let first = CellAt::new(1, 1);
    let page = {
        let mut rig = SheetRig::new(0..60, CellAt::new(0, 5));
        rig.press(Key::PageDown, Modifiers::NONE);
        rig.active().row
    };
    let mut rig = SheetRig::new(0..60, first);
    rig.merges = vec![CellRange::cells(CellAt::new(1, 1), CellAt::new(2, 2))];
    rig.select(first);
    rig.idle(2);
    let part = Vec2::new(2.5 * CELL_W, 2.5 * ROW_H);
    let parts = BTreeSet::from([(1, 1), (1, 2), (2, 1), (2, 2)]);
    for (held, wanted) in [(false, parts.clone()), (true, BTreeSet::new()), (true, parts)] {
        if held {
            rig.frames.hold(Modifiers { ctrl: true, command: true, ..Modifiers::NONE });
        }
        rig.click(part);
        rig.frames.hold(Modifiers::NONE);
        rig.idle(2);
        assert_eq!(rig.active(), first, "Ctrl held {held}");
        let selected: BTreeSet<_> = rig.log.selected_cells.borrow().iter().map(|cell| (cell.row, cell.column)).collect();
        assert_eq!(selected, wanted, "Ctrl held {held}: the parts that show as selected");
    }
    rig.press(Key::PageDown, Modifiers::NONE);
    assert_eq!(rig.active(), CellAt::new(first.row + page, first.column), "Page Down from the merged cell");
}

/// A reveal moves the lead of a list that selects rows to the row it names, also when the list keeps its selection as
/// cells.
#[trial]
fn a_reveal_moves_the_lead_of_a_list_whose_selection_holds_cells() {
    let (log, source) = (Log::new(), Count(40));
    let (selection, reveal) = (RefCell::new(CellSelection::cell(CellAt::new(0, 0))), Cell::new(None));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut list = Probe::new(SelectMode::Multi).id_salt("list");
            list.selection = Some(Bind::bound(&mut held));
            list.reveal = reveal.get();
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
        });
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    focus_list(&mut frames, log, &mut show);
    reveal.set(Some(5));
    frames.idle(1, &mut show);
    reveal.set(None);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    assert_eq!(selection.borrow().lead(), Some(&6), "Down after a reveal of row 5");
}

/// 17.7: where a whole column has no room beside the frozen one, an arrow shows the column of the active cell from its
/// start. A view that the frozen column fills does not scroll.
#[trial]
fn an_arrow_shows_a_column_that_is_wider_than_the_room_from_its_start() {
    for (width, scrolled) in [(1.6, 2.0), (0.8, 0.0)] {
        let mut rig = SheetRig::cut_off(CellAt::new(1, 0), false);
        let wide = std::mem::replace(&mut rig.view.x, width * CELL_W);
        rig.idle(1);
        for _ in 0..3 {
            rig.press(Key::ArrowRight, Modifiers::NONE);
        }
        assert_eq!(rig.active(), CellAt::new(1, 3), "in a view of {width} columns");
        // A wide view shows where the narrow one scrolled the cells.
        rig.view.x = wide;
        rig.idle(1);
        assert!((rig.scrolled() - Vec2::new(scrolled * CELL_W, 0.0)).length() < SAME, "{:?} in a view of {width} columns", rig.scrolled());
    }
}

/// 17.7: a click on a cell that the view cuts off scrolls it into the view, both ways, and it stays under the pointer. A
/// click on a cell that shows whole and one on a frozen cell scroll nothing.
#[trial]
fn a_click_on_a_cut_off_cell_shows_it_whole() {
    for rtl in [false, true] {
        let mut rig = SheetRig::cut_off(CellAt::new(0, 0), rtl);
        let cut_off = Vec2::new(3.1 * CELL_W, 9.2 * ROW_H);
        let shown = Vec2::new(0.3 * CELL_W, 0.5 * ROW_H);
        for (at, cell, scrolled) in [
            (Vec2::new(2.5 * CELL_W, 0.5 * ROW_H), CellAt::new(0, 2), Vec2::ZERO),
            (cut_off, CellAt::new(9, 3), shown),
            (cut_off, CellAt::new(9, 3), shown),
            (Vec2::new(0.5 * CELL_W, 5.0 * ROW_H), CellAt::new(5, 0), shown),
            (Vec2::new(1.2 * CELL_W, 5.0 * ROW_H), CellAt::new(5, 1), Vec2::new(0.0, shown.y)),
        ] {
            rig.click(at);
            assert_eq!(rig.active(), cell, "a click at {at:?}, right to left {rtl}");
            assert!((rig.scrolled() - scrolled).length() < SAME, "a click at {at:?} scrolls to {:?}, not {scrolled:?}", rig.scrolled());
        }
    }
}

/// 17.7: Shift+arrow scrolls to the end of the range that it moves. A range of whole rows that grows down stays where it
/// is across, and a range of whole columns that grows sideways stays where it is from top to bottom.
#[trial]
fn an_extended_range_scrolls_to_the_end_that_moves() {
    let range = |from: (usize, u32), to: (usize, u32)| CellRange::cells(CellAt::new(from.0, from.1), CellAt::new(to.0, to.1));
    let (row, column) = (range((8, 0), (8, 5)), range((0, 2), (59, 2)));
    for (name, extended, key, scrolled) in [
        ("a cell, across", range((1, 2), (1, 2)), Key::ArrowRight, Vec2::new(0.3 * CELL_W, 0.0)),
        ("a cell, down", range((8, 1), (8, 1)), Key::ArrowDown, Vec2::new(0.0, 0.5 * ROW_H)),
        ("whole rows, down", row.clone(), Key::ArrowDown, Vec2::new(0.0, 0.5 * ROW_H)),
        ("whole rows, across", row, Key::ArrowLeft, Vec2::new(1.3 * CELL_W, 0.0)),
        ("whole columns, across", column.clone(), Key::ArrowRight, Vec2::new(0.3 * CELL_W, 0.0)),
        ("whole columns, up", column, Key::ArrowUp, Vec2::new(0.0, 49.5 * ROW_H)),
    ] {
        let mut rig = SheetRig::cut_off(CellAt::new(0, 0), false);
        rig.selection = CellSelection::range(extended.clone());
        rig.idle(2);
        let active = rig.active();
        assert_eq!(rig.scrolled(), Vec2::ZERO, "premise: {name}");
        rig.press(key, Modifiers::SHIFT);
        assert!(rig.selection.ranges() != [extended] && rig.active() == active, "premise: the range grew or shrank: {name}");
        assert!((rig.scrolled() - scrolled).length() < SAME, "{name}: scrolled {:?}, not {scrolled:?}", rig.scrolled());
    }
}

/// 17.7: an arrow in a sheet goes over a disabled row, a section header and a cell that the sheet itself locks. A press on
/// a merged cell that starts in the disabled row selects nothing.
#[trial]
fn no_cell_of_a_disabled_row_or_a_header_becomes_active() {
    for stops in [false, true] {
        check_rows_passed_by(stops);
    }
}

/// Checks the rows that the arrows visit, with a section header that other moves stop on when `stops`.
fn check_rows_passed_by(stops: bool) {
    let (log, rows) = (Log::new(), Marked { len: 8, disabled: vec![2], headers: vec![5], stops });
    let merges = [CellRange::cells(CellAt::new(2, 3), CellAt::new(3, 3))];
    let unlocked = |cell| cell != CellAt::new(4, 1);
    let selection = RefCell::new(CellSelection::cell(CellAt::new(1, 1)));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut sheet = Sheet::new().merges(&merges).selection(Bind::bound(&mut held)).id_salt("sheet");
            sheet.unlocked = &unlocked;
            log.take(sheet.show_items(ui, &rows, &mut |key, _| ProbeRow::new(*key, log)));
        });
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    focus_list(&mut frames, log, &mut show);
    let mut visited = Vec::new();
    for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowDown, Key::ArrowUp, Key::ArrowUp, Key::ArrowUp] {
        press(&mut frames, key, Modifiers::NONE, &mut show);
        visited.extend(selection.borrow().active().map(|cell| cell.row));
    }
    assert_eq!(visited, [3, 6, 7, 6, 3, 1], "a header that moves stop on: {stops}");
    let before = selection.borrow().clone();
    let merged = Pos2::new(ORIGIN.x + 3.5 * CELL_W, log.rect(3).center().y);
    for event in [pointer::moved(merged), pointer::press(merged), pointer::release(merged)] {
        frames.frame(vec![event], &mut show);
    }
    assert_eq!(*selection.borrow(), before, "a press on the part of the merged cell in the enabled row");
}

/// A sheet of 40 rows that has the focus, in a body that scrolls around it.
struct SheetInBody {
    frames: Frames,
    log: &'static Log,
    owner: Id,
    sheet: Id,
    selection: CellSelection<usize>,
    /// The size of the body.
    body: Vec2,
    /// The width of the sheet, and how far it is scrolled across itself.
    across: (f32, f32),
    /// Whether the sheet shows ten rows and scrolls the others itself. Otherwise it shows them all.
    scrolls: bool,
}

impl SheetInBody {
    /// The height of what lies above the sheet.
    const ABOVE: f32 = 60.0;

    fn new(selection: CellSelection<usize>, body: Vec2, across: (f32, f32), scrolls: bool) -> Self {
        let (owner, sheet) = (Id::unique("body around a wide sheet"), Id::unique("wide sheet"));
        let mut rig = SheetInBody { frames: Frames::new(), log: Log::new(), owner, sheet, selection, body, across, scrolls };
        rig.idle(3);
        request(&rig.frames.ctx, FocusTarget::Id(sheet));
        rig.idle(3);
        assert!(is_focused(&rig.frames.ctx, sheet), "the sheet has the focus");
        rig
    }

    fn pass(&mut self, events: Vec<egui::Event>) {
        let SheetInBody { frames, log, owner, sheet, selection, body, across: (width, offset), scrolls } = self;
        let (log, source): (&'static Log, _) = (*log, Count(40));
        let height = if *scrolls { VIEW.y } else { source.0 as f32 * ROW_H };
        frames.frame(events, |ui| {
            let (mut held, mut scroll) = (selection.clone(), ScrollPos { x: f64::from(*offset), y: 0.0 });
            in_region(ui, Rect::from_min_size(ORIGIN, *body), |ui| {
                let props = ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill).scroll(Scroll::both());
                Slab::new(props).id(*owner).show(ui, |ui, _| {
                    Block::new(Vec2::new(*width, Self::ABOVE)).show(ui);
                    let at = Rect::from_min_size(ui.cursor().min, Vec2::new(*width, height));
                    in_region(ui, at, |ui| {
                        let mut cells = Sheet::new().selection(Bind::bound(&mut held)).id(*sheet);
                        if *scrolls {
                            // A sheet with a row count of its own scrolls its rows itself in a scrolling body.
                            cells = cells.frozen_rows(0, Bind::bound(&mut scroll));
                            cells.items = cells.items.max_rows(10);
                        }
                        log.take(cells.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
                    });
                    Block::new(Vec2::new(*width, VIEW.y + 400.0)).show(ui);
                });
            });
            *selection = held;
        });
    }

    fn idle(&mut self, passes: usize) {
        for _ in 0..passes {
            self.pass(Vec::new());
        }
    }

    fn press(&mut self, key: Key, mods: Modifiers) {
        self.pass(vec![input::key_press(key, mods)]);
        self.pass(vec![craft_ui::testing::focus::key_release(key, mods)]);
    }

    /// How far the body is scrolled.
    fn scrolled(&self) -> ScrollPos {
        scroll_position(&self.frames.ctx, self.owner)
    }
}

/// A body that scrolls around a focused sheet shows the sheet's active cell: after an arrow went to a cell beside the
/// body's view, and when the body gets narrower. It shows the row of an active cell that the sheet itself scrolled out.
#[trial]
fn a_body_scrolls_to_the_active_cell_of_the_sheet_in_it() {
    const WIDE: Vec2 = Vec2::new(VIEW.x + 60.0, SheetInBody::ABOVE + VIEW.y + 20.0);
    let narrow = Vec2::new(3.7 * CELL_W, WIDE.y);
    let short = Vec2::new(WIDE.x, SheetInBody::ABOVE - 20.0);
    let (whole, scrolled_out) = ((VIEW.x, 0.0), (narrow.x, 2.0 * CELL_W));
    for (name, across, scrolls, body, column, key, smaller) in [
        ("an arrow", whole, true, narrow, 3, Some(Key::ArrowRight), narrow),
        ("an arrow in a sheet that shows all rows", whole, false, narrow, 3, Some(Key::ArrowRight), narrow),
        ("a narrower body", whole, true, WIDE, 4, None, narrow),
        ("a shorter body, the cell scrolled out", scrolled_out, true, WIDE, 1, None, short),
    ] {
        let mut rig = SheetInBody::new(CellSelection::cell(CellAt::new(1, column)), body, across, scrolls);
        let before = rig.scrolled();
        if let Some(key) = key {
            rig.press(key, Modifiers::NONE);
        }
        rig.body = smaller;
        rig.idle(10);
        let after = rig.scrolled();
        let active = rig.selection.active().copied().expect("a cell is active");
        if across == scrolled_out {
            let row = SheetInBody::ABOVE + ROW_H - after.y as f32;
            assert!(before.y == 0.0 && row >= -SAME && row + ROW_H <= smaller.y + SAME, "{name}: the body shows the row: {after:?}");
        } else {
            let start = active.column as f32 * CELL_W - after.x as f32;
            assert!(after.x > before.x && start >= -SAME && start + CELL_W <= smaller.x + SAME, "{name}: the body shows the cell: {after:?}");
        }
    }
}

/// A body that scrolls around a sheet moves only sideways to the column that Shift+arrow adds to a range of whole columns,
/// whether the sheet scrolls its rows itself or shows them all.
#[trial]
fn a_body_scrolls_only_sideways_to_a_column_of_the_sheet_in_it() {
    let body = Vec2::new(3.7 * CELL_W, SheetInBody::ABOVE + VIEW.y + 20.0);
    let column = CellRange::cells(CellAt::new(0, 2), CellAt::new(39, 2));
    for scrolls in [true, false] {
        let mut rig = SheetInBody::new(CellSelection::range(column.clone()), body, (VIEW.x, 0.0), scrolls);
        assert_eq!(rig.scrolled(), ScrollPos::default(), "premise: the body shows the column, the sheet scrolls: {scrolls}");
        rig.press(Key::ArrowRight, Modifiers::SHIFT);
        rig.idle(10);
        let after = rig.scrolled();
        let start = 3.0 * CELL_W - after.x as f32;
        assert!(start >= -SAME && start + CELL_W <= body.x + SAME, "the body shows the column added: {after:?}, the sheet scrolls: {scrolls}");
        assert_eq!(after.y, 0.0, "the sheet scrolls: {scrolls}");
    }
}

/// 17.3, I1: rows of different measured heights place one under the other and a press finds the row under it.
#[trial]
fn rows_of_different_measured_heights_place_and_hit_correctly() {
    let (log, source) = (Log::new(), Count(6));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).auto().id_salt("list");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log).tall_when(*key == 1)));
        });
    };
    frames.idle(4, &mut show);
    assert_eq!(log.rect(1).height(), ROW_H * TALL, "an auto row takes the height it measures");
    assert_eq!((log.rect(0).height(), log.rect(2).min.y), (ROW_H, log.rect(1).max.y), "the rows after it move down");
    let inside = |key: usize, fraction: f32| log.rect(key).min + Vec2::new(5.0, log.rect(key).height() * fraction);
    pointer::click(&mut frames, inside(1, 0.9), &mut show);
    assert_eq!(log.leads().last(), Some(&1), "the lower part of the tall row is the tall row");
    pointer::click(&mut frames, inside(2, 0.5), &mut show);
    assert_eq!(log.leads().last(), Some(&2));
}

#[trial]
fn indexed_auto_rows_keep_their_heights_through_reordering_without_scanning_the_list() {
    struct IndexedRows<'a> {
        keys: &'a [usize],
        positions: HashMap<usize, usize>,
        key_reads: &'a Cell<usize>,
        size_reads: &'a Cell<usize>,
        revision: u64,
    }

    impl DisplayOrder<usize> for IndexedRows<'_> {
        fn len(&self) -> usize {
            self.keys.len()
        }

        fn key(&self, at: usize) -> usize {
            self.key_reads.set(self.key_reads.get() + 1);
            self.keys[at]
        }

        fn index_of(&self, key: &usize) -> Option<usize> {
            self.positions.get(key).copied()
        }

        fn revision(&self) -> Option<u64> {
            Some(self.revision)
        }
    }

    impl ItemSource<usize> for IndexedRows<'_> {
        fn indexed_auto_rows(&self) -> bool {
            true
        }

        fn size_hint(&self, _: usize) -> SizeHint {
            self.size_reads.set(self.size_reads.get() + 1);
            SizeHint::Auto
        }
    }

    let (key_reads, size_reads) = (Cell::new(0), Cell::new(0));
    let revision = Cell::new(0);
    let keys = RefCell::new((0..2_000).collect::<Vec<_>>());
    let log = Log::new();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let keys = keys.borrow();
        let positions = keys.iter().copied().enumerate().map(|(at, key)| (key, at)).collect();
        let source = IndexedRows { keys: &keys, positions, key_reads: &key_reads, size_reads: &size_reads, revision: revision.get() };
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).auto().id_salt("indexed-rows");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log).tall_when(*key == 1)));
        });
    };
    frames.idle(4, &mut show);
    assert_eq!(log.rect(1).height(), ROW_H * TALL);
    assert_eq!(log.rect(2).min.y, log.rect(1).max.y);
    assert_eq!(size_reads.get(), 0, "indexed rows already declare that their heights are measured");
    key_reads.set(0);
    frames.idle(2, &mut show);
    assert!(key_reads.get() < keys.borrow().len(), "measuring the viewport does not walk the full source");

    keys.borrow_mut().swap(1, 2);
    revision.set(1);
    frames.idle(2, &mut show);
    assert_eq!(log.rect(2).min.y, log.rect(0).max.y);
    assert_eq!(log.rect(1).min.y, log.rect(2).max.y);
    assert_eq!(log.rect(1).height(), ROW_H * TALL);

    keys.borrow_mut().remove(2);
    revision.set(2);
    frames.idle(2, &mut show);
    assert_eq!(log.rect(3).min.y, log.rect(2).max.y, "the removed height no longer affects the following row");
}

/// 17.3 step 9: when the lead's key leaves the source (deleted, or hidden by a filter), the lead moves to the key now
/// in its place and the selection stays the host's: the list selects no row in place of the one that left.
#[trial]
fn a_selected_lead_that_leaves_the_source_moves_the_lead_and_leaves_the_selection() {
    let rows = RefCell::new(vec![(10_usize, "a"), (11, "b"), (12, "c"), (13, "d")]);
    let selection = RefCell::new(Selection::<usize>::default());
    let seen = Cell::new(None);
    let events = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        let rows = rows.borrow();
        let source = keyed(&rows, |row| row.0);
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let out = List::new(SelectMode::Single)
                .selection(Bind::bound(&mut held))
                .id_salt("list")
                .show_items(ui, &source, &mut |_, _| super::kit::Row::new());
            seen.set(Some(out.response.id));
            events.borrow_mut().extend(out.events);
        });
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    pointer::click(&mut frames, ORIGIN + Vec2::new(5.0, ROW_H * 2.5), &mut show);
    assert_eq!(selection.borrow().items, vec![12]);
    events.borrow_mut().clear();
    rows.borrow_mut().remove(2);
    frames.idle(2, &mut show);
    assert_eq!(selection.borrow().items, vec![12], "the selection is the host's: no neighbour is picked");
    assert!(!events.borrow().iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "no selection change is reported");
    let leads: Vec<usize> =
        events.borrow().iter().filter_map(|event| if let CollectionEvent::LeadMoved { key, .. } = event { Some(*key) } else { None }).collect();
    assert_eq!(leads.last(), Some(&13), "the lead moves to the key now in its place");
}

/// A lead whose row leaves the source goes to the row now in its place. With `SettledLead::Silent` the collection reports
/// that move only where a key had placed the lead. Revealing the row the lead is already on keeps it keyed, so an app
/// can scroll to the row a key reached. Revealing a different row takes over the lead. That lead stays the app's when
/// its row leaves. A key's own move in the same pass is reported with either setting.
#[trial]
fn a_lead_whose_row_leaves_is_reported_as_the_collection_asks() {
    for (report, pointers, and_a_key, apps) in
        [(SettledLead::Reported, vec![13], vec![14, 15], vec![11]), (SettledLead::Silent, vec![], vec![15], vec![])]
    {
        let (log, rows, reveal) = (Log::new(), RefCell::new((10_usize..17).collect::<Vec<_>>()), Cell::new(None));
        let asked = Cell::new(report);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let rows = rows.borrow();
            let source = keyed(&rows, |row| *row);
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let mut list = Probe::new(SelectMode::Single).id_salt("list");
                list.items = list.items.settled_lead(asked.get());
                list.reveal = reveal.get();
                log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
            });
        };
        let remove = |row: usize| rows.borrow_mut().retain(|held| *held != row);
        let moves = || {
            let moves = log.leads();
            log.events.borrow_mut().clear();
            moves
        };
        frames.idle(3, &mut show);
        pointer::click(&mut frames, log.rect(12).center(), &mut show);
        assert_eq!(moves(), [12], "{report:?}: the click moves the lead");
        remove(12);
        frames.idle(2, &mut show);
        assert_eq!(moves(), pointers, "{report:?}: the row the pointer placed the lead on left");
        remove(13);
        press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
        assert_eq!(moves(), and_a_key, "{report:?}: the key goes on from the row in its place");
        remove(15);
        frames.idle(2, &mut show);
        assert_eq!(moves(), [16], "{report:?}: the row a key placed the lead on left");
        reveal.set(Some(16));
        frames.idle(1, &mut show);
        reveal.set(None);
        remove(16);
        frames.idle(2, &mut show);
        assert_eq!(moves(), [14], "{report:?}: revealing the keyed row kept its lead keyed");
        for row in [11, 14] {
            reveal.set(Some(row));
            frames.idle(1, &mut show);
        }
        reveal.set(None);
        remove(14);
        frames.idle(2, &mut show);
        assert_eq!(moves(), apps, "{report:?}: the row the app placed the lead on left");
        asked.set(SettledLead::Silent);
        remove(11);
        frames.idle(2, &mut show);
        assert!(moves().is_empty(), "{report:?}, then silent: no key placed the lead on the row in its place");
    }
}

/// A lead that the app binds to another row, or to none, is no longer the one a key placed, also after the app has taken the
/// binding away. Its row leaves without a report under `SettledLead::Silent`.
#[trial]
fn a_lead_the_app_has_bound_is_no_keys_lead() {
    for (bound, removed, next) in [(Some(14_usize), 14, 16), (None, 12, 14)] {
        let (log, rows, keyboard_lead) = (Log::new(), RefCell::new((10_usize..17).collect::<Vec<_>>()), Cell::new(None));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let rows = rows.borrow();
            let source = keyed(&rows, |row| *row);
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let mut list = Probe::new(SelectMode::Single).id_salt("list");
                list.items = list.items.settled_lead(SettledLead::Silent);
                if let Some(lead) = keyboard_lead.get() {
                    list.items = list.items.keyboard_lead(lead);
                }
                log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
            });
        };
        frames.idle(3, &mut show);
        pointer::click(&mut frames, log.rect(11).center(), &mut show);
        log.events.borrow_mut().clear();
        press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
        assert_eq!(log.leads(), [12], "the key places the lead");
        log.events.borrow_mut().clear();

        keyboard_lead.set(Some(bound));
        frames.idle(1, &mut show);
        keyboard_lead.set(None);
        frames.idle(1, &mut show);
        rows.borrow_mut().retain(|row| *row != removed);
        frames.idle(2, &mut show);
        assert!(log.leads().is_empty(), "the app bound the lead to {bound:?}: the lead goes to the row in its place unreported");
        press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
        assert_eq!(log.leads(), [next], "the key goes on from that row");
    }
}

/// The lead of a sheet that went to a cell the host made active is not one a key placed, also where a key had placed the
/// lead before. Its row leaves without a report under `SettledLead::Silent`, and the row of a key's lead leaves with one.
#[trial]
fn a_sheets_lead_on_the_hosts_cell_is_no_keys_lead() {
    for (host, leaves, moves) in [(None, 2, vec![3]), (Some(4), 4, vec![])] {
        let mut rig = SheetRig::new(0..8, CellAt::new(1, 1));
        rig.settled = SettledLead::Silent;
        rig.press(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(rig.active(), CellAt::new(2, 1), "the key places the lead");
        if let Some(row) = host {
            rig.select(CellAt::new(row, 1));
            rig.idle(1);
        }
        rig.log.events.borrow_mut().clear();
        rig.rows.retain(|row| *row != leaves);
        rig.idle(2);
        assert_eq!(rig.log.leads(), moves, "the host made the cell in row {host:?} active, and row {leaves} left");
    }
}

/// A lead whose key leaves the source moves to the host's current item without a report: the host is there already
/// (an Undo that removes the current page, whose host has picked another).
#[trial]
fn a_lead_that_leaves_the_source_takes_the_hosts_current_item_unreported() {
    let rows = RefCell::new(vec![10_usize, 11, 12, 13]);
    let current = Cell::new(12);
    let events = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let rows = rows.borrow();
        let source = keyed(&rows, |row| *row);
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let out = List::new(SelectMode::Single)
                .arrows_move_only()
                .current(current.get())
                .id_salt("list")
                .show_items(ui, &source, &mut |_, _| super::kit::Row::new());
            events.borrow_mut().extend(out.events);
        });
    };
    frames.idle(3, &mut show);
    pointer::click(&mut frames, ORIGIN + Vec2::new(5.0, ROW_H * 2.5), &mut show);
    let lead = |events: &RefCell<Vec<CollectionEvent<usize, Dismissed>>>| {
        events.borrow().iter().rev().find_map(|event| if let CollectionEvent::LeadMoved { key, .. } = event { Some(*key) } else { None })
    };
    assert_eq!(lead(&events), Some(12), "the press made the current row the lead");
    events.borrow_mut().clear();
    rows.borrow_mut().retain(|row| *row != 12);
    current.set(10);
    frames.idle(2, &mut show);
    assert_eq!(lead(&events), None, "the host's own move is not reported back");
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    assert_eq!(lead(&events), Some(11), "the lead stood on the current item: Down steps to the row after it");
}

/// Several current items: every listed key reports itself current in the access tree and no other row does; a lead
/// whose key leaves the source goes to the first listed key the source still holds, in the host's order rather than
/// the display order, without a report.
#[trial]
fn several_current_items_each_show_the_mark_and_the_lead_falls_back_to_the_first() {
    // The mark: listed out of display order, so a mark read from the first key only, or from display order, shows.
    let words = Words::flat(&["apple", "apricot", "banana", "blueberry", "cherry", "date"]);
    let listed = vec![4_usize, 1];
    let log = Log::new();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).current_keys(listed.clone()).id_salt("marked");
            // Each row is named by its word, so the access tree tells which rows report themselves current.
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log).label(words.words[*key])));
        });
    };
    frames.idle(3, &mut show);
    let tree = frames.tree();
    let mut marked: Vec<String> =
        tree.keys().into_iter().filter(|node| tree.current_of(*node)).filter_map(|node| tree.name_of(node).map(str::to_owned)).collect();
    marked.sort_unstable();
    let mut expected: Vec<String> = listed.iter().map(|&at| words.words[at].to_owned()).collect();
    expected.sort_unstable();
    assert_eq!(marked, expected, "each listed key reports itself current, and only those");

    // The fallback: the first listed key is not in the source, the second comes after the third in display order.
    let rows = RefCell::new(vec![10_usize, 11, 12, 13, 14]);
    let current = vec![99_usize, 13, 11];
    let log = Log::new();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let rows = rows.borrow();
        let source = keyed(&rows, |row| *row);
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).current_keys(current.clone()).id_salt("fallback");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    frames.idle(3, &mut show);
    pointer::click(&mut frames, ORIGIN + Vec2::new(5.0, ROW_H * 2.5), &mut show);
    assert_eq!(log.leads().last(), Some(&12), "the press made row 12 the lead");
    log.events.borrow_mut().clear();
    rows.borrow_mut().retain(|row| *row != 12);
    frames.idle(2, &mut show);
    assert!(log.leads().is_empty(), "the host's own current item is not reported back");
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    assert_eq!(log.leads().last(), Some(&14), "the lead stood on the first listed key the source holds (13), not the first in display order (11)");
}

/// 17.3, I1: the lead row above the view grows (an auto row it measures taller): the rows in view stay where they
/// were, in the frame it grows, and the frame after runs no extra pass. Guards the collection's scroll anchor: its
/// position follows the first row at or after the view's start.
#[trial]
fn rows_in_view_stay_when_a_row_above_them_changes_height() {
    let (log, source) = (Log::new(), Count(60));
    let tall = Cell::new(None);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).auto().id_salt("list");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log).tall_when(tall.get() == Some(*key))));
        });
    };
    frames.idle(3, &mut show);
    pointer::click(&mut frames, ORIGIN + Vec2::new(5.0, ROW_H * 2.5), &mut show);
    assert_eq!(log.leads().last(), Some(&2), "the press made row 2 the lead");
    let over = ORIGIN + VIEW / 2.0;
    for _ in 0..4 {
        frames.frame(vec![pointer::moved(over)], &mut show);
        frames.frame(vec![pointer::wheel(-VIEW.y)], &mut show);
    }
    frames.idle(2, &mut show);
    let view = Rect::from_min_size(ORIGIN, VIEW);
    let in_view =
        |rects: &[(usize, Rect)]| -> Vec<(usize, Rect)> { rects.iter().copied().filter(|(key, rect)| *key != 2 && rect.intersects(view)).collect() };
    log.rects.borrow_mut().clear();
    let idle = frames.frame(vec![], &mut show);
    let before = in_view(&log.rects.borrow());
    assert!(log.rect(2).max.y < view.min.y, "the lead row is above the view");
    assert!(!before.is_empty(), "rows show in the view");
    tall.set(Some(2));
    log.rects.borrow_mut().clear();
    let grown = frames.frame(vec![], &mut show);
    assert!(log.rect(2).height() > ROW_H, "the lead row grew");
    let after = in_view(&log.rects.borrow());
    for (key, rect) in &before {
        let now =
            after.iter().rev().find(|(shown, _)| shown == key).map(|(_, rect)| *rect).unwrap_or_else(|| panic!("row {key} in view was built again"));
        assert!((now.min - rect.min).length() <= SAME, "row {key} in view stayed: {now:?}, then {rect:?}");
    }
    let next = frames.frame(vec![], &mut show);
    assert!(grown > idle, "the frame the row grew in ran the pass again at the anchored offset");
    assert_eq!(next, idle, "an idle frame after it runs no extra pass");
}

/// Rows whose keys are a list the trial edits.
struct Keys(RefCell<Vec<usize>>);

impl craft_behavior::DisplayOrder<usize> for Keys {
    fn len(&self) -> usize {
        self.0.borrow().len()
    }

    fn key(&self, at: usize) -> usize {
        self.0.borrow()[at]
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        self.0.borrow().iter().position(|held| held == key)
    }
}

impl ItemSource<usize> for Keys {}

/// A list at its top shows a row inserted before its first row (`ScrollAnchor::Start`): the scroll anchor, which names
/// the first row in view, does not push the new row out above the view. Scrolled down, the rows in view stay put
/// (`rows_in_view_stay_when_a_row_above_them_changes_height`).
#[trial]
fn a_list_at_its_top_shows_a_row_inserted_before_its_first() {
    let (log, source) = (Log::new(), Keys(RefCell::new((1..=60).collect())));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    frames.idle(3, &mut show);
    let view = Rect::from_min_size(ORIGIN, VIEW);
    let top = log.rect(1);
    assert!(view.contains_rect(top), "the first row shows: {top:?} in {view:?}");
    source.0.borrow_mut().insert(0, 0);
    log.rects.borrow_mut().clear();
    frames.idle(3, &mut show);
    let inserted = log.rect(0);
    assert!((inserted.min.y - top.min.y).abs() <= SAME, "the inserted row takes the top: {inserted:?}, the first row was at {top:?}");
    assert!(log.rect(1).min.y > inserted.min.y, "the old first row follows it");
}

/// A field hosted in a row asks its scroll owner, the collection, to reveal row 25, out of view: the collection takes
/// the reveal in its next pass against that pass's rows, shows the row and scrolls once. Guards the reveal being
/// taken and dropped for want of a view.
#[trial]
fn a_reveal_from_a_hosted_field_scrolls_its_collection_in_the_same_pass() {
    let (log, source) = (Log::new(), Count(30));
    let scroll = Cell::new(ScrollPos::default());
    let offsets = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = scroll.get();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).scrolled(Bind::bound(&mut held)).id_salt("list");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
        });
        scroll.set(held);
        offsets.borrow_mut().push(held.y);
    };
    frames.idle(3, &mut show);
    let view = Rect::from_min_size(ORIGIN, VIEW);
    let first = log.rect(0);
    let row = Rect::from_min_size(first.min + Vec2::new(0.0, 25.0 * ROW_H), first.size());
    assert!(row.min.y >= view.max.y, "row 25 starts out of view");
    let before = scroll.get().y;
    offsets.borrow_mut().clear();
    log.rects.borrow_mut().clear();
    craft_ui::testing::contract::queue_reveal(&frames.ctx, log.id(), row);
    frames.frame(vec![], &mut show);
    let shown = log.rect(25);
    assert!(shown.min.y >= view.min.y - SAME && shown.max.y <= view.max.y + SAME, "row 25 lies in the view in the frame after the reveal: {shown:?}");
    frames.idle(2, &mut show);
    let held: Vec<f64> = std::iter::once(before).chain(offsets.borrow().iter().copied()).collect();
    let changes = held.windows(2).filter(|pair| (pair[0] - pair[1]).abs() > f64::EPSILON).count();
    assert_eq!(changes, 1, "the collection scrolls once for the reveal: {held:?}");
}

/// Input that asks for a row, End in a list its body scrolls and Scroll Into View in a capped list that scrolls itself,
/// scrolls the body around the list to the row. A reset of the body in the pass of the input, before the list or after
/// it, is the newer request: the body stays at the top.
#[trial]
fn a_reset_of_the_body_drops_the_row_reveal_of_the_same_pass() {
    for capped in [false, true] {
        for reset_before in [None, Some(true), Some(false)] {
            let (log, source) = (Log::new(), Count(30));
            let body = Id::unique("body around the list");
            let reset = Cell::new(None);
            let mut frames = Frames::new();
            let mut show = |ui: &mut Ui| {
                if !ui.is_sizing_pass() && reset.get() == Some(true) {
                    reset.set(None);
                    reset_scroll(ui.ctx(), body);
                }
                in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                    Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(body).show(ui, |ui, _| {
                        Block::new(Vec2::new(100.0, VIEW.y - 1.5 * ROW_H)).show(ui);
                        let mut list = Probe::new(SelectMode::Single).id_salt("list");
                        if capped {
                            list.items = list.items.max_rows(5);
                        }
                        log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
                    });
                });
                if !ui.is_sizing_pass() && reset.get() == Some(false) {
                    reset.set(None);
                    reset_scroll(ui.ctx(), body);
                }
            };
            frames.idle(3, &mut show);
            let input = if capped {
                // The lowest row: the tree lists its nodes in no order, and the body shows the first row already.
                let tree = frames.tree();
                let top = |node| tree.bounds_of(node).map_or(f32::NEG_INFINITY, |rect| rect.top());
                let rows = tree.with_role(Role::LIST_ITEM);
                let node = rows.into_iter().max_by(|a, b| top(*a).total_cmp(&top(*b))).expect("the list's rows have nodes");
                access_request_on(AccessActionKind::ScrollIntoView, &Target { node, rect: Rect::NOTHING })
            } else {
                request(&frames.ctx, FocusTarget::Id(log.id()));
                frames.idle(2, &mut show);
                input::key_press(Key::End, Modifiers::NONE)
            };
            assert_eq!(scroll_position(&frames.ctx, body), ScrollPos::default(), "the body starts at the top");
            reset.set(reset_before);
            frames.frame(vec![input], &mut show);
            frames.idle(3, &mut show);
            assert_eq!(reset.get(), None, "the pass made the reset");
            let y = scroll_position(&frames.ctx, body).y;
            assert_eq!(y > 0.0, reset_before.is_none(), "capped {capped}, reset before the list {reset_before:?}: the body is at {y}");
        }
    }
}

/// A reveal of a rect the view already shows moves nothing, so it asks for no second pass: a part that asks every frame
/// (a focused row that keeps itself in view) must not make every frame run twice (egui's "request_discard has been
/// called N frames in a row").
#[trial]
fn a_reveal_of_a_rect_in_view_runs_no_second_pass() {
    let (log, source) = (Log::new(), Count(30));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list");
            log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    frames.idle(3, &mut show);
    let idle = frames.frame(vec![], &mut show);
    let row = log.rect(1);
    for _ in 0..3 {
        craft_ui::testing::contract::queue_reveal(&frames.ctx, log.id(), row);
        let passes = frames.frame(vec![], &mut show);
        assert_eq!(passes, idle, "a reveal of a row in view runs no extra pass");
    }
}

/// Only the rename field's edit menu keeps the rename while the focus is away: with another popup of the field's open,
/// a field that loses the focus ends it.
#[trial]
fn another_popup_of_the_rename_field_does_not_keep_the_rename_without_the_focus() {
    let (log, enter, suggests, words) = (Log::new(), Cell::new(false), Cell::new(false), Words::flat(&["a", "b", "c"]));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut list = Probe::new(SelectMode::Single).id_salt("list").renaming("b", &enter);
            list.suggests = Some(&suggests);
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    let cancelled =
        || log.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Cancel { reason: CancelReason::Blur, .. })));
    frames.idle(3, &mut show);
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    assert!(!cancelled(), "the field holds the focus: {:?}", log.events.borrow());
    suggests.set(true);
    frames.idle(3, &mut show);
    frames.ctx.memory_mut(|memory| {
        if let Some(focused) = memory.focused() {
            memory.surrender_focus(focused);
        }
    });
    frames.idle(3, &mut show);
    assert!(cancelled(), "the rename ends: {:?}", log.events.borrow());
}

/// Enter on a rename field nobody typed in commits the draft the collection proposed, and ends with no event when the
/// draft is the row's own text.
#[trial]
fn enter_on_an_untyped_rename_commits_only_a_proposed_draft() {
    let renamed = |draft: &str| {
        let (log, enter, words) = (Log::new(), Cell::new(false), Words::flat(&["a", "b", "c"]));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let list = Probe::new(SelectMode::Single).id_salt("list").renaming(draft, &enter);
                log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
            });
        };
        frames.idle(3, &mut show);
        request_rename(&frames.ctx, log.id(), &1_usize);
        frames.idle(3, &mut show);
        enter.set(true);
        frames.idle(2, &mut show);
        let commits: Vec<String> = log
            .events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some(after.name.clone()),
                _ => None,
            })
            .collect();
        commits
    };
    assert_eq!(renamed("proposed"), ["proposed"], "Enter accepts the proposed draft");
    assert!(renamed("b").is_empty(), "a draft equal to the row's text reports no commit");
}

/// Replacing an item's displayed text during an open rename does not turn an untouched draft into a rename.
#[trial]
fn a_host_commit_ignores_an_untouched_rename_after_the_label_changes() {
    let (log, enter, changed) = (Log::new(), Cell::new(false), Cell::new(false));
    let before = Words::flat(&["a", "b", "c"]);
    let after = Words::flat(&["a", "translated", "c"]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list").renaming("b", &enter);
            let words = if changed.get() { &after } else { &before };
            log.take(list.show_items(ui, words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    frames.idle(3, &mut show);
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    changed.set(true);
    commit_rename::<usize>(&frames.ctx, log.id());
    frames.idle(3, &mut show);
    assert!(log.events.borrow().iter().all(|event| !matches!(event, CollectionEvent::Rename(EditEvent::Commit { .. }))));
}

/// A rename refused by the validator stays pending on both the host and Enter paths, then commits
/// the retained name once it becomes available without typing it again.
#[trial]
fn refused_rename_commits_the_retained_name_when_the_conflict_clears() {
    for host in [false, true] {
        let (log, typing, conflict, words) = (Log::new(), Typing::new(), Cell::new(true), Words::flat(&["a", "b", "c"]));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let draft = if host { "taken" } else { "b" };
                let list = Probe::new(SelectMode::Single).id_salt("list").typing(draft, &typing).rename_conflict(&conflict);
                log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
            });
        };
        let commits = || {
            log.events
                .borrow()
                .iter()
                .filter_map(|event| match event {
                    CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some(after.name.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        frames.idle(3, &mut show);
        request_rename(&frames.ctx, log.id(), &1_usize);
        frames.idle(3, &mut show);
        if host {
            commit_rename::<usize>(&frames.ctx, log.id());
            request_rename(&frames.ctx, log.id(), &2_usize);
        } else {
            typing.press(Some("taken"), false);
        }
        frames.idle(3, &mut show);
        assert!(commits().is_empty(), "the conflicting name cannot commit");
        let shown = typing.shown.get();
        frames.idle(2, &mut show);
        assert!(typing.shown.get() > shown, "the refused rename stays open");
        conflict.set(false);
        typing.press(None, false);
        frames.idle(3, &mut show);
        assert_eq!(commits(), ["taken"], "the retained name commits without retyping");
        let starts = log.events.borrow().iter().filter(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { .. }))).count();
        assert_eq!(starts, 1, "a refused host commit discards the paired start");
    }
}

/// A validator may reject a name that is already displayed by a row, but Enter on its unchanged draft
/// ends the rename without an edit.
#[trial]
fn unchanged_rename_ends_even_when_its_name_conflicts() {
    for host in [false, true] {
        let (log, typing, conflict, words) = (Log::new(), Typing::new(), Cell::new(true), Words::flat(&["a", "taken", "c"]));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let list = Probe::new(SelectMode::Single).id_salt("list").typing("taken", &typing).rename_conflict(&conflict);
                log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
            });
        };
        frames.idle(3, &mut show);
        request_rename(&frames.ctx, log.id(), &1_usize);
        frames.idle(3, &mut show);
        if host {
            commit_rename::<usize>(&frames.ctx, log.id());
        } else {
            typing.press(None, false);
        }
        frames.idle(3, &mut show);
        assert!(log.events.borrow().iter().all(|event| !matches!(event, CollectionEvent::Rename(EditEvent::Commit { .. }))));
        let shown = typing.shown.get();
        frames.idle(2, &mut show);
        assert_eq!(typing.shown.get(), shown, "the unchanged rename ends");
    }
}

/// Guards `request_rename` keeping a pending `commit_rename`: a host that commits the open rename and starts another
/// in the same pass keeps the typed name, and the new rename opens after the commit.
#[trial]
fn a_commit_then_a_start_in_one_pass_keeps_the_typed_name() {
    let (log, enter, words) = (Log::new(), Cell::new(false), Words::flat(&["a", "b", "c"]));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list").renaming("proposed", &enter);
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    frames.idle(3, &mut show);
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    commit_rename::<usize>(&frames.ctx, log.id());
    request_rename(&frames.ctx, log.id(), &2_usize);
    frames.idle(3, &mut show);
    let renames: Vec<String> = log
        .events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Begin { .. }) => Some("begin".to_owned()),
            CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some(format!("commit {} {}", after.key, after.name)),
            CollectionEvent::Rename(EditEvent::Cancel { .. }) => Some("cancel".to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(renames, ["begin", "commit 1 proposed", "begin"], "the first rename commits its name, then the second opens");
}

/// Shift+Enter in a rename field applies the name as a commit and the rename goes on, each Shift+Enter its own gesture;
/// plain Enter commits and ends it. The proposed draft does the same with Shift.
#[trial]
fn shift_enter_applies_a_rename_and_keeps_the_field_open() {
    let (log, typing, words) = (Log::new(), Typing::new(), Words::flat(&["a", "b", "c"]));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list").typing("proposed", &typing);
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    let commits = || -> Vec<(GestureId, String)> {
        log.events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Rename(EditEvent::Commit { id, after, .. }) => Some((*id, after.name.clone())),
                _ => None,
            })
            .collect()
    };
    frames.idle(3, &mut show);
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    assert!(typing.shown.get() > 0, "the rename shows its editor");

    typing.press(Some("one"), true);
    frames.frame(vec![], &mut show);
    assert_eq!(commits().iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>(), ["one"], "Shift+Enter reports the typed name once");
    let shown = typing.shown.get();
    frames.idle(2, &mut show);
    assert!(typing.shown.get() > shown, "the rename goes on: the editor shows in the next passes");
    assert_eq!(commits().len(), 1, "an idle pass reports nothing more");

    typing.press(Some("two"), true);
    frames.frame(vec![], &mut show);
    let applied = commits();
    assert_eq!(applied.len(), 2, "a second Shift+Enter is a second commit");
    assert_ne!(applied[0].0, applied[1].0, "each is its own gesture, so its own undo step");

    typing.press(Some("three"), false);
    frames.frame(vec![], &mut show);
    assert_eq!(commits().len(), 3, "plain Enter commits");
    let shown = typing.shown.get();
    frames.idle(2, &mut show);
    assert_eq!(typing.shown.get(), shown, "and ends the rename");

    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    typing.press(None, true);
    frames.frame(vec![], &mut show);
    assert_eq!(commits().last().map(|(_, name)| name.as_str()), Some("proposed"), "Shift+Enter on a proposed draft commits it");
    let shown = typing.shown.get();
    frames.idle(2, &mut show);
    assert!(typing.shown.get() > shown, "and keeps the rename going");
}

/// A rename that goes on after Shift+Enter begins at the first change of its name, once and with the gesture that its
/// commit has, and an unchanged name begins nothing.
#[trial]
fn a_rename_that_goes_on_begins_when_its_name_changes() {
    let (log, typing, words) = (Log::new(), Typing::new(), Words::flat(&["a", "b", "c"]));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list").typing("proposed", &typing);
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    let renames = || -> Vec<(GestureId, String)> {
        log.events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Rename(EditEvent::Begin { id, before: Mixed::Same(before), .. }) => Some((*id, format!("begin {}", before.name))),
                CollectionEvent::Rename(EditEvent::Commit { id, after, .. }) => Some((*id, format!("commit {}", after.name))),
                _ => None,
            })
            .collect()
    };
    frames.idle(3, &mut show);
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    typing.press(Some("one"), true);
    frames.frame(vec![], &mut show);
    frames.idle(3, &mut show);
    typing.press(None, true);
    frames.frame(vec![], &mut show);
    frames.idle(3, &mut show);
    assert_eq!(renames().len(), 2, "going on with the applied name begins nothing: {:?}", renames());

    typing.press(Some("two"), false);
    frames.frame(vec![], &mut show);
    frames.idle(3, &mut show);
    let seen = renames();
    let names: Vec<&str> = seen.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["begin proposed", "commit one", "begin one", "commit two"], "the changed name begins, then commits");
    assert_eq!(seen[2].0, seen[3].0, "both have the gesture of the rename that went on");
    assert_ne!(seen[0].0, seen[2].0, "which is not the first one's");
}

/// The renaming list's view: its rows, its log and its Enter, which the trial reads.
#[derive(craft_ui::contract::MemoProps)]
struct RenamingPanel {}

thread_local! {
    /// The log, Enter and rows the renaming panel shows: a memoized view's props are plain data.
    static RENAMING_PANEL: Cell<Option<(&'static Log, &'static Cell<bool>, &'static Words)>> = const { Cell::new(None) };
}

fn renaming_panel(_: &mut RenamingPanel, ui: &mut Ui) {
    let Some((log, enter, words)) = RENAMING_PANEL.with(Cell::get) else { return };
    let list = Probe::new(SelectMode::Single).id_salt("list").renaming("b", enter);
    log.take(list.show_items(ui, words, &mut |key, _| ProbeRow::new(*key, log)));
}

/// A rename requested from outside a settled memoized view (a docked panel's body) runs the view, so its collection
/// takes the request and opens the rename field.
#[trial]
fn a_rename_request_runs_the_settled_view_of_its_collection() {
    use craft_ui::contract::MemoView;
    let log = Log::new();
    let enter: &'static Cell<bool> = Box::leak(Box::new(Cell::new(false)));
    let words: &'static Words = Box::leak(Box::new(Words::flat(&["a", "b", "c"])));
    RENAMING_PANEL.with(|panel| panel.set(Some((log, enter, words))));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            MemoView::new("panel", RenamingPanel {}, renaming_panel).show(ui);
        });
    };
    frames.idle(30, &mut show);
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    let begun = log.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { .. })));
    assert!(begun, "the settled view ran and its collection opened the requested rename");
}

/// A memoized view that shows a list of auto rows.
#[derive(craft_ui::contract::MemoProps)]
struct AutoRowsPanel {
    rows: usize,
}

thread_local! {
    /// The log of the auto rows panel's list, and how many times the panel ran.
    static AUTO_ROWS_PANEL: Cell<(Option<&'static Log>, usize)> = const { Cell::new((None, 0)) };
}

fn auto_rows_panel(props: &mut AutoRowsPanel, ui: &mut Ui) {
    let (Some(log), runs) = AUTO_ROWS_PANEL.with(Cell::get) else { return };
    AUTO_ROWS_PANEL.with(|panel| panel.set((Some(log), runs + 1)));
    let list = Probe::new(SelectMode::Single).auto().id_salt("list");
    log.take(list.show_items(ui, &Count(props.rows), &mut |key, _| ProbeRow::new(*key, log)));
}

/// A list in a settled memoized view does not run while the view replays. It shows, so it keeps the heights of its rows
/// however many scroll areas leave the screen beside it.
#[trial]
fn a_list_in_a_settled_view_keeps_its_measured_rows_while_tabs_change() {
    use craft_ui::contract::{ContainerProps, Lazy, MemoView, Scroll, ShowContainer as _};
    use craft_ui::testing::memory::kept_by_id;
    AUTO_ROWS_PANEL.with(|panel| panel.set((Some(Log::new()), 0)));
    let tab = Cell::new(0_usize);
    let mut frames = Frames::new();
    // The audit would run the panel again in place of each replay.
    craft_ui::testing::audit_replays(&frames.ctx, false);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            MemoView::new("panel", AutoRowsPanel { rows: 6 }, auto_rows_panel).show(ui);
        });
        let below = Rect::from_min_size(ORIGIN + Vec2::new(0.0, VIEW.y), VIEW);
        in_region(ui, below, |ui| {
            let body = craft_ui_test_kit::body::Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt(("tab", tab.get()));
            body.show(ui, |ui, _| Lazy::new("row", 10.0).show(ui, |_| ()));
        });
    };
    frames.idle(30, &mut show);
    let (before, runs) = (kept_by_id(&frames.ctx), AUTO_ROWS_PANEL.with(Cell::get).1);
    for next in 1..80 {
        tab.set(next);
        frames.idle(2, &mut show);
    }
    let after = kept_by_id(&frames.ctx);
    assert_eq!(AUTO_ROWS_PANEL.with(Cell::get).1, runs, "the panel replays while the tabs change");
    assert!((20..60).contains(&after.scroll_areas), "the first tabs left are gone: {after:?}");
    // Each tab has one scroll area and one child, so the rest are the panel, its list and the list's rows.
    let beside_tabs = |kept: craft_ui::testing::memory::KeptById| kept.children - kept.scroll_areas;
    assert_eq!(beside_tabs(after), beside_tabs(before), "the list keeps its rows: {after:?} after {before:?}");
}

#[trial]
fn an_empty_list_in_a_replayed_view_leaves_no_scroll_area_record() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::memory::kept_by_id;
    AUTO_ROWS_PANEL.set((Some(Log::new()), 0));
    let mut frames = Frames::new();
    craft_ui::testing::audit_replays(&frames.ctx, false);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            MemoView::new("panel", AutoRowsPanel { rows: 0 }, auto_rows_panel).show(ui);
        });
    };
    frames.idle(30, &mut show);
    let runs = AUTO_ROWS_PANEL.get().1;
    frames.idle(2, &mut show);
    assert!(runs > 0 && AUTO_ROWS_PANEL.get().1 == runs, "the panel replays");
    assert_eq!(kept_by_id(&frames.ctx).scroll_areas, 0, "the empty list has no scroll area record");
}

/// A rename whose item leaves the source (here, the source shrinks past it) ends once with a removed cancel and writes
/// nothing: the draft is not committed, and the rename does not open again with the old draft.
#[trial]
fn a_rename_whose_item_leaves_the_source_ends_with_a_removed_cancel() {
    let (log, enter, shrunk) = (Log::new(), Cell::new(false), Cell::new(false));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let words = if shrunk.get() { Words::flat(&["a"]) } else { Words::flat(&["a", "b", "c"]) };
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = Probe::new(SelectMode::Single).id_salt("list").renaming("proposed", &enter);
            log.take(list.show_items(ui, &words, &mut |key, _| ProbeRow::new(*key, log)));
        });
    };
    frames.idle(3, &mut show);
    request_rename(&frames.ctx, log.id(), &1_usize);
    frames.idle(3, &mut show);
    let ends = |log: &Log| -> Vec<&'static str> {
        log.events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Rename(EditEvent::Begin { .. }) => Some("begin"),
                CollectionEvent::Rename(EditEvent::Commit { .. }) => Some("commit"),
                CollectionEvent::Rename(EditEvent::Cancel { reason: CancelReason::Removed, .. }) => Some("removed"),
                CollectionEvent::Rename(EditEvent::Cancel { .. }) => Some("cancel"),
                _ => None,
            })
            .collect()
    };
    assert_eq!(ends(log), ["begin"], "the rename is open");
    shrunk.set(true);
    frames.idle(3, &mut show);
    assert_eq!(ends(log), ["begin", "removed"], "the rename ended once, with a removed cancel and no commit");
    enter.set(true);
    frames.idle(3, &mut show);
    assert_eq!(ends(log), ["begin", "removed"], "nothing more is written after the item left");
}

/// A body that owns a view rather than a scroll area, as a canvas does.
#[derive(craft_ui::contract::Component)]
#[component(container, unregistered)]
struct ViewBody {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for ViewBody {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: ViewBodyStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Self::Output {
        cx.response.clone()
    }
}

impl craft_ui::contract::Container for ViewBody {}

/// Focus that arrives on a list in a canvas-like body asks for no pan of that view, whether the list is capped or not.
/// A key move in the list does.
#[trial]
fn focus_on_a_list_in_a_view_does_not_pan_the_view() {
    for capped in [false, true] {
        let (log, source) = (Log::new(), Count(30));
        let view = Cell::new(None);
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let body = ViewBody { common: Common::new(), props: ContainerProps::new().scroll_owner(true) };
            let shown = body.show_at(ui, Rect::from_min_size(ORIGIN, VIEW), |ui, _| {
                let mut list = Probe::new(SelectMode::Single).id_salt("list");
                if capped {
                    list.items = list.items.max_rows(5);
                }
                log.take(list.show_items(ui, &source, &mut |key, _| ProbeRow::new(*key, log)));
            });
            view.set(Some(shown.output.id));
        };
        frames.idle(3, &mut show);
        let view = view.get().expect("the view ran");
        request(&frames.ctx, FocusTarget::Id(log.id()));
        frames.idle(3, &mut show);
        assert!(is_focused(&frames.ctx, log.id()), "capped {capped}: the list has the focus");
        assert_eq!(take_reveal(&frames.ctx, view), None, "capped {capped}: the focus asks for no pan");
        press(&mut frames, Key::End, Modifiers::NONE, &mut show);
        assert!(take_reveal(&frames.ctx, view).is_some(), "capped {capped}: the key move asks for its row");
    }
}

/// An ordinary collection inside a canvas-like body leaves the wheel to that view; its shown rows keep
/// the view owner so nested controls/collections remain in document scope. An explicitly capped list instead
/// gives its rows its own scroll owner.
#[trial]
fn uncapped_collection_rows_keep_the_containing_view_owner() {
    use craft_ui::contract::ShowContainer as _;
    let owner: &'static Cell<Option<Id>> = Box::leak(Box::new(Cell::new(None)));
    let capped = Cell::new(false);
    let view_id = Cell::new(None);
    let list_id = Cell::new(None);
    let words = Words::flat(&["One", "Two"]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let shown = ViewBody { common: Common::new(), props: ContainerProps::new().scroll_owner(true) }.show_at(
            ui,
            Rect::from_min_size(ORIGIN, VIEW),
            |ui, _| {
                let list = List::new(SelectMode::Single);
                let list = if capped.get() { list.rows(1, Some(1)) } else { list };
                let out = list.show_items(ui, &words, &mut |_, _| super::kit::Row::new().record_scroll_owner(owner));
                list_id.set(Some(out.response.id));
            },
        );
        view_id.set(Some(shown.output.id));
    };
    frames.idle(3, &mut show);
    assert!(view_id.get().is_some() && list_id.get().is_some());
    assert_ne!(view_id.get(), list_id.get());
    assert_eq!(owner.get(), view_id.get(), "uncapped rows keep the containing view");
    capped.set(true);
    frames.idle(3, &mut show);
    assert_eq!(owner.get(), list_id.get(), "capped rows use the list's owner");
}
