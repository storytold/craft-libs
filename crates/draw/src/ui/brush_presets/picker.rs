//! The Brush Preset picker ([`BrushPresetPicker`]): a closed field that opens a popover with the brush's tip angle and
//! roundness, Size and Hardness, the buttons and gear menu, and the preset browser.

use std::cell::{Cell, RefCell};
use std::hash::Hash;

use craft_behavior::{Codec as _, EditEvent, EditEvents, IconId, Mixed, NumberCodec, Selection, Value};
use craft_theme::variant::Tone;
use craft_ui::buttons::IconButton;
use craft_ui::contract::{
    Bind, BodyCx, EditResponse, MemoProps, MemoView, Outbox, Outcome, Props as _, Remember as _, SaveKey, Show as _, ShowContainer as _, TooltipSpec,
    Trigger, clicked,
};
use craft_ui::display::Divider;
use craft_ui::form::SliderField;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::patterns::presets::{
    CellShape, DefaultOpen, PickerField, PresetBrowser, PresetEvent, PresetFooterOptions, PresetPicker, PresetRow, PresetRowMenu, PresetSource,
    PresetState, PresetView,
};
use craft_ui::primitives::{FacePaint, IconSpec};
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::runtime::keys;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::text::RangeAlert;
use craft_ui::tile_grid::{BadgeKind, BadgeSlot, TileBadge};
use craft_ui::value_drag::SliderScale;
use egui::{Pos2, Response, Ui, Vec2};

use super::panel::{BRUSH_THUMBS, picks_of};
use super::settings::{BrushCardPart, BrushCardParts, BrushPickerSettings};
use super::words::BrushPresetWords;
use crate::ui::brush_settings::{BrushSizeField, TipAngle, TipEllipse};

/// The largest diameter the picker's Size row allows until the app sets its engine's limit.
const DEFAULT_MAX_DIAMETER: f64 = 5000.0;

/// The most height the recent row takes: one row of tiles, which scrolls past that.
const RECENT_ROOM: f32 = 96.0;

/// A list cell's width over the list's row height at the thumbnail scale `zoom`, once the picker is wide enough for two: the
/// default picker keeps one column, a picker resized to about 580 pt shows two at the default scale, four at the
/// smallest and one at the largest, as the reference application's picker does.
fn list_cell_aspect(zoom: f64) -> f32 {
    let zoom = if zoom.is_finite() { zoom.clamp(0.0, 4.0) as f32 } else { 1.0 };
    4.6 + 5.0 * zoom
}

/// The brush values the picker's head edits, given by the app each pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub struct BrushPickerValues {
    /// The diameter in pixels: the Size field and its log slider.
    pub diameter: f64,
    /// The hardness, 0 to 1, shown in percent; `None` for a tip without one: then no Hardness slider shows, unless
    /// [`sampled`](Self::sampled) is set.
    pub hardness: Option<f64>,
    /// The tip's angle and roundness; `None` for a tool without them: then no angle widget shows.
    pub tip: Option<TipAngle>,
    /// A sampled tip's own size in pixels: the Hardness row stays in place, greyed and empty, and a Restore to
    /// original size button left of Size sets the size back to it. `None` for a computed tip.
    pub sampled: Option<f64>,
}

impl BrushPickerValues {
    /// A round tip: its `diameter` and `hardness`, without an angle widget.
    pub const fn new(diameter: f64, hardness: Option<f64>) -> Self {
        Self { diameter, hardness, tip: None, sampled: None }
    }

    /// These values for a sampled tip whose own size is `size` pixels ([`sampled`](Self::sampled)).
    #[must_use]
    pub const fn with_sampled(mut self, size: f64) -> Self {
        self.sampled = Some(size);
        self
    }

    /// These values with the tip's angle and roundness, which the head's angle widget edits.
    #[must_use]
    pub const fn with_tip(mut self, tip: TipAngle) -> Self {
        self.tip = Some(tip);
        self
    }
}

/// What the picker asks the app to do beyond the head's edits.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum BrushPick<K> {
    /// A click on a preset: the binding holds it and the picker stays open.
    Select(K),
    /// A double click or Enter on a preset: the binding holds it and the picker closes.
    Activate(K),
    /// A browser event: `Rename` (also from the gear's Rename Brush…, which opens the name field on the current
    /// preset), `Delete` (also from the gear), `Reorder`, `MoveTo` and the footer's buttons other than New, which
    /// arrives as `NewPreset`.
    List(PresetEvent<K>),
    /// Brush Settings…: open the Brush Settings panel.
    OpenSettings,
    /// New Brush Preset (the button or the gear): open the app's New Brush Preset dialog.
    NewPreset,
    /// Import Brushes… (the gear, shown only with [`BrushPresetPicker::import`]).
    Import,
    /// A click on an entry of the recent row: the binding holds its preset, and the app applies the preset at the
    /// entry's size and switches to the entry's tool. `closes` for a double click or Enter, which close the picker.
    #[non_exhaustive]
    Recent {
        /// The entry.
        entry: RecentBrush<K>,
        /// Whether the pick closed the picker.
        closes: bool,
    },
}

impl<K> BrushPick<K> {
    /// Whether this pick closed the picker: `Activate`, and every pick that opens another panel or dialog (Brush
    /// Settings, New Brush Preset, Import).
    pub fn closes(&self) -> bool {
        matches!(
            self,
            BrushPick::Activate(_) | BrushPick::OpenSettings | BrushPick::NewPreset | BrushPick::Import | BrushPick::Recent { closes: true, .. }
        )
    }
}

/// A section of the gear menu, in the menu's order. The app's rows ([`BrushPresetPicker::gear_rows`]) follow the
/// picker's own rows of each section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum GearSection {
    /// New Brush Preset….
    Create,
    /// Rename Brush… and Delete Brush….
    Preset,
    /// The Brush Name, Brush Stroke and Brush Tip boxes.
    Parts,
    /// Show Search Bar and Show Recent Brushes.
    View,
    /// Before Import Brushes…, so an app row can come ahead of it.
    LibraryStart,
    /// Import Brushes… (with [`BrushPresetPicker::import`]).
    Library,
    /// After the last section, set off by a divider.
    End,
}

/// The app's own rows of the gear menu: called once per [`GearSection`], after the picker's rows of that section. A
/// `fn`, which captures nothing, so the picker's tools view keys it by its address.
pub type GearRows = fn(&mut Ui, GearSection);

/// The tool a recently used brush was used in: the app's id for it, its name and its icon.
#[derive(Clone, Debug, PartialEq, Eq, Hash, craft_ui::contract::PlainData)]
#[non_exhaustive]
pub struct RecentTool {
    /// The app's id of the tool; entries of one preset in one tool are one entry.
    pub id: String,
    /// The tool's name, shown in the entry's tooltip ("Hard Round (Brush Tool)").
    pub name: String,
    /// The tool's icon, in the entry's top corner.
    pub icon: IconId,
}

impl RecentTool {
    /// The tool `id`, called `name`, with its `icon`.
    pub fn new(id: impl Into<String>, name: impl Into<String>, icon: IconId) -> Self {
        Self { id: id.into(), name: name.into(), icon }
    }
}

/// An entry of the recent row: the preset, the size it was last used at and the tool it was used in.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::PlainData)]
#[non_exhaustive]
pub struct RecentBrush<K> {
    /// The preset.
    pub key: K,
    /// The size in pixels the brush had when it was last used from this entry; `None` keeps the preset's own.
    pub size: Option<f64>,
    /// The tool it was used in; `None` for a host without tools.
    pub tool: Option<RecentTool>,
}

impl<K> RecentBrush<K> {
    /// The preset `key`, with no size or tool.
    pub fn new(key: K) -> Self {
        Self { key, size: None, tool: None }
    }

    /// This entry at `size` pixels.
    #[must_use]
    pub fn size(mut self, size: f64) -> Self {
        self.size = Some(size);
        self
    }

    /// This entry used in `tool`.
    #[must_use]
    pub fn tool(mut self, tool: RecentTool) -> Self {
        self.tool = Some(tool);
        self
    }

    /// Whether `other` is the same entry: the same preset in the same tool, whatever its size.
    fn same_place(&self, other: &Self) -> bool
    where
        K: PartialEq,
    {
        self.key == other.key && self.tool.as_ref().map(|tool| &tool.id) == other.tool.as_ref().map(|tool| &tool.id)
    }
}

/// The picker's state, kept by the host while the app runs: the browser's view (search, open groups, scale), the
/// parts the presets show, whether the search field and the recent row show, and the recently used presets.
/// [`settings`](Self::settings) is what persists; the recent presets are for the running session only.
#[derive(Clone, Debug, craft_ui::contract::PlainData)]
#[non_exhaustive]
pub struct BrushPickerState<K> {
    /// The browser's view settings; its zoom is the thumbnail scale.
    pub browser: PresetState<K>,
    /// Which parts the presets show.
    pub parts: BrushCardParts,
    /// The gear's Show Search Bar.
    pub search: bool,
    /// The gear's Show Recent Brushes: the row of recently used presets under the search field.
    pub recent_row: bool,
    /// The recently used brushes, newest first, at most [`RECENT_MAX`](Self::RECENT_MAX); kept by
    /// [`note_recent`](Self::note_recent).
    pub recent: Vec<RecentBrush<K>>,
    /// While the pointer is on the open picker's recent row: the row keeps its order, so its tiles do not move under
    /// the pointer.
    holding: bool,
    /// The brushes used while `holding`, oldest first: they go to the front of `recent` in that order once the hold
    /// ends.
    held: Vec<RecentBrush<K>>,
    /// The preset the open picker scrolls to at its next pass ([`reveal`](Self::reveal)).
    reveal: Option<K>,
}

impl<K> Default for BrushPickerState<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K> BrushPickerState<K> {
    /// Every part on, the search field and the recent row shown, scale 1, an empty search, no recent preset.
    pub fn new() -> Self {
        Self {
            browser: PresetState::new(),
            parts: BrushCardParts::ALL,
            search: true,
            recent_row: true,
            recent: Vec::new(),
            holding: false,
            held: Vec::new(),
            reveal: None,
        }
    }
}

impl<K> BrushPickerState<K> {
    /// Asks the open picker to scroll the preset `key` into view, opening the groups it stands in: the host calls this
    /// once for a preset the user just made while the picker is open. Taken once, by the picker that is open. A closed
    /// picker shows its current preset as it opens anyway, so a request left from before then is dropped.
    pub fn reveal(&mut self, key: K) {
        self.reveal = Some(key);
    }
}

impl<K: Clone + PartialEq> BrushPickerState<K> {
    /// How many brushes the recent row keeps.
    pub const RECENT_MAX: usize = 7;

    /// Notes the brush now in use, `current`: the preset it comes from, its size and its tool. The entry of that preset
    /// in that tool goes to the front of [`recent`](Self::recent) with `current`'s size, moving there when it was in
    /// the row already; while it is in front already only its size follows. The row keeps at most
    /// [`RECENT_MAX`](Self::RECENT_MAX). A preset `exists` no longer holds leaves the row. While the pointer is on the
    /// open picker's recent row the row keeps its order and `current` waits until the pointer leaves it. Returns
    /// whether the state changed. The host calls this once per frame with the brush in use, so a preset picked in the
    /// picker or chosen elsewhere (a panel, a key) joins the row.
    pub fn note_recent(&mut self, current: Option<RecentBrush<K>>, exists: impl Fn(&K) -> bool) -> bool {
        let (recent, held) = (self.recent.clone(), self.held.clone());
        self.recent.retain(|entry| exists(&entry.key));
        self.held.retain(|entry| exists(&entry.key));
        if let Some(entry) = current.filter(|entry| exists(&entry.key)) {
            if self.holding {
                match self.held.last_mut() {
                    Some(last) if last.same_place(&entry) => *last = entry,
                    _ => {
                        self.held.retain(|e| !e.same_place(&entry));
                        self.held.push(entry);
                        let over = self.held.len().saturating_sub(Self::RECENT_MAX);
                        self.held.drain(..over);
                    }
                }
            } else {
                to_front(&mut self.recent, entry);
            }
        }
        self.recent.truncate(Self::RECENT_MAX);
        self.recent != recent || self.held != held
    }

    /// Ends a hold of the recent row (the pointer left it, or the picker closed): every brush used during it goes
    /// to the front in the order it was used. Returns whether the state changed. The picker ends its holds itself;
    /// a host that closes the picker without showing it again calls this.
    pub fn release_recent(&mut self) -> bool {
        if !self.holding {
            return false;
        }
        self.holding = false;
        for entry in std::mem::take(&mut self.held) {
            to_front(&mut self.recent, entry);
        }
        self.recent.truncate(Self::RECENT_MAX);
        true
    }

    /// Starts a hold while `on` (the pointer is on the open picker's recent row), else ends one.
    fn hold_recent(&mut self, on: bool) {
        if on {
            self.holding = true;
        } else {
            let _ = self.release_recent();
        }
    }
}

/// Puts `entry` first in `list`, dropping the entry of the same preset and tool; one already first takes `entry`'s
/// size.
fn to_front<K: Clone + PartialEq>(list: &mut Vec<RecentBrush<K>>, entry: RecentBrush<K>) {
    match list.first_mut() {
        Some(first) if first.same_place(&entry) => *first = entry,
        _ => {
            list.retain(|e| !e.same_place(&entry));
            list.insert(0, entry);
        }
    }
}

impl<K: Eq + Hash> PartialEq for BrushPickerState<K> {
    fn eq(&self, other: &Self) -> bool {
        self.browser == other.browser
            && self.parts == other.parts
            && self.search == other.search
            && self.recent_row == other.recent_row
            && self.recent == other.recent
            && self.holding == other.holding
            && self.held == other.held
            && self.reveal == other.reveal
    }
}

/// What [`BrushPresetPicker::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the picker's edits and picks"]
pub struct BrushPresetPickerOutput<K> {
    /// The closed field.
    pub response: Response,
    /// The field's value and its edit; `None` when the body did not run.
    pub edit: Option<EditResponse<Option<K>>>,
    /// The Size row: the new diameter, whole pixels from 1 to the maximum. A drag is one gesture; a typed value is a
    /// `Set`. The app sends it to its tool options host.
    pub diameter: EditEvents<f64>,
    /// The Hardness slider: the new hardness, 0 to 1 in whole percent.
    pub hardness: EditEvents<f64>,
    /// The angle widget: the new angle and roundness.
    pub tip: EditEvents<TipAngle>,
    /// A value typed into Size or Hardness outside its range and clamped, in the pass it committed; never for a drag or
    /// a step. The host shows the range alert; the picker stays open.
    pub out_of_range: Option<RangeAlert>,
    /// Text typed into Size or Hardness that is no whole number ("8 30", "8x", "abc"), in the pass it committed: the
    /// value stays what it was, the picker closes and the host shows the invalid-entry alert.
    pub invalid_entry: Option<RangeAlert>,
    /// Escape closed the picker: the values to set back, each the one it had when the picker opened (or a preset
    /// picked since brought) while it still holds the value the picker's head last set; a value changed from
    /// elsewhere since keeps that change. `None` when nothing goes back. After a pick (see
    /// [`reverted_preset`](Self::reverted_preset)) it holds every value the picker opened with, which the app sets
    /// after it put the brush back.
    pub reverted: Option<BrushPickerValues>,
    /// Escape closed the picker after a preset was picked in it: the preset the brush came from when the picker
    /// opened (`None` inside: it came from none), which is current again. The app puts back the whole brush it held
    /// at the [first pick](Self::first_pick) too, then sets [`reverted`](Self::reverted)'s values over it. `None` when
    /// no preset was picked since the picker opened.
    pub reverted_preset: Option<Option<K>>,
    /// This pass's pick is the first since the picker opened: the brush the app holds now is the one Escape puts back
    /// with [`reverted_preset`](Self::reverted_preset).
    pub first_pick: bool,
    /// Whether the popover is open after this pass.
    pub open: bool,
    /// The picks, in the order they happened.
    pub picks: Vec<BrushPick<K>>,
    /// The persisted view when the user changed it this pass (a part box, Show Search Bar, Show Recent Brushes, the
    /// scale): the app saves it.
    pub settings: Option<BrushPickerSettings>,
}

impl<K: Value> Outcome for BrushPresetPickerOutput<K> {
    type Value = Option<K>;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        match &self.edit {
            Some(edit) => edit.story_facts(),
            None => craft_ui::testing::StoryOutput::default(),
        }
    }
}

/// What Escape goes back to while the picker is open: the values and the preset it opened with, whether a preset was
/// picked since, and the values its head last set.
#[derive(Clone, Debug, PartialEq)]
struct Opened<K> {
    opened: BrushPickerValues,
    typed: BrushPickerValues,
    preset: Option<K>,
    picked: bool,
}

/// Whether the popover was open after the last pass.
#[derive(Clone, Debug, Default, PartialEq)]
struct WasOpen(bool);

impl<K> Default for Opened<K> {
    fn default() -> Self {
        Opened { opened: BrushPickerValues::default(), typed: BrushPickerValues::default(), preset: None, picked: false }
    }
}

impl<K> Opened<K> {
    fn new(values: BrushPickerValues, preset: Option<K>) -> Self {
        Opened { opened: values, typed: values, preset, picked: false }
    }

    /// `now` with each value the head last set back at its opening value; a value changed from elsewhere stays.
    fn revert(&self, now: BrushPickerValues) -> BrushPickerValues {
        fn back<T: PartialEq>(now: T, typed: T, opened: T) -> T {
            if now == typed { opened } else { now }
        }
        let tip = match (now.tip, self.typed.tip, self.opened.tip) {
            (Some(now), Some(typed), Some(opened)) => {
                Some(TipAngle::new(back(now.degrees, typed.degrees, opened.degrees), back(now.roundness, typed.roundness, opened.roundness)))
            }
            (now, _, _) => now,
        };
        BrushPickerValues {
            diameter: back(now.diameter, self.typed.diameter, self.opened.diameter),
            hardness: back(now.hardness, self.typed.hardness, self.opened.hardness),
            tip,
            sampled: now.sampled,
        }
    }
}

/// Photoshop's Brush Preset picker: a compact chip (`PickerField::Chip`) showing the current preset's tip with the brush size under it, which opens
/// a popover over [`PresetPicker`].
///
/// - **Head.** While [`BrushPickerValues::tip`] is set, [`TipEllipse`] (angle and roundness) at the start; beside it
///   [`BrushSizeField`] (Size, 1 to [`max_diameter`](Self::max_diameter), a log slider unless
///   [`size_scale`](Self::size_scale) sets the track) and, while
///   [`BrushPickerValues::hardness`] is set, a Hardness slider field (0 to 100 %); then a divider. They edit the
///   brush live and report [`BrushPresetPickerOutput::tip`], [`diameter`](BrushPresetPickerOutput::diameter) and
///   [`hardness`](BrushPresetPickerOutput::hardness).
/// - **Search row.** The browser's search field (any letter case, groups open while filtering) unless Show Search
///   Bar is off, then at its reading end the Brush Settings and New Brush Preset buttons and the gear. The popover
///   opens with the focus in the search field, so typing filters the presets.
/// - **Recent row.** Under the search row while Show Recent Brushes is on, one row of the recently used presets'
///   tips, newest first ([`BrushPickerState::recent`]), drawn from [`recent_source`](Self::recent_source) (else the
///   picker's source). A click picks and keeps the picker open, a double click or Enter picks and closes it, as in the
///   presets below. While the pointer is on the row its tiles keep their places; a preset picked there moves to the
///   front once the pointer leaves the row or the picker closes.
/// - **Gear menu.** New Brush Preset…; Rename Brush… (opens the name field on the current preset) and Delete Brush…
///   (enabled with a current preset); the Brush Name, Brush Stroke and Brush Tip boxes (at least one stays on); Show
///   Search Bar and Show Recent Brushes; Import Brushes… with [`import`](Self::import). The app adds its own rows to each section with
///   [`gear_rows`](Self::gear_rows).
/// - **Presets.** The browser, with the scale slider (0.15 to 2.0) in its footer. The tip alone is a grid with the
///   size as each caption; the name or the stroke is a list, with the stroke band while the stroke shows. A click
///   picks and keeps the picker open; a double click or Enter picks and closes it.
/// - **Compact form.** [`compact`](Self::compact) leaves out the search row, the gear and the browser and keeps the
///   field, the popover with its head, the revert and the chip; [`rows`](Self::rows) draws the app's rows under the head.
/// - **Opening.** The closed field, or the app at a point with [`open_at`](Self::open_at) (a right-click on the
///   canvas), without the field. With [`resizable`](Self::resizable) the popover's grips resize it and the size is
///   saved.
/// - **Closing.** The popover's own: a press outside, Escape, and the picks that open something else
///   ([`BrushPick::closes`]). Escape also reports [`BrushPresetPickerOutput::reverted`].
#[must_use = "show the picker with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
#[pattern(probe(BrushPresetPicker<'static, u32>))]
pub struct BrushPresetPicker<'a, K: Value + Eq + Hash + MemoProps> {
    label: Label,
    current: Bind<'a, Option<K>>,
    source: &'a PresetSource<'a, K>,
    state: Bind<'a, BrushPickerState<K>>,
    values: BrushPickerValues,
    /// The largest diameter the app's engine paints; 5000 until set.
    #[prop(quantity = "pixels")]
    max_diameter: f64,
    /// How the head's Size slider spreads the sizes ([`BrushSizeField::scale`]); a log track without it.
    #[prop]
    size_scale: Option<SliderScale>,
    /// Shows Import Brushes… in the gear menu.
    #[prop(flag)]
    import: bool,
    /// The app's rows of the gear menu, added to each section.
    #[prop]
    gear_rows: Option<GearRows>,
    /// Edge grips resize the popover, and the size the user leaves it at is saved under this key.
    #[prop]
    resizable: Option<SaveKey>,
    /// With `resizable`, the size the popover opens with while none is saved; it hangs centred under the field.
    #[prop(quantity = "points")]
    centered_size: Option<Vec2>,
    opened_at: Option<(Pos2, Bind<'a, bool>)>,
    /// The compact form: the popover shows only the head (Size, Hardness for round tips, the tip widget), without the
    /// search row, the gear or the browser.
    #[prop]
    compact: bool,
    /// Commit field edits and close on Enter when the field leaves the submit intent available.
    #[prop]
    close_on_enter: bool,
    /// Whether the picker takes input: off disables its field, its head and its popover. It is enabled by default.
    #[prop]
    enabled: bool,
    /// App rows drawn under the head. The head may draw them more than once in a pass (its measuring run, then the
    /// visible one), so the callback keeps its captured values for each call.
    #[prop(name = "rows", boxed = "FnMut(&mut Ui) + 'a")]
    app_rows: Option<AppRows<'a>>,
    /// Paints the brush's current tip on the chip, as the app's engine draws it (its falloff, angle and roundness, a
    /// sampled tip's shape); without it the chip shows the picked preset's tip.
    #[prop]
    tip: Option<FacePaint>,
    /// The presets the recent row takes its tiles from: the picker's presets built to show the tip alone, so the row
    /// shows tips whatever parts the presets below show. Without it the row takes the picker's source.
    #[prop]
    recent_source: Option<&'a PresetSource<'a, K>>,
}

/// The app's rows under the picker's head.
type AppRows<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

impl<'a, K: Value + Eq + Hash + MemoProps> BrushPresetPicker<'a, K> {
    /// A picker named `label` over the presets of `source` (build each row with [`brush_row`](super::brush_row)),
    /// holding the preset the brush was picked from in `current`, its view in `state` and the brush's `values`.
    pub fn new(
        label: impl Into<Label>,
        current: Bind<'a, Option<K>>,
        source: &'a PresetSource<'a, K>,
        state: Bind<'a, BrushPickerState<K>>,
        values: BrushPickerValues,
    ) -> Self {
        Self {
            label: label.into(),
            current,
            source,
            state,
            values,
            max_diameter: DEFAULT_MAX_DIAMETER,
            size_scale: None,
            import: false,
            gear_rows: None,
            resizable: None,
            centered_size: None,
            opened_at: None,
            compact: false,
            close_on_enter: false,
            enabled: true,
            app_rows: None,
            tip: None,
            recent_source: None,
        }
    }

    /// Opens the popover at `at`, a point in the parent's layer space, while `open` is true, and shows no field: the
    /// app opens it (a right-click on the canvas) and every close writes `false`.
    pub fn open_at(mut self, at: Pos2, open: Bind<'a, bool>) -> Self {
        self.opened_at = Some((at, open));
        self
    }

    /// Shows the picker and returns this pass's edits and picks, in order.
    pub fn show(self, ui: &mut Ui) -> BrushPresetPickerOutput<K> {
        let BrushPresetPicker {
            label,
            mut current,
            source,
            mut state,
            values,
            max_diameter,
            size_scale,
            import,
            gear_rows,
            resizable,
            centered_size,
            mut opened_at,
            compact,
            close_on_enter,
            enabled,
            mut app_rows,
            tip: tip_paint,
            recent_source,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<BrushPresetWords>();
        let name: std::sync::Arc<str> = std::sync::Arc::from(label.as_str());
        let shown = Stack::new().label(label.clone()).enabled(enabled).show(ui, |ui, cx| {
            let before = match state.reborrow().read(cx) {
                Some(Mixed::Same(held)) => held,
                _ => BrushPickerState::new(),
            };
            let parts = before.parts.normalised();
            let held = match current.reborrow().read(cx) {
                Some(Mixed::Same(held)) => held,
                _ => None,
            };
            let has_current = held.as_ref().is_some_and(|key| source.rows(ui.ctx(), &env).iter().any(|row| !row.is_group() && row.key == *key));
            let mut browser = before.browser.clone();
            let measuring = ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx());
            // A request made while this picker was open; the opening pass reveals the current preset itself.
            // A picker the host closed since then opens no groups and keeps the request.
            let closed = opened_at.as_mut().is_some_and(|(_, open)| !matches!(open.reborrow().read(cx), Some(Mixed::Same(true))));
            let reveal = before.reveal.clone().filter(|_| !closed && cx.memory::<WasOpen>().0);
            if let Some(key) = &reveal {
                browser.open_around(source.rows(ui.ctx(), &env).as_slice(), key, DefaultOpen::All);
            }
            let next_parts = Cell::new(parts);
            let next_search = Cell::new(before.search);
            let next_recent_row = Cell::new(before.recent_row);
            let on_recent = Cell::new(false);
            let recent_picked = Cell::new(false);
            let tool_picks: RefCell<Vec<BrushPick<K>>> = RefCell::new(Vec::new());
            let (mut diameter, mut hardness, mut tip) = (EditEvents::new(), EditEvents::new(), EditEvents::new());
            let mut out_of_range = None;
            let mut invalid_entry = None;
            let close_now = Cell::new(false);
            let browser_id = ui.scope_id().with("browser");
            let head = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                let mut sent = Vec::new();
                let props = HeadProps { values, max_diameter, size_scale: size_scale.map(HeadScale::of), sent: Outbox::new(&mut sent) };
                let _ = MemoView::new("head", props, head_view).show(ui);
                for edits in sent {
                    (diameter, hardness, tip, out_of_range) = (edits.diameter, edits.hardness, edits.tip, edits.out_of_range);
                    // Text that is no number closes the picker, whatever the keys of the pass said.
                    if edits.invalid_entry.is_some() {
                        invalid_entry = edits.invalid_entry;
                        close_now.set(true);
                    }
                }
                if close_on_enter && out_of_range.is_some() {
                    // The host opens the alert after this show. Keep its Submit from closing the picker first.
                    let _ = keys::take_submit(ui.ctx());
                }
                if let Some(rows) = app_rows.as_mut() {
                    rows(ui);
                }
            };
            // The buttons and the gear at the reading end of the browser's search row.
            let tools = |ui: &mut Ui| {
                let mut sent = Vec::new();
                let props = ToolsProps {
                    has_current,
                    held: held.clone(),
                    parts,
                    search: before.search,
                    recent_row: before.recent_row,
                    import,
                    browser_id,
                    gear_rows,
                    sent: Outbox::new(&mut sent),
                };
                let _ = MemoView::new("tools", props, tools_view::<K>).show(ui);
                for run in sent {
                    *tool_picks.borrow_mut() = run.picks;
                    next_parts.set(run.parts);
                    next_search.set(run.search);
                    next_recent_row.set(run.recent_row);
                }
            };
            // The recent row under the search row: its picks join the browser's, so the picker picks and closes as
            // for a preset below. Its tiles are keyed by preset and tool, since one preset can stand there once per
            // tool; a key that stays with its entry keeps the focus on it when the row reorders. The entry picked is
            // kept to report its size and tool.
            let recent_entries = if compact || !before.recent_row { Vec::new() } else { before.recent.clone() };
            let recent_id = browser_id.with("recent");
            let recent_pick: Cell<Option<usize>> = Cell::new(None);
            let identity = |entry: &RecentBrush<K>| (entry.key.clone(), entry.tool.as_ref().map(|tool| tool.id.clone()));
            let band = |ui: &mut Ui| {
                let all = recent_source.unwrap_or(source).rows(ui.ctx(), &env);
                let sizes = NumberCodec::new(env.units().reader(None), 0);
                let rows: Vec<PresetRow<(K, Option<String>)>> = recent_entries
                    .iter()
                    .filter_map(|entry| {
                        let row = all.iter().find(|row| !row.is_group() && row.key == entry.key)?;
                        let mut row = row.clone().with_key(identity(entry));
                        row.depth = 0;
                        if let Some(size) = entry.size.filter(|size| size.is_finite()) {
                            row.caption = Some(sizes.format(&Some(size.round())));
                        }
                        let named = match &entry.tool {
                            Some(tool) => {
                                let named = words.recent_entry.fill(&[("name", &row.label), ("tool", &tool.name)]);
                                row.tooltip = Some(named.clone());
                                row.badges.push(TileBadge::new(
                                    BadgeSlot::EndTop,
                                    BadgeKind::Glyph(tool.icon.clone()),
                                    Tone::Neutral,
                                    Some(Label::from(tool.name.clone())),
                                ));
                                named
                            }
                            None => row.label.clone(),
                        };
                        // The name says the size the tile shows, the entry's own where it has one.
                        let size = row.caption.clone().unwrap_or_default();
                        row.accessible_name = Some(words.preset_size.fill(&[("name", &named), ("size", &size)]));
                        Some(row)
                    })
                    .collect();
                if rows.is_empty() {
                    return Vec::new();
                }
                let listed = PresetSource::listed(&rows);
                let mut view = PresetState::new();
                let mut row = PresetBrowser::new(words.recent.clone(), Bind::bound(&mut view), &listed)
                    .browser_id(recent_id)
                    .view_lock(PresetView::Grid)
                    .cell_shape(CellShape::Square)
                    .row_menu(PresetRowMenu::Off)
                    .max_rows(1)
                    .room_height(RECENT_ROOM);
                if let Some(entry) = held.as_ref().and_then(|key| recent_entries.iter().find(|entry| entry.key == *key)) {
                    row = row.selection(Bind::given(Selection::single(identity(entry))));
                }
                let out = row.show(ui);
                on_recent.set(out.response.contains_pointer());
                let picks: Vec<_> = out
                    .events
                    .into_iter()
                    .filter_map(|event| {
                        let (id, activate, mods) = match event {
                            PresetEvent::Select { key, mods, .. } => (key, false, mods),
                            PresetEvent::Activate { key, mods, .. } => (key, true, mods),
                            _ => return None,
                        };
                        let at = recent_entries.iter().position(|entry| identity(entry) == id)?;
                        let entry = recent_entries.get(at)?;
                        recent_pick.set(Some(at));
                        let key = entry.key.clone();
                        Some(if activate { PresetEvent::activate(key, mods) } else { PresetEvent::select(key, mods) })
                    })
                    .collect();
                // A pick of the row's own (the pointer is on it or its collection has the focus), not the row following the
                // brush.
                let list = PresetBrowser::<(K, Option<String>)>::list_id(recent_id);
                let focused = craft_ui::runtime::focus::focused_rec(ui.ctx()).is_some_and(|rec| rec.stop.id == list || rec.stop.root == list);
                recent_picked.set(recent_picked.get() || (!picks.is_empty() && (on_recent.get() || focused)));
                picks
            };
            let mut picker = PresetPicker::new(words.picker.clone(), current.reborrowed(), source, Bind::bound(&mut browser))
                .field(PickerField::Chip)
                .caption(NumberCodec::new(env.units().reader(None), 0).format(&Some(values.diameter.round())))
                .caption_range((1.0..=max_diameter.round(), 0))
                .cell_shape(CellShape::Square)
                .view(if parts.tip_only() { PresetView::Grid } else { PresetView::List })
                .list_columns(list_cell_aspect(before.browser.zoom))
                .browser(!compact)
                .toolbar(true)
                .search(before.search)
                .keep_open()
                .close_on_enter(close_on_enter)
                .stays_under_modal()
                .thumb_range(BRUSH_THUMBS)
                .footer(PresetFooterOptions::new().new_group(false))
                .browser_id(browser_id)
                .head(head)
                .close_flag(&close_now)
                .tools(tools)
                .band(band);
            if let Some(key) = resizable.clone() {
                picker = picker.resizable(key);
            }
            if let Some(size) = centered_size {
                picker = picker.centered_size(size);
            }
            if let Some(paint) = tip_paint.clone() {
                picker = picker.face_thumb(paint);
            }
            if let Some(key) = reveal {
                picker = picker.reveal(key);
            }
            if let Some((at, open)) = opened_at.as_mut() {
                picker = picker.at(*at).opened(open.reborrowed());
            }
            let mut out = picker.show(ui);
            let mut picks = tool_picks.take();
            let recent_entry = recent_pick.get().and_then(|at| recent_entries.get(at)).filter(|entry| out.picked.as_ref() == Some(&entry.key));
            if let Some(entry) = recent_entry {
                picks.insert(0, BrushPick::Recent { entry: entry.clone(), closes: out.closed });
            } else if let Some(key) = out.picked.clone() {
                picks.insert(0, if out.closed { BrushPick::Activate(key) } else { BrushPick::Select(key) });
            }
            picks.extend(picks_of(std::mem::take(&mut out.events)));
            let mut after = BrushPickerState {
                browser,
                parts: next_parts.get(),
                search: next_search.get(),
                recent_row: next_recent_row.get(),
                recent: before.recent.clone(),
                holding: before.holding,
                held: before.held.clone(),
                // A closed picker leaves the request to the open one, and a measuring run leaves it to the real run.
                reveal: before.reveal.clone().filter(|_| measuring || !out.open),
            };
            // The row holds its order while the pointer is on it in the open picker, then notes the preset picked.
            after.hold_recent(out.open && on_recent.get());
            // The host notes the brush in use, with its size and tool, each frame (`note_recent`), so a pick here joins
            // the row once the app applied it; a preset deleted meanwhile leaves the row now.
            let rows = source.rows(ui.ctx(), &env);
            let _ = after.note_recent(None, |key| rows.iter().any(|row| !row.is_group() && row.key == *key));
            let mut settings = None;
            if after != before {
                let event = EditEvent::set(Mixed::Same(before.clone()), after.clone(), name.clone(), None);
                state.reborrow().write(cx, &event);
                settings = (after.settings() != before.settings()).then(|| after.settings());
            }
            if !measuring {
                cx.memory::<WasOpen>().0 = out.open;
            }
            let (reverted, reverted_preset, first_pick) =
                escape_revert(cx.memory::<Option<Opened<K>>>(), values, &held, &out, recent_picked.get(), [&diameter, &hardness], &tip);
            BrushPresetPickerOutput {
                response: out.edit.response.clone(),
                edit: Some(out.edit),
                diameter,
                hardness,
                tip,
                out_of_range,
                invalid_entry,
                reverted,
                reverted_preset,
                first_pick,
                open: out.open,
                picks,
                settings,
            }
        });
        match shown.inner {
            Some(output) => output,
            None => BrushPresetPickerOutput {
                response: shown.output,
                edit: None,
                diameter: EditEvents::new(),
                hardness: EditEvents::new(),
                tip: EditEvents::new(),
                out_of_range: None,
                invalid_entry: None,
                reverted: None,
                reverted_preset: None,
                first_pick: false,
                open: false,
                picks: Vec::new(),
                settings: None,
            },
        }
    }
}

/// Every input of the picker's head: the brush values it shows, the largest diameter and the Size track, and an
/// outbox for its edits.
#[derive(MemoProps)]
struct HeadProps<'a> {
    values: BrushPickerValues,
    max_diameter: f64,
    size_scale: Option<HeadScale>,
    sent: Outbox<'a, HeadEdits>,
}

/// The Size track as a head prop: the key follows the variant and what it holds, a custom curve by its functions'
/// addresses, as [`SliderScale`]'s own equality compares them.
#[derive(Clone, Copy, MemoProps)]
enum HeadScale {
    Linear,
    Log,
    Power(f32),
    Table(&'static [(f64, f64)]),
    Custom {
        #[memo_props(hash = "a fn pointer: its address names the code, which captures nothing")]
        position: fn(f64, f64, f64) -> f64,
        #[memo_props(hash = "a fn pointer: its address names the code, which captures nothing")]
        value_at: fn(f64, f64, f64) -> f64,
    },
    Other(OtherScale),
}

/// A track [`HeadScale`] has no variant for.
#[derive(Clone, Copy, MemoProps)]
#[memo_props(every_pass = "a track the head does not know how to key: the head runs every pass rather than miss a change")]
struct OtherScale(SliderScale);

impl HeadScale {
    fn of(scale: SliderScale) -> Self {
        match scale {
            SliderScale::Linear => HeadScale::Linear,
            SliderScale::Log => HeadScale::Log,
            SliderScale::Power(k) => HeadScale::Power(k),
            SliderScale::Table(table) => HeadScale::Table(table),
            SliderScale::Custom { position, value_at, .. } => HeadScale::Custom { position, value_at },
            other => HeadScale::Other(OtherScale(other)),
        }
    }

    fn scale(self) -> SliderScale {
        match self {
            HeadScale::Linear => SliderScale::Linear,
            HeadScale::Log => SliderScale::Log,
            HeadScale::Power(k) => SliderScale::Power(k),
            HeadScale::Table(table) => SliderScale::Table(table),
            HeadScale::Custom { position, value_at } => SliderScale::custom(position, value_at),
            HeadScale::Other(OtherScale(scale)) => scale,
        }
    }
}

/// What a run of the head reports: the Size, Hardness and angle widget edits, and a value typed out of range.
struct HeadEdits {
    diameter: EditEvents<f64>,
    hardness: EditEvents<f64>,
    tip: EditEvents<TipAngle>,
    out_of_range: Option<RangeAlert>,
    invalid_entry: Option<RangeAlert>,
}

/// The head: the angle widget, Size and Hardness, then a divider. A memoized view, so a drag of its Size runs it
/// alone and the presets below replay.
fn head_view(props: &mut HeadProps<'_>, ui: &mut Ui) {
    let words = Env::of(ui).words::<BrushPresetWords>();
    let (values, max_diameter, size_scale) = (props.values, props.max_diameter, props.size_scale);
    let mut edits =
        HeadEdits { diameter: EditEvents::new(), hardness: EditEvents::new(), tip: EditEvents::new(), out_of_range: None, invalid_entry: None };
    Row::new().show(ui, |ui, _| {
        if let Some(angle) = values.tip {
            edits.tip =
                TipEllipse::new(words.tip.clone(), Bind::given(angle)).tooltip(words.tip_tooltip.clone()).least_roundness(0.0).show(ui).events;
        }
        Stack::new().show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                // A sampled tip's own size: the button sets it back, and rests dim while the size is that already.
                if let Some(original) = values.sampled.filter(|size| size.is_finite()).map(|size| size.round().clamp(1.0, max_diameter.max(1.0))) {
                    let restore = IconButton::new(IconSpec::svg(IconId::new("reset")))
                        .label(words.restore_size.clone())
                        .tooltip(words.restore_size.clone())
                        .enabled(values.diameter.round() != original.round())
                        .show(ui);
                    if clicked(&restore) {
                        edits.diameter.push(EditEvent::set(Mixed::Same(values.diameter), original, words.size.as_str().into(), None));
                    }
                }
                let mut size = BrushSizeField::new(words.size.clone(), Bind::given(values.diameter), max_diameter)
                    .controls_tooltip(words.size_tooltip.clone())
                    .invalid_entries();
                if let Some(original) = values.sampled {
                    size = size.restore(original);
                }
                if let Some(scale) = size_scale {
                    size = size.scale(scale.scale());
                }
                let size = size.show(ui);
                if !size.edit.events.is_empty() {
                    edits.diameter = size.edit.events;
                }
                edits.out_of_range = size.out_of_range;
                edits.invalid_entry = size.invalid_entry;
            });
            // A sampled tip has no hardness: the row stays, greyed and empty, so the presets below do not move.
            let hardness = values.hardness.map(|value| (value, true)).or(values.sampled.map(|_| (0.0, false)));
            if let Some((value, enabled)) = hardness {
                let field = SliderField::new(words.hardness.clone(), Bind::given(value * 100.0), 0.0..=100.0)
                    .step(1.0)
                    .unit_kind(UnitKind::Percent)
                    .controls_tooltip(words.hardness_tooltip.clone())
                    .invalid_entries();
                let field = if enabled { field } else { field.enabled(false).blank_when_disabled() };
                let field = field.show(ui);
                // The number read in front of a cut ("8" of "8 30") is no value: the hardness stays.
                edits.hardness = if field.invalid_entry.is_some() {
                    EditEvents::new()
                } else {
                    field.edit.events.map(|percent| (percent / 100.0).clamp(0.0, 1.0))
                };
                edits.out_of_range = field.out_of_range.or(edits.out_of_range.take());
                edits.invalid_entry = field.invalid_entry.or(edits.invalid_entry.take());
            }
        });
    });
    Divider::horizontal().show(ui);
    props.sent.send(edits);
}

/// Every input of the search row's buttons and gear menu, and an outbox for what a run reports.
#[derive(MemoProps)]
struct ToolsProps<'a, K: 'static> {
    has_current: bool,
    held: Option<K>,
    parts: BrushCardParts,
    search: bool,
    recent_row: bool,
    import: bool,
    browser_id: egui::Id,
    #[memo_props(hash = "a fn pointer: its address names the code, which captures nothing")]
    gear_rows: Option<GearRows>,
    sent: Outbox<'a, ToolsRun<K>>,
}

/// What a run of the search row's tools reports: the picks, and the parts, Show Search Bar and Show Recent Brushes as
/// the gear left them.
struct ToolsRun<K> {
    picks: Vec<BrushPick<K>>,
    parts: BrushCardParts,
    search: bool,
    recent_row: bool,
}

/// The Brush Settings and New Brush Preset buttons and the gear menu. A memoized view: it runs while its menu is
/// open, and replays while nothing it shows changes.
fn tools_view<K: Value + Eq + Hash + MemoProps>(props: &mut ToolsProps<'_, K>, ui: &mut Ui) {
    let words = Env::of(ui).words::<BrushPresetWords>();
    let ToolsProps { has_current, ref held, parts, search, recent_row, import, browser_id, gear_rows, .. } = *props;
    let held = held.clone();
    let mut picks = Vec::new();
    let next_parts = Cell::new(parts);
    let next_search = Cell::new(search);
    let next_recent_row = Cell::new(recent_row);
    Row::new().show(ui, |ui, _| {
        let icon = |name: &'static str| IconSpec::svg(IconId::new(name));
        let settings = IconButton::new(icon("adjustments")).label(words.settings.clone()).tooltip(words.settings.clone()).show(ui);
        if clicked(&settings) {
            picks.push(BrushPick::OpenSettings);
        }
        let new_preset = IconButton::new(icon("plus")).label(words.new_preset.clone()).tooltip(words.new_preset_tooltip.clone()).show(ui);
        if clicked(&new_preset) {
            picks.push(BrushPick::NewPreset);
        }
        let gear = IconButton::new(icon("settings")).label(words.options.clone()).tooltip(words.options.clone()).show(ui);
        let _ = Menu::new(words.options.clone()).opened_by(&gear, Trigger::Click).show(ui, |ui, _| {
            let app_rows = |ui: &mut Ui, section: GearSection| {
                if let Some(rows) = gear_rows {
                    rows(ui, section);
                }
            };
            if MenuItem::new(words.menu_new.clone()).show(ui).ran {
                picks.push(BrushPick::NewPreset);
            }
            app_rows(ui, GearSection::Create);
            Divider::horizontal().show(ui);
            let on_current = |row: MenuItem<'static>| {
                let row = row.enabled(has_current);
                if has_current { row } else { row.tooltip(TooltipSpec::new(words.no_current.clone()).disabled_text(words.no_current.clone())) }
            };
            if on_current(MenuItem::new(words.menu_rename.clone())).show(ui).ran
                && let Some(key) = held.as_ref()
            {
                PresetBrowser::request_rename(ui.ctx(), browser_id, key);
            }
            if on_current(MenuItem::new(words.menu_delete.clone())).show(ui).ran
                && let Some(key) = held.clone()
            {
                picks.push(BrushPick::List(PresetEvent::Delete(key)));
            }
            app_rows(ui, GearSection::Preset);
            Divider::horizontal().show(ui);
            for (part, label) in
                [(BrushCardPart::Name, &words.part_name), (BrushCardPart::Stroke, &words.part_stroke), (BrushCardPart::Tip, &words.part_tip)]
            {
                let on = next_parts.get().get(part);
                if MenuItem::new(label.clone()).check(on).keep_open(true).show(ui).ran {
                    next_parts.set(next_parts.get().set(part, !on));
                }
            }
            app_rows(ui, GearSection::Parts);
            Divider::horizontal().show(ui);
            let shown = next_search.get();
            if MenuItem::new(words.search_bar.clone()).check(shown).keep_open(true).show(ui).ran {
                next_search.set(!shown);
            }
            let recent_shown = next_recent_row.get();
            if MenuItem::new(words.recent_row.clone()).check(recent_shown).keep_open(true).show(ui).ran {
                next_recent_row.set(!recent_shown);
            }
            app_rows(ui, GearSection::View);
            Divider::horizontal().show(ui);
            app_rows(ui, GearSection::LibraryStart);
            if import && MenuItem::new(words.menu_import.clone()).show(ui).ran {
                picks.push(BrushPick::Import);
            }
            app_rows(ui, GearSection::Library);
            if gear_rows.is_some() {
                Divider::horizontal().show(ui);
                app_rows(ui, GearSection::End);
            }
        });
    });
    props.sent.send(ToolsRun { picks, parts: next_parts.get(), search: next_search.get(), recent_row: next_recent_row.get() });
}

/// Keeps what Escape goes back to while the popover is open and returns what Escape sets back, if any: the values and,
/// when a preset was picked since the popover opened, the preset it opened with.
///
/// The pass the popover shows open first takes `values` and `preset` as the opening ones; the head's edits become the
/// values it last set. A pick keeps the opening ones: Escape then sets back every value the picker opened with.
fn escape_revert<K: Clone>(
    opened: &mut Option<Opened<K>>,
    values: BrushPickerValues,
    preset: &Option<K>,
    out: &craft_ui::patterns::presets::PresetPickerOutput<K>,
    from_recent: bool,
    [diameter, hardness]: [&EditEvents<f64>; 2],
    tip: &EditEvents<TipAngle>,
) -> (Option<BrushPickerValues>, Option<Option<K>>, bool) {
    let shown = out.open || out.closed_as.is_some();
    let now = BrushPickerValues {
        diameter: diameter.landed().copied().unwrap_or(values.diameter),
        hardness: hardness.landed().copied().or(values.hardness),
        tip: tip.landed().copied().or(values.tip),
        sampled: values.sampled,
    };
    let (mut reverted, mut reverted_preset, mut first_pick) = (None, None, false);
    if shown {
        let held = opened.get_or_insert_with(|| Opened::new(values, preset.clone()));
        if now != values {
            held.typed = now;
        }
        // A pick from the recent row starts over from what it brings, as before: Escape keeps it.
        let picked = out.picked.is_some() && !from_recent;
        first_pick = picked && !held.picked;
        held.picked |= picked;
        if out.closed_as == Some(CloseReason::Escape) {
            if held.picked {
                // A pick replaced the values the head set, so everything goes back to the opening. The app puts back
                // the brush it held before the first pick, which may carry the head's edits, so every opening value
                // goes back even where the pick already brought it.
                reverted = Some(held.opened);
                reverted_preset = Some(held.preset.clone());
            } else {
                reverted = Some(held.revert(now)).filter(|back| *back != now);
            }
        }
    }
    if !out.open || (from_recent && out.picked.is_some()) {
        *opened = None;
    }
    (reverted, reverted_preset, first_pick)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{BrushPickerState, GearSection, RecentBrush, RecentTool};
    use craft_behavior::IconId;
    use craft_ui::testing::trial;

    /// The app's rows of the library block can come before Import Brushes… and after it.
    #[trial]
    fn the_library_start_section_comes_before_the_library_section() {
        assert!(GearSection::View < GearSection::LibraryStart);
        assert!(GearSection::LibraryStart < GearSection::Library);
        assert!(GearSection::Library < GearSection::End);
    }

    fn keys(state: &BrushPickerState<u32>) -> Vec<u32> {
        state.recent.iter().map(|entry| entry.key).collect()
    }

    /// While the pointer is on the recent row the row keeps its order; once the hold ends, every preset picked
    /// during it goes to the front in the order it was picked.
    #[trial]
    fn a_hold_keeps_the_order_until_it_ends() {
        let mut state = BrushPickerState::<u32>::new();
        state.recent = vec![RecentBrush::new(1), RecentBrush::new(2), RecentBrush::new(3)];
        state.hold_recent(true);
        assert!(state.note_recent(Some(RecentBrush::new(3)), |_| true));
        assert!(state.note_recent(Some(RecentBrush::new(2)), |_| true));
        assert_eq!(keys(&state), vec![1, 2, 3], "the row keeps its order during the hold");
        state.hold_recent(false);
        assert_eq!(keys(&state), vec![2, 3, 1], "both picks count, the last one first");
        assert!(!state.release_recent(), "the hold has ended");
    }

    /// One preset used in two tools is two entries; a size change of the brush in front follows into its entry
    /// instead of adding one.
    #[trial]
    fn an_entry_is_a_preset_in_a_tool_and_keeps_its_last_size() {
        let tool = |id: &str| RecentTool::new(id, id, IconId::new("brush"));
        let mut state = BrushPickerState::<u32>::new();
        assert!(state.note_recent(Some(RecentBrush::new(1).size(30.0).tool(tool("brush"))), |_| true));
        assert!(state.note_recent(Some(RecentBrush::new(1).size(40.0).tool(tool("brush"))), |_| true));
        assert_eq!(state.recent.len(), 1, "a size change is no new entry");
        assert_eq!(state.recent[0].size, Some(40.0), "the entry keeps the size last used");
        assert!(state.note_recent(Some(RecentBrush::new(1).size(40.0).tool(tool("eraser"))), |_| true));
        assert_eq!(state.recent.len(), 2, "the same preset in another tool is another entry");
        assert!(state.note_recent(Some(RecentBrush::new(1).size(12.0).tool(tool("brush"))), |_| true));
        assert_eq!(state.recent.len(), 2, "using it again moves the entry, not a copy");
        assert_eq!(state.recent[0].tool.as_ref().map(|t| t.id.as_str()), Some("brush"));
        assert_eq!(state.recent[0].size, Some(12.0));
    }
}
