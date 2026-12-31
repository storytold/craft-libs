//! `Select`: a closed field that opens a listbox of entries and feeds the picked one to its binding (15.4, 15.5).
//!
//! The field is a leaf that shows a `SelectFace`; its listbox is the component's own popup, shown from the `overlay`
//! hook on the dropdown preset. Focus stays on the field: the host hands the list keys to the listbox while it is
//! open, and Escape closes it without a change.

use super::dress::{RowDress, SelectPicture};
use super::face::{SelectFace, toggle_on_key};
use super::hover_preview;
use super::rows::{EntryRows, captioned};
use super::search;
use super::words::PickerWords;
use crate::buttons::IconButton;
use crate::contract::Accessible as _;
use crate::contract::overlay::{Popup, Trigger};
use crate::contract::{
    Access, Bind, BindMut, BodyCx, CollectionEvent, Common, Component, Cx, Edit as _, EditResponse, Entry, Focus as _, InBar, LeadOnOpen, LeadSource,
    MeasureCx, Name, Numeric, Overlay, OverlayUi, Overlays as _, PaintUi, PartsCx, Pointer as _, Politeness, PopupHandle, PopupKind, Props as _,
    Remember as _, Role, Show as _, ShowCollection as _, ShowContainer as _, Sizing, WordSetCx as _, lead_position, step_stop, step_stops,
};
use crate::display::{Divider, Shade, Text};
use crate::layout_components::Row;
use crate::list::{List, ListRow, RowEvent, ThumbAspect, ThumbTarget, TreeLeaves};
use crate::menu::Menu;
use crate::primitives::{ContentPainterCx, IconSpec};
use crate::runtime::env::Label;
use crate::runtime::focus::FocusMove;
use crate::runtime::overlay::CloseReason;
use crate::style::{ComponentStyle, Ink, StyleCx, SurfaceKind, SurfaceLook, TextLook, TypeRole};
use craft_behavior::nav::{StepResult, ValueAxes, ValueSteps};
use craft_behavior::overlay::MinWidth;
use craft_behavior::{
    CancelReason, DisplayOrder as _, GesturePhase, HitLevel, HitPriority, IconId, Metrics, NavMove, PartKey, Preview, Selection, Sense, TypeAhead,
    Value, WheelPhase, wheel_step,
};
use craft_keymap::{Chord, Key};
use craft_theme::{Flags, Stateful, States};
use egui::{Rect, Ui, Vec2};
use std::borrow::Cow;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The part that shows the face over the whole field and opens the list on a click.
const FACE: PartKey = PartKey::new("face");
/// Opens the list on Windows and Linux where `opens_on_f4` says so.
const OPEN_KEY: Chord = Chord::plain(Key::F4);

/// The style of a select: the field well and focus edge, which the face is shown over, and the text and muted inks
/// the face reads as its host.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SelectStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// No padding of its own: the face, which fills the box, carries the field's (`SelectFaceStyle::metrics`). A quiet
    /// or caption select that is not a number cell is at least `size.length.short` wide where it takes its own width, and
    /// narrows to its least face only where a row shrinks it.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The face's text: its ink, and with `SelectFaceStyle::text` its role, case, weight and size, whose factors multiply. A
    /// fitted box is at most a field's length wide, and a longer text elides.
    #[style(text)]
    pub text: TextLook,
    /// The face's placeholder text, as `text` with `SelectFaceStyle::placeholder`.
    #[style(text)]
    pub muted: TextLook,
    /// The width the box takes whatever its faces ask: the size role of [`box_width`](Select::box_width), else one
    /// number cell at the control's size (`size.length.number`) for a [`number_cell`](Select::number_cell) box.
    pub exact: Option<f32>,
}

/// How a select's closed box looks and how wide it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SelectLook {
    /// A field as wide as its widest entry, so its width stays whichever entry is picked.
    #[default]
    Field,
    /// A quiet box on the panel surface with no edge until it has focus, as wide as the entry it shows (text, chevron
    /// and padding): at least `size.length.short` where it takes its own width, at most a field length, where a longer
    /// text elides. A row that is short of room narrows it past `size.length.short` to its least face. It changes width
    /// with the pick (a workspace switcher at the end of an app bar).
    Quiet,
    /// A field filled with `surface.control`, with no edge until it has focus, as wide as its widest entry:
    /// VectorCraft 0.24's status bar selects.
    Filled,
    /// The quiet box and width, with the face's text in the caption type role (a compact workspace switcher in an
    /// app's header).
    Caption,
    /// The field's box, as wide as the entry it shows (text, chevron and padding), with no least width: a choice among
    /// a row's values that takes no more room than its value (an effect property's blend mode). It changes width with
    /// the pick.
    Fitted,
    /// A label: the face's text in the caption type role with the select's [`mark`](Select::mark) after it in place
    /// of the chevron, on no box, as wide as the entry it shows. No edge shows while it is open or focused; keyboard
    /// focus shows the one focus ring. An app header's workspace switcher that reads as the workspace's name. Without a
    /// mark the chevron follows the text: a row's choice read as its short value (an effect row's blend mode).
    Mark,
}

impl SelectLook {
    /// Whether the box is as wide as the entry it shows rather than its widest one.
    fn fits_pick(self) -> bool {
        match self {
            SelectLook::Field | SelectLook::Filled => false,
            SelectLook::Quiet | SelectLook::Caption | SelectLook::Fitted | SelectLook::Mark => true,
        }
    }

    /// The type role of the face's text.
    fn role(self) -> TypeRole {
        match self {
            SelectLook::Field | SelectLook::Quiet | SelectLook::Filled | SelectLook::Fitted => TypeRole::Body,
            SelectLook::Caption | SelectLook::Mark => TypeRole::Caption,
        }
    }
}

/// The icon of the button in the popup header that opens the header menu.
const HEADER_MENU_ICON: &str = "more";

/// The options a searchable select keeps whatever the query: a destination of its own beside the searched ones (Save
/// as PDF among the printers).
struct SearchKept<'a, T>(Box<dyn Fn(&T) -> bool + 'a>);

impl<'a, T> SearchKept<'a, T> {
    /// Keeps the options `kept` answers true for.
    fn new(kept: impl Fn(&T) -> bool + 'a) -> Self {
        SearchKept(Box::new(kept))
    }
}

/// The accessible name of a select that names itself after the value its face shows: a filter's "{type} filter type".
struct NamedBy<'a, T>(Box<dyn Fn(&T) -> Label + 'a>);

impl<'a, T> NamedBy<'a, T> {
    /// Names the select `named` gives for the value its face shows.
    fn new(named: impl Fn(&T) -> Label + 'a) -> Self {
        NamedBy(Box::new(named))
    }
}

/// The tooltip text a select describes itself with for the value its face shows, or none: a filter's tooltip for one type.
struct DescribedBy<'a, T>(Box<Describe<'a, T>>);

/// The closure behind [`DescribedBy`].
type Describe<'a, T> = dyn Fn(&T) -> Option<Label> + 'a;

impl<'a, T> DescribedBy<'a, T> {
    /// Describes the select with the text `described` gives for the value its face shows.
    fn new(described: impl Fn(&T) -> Option<Label> + 'a) -> Self {
        DescribedBy(Box::new(described))
    }
}

/// The rows of the menu a select's popup header opens: the host's menu body.
struct HeaderMenu<'a>(Box<HeaderRows<'a>>);

type HeaderRows<'a> = dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a;

impl<'a> HeaderMenu<'a> {
    fn new(rows: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        HeaderMenu(Box::new(rows))
    }
}

/// The rows an open list shows under its entries: the host's controls, which report whether one of them ran this pass.
struct ListActions<'a>(Box<ListActionRows<'a>>);

type ListActionRows<'a> = dyn FnMut(&mut Ui, &mut BodyCx<'_>) -> bool + 'a;

impl<'a> ListActions<'a> {
    fn new(rows: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> bool + 'a) -> Self {
        ListActions(Box::new(rows))
    }
}

/// A field that shows the picked entry and opens a listbox of all of them. A press, Enter, Space or Alt+Down opens the
/// listbox with the picked entry active, and typing opens it on the first entry the typed letters begin. The open list
/// is one gesture: each entry the keys (Up, Down, Page keys, Home, End, type-ahead) make active is proposed as the
/// value, Enter or a click picks, and Escape, Alt+Up or a press outside close it and put the value back. Closed, the
/// arrow keys, Home and End step the pick through the stepped entries ([`Entry::stepped`]), and so does the wheel over
/// the field, open or closed, one entry a notch; from a value that is none of them, forward lands on the first and back
/// on the last; with [`no_wheel_when_focused`](Select::no_wheel_when_focused) the wheel steps it only while the select
/// has no focus and its list is closed, and [`no_wheel_picking`](Select::no_wheel_picking) disables wheel picks and
/// previews on the face whether the list is open or closed. The open list still scrolls normally. The field is as wide
/// as its widest entry, placeholder or mixed word, at least a
/// field length, so it keeps its width whichever is shown. A content-sized select fits that widest face, up to a field
/// length; a longer one elides. A [`number_cell`](Select::number_cell) select is one number cell wide, as a number
/// field is. A wheel run over the closed field is one edit gesture, committed when the wheel gesture ends; over the
/// open list the wheel previews as the keys do, from the entry they previewed, and a pick commits.
///
/// The face shows the picked entry's [closed label](Entry::closed_label) where it has one; the list, type-ahead and
/// the accessible value keep the full label. A [`picture`](Select::picture) draws each entry's thumbnail in its row
/// and before the face's text, or alone on the face with [`picture_only`](Select::picture_only); the picture is
/// square unless [`picture_aspect`](Select::picture_aspect) sets its width.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(overlay, probe(Select<'static, u8>))]
pub struct Select<'a, T: Value + 'static> {
    #[common]
    common: Common,
    value: Bind<'a, T>,
    entries: &'a [Entry<T>],
    /// A filter field above the entries narrows them as the user types.
    #[prop(flag)]
    searchable: bool,
    /// Leaves Enter on the closed field to its enclosing dialog or form. Off by default: Enter
    /// opens the list. Space and Alt+Down still open it, and Enter in the open list still picks.
    #[prop]
    enter_submits: bool,
    /// On Windows and Linux, F4 opens the list of the focused, closed field, as Alt+Down does. For a select in a dialog.
    /// Off by default: F4 stays the app's shortcut while the field has focus.
    #[prop(flag)]
    opens_on_f4: bool,
    /// Tab moves the focus on from the closed field also after a press focused it, in an app whose Tab otherwise hides
    /// the panels then (`RootEnv::tab_toggles_chrome`). Off by default.
    #[prop(flag)]
    tab_moves_on: bool,
    /// Tab reaches the closed field after the other fields of its dialog (`KeyUse::tab_last`). Off by default.
    #[prop]
    tab_last: bool,
    /// The search field's name; "{label} Search" without it.
    #[prop(into)]
    search_label: Option<Label>,
    /// Shown above the list while the query matches none of the searched options; the list's "No matches" without it.
    #[prop(into)]
    no_matches: Option<Label>,
    /// Options the search never hides, shown after the matches.
    #[prop(func = "Fn(&T) -> bool")]
    search_kept: Option<SearchKept<'a, T>>,
    /// The open list shows every option it has room for on the screen, past the dropdown's share of the window, and
    /// scrolls only beyond the screen's edge: a short list of standard values that reads as a whole (FilmCraft's
    /// Timebase, export Format and frame rate). Without it the list stops at the dropdown's share and scrolls.
    #[prop(flag)]
    lists_every_option: bool,
    /// In the open list a disabled entry with a reason shows it under its name, once over neighbours that share it,
    /// and the keys stop on the entry: it is read with its reason, and neither Enter nor a press picks it.
    #[prop(flag)]
    reasons_in_rows: bool,
    /// The open list is at least this wide, in points, within the screen; the field's width without it.
    #[prop(quantity = "width of the open list, in points")]
    list_width: Option<f32>,
    /// Shown, muted, while the value is none of the entries.
    #[prop(into)]
    placeholder: Option<Label>,
    /// The closed face and accessible label for a bound value outside the entries. The picture,
    /// if supplied, receives the bound value. This adds no option to the list.
    #[prop(into)]
    unlisted_label: Option<Label>,
    /// Shown, muted, and read as the accessible value while the value is mixed; the pickers' "Mixed" without it.
    #[prop(into)]
    mixed_label: Option<Label>,
    /// Adds the host's content to each entry's row. `ListRow::depth` nests an entry: each level is one indent step.
    #[prop(func = "Fn(&T, ListRow<'a>) -> ListRow<'a>")]
    decorate: Option<RowDress<'a, T>>,
    /// Paints an entry's picture, given its value: the thumbnail of its row and of the face while it is picked.
    #[prop(func = "Fn(&T, &ContentPainterCx, Rect)")]
    picture: Option<SelectPicture<'a, T>>,
    /// The face shows the picked entry's picture alone; its label stays the accessible value.
    #[prop(flag)]
    picture_only: bool,
    /// The picture's width as a multiple of its height, in the rows and on the face; square without it.
    #[prop]
    picture_aspect: ThumbAspect,
    /// The row under the pointer is proposed as the value while the list is open, as the rows the keys reach are;
    /// closing the list without a pick restores the value.
    #[prop(flag)]
    preview: bool,
    /// Reports changes to the enabled option under the pointer separately from edits. The preview ends on pointer
    /// leave, dismissal or activation. On activation, process the preview end before the returned edit. If a select
    /// disappears while showing a preview, `FrameOutput::ended_previews` names its response id.
    ///
    /// Use the returned select to keep the preview output attached. Discarding it triggers `unused_must_use`.
    ///
    /// ```compile_fail
    /// #![deny(unused_must_use)]
    /// use craft_behavior::Preview;
    /// use craft_ui_widgets::{contract::Bind, pickers::Select};
    ///
    /// let mut preview = Preview::Unchanged;
    /// Select::new("Style", Bind::given(1u8), &[]).hover_preview(&mut preview);
    /// ```
    #[prop(must_use)]
    hover_preview: Option<&'a mut Preview<T>>,
    /// A button in the popup header opens a menu of these rows (a list's own options: sort, view).
    #[prop(func = "FnMut(&mut Ui, &mut BodyCx<'_>)")]
    header_menu: Option<HeaderMenu<'a>>,
    /// Rows the open list shows under its entries, after a rule: the list's own actions, laid out directly in the
    /// popup rather than behind the header menu's button. The closure shows them and reports whether one ran this
    /// pass; the list then closes, as a pick closes it.
    #[prop(func = "FnMut(&mut Ui, &mut BodyCx<'_>) -> bool")]
    list_actions: Option<ListActions<'a>>,
    /// The closed box is one number cell wide (`size.length.number` at the control's size), as a number field is, so it
    /// lines up with the number fields of its column; a longer face elides. It takes the place of the width the look
    /// and `Sizing::Content` give.
    #[style_key]
    #[prop(flag)]
    number_cell: bool,
    /// The closed box is exactly as wide as the size role says, so the selects of a page line up at a width of their own;
    /// a longer face elides. It takes the place of the width the look, `Sizing::Content` and
    /// [`number_cell`](Select::number_cell) give.
    #[style_key]
    #[prop]
    box_width: Option<crate::contract::LeastWidth>,
    /// The wheel leaves the pick alone while the select has focus or its list is open; over the field without
    /// focus it steps the pick as usual. The keys still step it.
    #[prop(flag)]
    no_wheel_when_focused: bool,
    /// The wheel over the face does not pick or preview an entry, whether the list is open or closed. The open list
    /// still scrolls normally; pointer and keyboard selection still work.
    #[prop(flag)]
    no_wheel_picking: bool,
    /// How the closed box looks and how wide it is.
    #[style_key]
    #[prop]
    look: SelectLook,
    /// The glyph a [`SelectLook::Mark`] face shows after its text, in place of the chevron.
    #[prop]
    mark: Option<IconSpec<'static>>,
    /// An icon the closed face shows before its text whichever entry is picked, in the chevron's ink (dimmed with it
    /// while the select is disabled): a filter's magnifier. It takes the place of the picked entry's own icon on the
    /// face, the box makes room for it, and the open list's rows keep their entries' icons.
    #[prop(into)]
    face_icon: Option<IconSpec<'static>>,
    /// The accessible name for the value the face shows, given that value. It is read after this pass's keys, wheel
    /// and AccessKit actions moved the pick, so the name follows the face in the same frame. It stands in for the
    /// label (and an enclosing field label) as the node's name while the value is set; a mixed value keeps the label.
    /// The label still names the edits and the open list.
    #[prop(func = "Fn(&T) -> Label")]
    named_by: Option<NamedBy<'a, T>>,
    /// The tooltip text that describes the node for the value the face shows, given that value, or none. It is read
    /// after this pass's keys, wheel and AccessKit actions moved the pick, as [`named_by`](Select::named_by) is, and
    /// stands in for the tooltip as the description while the value is set: with text the node is described by it,
    /// with none by its value, as a select without a tooltip is. Give the hover tooltip too, for the value before the
    /// pass; the description follows the face in the frame the pick moves.
    #[prop(func = "Fn(&T) -> Option<Label>")]
    described_by: Option<DescribedBy<'a, T>>,
    /// The notches the wheel turned over the open list this pass, as a count and whether forward; the list steps them
    /// over the entries its search query leaves shown and leads with the entry they reach.
    wheeled: Option<(usize, bool)>,
    /// The target of the edit, set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
}

/// The edit target of the last pass; `seen` is false before the first one.
#[derive(Clone, Default)]
struct Target {
    seen: bool,
    key: Option<egui::IdSalt>,
}

impl<'a, T: Value + 'static> Select<'a, T> {
    /// A select named `label` over `value`, choosing among `entries`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, T>, entries: &'a [Entry<T>]) -> Self {
        Select {
            common: Common::new(),
            value,
            entries,
            searchable: false,
            enter_submits: false,
            opens_on_f4: false,
            tab_moves_on: false,
            tab_last: false,
            search_label: None,
            no_matches: None,
            search_kept: None,
            lists_every_option: false,
            reasons_in_rows: false,
            list_width: None,
            placeholder: None,
            unlisted_label: None,
            mixed_label: None,
            decorate: None,
            picture: None,
            picture_only: false,
            picture_aspect: ThumbAspect::SQUARE,
            preview: false,
            hover_preview: None,
            header_menu: None,
            list_actions: None,
            number_cell: false,
            box_width: None,
            no_wheel_when_focused: false,
            no_wheel_picking: false,
            look: SelectLook::Field,
            mark: None,
            face_icon: None,
            named_by: None,
            described_by: None,
            wheeled: None,
            edit_target: None,
        }
        .label(label)
    }

    /// Identifies what this select's pick is for, for a control reused across drawings or selections. Changing the key
    /// closes the open list and cancels the entry it or the wheel previews, even when the two bound values are equal, so
    /// a later Tab does not commit it to the new target. The field keeps its identity and focus.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// Follows the edit target into this pass: a change drops the running gesture and closes `list`.
    fn follow_target(&mut self, cx: &mut Cx<'_, Self>, list: PopupHandle) {
        let last = std::mem::replace(cx.memory::<Target>(), Target { seen: true, key: self.edit_target });
        if last.seen && last.key != self.edit_target {
            cx.drop_edit(self);
            list.close(cx);
        }
    }

    fn position(&self, value: Option<&T>) -> Option<usize> {
        value.and_then(|value| self.entries.iter().position(|entry| entry.value() == Some(value)))
    }

    fn unlisted_face(&self) -> (Option<&Label>, bool) {
        match self.unlisted_label.as_ref() {
            Some(label) => (Some(label), false),
            None => (self.placeholder.as_ref(), true),
        }
    }

    /// The unresolved word a mixed value shows: the [`mixed_label`](Select::mixed_label), else the pickers' word.
    fn mixed_word(&self, words: &PickerWords) -> Label {
        self.mixed_label.clone().unwrap_or_else(|| words.mixed.clone())
    }

    /// The unresolved face text and whether it stands in for a pick.
    fn shown<'s>(&'s self, value: Option<&T>, mixed: &'s Label) -> (Option<&'s Label>, bool) {
        match self.position(value) {
            Some(at) => (Some(self.entries[at].face_label()), false),
            None if value.is_none() => (Some(mixed), true),
            None => self.unlisted_face(),
        }
    }

    /// Whether the faces fit their text: a quiet or caption select, and the selects `fits` names.
    fn fits(&self, sizing: Option<Sizing>, in_bar: bool) -> bool {
        self.look.fits_pick() || fits(sizing, in_bar)
    }

    /// The face of `text` in the look `style` gives it, a `pick`'s or a placeholder's.
    fn text_face<'f>(&self, text: Label, pick: bool, fit: bool, style: &SelectStyle) -> SelectFace<'f> {
        let face = SelectFace::new(text).fit(fit);
        self.marked(if pick { face.set_in(&style.text) } else { face.set_in(&style.muted).placeholder() })
    }

    /// The face of `text`, a `pick` or a placeholder, with the room before it of the face icon, else of the entry's own
    /// `icon`, and a pick's with the picture's or as the picture alone when the select has a picture.
    fn sized_face(&self, text: Label, icon: Option<IconSpec<'static>>, pick: bool, fit: bool, style: &SelectStyle) -> SelectFace<'static> {
        let face = self.text_face(text, pick, fit, style);
        let face = match self.face_icon.clone().or(icon) {
            Some(icon) => face.leading(icon),
            None => face,
        };
        if self.picture.is_some() && pick { face.thumb(self.picture_aspect, |_, _| {}).name(!self.picture_only) } else { face }
    }

    /// `face` with the glyph in place of its chevron: the mark of a [`SelectLook::Mark`] select.
    fn marked<'f>(&self, face: SelectFace<'f>) -> SelectFace<'f> {
        match self.mark.clone().filter(|_| self.look == SelectLook::Mark) {
            Some(mark) => face.mark(mark),
            None => face,
        }
    }

    /// Sets the value to the entry at `at` unless it is the value already.
    fn pick(&self, cx: &mut Cx<'_, Self>, at: usize) {
        if let Some(value) = self.entries[at].value()
            && self.position(cx.value()) != Some(at)
        {
            cx.set(value.clone());
        }
    }

    /// The closed field's keys: typed letters open the list on the first enabled match, AccessKit sets the pick and
    /// the arrow keys, Home and End step it through `stops`.
    fn closed_keys(&self, cx: &mut Cx<'_, Self>, list: PopupHandle, stops: &[usize]) {
        let held = self.position(cx.value());
        while let Some(text) = cx.intents().take_text() {
            // Keep the entry indices for wrapping around the held value, with no label for headings or disabled items.
            let labels: Vec<Label> =
                self.entries.iter().map(|entry| if entry.is_enabled() { cx.env.resolve(entry.label()) } else { Label::Empty }).collect();
            let folder = cx.env.folder();
            let found = TypeAhead::pick(&text, held, labels.len(), |at| Cow::Borrowed(labels[at].as_str()), |s| folder.key(s));
            if let Some(value) = found.and_then(|at| self.entries[at].value()) {
                cx.propose(value.clone());
                list.open(cx);
                return;
            }
        }
        if let Some(at) = cx.intents().take_set_value() {
            // `Edit::set` is a one-shot change: a wheel run's open proposal is committed first.
            if cx.in_wheel_run() {
                cx.commit();
            }
            let to = (at.round().max(0.0) as usize).min(stops.len() - 1);
            self.pick(cx, stops[to]);
        }
        while let Some((mv, _)) = cx.intents().take_move() {
            if cx.in_wheel_run() {
                cx.commit();
            }
            if let Some(to) = step(stops, self.position(cx.value()), mv) {
                self.pick(cx, to);
            }
        }
    }
}

/// Whether a select's faces fit their text: a select sized to its content, and one in a bar (`InBar`) that sets no
/// sizing of its own.
fn fits(sizing: Option<Sizing>, in_bar: bool) -> bool {
    match sizing {
        Some(sizing) => sizing == Sizing::Content,
        None => in_bar,
    }
}

/// The closed box of a quiet or filled select: `fill` at the well radius, the hover fill under the pointer, and an edge
/// only in the focus colour while it has focus.
fn borderless(cx: &StyleCx<'_>, fill: craft_theme::Rgba) -> SurfaceLook {
    let colors = &cx.tokens.color;
    let (rest, hover) = (cx.color(fill), cx.color(colors.state.hover));
    let fill = Stateful::new(rest).off(States::new(rest, hover, hover, rest));
    // The edge takes the fill's colour in every state, so it shows only with focus.
    let edge = fill.clone().when(Flags::FOCUSED, cx.color(colors.line.focus)).when(Flags::RECORDING, cx.recording_edge());
    SurfaceLook::new(fill).radius(cx.surface(SurfaceKind::Well).radius).border(edge, cx.tokens.stroke.thin).border_replaces_edge()
}

/// The closed box of a [`SelectLook::Mark`] select: no fill at rest, the hover fill under the pointer, and no edge, so
/// the framework's focus ring marks keyboard focus.
fn label_box(cx: &StyleCx<'_>) -> SurfaceLook {
    let (rest, hover) = (cx.color(craft_theme::Rgba::TRANSPARENT), cx.color(cx.tokens.color.state.hover));
    SurfaceLook::new(Stateful::new(rest).off(States::new(rest, hover, hover, rest))).radius(cx.surface(SurfaceKind::Well).radius)
}

/// The stop a move over the closed field reaches: `stops` are the positions of the stepped entries and `from` the
/// position of the current value.
fn step(stops: &[usize], from: Option<usize>, mv: NavMove) -> Option<usize> {
    match mv {
        NavMove::Up | NavMove::Back => step_stop(stops, from, false),
        NavMove::Down | NavMove::Forward => step_stop(stops, from, true),
        NavMove::Start => stops.first().copied(),
        NavMove::End => stops.last().copied(),
        _ => None,
    }
}

/// The stop the wheel's `notches` (a count and whether forward) reach from the entry at `from`, stepping only over the
/// stops `shown` keeps; none when that is a stop `shown` drops (the start, hidden, with nowhere to step to).
fn wheel_target(stops: &[usize], from: Option<usize>, (count, forward): (usize, bool), shown: impl Fn(usize) -> bool) -> Option<usize> {
    let stops: Vec<usize> = stops.iter().copied().filter(|&at| Some(at) == from || shown(at)).collect();
    (0..count).fold(from, |to, _| step_stop(&stops, to, forward)).filter(|&at| shown(at))
}

impl<T: Value + 'static> Component for Select<'_, T> {
    const ROLE: Role = Role::COMBO_BOX;
    const KEYS: crate::runtime::focus::KeyUse = crate::runtime::focus::KeyUse::of(crate::contract::Input::Pointer).with_moves().with_type_ahead();

    fn keys(&self) -> crate::runtime::focus::KeyUse {
        let keys = if self.enter_submits { Self::KEYS.with_activate(crate::runtime::focus::ActivateKeys::Space) } else { Self::KEYS };
        let keys = if self.tab_moves_on { keys.with_tab_moves_on() } else { keys };
        if self.tab_last { keys.with_tab_last() } else { keys }
    }
    type Style = SelectStyle;
    type Output = EditResponse<T>;

    fn style(cx: &StyleCx<'_>, key: SelectStyleKey<T>) -> SelectStyle {
        let off = cx.color(cx.tokens.color.text.disabled);
        let (ink, muted) = (cx.ink(Ink::OnPanel), cx.color(cx.tokens.color.text.faint));
        let surface = match key.look {
            SelectLook::Field | SelectLook::Fitted => cx.dropdown(),
            SelectLook::Quiet | SelectLook::Caption => borderless(cx, cx.tokens.color.surface.panel),
            SelectLook::Filled => borderless(cx, cx.tokens.color.surface.control),
            SelectLook::Mark => label_box(cx),
        };
        let exact = key.box_width.map(|width| width.points(cx.tokens)).or(key.number_cell.then_some(cx.control().number));
        // An exact width takes the place of the quiet box's least width.
        let quiet_box = matches!(key.look, SelectLook::Quiet | SelectLook::Caption);
        let metrics = if quiet_box && exact.is_none() {
            Metrics::new().min_size(Vec2::new(cx.tokens.size.length.short, 0.0)).least_width(0.0)
        } else {
            Metrics::new()
        };
        let role = key.look.role();
        SelectStyle {
            surface,
            metrics,
            text: TextLook::new(role, Stateful::new(ink).off(States::new(ink, ink, ink, off))),
            muted: TextLook::new(role, Stateful::new(muted).off(States::new(muted, muted, muted, off))),
            exact,
        }
    }

    /// The face senses the pointer; the wheel steps the pick.
    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::WHEEL_Y
    }

    /// The widest face of an entry (its closed label with its icon, or its picture), the placeholder and the mixed word,
    /// so the field keeps its size whichever is shown; a quiet select's face as it shows now, which the style's metrics
    /// floor; the exact width of [`box_width`](Select::box_width) or
    /// [`number_cell`](Select::number_cell). The widest face is kept across passes while
    /// the faces' texts, looks and pictures stay the same, and which of them have icons (`MeasureCx::kept`).
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let mixed = self.mixed_word(&cx.words::<PickerWords>());
        let fit = self.fits(cx.resolved.sizing(), cx.env.get::<InBar>().0);
        let face = |(text, icon, pick): (Label, Option<IconSpec<'static>>, bool)| cx.face(self.sized_face(text, icon, pick, fit, cx.style));
        let size = if self.look.fits_pick() {
            let (text, muted) = self.shown(cx.value(), &mixed);
            let icon = self.position(cx.value()).and_then(|at| self.entries[at].icon_spec()).cloned();
            face((cx.env.resolve(text.unwrap_or(&Label::Empty)), icon, !muted))
        } else {
            // Only a box that fits its text grows by an entry's icon; any other keeps its field width.
            let icon = |entry: &Entry<T>| entry.icon_spec().filter(|_| fit).cloned();
            let entries = self.entries.iter().filter(|entry| entry.is_item()).map(|entry| (entry.face_label(), icon(entry), true));
            let (unlisted, muted) = self.unlisted_face();
            let texts = entries.chain(unlisted.map(|text| (text, None, !muted))).chain(std::iter::once((&mixed, None, false)));
            let faces: Vec<(Label, Option<IconSpec<'static>>, bool)> = texts.map(|(text, icon, pick)| (cx.env.resolve(text), icon, pick)).collect();
            let picture = self.picture.is_some().then(|| (self.picture_only, self.picture_aspect.of(1.0).to_bits()));
            let looks = [&cx.style.text, &cx.style.muted].map(TextLook::layout_key);
            let texts = faces.iter().map(|(text, icon, pick)| (text.as_str(), icon.is_some(), *pick)).collect::<Vec<_>>();
            let key = (texts, looks, fit, picture, self.face_icon.is_some());
            cx.kept(key, || faces.iter().cloned().map(face).fold(Vec2::ZERO, Vec2::max))
        };
        Vec2::new(cx.style.exact.unwrap_or(size.x), size.y)
    }

    fn bind(&mut self) -> Option<BindMut<'_, T>> {
        Some(self.value.reborrow())
    }

    fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(FACE, rect)
            .sense(Sense::CLICK | Sense::HOVER | Sense::TAKE_FOCUS)
            .priority(HitPriority::new(HitLevel::Body, 0))
            .pointer_only(if self.enter_submits {
                "Space, Alt+Down and F4 where set open the list; closed Enter belongs to the enclosing form"
            } else {
                "Enter, Space, Alt+Down and F4 where set open the list"
            })
            .toggles("list");
    }

    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_none()
    }

    /// Enter and Space toggle the listbox, and F4 opens it on Windows and Linux where `opens_on_f4` says so; a press
    /// on the face toggles it through the part. While it is closed, typed letters open it on the first entry they begin,
    /// the arrow keys, Home and End step the pick through the stepped entries, and AccessKit sets it; the wheel steps it
    /// open or closed. A proposal the list closed on without a pick is cancelled, as is one made for another edit target.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let list = cx.popup("list");
        self.follow_target(cx, list);
        toggle_on_key(cx, list);
        // Claimed only while the list is closed, so the key does nothing to an open one.
        if self.opens_on_f4 && !cx.env.os().is_mac() && !list.is_open(cx) {
            if cx.take_claimed(OPEN_KEY) {
                list.open(cx);
            } else {
                cx.claim(OPEN_KEY);
            }
        }
        // A wheel run proposes while the list is closed; only a proposal the open list made is dropped here.
        if !list.is_open(cx) && !cx.in_wheel_run() && matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
            cx.cancel(CancelReason::Dismissed);
        }
        let stops = step_stops(self.entries);
        if stops.is_empty() {
            return;
        }
        if !list.is_open(cx) {
            self.closed_keys(cx, list, &stops);
        }
        // The wheel steps the pick over the field with the list open or closed, one stop a notch, down for a step
        // forward (as a combo box and a tab strip step). Closed, the notches are a run the gesture's end share, which
        // has no scroll, commits. Open, they only preview, as the keys do, and the list's pick, Tab, Escape or a press
        // outside ends the gesture; a run left from the closed field is committed first. A select that keeps the wheel
        // out while it has focus takes the notches and drops them; no_wheel_picking does so whether open or closed.
        // A new gesture's start still commits a run left open, as does a start that is only part of a notch.
        let wheel_held = self.no_wheel_picking || (self.no_wheel_when_focused && (cx.is_focused() || list.is_open(cx)));
        if let Some(wheel) = cx.take_value_wheel() {
            let stepless = wheel.scroll.x == 0.0 && wheel.scroll.y == 0.0;
            if matches!(wheel.phase, WheelPhase::End) || ((wheel_held || stepless) && matches!(wheel.phase, WheelPhase::Start)) {
                cx.wheel_run(wheel.phase, None);
            } else if !wheel_held
                && let StepResult::Set(along) =
                    wheel_step(&ValueSteps::new(0.0, -f64::MAX, f64::MAX, 1.0, 1.0).fine(1.0), ValueAxes::Both, &wheel, cx.flow.is_rtl())
                && along != 0.0
            {
                let notches = (along.abs().round() as usize, along < 0.0);
                if list.is_open(cx) {
                    if cx.in_wheel_run() {
                        cx.commit();
                    }
                    // The list steps them once it knows which entries its search query leaves shown.
                    self.wheeled = Some(notches);
                } else {
                    let to = wheel_target(&stops, self.position(cx.value()), notches, |_| true);
                    if let Some(value) = to.and_then(|to| self.entries[to].value()) {
                        cx.wheel_run(wheel.phase, Some(value.clone()));
                    }
                }
            }
        }
    }

    /// The picked entry's place among the entries that can be picked, shown as its label, so AccessKit steps and sets it.
    /// A held entry that cannot be picked (a disabled one) has no place among them but still reads as its label. A value
    /// that names no entry reads as its unlisted label or placeholder, and a mixed value as its mixed word, as shown on
    /// the face. Without a tooltip (or with `described_by` giving none for it) the shown value of a set value is also the
    /// description, after `Common.description` when given; `described_by`'s text describes it otherwise.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let stops = step_stops(self.entries);
        let range = 0.0..=stops.len().saturating_sub(1) as f64;
        let held = self.position(cx.value());
        let unheld = match cx.value() {
            Some(_) => self.unlisted_face().0.cloned().filter(|_| held.is_none()),
            None => Some(self.mixed_word(&cx.words::<PickerWords>())),
        };
        let numeric = match (held, held.and_then(|held| stops.iter().position(|&stop| stop == held))) {
            (_, Some(at)) => Numeric::new(at as f64, range).text(cx.env.resolve(self.entries[stops[at]].label()).as_str()),
            (Some(held), None) => Numeric::empty(range).text(cx.env.resolve(self.entries[held].label()).as_str()),
            (None, None) => match &unheld {
                Some(text) => Numeric::empty(range).text(cx.env.resolve(text).as_str()),
                None => Numeric::empty(range),
            },
        };
        let unlisted = unheld.as_ref().filter(|_| cx.value().is_some());
        // A select with a tooltip keeps it as its description, as every control does; one without describes its value.
        // `described_by` decides that for the value shown after this pass's input, in place of the tooltip given before it.
        let tipped = match (&self.described_by, cx.value()) {
            (Some(described), Some(value)) => match (described.0)(value) {
                Some(tip) => {
                    if cx.resolved.description.is_none() {
                        access.description(cx.env.resolve(&tip).as_str().to_owned());
                    }
                    true
                }
                None => {
                    // No text for this value: the hover tooltip given for the value before the pass does not describe it.
                    access.untipped();
                    false
                }
            },
            _ => cx.resolved.tooltip.is_some(),
        };
        if !tipped && let Some(text) = held.map(|at| cx.env.resolve(self.entries[at].label())).or_else(|| unlisted.map(|label| cx.env.resolve(label)))
        {
            let value = text.as_str();
            let description = cx.resolved.description.map_or_else(|| value.to_owned(), |description| format!("{description}. {value}"));
            access.description(description);
        }
        access.numeric(numeric.step(1.0));
        if let (Some(named), Some(value)) = (&self.named_by, cx.value()) {
            // The name stands in for an enclosing field label too, which then describes the node.
            access.name(Name::Text(cx.env.resolve(&(named.0)(value)).as_str().to_owned())).keeps_name();
        }
    }

    /// The listbox: one option row per entry, a separator row for a separator, the picked entry's row selected. Each row the
    /// keys move the lead to is proposed, and with a preview each row the pointer moves it to; a pick comes back from
    /// the list as Enter or a click on a row and commits.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup("list");
        let entries = self.entries;
        let reasons = self.reasons_in_rows;
        let owner_key = cx.resolved.automation_key.map(str::to_owned);
        let mut labels: Vec<Label> = entries.iter().map(|entry| cx.env.resolve(entry.label())).collect();
        // empty: the list shows the entries as they are
        let order = if reasons { captioned(entries, &mut labels, |reason| cx.env.resolve(reason)) } else { Vec::new() };
        let order = order.as_slice();
        let why: Vec<Option<Label>> =
            if reasons { entries.iter().map(|entry| entry.why_disabled().map(|reason| cx.env.resolve(reason))).collect() } else { Vec::new() };
        let shortcuts = super::rows::shortcuts(entries, |text| cx.env.resolve(text));
        let name = cx.label();
        let words = cx.words::<PickerWords>();
        let held = self.position(cx.value());
        let notches = self.wheeled.take();
        let stops = step_stops(entries);
        let (searchable, dress, picture) =
            (self.searchable, self.decorate.as_ref(), self.picture.as_ref().map(|picture| (picture, self.picture_aspect)));
        let kept =
            |at: usize| self.search_kept.as_ref().is_some_and(|kept| entries.get(at).and_then(Entry::value).is_some_and(|value| (kept.0)(value)));
        let (search_label, no_matches, wide) = (self.search_label.clone(), self.no_matches.clone(), self.list_width.is_some());
        let folder = cx.env.folder();
        let mut header_menu = self.header_menu.as_mut();
        let mut list_actions = self.list_actions.as_mut();
        let mut acted = false;
        let reports_hover = self.hover_preview.is_some() && cx.resolved.enabled && !cx.resolved.read_only;
        let mut hovered = None;
        let list = cx.id.with("options");
        let overlay = cx.env.get::<super::PickListWidth>().apply(Overlay::dropdown().list(list));
        // The list as tall as its options within the screen, not the dropdown's share of the window.
        let overlay = if self.lists_every_option { overlay.fit(crate::contract::overlay::OverlayFit::Content) } else { overlay };
        let overlay = match self.list_width {
            Some(width) if width.is_finite() && width > 0.0 => overlay.min_width(MinWidth::Points(width)),
            _ => overlay,
        };
        let events = ui.show(popup, overlay, |ui, body| {
            let mut query = String::new();
            if searchable || header_menu.is_some() {
                let row = if wide { Row::new().fill_width() } else { Row::new() };
                let _ = row.show(ui, |ui, _| {
                    if searchable {
                        query = search::show_named(ui, body, popup, cx, &name, (search_label.as_ref(), wide), list);
                    }
                    if let Some(rows) = header_menu.as_mut() {
                        let more = IconButton::new(IconId::new(HEADER_MENU_ICON)).popup(PopupKind::Menu).label(words.header_menu.clone()).show(ui);
                        // The toggle claims the button's activation, so the list it sits in stays open under the menu.
                        if crate::contract::clicked(&more) {
                            Popup::toggle(more.id, cx);
                        }
                        Menu::new(words.header_menu.clone()).opened_by(&more, Trigger::Manual).show(ui, |ui, menu| (rows.0)(ui, menu));
                    }
                });
            }
            let rows =
                EntryRows::new(entries, &labels, &shortcuts, cx.env.get::<crate::list::ChosenOption>(), cx.env.get::<super::PickListHeading>())
                    // a search shows each row under the heading it has in the whole list, so without captions
                    .reasons_in_rows(&why, if query.trim().is_empty() { order } else { &[] });
            // A query that matches none of the searched options says so above the kept ones.
            let matcher = craft_i18n::matcher::Matcher::new(&folder, query.trim());
            let none_match = !matcher.is_empty()
                && !(0..entries.len()).filter(|&at| entries[at].is_item() && !kept(at)).any(|at| matcher.score(labels[at].as_str()).is_some());
            if let (true, Some(text)) = (none_match, no_matches.as_ref()) {
                Text::new(text.clone()).shade(Shade::Muted).show(ui);
            }
            let selection = held.filter(|_| query.trim().is_empty()).map_or_else(Selection::default, Selection::single);
            // While a query narrows the list the lead starts nowhere, so Down lands on the first match and Enter picks it.
            let lead = if query.trim().is_empty() { LeadOnOpen::First } else { LeadOnOpen::Selected };
            let options = List::options(name.clone())
                .id(list)
                .tree_leaves(TreeLeaves::NoDisclosure)
                .empty(words.no_matches.clone())
                .selection(Bind::given(selection))
                .lead_on_open(lead);
            // Under command rows as wide as the list's widest row, each option spans the list too, its pick filling
            // the row (a workspace menu's longest command is wider than its names).
            let options = if list_actions.is_some() { options.sizing(Sizing::FillWidth) } else { options };
            // The wheel steps over the entries the search query leaves shown, so each notch reaches a row to lead with.
            let wheeled = notches.and_then(|notches| {
                wheel_target(&stops, held, notches, |at| query.trim().is_empty() || kept(at) || matcher.score(labels[at].as_str()).is_some())
            });
            // The reveal is a one-shot request: made on the opening pass and on a wheel step only, it does not fight
            // the keys after; the wheel's entry leads, so Enter picks it, also on the pass that opens the list.
            let options = match wheeled.or(held.filter(|_| Popup::opening(popup, cx))) {
                Some(key) => options.reveal(key),
                None => options,
            };
            let shown = options
                // A kept option matches any query by carrying the query among its texts.
                .filter(
                    &query,
                    |at| if kept(*at) { vec![labels[*at].clone(), Label::from(query.trim().to_owned())] } else { vec![labels[*at].clone()] },
                )
                .show_items(ui, &rows, &mut |at, _| {
                    let row = rows.row(*at, held, dress, picture);
                    // A caption is no entry and has no key.
                    let Some(entry) = entries.get(*at) else { return row };
                    // A whole key names the row as it is, as for a menu row; else the entry's key sits under the select's.
                    match (entry.full_key_text(), owner_key.as_deref(), entry.key_text()) {
                        (Some(whole), _, _) => row.automation_key(std::sync::Arc::<str>::from(whole)),
                        (None, Some(owner), Some(key)) => row.automation_key(crate::runtime::access::part_key(owner, key)),
                        _ => row,
                    }
                });
            if reports_hover {
                hovered = shown.shown.iter().find(|row| row.hovered).map(|row| row.key);
            }
            // Where the lead ends the pass, as a row of the unnarrowed list: an entry.
            let lead = lead_position(ui.ctx(), shown.response.id).filter(|_| query.trim().is_empty()).map(|at| rows.key(at));
            if let Some(actions) = list_actions.as_mut() {
                Divider::horizontal().show(ui);
                acted = (actions.0)(ui, body);
            }
            (shown.events, (lead, wheeled))
        });
        let (events, state) = events.unzip();
        // A list that did not show this pass has no query to hide the entry.
        let (lead, wheeled) = state.unwrap_or_else(|| (None, notches.and_then(|notches| wheel_target(&stops, held, notches, |_| true))));
        if acted {
            popup.close(cx);
        }
        // On a pass the wheel stepped, the list's lead moves come both before its reveal (arrows) and after it
        // (type-ahead), so the preview is the entry the lead ends the pass on, which Enter picks.
        if let Some(value) = wheeled.and_then(|at| entries.get(at)).and_then(Entry::value).filter(|value| cx.value() != Some(*value)) {
            cx.propose(value.clone());
        }
        if wheeled.is_some()
            && let Some(value) = lead.and_then(|at| entries.get(at)).and_then(Entry::value).filter(|value| cx.value() != Some(*value))
        {
            cx.propose(value.clone());
        }
        let mut picked = None;
        for event in events.into_iter().flatten() {
            match event {
                CollectionEvent::LeadMoved { key, by, .. } if wheeled.is_none() && (by == LeadSource::Keys || self.preview) => {
                    let Some(entry) = entries.get(key) else { continue };
                    if let Some(reason) = entry.why_disabled().filter(|_| reasons) {
                        // the row holds no value to read out, so its name and reason are said
                        let text = format!("{}. {}", labels[key].as_str(), cx.env.resolve(reason).as_str());
                        cx.announce(text, Politeness::Polite);
                    } else if let Some(value) = entry.value().filter(|value| entry.is_enabled() && cx.value() != Some(*value)) {
                        cx.propose(value.clone());
                    }
                }
                CollectionEvent::Activate(at) => picked = Some(at),
                // A Select's picture is part of the option, unlike a ListRow thumbnail
                // that opens or edits a separate object.
                CollectionEvent::Item(at, RowEvent::ThumbClicked { target: ThumbTarget::First, .. })
                    if self.picture.is_some() && entries.get(at).is_some_and(|entry| entry.is_item() && entry.is_enabled()) =>
                {
                    picked = Some(at);
                }
                _ => {}
            }
        }
        let hover = hovered
            .filter(|_| picked.is_none() && !acted && ui.closing(popup).is_none() && popup.is_open(cx))
            .and_then(|at| entries.get(at))
            .filter(|entry| entry.is_item() && entry.is_enabled())
            .and_then(Entry::value)
            .cloned()
            .and_then(|value| hover_preview::accepted(&mut self.value, value));
        if let Some(output) = self.hover_preview.as_deref_mut() {
            *output = hover_preview::follow(cx, hover);
        } else {
            hover_preview::remove::<_, T>(cx);
        }
        if let Some(value) = picked.and_then(|at| entries.get(at)).and_then(Entry::value) {
            cx.propose(value.clone());
            cx.commit();
            popup.close(cx);
        }
        // Tab and Shift+Tab choose the row the keys reached and move on; Escape and any other focus move put the value
        // back. A press outside cancels in `update` once the list has closed.
        if matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
            match ui.closing(popup) {
                Some(CloseReason::FocusLeft(FocusMove::Keys)) => cx.commit(),
                Some(CloseReason::FocusLeft(_)) => cx.cancel(CancelReason::Blur),
                Some(CloseReason::Escape) => cx.cancel(CancelReason::Escape),
                _ => {}
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let held = self.position(cx.value());
        let mixed = self.mixed_word(&cx.words::<PickerWords>());
        let (text, muted) = self.shown(cx.value(), &mixed);
        let text = text.map_or(Label::Empty, |text| cx.env.resolve(text));
        let mut face = self.text_face(text, !muted, self.fits(cx.resolved.sizing(), cx.env.get::<InBar>().0), cx.style);
        if let Some(icon) = self.face_icon.as_ref().or_else(|| held.and_then(|at| self.entries[at].icon_spec())) {
            face = face.leading(icon.clone());
        }
        let pictured = held.and_then(|at| self.entries[at].value()).or(cx.value().filter(|_| !muted));
        if let (Some(picture), Some(value)) = (self.picture.as_ref(), pictured) {
            face = face.thumb(self.picture_aspect, move |cx, rect| picture.paint(value, cx, rect)).name(!self.picture_only);
        }
        ui.face(FACE, face);
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<T> {
        cx.edit_response()
    }
}
