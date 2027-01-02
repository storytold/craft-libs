//! [`PatternFillEditor`].

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use super::{PatternColors, PatternFillOptions, PatternSwatch, PatternWords};
use craft_behavior::{EditEvent, EditEvents, IconId, Mixed, NumberCodec, Selection};
use craft_color_ui::ui::{ColorPopover, PickedColor};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, FieldLayout, Outcome, Props as _, Remember as _, Show as _, ShowContainer as _, SideLabel, Sizing, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::patterns::presets::{
    CellShape, PresetBrowser, PresetFns, PresetPicker, PresetRow, PresetRowMenu, PresetSource, PresetState, PresetView,
};
use craft_ui::primitives::{ContentPainterCx, FacePaint};
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::text::{NumberField, RangeAlert};
use craft_ui::value_drag::AngleDial;
use egui::{Rect, Response, Ui};

/// The angle of the dial runs over a full turn each way.
pub(super) const ANGLE_RANGE: std::ops::RangeInclusive<f64> = -360.0..=360.0;

/// A host's settings for the bitmap mode's pattern picker: it takes the picker the editor builds and returns it with
/// the host's props, such as a gear menu in the browser's toolbar (`tools`), a bar above the presets (`head`), groups
/// closed until the user opens one (`default_open`), a resizable popover (`resizable`) or the field's thumbnail size
/// (`face_thumb_size`). The editor keeps the value and the edits.
///
/// The editor uses only the picker's pick. The rest of the picker's output has no effect here: props that report
/// through it (`action_rows`, `edit_face`, a row menu, the browser's rename, delete and footer events) get no result
/// back. Closures the host passes (`tools`, `head`) run as the host wrote them.
///
/// `'f` is how long the closure lives: a borrowing closure for [`PatternFillEditor::pattern_picker`], `'static` for
/// [`PatternFillDialog::pattern_picker`](super::PatternFillDialog::pattern_picker), which keeps it.
pub type PatternPickerFn<'f> = dyn for<'p> Fn(PresetPicker<'p, String>) -> PresetPicker<'p, String> + Send + Sync + 'f;

/// What [`PatternFillEditor`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PatternFillOutput {
    /// The editor's response.
    pub response: Response,
    /// The edits of the options this pass, in order: a pick, a check box, Snap to Origin and a typed value are `Set`;
    /// a scrub or a dial drag is a gesture. The binding holds the new value when it writes through.
    pub events: EditEvents<PatternFillOptions>,
    /// A value typed into the Scale or the Angle field outside its range, or a Scale with a fraction, in the pass it
    /// committed (Enter, Tab, focus loss); never for a scrub, a step or a dial drag. The field holds the closest value
    /// and `events` carries it. Worded as the reference words its alert: Scale as a whole number and Angle as a number
    /// with two decimals, both without a unit ("An integer between 1 and 1000 is required."). The host shows it.
    pub out_of_range: Option<RangeAlert>,
    /// Whether "Create a new preset from this pattern" was pressed this pass ([`PatternFillEditor::new_preset`]): the
    /// host copies the current pattern into a new preset. The options do not change.
    pub new_preset: bool,
}

impl Outcome for PatternFillOutput {
    type Value = PatternFillOptions;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// One pattern fill editor body.
///
/// Bitmap mode ([`PatternFillOptions::colors`] `None`, Photoshop's Pattern Fill):
/// - The pattern picker: a thumbnail field opening a grid of every swatch, names in tooltips; "No patterns" when the
///   list is empty. With [`new_preset`](Self::new_preset), a "+" icon button right of it, "Create a new preset from
///   this pattern", reports its press in [`PatternFillOutput::new_preset`]. "Snap to Origin" beside them sets the
///   phase to (0, 0).
/// - "Angle": an angle dial, tooltip "Rotate the pattern", and a degree number field (two decimals), both -360 to
///   360. "Scale": a whole percent number field, [`PatternFillOptions::SCALE`], tooltip "Set the pattern scaling". A
///   tooltip is also its control's accessible description. A value typed into either field outside its range, or a
///   Scale with a fraction, inserts the closest value and is reported in [`PatternFillOutput::out_of_range`]. "Link
///   with Layer" check box.
///
/// Preset mode (`colors` set, PowerPoint's Pattern fill): a grid of the swatches, then Foreground and Background
/// colour chips.
///
/// A tile shows its swatch's [`picture`](PatternSwatch::picture); without one, the swatch's name. Keyboard: Tab
/// through the fields; the grid takes arrows. Right to left the rows mirror. The editor is the body a host passes to
/// a paint chip's pattern editor.
///
/// A host with a pattern library in folders gives its own rows ([`patterns`](Self::patterns)) and its picker settings
/// ([`pattern_picker`](Self::pattern_picker)); without them the picker lists the swatches flat with its defaults.
#[must_use = "show the editor with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct PatternFillEditor<'a> {
    label: Label,
    options: Bind<'a, PatternFillOptions>,
    swatches: &'a [PatternSwatch],
    patterns: Option<&'a PresetSource<'a, String>>,
    pattern_picker: Option<&'a PatternPickerFn<'a>>,
    /// Bitmap mode shows the "Create a new preset from this pattern" button.
    new_preset: bool,
}

impl<'a> PatternFillEditor<'a> {
    /// The editor named `label` over `options`, offering `swatches`.
    pub fn new(label: impl Into<Label>, options: Bind<'a, PatternFillOptions>, swatches: &'a [PatternSwatch]) -> Self {
        PatternFillEditor { label: label.into(), options, swatches, patterns: None, pattern_picker: None, new_preset: false }
    }

    /// The rows the pattern picker and the preset grid list in place of the flat swatches: the host's library with
    /// its folders (group rows) and patterns, keyed by [`PatternSwatch::id`]. Each row brings its own preview: the
    /// swatches' pictures are not used for these rows. In bitmap mode the swatches still decide whether there are
    /// patterns at all, so the rows should list the same patterns.
    pub fn patterns(mut self, patterns: &'a PresetSource<'a, String>) -> Self {
        self.patterns = Some(patterns);
        self
    }

    /// The host's settings for the bitmap mode's pattern picker ([`PatternPickerFn`]): a gear menu, a bar above the
    /// presets, folders closed until the user opens one, a resize grip. Without them the picker keeps its defaults.
    pub fn pattern_picker(mut self, adjust: &'a PatternPickerFn<'a>) -> Self {
        self.pattern_picker = Some(adjust);
        self
    }

    /// Shows the "+" button right of the pattern picker in bitmap mode, for a host that can add the current pattern
    /// to its library as a new preset. Off by default.
    pub fn new_preset(mut self) -> Self {
        self.new_preset = true;
        self
    }

    /// Draws the editor and reports the edit.
    pub fn show(self, ui: &mut Ui) -> PatternFillOutput {
        let PatternFillEditor { label, mut options, swatches, patterns, pattern_picker, new_preset } = self;
        let env = Env::of(ui);
        let words = env.words::<PatternWords>();
        let units = env.units();
        let name: Arc<str> = label.as_str().into();
        let flat = PresetSource::new(swatches, PresetFns::new(tile_rows));
        let rows = patterns.unwrap_or(&flat);
        let mut events = EditEvents::new();
        let mut out_of_range = None;
        let mut copied = false;
        let shown = FieldGroup::new(label).show(ui, |ui, cx| {
            events = EditEvents::new();
            out_of_range = None;
            copied = false;
            let Some(Mixed::Same(current)) = options.reborrow().read(cx) else { return };
            let mut state = cx.keep::<PresetState<String>>().clone();
            let mut next: EditEvents<PatternFillOptions> = EditEvents::new();
            if let Some(colors) = current.colors {
                let browser = Field::new(words.pattern.clone()).id_salt("grid").show(ui, |ui, _| {
                    PresetBrowser::new(words.pattern.clone(), Bind::bound(&mut state), rows)
                        .selection(Bind::given(Selection::single(current.pattern.clone())))
                        .cell_shape(CellShape::Square)
                        .view_lock(PresetView::Grid)
                        .row_menu(PresetRowMenu::Off)
                        .show(ui)
                        .events
                });
                for picked in browser.inner.into_iter().flatten().filter_map(selected_key) {
                    if picked != current.pattern {
                        next.push(set(&left(&next, &current), &name, |o| o.pattern = picked));
                    }
                }
                let base = left(&next, &current);
                next.extend(colour_row(ui, &words.foreground, "foreground", colors.foreground, &base, |c, color| c.foreground = color));
                let base = left(&next, &current);
                next.extend(colour_row(ui, &words.background, "background", colors.background, &base, |c, color| c.background = color));
            } else {
                if swatches.is_empty() {
                    Text::new(words.no_patterns.clone()).shade(Shade::Muted).show(ui);
                } else {
                    let (picked, copy, snapped) = Field::new(words.pattern.clone())
                        .id_salt("pattern")
                        .show(ui, |ui, _| {
                            Row::new()
                                .show(ui, |ui, _| {
                                    let picker = PresetPicker::pattern(
                                        words.pattern.clone(),
                                        Bind::given(Some(current.pattern.clone())),
                                        rows,
                                        Bind::bound(&mut state),
                                    );
                                    let picker = match pattern_picker {
                                        Some(adjust) => adjust(picker),
                                        None => picker,
                                    }
                                    .show(ui);
                                    let copy = new_preset
                                        && clicked(
                                            &IconButton::new(IconId::new("plus"))
                                                .id_salt("newPreset")
                                                .label(words.new_preset.clone())
                                                .tooltip(words.new_preset.clone())
                                                .show(ui),
                                        );
                                    let snap = Button::new(words.snap_to_origin.clone()).id_salt("snap").show(ui);
                                    (picker.picked, copy, clicked(&snap))
                                })
                                .inner
                        })
                        .inner
                        .flatten()
                        .unwrap_or_default();
                    if let Some(pattern) = picked.filter(|pattern| *pattern != current.pattern) {
                        next.push(set(&left(&next, &current), &name, |o| o.pattern = pattern));
                    }
                    if snapped {
                        next.push(set(&left(&next, &current), &name, |o| o.phase = [0.0, 0.0]));
                    }
                    copied = copy;
                }
                let angle = Field::new(words.angle.clone())
                    .id_salt("angle")
                    .side(SideLabel::new().scrub(true))
                    .show(ui, |ui, _| {
                        Row::new()
                            .show(ui, |ui, _| {
                                let dial = AngleDial::new(Bind::given(current.angle))
                                    .label(words.angle.clone())
                                    .tooltip(words.angle_tip.clone())
                                    .range(ANGLE_RANGE)
                                    .id_salt("dial")
                                    .show(ui)
                                    .events;
                                let typed = NumberField::new(words.angle.clone(), Bind::given(Some(current.angle)))
                                    .codec(NumberCodec::new(units.reader(Some(UnitKind::Degrees)), ANGLE_DECIMALS))
                                    .commit_decimals(ANGLE_DECIMALS)
                                    .unit_kind(UnitKind::Degrees)
                                    .range(ANGLE_RANGE)
                                    .id_salt("field")
                                    .show(ui);
                                // A field left empty keeps its value.
                                (dial, typed.edit.events.filter_map_or_cancel(|number| number), typed.out_of_range)
                            })
                            .inner
                    })
                    .inner
                    .flatten();
                let clamped = |v: f64| v.clamp(*ANGLE_RANGE.start(), *ANGLE_RANGE.end());
                // Both edits start from the same options, so when the dial moves in the pass the typed field commits (a click
                // on the dial ends the typing), the dial, the later action, wins, and the typed value it replaces is not
                // reported as inserted.
                if let Some((dial, typed, held)) = angle {
                    let base = left(&next, &current);
                    if dial.is_empty() {
                        if let Some(alert) = held {
                            out_of_range = Some(worded(alert, false, ANGLE_DECIMALS));
                        }
                        next.extend(typed.filter_map_or_cancel(|v| v.map(|v| edited(&base, |o| o.angle = clamped(v)))));
                    } else {
                        next.extend(dial.map(|v| edited(&base, |o| o.angle = clamped(v))));
                    }
                }
                let (scale, held) = Field::new(words.scale.clone())
                    .id_salt("scale")
                    .side(SideLabel::new().scrub(true))
                    .show(ui, |ui, _| {
                        let shown = NumberField::new(words.scale.clone(), Bind::given(Some(current.scale)))
                            .range(PatternFillOptions::SCALE)
                            .unit_kind(UnitKind::Percent)
                            .codec(NumberCodec::new(units.reader(Some(UnitKind::Percent)), SCALE_DECIMALS))
                            .whole_only(true)
                            .scrub_by_label()
                            .tooltip(words.scale_tip.clone())
                            .show(ui);
                        (shown.edit.events.filter_map_or_cancel(|number| number), shown.out_of_range)
                    })
                    .inner
                    .unwrap_or_default();
                if let Some(alert) = held {
                    out_of_range = Some(worded(alert, true, 0));
                }
                let base = left(&next, &current);
                next.extend(scale.filter_map_or_cancel(|v| v.map(|v| edited(&base, |o| o.scale = v))));
                let link = Field::new(words.link.clone())
                    .id_salt("link")
                    .layout(FieldLayout::After)
                    .sizing(Sizing::Content)
                    .show(ui, |ui, _| Checkbox::new(Bind::given(current.link)).show(ui).events)
                    .inner
                    .unwrap_or_default();
                let base = left(&next, &current);
                next.extend(link.map(|v| edited(&base, |o| o.link = v)));
            }
            for edit in &next {
                let _ = options.reborrow().write(cx, edit);
            }
            events = next;
            *cx.keep::<PresetState<String>>() = state;
        });
        PatternFillOutput { response: shown.output, events, out_of_range, new_preset: copied }
    }
}

/// The decimals the Angle field shows and commits: the reference's range alert writes its ends with two
/// ("-360.00 and 360.00").
const ANGLE_DECIMALS: usize = 2;

/// The decimals the Scale field shows: it takes whole percents only.
const SCALE_DECIMALS: usize = 0;

/// `alert` as the reference words a Pattern Fill range alert: a whole number or a number at `decimals`, without the
/// field's unit ("between 1 and 1000", "between -360.00 and 360.00").
fn worded(mut alert: RangeAlert, whole: bool, decimals: usize) -> RangeAlert {
    alert.whole = whole;
    alert.unit = None;
    alert.unit_kind = None;
    alert.decimals = decimals..=decimals;
    alert
}

/// The preset row of each swatch: its name, with the tile painter when the host gave one.
fn tile_rows(swatches: &&[PatternSwatch], _: &Env) -> Vec<PresetRow<String>> {
    let tile_row = |swatch: &PatternSwatch| {
        let row = PresetRow::item(swatch.id.clone(), swatch.name.clone(), 0);
        match swatch.picture {
            Some(picture) => {
                let mut key = DefaultHasher::new();
                picture.hash(&mut key);
                row.preview_face(CellShape::Square.aspect(), FacePaint::new(key.finish(), move |cx, rect| paint_picture(cx, rect, picture)))
            }
            None => row,
        }
    };
    swatches.iter().map(tile_row).collect()
}

/// Paints the whole of a swatch's `picture` into `rect`.
fn paint_picture(cx: &ContentPainterCx<'_>, rect: Rect, picture: egui::TextureId) {
    cx.picture(picture, rect, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), 0.0);
}

/// The key a browser event picked: a click or Enter on a tile.
fn selected_key(event: craft_ui::patterns::presets::PresetEvent<String>) -> Option<String> {
    match event {
        craft_ui::patterns::presets::PresetEvent::Select { key, .. } | craft_ui::patterns::presets::PresetEvent::Activate { key, .. } => Some(key),
        _ => None,
    }
}

/// One colour chip of the preset mode: its edit as an edit of the options.
fn colour_row(
    ui: &mut Ui,
    caption: &Label,
    key: &'static str,
    color: craft_theme::Srgba,
    current: &PatternFillOptions,
    change: impl Fn(&mut PatternColors, craft_theme::Srgba),
) -> EditEvents<PatternFillOptions> {
    let edits = Field::new(caption.clone())
        .id_salt(key)
        .show(ui, |ui, _| ColorPopover::new(caption.clone(), Bind::given(PickedColor::rgb(color))).show(ui).events)
        .inner
        .unwrap_or_default();
    edits.map(|picked| edited(current, |o| set_colors(o, |c| change(c, picked.color))))
}

/// The options that the pass's `events` leave: `current` while none carries options.
fn left(events: &EditEvents<PatternFillOptions>, current: &PatternFillOptions) -> PatternFillOptions {
    events.landed().unwrap_or(current).clone()
}

/// A copy of `options` with `change` applied.
fn edited(options: &PatternFillOptions, change: impl FnOnce(&mut PatternFillOptions)) -> PatternFillOptions {
    let mut copy = options.clone();
    change(&mut copy);
    copy
}

/// A one-step edit of `current` made by `change`.
fn set(current: &PatternFillOptions, name: &Arc<str>, change: impl FnOnce(&mut PatternFillOptions)) -> EditEvent<PatternFillOptions> {
    EditEvent::set(Mixed::Same(current.clone()), edited(current, change), Arc::clone(name), None)
}

fn set_colors(options: &mut PatternFillOptions, change: impl FnOnce(&mut PatternColors)) {
    if let Some(colors) = options.colors.as_mut() {
        change(colors);
    }
}
