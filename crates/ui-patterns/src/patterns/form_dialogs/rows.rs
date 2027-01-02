//! `ParamRows`: a form with one `Field` per visible parameter of a [`Param`] list, over a [`DialogFields`] value.

use super::dialog::FormLook;
use super::fields::{DialogFields, FieldValue};
use super::file_list::{FileList, FileListMode, FileListPicker};
use super::form::HistoryRevision;
use crate::patterns::blend_keys::{BlendKeyEntry, BlendKeys, BlendShortcut, BlendStep, blend_entries};
use crate::patterns::presets::{PresetFns, PresetKind, PresetPicker, PresetSource};
use crate::runtime::commands::{CommandState, Commands as _};
use crate::runtime::requests::{ColorRequest, EyedropperRequest, ListingRequest, PathRequest};

use super::param::{CustomContext, Head, Lifted, Param, ParamKind, RowOptions, edited_rows, fill_defaults, path_list, range_number, unit_value};
use super::path_row::PathRow;
use super::words::ParamWords;
use crate::buttons::{Button, IconButton, ToggleButton};
use crate::choice::{Checkbox, Radio, RadioGroup, Swatch};
use crate::contract::{
    Bind, BodyCx, CanvasGesture, CaptionColumn, EditResponse, Entry, FieldLayout, Gap, LabelKind, LabelScheme, LeastWidth, NoValue, Outcome, Pad,
    Props as _, Remember as _, Sampler as _, Scroll, Show as _, ShowContainer as _, SideLabel, Sizing, TooltipSpec, UncaptionedRows, Validity,
    WrapWidth, apply_edit, clicked,
};
use crate::dialog::DrawnColors;
use crate::display::{Divider, Shade, Text};
use crate::form::{AfterSlider, Field, FieldDecimals, FieldGroup, Help, SliderField, SliderFieldLayout};

use crate::layout_components::{Row, Stack};

use crate::pickers::{Select, UnitSelect};
use crate::primitives::Span;

use crate::runtime::env::{Env, Label, LengthUnits, Message, UnitKind, Units, with_env, with_values};

use crate::sections::{HeaderStrength, Section};
use crate::style::{SurfaceKind, TypeRole};
use crate::text::{NumberField, NumberPrecision, PopupSliderPlace, RangeAlert, SelectableText, TextField, UnitPlacement};

use crate::value_drag::{AngleDial, PointPicker, SliderScale};

use craft_behavior::{
    CancelReason, EditEvent, EditEvents, EditedPart, GestureId, GesturePhase, IconId, Mixed, NumberCodec, decimals_for_step, newer_or_start,
};
use craft_host::PickRequest;
use craft_keymap::{Chord, Key, Mods};

use craft_theme::Srgba;
use craft_theme::variant::Tone;
use egui::{Id, Response, Ui};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// Where a grid or point row's numbers go: whole numbers have no decimals.
const WHOLE: u32 = 0;
/// A point row's numbers run over the whole image, in percent.
const PERCENT: RangeInclusive<f64> = 0.0..=100.0;
/// The largest value of a Random button over an int row with no upper bound.
const RANDOM_HIGH: i64 = i32::MAX as i64;
/// The first state of the Random button's sequence when the caller gives no seed.
const SEED_START: u64 = 0x9E37_79B9_7F4A_7C15;
/// The chord that ends a row's sampling: held by the rows while one samples, so the dialog does not cancel.
const ESCAPE: Chord = Chord::plain(Key::Escape);

/// What a [`ParamRows`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ParamRowsOutput {
    /// The rows' group.
    pub response: Response,
    /// A row changed the values this pass (each pass of a slider drag, a keystroke that parsed).
    pub changed: bool,
    /// The values after the pass when they differ from the binding's (a row changed one or a default was filled in).
    /// A binding that writes through has them already; a given one applies them.
    pub values: Option<DialogFields>,
    /// The colour parameter whose button was pressed this pass: the host opens its colour picker for the request and
    /// writes the answer into the request's key as a [`FieldValue::Color`], or with `set_color_field`, which keeps a
    /// row's opacity in a [`FieldValue::Rgba`].
    pub pick_color: Option<ColorRequest>,
    /// The Browse button pressed this pass: the host picks a path and writes it into the request's key as a
    /// [`FieldValue::Text`].
    pub path: Option<PathRequest>,
    /// The eyedropper toggle turned on this pass: the host answers with the colour the sampler picks for the request's
    /// key. While a toggle is on the rows arm the sampler for `ParamRows::canvas`; turning it off files nothing.
    pub eyedropper: Option<EyedropperRequest>,
    /// The folder a files row asked the host to list this pass; the host answers with `HostAnswer::Listing`.
    pub listing: Option<ListingRequest>,
    /// A typed value a row clamped to its range, in the pass it committed: the host shows the range alert.
    pub out_of_range: Option<RangeAlert>,
    /// An entry a row that asks for it ([`Param::strict_whole`]) took as invalid, in the pass the field let it go: a
    /// typed fraction, with `typed` the number typed and `kept` the whole number it was cut to, or text that is no
    /// number, with `typed` and `kept` the value the row has back. The host shows the invalid-entry alert.
    pub invalid_entry: Option<RangeAlert>,
    /// A row that asks for it ([`Param::alert_when_empty`]) was left with its text emptied, in that pass; the row keeps
    /// its value. The dialog raises the alert when OK is what ended the edit.
    pub(crate) emptied: Option<RangeAlert>,
    /// The pass's edits of the whole values, lifted from the rows' controls: a gesture as begin, update, commit or
    /// cancel with the control's gesture id, a one-step change as a set; empty when nothing changed. The typing in a
    /// number row that is left empty ends as a cancel, and the row has its number from before the typing. After a cancel
    /// [`values`](Self::values) hold what the row had before the edit.
    pub events: EditEvents<DialogFields>,
    /// A row's text does not parse: OK and Enter wait while it stays so.
    pub unparsed: bool,
    /// The help link a row's button (`Param::help_link`) reported in this pass.
    pub help_link: Option<String>,
    /// An Escape ended a row's sampling in this pass: the dialog stays open, and the next Escape cancels as usual.
    pub sampling_ended: bool,
    /// The ids of the actions custom rows asked the host to run in this pass (`CustomContext::request_action`), in
    /// the order asked.
    pub actions: Vec<String>,
    /// The id a custom row's button asked the host to act on this pass (`CustomContext::request_action`).
    pub action: Option<String>,
    /// The keys of the rows whose values an edit of this pass changed; defaults the pass fills in are no edit.
    pub edited: Vec<String>,
}

impl ParamRowsOutput {
    /// This output and `later`'s, of rows shown after these in the same pass over the same values: the later rows'
    /// values and requests win, and the edited rows of both are kept.
    pub(crate) fn merged(mut self, later: ParamRowsOutput) -> ParamRowsOutput {
        let ParamRowsOutput {
            response,
            changed,
            values,
            pick_color,
            path,
            eyedropper,
            listing,
            out_of_range,
            invalid_entry,
            emptied,
            events,
            unparsed,
            help_link,
            sampling_ended,
            actions,
            action,
            edited,
        } = later;
        self.response = self.response.union(response);
        self.changed |= changed;
        // The later rows read the values the earlier ones wrote, so theirs are the values after both.
        self.values = values.or(self.values);
        self.pick_color = pick_color.or(self.pick_color);
        self.path = path.or(self.path);
        self.eyedropper = eyedropper.or(self.eyedropper);
        self.listing = listing.or(self.listing);
        self.out_of_range = out_of_range.or(self.out_of_range);
        self.invalid_entry = invalid_entry.or(self.invalid_entry);
        self.emptied = emptied.or(self.emptied);
        self.events.extend(events);
        self.unparsed |= unparsed;
        self.help_link = help_link.or(self.help_link);
        self.sampling_ended |= sampling_ended;
        self.actions.extend(actions);
        self.action = action.or(self.action);
        for key in edited {
            if !self.edited.contains(&key) {
                self.edited.push(key);
            }
        }
        self
    }
}

impl Outcome for ParamRowsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The rows of a parameter list: a group of one labelled field per visible [`Param`], the control chosen by its
/// [`ParamKind`], in a panel the host lays out or inside a dialog.
///
/// - **Values.** They live in the caller's [`DialogFields`] binding; a missing key shows its parameter's default,
///   which the pass writes. The host keeps its own history of the values and its own Reset.
/// - **Rows.** A row is shown while every `visible_when` condition holds and takes input while its `enable` rule allows. A
///   [`Param::section`] opens a section, a bold title under a rule, whose body is the rows up to the next section.
///   A range row is a slider and its number field beside the row's label, or stacked under the label
///   ([`sliders`](ParamRows::sliders)).
/// - **Requests.** A colour press, a Browse press and the eyedropper toggle come back in [`ParamRowsOutput`].
/// - **Random.** The Random button of an int row draws from a sequence seeded by `seed`'s binding; without one the
///   sequence starts the same in every run.
/// - **Read only.** With `read_only(true)` every row shows its value and refuses edits, as a read-only text field
///   does: the rows keep focus, selection and their accessible values, and raise no host request.
#[must_use = "show the rows with `show`"]
#[derive(crate::contract::Pattern)]
pub struct ParamRows<'a> {
    label: Label,
    params: &'a [Param],
    fields: Bind<'a, DialogFields>,
    seed: Option<Bind<'a, u64>>,
    read_only: bool,
    canvas: Option<Id>,
    patterns: Option<&'a PresetSource<'a, String>>,
    preview_colors: &'a [(String, Srgba)],
    drawn_colors: Option<&'a DrawnColors>,
    field_refusals: &'a [(String, Label)],
    sliders: SliderFieldLayout,
    after_slider: AfterSlider,
    labels: Option<LabelScheme>,
    joined: bool,
    gap: Option<Gap>,
    heading: Option<Label>,
    automation_prefix: Option<Arc<str>>,
    radios: RadioLayout,
    /// The row groups of one dialog that share their access keys ([`AccessLink`]).
    access: Option<AccessLink<'a>>,
}

/// How a radio row of a document dialog (`LabelScheme::Inline`) arranges its caption and options. Rows with
/// [`options_in_row`](Param::options_in_row) or [`stacked_options`](Param::stacked_options) keep their own arrangement,
/// and other label schemes always put the caption over a column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RadioLayout {
    /// The caption and its options share one line, wrapping when the room is short, so a document dialog stays short.
    #[default]
    Line,
    /// The caption heads the options, one per line (DeckCraft's Set Up Show and Paste Special).
    Column,
}

impl<'a> ParamRows<'a> {
    /// Rows for `params` over `fields`, the group named `label`.
    pub fn new(label: impl Into<Label>, params: &'a [Param], fields: Bind<'a, DialogFields>) -> Self {
        ParamRows {
            label: label.into(),
            params,
            fields,
            seed: None,
            read_only: false,
            canvas: None,
            patterns: None,
            preview_colors: &[],
            drawn_colors: None,
            field_refusals: &[],
            sliders: SliderFieldLayout::Inline,
            after_slider: AfterSlider::Stay,
            labels: None,
            joined: false,
            gap: None,
            heading: None,
            automation_prefix: None,
            radios: RadioLayout::Line,
            access: None,
        }
    }

    /// Makes the rows one of the groups of a dialog whose access keys are shared: a press goes to the first eligible
    /// row of any of the groups, in the order the groups are shown.
    pub(super) fn access_link(mut self, link: AccessLink<'a>) -> Self {
        self.access = Some(link);
        self
    }

    /// Gives each row's control the automation key `<prefix>.<param key>`; a Choice row's options and a `browse` row's
    /// path field and Browse button take the keys under it. Without a prefix no row has a key.
    pub fn automation_prefix(mut self, prefix: impl Into<Arc<str>>) -> Self {
        self.automation_prefix = Some(prefix.into());
        self
    }

    /// How a document dialog's radio rows arrange their caption and options ([`RadioLayout`]).
    pub fn radios(mut self, layout: RadioLayout) -> Self {
        self.radios = layout;
        self
    }

    /// The heading the rows stand under, when the host shows one. In a `LabelScheme::Inline` form a radio row of the
    /// same name leaves its caption out, as production's Pages to Print options follow their heading.
    pub fn heading(mut self, heading: impl Into<Label>) -> Self {
        self.heading = Some(heading.into());
        self
    }

    /// How the range rows arrange their slider and number field: `Inline` (the default) puts them on one line beside
    /// the row's label; `Stacked` puts the label and the number field on one line and the slider across the width
    /// under them.
    pub fn sliders(mut self, layout: SliderFieldLayout) -> Self {
        self.sliders = layout;
        self
    }

    /// What takes focus when a click or drag on a range row's slider ends: [`AfterSlider::Stay`] (the default) leaves it on
    /// the slider, [`AfterSlider::FocusNumber`] hands it to the row's number field, as a dialog does.
    pub fn after_slider(mut self, after: AfterSlider) -> Self {
        self.after_slider = after;
        self
    }

    /// The colours child pickers preview, by colour row key: each such row draws its colour for the pass in place of
    /// its value and writes nothing, so the values stay as they were when the picker closes.
    pub fn preview_colors(mut self, colors: &'a [(String, Srgba)]) -> Self {
        self.preview_colors = colors;
        self
    }

    /// The color each color row draws in place of its color or its previewed color, for a host that previews how a
    /// color comes out (its nearest printable one). The row keeps its opacity. Display only: the values, the color
    /// requests and the accessible values keep the rows' own colors, or the previewed color while a preview shows.
    /// A custom row draws it only for the colors it passes to [`CustomContext::drawn_color`].
    pub fn drawn_colors(mut self, drawn: &'a DrawnColors) -> Self {
        self.drawn_colors = Some(drawn);
        self
    }

    /// The values the host refuses, by row key: each such row shows its reason under its control in the error tone,
    /// and its control reads invalid. The value stands.
    pub fn field_refusals(mut self, refusals: &'a [(String, Label)]) -> Self {
        self.field_refusals = refusals;
        self
    }

    /// The state of the Random button's sequence: each press reads it and writes the next.
    pub fn seed(mut self, seed: Bind<'a, u64>) -> Self {
        self.seed = Some(seed);
        self
    }

    /// The canvas (the canvas component's id) the eyedropper rows sample while the rows are inside a modal dialog: an
    /// armed eyedropper lets its press through the dialog's modal layer (`Sampler::pass_canvas_gesture`). The dialog
    /// body keeps the view usable itself with `Sampler::keep_view_open`.
    pub fn canvas(mut self, canvas: Id) -> Self {
        self.canvas = Some(canvas);
        self
    }

    /// The patterns a [`ParamKind::Pattern`] row offers, by id.
    pub fn patterns(mut self, source: &'a PresetSource<'a, String>) -> Self {
        self.patterns = Some(source);
        self
    }

    /// Whether the rows only show their values.
    pub fn read_only(mut self, on: bool) -> Self {
        self.read_only = on;
        self
    }

    /// How the rows' captions sit: a document dialog's `LabelScheme::Inline`, in which the option groups (sections)
    /// are also shaded. Without it the group's scheme comes from its surroundings.
    pub fn labels(mut self, scheme: LabelScheme) -> Self {
        self.labels = Some(scheme);
        self
    }

    /// Whether the rows' captions share the label column of the field group around the rows ([`FieldGroup::joined`]), so
    /// rows a form shows in several parts line up.
    pub fn joined(mut self, on: bool) -> Self {
        self.joined = on;
        self
    }

    /// The gap between the rows, over the group's own (`Gap::Row`).
    pub fn gap(mut self, gap: Gap) -> Self {
        self.gap = Some(gap);
        self
    }

    /// Shows the rows across the width offered.
    pub fn show(self, ui: &mut Ui) -> ParamRowsOutput {
        let ParamRows {
            label,
            params,
            mut fields,
            mut seed,
            read_only,
            canvas,
            patterns,
            preview_colors,
            drawn_colors,
            field_refusals,
            sliders,
            after_slider,
            labels,
            joined,
            gap,
            heading,
            automation_prefix,
            radios,
            access,
        } = self;
        let env = Env::of(ui);
        let words = env.words::<ParamWords>();
        let units = env.units();
        let name: Arc<str> = label.as_str().into();
        let mut pass = Pass::new(&words, &units, patterns, canvas);
        pass.prefix = automation_prefix;
        pass.previews = preview_colors;
        pass.drawn = drawn_colors;
        pass.refusals = field_refusals;
        pass.sliders = sliders;
        pass.after_slider = after_slider;
        pass.radios = radios;
        pass.link = access;
        pass.shaded = labels == Some(LabelScheme::Inline);
        pass.heading = heading.map(|heading| plain(&heading).as_str().to_owned());
        let mut changed = false;
        let mut values = None;
        let mut edited = Vec::new();
        let mut group = |ui: &mut Ui| {
            let group = FieldGroup::new(label.clone()).joined(joined);
            let group = match labels {
                Some(scheme) => group.labels(scheme),
                None => group,
            };
            let group = match gap {
                Some(gap) => group.gap(gap),
                None => group,
            };
            group.show(ui, |ui, cx| {
                let before = match fields.reborrow().read(cx) {
                    Some(Mixed::Same(held)) => held,
                    _ => DialogFields::new(),
                };
                let mut filled = before.clone();
                fill_defaults(params, &mut filled);
                let state = match seed.as_mut().and_then(|seed| seed.reborrow().read(cx)) {
                    Some(Mixed::Same(state)) => Some(state),
                    _ => None,
                };
                pass.begin(&filled, state, cx.keep::<Memo>().clone());
                // Where a change rule took a value away, the row's default written above is still what the rule left. Any
                // other difference is a change by something else, which a cancel keeps.
                for (key, kept) in pass.memo.linked.values_mut().flat_map(|linked| &mut linked.keys) {
                    let now = slot(&filled, key);
                    if kept.left == (None, false) && slot(&before, key) == kept.left {
                        kept.left = now;
                    } else {
                        kept.take_in(now);
                    }
                }
                let scope = Env::of(ui);
                // On Windows and Linux, Alt with a row's access key reaches it while the rows are in the top modal
                // dialog, whatever has the focus; on macOS Option types a character. Only then do the rows show or
                // report their letters.
                let os = crate::runtime::windows::os_of(ui.ctx());
                pass.access_keys = !read_only
                    && scope.enabled
                    && !scope.read_only
                    && !os.is_mac()
                    && (params.iter().any(|param| param.access().is_some()) || access.is_some_and(|link| link.share.borrow().any))
                    && crate::runtime::overlay::drawing_top_modal(ui.ctx());
                if !read_only {
                    pass.blend_keys(cx, params);
                }
                pass.rows(ui, params);
                // While a row samples the rows hold Escape from every component, renewed each pass; the held press is
                // consumed here, so a second pass of the frame ends nothing new. The capture lapses once sampling stops.
                let escaped = pass.sampling && !read_only && !ui.is_sizing_pass() && {
                    crate::runtime::keys::capture(ui.ctx(), cx.id, ESCAPE);
                    crate::runtime::keys::take_claimed(ui.ctx(), cx.id, ESCAPE)
                };
                // The capture holds the chord, so the focused field types nothing and the menu bar opens no menu.
                if !ui.is_sizing_pass() {
                    if pass.access_keys {
                        let owner = access.map_or_else(|| cx.id.with("access-keys"), |link| link.share.borrow().owner);
                        pass.access_keys(ui.ctx(), owner, &name);
                    } else {
                        // A deferred focus lasts one pass, whether or not the pass takes keys: a request a read-only
                        // pass kept would move the focus later, with no press.
                        pass.memo.deferred.clear();
                        if let Some(link) = access.filter(|link| link.dispatch) {
                            let mut share = link.share.borrow_mut();
                            share.deferred.clear();
                            share.settled = true;
                        }
                    }
                }
                if escaped {
                    pass.memo.armed = None;
                    pass.memo.ended = true;
                    pass.sampling_ended = true;
                }
                if let Some(canvas) = canvas.filter(|_| pass.sampling && !escaped && !read_only) {
                    cx.pass_canvas_gesture(canvas, CanvasGesture::PRIMARY);
                }
                *cx.keep::<Memo>() = pass.memo.clone();
                changed = pass.work != filled;
                edited = if changed { edited_rows(params, &filled, &pass.work) } else { Vec::new() };
                values = (pass.work != before).then(|| pass.work.clone());
                if let Some(after) = &values {
                    let event = EditEvent::set(Mixed::Same(before.clone()), after.clone(), name.clone(), None);
                    let _ = fields.reborrow().write(cx, &event);
                    // A gesture's own events stand for the edit; a change no control lifted is one set.
                    if pass.events.is_empty() {
                        pass.events.push(event);
                    }
                }
                if let (Some(bind), Some(next)) = (seed.as_mut(), pass.seed) {
                    let held = Mixed::Same(state.unwrap_or(SEED_START));
                    let _ = bind.reborrow().write(cx, &EditEvent::set(held, next, name.clone(), None));
                }
            })
        };
        let shown = if read_only { with_env(ui, |scope| scope.read_only = Some(true), group) } else { group(ui) };
        let (pick_color, path, eyedropper, listing, out_of_range, help_link, actions, action) = if read_only {
            Default::default()
        } else {
            (pass.color, pass.path, pass.eyedropper, pass.listing, pass.out_of_range, pass.help_link, pass.actions, pass.action)
        };
        ParamRowsOutput {
            response: shown.output,
            changed,
            values,
            pick_color,
            path,
            eyedropper,
            listing,
            out_of_range,
            invalid_entry: pass.invalid_entry.filter(|_| !read_only),
            emptied: pass.emptied.filter(|_| !read_only),
            events: pass.events,
            unparsed: pass.unparsed,
            help_link,
            sampling_ended: pass.sampling_ended,
            actions,
            action,
            edited,
        }
    }
}

/// What the rows keep between passes in the group's session slot: the armed eyedropper row, the last number of each
/// optional row while it is switched off, the values that a canceled edit puts back, and the Random sequence when the
/// caller gives no seed.
#[derive(Clone, Default)]
struct Memo {
    /// The one armed eyedropper row: turning a toggle on replaces it, as Photoshop's droppers exclude each other.
    armed: Option<String>,
    /// What each eyedropper row's `Param::armed` said last pass; a change reaches `armed`, so the host can arm and
    /// disarm a row.
    declared: BTreeMap<String, bool>,
    last: BTreeMap<String, f64>,
    /// The integer that each range row held when its latest gesture began, or `None` when it held no integer.
    range_starts: BTreeMap<String, Option<i64>>,
    sequence: Option<u64>,
    /// The selected file of each files row: the selection belongs to the list's view, not to the row's values.
    selected: BTreeMap<String, PathBuf>,
    /// An Escape ended sampling in the pass that kept this memo; the next pass tells its custom rows.
    ended: bool,
    /// The presses that reached a row before its control could take them (a row an earlier press of the same frame
    /// enabled, or a radio row whose selection an earlier press moved), in the order pressed. The next pass completes
    /// each once its row shows: the last one that holds the focus moves it there, and one whose row shows with no stop
    /// passes the press on to the next row with the letter. They last that one pass.
    deferred: Vec<Deferred>,
    /// What the change rule of a row wrote during the running edit of a control, by the control.
    linked: HashMap<Id, Linked>,
}

/// The running edit of a row's control, and the keys that the row's change rule changed since it began.
#[derive(Clone, Default)]
struct Linked {
    gesture: Option<GestureId>,
    keys: BTreeMap<String, LinkedKey>,
}

/// What a key held before a change rule wrote it, and what the rule left there.
#[derive(Clone)]
struct LinkedKey {
    start: Slot,
    left: Slot,
}

impl LinkedKey {
    /// Takes in `now`, what the key holds: when something else wrote it since the rule, a cancel leaves it there.
    fn take_in(&mut self, now: Slot) {
        if self.left != now {
            *self = Self { start: now.clone(), left: now };
        }
    }
}

/// What a form holds under one key: a value or none, and the mixed mark.
type Slot = (Option<FieldValue>, bool);

/// A press of an access key that the next pass completes ([`Memo::deferred`]).
#[derive(Clone)]
struct Deferred {
    /// The key of the row the press reached.
    key: String,
    /// The press's letter, upper case.
    letter: char,
    /// The press still holds the focus: no later press of its frame moved it.
    focus: bool,
    /// The press's place among the pass's deferred presses, in the order pressed.
    seq: usize,
}

/// What the row groups of one dialog share in a pass, so that one press picks among the rows of all of them: the
/// groups hand their keyed rows on in the order shown, and the last of them that takes input takes the presses.
pub(super) struct AccessShare {
    /// The owner of the dialog's captures, whichever group holds a letter.
    owner: Id,
    /// Some row of the dialog has an access key.
    any: bool,
    /// The deferred presses of the last pass ([`Memo::deferred`] for the dialog); a row of any group completes its own.
    deferred: Vec<Deferred>,
    /// What the groups before the one that takes the presses showed, by the group's place among the groups.
    groups: BTreeMap<usize, GroupKeys>,
    /// The group that takes the presses has settled the deferred presses of this pass.
    settled: bool,
    /// A press ticked or unticked a check box.
    toggled: bool,
}

/// The access-key rows one group showed.
struct GroupKeys {
    /// The count of rows shown by this group and the ones before it.
    end: usize,
    /// The place of the row that holds the focus, if it is one of this group's.
    focused: Option<usize>,
    keyed: Vec<Keyed>,
    /// The deferred presses whose rows showed with no stop ([`Pass::missed`]).
    missed: Vec<(usize, Deferred)>,
}

impl AccessShare {
    /// The share of a dialog's groups, over the deferred presses its last pass left in `relay`; `any` row has a key.
    pub(super) fn new(owner: Id, any: bool, relay: &AccessRelay) -> Self {
        AccessShare { owner, any, deferred: relay.deferred.clone(), groups: BTreeMap::new(), settled: false, toggled: false }
    }

    /// Ends the pass: the deferred presses go back to `relay`, where the next pass finds them. A pass in which no group
    /// took the presses (every group read-only) leaves none, and a sizing pass leaves them as they were. Returns whether
    /// a press ticked or unticked a check box.
    pub(super) fn finish(self, relay: &mut AccessRelay, sizing: bool) -> bool {
        relay.deferred = if self.settled || sizing { self.deferred } else { Vec::new() };
        self.toggled
    }
}

/// The deferred presses of a dialog's row groups, kept between passes.
#[derive(Clone, Default)]
pub(super) struct AccessRelay {
    deferred: Vec<Deferred>,
}

/// A row group's place among the groups of a dialog that share their access keys.
#[derive(Clone, Copy)]
pub(super) struct AccessLink<'a> {
    share: &'a RefCell<AccessShare>,
    /// The group's place in the order the groups are shown.
    index: usize,
    /// The group takes the presses of all groups: the last one shown that takes input.
    dispatch: bool,
}

impl<'a> AccessLink<'a> {
    pub(super) fn new(share: &'a RefCell<AccessShare>, index: usize, dispatch: bool) -> Self {
        AccessLink { share, index, dispatch }
    }
}

/// One pass over the rows: the working values, what the rows ask of the host, and what the pass reads.
struct Pass<'p> {
    prefix: Option<Arc<str>>,
    words: &'p ParamWords,
    units: &'p Units,
    work: DialogFields,
    memo: Memo,
    /// The Random sequence's state after this pass, when a button advanced it.
    seed: Option<u64>,
    /// The state the pass starts the sequence from.
    start: u64,
    color: Option<ColorRequest>,
    /// A choice row's colour option was picked in this row ([`Param::option_picks_color`]): the row asks for the picker
    /// once its reset rules have run.
    picked_color_option: bool,
    path: Option<PathRequest>,
    eyedropper: Option<EyedropperRequest>,
    /// The folder a files row asked the host to list.
    listing: Option<ListingRequest>,
    /// The range alert of the number row that clamped a typed value; one a pass is the most a user can cause.
    out_of_range: Option<RangeAlert>,
    /// The invalid entry a row reported ([`ParamRowsOutput::invalid_entry`]).
    invalid_entry: Option<RangeAlert>,
    /// What a row that alerts when empty was left with ([`ParamRowsOutput::emptied`]).
    emptied: Option<RangeAlert>,
    /// The id a custom row's button asked the host to act on.
    action: Option<String>,
    /// An eyedropper row is armed.
    sampling: bool,
    /// The patterns a pattern row offers.
    patterns: Option<&'p PresetSource<'p, String>>,
    /// The canvas a custom row can ask about.
    canvas: Option<Id>,
    /// The colours shown in colour rows in place of their values (`ParamRows::preview_colors`).
    previews: &'p [(String, Srgba)],
    /// The color the color rows draw in place of theirs (`ParamRows::drawn_colors`).
    drawn: Option<&'p DrawnColors>,
    /// The values the host refuses, by row key (`ParamRows::field_refusals`).
    refusals: &'p [(String, Label)],
    /// How range rows arrange their slider and number field (`ParamRows::sliders`).
    sliders: SliderFieldLayout,
    /// What takes focus when a range row's slider is released (`ParamRows::after_slider`).
    after_slider: AfterSlider,
    /// How a document dialog's radio rows arrange their options (`ParamRows::radios`).
    radios: RadioLayout,
    /// The pass's edits of the whole values, lifted from the rows' controls.
    events: EditEvents<DialogFields>,
    /// A number or length field holds text that does not parse.
    unparsed: bool,
    /// The help link a row's button reported.
    help_link: Option<String>,
    /// The actions custom rows asked the host to run.
    actions: Vec<String>,
    /// An Escape ended sampling in this pass.
    sampling_ended: bool,
    /// An Escape ended sampling in the previous pass.
    ended_prev: bool,
    /// The edits of the row being shown, until `lift` makes them edits of the whole values.
    pending: EditEvents<FieldValue>,
    /// The value the row being shown has after its control's edit, whose change rule has run already.
    settled: Option<Option<FieldValue>>,
    /// The rows take no input: they stand under a check head that is off.
    locked: bool,
    /// The option groups are shaded: a card under each section's rows (`ParamRows::labels`).
    shaded: bool,
    /// The heading the rows stand under (`ParamRows::heading`).
    heading: Option<String>,
    /// The rows share a line with the rows beside them ([`Param::beside_previous`]): each is compact, as a pair's.
    beside_run: bool,
    /// The row being shown stands after another one on its line, or on a line that starts in the control column: with no
    /// caption it starts right there and skips no caption column.
    follows: bool,
    /// Some row has an access key ([`Param::access_key`]): the pass notes where each row stands and which holds focus.
    access_keys: bool,
    /// How many rows the pass has shown.
    shown_rows: usize,
    /// The place among the shown rows of the one that holds focus.
    focused_row: Option<usize>,
    /// The deferred presses whose rows showed enabled with no stop, each with its row's place among the shown rows: each
    /// goes on to the next row with the letter.
    missed: Vec<(usize, Deferred)>,
    /// The row groups of the dialog the rows are in, which share their access keys.
    link: Option<AccessLink<'p>>,
    /// The shown rows with an access key, in the order shown: the enabled ones that a request can focus, and the
    /// disabled ones.
    keyed: Vec<Keyed>,
    /// The keys of the check heads whose rows the pass is showing.
    gates: Vec<String>,
    /// The rows and section heads the row being shown stands in: it shows only while each of them does.
    shows: Vec<Param>,
}

/// A shown row with an access key, as the pass showed it: an enabled one, or a disabled one that an earlier press of
/// the frame may enable.
struct Keyed {
    /// The letter, upper case.
    letter: char,
    param: Param,
    /// The row's place among the shown rows.
    at: usize,
    /// Where a press moves the focus: the row's control, at the member Tab arrives at (a radio group's selected one).
    /// `None` for a row that was disabled as the pass showed it: a press that finds it enabled moves the focus to it in
    /// the next pass, once its control registers a stop.
    first: Option<crate::runtime::focus::FocusTarget>,
    /// A Bool row's default: the press toggles its check box too.
    check: Option<bool>,
    /// A radio row's value as the pass showed it, which `first` stands for.
    radio: Option<Option<FieldValue>>,
    /// The keys of the check heads the row stands under: it takes input only while each is ticked.
    gates: Vec<String>,
    /// The rows and section heads the row stands in: it takes a press only while each of them is visible.
    shows: Vec<Param>,
}

/// The key Alt takes with the access letter `letter`: an ASCII letter or digit, whatever its case. A letter no key types
/// (an accented one) gives a row no access key.
fn access_key_of(letter: char) -> Option<Key> {
    letter.is_ascii_alphanumeric().then(|| Key::from_char(letter.to_ascii_uppercase())).flatten()
}

/// The chords of Alt with the letters of `keyed`, each with its letter (upper case), once.
fn access_bindings(keyed: &[Keyed]) -> Vec<(Chord, char)> {
    let mut letters: Vec<char> = keyed.iter().map(|row| row.letter).collect();
    letters.sort_unstable();
    letters.dedup();
    letters.into_iter().filter_map(|letter| access_key_of(letter).map(|key| (Chord::new(Mods::ALT, key), letter))).collect()
}

/// A parameter as the pass shows it: its key, its label without the colon, and whether it takes input.
struct Line<'r> {
    param: &'r Param,
    key: &'r str,
    automation_key: Option<Arc<str>>,
    name: Label,
    enabled: bool,
    /// The key is marked mixed: the row shows it blank until an edit.
    mixed: bool,
    /// The row's help button was pressed in this pass.
    helped: Cell<bool>,
    /// The row stands in a shared line: it takes its content's width, not the form's.
    compact: bool,
    /// The rows that stand under this head's radio options or Bool key.
    nested: &'r [Param],
    /// The row stands right after its option in a row of radio options: its control alone, which its own name
    /// labels, with no caption.
    bare: bool,
    /// The row stands after another one on its line (`Pass::follows`): without a caption it skips no caption column.
    follows: bool,
    /// The host refuses the row's value (`ParamRows::field_refusals`), for this reason.
    refused: Option<Label>,
    /// The row's label names its field without a caption, with the fields as they are ([`Param::hide_caption`]).
    caption_hidden: bool,
    /// The row's access key where its key is live: the pass takes Alt with it (not a read-only form, a form outside
    /// the top modal dialog or on macOS), the row is enabled and a key types the letter. Only then do the row's label
    /// and its check box show or report it.
    access: Option<(char, Option<usize>)>,
}

impl Line<'_> {
    /// Shows `body` in a field named by the row: its label beside the control, its tooltip over both, the reset dot
    /// after the label of a resettable row.
    fn show(&self, ui: &mut Ui, mut body: impl FnMut(&mut Ui)) {
        if self.bare {
            Row::new().id_salt(self.key).enabled(self.enabled).show(ui, |ui, _| body(ui));
            return;
        }
        let mut field = Field::new(self.name.clone()).id_salt(self.key).enabled(self.enabled);
        // In a document dialog a custom row is a group of controls (page range options, say): its name heads it, unless
        // the captions share a column ([`CaptionColumn`]), where it stands beside the group as every caption does.
        let env = Env::of(ui);
        let view = env.view();
        let own_caption = view.get::<LabelScheme>() == LabelScheme::Inline && !view.get::<CaptionColumn>().shared();
        let heading = matches!(self.param.kind, ParamKind::Custom(_)) && own_caption;
        if heading {
            field = field.layout(FieldLayout::Above);
        }
        if self.compact {
            field = field.sizing(Sizing::Content);
        }
        if let Some(tip) = self.param.tooltip_text() {
            field = field.tooltip(tip.clone());
        }
        // A refused value's reason stands under the control in the error tone; a control that reports the refusal as
        // its own validity (`bind`) shows the same message there instead.
        if let Some(reason) = &self.refused {
            field = field.help(Help::Status(Tone::Bad, reason.clone()));
        }
        let options = self.param.option();
        let resettable = options.resettable();
        if self.caption_hidden && !heading && !resettable {
            field = field.side(SideLabel::new().kind(LabelKind::Hidden));
            if own_caption || self.follows {
                field = field.layout(FieldLayout::Above);
            }
        } else if resettable || options.caption_icon.is_some() || self.access.is_some() {
            let mut side = SideLabel::new().reset_dot(resettable);
            if let Some(icon) = options.caption_icon.as_ref() {
                side = side.icon(icon.clone());
            }
            if let Some((letter, at)) = self.access {
                side = side.access_key(letter, at);
            }
            field = field.side(side);
        }
        field.show(ui, |ui, _| match options.help_link() {
            None => body(ui),
            Some(_) => beside(ui, |ui| {
                body(ui);
                self.help_button(ui);
            }),
        });
    }

    /// Shows `body` in a field named by the row with its caption hidden: where the rows of the form share a label
    /// column, `body` starts past that column, where the controls of the captioned rows and the check boxes start. A
    /// `bare` row and a row in a shared line show `body` where they stand.
    fn show_uncaptioned(&self, ui: &mut Ui, mut body: impl FnMut(&mut Ui)) {
        if self.bare || self.compact {
            body(ui);
            return;
        }
        let env = Env::of(ui);
        let view = env.view();
        let own_caption = view.get::<LabelScheme>() == LabelScheme::Inline && !view.get::<CaptionColumn>().shared();
        let mut field = Field::new(self.name.clone()).id_salt(self.key).enabled(self.enabled).side(SideLabel::new().kind(LabelKind::Hidden));
        if own_caption {
            field = field.layout(FieldLayout::Above);
        }
        if let Some(reason) = &self.refused {
            field = field.help(Help::Status(Tone::Bad, reason.clone()));
        }
        field.show(ui, |ui, _| body(ui));
    }

    /// The help button after a row's control: a press is noted for the pass, which reports the row's link.
    fn help_button(&self, ui: &mut Ui) {
        let help = Env::of(ui).words::<ParamWords>().help.clone();
        if clicked(&IconButton::new(IconId::new("open")).label(help).id_salt("help").show(ui)) {
            self.helped.set(true);
        }
    }

    /// The binding of a control that shows `value` (blank while the key is mixed); a resettable row's carries the
    /// row's default, which its reset dot restores.
    fn bind<T: Clone + PartialEq + Send + Sync + 'static>(&self, value: T, default: Option<T>) -> Bind<'static, T> {
        let bind = if self.mixed { Bind::given(Mixed::<T>::Mixed) } else { Bind::given(value) };
        // A value the host refuses stands, and the control reads invalid with the reason as its message.
        let bind = match &self.refused {
            Some(reason) => bind.check_with(reason.as_str().to_owned(), |reason, _| Validity::Error(Message::new(reason.clone()))),
            None => bind,
        };
        match default {
            Some(default) if self.param.option().resettable() => bind.reset(default),
            _ => bind,
        }
    }

    /// A scalar field over `value` with the parameter's declared unit drawn beside the editable text, read and written
    /// with `codec` when the row has one, else its decimals written as `written` says ([`bound_field`]).
    fn scalar_field(
        &self,
        units: &Units,
        value: Bind<'static, Option<f64>>,
        decimals: u32,
        codec: Option<&NumberCodec>,
        written: Written,
    ) -> NumberField<'static> {
        let unit = self.param.unit;
        let mut field = bound_field(units, self.name.clone(), value, decimals, unit, codec, written);
        if let Some(unit) = unit {
            field = field.unit_kind(unit);
        }
        if let Some(text) = self.param.unit_label_text() {
            field = field.unit(text.clone());
        }
        field
    }

    /// Shows `body` across the form for a full-width row, without a label, or else beside the row's label.
    fn show_body(&self, ui: &mut Ui, body: impl FnMut(&mut Ui)) {
        if self.param.option().full_width() {
            self.show_across(ui, body);
        } else {
            self.show(ui, body);
        }
    }

    /// Shows `body` across the form, without a label.
    fn show_across(&self, ui: &mut Ui, mut body: impl FnMut(&mut Ui)) {
        let row = Row::new().id_salt(self.key).enabled(self.enabled);
        let row = if self.compact && self.param.nested_under().is_none() { row } else { row.fill() };
        row.show(ui, |ui, _| body(ui));
    }
}

impl<'p> Pass<'p> {
    fn new(words: &'p ParamWords, units: &'p Units, patterns: Option<&'p PresetSource<'p, String>>, canvas: Option<Id>) -> Self {
        Pass {
            prefix: None,
            words,
            units,
            work: DialogFields::new(),
            memo: Memo::default(),
            seed: None,
            start: SEED_START,
            color: None,
            picked_color_option: false,
            path: None,
            eyedropper: None,
            listing: None,
            out_of_range: None,
            invalid_entry: None,
            emptied: None,
            action: None,
            sampling: false,
            patterns,
            canvas,
            previews: &[],
            drawn: None,
            refusals: &[],
            sliders: SliderFieldLayout::Inline,
            after_slider: AfterSlider::Stay,
            radios: RadioLayout::Line,
            events: EditEvents::new(),
            unparsed: false,
            help_link: None,
            actions: Vec::new(),
            sampling_ended: false,
            ended_prev: false,
            pending: EditEvents::new(),
            settled: None,
            locked: false,
            shaded: false,
            heading: None,
            beside_run: false,
            follows: false,
            access_keys: false,
            shown_rows: 0,
            focused_row: None,
            missed: Vec::new(),
            link: None,
            keyed: Vec::new(),
            gates: Vec::new(),
            shows: Vec::new(),
        }
    }

    /// Starts a body run over `work`: the body may run more than once in a pass, and each run starts clean.
    fn begin(&mut self, work: &DialogFields, seed: Option<u64>, mut memo: Memo) {
        self.work = work.clone();
        self.start = seed.or(memo.sequence).unwrap_or(SEED_START);
        self.seed = None;
        self.ended_prev = std::mem::take(&mut memo.ended);
        self.memo = memo;
        self.events = EditEvents::new();
        self.unparsed = false;
        self.help_link = None;
        self.actions.clear();
        self.sampling_ended = false;
        self.pending = EditEvents::new();
        self.settled = None;
        self.locked = false;
        self.color = None;
        self.picked_color_option = false;
        self.path = None;
        self.eyedropper = None;
        self.listing = None;
        self.out_of_range = None;
        self.invalid_entry = None;
        self.emptied = None;
        self.action = None;
        self.sampling = false;
        self.shown_rows = 0;
        self.focused_row = None;
        // The rows of a group count on from the rows of the groups before it, and the deferred presses are the
        // dialog's, whichever group holds the row they name.
        if let Some(link) = self.link {
            let share = link.share.borrow();
            self.shown_rows = share.groups.range(..link.index).next_back().map_or(0, |(_, group)| group.end);
            self.memo.deferred = share.deferred.clone();
        }
        self.missed.clear();
        self.keyed.clear();
        self.gates.clear();
        self.shows.clear();
    }

    /// The blend keys of the first visible Blend row: Shift+= and Shift+- step its mode, Shift+Alt and a letter pick
    /// one. The commands are taken from the board once, so a second pass in the same frame applies none: a pass
    /// applies only its own input. Later Blend rows publish nothing, so one key press never moves two rows.
    fn blend_keys(&mut self, cx: &mut BodyCx<'_>, params: &[Param]) {
        let Some(param) = params.iter().find(|param| matches!(param.kind, ParamKind::Blend { .. }) && param.visible(&self.work)) else {
            return;
        };
        let ParamKind::Blend { modes, .. } = &param.kind else { return };
        let enabled = param.enabled(&self.work);
        let state = || CommandState::new().enabled(enabled);
        let entries = blend_key_entries(modes);
        for step in [BlendStep::Next, BlendStep::Previous] {
            cx.publish(step, state());
        }
        for shortcut in entries.iter().filter_map(|entry| entry.shortcut) {
            cx.publish(shortcut, state());
        }
        let mut fired = Vec::new();
        while let Some((_, step)) = cx.take_command::<BlendStep>() {
            fired.push(step);
        }
        while let Some((_, letter)) = cx.take_command::<BlendShortcut>() {
            fired.push(letter);
        }
        let mut current = self.work.text(&param.key).map(str::to_owned).or_else(|| param.kind.default_value().and_then(text_of)).unwrap_or_default();
        let offered = |id: &String| param.option_enabled(id);
        for fired in fired {
            if let Some(pick) = BlendKeys::new(&entries).current(&current).enabled(&offered).fired(&fired) {
                let id = pick.into_key();
                self.work.set(param.key.as_str(), FieldValue::Text(id.clone()));
                current = id;
            }
        }
    }

    /// The rows of `params`: those before the first head, then each section with the rows up to the next head.
    fn rows(&mut self, ui: &mut Ui, params: &[Param]) {
        let first = params.iter().position(Param::is_head).unwrap_or(params.len());
        self.body(ui, &params[..first]);
        let mut sections = Vec::new();
        let mut rest = &params[first..];
        // Each section's id salt: its key, and its place among the earlier heads of the same key, so two heads that share
        // a key (two untitled frames) stand apart instead of opening two stages under one id.
        let mut seen: Vec<&str> = Vec::new();
        while let Some((head, tail)) = rest.split_first() {
            let end = tail.iter().position(Param::is_head).unwrap_or(tail.len());
            let (body, after) = tail.split_at(end);
            let repeat = seen.iter().filter(|key| **key == head.key.as_str()).count();
            seen.push(head.key.as_str());
            if head.visible(&self.work) {
                sections.push((head, body, repeat));
            }
            rest = after;
        }
        self.sides(
            ui,
            &sections,
            |(head, _, _)| head.option().beside(),
            |_| None,
            |pass, ui, (head, body, repeat)| pass.section(ui, head, body, repeat),
        );
    }

    /// The visible units of `rows` in order, with pairs and nested rows kept together and footer rows skipped.
    fn shown<'r>(&self, rows: &'r [Param], form: bool) -> Vec<(Unit<'r>, bool, Option<CheckLine>)> {
        let mut units = Vec::new();
        let mut rest = rows;
        while let Some((head, tail)) = rest.split_first() {
            if head.footer_on().is_some() {
                rest = tail;
                continue;
            }
            let beside = head.option().beside();
            if head.pairs_with_next()
                && let Some((next, after)) = tail.split_first()
            {
                rest = after;
                units.push((Unit::Pair(head, next), beside));
                continue;
            }
            // A hidden head leaves no orphaned nested rows.
            let nested = match &head.kind {
                ParamKind::Radio { .. } => tail.iter().take_while(|param| param.nested_under().is_some()).count(),
                ParamKind::Bool { .. } => tail.iter().take_while(|param| param.nested_under() == Some(head.key.as_str())).count(),
                _ => 0,
            };
            if nested > 0 {
                let (under, after) = tail.split_at(nested);
                units.push((Unit::WithNested(head, under), beside));
                rest = after;
                continue;
            }
            units.push((Unit::One(head), beside));
            rest = tail;
        }
        let mut shown = Vec::new();
        for (line, run) in units.chunk_by(|_, (_, beside)| *beside).enumerate() {
            let grouped = form && run.len() > 1 && run.iter().any(|(unit, _)| unit.has_check());
            let first = shown.len();
            for (place, (unit, _)) in run.iter().enumerate() {
                if let Some(checks) = unit.visible_checks(&self.work) {
                    shown.push((*unit, shown.len() > first, grouped.then_some(CheckLine { line, place, checks })));
                }
            }
        }
        shown
    }

    /// The rows of one section.
    fn body(&mut self, ui: &mut Ui, rows: &[Param]) {
        let shown = self.shown(rows, Env::of(ui).get::<LabelScheme>() == LabelScheme::Form);
        self.sides(
            ui,
            &shown,
            |(_, beside, _)| *beside,
            |(_, _, line)| *line,
            |pass, ui, (unit, _, _)| match unit {
                Unit::One(param) => pass.row(ui, param, false),
                Unit::WithNested(param, under) => pass.row_with(ui, param, false, under),
                Unit::Pair(param, next) => pass.pair(ui, param, next),
            },
        );
    }

    /// The rows `param` and `next` on one line ([`Param::beside_next`]).
    fn pair(&mut self, ui: &mut Ui, param: &Param, next: &Param) {
        let pair = Unit::Pair(param, next);
        let checks = !self.follows && pair.visible_checks(&self.work) == Some(true);
        let layout = (pair.has_check() && Env::of(ui).get::<LabelScheme>() == LabelScheme::Form).then_some(checks);
        in_control_column(ui, layout, param.key.as_str(), |ui| {
            // As the lines of `sides`, the pair holds together up to the room the form has.
            Row::new().id_salt(param.key.as_str()).wrap(true).wrap_width(WrapWidth::Room).fill_width().show(ui, |ui, _| {
                let mut follows = self.follows || checks;
                for row in [param, next] {
                    if !row.visible(&self.work) {
                        continue;
                    }
                    let outer = std::mem::replace(&mut self.follows, follows);
                    if is_check(row) {
                        // In a stack the first check box is a row of the form, which starts in the control column.
                        Stack::new().id_salt(("check", row.key.as_str())).show(ui, |ui, _| self.row(ui, row, true));
                    } else {
                        self.row(ui, row, true);
                    }
                    self.follows = outer;
                    follows = true;
                }
            });
        });
    }

    /// Draws `items` in order with `draw`; an item that stands `beside` the one before it shares a wrapping row with
    /// it, so the pair falls under when the room is short. Values and answers keep the order of `items`.
    fn sides<T: Copy>(
        &mut self,
        ui: &mut Ui,
        items: &[T],
        beside: impl Fn(&T) -> bool,
        check_line: impl Fn(&T) -> Option<CheckLine>,
        mut draw: impl FnMut(&mut Self, &mut Ui, T),
    ) {
        let mut at = 0;
        while at < items.len() {
            let end = at + 1 + items[at + 1..].iter().take_while(|item| beside(item)).count();
            let group = check_line(&items[at]);
            match &items[at..end] {
                [one] if group.is_none() => draw(self, ui, *one),
                run => {
                    let outer = std::mem::replace(&mut self.beside_run, run.len() > 1);
                    let checks = run.len() > 1 && run.iter().all(|item| check_line(item).is_some_and(|group| group.checks));
                    let id = group.map_or(at, |group| group.line);
                    in_control_column(ui, group.map(|_| checks), id, |ui| {
                        // The line holds together up to the room the form has, widening a dialog past its paragraph
                        // length (a search's criterion: two selects and a field), and breaks only where that room is
                        // short.
                        Row::new().wrap(true).wrap_width(WrapWidth::Room).id_salt(id).show(ui, |ui, _| {
                            for (place, item) in run.iter().enumerate() {
                                let first = std::mem::replace(&mut self.follows, checks || place > 0);
                                let place = check_line(item).map_or(place, |group| group.place);
                                Stack::new().id_salt(place).show(ui, |ui, _| draw(self, ui, *item));
                                self.follows = first;
                            }
                        });
                    });
                    self.beside_run = outer;
                }
            }
            at = end;
        }
    }

    /// One section: its head, then its rows.
    fn section(&mut self, ui: &mut Ui, head: &Param, body: &[Param], repeat: usize) {
        if self.access_keys {
            self.shows.push(head.clone());
        }
        self.section_rows(ui, head, body, repeat);
        if self.access_keys {
            self.shows.pop();
        }
    }

    /// The head and rows of one section, as [`section`](Self::section) shows them.
    fn section_rows(&mut self, ui: &mut Ui, head: &Param, body: &[Param], repeat: usize) {
        let salt = (head.key.as_str(), repeat);
        let title = plain(&head.label);
        let outer = self.heading.replace(title.as_str().to_owned());
        // Sections beside each other keep their own rows' layout.
        let run = std::mem::replace(&mut self.beside_run, false);
        let follows = std::mem::replace(&mut self.follows, false);
        match head.option().head() {
            // A document dialog's option group: a caption over its rows on a card.
            Head::Fixed if self.shaded => {
                Section::fixed(title).id_salt(salt).strength(heading(ui, HeaderStrength::Caption)).show(ui, |ui, _| {
                    Stack::new().fill_width().surface(SurfaceKind::Raised).pad(Pad::Control).show(ui, |ui, _| self.body(ui, body));
                });
            }
            Head::Fixed => {
                Section::fixed(title).id_salt(salt).strength(heading(ui, HeaderStrength::Section)).show(ui, |ui, _| self.body(ui, body));
            }
            Head::Group { open } => {
                Section::new(title).initially_open(open).id_salt(salt).show(ui, |ui, _| self.body(ui, body));
            }
            Head::Rule => {
                Stack::new().id_salt(salt).fill_width().show(ui, |ui, _| {
                    Divider::horizontal().show(ui);
                    self.body(ui, body);
                });
            }
            // A titled frame: the title is the section's own heading, inside the frame's top. A frame lays its rows out
            // as a group box does, apart from the form's: its captions share a column of their own, so they start at the
            // frame's edge with its options and not at the form's widest caption.
            Head::Frame => {
                Stack::new().id_salt(salt).fill_width().surface(SurfaceKind::Frame).pad(Pad::Control).show(ui, |ui, _| {
                    let group = || FieldGroup::new(title.clone()).id_salt("frame rows");
                    if title.as_str().is_empty() {
                        group().show(ui, |ui, _| self.body(ui, body));
                    } else {
                        Section::fixed(title.clone())
                            .id_salt("frame")
                            .strength(heading(ui, HeaderStrength::Caption))
                            .show(ui, |ui, _| group().show(ui, |ui, _| self.body(ui, body)));
                    }
                });
            }
            Head::End => self.body(ui, body),
            Head::Check => {
                Stack::new().id_salt(salt).show(ui, |ui, _| {
                    self.row(ui, head, false);
                    // The rows take input only while the head is checked.
                    let locked = self.locked;
                    self.locked |= !self.work.bool(&head.key).unwrap_or(false);
                    self.gates.push(head.key.clone());
                    self.body(ui, body);
                    self.gates.pop();
                    self.locked = locked;
                });
            }
        }
        self.heading = outer;
        self.beside_run = run;
        self.follows = follows;
    }

    /// `param` as the pass shows it, `compact` in a pair.
    fn make_line<'r>(&self, param: &'r Param, compact: bool, nested: &'r [Param], bare: bool) -> Line<'r> {
        let key = param.key.as_str();
        Line {
            param,
            key,
            automation_key: self.prefix.as_deref().map(|prefix| crate::runtime::access::part_key(prefix, key)),
            name: plain(&param.label),
            enabled: param.enabled(&self.work) && !self.locked,
            mixed: self.work.is_mixed(key),
            helped: Cell::new(false),
            compact,
            nested,
            bare,
            follows: self.follows,
            refused: self.refusals.iter().find(|(refused, _)| refused == key).map(|(_, reason)| reason.clone()),
            caption_hidden: param.option().hides_caption(&self.work),
            access: None,
        }
    }

    fn row(&mut self, ui: &mut Ui, param: &Param, compact: bool) {
        self.row_with(ui, param, compact, &[]);
    }

    /// Shows `param`'s row with the rows `nested` under its options.
    fn row_with(&mut self, ui: &mut Ui, param: &Param, compact: bool, nested: &[Param]) {
        self.line(ui, param, compact, nested, false);
    }

    /// Shows `param`'s row; a `bare` row is its control alone, with no caption.
    fn line(&mut self, ui: &mut Ui, param: &Param, compact: bool, nested: &[Param], bare: bool) {
        if !param.visible(&self.work) {
            return;
        }
        // An uncaptioned row beside others on a line has no caption to align with the form's: it is its control alone.
        let bare = bare || (self.beside_run && plain(&param.label).as_str().is_empty());
        let mut line = self.make_line(param, compact || self.beside_run, nested, bare);
        // The row's key is live where the pass takes it, the row takes input and a control of the row can take the
        // focus; a row of text with no stop (a note) and a heading have none.
        // A disabled row shows no letter, but stays a candidate: an earlier press of the frame may enable it.
        let scope = Env::of(ui);
        let keyed =
            if self.access_keys && scope.enabled && !scope.read_only && !matches!(param.kind, ParamKind::ReadOnlyText { .. } | ParamKind::Section) {
                param.access().filter(|(letter, _)| access_key_of(*letter).is_some())
            } else {
                None
            };
        line.access = keyed.filter(|_| line.enabled);
        // A row nested in another row's control keeps what that row has settled.
        let outer_settled = self.settled.take();
        let held = self.work.get(line.key).cloned();
        let held_unit = param.option().typed_unit_key(&param.key).map(|unit| HeldUnit {
            key: unit.to_owned(),
            value: self.work.get(unit).cloned(),
            mixed: self.work.is_mixed(unit),
        });
        // A disabled row shows its `disabled_value` over the values, which keep its own.
        let own = param.shown_disabled().filter(|_| !line.enabled).map(|shown| {
            line.mixed = false;
            let mut work = self.work.clone();
            work.set(line.key, shown.clone());
            std::mem::replace(&mut self.work, work)
        });
        if self.access_keys {
            // The row takes its place before the rows nested in its control (a radio option's), and focus on a nested
            // row is that row's.
            let at = self.shown_rows;
            self.shown_rows += 1;
            let ctx = ui.ctx().clone();
            self.shows.push(param.clone());
            let ((), stops) = crate::runtime::focus::stops_in(&ctx, || param.with_draft_owner(ui, |ui| self.show_row(ui, &line)));
            if stops.focused && self.focused_row.is_none() {
                self.focused_row = Some(at);
            }
            // Presses of the last pass reached this row before its control could take them: the one that holds the focus
            // moves it here, and a row that shows with no stop passes each press on. A row that no longer takes the
            // press's letter takes none of them.
            let letter_here = keyed.map(|(letter, _)| letter.to_ascii_uppercase());
            if !ui.is_sizing_pass() && line.enabled {
                for deferred in &self.memo.deferred {
                    if deferred.key != param.key || letter_here != Some(deferred.letter) {
                        continue;
                    }
                    match stops.first {
                        Some(first) => {
                            if deferred.focus {
                                crate::runtime::focus::request(&ctx, first);
                            }
                        }
                        None => self.missed.push((at, deferred.clone())),
                    }
                }
                self.memo.deferred.retain(|deferred| deferred.key != param.key);
            }
            // An enabled row with no stop a request reaches takes no press: it would pick the row and move no focus. A
            // disabled row stays a candidate only for a letter: Alt with a digit composes a character code, which a
            // capture for a row that may never take the press would break.
            if let Some((letter, _)) = keyed.filter(|(letter, _)| if line.enabled { stops.first.is_some() } else { letter.is_ascii_alphabetic() }) {
                let check = match param.kind {
                    ParamKind::Bool { default } => Some(default),
                    _ => None,
                };
                let letter = letter.to_ascii_uppercase();
                let first = stops.first.filter(|_| line.enabled);
                if let Some(crate::runtime::focus::FocusTarget::Id(id)) = first {
                    crate::runtime::access::report_access_key(&ctx, id, letter);
                }
                let shows = self.shows[..self.shows.len() - 1].to_vec();
                let radio = matches!(param.kind, ParamKind::Radio { .. }).then(|| self.work.get(line.key).cloned());
                self.keyed.push(Keyed { letter, param: param.clone(), at, first, check, radio, gates: self.gates.clone(), shows });
            }
        } else {
            param.with_draft_owner(ui, |ui| self.show_row(ui, &line));
        }
        if let Some(own) = own {
            self.work = own;
        }
        // The rule has run for the values of the control's edit, so it runs here for a later change of the pass alone.
        let settled = std::mem::replace(&mut self.settled, outer_settled).unwrap_or_else(|| held.clone());
        param.changed(settled.as_ref(), &mut self.work);
        // The picker opens at the colour the row's resets and change rule leave.
        if let Some(picks) = param.picks_color().filter(|_| std::mem::take(&mut self.picked_color_option)) {
            let color = self.work.color(&picks.key).map_or(Srgba::rgb(0.0, 0.0, 0.0), Srgba::from_rgb_array);
            self.color = Some(ColorRequest::new(picks.key.clone(), color).title(picks.title.clone()));
        }
        self.lift(param, held, held_unit);
        if let Some(link) = param.option().help_link().filter(|_| line.helped.get()) {
            self.help_link = Some(link.to_owned());
        }
        if matches!(param.kind, ParamKind::Bool { .. }) {
            self.under(ui, nested, line.key, false);
        }
        if self.access_keys {
            self.shows.pop();
        }
    }

    /// Takes this pass's presses of Alt with the rows' access keys, captured for `owner`: each moves the focus to the
    /// first enabled row with the letter after the focused row, else to the first with it, and toggles a Bool row's
    /// value. Rows in a dialog with more than one group of rows take their presses together: a group that does not take
    /// them hands its rows to the one that does (`link`), which is the last shown that takes input.
    fn access_keys(&mut self, ctx: &egui::Context, owner: Id, name: &Arc<str>) {
        if let Some(link) = self.link {
            // The rows of the groups before this one stay for the group that takes the presses; this group's earlier
            // run of the pass and the groups after it, if any, are stale.
            let mut share = link.share.borrow_mut();
            drop(share.groups.split_off(&link.index));
            if !link.dispatch {
                for (chord, _) in access_bindings(&self.keyed) {
                    crate::runtime::keys::capture(ctx, owner, chord);
                }
                let (keyed, missed) = (std::mem::take(&mut self.keyed), std::mem::take(&mut self.missed));
                share.groups.insert(link.index, GroupKeys { end: self.shown_rows, focused: self.focused_row, keyed, missed });
                return;
            }
            // Every row of the dialog is a candidate, in the order shown, and the focused one is the dialog's.
            let mut focused = None;
            for group in std::mem::take(&mut share.groups).into_values() {
                focused = focused.or(group.focused);
                self.keyed.extend(group.keyed);
                self.missed.extend(group.missed);
            }
            self.focused_row = focused.or(self.focused_row);
        }
        self.keyed.sort_unstable_by_key(|row| row.at);
        let bindings = access_bindings(&self.keyed);
        let chords: Vec<_> = bindings.iter().map(|(chord, _)| *chord).collect();
        for &chord in &chords {
            crate::runtime::keys::capture(ctx, owner, chord);
        }
        // A deferred press lasts one pass: the row it names has shown by now, or will not. A row that showed with no
        // stop passes each press on to the next row with the letter, in the order pressed; a press a later one took the
        // focus from moves none.
        self.memo.deferred.clear();
        let mut missed = std::mem::take(&mut self.missed);
        missed.sort_unstable_by_key(|(_, deferred)| deferred.seq);
        for (at, deferred) in missed {
            let focused = self.focused_row;
            self.focused_row = Some(at);
            self.press(ctx, deferred.letter, name, deferred.focus);
            if !deferred.focus {
                self.focused_row = focused;
            }
        }
        while let Some(chord) = crate::runtime::keys::take_first_claimed(ctx, owner, &chords) {
            let Some(letter) = bindings.iter().find_map(|(key, letter)| (*key == chord).then_some(*letter)) else { continue };
            self.press(ctx, letter, name, true);
        }
        if let Some(link) = self.link {
            let mut share = link.share.borrow_mut();
            share.deferred = self.memo.deferred.clone();
            share.settled = true;
        }
    }

    /// Takes one press of Alt with `letter`: it reaches the first eligible row with the letter after the focused row,
    /// else the first with it, toggles a Bool row's value and, when it holds the `focus`, moves the focus to the row.
    fn press(&mut self, ctx: &egui::Context, letter: char, name: &Arc<str>, focus: bool) {
        // A row takes the press only while it and the rows and sections it stands in are shown, it is enabled and not
        // locked by an unticked head, as the values stand now: an earlier press of the frame may have changed them.
        let eligible = || {
            self.keyed.iter().filter(|row| {
                row.letter == letter
                    && row.param.visible(&self.work)
                    && row.shows.iter().all(|outer| outer.visible(&self.work))
                    && row.param.enabled(&self.work)
                    && row.gates.iter().all(|gate| self.work.bool(gate).unwrap_or(false))
            })
        };
        let Some(row) = eligible().find(|row| self.focused_row.is_none_or(|focused| row.at > focused)).or_else(|| eligible().next()) else {
            return;
        };
        if let Some(default) = row.check {
            let key = &row.param.key;
            let before = self.work.clone();
            // A mixed box becomes checked, as a click makes it, whatever its default.
            let on = !self.work.is_mixed(key) && self.work.bool(key).unwrap_or(default);
            self.work.set(key, FieldValue::Bool(!on));
            row.param.changed(before.get(key), &mut self.work);
            if let Some(link) = self.link {
                link.share.borrow_mut().toggled = true;
            }
            self.events.push(EditEvent::set(Mixed::Same(before), self.work.clone(), name.clone(), None));
        }
        // A radio row's stop is the option selected as the pass showed it; once an earlier press moved the selection,
        // the next pass finds the selected one.
        let first = row.first.filter(|_| row.radio.as_ref().is_none_or(|shown| shown.as_ref() == self.work.get(&row.param.key)));
        let (at, key) = (row.at, row.param.key.clone());
        if focus {
            // This press takes the focus from every earlier one; a deferred one still passes its press on.
            for deferred in &mut self.memo.deferred {
                deferred.focus = false;
            }
        }
        match first {
            Some(first) => {
                if focus {
                    crate::runtime::focus::request(ctx, first);
                }
            }
            // The row was disabled as the pass showed it, so its control has no stop yet, or its selection moved: the
            // next pass completes the press.
            None => {
                let seq = self.memo.deferred.len();
                self.memo.deferred.push(Deferred { key, letter, focus, seq });
            }
        }
        // Another press in the pass goes on from the row this one reached.
        if focus {
            self.focused_row = Some(at);
        }
    }

    /// Notes the events of a control that edits one value, as edits of the whole values once the row has written it.
    fn note<T: Clone>(&mut self, events: &EditEvents<T>, to: impl Fn(T) -> Option<FieldValue>) {
        self.pending.extend(events.clone().filter_map_or_cancel(to));
    }

    /// Writes the events of a range row's `control` to the row as [`take`](Self::take) does. `stored` gives the value that
    /// the row stores for a new number at `places` decimals. The number from before an edit keeps every digit, including
    /// when an empty field (`empty`) restores it. An integer that the row held before the edit comes back as that integer,
    /// because an `f64` cannot hold every `i64`.
    fn take_range(
        &mut self,
        ui: &Ui,
        line: &Line<'_>,
        control: Id,
        (events, empty): (EditEvents<Option<f64>>, bool),
        places: Option<u32>,
        stored: impl Fn(f64) -> FieldValue,
    ) {
        let key = line.key;
        let emptied = emptied_gesture(&events, empty);
        let held = match self.work.get(key) {
            Some(FieldValue::Int(int)) => Some(*int),
            _ => None,
        };
        let noted: EditEvents<FieldValue> = events
            .into_iter()
            .filter_map(|event| {
                let began = number_before(&event);
                let start = match &event {
                    EditEvent::Begin { .. } => {
                        self.memo.range_starts.insert(key.to_owned(), held);
                        held
                    }
                    EditEvent::Set { .. } => held,
                    _ => self.memo.range_starts.get(key).copied().flatten(),
                };
                let before = |v: f64| start.filter(|int| *int as f64 == v).map_or_else(|| range_number(v, places), FieldValue::Int);
                event.filter_map_or_cancel(|number| number.map(|v| if empty || began == Some(v) { before(v) } else { stored(v) }))
            })
            .collect();
        self.take(ui, line, control, &noted);
        self.take_emptied(ui, line, control, emptied);
    }

    /// Writes `edit`, the edit of the row's control, to the row ([`take`](Self::take)).
    fn write<T: Clone>(&mut self, ui: &Ui, line: &Line<'_>, edit: &EditResponse<T>, to: impl Fn(T) -> Option<FieldValue>) {
        self.take(ui, line, edit.response.id, &edit.events.clone().filter_map_or_cancel(to));
    }

    /// Writes the events of the number field `control` to the row ([`take`](Self::take)). `to` gives the value of a new
    /// number, and `empty` is true while the field's text is deleted. The row then has the value from before the edit, as
    /// after a cancel, until a number is typed.
    fn take_number<T: Clone>(
        &mut self,
        ui: &Ui,
        line: &Line<'_>,
        control: Id,
        (events, empty): (&EditEvents<Option<T>>, bool),
        to: impl Fn(T) -> FieldValue,
    ) {
        self.take(ui, line, control, &events.clone().filter_map_or_cancel(|number| number.map(&to)));
        self.take_emptied(ui, line, control, emptied_gesture(events, empty));
    }

    /// Puts back what the row had before the gesture `emptied` of the number field `control`, whose text is deleted, and
    /// lets the gesture go on from there. `None` changes nothing.
    fn take_emptied(&mut self, ui: &Ui, line: &Line<'_>, control: Id, emptied: Option<GestureId>) {
        let Some(id) = emptied else { return };
        let restart =
            [EditEvent::cancel(id, CancelReason::Unchanged, Some(Mixed::Mixed)), EditEvent::begin(id, Mixed::Mixed, line.name.as_str().into(), None)];
        self.put(ui, line, control, &restart.into_iter().collect());
        if let Some(value) = self.work.get(line.key).cloned() {
            self.pending.push(EditEvent::update(id, value));
        }
    }

    /// Notes `events`, the edit by the component `control`, and writes them to the row ([`put`](Self::put)).
    fn take(&mut self, ui: &Ui, line: &Line<'_>, control: Id, events: &EditEvents<FieldValue>) {
        self.pending.extend(events.clone());
        self.put(ui, line, control, events);
    }

    /// Writes `events`, the edit by the component `control`, to the row's value and runs the row's change rule for each
    /// value. A cancel puts back what the row had before the edit (every digit of its number, no value or the mixed
    /// mark) and the other values that the rule changed since. A value that something else changed in the meantime stays:
    /// the row's own, a number of its point, grid or color, or one that the rule wrote.
    fn put(&mut self, ui: &Ui, line: &Line<'_>, control: Id, events: &EditEvents<FieldValue>) {
        if events.is_empty() {
            return self.take_in(ui, line, control);
        }
        let (key, param) = (line.key, line.param);
        let ruled = param.has_change_rule();
        let mut linked = self.memo.linked.remove(&control).unwrap_or_default();
        for event in events {
            if let EditEvent::Begin { id, .. } = event {
                linked = Linked { gesture: Some(*id), keys: BTreeMap::new() };
            }
            let mut row = RowValues { key: key.to_owned(), fields: self.work.clone() };
            let mut changed = Vec::new();
            apply_edit(ui.ctx(), control, &EditEvents::from(event.clone()), &mut row, RowValues::merged, |row, value| {
                let before = row.fields.get(key).cloned();
                row.fields.set(key, value.clone());
                // A cancel puts the linked keys back below, each where nothing else changed it since.
                if ruled && !matches!(event, EditEvent::Cancel { .. }) {
                    let set = row.fields.clone();
                    param.changed(before.as_ref(), &mut row.fields);
                    changed.extend(changed_keys(&set, &row.fields));
                }
            });
            // A cancel gives the whole form as it was at the start of the edit, and other rows can have changed since. So
            // only the row's own value comes from there, and each linked key goes back on its own.
            put_slot(&mut self.work, key, &slot(&row.fields, key));
            let ended = matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. }) && linked.gesture == event.id();
            if ended && matches!(event, EditEvent::Cancel { before: Some(_), .. }) {
                for (other, kept) in &linked.keys {
                    if !changed.contains(other) && slot(&self.work, other) == kept.left {
                        put_slot(&mut self.work, other, &kept.start);
                    }
                }
            }
            for other in changed {
                let (now, left) = (slot(&self.work, &other), slot(&row.fields, &other));
                put_slot(&mut self.work, &other, &left);
                // A value that something else wrote since the rule's last one is what a cancel puts back.
                let start = linked.keys.remove(&other).filter(|kept| kept.left == now).map_or(now, |kept| kept.start);
                linked.keys.insert(other, LinkedKey { start, left });
            }
            if ended {
                linked = Linked::default();
            }
        }
        if linked.gesture.is_some() {
            self.memo.linked.insert(control, linked);
        }
        self.settled = Some(self.work.get(key).cloned());
    }

    /// Takes in what something else changed in a pass without an event of the edit that `control` runs, so that a cancel
    /// keeps the row's own value and the values that its change rule wrote, also when they are set back later.
    fn take_in(&mut self, ui: &Ui, line: &Line<'_>, control: Id) {
        let Some(linked) = self.memo.linked.get_mut(&control) else { return };
        for (key, kept) in &mut linked.keys {
            kept.take_in(slot(&self.work, key));
        }
        let mut row = RowValues { key: line.key.to_owned(), fields: self.work.clone() };
        apply_edit(ui.ctx(), control, &EditEvents::<FieldValue>::new(), &mut row, RowValues::merged, |_, _| {});
    }

    /// Lifts the events the control of the row `param` noted to edits of the whole values: each carries the values around
    /// the row's own, which stood at `held` before the row. A cancel that ends the row's events carries the values the row
    /// has put back, or the mixed mark when the row is a number row that is mixed again. A row that keeps a typed unit may
    /// have changed it with its value: `unit` is what that unit held before the row, which the values before each edit
    /// carry.
    fn lift(&mut self, param: &Param, held: Option<FieldValue>, unit: Option<HeldUnit>) {
        let key = param.key.as_str();
        let events = std::mem::take(&mut self.pending);
        if events.is_empty() {
            return;
        }
        let mut base = self.work.clone();
        match held {
            Some(held) => base.set(key, held),
            None => {
                base.remove(key);
            }
        }
        let lifted = events.map(|value| {
            let mut fields = base.clone();
            fields.set(key, value);
            fields
        });
        let last = lifted.len() - 1;
        let is_number = matches!(
            param.kind,
            ParamKind::Range { .. } | ParamKind::Number { .. } | ParamKind::Int { .. } | ParamKind::Angle { .. } | ParamKind::OptionalNumber { .. }
        );
        let is_mixed_number = is_number && self.work.is_mixed(key);
        self.events.extend(lifted.into_iter().enumerate().map(|(at, mut event)| {
            if at == last
                && !is_mixed_number
                && let EditEvent::Cancel { before: Some(before), .. } = &mut event
            {
                *before = Mixed::Same(self.work.clone());
            }
            if let Some(unit) = &unit {
                unit_before(&mut event, unit);
            }
            event
        }));
    }

    /// Shows `line`'s control, chosen by its kind.
    fn show_row(&mut self, ui: &mut Ui, line: &Line<'_>) {
        let param = line.param;
        match &param.kind {
            ParamKind::Range { min, max, scale, .. } => self.range(ui, line, *min..=*max, *scale),
            ParamKind::Number { .. } if param.option().units().is_some() => self.with_units(ui, line),
            ParamKind::Number { min, max, step, decimals, .. } => self.number(ui, line, bounds(*min, *max), *step, *decimals),
            ParamKind::Int { min, max, .. } => self.int(ui, line, *min, *max),
            ParamKind::Bool { default } => self.check(ui, line, *default),
            ParamKind::Choice { options, .. } => self.choice(ui, line, options),
            ParamKind::Radio { options, details, .. } => self.radio_options(ui, line, options, details),
            ParamKind::Angle { default, min, max, decimals } => self.angle(ui, line, *default, *min..=*max, *decimals),
            ParamKind::Color { .. } => self.color(ui, line),
            ParamKind::Grid { cells, .. } => self.grid(ui, line, *cells),
            ParamKind::Point { default } => self.point(ui, line, *default),
            ParamKind::Channel { names, default } => self.channel(ui, line, names, *default),
            ParamKind::Text { default } => self.text(ui, line, default),
            ParamKind::OptionalNumber { min, max, initial, decimals, .. } => self.optional(ui, line, *min..=*max, *initial, *decimals),
            ParamKind::ReadOnlyText { text } => self.read_only_text(ui, line, text),
            ParamKind::Custom(_) => self.custom(ui, line),
            ParamKind::Blend { modes, unlisted_label, .. } => self.blend(ui, line, modes, unlisted_label.as_ref()),
            ParamKind::Pattern { .. } => self.pattern(ui, line),
            ParamKind::Files { folder_mode, request, open_files } => self.files(ui, line, *folder_mode, request, open_files),
            ParamKind::Section => {}
        }
    }

    /// Keeps a row's range alert for the output.
    fn alert(&mut self, alert: Option<RangeAlert>) {
        if alert.is_some() {
            self.out_of_range = alert;
        }
    }

    /// Keeps a row's emptied entry for the output, when the row asks for it ([`Param::alert_when_empty`]).
    fn note_emptied(&mut self, line: &Line<'_>, emptied: Option<RangeAlert>) {
        if line.param.option().alert_when_empty() && emptied.is_some() {
            self.emptied = emptied;
        }
    }

    /// A range row: inline beside its label in the row's field, or stacked under its own caption across the form.
    fn range(&mut self, ui: &mut Ui, line: &Line<'_>, range: RangeInclusive<f64>, scale: SliderScale) {
        let value = self.work.number(line.key).unwrap_or(*range.start());
        let option = line.param.option();
        let step = option.range_step();
        if option.popup_slider {
            self.popup_range(ui, line, range, value, step);
            return;
        }
        let places = option.range_places();
        let layout = self.sliders;
        let after = self.after_slider;
        let default = line.param.default_value().and_then(number_of);
        let short = option.short_slider();
        let helped = option.help_link().is_some() && !line.bare;
        let mut show = |ui: &mut Ui| {
            let mut slider =
                SliderField::new(line.name.clone(), line.bind(value, default), range.clone()).scale(scale).layout(layout).after_slider(after);
            if option.blank_when_disabled {
                slider = slider.blank_when_disabled();
            }
            // `typed_range` leaves the field's default step to the track, where `SliderField::numeric_range` widens it too.
            if let Some(bounds) = &option.numeric_range {
                slider = slider.typed_range(bounds.clone());
            }
            if let Some(places) = option.truncated_range_display {
                slider = slider.truncate_display(places);
            } else if let Some(places) =
                row_places(ui, places, option.range_typed_decimals, line.param.unit, step).filter(|_| option.length().is_none())
            {
                slider = slider.field_decimals(FieldDecimals::AtMost(places));
            }
            if let Some(key) = &line.automation_key {
                slider = slider.automation_key(key.clone());
            }
            if let Some(target) = option.range_edit_target() {
                slider = slider.edit_target(target.with(history_target(ui).unwrap_or_default()));
            } else if let Some(revision) = history_target(ui) {
                slider = slider.edit_target(revision);
            }
            if short {
                slider = slider.short(true).field_sizing(Sizing::Content);
            }
            if let Some(step) = step {
                slider = slider.step(step);
            }
            // An arrow step leaves typed values at the row's decimals; they commit when the field does, as snapped ones do.
            if let Some(typed) = typed_places(&option, places, step) {
                slider = slider.typed_decimals(typed).commit_typed(true).stored_offsets(places.map(|places| places as usize));
            }
            if let Some(typed) = option.range_typed_decimals {
                slider = slider.typing_decimals(typed).commit_typed(true);
            }
            // A typed fraction rounds with the range alert; a signed shift writes its plus sign.
            if option.whole_only_inline_range() {
                slider = slider.whole_only();
            }
            if option.explicit_plus() {
                slider = slider.explicit_plus();
            }
            if option.refuses_typed_decimal() {
                slider = slider.refuse_typed_decimal();
            }
            if !option.marks().is_empty() {
                slider = slider.marks_labelled(option.marks().iter().cloned());
            }
            if let Some(kind) = line.param.unit {
                slider = slider.unit_kind(kind);
            }
            if let Some(lengths) = option.length() {
                slider = slider.lengths(lengths);
            }
            if let Some(text) = line.param.unit_label_text() {
                slider = slider.unit(text.clone());
            }
            if layout == SliderFieldLayout::Stacked {
                // Beside its help button the row's own id holds the key: a row keyed "help" would share the button's id.
                let salt = if helped { "slider" } else { line.key };
                slider = slider.id_salt(salt).enabled(line.enabled).reset_dot(option.resettable());
                if let Some(tip) = line.param.tooltip_text() {
                    slider = slider.tooltip(tip.clone());
                }
                // A bare row takes none of these, as an inline one does not.
                if let Some(icon) = option.caption_icon.as_ref().filter(|_| !line.bare) {
                    slider = slider.caption_icon(icon.clone());
                }
                if let Some((letter, at)) = line.access.filter(|_| !line.bare) {
                    slider = slider.caption_access_key(letter, at);
                }
            }
            let shown = slider.show(ui);
            self.unparsed |= shown.edit.unparsed;
            // A press on the slider can commit a typed number in the same pass: each part's events round by its own rule.
            let typed_events = shown.edit.events.len() - shown.slid_events;
            let control = shown.edit.response.id;
            let mut events = shown.edit.events.into_iter().map(|event| event.map(Some));
            let typed: EditEvents<Option<f64>> = events.by_ref().take(typed_events).collect();
            let slid: EditEvents<Option<f64>> = events.collect();
            self.take_range(ui, line, control, (typed, shown.empty_draft), places, |v| line.param.range_value_at(v, places));
            self.take_range(ui, line, control, (slid, false), places, |v| line.param.slid_value_at(v, places));
            self.alert(shown.out_of_range);
            self.note_emptied(line, shown.emptied);
        };
        match layout {
            SliderFieldLayout::Stacked if helped => {
                let row = Row::new().id_salt(line.key).enabled(line.enabled);
                let row = if line.compact { row } else { row.fill_width() };
                row.show(ui, |ui, _| {
                    show(ui);
                    line.help_button(ui);
                });
            }
            SliderFieldLayout::Stacked => show(ui),
            // A short row is as wide as its content, as a row in a shared line is.
            _ if short => {
                let compact = Line {
                    compact: true,
                    name: line.name.clone(),
                    automation_key: line.automation_key.clone(),
                    helped: Cell::new(false),
                    refused: line.refused.clone(),
                    ..*line
                };
                compact.show(ui, show);
                if compact.helped.get() {
                    line.helped.set(true);
                }
            }
            _ => line.show(ui, show),
        }
        // A stacked row stands in no field, which would show the reason under its control.
        if let Some(reason) = line.refused.as_ref().filter(|_| layout == SliderFieldLayout::Stacked && !line.bare) {
            Text::new(reason.clone()).role(TypeRole::Caption).tone(Tone::Bad).show(ui);
        }
    }

    fn popup_range(&mut self, ui: &mut Ui, line: &Line<'_>, range: RangeInclusive<f64>, value: f64, set_step: Option<f64>) {
        // Match the ordinary range row's number field precision when the caller sets no step.
        let option = line.param.option();
        // A whole-only row never steps by a fraction: without a whole step of its own it steps by one.
        let whole = option.whole_only();
        let default_step = if (range.end() - range.start()).abs() <= 10.0 && !whole { 0.01 } else { 1.0 };
        let lengths = option.length();
        let length_scale = lengths.and_then(|lengths| self.units.length_scale(lengths));
        // A converted whole shown value keeps the digits the stored unit needs, rather than rounding it a second time.
        let places = option.edit_places(length_scale.is_some());
        // A length row's set step is in the stored unit, so it is judged below in the shown unit; any other row's is judged here.
        let set_step = set_step.filter(|step| lengths.is_some() || !whole || is_whole_step(*step));
        let step = set_step.unwrap_or(default_step);
        let fallback = lengths.is_some() && length_scale.is_none();
        let kind = lengths.map(|lengths| if fallback { lengths.stored } else { lengths.shown }).or(line.param.unit);
        let symbol: Option<Label> =
            line.param.unit_label_text().filter(|_| !fallback).cloned().or_else(|| kind.map(|kind| self.units.symbol(kind).into()));
        let default = line.param.default_value().and_then(number_of).map(Some);
        // An arrow step leaves typed values at the row's decimals instead of snapping them to it.
        let typed = typed_places(&option, places, set_step);
        let typed_display = typed.map(|places| places.min(12));
        line.show(ui, |ui| {
            Row::new().show(ui, |ui, _| {
                let bind = line.bind(Some(value), default);
                // Whether the field snaps the popup slider to a set step: a length row's step counts only if it survived.
                let mut snaps = set_step.is_some();
                let mut field = match lengths {
                    // A length field keeps the shown unit's decimals and, without a set step, its step; a set step is
                    // in the stored unit and is converted for the field. Only a regular step snaps typed values.
                    Some(lengths) => {
                        let field = NumberField::length(line.name.clone(), bind, lengths);
                        // A whole-only row keeps a set step only when it is whole in the shown unit.
                        let shown_step = set_step
                            .map(|step| step * length_scale.unwrap_or(1.0))
                            .and_then(|step| if whole { whole_shown_step(step) } else { Some(step) });
                        // The slider snaps only to a set step that survived conversion to the shown unit.
                        snaps = shown_step.is_some();
                        match shown_step {
                            Some(step) => field.step(step).snap_typed(typed.is_none()),
                            // A whole-only length row without a whole shown step of its own steps by one shown unit.
                            None if whole => field.step(1.0),
                            _ => field,
                        }
                    }
                    None => NumberField::new(line.name.clone(), bind).commit_decimals(typed.unwrap_or_else(|| decimals_for_step(step))),
                }
                .range(option.numeric_range.clone().unwrap_or_else(|| range.clone()))
                .popup_slider(range.clone())
                .popup_slider_place(if option.popup_slider_under_thumb { PopupSliderPlace::UnderThumb } else { PopupSliderPlace::FieldAligned })
                .popup_slider_close_on_enter(option.popup_slider_close_on_enter)
                .snap_popup_slider(snaps)
                .refuse_typed_period_and_letters(option.refuse_typed_period_and_letters)
                .scrub_by_label();
                if whole {
                    field = field.whole_only(true);
                }
                if option.explicit_plus() {
                    field = field.explicit_plus();
                }
                if let Some(places) = option.truncated_range_display {
                    field = field.truncate_display(places);
                } else if let Some(places) = row_places(ui, places, option.range_typed_decimals, kind, Some(step))
                    .or(typed_display.filter(|places| option.range_typed_decimals.is_none_or(|typed| typed <= *places)))
                    .filter(|_| lengths.is_none())
                {
                    field = field.display_max_decimals(places);
                }
                if let Some(key) = &line.automation_key {
                    field = field.automation_key(key.clone());
                }
                if option.refuses_typed_decimal() {
                    field = field.refuse_typed_decimal(true);
                }
                if lengths.is_none() && (set_step.is_some() || default_step != 1.0) {
                    field = field.step(step).snap_typed(set_step.is_some() && typed.is_none());
                }
                if option.dialog_step_keys {
                    field = field.dialog_step_keys();
                }
                // Typed values commit when the field does. The field caps the displayed precision at 12 places.
                if let Some(typed) = typed_display {
                    field = field.commit_typed(true).stored_offsets(places.map(|places| places as usize));
                    if lengths.is_none() {
                        field = field.max_decimals(typed);
                    }
                }
                if option.step_from_typed {
                    field = field.step_from_typed();
                }
                if option.popup_slider_escape_undoes_step {
                    field = field.popup_slider_escape_undoes_step();
                }
                // The row's codec reads typed text, as a number row's does.
                if let Some(codec) = option.codec() {
                    field = field.codec(codec.clone());
                }
                if let Some(kind) = kind {
                    field = field.unit_kind(kind);
                }
                if symbol.is_some() {
                    field = field.unit_placement(UnitPlacement::After);
                }
                // The popup is a layer of its own, outside the row's field and its tooltip.
                if let Some(tip) = line.param.tooltip_text() {
                    field = field.popup_slider_tooltip(tip.clone());
                }
                let field = match option.range_typed_decimals {
                    Some(typed) => field.typing_decimals(typed).commit_typed(true).snap_typed(false),
                    None => field,
                };
                let field = match option.range_edit_target() {
                    Some(target) => field.edit_target(target.with(history_target(ui).unwrap_or_default())),
                    None => number_after_undo(ui, field),
                };
                let shown = field.show(ui);
                if let Some(symbol) = &symbol {
                    Text::new(symbol.clone()).show(ui);
                }
                self.alert(shown.out_of_range);
                self.note_emptied(line, shown.emptied);
                self.unparsed |= shown.edit.unparsed;
                // A whole shown value keeps the precision the stored unit needs, so the row's decimals do not round it again.
                let slid = shown.slid || shown.arrow_dragged;
                let stored = |v: f64| if slid { line.param.slid_value_at(v, places) } else { line.param.range_value_at(v, places) };
                self.take_range(ui, line, shown.edit.response.id, (shown.edit.events, shown.empty_draft), places, stored);
            });
        });
    }

    fn number(&mut self, ui: &mut Ui, line: &Line<'_>, range: Option<RangeInclusive<f64>>, step: f64, decimals: u32) {
        let value = self.work.number(line.key).unwrap_or(0.0);
        let option = line.param.option();
        let default = line.param.default_value().and_then(number_of).map(Some);
        let lengths = option.length_in(line.key, &self.work);
        // The row's step and unit label are for its lengths' own unit, not for a kept typed unit shown in its place.
        // A field without a conversion shows the stored unit.
        let units = self.units;
        let in_field = |lengths: LengthUnits| {
            if lengths.shown == lengths.stored || units.length_scale(lengths).is_some() { lengths.shown } else { lengths.stored }
        };
        let typed_unit = lengths.zip(option.length()).map(|(now, own)| (in_field(now), in_field(own))).filter(|(now, own)| now != own);
        let step = match typed_unit {
            // A whole-only row steps by one where the unit's own step is a fraction.
            Some((unit, _)) if option.whole_only() || option.strict_whole() => unit.step().max(1.0),
            Some((unit, _)) => unit.step(),
            None => step,
        };
        let unit_label = line.param.unit_label_text().filter(|_| typed_unit.is_none());
        line.show(ui, |ui| {
            let mut field = match (lengths, option.codec()) {
                (Some(lengths), Some(codec)) => NumberField::length(line.name.clone(), line.bind(Some(value), default), lengths).codec(codec.clone()),
                (Some(lengths), None) => NumberField::length(line.name.clone(), line.bind(Some(value), default), lengths),
                (None, codec) => {
                    line.scalar_field(self.units, line.bind(Some(value), default), decimals, codec, written(ui, self.shaded, Some(step), line))
                }
            }
            .step(step)
            .numeric_only(option.numeric_only())
            .refuse_letters(option.refuse_letters())
            .clamp_display(option.clamp_display());
            if let Some(value) = option.unreadable_value() {
                field = field.unreadable_as(value);
            }
            if option.clamps_quietly() {
                field = field.clamp_quietly(true);
            }
            if let Some(places) = option.length_decimals().filter(|_| option.length().is_some()) {
                field = field.max_decimals(places);
            }
            if let Some(key) = &line.automation_key {
                field = field.automation_key(key.clone());
            }
            if let Some(text) = unit_label {
                field = field.unit(text.clone());
            }
            if let Some(range) = range.clone() {
                field = field.range(range);
            }
            if let Some(arrows) = option.step_arrows() {
                field = field.step_arrows(arrows);
            }
            if option.scrub_by_label() {
                field = field.scrub_by_label();
            }
            if option.whole_only() {
                field = field.whole_only(true);
            }
            if option.strict_whole() {
                field = field.invalid_fractions().invalid_entries();
            }
            if option.refuses_typed_decimal() {
                field = field.refuse_typed_decimal(true);
            }
            if option.step_keeps_decimals() {
                field = field.step_keeps_decimals();
            }
            let shown = number_after_undo(ui, field).show(ui);
            // Only a number past the bounds is quiet: a fraction a whole-only row rounds is still reported.
            // The row's alert options word either alert.
            let worded = |mut alert: RangeAlert| {
                if let Some(places) = option.alert_decimals() {
                    alert.decimals = places..=places;
                }
                if option.alert_without_unit() {
                    alert.unit = None;
                    alert.unit_kind = None;
                }
                alert
            };
            let alert = shown.out_of_range.filter(|alert| !option.clamps_quietly() || alert.range.contains(&alert.typed)).map(worded);
            self.alert(alert);
            if let Some(alert) = shown.invalid_entry.filter(|_| option.strict_whole()) {
                self.invalid_entry = Some(worded(alert));
            }
            self.unparsed |= shown.edit.unparsed;
            let mut unit_changes = false;
            // The unit first: the row's change rule runs with the number and can read it.
            if let (Some(key), Some(unit)) = (option.typed_unit_key(line.key), shown.typed_unit.and_then(unit_value)) {
                unit_changes = self.work.get(key) != Some(&unit);
                self.work.set(key, unit);
            }
            let number = self.work.get(line.key).cloned();
            self.take_number(ui, line, shown.edit.response.id, (&shown.edit.events, shown.empty_draft), FieldValue::Number);
            if unit_changes && self.work.get(line.key) == number.as_ref() {
                // The number was applied while it was typed, so the rule has not run with the unit yet.
                line.param.changed(None, &mut self.work);
            }
        });
    }

    /// A number row with a unit menu: the field shows the base value in the chosen unit.
    fn with_units(&mut self, ui: &mut Ui, line: &Line<'_>) {
        let ParamKind::Number { min, max, step, decimals, .. } = &line.param.kind else { return };
        let option = line.param.option();
        let Some(choices) = option.units() else { return };
        let base = self.work.number(line.key).unwrap_or(0.0);
        let at = self.work.text(choices.key()).and_then(|id| choices.list().iter().position(|unit| unit.id == id)).unwrap_or(choices.initial());
        let Some(chosen) = choices.list().get(at) else { return };
        let factor = chosen.factor;
        let range = bounds(min.map(|m| m / factor), max.map(|m| m / factor));
        let entries: Vec<Entry<UnitKind>> = choices.list().iter().map(|unit| Entry::new(unit.kind, unit.label.clone())).collect();
        let unit_name = self.words.unit.clone();
        if choices.is_shared() {
            line.show(ui, |ui| {
                let mut field = bound_field(
                    self.units,
                    line.name.clone(),
                    line.bind(Some(base / factor), None),
                    *decimals,
                    Some(chosen.kind),
                    None,
                    written(ui, self.shaded, Some(*step / factor), line),
                )
                .step(*step / factor)
                .id_salt("field");
                if let Some(key) = &line.automation_key {
                    field = field.automation_key(key.clone());
                }
                if let Some(range) = range.clone() {
                    field = field.range(range);
                }
                if option.whole_only() {
                    field = field.whole_only(true);
                }
                if option.refuses_typed_decimal() {
                    field = field.refuse_typed_decimal(true);
                }
                let shown = number_after_undo(ui, field).show(ui);
                self.alert(shown.out_of_range);
                self.unparsed |= shown.edit.unparsed;
                let edit = (&shown.edit.events, shown.empty_draft);
                self.take_number(ui, line, shown.edit.response.id, edit, |v| FieldValue::Number(v * factor));
            });
            return;
        }
        line.show(ui, |ui| {
            let mut field = UnitSelect::new(line.name.clone(), line.bind(Some(base / factor), None), Bind::given(chosen.kind), &entries)
                .unit_label(unit_name.clone())
                .id_salt("field");
            if let Some(revision) = history_target(ui) {
                field = field.edit_target(revision);
            }
            if let Some(key) = &line.automation_key {
                field = field.automation_key(key.clone());
            }
            if let Some(range) = range.clone() {
                field = field.range(range);
            }
            if option.refuses_typed_decimal() {
                field = field.refuse_typed_decimal(true);
            }
            let shown = field.show(ui);
            self.alert(shown.out_of_range);
            self.unparsed |= shown.edit.unparsed;
            // The row's change rule runs as the number is written, and reads a unit that is picked in the same pass.
            let picked = shown.unit.landed().copied();
            if let Some(unit) = picked.and_then(|kind| choices.list().iter().find(|unit| unit.kind == kind)) {
                self.work.set(choices.key(), FieldValue::Text(unit.id.clone()));
            }
            let edit = (&shown.edit.events, shown.empty_draft);
            self.take_number(ui, line, shown.edit.response.id, edit, |v| FieldValue::Number(v * factor));
        });
    }

    fn int(&mut self, ui: &mut Ui, line: &Line<'_>, min: Option<i64>, max: Option<i64>) {
        let value = self.work.int(line.key).unwrap_or(0);
        let range = bounds(min.map(|m| m as f64), max.map(|m| m as f64));
        let random = line.param.option().randomize();
        // Emptied text takes the row's empty value, when it has one ([`Param::empty_value`]), held to the row's range
        // as a typed value is; else it keeps the value. The empty value stays an i64, so a large one is not rounded.
        let empty = line.param.option().empty_value().map(|v| max.map_or(v, |m| v.min(m))).map(|v| min.map_or(v, |m| v.max(m)));
        let whole = move |v: Option<f64>| v.map(|v| v.round() as i64).or(empty);
        let default = line.param.default_value().and_then(number_of).map(Some);
        line.show(ui, |ui| {
            beside(ui, |ui| {
                let mut field = line.scalar_field(self.units, line.bind(Some(value as f64), default), WHOLE, None, Written::Trimmed).id_salt("field");
                if let Some(key) = &line.automation_key {
                    field = field.automation_key(key.clone());
                }
                if let Some(range) = range.clone() {
                    field = field.range(range);
                }
                let shown = number_after_undo(ui, field).show(ui);
                self.alert(shown.out_of_range);
                self.unparsed |= shown.edit.unparsed;
                let edit = (&shown.edit.events.map(whole), shown.empty_draft);
                self.take_number(ui, line, shown.edit.response.id, edit, FieldValue::Int);
                if random && clicked(&Button::new(self.words.randomize.clone()).id_salt("random").show(ui)) {
                    let mut state = self.seed.unwrap_or(self.start);
                    let drawn = random_in(&mut state, min.unwrap_or(0), max.unwrap_or(RANDOM_HIGH));
                    self.seed = Some(state);
                    self.memo.sequence = Some(state);
                    self.work.set(line.key, FieldValue::Int(drawn));
                }
            });
        });
    }

    fn check(&mut self, ui: &mut Ui, line: &Line<'_>, default: bool) {
        let value = self.work.bool(line.key).unwrap_or(default);
        let check = || {
            let mut check = Checkbox::new(line.bind(value, Some(default))).label(line.name.clone()).id_salt(line.key).enabled(line.enabled);
            if let Some(key) = &line.automation_key {
                check = check.automation_key(key.clone());
            }
            if let Some(tip) = line.param.tooltip_text() {
                check = check.tooltip(tip.clone());
            }
            match line.access {
                Some((letter, Some(at))) => check.access_key_at(letter, at),
                Some((letter, None)) => check.access_key(letter),
                None => check,
            }
        };
        let shown = match line.param.option().check_caption() {
            // A captioned check row is a field: its caption, then the box with its own text in a row, as a field shows
            // a check box's text only there.
            Some(caption) if !line.bare && !line.compact => {
                let mut shown = None;
                let mut field = Field::new(caption.clone()).id_salt(line.key).enabled(line.enabled);
                if let Some(tip) = line.param.tooltip_text() {
                    field = field.tooltip(tip.clone());
                }
                field.show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| shown = Some(check().show(ui)));
                });
                let Some(shown) = shown else { return };
                shown
            }
            // Its line starts before it, so it takes no indent of its own past the captions.
            _ if line.follows => with_values(
                ui,
                |values| {
                    values.set(UncaptionedRows::Start);
                },
                |ui| check().show(ui),
            ),
            _ => check().show(ui),
        };
        self.write(ui, line, &shown, |v| Some(FieldValue::Bool(v)));
    }

    fn choice(&mut self, ui: &mut Ui, line: &Line<'_>, options: &[(String, Label)]) {
        let value = self.work.text(line.key).map(str::to_owned).or_else(|| line.param.kind.default_value().and_then(text_of)).unwrap_or_default();
        let row = line.param.option();
        let mut entries: Vec<Entry<String>> = Vec::with_capacity(options.len());
        for (at, (id, label)) in options.iter().enumerate() {
            if at > 0 && row.separated_before(at) {
                entries.push(Entry::separator());
            }
            entries.push(option_entry(line.param, id, label));
        }
        if !options.iter().any(|(id, _)| id == &value) {
            let label = Env::of(ui).words::<ParamWords>().missing.fill(&[("name", value.as_str())]);
            entries.push(Entry::new(value.clone(), label).enabled(false));
        }
        let searchable = row.searchable();
        let every_option = row.lists_every_option();
        let default = line.param.default_value().and_then(text_of);
        line.show(ui, |ui| {
            let mut select =
                Select::new(line.name.clone(), line.bind(value.clone(), default.clone()), &entries).enter_submits(row.choice_submits_on_enter());
            if let Some(key) = &line.automation_key {
                select = select.automation_key(key.clone());
            }
            // A compact row (in a pair or a shared line) takes the room its value needs, so the line stays one line.
            if line.compact {
                select = select.sizing(Sizing::Content);
            }
            if searchable {
                select = select.searchable();
            }
            if every_option {
                select = select.lists_every_option();
            }
            if let Some(pictures) = row.option_pictures() {
                select = select.picture(|id, cx, rect| (pictures.paint)(id.as_str(), cx, rect)).picture_aspect(pictures.aspect);
            }
            let shown = select.show(ui);
            self.write(ui, line, &shown, |v| Some(FieldValue::Text(v)));
            // A committed pick of the colour option asks for the picker, also when the option was already chosen.
            self.picked_color_option = line.param.picks_color().is_some_and(|picks| shown.events.committed() == Some(&picks.option));
        });
    }

    /// A select of blend modes. The separators between the mode groups come from the entries' keys, not from the caller.
    fn blend(&mut self, ui: &mut Ui, line: &Line<'_>, modes: &[(BlendKeyEntry<String>, Label)], unlisted_label: Option<&Label>) {
        let value = self.work.text(line.key).map(str::to_owned).or_else(|| line.param.kind.default_value().and_then(text_of)).unwrap_or_default();
        let keys = blend_key_entries(modes);
        let entries: Vec<Entry<String>> =
            blend_entries(&keys, |entry| modes.iter().find(|(mode, _)| mode.key == entry.key).map_or(Label::Empty, |(_, label)| label.clone()))
                .into_iter()
                .map(|entry| {
                    let enabled = entry.value().is_none_or(|id| line.param.option_enabled(id));
                    let key = entry.value().cloned();
                    let entry = entry.enabled(enabled);
                    if let Some(key) = key { entry.key(key) } else { entry }
                })
                .collect();
        line.show(ui, |ui| {
            let mut select =
                Select::new(line.name.clone(), line.bind(value.clone(), None), &entries).enter_submits(line.param.option().choice_submits_on_enter());
            if let Some(label) = unlisted_label {
                select = select.unlisted_label(label.clone());
            }
            if let Some(key) = &line.automation_key {
                select = select.automation_key(key.clone());
            }
            let shown = select.show(ui);
            self.write(ui, line, &shown, |v| Some(FieldValue::Text(v)));
        });
    }

    /// A pattern row: the stored id when the rows have it as a pattern, else the first pattern is shown. A pick writes
    /// the pattern's id; the group headers of the list take no pick.
    fn pattern(&mut self, ui: &mut Ui, line: &Line<'_>) {
        let none = PresetSource::new((), PresetFns::new(|_, _| Vec::new()));
        let source = self.patterns.unwrap_or(&none);
        let rows = source.rows(ui.ctx(), &Env::of(ui));
        let mut patterns = rows.iter().filter(|row| matches!(row.kind, PresetKind::Item)).map(|row| &row.key);
        let stored = self.work.text(line.key);
        let first = patterns.clone().next();
        let current = patterns.find(|key| Some(key.as_str()) == stored).or(first).cloned();
        // With no pattern to offer the row is disabled and writes nothing.
        let enabled = line.enabled && current.is_some();
        let line = Line {
            enabled,
            access: line.access.filter(|_| enabled),
            name: line.name.clone(),
            automation_key: line.automation_key.clone(),
            helped: Cell::new(false),
            refused: line.refused.clone(),
            ..*line
        };
        line.show(ui, |ui| {
            let picked = PresetPicker::pattern(line.name.clone(), Bind::given(current.clone()), source, Bind::kept()).show(ui).picked;
            if let Some(id) = picked.filter(|id| rows.iter().any(|row| matches!(row.kind, PresetKind::Item) && row.key == *id)) {
                self.work.set(line.key, FieldValue::Text(id));
            }
        });
    }

    /// A files row: a `FileListPicker` over the row's keys. A change of folder, or Folder mode turned on with a folder
    /// set, drops the old listing and files a request for the new one in the same edit, so the rows keep no memo of it.
    fn files(&mut self, ui: &mut Ui, line: &Line<'_>, folder_mode: bool, request: &PickRequest, open_files: &[PathBuf]) {
        let param = line.param;
        let (folder_key, use_key, listed_key) = (param.folder_key(), param.use_folder_key(), param.folder_files_key());
        let files = paths_at(&self.work, line.key);
        let folder = self.work.text(&folder_key).map(PathBuf::from);
        let use_folder = folder_mode && self.work.bool(&use_key).unwrap_or(false);
        let listed = paths_at(&self.work, &listed_key);
        let before_work = self.work.clone();
        let mut list = FileList {
            mode: if use_folder { FileListMode::Folder } else { FileListMode::Files },
            files: files.clone(),
            folder: folder.clone(),
            selected: self.memo.selected.get(line.key).filter(|path| files.contains(path)).cloned(),
        };
        line.show(ui, |ui| {
            let shown = FileListPicker::new(line.name.clone(), Bind::bound(&mut list))
                .folder_mode(folder_mode)
                .open_files(open_files)
                .folder_files(&listed)
                .request(request.clone())
                .show(ui);
            if !shown.changed {
                return;
            }
            if list.files != files {
                self.work.set(line.key, path_list(&list.files));
            }
            let now_folder = list.mode == FileListMode::Folder;
            if now_folder != use_folder {
                self.work.set(use_key.as_str(), FieldValue::Bool(now_folder));
            }
            if list.folder != folder
                && let Some(path) = &list.folder
            {
                self.work.set(folder_key.as_str(), FieldValue::Text(path.to_string_lossy().into_owned()));
            }
            if (list.folder != folder || now_folder != use_folder) && !listed.is_empty() {
                self.work.remove(&listed_key);
            }
            if let Some(request) = param.listing_after(&before_work, &self.work) {
                self.listing = Some(request);
            }
        });
        match list.selected {
            Some(path) => self.memo.selected.insert(line.key.to_owned(), path),
            None => self.memo.selected.remove(line.key),
        };
    }

    /// A radio row is its own section: the title shows the row's name once, and the group it names follows. A row with
    /// [`options_in_row`](Param::options_in_row) has no title and stands its options side by side; where the form's
    /// captions share a column ([`CaptionColumn`]), its caption stands in that column as every caption does. In a form
    /// whose rows share a label column, the options start in the control column ([`Line::show_uncaptioned`]). A row
    /// with [`options_after_caption`](Param::options_after_caption) is a field: its caption, then its options side by
    /// side. A row with [`options_under_caption`](Param::options_under_caption) keeps its title, with no caption colon,
    /// and stands its options side by side under it.
    fn radio_options(&mut self, ui: &mut Ui, line: &Line<'_>, options: &[(String, Label)], details: &[Label]) {
        let env = Env::of(ui);
        let (scheme, shared) = (env.view().get::<LabelScheme>(), env.view().get::<CaptionColumn>().shared());
        let inline = scheme == LabelScheme::Inline && self.radios == RadioLayout::Line;
        if line.param.option().options_after_caption() {
            line.show(ui, |ui| self.radio_group(ui, line, options, details, true));
            return;
        }
        if line.param.option().options_in_row() {
            if shared && !line.bare && !line.compact {
                line.show(ui, |ui| self.radio_group(ui, line, options, details, true));
            } else {
                line.show_uncaptioned(ui, |ui| self.radio_group(ui, line, options, details, true));
            }
            return;
        }
        // The title over options that stand in a row under it reads as a group's title, as a framed group's does: it
        // takes no caption colon (`HeadCaptionColon`).
        if line.param.option().options_under_caption() && !plain(&line.name).as_str().is_empty() {
            let mut section = Section::fixed(plain(&line.name)).strength(heading(ui, HeaderStrength::Caption)).id_salt(line.key);
            if let Some((letter, at)) = line.access {
                section = section.title_access_key(letter, at);
            }
            section.show(ui, |ui, _| {
                line.show_uncaptioned(ui, |ui| self.radio_group(ui, line, options, details, true));
            });
            return;
        }
        // A row with no name has no title to show: a title row would stand empty over its options.
        if line.param.option().stacked_options() || plain(&line.name).as_str().is_empty() {
            line.show_uncaptioned(ui, |ui| self.radio_group(ui, line, options, details, false));
            return;
        }
        // A document dialog sets the caption and its options on one line, as production's do; the caption is left out
        // under a heading of the same name.
        if inline {
            let caption = self.heading.as_deref() != Some(plain(&line.name).as_str());
            Row::new().wrap(true).show(ui, |ui, _| {
                if caption {
                    let caption = captioned(ui, line, head_caption(ui, &line.name));
                    match line.param.tooltip_text() {
                        Some(tip) => caption.tooltip(tip.without_stop(line.enabled)).show(ui),
                        None => caption.show(ui),
                    };
                }
                self.radio_group(ui, line, options, details, true);
            });
            return;
        }
        let mut section = Section::fixed(head_caption(ui, &line.name)).strength(heading(ui, HeaderStrength::Caption)).id_salt(line.key);
        if let Some((letter, at)) = line.access {
            section = section.title_access_key(letter, at);
        }
        section.show(ui, |ui, _| {
            line.show_uncaptioned(ui, |ui| self.radio_group(ui, line, options, details, false));
        });
    }

    /// The radio group of `line`, its options in a column, or side by side (wrapping when the room is short) when
    /// `in_row`. An option shows its description beside it ([`Param::option_description`]) and, while disabled, its
    /// reason as its tooltip ([`Param::disabled_option`]).
    fn radio_group(&mut self, ui: &mut Ui, line: &Line<'_>, options: &[(String, Label)], details: &[Label], in_row: bool) {
        let default = line.param.kind.default_value().and_then(text_of);
        let value = self.work.text(line.key).map(str::to_owned).or_else(|| default.clone()).unwrap_or_default();
        let mut group = RadioGroup::new(line.name.clone(), line.bind(value, default)).enabled(line.enabled);
        if let Some(key) = &line.automation_key {
            group = group.automation_key(key.clone());
        }
        if let Some(tip) = line.param.tooltip_text() {
            group = group.tooltip(tip.clone());
        }
        let nested = line.nested;
        let scroll_after = line.param.option().options_scroll_after();
        let option_prefix = if line.param.option().options_keyed_by_dialog() { self.prefix.clone() } else { line.automation_key.clone() };
        // Options whose rows stand beside them (production's Audio Gain amounts) share one column for those rows: each such
        // option's radio is at least as wide as the widest of them, measured last pass.
        let column_id = crate::runtime::memory::unique(("form beside column", self.prefix.as_deref(), line.key));
        let widest = crate::runtime::memory::with_session(ui.ctx(), column_id, |widest: &mut f32| *widest);
        let measured = Cell::new(0.0_f32);
        let group = group.show(ui, |ui, cx| {
            let mut radios = |ui: &mut Ui| {
                for (at, (id, label)) in options.iter().enumerate() {
                    // Rows of the option that stand beside it (`under_option` with `beside_previous`) follow its label on
                    // its line, as in a row of options.
                    let beside = !in_row && nested.iter().any(|param| param.nested_under() == Some(id.as_str()) && param.option().beside());
                    let mut option = |ui: &mut Ui| {
                        let mut radio = Radio::new(id.clone()).enabled(line.param.option_enabled(id) && line.enabled);
                        if let Some(key) = &option_prefix {
                            radio = radio.automation_key(crate::runtime::access::part_key(key, id));
                        }
                        // The options of a dimmed row cover the group, so each shows the row's tooltip in its place.
                        let row_tip = line.param.tooltip_text().filter(|_| !line.enabled);
                        if let Some(reason) = line.param.disabled_reason(id) {
                            radio = radio.tooltip(TooltipSpec::new(reason.clone()).disabled_text(reason.clone()));
                        } else if let Some(tip) = row_tip {
                            radio = radio.tooltip(tip.without_stop(false));
                        }
                        if let Some(detail) = details.get(at) {
                            radio = radio.detail(detail.clone());
                        }
                        match line.param.option_description_text(id) {
                            Some(text) => {
                                let side = SideLabel::new().layout(FieldLayout::After).detail(text.clone());
                                cx.labelled(ui, id.as_str(), label.clone(), side, radio);
                            }
                            None if beside => {
                                let least = LeastWidth::Points(widest.ceil().clamp(0.0, f32::from(u16::MAX)) as u16);
                                let mut radio = Some(radio.label(label.clone()));
                                Stack::new().least_width(least).show(ui, |ui, _| {
                                    if let Some(radio) = radio.take() {
                                        let left = ui.min_rect().left();
                                        let shown = radio.show(ui);
                                        // The radio's whole run, its label included: the content it took in the stack.
                                        let right = ui.min_rect().right().max(Outcome::response(&shown).rect.right());
                                        measured.set(measured.get().max(right - left));
                                    }
                                });
                            }
                            None => {
                                radio.label(label.clone()).show(ui);
                            }
                        }
                        self.under(ui, nested, id, in_row || beside);
                    };
                    if beside {
                        Row::new().id_salt(("beside", id.as_str())).gap(Gap::Item).show(ui, |ui, _| option(ui));
                    } else {
                        option(ui);
                    }
                }
            };
            // Options side by side are neighbouring controls: each radio stands apart from the label before it.
            if in_row {
                Row::new().wrap(true).gap(Gap::Item).show(ui, |ui, _| radios(ui));
            } else if let Some(rows) = scroll_after {
                // A long list scrolls in a view that many options high, so the dialog keeps its size.
                let tokens = &Env::of(ui).tokens;
                let height = rows as f32 * (tokens.size.control.md + tokens.space.gap.row);
                Stack::new().room_height(height).show(ui, |ui, _| {
                    Stack::new().scroll(Scroll::vertical()).show(ui, |ui, _| radios(ui));
                });
            } else {
                Stack::new().show(ui, |ui, _| radios(ui));
            }
        });
        let measured = measured.get();
        if !ui.is_sizing_pass() && measured > 0.0 && (measured - widest).abs() > 0.5 {
            crate::runtime::memory::with_session(ui.ctx(), column_id, |widest: &mut f32| *widest = measured);
            ui.ctx().request_repaint();
        }
        self.write(ui, line, &group.output, |v| Some(FieldValue::Text(v)));
    }

    /// The rows of `nested` that stand under the option `id`: right after it in a row of options (`in_row`), each its
    /// control alone; otherwise one indent step in under it, each at its content's width.
    fn under(&mut self, ui: &mut Ui, nested: &[Param], id: &str, in_row: bool) {
        let own: Vec<&Param> = nested.iter().filter(|param| param.nested_under() == Some(id)).collect();
        if own.is_empty() {
            return;
        }
        if in_row {
            for param in own {
                self.line(ui, param, true, &[], true);
            }
            return;
        }
        // Each stands on a line of its own.
        let follows = std::mem::replace(&mut self.follows, false);
        Stack::new().id_salt(("under", id)).indent(1).show(ui, |ui, _| {
            for param in &own {
                self.line(ui, param, true, &[], false);
            }
        });
        self.follows = follows;
    }

    /// An angle row: the dial and the field over `range` at `decimals` digits. The field clamps a typed angle into
    /// the range and raises the range alert.
    fn angle(&mut self, ui: &mut Ui, line: &Line<'_>, default: f64, range: std::ops::RangeInclusive<f64>, decimals: u32) {
        let value = self.work.number(line.key).unwrap_or(default);
        let field_name = Label::from(self.words.angle_field.fill(&[("name", line.name.as_str())]));
        let default = Some(default);
        line.show(ui, |ui| {
            beside(ui, |ui| {
                let dial = AngleDial::new(line.bind(value, default)).label(line.name.clone()).range(range.clone()).id_salt("dial").show(ui);
                let field = bound_field(
                    self.units,
                    field_name.clone(),
                    line.bind(Some(value), default.map(Some)),
                    decimals,
                    Some(UnitKind::Degrees),
                    None,
                    Written::Trimmed,
                )
                .range(range.clone())
                .commit_decimals(decimals as usize)
                .id_salt("field");
                let shown = number_after_undo(ui, field).show(ui);
                self.alert(shown.out_of_range);
                self.unparsed |= shown.edit.unparsed;
                let mut edits = [(shown.edit.response.id, shown.edit.events, shown.empty_draft), (dial.response.id, dial.events.map(Some), false)];
                // The angle of the dial replaces one that the field gives in the same pass, in the values and in the events.
                // A canceled drag gives no new angle, so the field's edit follows it.
                if matches!(edits[1].1.last(), Some(EditEvent::Cancel { .. })) {
                    edits.swap(0, 1);
                }
                for (control, events, empty) in &edits {
                    self.take_number(ui, line, *control, (events, *empty), FieldValue::Number);
                }
            });
        });
    }

    /// A colour row: a swatch that asks the host's picker (mixed while the row has no colour), and the eyedropper
    /// toggle when the row has one. The swatch draws the host's drawn color ([`ParamRows::drawn_colors`]) when it gives
    /// one.
    fn color(&mut self, ui: &mut Ui, line: &Line<'_>) {
        let alpha = match line.param.kind {
            ParamKind::Color { alpha, .. } => alpha,
            _ => None,
        };
        let color = match alpha {
            Some(_) => self.work.rgba(line.key),
            None => self.work.color(line.key).map(|[r, g, b]| [r, g, b, 1.0]),
        };
        let option = line.param.option();
        if option.eyedropper() && self.memo.declared.insert(line.key.to_owned(), option.armed()) != Some(option.armed()) {
            if option.armed() {
                self.memo.armed = Some(line.key.to_owned());
            } else if self.memo.armed.as_deref() == Some(line.key) {
                self.memo.armed = None;
            }
        }
        let armed = self.memo.armed.as_deref() == Some(line.key);
        let previewed = self.previews.iter().find(|(key, _)| key == line.key).map(|(_, color)| *color);
        // A previewed color shows at the row's opacity: the picker sets the color, and the opacity field sets the alpha.
        let opacity = color.map_or(alpha.unwrap_or(1.0), |[_, _, _, a]| a);
        let shown = match previewed {
            Some(color) if alpha.is_some() => Mixed::Same(Srgba { a: opacity, ..color }),
            Some(color) => Mixed::Same(color),
            None => color.map_or(Mixed::Mixed, |rgba| Mixed::Same(Srgba::from_array(rgba))),
        };
        line.show(ui, |ui| {
            Row::new().show(ui, |ui, cx| {
                let mut swatch = Swatch::new(line.name.clone(), shown).picker(line.key).id_salt("choose");
                if let (Some(drawn), Mixed::Same(color)) = (self.drawn, shown) {
                    swatch = swatch.drawn(Srgba { a: color.a, ..drawn(color) });
                }
                if let Some(key) = &line.automation_key {
                    swatch = swatch.automation_key(key.clone());
                }
                let swatch = swatch.show(ui);
                if let Some(request) = swatch.pick_color {
                    self.color = Some(request);
                }
                if alpha.is_some() {
                    let name = Label::from(self.words.opacity.fill(&[("name", line.name.as_str())]));
                    let percent = color.map(|[_, _, _, a]| (f64::from(a) * 100.0).round());
                    let field = number_field(self.units, name, percent, WHOLE, Some(UnitKind::Percent))
                        .range(PERCENT)
                        .enabled(color.is_some())
                        .id_salt("opacity");
                    let shown = number_after_undo(ui, field).show(ui);
                    self.alert(shown.out_of_range);
                    // The field shows whole percent, so a canceled edit puts back the alpha itself.
                    if let Some([r, g, b, mut a]) = color {
                        let edited = cx.memory::<EditedPart<f32>>();
                        edited.take_in(&a, newer_or_start);
                        let set = |a: &mut f32, percent: f64| *a = (percent / 100.0) as f32;
                        let edits = edited.lift(&shown.edit.events, shown.empty_draft, &mut a, |a| a, set);
                        let edits = edits.map(|a| FieldValue::Rgba([r, g, b, a]));
                        self.take(ui, line, shown.edit.response.id, &edits);
                    }
                }
                if option.eyedropper() {
                    let toggle = ToggleButton::new(self.words.eyedropper.clone(), Bind::given(armed))
                        .icon(IconId::new("eyedropper"))
                        .icon_only()
                        .id_salt("eyedropper")
                        .show(ui);
                    if let Some(on) = toggle.value().cloned() {
                        if on {
                            self.memo.armed = Some(line.key.to_owned());
                            self.eyedropper = Some(EyedropperRequest::new(line.key));
                        } else if self.memo.armed.as_deref() == Some(line.key) {
                            self.memo.armed = None;
                        }
                    }
                    self.sampling |= self.memo.armed.as_deref() == Some(line.key);
                }
            });
        });
    }

    fn grid(&mut self, ui: &mut Ui, line: &Line<'_>, count: usize) {
        let side = ParamKind::grid_side(count);
        let cells = match self.work.grid(line.key) {
            Some(cells) if cells.len() == count => cells.to_vec(),
            _ => vec![0; count],
        };
        let mut next = cells.clone();
        line.show(ui, |ui| {
            Stack::new().show(ui, |ui, _| {
                for row in 0..count.div_ceil(side) {
                    Row::new().id_salt(row).show(ui, |ui, _| {
                        for column in 0..side.min(count - row * side) {
                            let at = row * side + column;
                            let name = self.words.grid_cell.fill(&[
                                ("name", line.name.as_str()),
                                ("row", (row + 1).to_string().as_str()),
                                ("column", (column + 1).to_string().as_str()),
                            ]);
                            let cell = number_field(self.units, Label::from(name), Some(cells[at] as f64), WHOLE, None).id_salt(at);
                            let shown = number_after_undo(ui, cell).show(ui);
                            self.unparsed |= shown.edit.unparsed;
                            // Each cell edits the grid that the cell before it leaves. The field shows an `f64`, which cannot
                            // hold every `i64`, so a canceled edit puts back the cell itself.
                            let edit = (&shown.edit.events, shown.empty_draft);
                            self.take_number(ui, line, shown.edit.response.id, edit, |v: f64| {
                                let mut grid = next.clone();
                                grid[at] = v.round() as i64;
                                FieldValue::Grid(grid)
                            });
                            if !shown.edit.events.is_empty() {
                                next = self.work.grid(line.key).filter(|grid| grid.len() == count).map_or_else(|| cells.clone(), <[i64]>::to_vec);
                            }
                        }
                    });
                }
            });
        });
    }

    fn point(&mut self, ui: &mut Ui, line: &Line<'_>, default: [f64; 2]) {
        let point = self.work.point(line.key).unwrap_or(default);
        let names = [
            Label::from(self.words.point_x.fill(&[("name", line.name.as_str())])),
            Label::from(self.words.point_y.fill(&[("name", line.name.as_str())])),
        ];
        line.show(ui, |ui| {
            beside(ui, |ui| {
                let shown = [Mixed::Same(point[0]), Mixed::Same(point[1])];
                let picker = PointPicker::new(Bind::given(shown), PERCENT, PERCENT).label(line.name.clone()).id_salt("point").show(ui);
                let edits = picker.events.clone().filter_map_or_cancel(|at| match at {
                    [Mixed::Same(x), Mixed::Same(y)] => Some(FieldValue::Point([x, y])),
                    _ => None,
                });
                self.take(ui, line, picker.response.id, &edits);
                let picked = self.work.point(line.key).unwrap_or(point);
                for (axis, name) in names.iter().enumerate() {
                    let field = number_field(self.units, name.clone(), Some(point[axis]), 1, Some(UnitKind::Percent)).range(PERCENT).id_salt(axis);
                    let shown = number_after_undo(ui, field).show(ui);
                    self.alert(shown.out_of_range);
                    self.unparsed |= shown.edit.unparsed;
                    // Each axis edits the point that the control before it leaves. An edit that ends in the pass of a pick
                    // leaves the picked number.
                    let now = self.work.point(line.key).unwrap_or(point);
                    let is_picked = picked[axis] != point[axis];
                    let edit = (&shown.edit.events, shown.empty_draft);
                    self.take_number(ui, line, shown.edit.response.id, edit, |v| {
                        let mut next = now;
                        if !is_picked {
                            next[axis] = v;
                        }
                        FieldValue::Point(next)
                    });
                }
            });
        });
    }

    fn channel(&mut self, ui: &mut Ui, line: &Line<'_>, names: &[String], default: usize) {
        let value = self.work.int(line.key).and_then(|i| usize::try_from(i).ok()).unwrap_or(default);
        let entries: Vec<Entry<usize>> =
            names.iter().enumerate().map(|(i, name)| Entry::new(i, Label::from(name.clone())).key(i.to_string())).collect();
        line.show(ui, |ui| {
            let mut select = Select::new(line.name.clone(), line.bind(value, None), &entries);
            if let Some(key) = &line.automation_key {
                select = select.automation_key(key.clone());
            }
            let shown = select.show(ui);
            self.write(ui, line, &shown, |v| Some(FieldValue::Int(i64::try_from(v).unwrap_or(0))));
        });
    }

    fn text(&mut self, ui: &mut Ui, line: &Line<'_>, default: &str) {
        let value = self.work.text(line.key).unwrap_or(default).to_owned();
        let browse = line.param.browse.clone();
        let across = line.param.option().full_width();
        line.show_body(ui, |ui| {
            let (control, events) = match &browse {
                Some(kind) => {
                    let mut row = PathRow::new(line.name.clone(), Bind::given(value.clone()));
                    if let Some(revision) = history_target(ui) {
                        row = row.edit_target(revision);
                    }
                    if let Some(max) = line.param.option().max_utf16_units() {
                        row = row.max_utf16_units(max);
                    }
                    if let Some(key) = &line.automation_key {
                        row = row.automation_key(key.clone());
                    }
                    if let Some(hint) = line.param.hint_text() {
                        row = row.placeholder(hint.clone());
                    }
                    // A compact row (in a shared line) takes its field's length, so the controls beside it keep the line.
                    if line.compact {
                        row = row.sizing(Sizing::Content);
                    }
                    if !line.param.browse_takes_input() {
                        row = row.browse_reason(Env::of(ui).words::<ParamWords>().browse_unavailable.clone());
                    }
                    let shown = row.show(ui);
                    if shown.browse {
                        self.path = Some(PathRequest::new(line.key, kind.clone()));
                    }
                    (shown.response.id, shown.edit)
                }
                None => {
                    let mut field = TextField::new(line.name.clone(), line.bind(value.clone(), Some(default.to_owned()))).id_salt("text");
                    if let Some(key) = &line.automation_key {
                        field = field.automation_key(key.clone());
                    }
                    let options = line.param.option();
                    if let Some(lines) = options.lines() {
                        field = field.lines(lines).open_at_start();
                    }
                    if let Some(max) = options.max_chars() {
                        field = field.limit(Some(max));
                    }
                    if let Some(max) = options.max_utf16_units() {
                        field = field.max_utf16_units(max);
                    }
                    if options.mono() {
                        field = field.mono();
                    }
                    if options.select_on_focus() {
                        field = field.select_on_focus();
                    }
                    if let Some(chars) = options.field_chars() {
                        field = field.width_chars(chars);
                    }
                    if let Some(hint) = line.param.hint_text() {
                        field = field.placeholder(hint.clone());
                    }
                    if across {
                        field = field.sizing(Sizing::FillWidth);
                    }
                    let shown = text_after_undo(ui, field).show(ui);
                    (shown.response.id, shown.events)
                }
            };
            self.take(ui, line, control, &events.map(FieldValue::Text));
        });
    }

    /// A number a check box switches on; switched off, the key leaves the values and the number is kept for the
    /// next time the box is checked.
    fn optional(&mut self, ui: &mut Ui, line: &Line<'_>, range: RangeInclusive<f64>, initial: f64, decimals: u32) {
        let stored = self.work.number(line.key);
        let last = stored.or_else(|| self.memo.last.get(line.key).copied()).unwrap_or(initial);
        line.show(ui, |ui| {
            beside(ui, |ui| {
                let check = Checkbox::new(Bind::given(stored.is_some())).label(self.words.custom.clone()).id_salt("custom").show(ui);
                match check.value().cloned() {
                    Some(true) => self.work.set(line.key, FieldValue::Number(last)),
                    Some(false) => {
                        self.memo.last.insert(line.key.to_owned(), last);
                        self.work.remove(line.key);
                    }
                    None => {}
                }
                let field =
                    line.scalar_field(self.units, Bind::given(Some(last)), decimals, None, written(ui, self.shaded, None, line)).range(range.clone());
                let field = field.id_salt("field").enabled(self.work.number(line.key).is_some());
                let shown = number_after_undo(ui, field).show(ui);
                self.alert(shown.out_of_range);
                self.unparsed |= shown.edit.unparsed;
                if self.work.number(line.key).is_some() {
                    self.take_number(ui, line, shown.edit.response.id, (&shown.edit.events, shown.empty_draft), FieldValue::Number);
                } else {
                    // The edit can end after the check box removed the key, or in the same pass. The key stays removed, and
                    // the host gets the end of the edit as a cancel.
                    if let Some(v) = shown.edit.events.landed_number() {
                        self.memo.last.insert(line.key.to_owned(), *v);
                    }
                    self.note(&shown.edit.events, |_| None);
                }
            });
        });
    }

    fn custom(&mut self, ui: &mut Ui, line: &Line<'_>) {
        let ParamKind::Custom(row) = &line.param.kind else { return };
        let mut context = CustomContext::new(line.name.clone(), self.canvas, self.ended_prev, self.prefix.clone(), self.drawn.cloned());
        let before = self.work.clone();
        // In a document dialog a group under a heading of the same name shows no caption of its own, as a radio row's.
        let inline = Env::of(ui).view().get::<LabelScheme>() == LabelScheme::Inline;
        let headed = inline && self.heading.as_deref() == Some(plain(&line.name).as_str());
        let line = &Line {
            bare: line.bare || headed,
            name: line.name.clone(),
            automation_key: line.automation_key.clone(),
            helped: Cell::new(false),
            refused: line.refused.clone(),
            ..*line
        };
        line.show_body(ui, |ui| {
            let _ = row.draw(ui, &mut self.work, &mut context);
        });
        self.unparsed |= context.is_unparsed();
        for step in context.take_gestures() {
            self.events.push(lifted_edit(step, &before, &self.work, &line.name));
        }
        if let Some(request) = context.take_request() {
            self.color = Some(request);
        }
        if let Some(request) = context.take_eyedropper() {
            self.memo.armed = Some(request.key.clone());
            self.eyedropper = Some(request);
        }
        if let Some(action) = context.take_action() {
            self.action = Some(action);
        }
        self.sampling |= context.is_sampling();
        self.actions.extend(context.take_actions());
    }

    /// Read-only text beside the row's label, or across the form for a full-width row, inset like a field's text, with
    /// the row's action button after it ([`Param::action`]).
    fn read_only_text(&mut self, ui: &mut Ui, line: &Line<'_>, text: &Label) {
        let env = Env::of(ui);
        let shown = env.view().resolve(text);
        // A note is a read-only text no caption names: muted and in the caption role, from the row's start across the
        // form.
        // A content line (`Param::content_line`) is the dialog's own text: body text from the row's start.
        let uncaptioned = line.name.as_str().is_empty();
        let content = uncaptioned && line.param.option().is_content_line();
        let note = env.get::<FormLook>() == FormLook::Plain && uncaptioned && !content;
        let action = line.param.row_action();
        // The button is keyed as the dialog's own action buttons are: the action id under the rows' prefix.
        let action_key = action.and_then(|(id, _)| self.prefix.as_deref().map(|prefix| crate::runtime::access::part_key(prefix, id)));
        let mut pressed = false;
        let text = || {
            let text = SelectableText::new(line.name.clone(), shown.as_str()).multiline();
            let text = if note {
                text.shade(Shade::Muted).role(TypeRole::Caption)
            } else if content {
                text
            } else {
                text.field_inset()
            };
            match &line.automation_key {
                Some(key) => text.automation_key(key.clone()),
                None => text,
            }
        };
        let body = |ui: &mut Ui| match action {
            Some((id, label)) => beside(ui, |ui| {
                text().show(ui);
                let button = Button::new(label.clone()).id_salt(id.as_str());
                let button = match &action_key {
                    Some(key) => button.automation_key(key.clone()),
                    None => button,
                };
                pressed |= clicked(&button.show(ui));
            }),
            None => {
                text().show(ui);
            }
        };
        // A note and a content line that leads its line both stand across the form from the row's start, not in the
        // control column; a content line beside others on a line (a pair's words) stays its text alone.
        if note || (content && !line.bare && !line.compact) {
            line.show_across(ui, body);
        } else {
            line.show_body(ui, body);
        }
        if let Some((id, _)) = action.filter(|_| pressed) {
            self.actions.push(id.clone());
            self.action = Some(id.clone());
        }
    }
}

/// The strength of a form heading that takes `standard` under [`FormLook::Standard`]: plain label text under
/// [`FormLook::Plain`].
fn heading(ui: &Ui, standard: HeaderStrength) -> HeaderStrength {
    if Env::of(ui).get::<FormLook>() == FormLook::Plain { HeaderStrength::Subheading } else { standard }
}

/// A custom row's control event as an edit of the whole values: they stood at `before` until the row drew and at
/// `after` since.
fn lifted_edit(step: Lifted, before: &DialogFields, after: &DialogFields, label: &Label) -> EditEvent<DialogFields> {
    let was = Mixed::Same(before.clone());
    match (step.id, step.phase) {
        (Some(id), Some(GesturePhase::Begin)) => EditEvent::begin(id, was, label.as_str().into(), None),
        (Some(id), Some(GesturePhase::Update)) => EditEvent::update(id, after.clone()),
        (Some(id), Some(GesturePhase::Commit)) => EditEvent::commit(id, was, after.clone()),
        (Some(id), Some(GesturePhase::Cancel)) => EditEvent::cancel(id, step.reason.unwrap_or(CancelReason::Dismissed), Some(was)),
        _ => EditEvent::set(was, after.clone(), label.as_str().into(), None),
    }
}

/// The values around an edit of the row `key`. Two are equal when the row's own value is.
#[derive(Clone)]
struct RowValues {
    key: String,
    fields: DialogFields,
}

impl PartialEq for RowValues {
    fn eq(&self, other: &Self) -> bool {
        slot(&self.fields, &self.key) == slot(&other.fields, &self.key)
    }
}

impl RowValues {
    /// The values `now` with what a cancel puts back in the row: see [`newer_or_start`]. Of a point, a grid or a color
    /// with opacity, each number comes back on its own.
    fn merged(start: &Self, left: &Self, now: &Self) -> Self {
        let held = |values: &Self| slot(&values.fields, &values.key);
        let (start, left, was) = (held(start), held(left), held(now));
        let own = match (&start.0, &left.0, &was.0) {
            (Some(start), Some(left), Some(now)) => (Some(merged_value(start, left, now)), false),
            _ => newer_or_start(&start, &left, &was),
        };
        let mut next = now.clone();
        put_slot(&mut next.fields, &now.key, &own);
        next
    }
}

/// [`newer_or_start`] for the value of a row, number by number where the row's controls edit its numbers one by one.
fn merged_value(start: &FieldValue, left: &FieldValue, now: &FieldValue) -> FieldValue {
    match (start, left, now) {
        (FieldValue::Point(start), FieldValue::Point(left), FieldValue::Point(now)) => {
            FieldValue::Point([0, 1].map(|at| newer_or_start(&start[at], &left[at], &now[at])))
        }
        (FieldValue::Rgba(start), FieldValue::Rgba(left), FieldValue::Rgba(now)) => {
            FieldValue::Rgba([0, 1, 2, 3].map(|at| newer_or_start(&start[at], &left[at], &now[at])))
        }
        (FieldValue::Grid(start), FieldValue::Grid(left), FieldValue::Grid(now)) if start.len() == now.len() && left.len() == now.len() => {
            FieldValue::Grid(start.iter().zip(left).zip(now).map(|((start, left), now)| newer_or_start(start, left, now)).collect())
        }
        _ => newer_or_start(start, left, now),
    }
}

/// What `fields` holds under `key`.
fn slot(fields: &DialogFields, key: &str) -> Slot {
    (fields.get(key).cloned(), fields.is_mixed(key))
}

/// Writes `held` to `key` in `fields`: a value, the mixed mark or no value.
fn put_slot(fields: &mut DialogFields, key: &str, held: &Slot) {
    match held {
        (Some(value), _) => fields.set(key, value.clone()),
        (None, true) => fields.set_mixed(key),
        (None, false) => {
            fields.remove(key);
        }
    }
}

/// The keys whose values or mixed marks differ between `before` and `after`.
fn changed_keys(before: &DialogFields, after: &DialogFields) -> Vec<String> {
    let values = before.iter().chain(after.iter()).map(|(key, _)| key);
    let keys = values.chain(before.mixed_keys()).chain(after.mixed_keys());
    keys.filter(|key| before.get(key) != after.get(key) || before.is_mixed(key) != after.is_mixed(key)).map(str::to_owned).collect()
}

/// The kept typed unit of a row as it stood before the row.
struct HeldUnit {
    key: String,
    value: Option<FieldValue>,
    mixed: bool,
}

/// The gesture of a number field that `events` leave without a number: `empty` is true while the field's text is deleted.
fn emptied_gesture<T>(events: &EditEvents<Option<T>>, empty: bool) -> Option<GestureId> {
    match events.last() {
        Some(EditEvent::Update { id, value, .. }) if empty || value.is_none() => Some(*id),
        _ => None,
    }
}

/// Returns the number from before the edit when the event provides one.
fn number_before(event: &EditEvent<Option<f64>>) -> Option<f64> {
    let before = match event {
        EditEvent::Begin { before, .. } | EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => Some(before),
        EditEvent::Cancel { before, .. } => before.as_ref(),
        _ => None,
    };
    before.and_then(Mixed::same).copied().flatten()
}

/// Puts the unit back to what `held` says (its value, mixed or absent) in the values before `event`'s edit.
fn unit_before(event: &mut EditEvent<DialogFields>, held: &HeldUnit) {
    let before = match event {
        EditEvent::Begin { before, .. } | EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => Some(before),
        EditEvent::Cancel { before, .. } => before.as_mut(),
        _ => None,
    };
    if let Some(Mixed::Same(fields)) = before {
        match &held.value {
            Some(was) => fields.set(&held.key, was.clone()),
            None if held.mixed => fields.set_mixed(&held.key),
            None => {
                fields.remove(&held.key);
            }
        }
    }
}

/// The entry of choice option `id`, with its configured icon, description and disabled reason.
fn option_entry(param: &Param, id: &str, label: &Label) -> Entry<String> {
    let mut entry = Entry::new(id.to_owned(), label.clone()).key(id.to_owned()).enabled(param.option_enabled(id));
    if let Some(icon) = param.icon_of_option(id) {
        entry = entry.icon(icon.clone());
    }
    if let Some(reason) = param.disabled_reason(id) {
        entry = entry.disabled_reason(reason.clone());
    }
    if let Some(text) = param.option_description_text(id) {
        entry = entry.description(text.clone());
    }
    entry
}

/// The mode entries of a Blend row's `modes`, in menu order.
fn blend_key_entries(modes: &[(BlendKeyEntry<String>, Label)]) -> Vec<BlendKeyEntry<String>> {
    modes.iter().map(|(entry, _)| entry.clone()).collect()
}

/// The paths a files row keeps under `key`.
fn paths_at(fields: &DialogFields, key: &str) -> Vec<PathBuf> {
    let items = fields.list(key);
    items
        .iter()
        .flat_map(|items| items.iter())
        .filter_map(|item| match item {
            FieldValue::Text(text) => Some(PathBuf::from(text)),
            _ => None,
        })
        .collect()
}

/// Shows `body` as one row of controls side by side.
fn beside(ui: &mut Ui, mut body: impl FnMut(&mut Ui)) {
    Row::new().show(ui, |ui, _| body(ui));
}

/// Whether `param` is a check box row, whose name stands after its box and not in the caption column.
fn is_check(param: &Param) -> bool {
    matches!(param.kind, ParamKind::Bool { .. })
}

fn in_control_column(ui: &mut Ui, checks: Option<bool>, salt: impl std::hash::Hash + std::fmt::Debug, mut line: impl FnMut(&mut Ui)) {
    let salt = ("check line", salt);
    match checks {
        Some(true) => {
            Field::new(Label::Empty).id_salt(salt).side(SideLabel::new().kind(LabelKind::Hidden)).show(ui, |ui, _| line(ui));
        }
        Some(false) => {
            Stack::new().id_salt(salt).fill_width().show(ui, |ui, _| line(ui));
        }
        None => line(ui),
    }
}

#[derive(Clone, Copy)]
struct CheckLine {
    line: usize,
    place: usize,
    checks: bool,
}

/// A unit of a section's rows: one row, or a field and the one it pairs with ([`Param::beside_next`]).
#[derive(Clone, Copy)]
enum Unit<'a> {
    One(&'a Param),
    WithNested(&'a Param, &'a [Param]),
    Pair(&'a Param, &'a Param),
}

impl Unit<'_> {
    /// Whether the unit has a check box beside other rows, shown or hidden: the answer stays the same as rows show and
    /// hide, so the ids of its line do too.
    fn has_check(self) -> bool {
        match self {
            Self::One(row) | Self::WithNested(row, _) => is_check(row),
            Self::Pair(first, second) => is_check(first) || is_check(second),
        }
    }

    /// Whether the unit now shows check boxes alone, or `None` while it shows nothing. A check box with a row nested
    /// under it counts once that row is hidden.
    fn visible_checks(self, fields: &DialogFields) -> Option<bool> {
        match self {
            Self::One(row) => row.visible(fields).then(|| is_check(row)),
            Self::WithNested(row, nested) => row.visible(fields).then(|| is_check(row) && !nested.iter().any(|nested| nested.visible(fields))),
            Self::Pair(first, second) => match (first.visible(fields), second.visible(fields)) {
                (true, true) => Some(is_check(first) && is_check(second)),
                (true, false) => Some(is_check(first)),
                (false, true) => Some(is_check(second)),
                (false, false) => None,
            },
        }
    }
}

/// The dialog's latest Undo or Redo, as an edit target for a text-backed row: after one, the row starts a fresh text
/// session, so editor Undo cannot step through text typed before the dialog's own step. Before any, the row keeps its
/// ordinary target.
fn history_target(ui: &Ui) -> Option<u64> {
    Some(Env::of(ui).view().get::<HistoryRevision>().0).filter(|revision| *revision != 0)
}

/// `field` with the dialog's history revision as its edit target ([`history_target`]).
fn number_after_undo(ui: &Ui, field: NumberField<'static>) -> NumberField<'static> {
    match history_target(ui) {
        Some(revision) => field.edit_target(revision),
        None => field,
    }
}

/// `field` with the dialog's history revision as its edit target ([`history_target`]).
fn text_after_undo<'a>(ui: &Ui, field: TextField<'a>) -> TextField<'a> {
    match history_target(ui) {
        Some(revision) => field.edit_target(revision),
        None => field,
    }
}

/// The most decimals a range row's field moving by `step` shows when the row keeps `places` and the field's own look
/// for its `unit` shows fewer at the app's precision ("35.26°" over 35.26 where degrees show one, "12.5%" where a
/// percent shows none, "0.12345" where a number without a unit kind shows three). Only the display changes: typing,
/// keys and the wheel keep the field's own precision. A field with `typed` decimals ([`Param::typed_decimals`]) shows
/// those, so a row with more of them than places keeps the field's look, which shows a finer endpoint whole. `None`
/// leaves the field's own look.
fn row_places(ui: &Ui, places: Option<u32>, typed: Option<usize>, unit: Option<UnitKind>, step: Option<f64>) -> Option<usize> {
    let step_places = decimals_for_step(step?).min(12);
    // The field's look ([`NumberField`]): its step's decimals in full at the stepped precision, a percent's own (one
    // at most, none for a whole step), two at the hundredths precision, else the unit's; three without a unit kind.
    let shown = match (Env::of(ui).get::<NumberPrecision>(), unit) {
        (NumberPrecision::Stepped, _) => step_places,
        (_, None) => 3,
        (NumberPrecision::Measured | NumberPrecision::Hundredths, Some(UnitKind::Percent)) => 0,
        (_, Some(UnitKind::Percent)) => step_places.min(1),
        (NumberPrecision::Hundredths, _) => 2,
        (_, Some(unit)) => *unit.decimals().end(),
    };
    // Typing decimals of the row's own are the field's look at every precision.
    let shown = typed.map_or(shown, |typed| typed.min(12));
    let places = usize::try_from(places?).ok()?.min(12);
    (places > shown).then_some(places)
}

/// The decimals a range row with an [`arrow_step`](Param::arrow_step) keeps typed values at: its own `places`, else its
/// `step`'s. Rows without an arrow step use the controls' existing typing rules.
fn typed_places(option: &RowOptions, places: Option<u32>, step: Option<f64>) -> Option<usize> {
    if !option.arrow_step {
        return None;
    }
    places.and_then(|places| usize::try_from(places).ok()).or_else(|| step.map(|step| decimals_for_step(step).min(12)))
}

/// A number field named `name` that reads and writes `decimals` digits and the spellings of `unit`.
fn number_field(units: &Units, name: Label, value: Option<f64>, decimals: u32, unit: Option<UnitKind>) -> NumberField<'static> {
    bound_field(units, name, Bind::given(value), decimals, unit, None, Written::Trimmed)
}

/// How a number row writes its decimals.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Written {
    /// The fewest that show the number, up to the row's.
    Trimmed,
    /// Every one of the row's, zeros included ("0.50").
    Every,
    /// As a drag number moving by `step` (the row's decimals without one): the places the step has and up to two more
    /// where the number has them, within the row's, trailing zeros trimmed ("100", "23.98", "95.5") unless the row
    /// `keep`s the step's ("0.0" by tenths, [`Param::keep_decimals`]).
    Drag { step: Option<f64>, keep: bool },
}

/// The places past the step's that a drag number writes where its number has them.
const FINER_PLACES: usize = 2;

/// How a number row moving by `step` writes its decimals: every one on a shaded card, as a document dialog does; as a
/// drag number in an app whose fields write the decimals of their step ([`NumberPrecision::Stepped`]), which a
/// stepped field would otherwise write in full; else the fewest that show it.
fn written(ui: &Ui, shaded: bool, step: Option<f64>, line: &Line<'_>) -> Written {
    if shaded {
        Written::Every
    } else if Env::of(ui).get::<NumberPrecision>() == NumberPrecision::Stepped {
        Written::Drag { step, keep: line.param.option().keeps_decimals() }
    } else {
        Written::Trimmed
    }
}

/// [`number_field`] over `value`, read and written with `codec` when the row has one, else with the row's decimals
/// written as `written` says.
fn bound_field(
    units: &Units,
    name: Label,
    value: Bind<'static, Option<f64>>,
    decimals: u32,
    unit: Option<UnitKind>,
    codec: Option<&NumberCodec>,
    written: Written,
) -> NumberField<'static> {
    let codec = codec.cloned().unwrap_or_else(|| {
        let codec = NumberCodec::new(units.reader(unit), decimals as usize);
        match written {
            Written::Every if decimals > 0 => codec.fixed(),
            Written::Drag { step, keep } => {
                let (places, codec) = match step {
                    Some(step) => (decimals_for_step(step), codec.at_most(decimals_for_step(step) + FINER_PLACES)),
                    None => (decimals as usize, codec),
                };
                codec.at_least(if keep { places } else { 0 })
            }
            Written::Every | Written::Trimmed => codec,
        }
    });
    NumberField::new(name, value).codec(codec)
}

/// The number `value` holds, an int as a number.
pub(crate) fn number_of(value: FieldValue) -> Option<f64> {
    match value {
        FieldValue::Number(n) => Some(n),
        FieldValue::Int(i) => Some(i as f64),
        _ => None,
    }
}

/// The range that has the bounds that are set, open on the other side; `None` when neither is.
fn bounds(min: Option<f64>, max: Option<f64>) -> Option<RangeInclusive<f64>> {
    (min.is_some() || max.is_some()).then(|| min.unwrap_or(f64::NEG_INFINITY)..=max.unwrap_or(f64::INFINITY))
}

fn text_of(value: FieldValue) -> Option<String> {
    match value {
        FieldValue::Text(text) => Some(text),
        _ => None,
    }
}

/// `caption` as text that underlines the character of the row's access key while Alt is held, as a label does: the
/// character `at` where it types the letter, else the first that does. Plain where the row has no live key, Alt is up,
/// or on macOS, whose Option types characters.
fn captioned(ui: &Ui, line: &Line<'_>, caption: Label) -> Text {
    let ctx = ui.ctx();
    let Some((letter, at)) = line.access.filter(|_| crate::runtime::pointer::mods(ctx).alt && !crate::runtime::windows::os_of(ctx).is_mac()) else {
        return Text::new(caption);
    };
    let text = Env::of(ui).view().resolve(&caption).as_str().to_owned();
    let types = |c: char| c.to_uppercase().eq(letter.to_uppercase());
    let Some((start, under)) =
        at.and_then(|at| text.char_indices().nth(at)).filter(|(_, c)| types(*c)).or_else(|| text.char_indices().find(|(_, c)| types(*c)))
    else {
        return Text::new(caption);
    };
    let end = start + under.len_utf8();
    let spans = [Span::new(text[..start].to_owned()), Span::new(text[start..end].to_owned()).underline(), Span::new(text[end..].to_owned())];
    Text::styled(spans.into_iter().filter(|span| !span.text.is_empty()).collect())
}

/// The caption a row shows over its options: its plain label, with the language's caption colon after it where the app
/// asks for one (`HeadCaptionColon::Colon`).
fn head_caption(ui: &Ui, name: &Label) -> Label {
    let env = Env::of(ui);
    if env.get::<crate::contract::HeadCaptionColon>() != crate::contract::HeadCaptionColon::Colon || name.as_str().is_empty() {
        return name.clone();
    }
    let colon = crate::contract::colon_of(&env.words::<crate::runtime::words::CommonWords>());
    Label::from(format!("{}{colon}", env.view().resolve(name).as_str()))
}

/// A row's label without a trailing colon: the form puts its own beside the control.
fn plain(label: &Label) -> Label {
    match label {
        Label::Word(_) | Label::Empty => label.clone(),
        _ => {
            let text = label.as_str();
            let trimmed = text.trim_end_matches([':', '：']);
            if trimmed.len() == text.len() { label.clone() } else { Label::from(trimmed.to_owned()) }
        }
    }
}

/// A pseudo-random integer in `lo..=hi` from the sequence at `state` (SplitMix64), which advances; a seed needs no
/// better source.
fn random_in(state: &mut u64, lo: i64, hi: i64) -> i64 {
    *state = state.wrapping_add(SEED_START);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let span = (i128::from(hi) - i128::from(lo) + 1) as u128;
    (i128::from(lo) + (u128::from(z) % span) as i128) as i64
}

/// A converted step that is whole in the shown unit up to rounding error (25.4 cm is 9.999999999999998 in), rounded to
/// that whole number; a step that really is a fraction, or is below one, is `None`. Converting costs a few ulps, so a
/// relative margin of 1e-12 accepts that error while still rejecting real fractions.
fn whole_shown_step(step: f64) -> Option<f64> {
    let rounded = step.round();
    let near = step.is_finite() && (step - rounded).abs() <= 1e-12 * step.abs().max(1.0);
    (near && is_whole_step(rounded)).then_some(rounded)
}

/// A step a whole-only row may keep: a finite whole number of at least one.
fn is_whole_step(step: f64) -> bool {
    step.is_finite() && step >= 1.0 && step.fract() == 0.0
}
