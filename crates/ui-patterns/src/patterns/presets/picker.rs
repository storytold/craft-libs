//! `PresetPicker`: a closed field that shows the current preset and opens a `PresetBrowser` in a popover.
//!
//! The closed field is a `SelectFace` over the field well, as `Select` shows it; the popover is a `Popover` container
//! with the browser. A pick sets the value and closes. A host can put content above the browser (`head`), keep the popover open on a click
//! (`keep_open`), give the browser a footer, set how far the thumbnails zoom, hold the open state itself (`opened`),
//! open the popover at a point without the field (`at`) and let the user resize it (`resizable`).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::sync::Arc;

use super::browser::{BrowserBand, BrowserTools, PresetBrowser, TipFn};
use super::event::{PresetEvent, PresetOutput};
use super::footer::PresetFooterOptions;
use super::model::{CellShape, PresetListStyle, PresetRow, PresetRowMenu};
use super::source::PresetSource;
use super::state::{DefaultOpen, PresetState, PresetView};
use super::words::PresetWords;
use crate::buttons::IconButton;
use crate::contract::overlay::{Anchor, OverlayFit, Place};
use crate::contract::{
    Access, Bind, BindMut, BodyCx, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, MemoProps, Outcome, PaintUi, PartsCx,
    Pointer as _, Props as _, Remember as _, Role, SaveKey, Show as _, ShowContainer as _, Tooltip, WordSetCx as _,
};
use crate::layout_components::Stack;
use crate::list::ThumbSize;
use crate::patterns::form_dialogs::ParamDialogWords;
use crate::pickers::{FaceKind, SelectFace};
use crate::popover::Popover;
use crate::primitives::FacePaint;
use crate::runtime::env::{Env, EnvView, Label};
use crate::runtime::focus::Initial;
use crate::runtime::memory::StageAccess;
use crate::runtime::overlay::CloseReason;
use crate::style::{ComponentStyle, FocusLook, StyleCx, SurfaceLook, UiTokens};
use crate::tile_grid::{CaptionPlace, TileZoom};
use craft_behavior::overlay::{Align, MinWidth, Side};
use craft_behavior::{
    EditEvent, EditEvents, HitLevel, HitPriority, IconId, Intent, Metrics, Mixed, NumberCodec, PartKey, PressPhase, Selection, Sense, Value,
};
use craft_keymap::Mods;
use egui::{Pos2, Rect, Response, Ui, Vec2};
use std::hash::Hash;
use std::ops::RangeInclusive;

/// The space between the point and the near edge of a picker opened at it (`open_at`).
const POINT_GAP: f32 = 8.0;

/// Where a picker opened at a point (`PresetPicker::at`) sits: after the point in reading order, `POINT_GAP` from it, its top at the point's
/// height, moved up only as far as the window needs. It never covers the point: where the gap would put it over the
/// point (it took the other side at the window's edge), it stays without the gap.
fn at_point_place(at: Pos2, rtl: bool) -> Place {
    let gap = if rtl { -POINT_GAP } else { POINT_GAP };
    Place::anchored(Anchor::Point(at), Side::End, Align::Start).offset(Vec2::new(gap, 0.0)).clear_of(Rect::from_min_max(at, at))
}

/// The face under the whole field.
const FACE: PartKey = PartKey::new("face");
/// The thumbnail of the face, when it asks for an editor instead of opening the list.
const THUMB: PartKey = PartKey::new("thumb");
/// A card's clear part, at the reading end.
const CLEAR: PartKey = PartKey::new("clear");
/// A card's reset part, before the clear part.
const RESET: PartKey = PartKey::new("reset");

type PickerHeadFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// The content a host puts above the browser in the popover.
pub struct PickerHead<'a>(PickerHeadFn<'a>);

impl<'a> PickerHead<'a> {
    /// The head that runs `content`.
    pub fn new(content: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        PickerHead(Box::new(content))
    }
}

/// What the closed field shows of the current preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PickerField {
    /// The thumbnail alone; the name when the preset has no thumbnail, and an empty thumbnail
    /// with no preset or a mixed value.
    #[default]
    Thumbnail,
    /// The name alone.
    Name,
    /// The thumbnail, then the name.
    ThumbnailAndName,
    /// A compact chip that sits on a bar's line: a small thumbnail over the caption, the dropdown arrow beside them,
    /// on no field well (the hover fill shows under the pointer and while the presets are open). A brush preset's tip
    /// over its size in an options bar.
    Chip,
    /// A slot card: the thumbnail and name with the host's clear and reset end parts.
    Card,
}

/// The style of a preset picker's field: the field well and the focus edge; the face carries the padding.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PresetPickerStyle {
    /// The field well.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// No padding of its own: the face carries the field's.
    #[style(metrics)]
    #[style(closed = "the face over the whole field carries the field's padding and size")]
    metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
}

/// What a preset picker reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the picker's events"]
pub struct PresetPickerOutput<K> {
    /// The field's response and the edit of its value, with the popover's picks.
    pub edit: EditResponse<Option<K>>,
    /// The preset picked in this pass, which the binding now holds.
    pub picked: Option<K>,
    /// What the browser in the popover reported besides the pick and the open groups: renames, deletes, the
    /// context menu's rows and the footer's buttons.
    pub events: Vec<PresetEvent<K>>,
    /// The pick closed the popover (a double click or Enter); false for a click while `keep_open` holds it open.
    pub closed: bool,
    /// How the popover closed in this pass (a pick is `Activated`, Escape is `Escape`); `None` while it stays open
    /// or stays closed.
    pub closed_as: Option<CloseReason>,
    /// Whether the popover is open after this pass.
    pub open: bool,
    /// The thumbnail of the face was activated (with `edit_face`, by click or keyboard): the host opens its editor.
    pub edit_requested: bool,
    /// The index, among the `action_rows`, of the row chosen in this pass; the popover has closed.
    pub action: Option<usize>,
    /// The modifiers the pick carried; `Mods::NONE` when nothing was picked.
    pub mods: Mods,
    /// The clear part of a [`PickerField::Card`] was activated in this pass.
    pub cleared: bool,
    /// The reset part of a [`PickerField::Card`] was activated in this pass.
    pub reset: bool,
}

impl<K: Clone> PresetPickerOutput<K> {
    /// The output lifted to another key type: `edit` through `EditResponse::map`, `picked` through `and_then`, the
    /// events through [`PresetEvent::map_keys`]. Events whose keys do not map are dropped; the other fields are copied.
    pub fn map_keys<U>(self, f: impl Fn(K) -> Option<U>) -> PresetPickerOutput<U> {
        let f = &f;
        PresetPickerOutput {
            edit: self.edit.map(|value: Option<K>| value.and_then(f)),
            picked: self.picked.and_then(f),
            events: self.events.into_iter().filter_map(|event| event.map_keys(f)).collect(),
            closed: self.closed,
            closed_as: self.closed_as,
            open: self.open,
            edit_requested: self.edit_requested,
            action: self.action,
            mods: self.mods,
            cleared: self.cleared,
            reset: self.reset,
        }
    }
}

impl<K: Value> Outcome for PresetPickerOutput<K> {
    type Value = Option<K>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// A field that shows the current preset and opens its presets. A click, Enter, Space or Alt+Down opens the popover
/// with the browser; a click or Enter picks a preset and closes, and Escape closes and keeps the value.
///
/// - **Value.** The binding holds the picked preset's key, or none while the value is no preset of `rows`; the field
///   then shows `placeholder`, "Custom" by default.
/// - **State.** `state` is the browser's view settings; bind it with `Bind::bound`.
/// - **Thumbnails.** Each row's `preview` paints its thumbnail, in the field and in the browser. When no preset has a
///   `preview` and the source paints no thumbnails, the browser lists the names with no thumbnail slots, whatever
///   `view` says.
/// - **Popover.** A `Popover` container: it hangs from the field, as tall as its presets up to a dropdown's share of
///   the window (a select's list), or from a point with [`at`](Self::at) and [`opened`](Self::opened). Each time it
///   opens its search is empty and the current preset is scrolled into view, and with
///   [`resizable`](Self::resizable) its edge grips resize it and the size is saved. It opens with the focus
///   in the toolbar's search field, so typing filters the presets; without one, on its first stop. Escape in the
///   search field closes the popover too, text or not, and the next opening starts with an empty search.
///
/// ```ignore
/// let out = PresetPicker::new("Contour", Bind::bound(&mut shape), &rows, Bind::bound(&mut state)).field(PickerField::ThumbnailAndName).show(ui);
/// ```
#[derive(crate::contract::Pattern, crate::contract::Props)]
#[pattern(probe(PresetPicker<'static, u32>))]
pub struct PresetPicker<'a, K: Value + Eq + Hash + MemoProps + 'static> {
    label: Label,
    value: Bind<'a, Option<K>>,
    source: &'a PresetSource<'a, K>,
    state: Bind<'a, PresetState<K>>,
    /// What the closed field shows.
    #[prop]
    field: PickerField,
    /// The shape of the browser's tiles.
    #[prop]
    cell_shape: CellShape,
    /// How the browser shows the presets.
    #[prop]
    view: PresetView,
    /// How the browser's list view shows its rows (`PresetBrowser::list_style`).
    #[prop]
    list_style: PresetListStyle,
    /// The list view's rows flow into cells `aspect` times as wide as a row is high once the popover is as wide as two
    /// of them, groups and all (`PresetBrowser::list_columns` with `grouped_columns`): a wider popover or a smaller
    /// thumbnail shows more columns.
    #[prop(quantity = "aspect ratio: a cell's width over the row height")]
    list_columns: Option<f32>,
    /// Which groups of the browser are open before the user toggles any.
    #[prop]
    default_open: DefaultOpen,
    /// The browser in the popover (on by default); off, the popover shows only `head`, with no browser, toolbar or
    /// footer.
    #[prop]
    browser: bool,
    /// A row above the presets with the search field.
    #[prop]
    toolbar: bool,
    /// The search field in the toolbar; off, the toolbar keeps the host's tools and the search is cleared.
    #[prop]
    search: bool,
    /// The host's controls at the reading end of the browser's toolbar.
    #[prop(func = "FnMut(&mut Ui)")]
    tools: Option<BrowserTools<'a>>,
    /// The host's content between the browser's toolbar and its presets, whose events join the browser's (a pick
    /// there picks as a pick of a preset does).
    #[prop(func = "FnMut(&mut Ui) -> Vec<PresetEvent<K>>")]
    band: Option<BrowserBand<'a, K>>,
    /// The id of the browser in the popover, which `PresetBrowser::request_rename` names: a host that starts a rename
    /// from its own control (a menu's Rename) gives one.
    #[prop]
    browser_id: Option<egui::Id>,
    /// Whether a secondary click or the context-menu key opens the browser's row menu.
    #[prop]
    row_menu: PresetRowMenu,
    /// Paints the tip that shows on hover over a tile or row of the picker's browser.
    #[prop(boxed = "Fn(&mut Ui, &K) + 'a")]
    tip: Option<TipFn<'a, K>>,
    /// Shown, muted, while the value is no preset of the rows.
    #[prop(into)]
    placeholder: Option<Label>,
    /// Shown instead of the current preset's name.
    #[prop(into)]
    display_name: Option<Label>,
    /// A short line under the field's thumbnail (a brush's current size).
    #[prop(into)]
    caption: Option<Label>,
    /// The range and decimal places of the number `caption` shows (a brush's least and largest size, whole), written
    /// as [`NumberCodec`] writes plain numbers. The field holds the widest number of the range as a number field does
    /// ([`NumberCodec::widest`], tabular figures), so a caption that follows a dragged value moves nothing beside the
    /// field.
    #[prop]
    caption_range: Option<(RangeInclusive<f64>, usize)>,
    /// The field's tooltip.
    #[prop(into)]
    tooltip: Option<Tooltip>,
    /// Content above the browser in the popover.
    #[prop(func = "FnMut(&mut Ui, &mut BodyCx<'_>)")]
    head: Option<PickerHead<'a>>,
    /// A click on a preset picks it and keeps the popover open; a double click or Enter picks it and closes.
    #[prop(flag)]
    keep_open: bool,
    /// Close after a focused field commits with Enter and leaves the submit intent available.
    #[prop]
    close_on_enter: bool,
    /// A flag the host's `head` sets to close the popover in that pass (as a pick does); the picker clears it.
    #[prop]
    close_flag: Option<&'a std::cell::Cell<bool>>,
    /// The popover stays open under a modal layer opened above it (`Popover::stays_under_modal`): a range alert its
    /// head's field raised shows over it, and it is still open after OK.
    #[prop(flag)]
    stays_under_modal: bool,
    /// The browser's footer.
    #[prop]
    footer: Option<PresetFooterOptions<'a>>,
    /// The zoom the thumbnails span and how it steps; the footer's slider uses the same.
    #[prop]
    thumb_range: TileZoom,
    /// The thumbnail of the closed field asks the host for an editor (`PresetPickerOutput::edit_requested`) and the
    /// rest of the field opens the list.
    #[prop(flag)]
    edit_face: bool,
    action_rows: Vec<Label>,
    /// A row with this name after the presets and the action rows, below a divider, listed only while the value is no
    /// preset of the source's rows (`None`, or a key of no row; not a mixed value) and then shown as the chosen row;
    /// choosing it closes the popover and changes nothing. A search that matches no preset hides it, unless the host
    /// has action rows.
    #[prop(into, must_use)]
    unmatched_row: Option<Label>,
    /// Paints the thumbnail of the closed field in place of the picked preset's `preview`, whatever is picked: the
    /// value the host holds when it is more than a preset (a brush's current tip). Without it the field shows the
    /// picked preset's preview.
    #[prop]
    face_thumb: Option<FacePaint>,
    /// Paints the card's picture when the bound value matches no listed item; without it such a value shows the
    /// empty well.
    #[prop]
    value_face: Option<FacePaint>,
    /// The side of the closed field's thumbnail in place of `size.thumb.sm`, or of `size.icon.sm` on a chip field
    /// (`SelectFace::thumb_size`): a field whose picture is the point of the pick, such as a pattern's tile.
    #[prop]
    face_thumb_size: Option<ThumbSize>,
    /// The columns of the popover's grid: the popover is as wide as this many tiles, at least its field.
    #[prop]
    columns: u16,
    /// Edge grips resize the popover, and the size the user leaves it at is saved under this key.
    #[prop]
    resizable: Option<SaveKey>,
    /// The grid's caption place in the popover's browser; `None` keeps the browser's rule.
    #[prop]
    caption_place: Option<CaptionPlace>,
    /// The most rows the popover's browser shows before it scrolls.
    #[prop]
    max_rows: Option<u16>,
    /// While the user searches, the popover keeps the size it had before: it stays where it is as fewer presets match
    /// (off by default, where it is as tall as the matches).
    #[prop]
    steady_search: bool,
    /// Whether the popover scrolls the current preset into view as it opens (on by default); off, it opens at the
    /// top of the presets, for a value that is a default the user rarely comes back to.
    #[prop]
    reveal_current: bool,
    /// Scrolls this preset into view in the open popover, once: give it for one pass (a preset just made). A preset
    /// inside a closed group or left out by the search does not show.
    #[prop]
    reveal: Option<K>,
    /// The one open-state binding: a host `true` opens the popover this pass and every close writes `false`; unbound,
    /// the picker keeps its own open state.
    #[prop]
    opened: Option<Bind<'a, bool>>,
    /// Places the popover at a point in the parent's layer space, and shows no field; the open state goes
    /// through [`opened`](Self::opened). The popover sits just after the point in reading order, its top at the
    /// point's height, and moves up only as far as the window needs.
    #[prop]
    at: Option<Pos2>,
    /// Makes the popover at least this many points wide: a picker placed with [`at`](Self::at) under a toolbar hangs at
    /// the toolbar's width. A browser wider than that keeps its own width.
    #[prop(must_use, quantity = "points, the width of the host's toolbar")]
    width: Option<f32>,
    /// A line of detail text on the card face.
    #[prop(into)]
    detail: Option<Label>,
    /// Adds the card's clear part under this name; its activation sets `cleared` and neither opens the popover nor changes
    /// the value.
    #[prop(into)]
    clear_part: Option<Label>,
    /// Adds the card's reset part, enabled while the value is `true` (the value differs from its default); its
    /// activation sets `reset`.
    #[prop]
    reset_part: Option<bool>,
    /// The size a resizable popover opens with while no size is saved, and the popover hangs centred under its field
    /// instead of from the field's start edge. Its end edge resizes it too: the start edge stays put while the user
    /// resizes, and the next opening centres it again at the new size.
    #[prop(quantity = "points")]
    centered_size: Option<Vec2>,
    /// How the closed field takes its width, over the form's (a field that fills its cell where the form fills its
    /// selects): `Sizing::Content` keeps it as wide as its widest preset name, so the buttons after it in a narrow row
    /// keep their line (FilmCraft's Label Color Presets).
    #[prop]
    face_sizing: Option<crate::contract::Sizing>,
    /// Names the picker field for automation.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
}

/// The picker's own memory: the popover's open state (without `opened`), whether it was open after the last pass,
/// which tells the pass that opens it, and the least height of the field's dropdown (`Overlay::cap_floor`) that keeps
/// a row of presets in view, from the last pass.
#[derive(Clone, Default)]
struct Session {
    open: bool,
    was_open: bool,
    floor: Option<f32>,
    /// The popover's size when it last showed its presets unsearched in this opening (`steady_search`).
    unsearched: Option<Vec2>,
}

impl<'a, K: Value + Eq + Hash + MemoProps + 'static> PresetPicker<'a, K> {
    /// A picker with the same settings that borrows this one, so a composite whose body runs more than once in a
    /// pass (a wrapping row measures before it shows) shows a fresh picker in each run, as [`Bind::reborrowed`]
    /// hands on a binding. Bindings and the host's closures are borrowed; the rest is copied.
    pub fn reborrowed(&mut self) -> PresetPicker<'_, K> {
        PresetPicker {
            label: self.label.clone(),
            value: self.value.reborrowed(),
            source: self.source,
            state: self.state.reborrowed(),
            field: self.field,
            cell_shape: self.cell_shape,
            view: self.view,
            list_style: self.list_style,
            list_columns: self.list_columns,
            default_open: self.default_open,
            browser: self.browser,
            toolbar: self.toolbar,
            search: self.search,
            tools: self.tools.as_mut().map(|tools| BrowserTools::new(move |ui| tools.show(ui))),
            band: self.band.as_mut().map(|band| BrowserBand::new(move |ui| band.show(ui))),
            browser_id: self.browser_id,
            row_menu: self.row_menu,
            tip: self.tip.as_deref().map(|tip| Box::new(move |ui: &mut Ui, key: &K| tip(ui, key)) as TipFn<'_, K>),
            placeholder: self.placeholder.clone(),
            display_name: self.display_name.clone(),
            caption: self.caption.clone(),
            caption_range: self.caption_range.clone(),
            tooltip: self.tooltip.clone(),
            head: self.head.as_mut().map(|head| PickerHead::new(move |ui, body| (head.0)(ui, body))),
            keep_open: self.keep_open,
            close_on_enter: self.close_on_enter,
            close_flag: self.close_flag,
            stays_under_modal: self.stays_under_modal,
            footer: self.footer.clone(),
            thumb_range: self.thumb_range,
            edit_face: self.edit_face,
            action_rows: self.action_rows.clone(),
            unmatched_row: self.unmatched_row.clone(),
            face_thumb: self.face_thumb.clone(),
            value_face: self.value_face.clone(),
            face_thumb_size: self.face_thumb_size,
            columns: self.columns,
            resizable: self.resizable.clone(),
            caption_place: self.caption_place,
            max_rows: self.max_rows,
            steady_search: self.steady_search,
            reveal_current: self.reveal_current,
            reveal: self.reveal.clone(),
            opened: self.opened.as_mut().map(|open| open.reborrowed()),
            at: self.at,
            width: self.width,
            detail: self.detail.clone(),
            clear_part: self.clear_part.clone(),
            reset_part: self.reset_part,
            centered_size: self.centered_size,
            face_sizing: self.face_sizing,
            automation_key: self.automation_key.clone(),
        }
    }

    /// Rows after the presets, below a divider; choosing one sets [`PresetPickerOutput::action`] to its index and closes.
    #[must_use]
    pub fn action_rows(mut self, rows: impl IntoIterator<Item = Label>) -> Self {
        self.action_rows = rows.into_iter().collect();
        self
    }

    /// A picker of patterns, built as [`new`](PresetPicker::new) is: the face shows the picked pattern's tile.
    pub fn pattern(label: impl Into<Label>, value: Bind<'a, Option<K>>, source: &'a PresetSource<'a, K>, state: Bind<'a, PresetState<K>>) -> Self {
        Self::new(label, value, source, state).field(PickerField::Thumbnail).cell_shape(CellShape::Square)
    }

    /// A picker named `label` over `value`, choosing among the presets of `source`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, Option<K>>, source: &'a PresetSource<'a, K>, state: Bind<'a, PresetState<K>>) -> Self {
        PresetPicker {
            label: label.into(),
            value,
            source,
            state,
            field: PickerField::default(),
            cell_shape: CellShape::default(),
            view: PresetView::Grid,
            list_style: PresetListStyle::Zoom,
            list_columns: None,
            default_open: DefaultOpen::All,
            browser: true,
            toolbar: false,
            search: true,
            tools: None,
            band: None,
            browser_id: None,
            row_menu: PresetRowMenu::Standard,
            tip: None,
            placeholder: None,
            display_name: None,
            caption: None,
            caption_range: None,
            tooltip: None,
            head: None,
            keep_open: false,
            close_on_enter: false,
            close_flag: None,
            stays_under_modal: false,
            footer: None,
            thumb_range: TileZoom::Ladder,
            edit_face: false,
            action_rows: Vec::new(),
            unmatched_row: None,
            face_thumb: None,
            value_face: None,
            face_thumb_size: None,
            columns: 6,
            resizable: None,
            caption_place: None,
            max_rows: None,
            steady_search: false,
            reveal_current: true,
            reveal: None,
            opened: None,
            at: None,
            width: None,
            detail: None,
            clear_part: None,
            reset_part: None,
            centered_size: None,
            face_sizing: None,
            automation_key: None,
        }
    }

    /// The presets the picker chooses among.
    pub(super) fn preset_source(&self) -> &'a PresetSource<'a, K> {
        self.source
    }

    /// The key the binding holds, when it holds one.
    pub(super) fn held_key(&mut self, cx: &mut impl StageAccess) -> Option<K> {
        match self.value.reborrow().read(cx) {
            Some(Mixed::Same(held)) => held,
            _ => None,
        }
    }

    /// Shows the field and, while open, the popover.
    pub fn show(self, ui: &mut Ui) -> PresetPickerOutput<K> {
        let PresetPicker {
            label,
            mut value,
            source,
            mut state,
            field,
            cell_shape,
            view,
            list_style,
            list_columns,
            default_open,
            browser: show_browser,
            toolbar,
            search,
            mut tools,
            mut band,
            browser_id,
            row_menu,
            tip,
            placeholder,
            display_name,
            caption,
            caption_range,
            tooltip,
            mut head,
            keep_open,
            close_on_enter,
            close_flag,
            stays_under_modal,
            footer,
            thumb_range,
            edit_face,
            action_rows,
            unmatched_row,
            face_thumb,
            value_face,
            face_thumb_size,
            columns,
            resizable,
            caption_place,
            max_rows,
            steady_search,
            reveal_current,
            reveal,
            mut opened,
            at,
            width,
            detail,
            clear_part,
            reset_part,
            centered_size,
            face_sizing,
            automation_key,
        } = self;
        let name: Arc<str> = Arc::from(label.as_str());
        debug_assert!(at.is_none() || opened.is_some(), "a picker placed at a point opens only through its `opened` binding");
        // The face is the picker's control: where a label's cell fills a select (an inspector's row, a form's under
        // `FormControls::Fill`), the picker and its face fill it as a select does; the `Stack` ends that fill.
        let fills = crate::layout::cell_fills(ui, Role::COMBO_BOX) && face_sizing != Some(crate::contract::Sizing::Content);
        let stack = if fills { Stack::new().fill_width() } else { Stack::new() };
        let shown = stack.show(ui, |ui, cx| {
            let mut session = cx.memory::<Session>().clone();
            let bound_open = opened.as_mut().map(|bind| matches!(bind.reborrow().read(cx), Some(Mixed::Same(true))));
            let mut open = bound_open.unwrap_or(session.open);
            // At a point the face does not run, so no field shows in the tree; the popover hangs from the point
            // instead of from the face.
            let mut face_edit = None;
            let (mut edit_requested, mut cleared, mut reset) = (false, false, false);
            if at.is_none() {
                let kept = source.rows(ui.ctx(), &Env::of(ui));
                let face = PickerFace {
                    common: Common::new(),
                    value: value.reborrowed(),
                    rows: kept.as_slice(),
                    field,
                    cell_shape,
                    placeholder: placeholder.clone(),
                    display_name: display_name.clone(),
                    caption: caption.clone(),
                    caption_range: caption_range.clone(),
                    face_thumb: face_thumb.clone(),
                    value_face: value_face.clone(),
                    face_thumb_size,
                    detail: detail.clone(),
                    clear: clear_part.clone(),
                    reset: reset_part,
                    edit_face,
                    open,
                    toggle: false,
                    edit_requested: false,
                    cleared: false,
                    reset_fired: false,
                }
                .label(label.clone());
                let face = match face_sizing {
                    Some(sizing) => face.sizing(sizing),
                    None if fills => face.sizing(crate::contract::Sizing::FillWidth),
                    None => face,
                };
                let face = match automation_key.clone() {
                    Some(key) => face.automation_key(key),
                    None => face,
                };
                let face = match tooltip.clone() {
                    Some(tooltip) => face.tooltip(tooltip),
                    None => face,
                };
                let shown = face.show(ui);
                if shown.toggle {
                    open = !open;
                }
                (edit_requested, cleared, reset) = (shown.edit_requested, shown.cleared, shown.reset);
                face_edit = Some(shown.edit);
            }
            let (current, one_value) = match value.reborrow().read(cx) {
                Some(Mixed::Same(held)) => (held, true),
                _ => (None, false),
            };
            // The pass the popover goes from closed to open, by any of its openers, starts it over: an empty search
            // and, unless the host turned it off, the current preset scrolled into view.
            let opening = open && !session.was_open;
            if opening
                && let Some(Mixed::Same(held)) = state.reborrow().read(cx)
                && !held.filter.is_empty()
            {
                let mut fresh = held.clone();
                fresh.filter.clear();
                let _ = state.reborrow().write(cx, &EditEvent::set(Mixed::Same(held), fresh, Arc::clone(&name), None));
            }
            let reveal = reveal.clone().or_else(|| current.clone().filter(|_| opening && reveal_current));
            if opening {
                session.unsearched = None;
            }
            let searched = |state: &mut Bind<'_, PresetState<K>>, cx: &mut _| {
                matches!(state.reborrow().read(cx), Some(Mixed::Same(held)) if !held.filter.trim().is_empty())
            };
            let held_size = session.unsearched.filter(|_| steady_search && resizable.is_none() && searched(&mut state, cx));
            let popover = Popover::new(label.clone(), Bind::bound(&mut open));
            // Hanging from its field, the popover is the field's dropdown: as tall as its presets up to the dropdown's
            // share of the window, as a select's list, and it scrolls beyond. Where its fixed parts (a head, the
            // toolbar, a band, the footer) take that share, the share gives way to them and a row of presets, so a
            // rename or a reveal has its row to show and focus.
            let floor = session.floor;
            // The most a resize may keep the popover from shrinking to: the room the layer room leaves on the roomier side
            // of its field, where the popover hangs.
            let field_room = face_edit.as_ref().map(|edit| {
                let (screen, field) = (crate::contract::overlay::layer_room(ui.ctx()), edit.response.rect);
                (screen.bottom() - field.bottom()).max(field.top() - screen.top()).max(0.0)
            });
            let popover = match (&face_edit, at) {
                (Some(edit), _) => popover.opened_by(&edit.response).overlay(|overlay| {
                    let overlay = overlay.fit(crate::contract::Overlay::dropdown().fit);
                    let overlay = match (centered_size, overlay.place.clone()) {
                        (Some(size), Place::Anchored { anchor, .. }) => overlay
                            .place(Place::anchored(anchor, Side::Below, Align::Center))
                            .opening_size(size)
                            .resize_from_start(resizable.is_some()),
                        _ => overlay,
                    };
                    match floor {
                        // A resize keeps that row in view too: the user cannot drag the popover shorter than the floor,
                        // where the window has room for it.
                        Some(floor) if resizable.is_some() => {
                            let least = overlay.size_limits.min;
                            let floor = field_room.map_or(floor, |room| floor.min(room));
                            overlay.cap_floor(floor).min_size(Vec2::new(least.x, least.y.max(floor)))
                        }
                        Some(floor) => overlay.cap_floor(floor),
                        None => overlay,
                    }
                }),
                (None, Some(point)) => {
                    let place = at_point_place(point, Env::of(ui).layer_direction().is_rtl());
                    popover.overlay(|overlay| overlay.place(place))
                }
                (None, None) => popover,
            };
            let popover = match held_size {
                Some(size) => popover.overlay(|overlay| overlay.fit(OverlayFit::Resizable).opening_size(size)),
                None => popover,
            };
            let popover = match width {
                Some(width) => popover.overlay(|overlay| overlay.min_width(MinWidth::Points(width))),
                None => popover,
            };
            let popover = if stays_under_modal { popover.stays_under_modal() } else { popover };
            // The actions follow the presets as rows of the browser's collection, set off by a divider, as the
            // preset menu lists them.
            // While the value is no preset of the source, as the field decides it for its placeholder, the unmatched
            // row follows the host's action rows and shows as chosen. A mixed value is not one value to name.
            let unmatched = unmatched_row.clone().filter(|_| {
                one_value
                    && current.as_ref().is_none_or(|key| !source.rows(ui.ctx(), &Env::of(ui)).iter().any(|row| !row.is_group() && row.key == *key))
            });
            let unmatched_at = unmatched.as_ref().map(|_| action_rows.len());
            let listed: Vec<Label> = action_rows.iter().cloned().chain(unmatched).collect();
            let actions = &listed;
            let action_labels = actions.iter().cloned();
            // The id the browser takes, which names its presets' view.
            let shown_browser = std::cell::Cell::new(None);
            let mut browse = |ui: &mut Ui| {
                shown_browser.set(Some(browser_id.unwrap_or_else(|| ui.scope_id())));
                // Presets with no picture are known by their names: a grid of them is blank tiles.
                let pictured =
                    source.paints_thumbs() || source.rows(ui.ctx(), &Env::of(ui)).iter().any(|row| !row.is_group() && row.preview.is_some());
                let (view, list_style) = if pictured { (view, list_style) } else { (PresetView::List, PresetListStyle::TextOnly) };
                let mut browser = PresetBrowser::new(label.clone(), state.reborrowed(), source)
                    .cell_shape(cell_shape)
                    .view_lock(view)
                    .list_style(list_style)
                    .default_open(default_open)
                    .toolbar(toolbar)
                    .search(search)
                    .row_menu(row_menu)
                    .thumb_range(thumb_range)
                    .columns(columns)
                    .actions(action_labels.clone())
                    .checked_action(unmatched_at)
                    .search_first()
                    .search_passes_escape();
                if let Some(aspect) = list_columns {
                    browser = browser.list_columns(aspect).grouped_columns();
                }
                if let Some(options) = footer.as_ref() {
                    browser = browser.footer(options.clone());
                }
                if let Some(tools) = tools.as_mut() {
                    browser = browser.tools(|ui| tools.show(ui));
                }
                if let Some(band) = band.as_mut() {
                    browser = browser.band(|ui| band.show(ui));
                }
                if let Some(id) = browser_id {
                    browser = browser.browser_id(id);
                }
                // A key of no row selects nothing, and the unmatched row shows as chosen only with no selection.
                if let Some(key) = current.clone().filter(|_| unmatched_at.is_none()) {
                    browser = browser.selection(Bind::given(Selection::single(key)));
                }
                if let Some(tip) = tip.as_ref() {
                    browser = browser.tip(|ui, key| tip(ui, key));
                }
                if let Some(key) = reveal.clone() {
                    browser = browser.reveal(key);
                }
                if let Some(place) = caption_place {
                    browser = browser.caption_place(place);
                }
                if let Some(rows) = max_rows {
                    browser = browser.max_rows(rows);
                }
                browser.show(ui)
            };
            let popover = popover.collection_body().initial_focus(Initial::Default).close_on_enter(close_on_enter);
            let popover = match resizable.clone() {
                Some(key) => popover.resizable(true).remember(key),
                None => popover,
            };
            let popup = popover.show(ui, |ui, body| {
                let out: Option<PresetOutput<K>> = Stack::new()
                    .fill()
                    .header(|ui, cx| {
                        if let Some(head) = head.as_mut() {
                            (head.0)(ui, cx);
                        }
                    })
                    .show(ui, |ui, _| show_browser.then(|| browse(ui)))
                    .inner
                    .flatten();
                // The head can ask to close with no browser shown, and a preset event closing too still clears the ask.
                let host_close = close_flag.is_some_and(|flag| flag.take());
                let Some(out) = out else {
                    if host_close {
                        body.request_close_as(CloseReason::Activated);
                    }
                    return None;
                };
                let closing = out.events.iter().any(|event| match event {
                    PresetEvent::Select { .. } => !keep_open,
                    PresetEvent::Activate { .. } => true,
                    PresetEvent::Action(at) => *at < actions.len(),
                    _ => false,
                });
                if closing || host_close {
                    body.request_close_as(CloseReason::Activated);
                }
                Some(out)
            });
            let closed_as = popup.output.closed;
            // Escape closes the popover with the search kept by the field; the next opening starts with an empty search.
            if closed_as == Some(CloseReason::Escape)
                && let Some(Mixed::Same(mut held)) = state.reborrow().read(cx)
                && !held.filter.is_empty()
            {
                let before = held.clone();
                held.filter.clear();
                let _ = state.reborrow().write(cx, &EditEvent::set(Mixed::Same(before), held, Arc::clone(&name), None));
            }
            let open_after = popup.output.open;
            if steady_search && open_after && !searched(&mut state, cx) {
                session.unsearched = Some(popup.output.response.rect.size());
            }
            // The dropdown is as tall as it is less the room its presets' view had to spare around the row it keeps
            // (the one being renamed, else the lead): where its fixed parts leave the presets less than that row, the
            // cap gives way by what the row lacks; with room to spare the floor stays under the share. Presets left
            // no room at all show nothing and report nothing, so the cap gives way by a control's height for them to
            // show in: when the popover opens, and while a rename asked of them waits.
            if face_edit.is_some() {
                let height = popup.output.response.rect.height();
                let browser = shown_browser.get().filter(|_| open_after);
                let slack = browser.and_then(|browser| super::browser::presets_slack(ui.ctx(), browser));
                let waits = browser.is_some_and(|browser| super::browser::presets_rename_pending(ui.ctx(), browser));
                let unshown = open_after && (session.floor.is_none() || waits) && !source.rows(ui.ctx(), &Env::of(ui)).is_empty();
                session.floor = match slack {
                    Some(slack) => Some(height - slack),
                    None if unshown => Some(height + Env::of(ui).tokens.size.control.md),
                    None if open_after => session.floor,
                    None => None,
                }
                .filter(|floor| floor.is_finite() && *floor > 0.0);
            }
            let browsed = popup.inner.flatten();

            let mut edit = face_edit.unwrap_or_else(|| EditResponse::lifted(popup.output.response.clone(), EditEvents::new(), None));
            let mut out = PresetPickerOutput {
                edit: EditResponse::lifted(edit.response.clone(), EditEvents::new(), None),
                picked: None,
                events: Vec::new(),
                closed: false,
                closed_as,
                open: open_after,
                edit_requested,
                action: None,
                mods: Mods::NONE,
                cleared,
                reset,
            };
            let mut pick: Option<(K, bool)> = None;
            if let Some(browsed) = browsed {
                for event in browsed.events {
                    match event {
                        PresetEvent::Select { key, mods } => {
                            pick = Some((key, !keep_open));
                            out.mods = mods;
                        }
                        PresetEvent::Activate { key, mods } => {
                            pick = Some((key, true));
                            out.mods = mods;
                        }
                        PresetEvent::Open(_) | PresetEvent::Selection(_) => {}
                        PresetEvent::Action(at) if at < action_rows.len() => out.action = Some(at),
                        PresetEvent::Action(at) if Some(at) == unmatched_at => {}
                        other => out.events.push(other),
                    }
                }
            }
            let mut events = EditEvents::new();
            if let Some((key, close)) = pick {
                events.push(EditEvent::set(Mixed::Same(current.clone()), Some(key.clone()), Arc::clone(&name), None));
                out.picked = Some(key);
                out.closed = close;
            }
            for event in events.iter() {
                value.reborrow().write(cx, event);
            }
            edit.events.extend(events);
            out.edit = edit;
            if let Some(bind) = opened.as_mut()
                && bound_open != Some(open_after)
            {
                let event = EditEvent::set(Mixed::Same(bound_open.unwrap_or(false)), open_after, Arc::clone(&name), None);
                let _ = bind.reborrow().write(cx, &event);
            }
            if opened.is_none() {
                session.open = open_after;
            }
            session.was_open = open_after;
            *cx.memory::<Session>() = session;
            out
        });
        match shown.inner {
            Some(out) => out,
            None => PresetPickerOutput {
                edit: EditResponse::lifted(shown.output, EditEvents::new(), None),
                picked: None,
                events: Vec::new(),
                closed: false,
                closed_as: None,
                open: false,
                edit_requested: false,
                action: None,
                mods: Mods::NONE,
                cleared: false,
                reset: false,
            },
        }
    }
}

/// The picker's closed field: the face of the current preset. It owns the picker's value for the field's edit
/// response; the popover's picks are written by `PresetPicker`.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(unregistered)]
struct PickerFace<'a, K: Value + Eq + Hash + 'static> {
    #[common]
    common: Common,
    value: Bind<'a, Option<K>>,
    rows: &'a [PresetRow<K>],
    #[style_key]
    field: PickerField,
    cell_shape: CellShape,
    placeholder: Option<Label>,
    display_name: Option<Label>,
    caption: Option<Label>,
    caption_range: Option<(RangeInclusive<f64>, usize)>,
    face_thumb: Option<FacePaint>,
    /// The card's picture of a value that is no listed preset.
    value_face: Option<FacePaint>,
    /// The card's line under the name.
    detail: Option<Label>,
    /// The card's clear part, by its name.
    clear: Option<Label>,
    /// The card's reset part: whether it is enabled.
    reset: Option<bool>,
    face_thumb_size: Option<ThumbSize>,
    edit_face: bool,
    open: bool,
    toggle: bool,
    edit_requested: bool,
    cleared: bool,
    reset_fired: bool,
}

/// What the field reports.
#[derive(Debug)]
struct FaceOutput<K> {
    edit: EditResponse<Option<K>>,
    /// A click on the face, Enter or Space toggles the popover; Alt+Down opens it.
    toggle: bool,
    edit_requested: bool,
    /// The card's clear part was activated.
    cleared: bool,
    /// The card's reset part was activated.
    reset: bool,
}

impl<K: Value> Outcome for FaceOutput<K> {
    type Value = Option<K>;

    fn response(&self) -> &Response {
        &self.edit.response
    }
}

impl<K: Value + Eq + Hash + 'static> PickerFace<'_, K> {
    /// Whether the field shows the thumbnail without the name.
    fn thumb_only(&self) -> bool {
        matches!(self.field, PickerField::Thumbnail | PickerField::Chip)
    }

    fn preset(&self, key: &K) -> Option<&PresetRow<K>> {
        self.rows.iter().find(|row| !row.is_group() && row.key == *key)
    }

    /// What the field shows of `value` and the preset it shows, if any: the preset's name (or `display_name`), else
    /// the mixed word for a mixed value or the placeholder.
    fn shown<'s>(&'s self, value: Option<&Option<K>>, words: &PresetWords, env: &EnvView<'_>) -> (Label, Option<&'s PresetRow<K>>) {
        let Some(value) = value else { return (env.resolve(&words.mixed), None) };
        match value.as_ref().and_then(|key| self.preset(key)) {
            Some(row) => (self.display_name.as_ref().map_or_else(|| Label::from(row.label.clone()), |name| env.resolve(name)), Some(row)),
            None => (env.resolve(self.placeholder.as_ref().unwrap_or(&words.custom)), None),
        }
    }

    /// `face` with `caption` under its thumbnail, when there is one, at the chip's size for a chip.
    fn captioned<'f>(&self, face: SelectFace<'f>, caption: Option<&Label>) -> SelectFace<'f> {
        let face = if self.field == PickerField::Chip { face.kind(FaceKind::Chip) } else { face };
        match caption {
            Some(caption) => face.thumb_caption(caption.clone()),
            None => face,
        }
    }

    /// `face` with an empty thumbnail of the cell shape over `caption`, and the name unless the field shows the
    /// thumbnail alone.
    fn empty_thumb<'f>(&self, face: SelectFace<'f>, caption: Option<&Label>) -> SelectFace<'f> {
        self.captioned(face.thumb(self.cell_shape.aspect(), |_, _| {}).name(!self.thumb_only()), caption)
    }

    /// A face showing `text`, at the host's `face_thumb_size` when it gave one.
    fn sized_face(&self, text: Label) -> SelectFace<'static> {
        let face = SelectFace::new(text);
        match self.face_thumb_size {
            Some(size) => face.thumb_size(size),
            None => face,
        }
    }

    /// The caption the field measures with: the widest number of `caption_range`, else the caption.
    fn measured_caption(&self, env: &EnvView<'_>) -> Option<Label> {
        let Some((range, decimals)) = &self.caption_range else { return self.caption.clone() };
        Some(Label::from(NumberCodec::new(env.units().reader(None), *decimals).widest(range)))
    }

    /// The card's end parts in reading order from the end inward, each with the button that shows it and whether it
    /// takes a press: the clear part, then the reset part named `reset_name`. None off a card.
    fn end_buttons(&self, reset_name: &Label) -> Vec<(PartKey, IconButton<'static>, bool)> {
        if self.field != PickerField::Card {
            return Vec::new();
        }
        let mut ends = Vec::new();
        if let Some(name) = &self.clear {
            ends.push((CLEAR, IconButton::new(IconId::new("close")).label(name.clone()), true));
        }
        if let Some(changed) = self.reset {
            ends.push((RESET, IconButton::new(IconId::new("undo")).label(reset_name.clone()).enabled(changed), changed));
        }
        ends
    }

    /// The face of a field showing `text` over `caption`, as [`face_inner`](Self::face_inner) builds it, sized as a
    /// card with its detail on a card field. `unlisted` says the value is a key of no listed preset.
    fn face_of(&self, text: Label, row: Option<&PresetRow<K>>, paint: bool, caption: Option<&Label>, unlisted: bool) -> SelectFace<'static> {
        let face = self.face_inner(text, row, paint, caption, unlisted);
        match (self.field, &self.detail) {
            (PickerField::Card, Some(detail)) => face.kind(FaceKind::Card).detail(detail.clone()),
            (PickerField::Card, None) => face.kind(FaceKind::Card),
            _ => face,
        }
    }

    /// The face of a field showing `text` over `caption`: with a `row`, its thumbnail and name as `field` says;
    /// without, the muted look of a mixed value or a placeholder, which a thumbnail-only field shows as an empty
    /// thumbnail, or `value_face` for an `unlisted` value. The measured candidates and the painted face are both built
    /// here.
    fn face_inner(&self, text: Label, row: Option<&PresetRow<K>>, paint: bool, caption: Option<&Label>, unlisted: bool) -> SelectFace<'static> {
        let face = self.sized_face(text);
        if let Some(thumb) = self.face_thumb.as_ref().filter(|_| self.field != PickerField::Name) {
            let face = if row.is_some() { face } else { face.placeholder() };
            let draw = paint.then(|| thumb.clone());
            let face = face
                .thumb(self.cell_shape.aspect(), move |cx, rect| {
                    if let Some(draw) = &draw {
                        draw.paint(cx, rect);
                    }
                })
                .name(!self.thumb_only());
            return self.captioned(face, caption);
        }
        if unlisted
            && self.field != PickerField::Name
            && let Some(value_face) = self.value_face.as_ref()
        {
            let draw = paint.then(|| value_face.clone());
            let face = face
                .thumb(self.cell_shape.aspect(), move |cx, rect| {
                    if let Some(draw) = &draw {
                        draw.paint(cx, rect);
                    }
                })
                .name(!self.thumb_only());
            return self.captioned(face, caption);
        }
        match (row, self.field) {
            (None, PickerField::Thumbnail | PickerField::Chip | PickerField::Card) => self.empty_thumb(face.placeholder(), caption),
            (None, _) => face.placeholder(),
            (Some(row), field) => match (&row.preview, field) {
                (_, PickerField::Name) | (None, _) => face,
                (Some(preview), field) => {
                    let draw = paint.then(|| preview.paint.clone());
                    let face = face
                        .thumb(preview.aspect, move |cx, rect| {
                            if let Some(draw) = &draw {
                                draw.paint(cx, rect);
                            }
                        })
                        .name(matches!(field, PickerField::ThumbnailAndName | PickerField::Card));
                    self.captioned(face, caption)
                }
            },
        }
    }
}

impl<K: Value + Eq + Hash + 'static> Component for PickerFace<'_, K> {
    const ROLE: Role = Role::COMBO_BOX;
    type Style = PresetPickerStyle;
    type Output = FaceOutput<K>;

    fn style(cx: &StyleCx<'_>, key: PickerFaceStyleKey<K>) -> PresetPickerStyle {
        let surface = if key.field == PickerField::Chip {
            // A chip has no well: the state layer, held at the hover fill while the presets are open, as the
            // dropdown's well is.
            let mut look = SurfaceLook::new(cx.state_layer()).radius(UiTokens::corner(cx.tokens.shape.radius.control));
            let hover = cx.color(cx.tokens.color.state.hover);
            look.fill.off.hover = hover;
            look.fill.off.pressed = hover;
            look
        } else {
            cx.dropdown()
        };
        PresetPickerStyle { surface, metrics: Metrics::new(), focus: cx.focus_look() }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    /// The widest face that can show, so the field keeps its width whichever preset is picked and whatever its
    /// caption shows of `caption_range`: the face of each preset, the mixed word and the placeholder, and an empty
    /// thumbnail face for the height, each over the widest caption; then a card's end parts.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let words = cx.words::<PresetWords>();
        let caption = self.measured_caption(&cx.env);
        let caption = caption.as_ref();
        let empty = self.sized_face(Label::Empty);
        let empty = if self.field == PickerField::Name { empty } else { self.empty_thumb(empty, caption) };
        let rows = self.rows.iter().filter(|row| !row.is_group());
        let faces = rows.map(|row| {
            let (text, _) = self.shown(Some(&Some(row.key.clone())), &words, &cx.env);
            self.face_of(text, Some(row), false, caption, false)
        });
        let words_shown = [self.shown(None, &words, &cx.env), self.shown(Some(&None), &words, &cx.env)];
        let notes = words_shown.into_iter().map(|(text, row)| self.face_of(text, row, false, caption, false));
        let face = std::iter::once(empty).chain(faces).chain(notes).map(|face| cx.face(face)).fold(Vec2::ZERO, Vec2::max);
        // PLAN: the reset part's name is the parameter dialog's Reset word: `PresetWords` (words.rs) is not in this set's files.
        let reset_name = cx.words::<ParamDialogWords>().reset.clone();
        let ends: f32 = self.end_buttons(&reset_name).into_iter().map(|(_, button, _)| cx.face(button).x + cx.gap()).sum();
        face + Vec2::new(ends, 0.0)
    }

    fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
        // A card's end parts take their slots first, and the face elides short of them. An inert reset (the value is
        // at its default) paints disabled and takes neither the pointer nor the focus, as an inactive chevron does.
        let reset_name = cx.words::<ParamDialogWords>().reset.clone();
        let mut flow = cx.flow;
        let mut slots = Vec::new();
        for (part, button, takes_press) in self.end_buttons(&reset_name) {
            let (slot, rest) = flow.take_end(cx.face(button).x);
            flow = rest.take_end(cx.gap()).1;
            slots.push((part, slot, takes_press));
        }
        let face = if slots.is_empty() { rect } else { flow.rect() };
        // The face outranks the root's own shape, so a press anywhere on it opens the presets: at the root's rank the
        // nearest centre would win, and a card's face, short of its end parts, centres away from the root's.
        cx.part(FACE, face)
            .sense(Sense::CLICK | Sense::HOVER | Sense::TAKE_FOCUS)
            .priority(HitPriority::new(HitLevel::Body, 1))
            .pointer_only("Enter, Space and Alt+Down open the presets");
        for (part, slot, takes_press) in slots {
            let declared = cx.part(part, slot).priority(HitPriority::new(HitLevel::Body, 3));
            if takes_press {
                declared.sense(Sense::CLICK | Sense::FOCUS).focusable();
            } else {
                declared.inactive(true);
            }
        }
        if self.edit_face {
            let words = cx.words::<PresetWords>();
            let edit_name =
                if cx.resolved.label.is_empty() { words.edit.as_str().to_owned() } else { words.edit_named.fill(&[("name", cx.resolved.label)]) };
            let (thumb, _) = cx.flow.take_start(cx.content_rect.height());
            cx.part(THUMB, thumb)
                .sense(Sense::CLICK | Sense::HOVER | Sense::FOCUS | Sense::TAKE_FOCUS)
                .priority(HitPriority::new(HitLevel::Body, 2))
                .focusable()
                .node(Role::BUTTON, edit_name);
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, Option<K>>> {
        Some(self.value.reborrow())
    }

    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_none()
    }

    /// A click on the face, Enter and Space toggle the popover; Alt+Down opens it. A card's clear or reset part
    /// reports its activation and leaves the popover and the value as they are. With `edit_face`, activating the
    /// focusable thumbnail button asks the host for its editor without toggling the popover.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let card = self.field == PickerField::Card;
        self.cleared = card && self.clear.is_some() && cx.part_activated(CLEAR).is_some();
        self.reset_fired = card && self.reset == Some(true) && cx.part_activated(RESET).is_some();
        if self.edit_face && cx.part_activated(THUMB).is_some() {
            self.edit_requested = true;
            self.toggle = false;
            return;
        }
        let clicked = matches!(cx.part(FACE).press.phase, PressPhase::Release { click: true, .. });
        let keyed = cx.activation().is_some_and(|activation| activation.by_key);
        let opens = !self.open && cx.intents().take(Intent::Open);
        self.toggle = !self.cleared && !self.reset_fired && (clicked || keyed || opens);
    }

    /// The current preset's name as the field's value, and whether the popover is open after this pass's toggle.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<PresetWords>();
        let (text, _) = self.shown(cx.value(), &words, &cx.env);
        access.value(text.as_str().to_owned()).expanded(self.open != self.toggle);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let words = cx.words::<PresetWords>();
        let (text, row) = self.shown(cx.value(), &words, &cx.env);
        let unlisted = row.is_none() && matches!(cx.value(), Some(Some(_)));
        ui.face(FACE, self.face_of(text, row, true, self.caption.as_ref(), unlisted));
        let reset_name = cx.words::<ParamDialogWords>().reset.clone();
        for (part, button, _) in self.end_buttons(&reset_name) {
            ui.face(part, button);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> FaceOutput<K> {
        FaceOutput {
            edit: cx.edit_response(),
            toggle: self.toggle,
            edit_requested: self.edit_requested,
            cleared: self.cleared,
            reset: self.reset_fired,
        }
    }
}
