//! `TransformOverlay`: the open session's box on the canvas, which shows a [`TransformBox`](super::TransformBox)
//! and turns its reports into [`TransformEdit`]s, and `TransformTool`: the canvas tool of the open session.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::CancelReason;
use craft_behavior::geometry::SnapLine;
use craft_behavior::geometry::quad::{BoxPart, BoxRules};
use craft_behavior::overlay::Side;
use craft_keymap::Mods;
use craft_ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolKey, ToolPath, ToolPointer, canvas_space};
use craft_ui::contract::Show as _;
use craft_ui::contract::overlay::Opener;
use craft_ui::contract::{Bind, Entry, IdSource, Props as _};
use craft_ui::menu::Menu;
use craft_ui::primitives::Draw;
use craft_ui::runtime::env::{Env, Label};
use egui::{AsIdSalt, Id, IdSalt, Rect, Ui};

use super::{
    ApplyBy, BoundsReach, RotateZone, TransformBox, TransformChoice, TransformEdit, TransformMenuWords, TransformPhase, TransformReach,
    TransformSession, TransformSettings, TransformWarp,
};

/// What the overlay reported this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct TransformOverlayOutput<W> {
    /// The edits in the order they happened; the app applies each with [`TransformSession::apply`].
    pub edits: Vec<TransformEdit<W>>,
    /// Enter, a click outside, a double click inside, or Place in the [placement menu](TransformSession::placement_menu)
    /// (as [`ApplyBy::Menu`]): the app calls [`TransformSession::commit`] after the edits.
    pub apply: Option<ApplyBy>,
    /// Escape with no drag running, or Cancel in the [placement menu](TransformSession::placement_menu): the app calls
    /// [`TransformSession::discard`] after the edits.
    pub discard: bool,
    /// The keyboard's picked part while the box has focus.
    pub picked: Option<BoxPart>,
    /// The part the box's open press holds, from the press to its release or cancel: a host that keeps state for a
    /// press (a capture) starts it at the press, before the drag begins.
    pub held: Option<BoxPart>,
    /// The snap lines of the point being dragged, from the box.
    pub snapped: Vec<SnapLine>,
    /// The value of the app's menu row that was picked.
    pub menu_row: Option<String>,
}

/// The open [`TransformSession`]'s box on the canvas.
///
/// - Box phase: shows a [`TransformBox`] on the session's box with the session's
///   [rules](TransformSession::box_rules) (or the app's [`rules`](Self::rules)), its reference point hidden unless
///   the session [shows it](TransformSession::reference_point), and reports every box event as
///   [`TransformEdit::Box`]: a drag as Begin, Update and Commit, Escape during a drag as Cancel, an arrow key as
///   Set. The box's apply (Enter, a click outside, a double click inside) is
///   [`TransformOverlayOutput::apply`]; its discard (Escape with no drag) is
///   [`discard`](TransformOverlayOutput::discard). The app answers them with [`TransformSession::commit`] and
///   [`discard`](TransformSession::discard) after the edits.
/// - A secondary click on the canvas opens the session's mode menu; a pick reports as the edit it stands for.
///   A host may limit its pointer reach with [`context_menu_reach`](Self::context_menu_reach). A session with the
///   [placement menu](TransformSession::placement_menu) prefers to open that menu upward instead, its bottom-left
///   corner flush at the pointer; like any context menu it opens below when only that side holds it, and the window
///   may shift it sideways to keep it inside ([`Menu::side`]). Its Place reports
///   [`ApplyBy::Menu`] as [`apply`](TransformOverlayOutput::apply) and its Cancel reports
///   [`discard`](TransformOverlayOutput::discard), which the app answers as it answers Enter and Escape.
/// - [`TransformReach::MoveOnly`] offers only the move reach outside the frame: no handle, side, inside, outside, key
///   or menu, and the box is drawn only while its drag runs. [`TransformReach::RotateOnly`] is the same reach, but its
///   drag turns the box. [`TransformReach::Shown`] draws the box and takes nothing: every press and key is the host's.
/// - Warp phase: draws nothing, senses nothing and claims nothing; the app's warp widgets own the canvas.
/// - Keyboard, AccessKit and right-to-left are the box's. Undo and Redo are the app's Edit commands.
#[derive(craft_ui::contract::Pattern)]
#[pattern(probe(TransformOverlay<'static, ()>))]
pub struct TransformOverlay<'a, W> {
    label: Label,
    session: &'a TransformSession<W>,
    settings: &'a TransformSettings,
    rules: Option<BoxRules>,
    mods: Option<Mods>,
    menu_rows: &'a [Entry<String>],
    reach: TransformReach,
    rotate_zone: RotateZone,
    reference_point_pointer: bool,
    inside_arrow_pointer: bool,
    context_menu_reach: Option<f32>,
    rotate_pointer_reach: Option<BoundsReach>,
    control_bands: Option<ControlZones>,
    id: IdSource,
}

/// The measured zones of [`TransformOverlay::control_bands`], in screen points. Each starts at 0, which keeps no reach:
/// set the ones the host measured by name.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ControlZones {
    /// How far inside the box an edge takes a press; a negative value starts the edges that far outside their lines.
    pub inside: f32,
    /// How far outside the box an edge takes a press.
    pub outside: f32,
    /// The half side of a corner's square.
    pub corner: f32,
    /// How far outside the box a press rotates it, read only with [`RotateZone::Band`].
    pub rotate: f32,
    /// How far from a corner or a middle handle it takes a press: the reach of the handles. The box must be large
    /// enough for it: where a side is shorter than twice this, the corners share the inside.
    pub handles: f32,
}

impl ControlZones {
    /// The zones with no reach; the same as [`ControlZones::default`].
    pub fn new() -> Self {
        Self::default()
    }

    /// With `inside` as the edges' inward reach.
    #[must_use]
    pub fn inside(mut self, inside: f32) -> Self {
        self.inside = inside;
        self
    }

    /// With `outside` as the edges' outward reach.
    #[must_use]
    pub fn outside(mut self, outside: f32) -> Self {
        self.outside = outside;
        self
    }

    /// With `corner` as the half side of a corner's square.
    #[must_use]
    pub fn corner(mut self, corner: f32) -> Self {
        self.corner = corner;
        self
    }

    /// With `rotate` as the reach of the rotate band.
    #[must_use]
    pub fn rotate(mut self, rotate: f32) -> Self {
        self.rotate = rotate;
        self
    }

    /// With `handles` as the reach of the corner and middle handles.
    #[must_use]
    pub fn handles(mut self, handles: f32) -> Self {
        self.handles = handles;
        self
    }
}

impl<'a, W: TransformWarp> TransformOverlay<'a, W> {
    /// The overlay of `session` named `label`, with the box rules `settings` give.
    pub fn new(label: impl Into<Label>, session: &'a TransformSession<W>, settings: &'a TransformSettings) -> Self {
        Self {
            label: label.into(),
            session,
            settings,
            rules: None,
            mods: None,
            menu_rows: &[],
            reach: TransformReach::Box,
            rotate_zone: RotateZone::Outside,
            reference_point_pointer: false,
            inside_arrow_pointer: false,
            context_menu_reach: None,
            rotate_pointer_reach: None,
            control_bands: None,
            id: IdSource::Auto,
        }
    }

    /// Free Transform's pointer for the reference point: on, before a drag, with Alt held inside the box and outside
    /// it where the outside takes a press, and over the shown reference point with or without Alt, the pointer is the
    /// system arrow with the target mark beside it, where a press places the reference point. Off (the default) keeps
    /// the pointers of the drags there.
    #[must_use]
    pub fn reference_point_pointer(mut self, on: bool) -> Self {
        self.reference_point_pointer = on;
        self
    }

    /// Free Transform's pointer inside the box: on, with no modifier held and no drag running, it is the black arrow
    /// with its tip on the pointer, the same in every theme. Off (the default) it is the move pointer. A drag that
    /// moves the box and a held modifier keep their pointers either way.
    #[must_use]
    pub fn inside_arrow_pointer(mut self, on: bool) -> Self {
        self.inside_arrow_pointer = on;
        self
    }

    /// Salts the box's id with `salt`, as [`Props::id_salt`](craft_ui::contract::Props::id_salt) does: a host that
    /// shows a [`TransformBox`] before the session opens gives both the same id, so a drag carries over.
    #[must_use]
    pub fn id_salt(mut self, salt: impl AsIdSalt) -> Self {
        self.id = IdSource::Salt(IdSalt::new(salt));
        self
    }

    /// Uses `id` as the box's id, as [`Props::id`](craft_ui::contract::Props::id) does.
    #[must_use]
    pub fn id(mut self, id: Id) -> Self {
        self.id = IdSource::Id(id);
        self
    }

    /// The app's rows in the box menu, as their own group before Rotate Object; a pick is reported as
    /// [`TransformOverlayOutput::menu_row`].
    #[must_use]
    pub fn menu_rows(mut self, rows: &'a [Entry<String>]) -> Self {
        self.menu_rows = rows;
        self
    }

    /// What of the box takes the pointer and the keys: the whole box (the default), or only the move reach outside
    /// the frame ([`TransformReach::MoveOnly`]), where a plain press moves the box and reaches
    /// [`TransformOverlayOutput::edits`] as a [`TransformEdit::Box`]; every other press is the host's, and the box has
    /// no menu. [`TransformReach::Shown`] only draws the box: every press and key is the host's.
    #[must_use]
    pub fn reach(mut self, reach: TransformReach) -> Self {
        self.reach = reach;
        self
    }

    /// Where a press outside the box rotates it: anywhere outside (the default, Free Transform), or only near its
    /// sides ([`RotateZone::Border`]). The strips of [`TransformReach::RotateOnly`] turn it under either.
    #[must_use]
    pub fn rotate_zone(mut self, zone: RotateZone) -> Self {
        self.rotate_zone = zone;
        self
    }

    /// Limit pointer-opened context menus to `pixels` device-screen pixels outside the box.
    /// A farther secondary release belongs to the box and reports
    /// [`ApplyBy::SecondaryClickOutside`] without opening a menu. Inside clicks, keyboard menus,
    /// other reaches and Warp are unchanged. The default is unlimited; invalid reaches keep that default.
    #[must_use]
    pub fn context_menu_reach(mut self, pixels: f32) -> Self {
        self.context_menu_reach = (pixels.is_finite() && pixels >= 0.0).then_some(pixels);
        self
    }

    /// Where the rotate pointer shows over the outside in [`RotateZone::Outside`]
    /// ([`TransformBox::rotate_pointer_reach`]): within `reach` of the box's upright screen bounds, or anywhere with ⌘
    /// (Ctrl off macOS) or Shift held, and the arrow beyond. `None` (the default): near the corners only.
    #[must_use]
    pub fn rotate_pointer_reach(mut self, reach: Option<BoundsReach>) -> Self {
        self.rotate_pointer_reach = reach;
        self
    }

    /// Measured zones for the box in screen points, in place of the shared ones: [`TransformBox::control_bands`] with
    /// the `inside`, `outside`, `corner` and `rotate` of `zones`, and [`TransformBox::control_handles`] and
    /// [`TransformBox::control_corners`] with its `handles`. For a rectangular box, as at the start of a drag.
    /// The box takes them only with [`RotateZone::Outside`] (the default) or [`RotateZone::Band`]; with
    /// [`RotateZone::Border`], [`RotateZone::Knob`] or [`RotateZone::Handle`], or in a reach that is not the whole box,
    /// all of them, `handles` too, are dropped and the box keeps the shared zones. With [`RotateZone::Outside`] `rotate`
    /// is not read; with [`RotateZone::Band`] it must be greater than `outside`, or they are dropped as well.
    #[must_use]
    pub fn control_bands(mut self, zones: ControlZones) -> Self {
        self.control_bands = Some(zones);
        self
    }

    /// The app's own box rules in place of [`TransformSession::box_rules`]: a 45° rotate step, a Move tool's rules.
    /// The session's mode and what it allows still win.
    #[must_use]
    pub fn rules(mut self, rules: BoxRules) -> Self {
        self.rules = Some(rules);
        self
    }

    /// The modifiers every test reads in place of the pointer's (a touch host's sticky modifiers).
    #[must_use]
    pub fn mods(mut self, mods: Option<Mods>) -> Self {
        self.mods = mods;
        self
    }

    /// Shows the box at `rect`, the canvas body's rect (Box phase); in the Warp phase returns an empty output.
    pub fn show_at(self, ui: &mut Ui, rect: Rect) -> TransformOverlayOutput<W> {
        let session = self.session;
        let mut out =
            TransformOverlayOutput { edits: Vec::new(), apply: None, discard: false, picked: None, held: None, snapped: Vec::new(), menu_row: None };
        if session.phase() == TransformPhase::Warp {
            return out;
        }
        let mut rules = self.rules.unwrap_or_else(|| session.box_rules(self.settings));
        // The session's mode and what it allows win over the app's rules.
        rules.mode = session.current_mode();
        rules.allow = session.allows();
        let mut tbox = TransformBox::new(self.label.clone(), Bind::given(*session.state()), session.rect(), session.skew_v())
            .rules(rules)
            .held_reading(session.reading_at_rest())
            .reference_point(session.reference_point())
            .reach(self.reach)
            .rotate_zone(self.rotate_zone)
            .reference_point_pointer(self.reference_point_pointer)
            .inside_arrow_pointer(self.inside_arrow_pointer)
            .own_context_menu(self.reach == TransformReach::Box)
            .snapped_by_tool()
            .id_source(self.id);
        if let Some(mods) = self.mods {
            tbox = tbox.mods(mods);
        }
        if let Some(reach) = self.rotate_pointer_reach {
            tbox = tbox.rotate_pointer_reach(reach);
        }
        if let Some(zones) = self.control_bands {
            tbox = tbox
                .control_bands(zones.inside, zones.outside, zones.corner, zones.rotate)
                .control_handles(zones.handles)
                .control_corners(zones.handles);
        }
        let shown = tbox.show_at(ui, rect);
        out.edits.extend(shown.edit.events.iter().cloned().map(TransformEdit::Box));
        out.apply = shown.apply;
        out.discard = shown.discard;
        out.picked = shown.picked;
        out.held = shown.held;
        out.snapped = shown.snapped;
        if self.reach != TransformReach::Box {
            return out;
        }
        if let Some(at) = self.context_menu_reach.and_then(|pixels| far_context_click(ui, &shown.edit.response, session, pixels)) {
            out.apply = Some(ApplyBy::SecondaryClickOutside { at });
            return out;
        }
        let words = Env::of(ui).words::<TransformMenuWords>();
        let entries = splice_rows(session.menu(&words), self.menu_rows);
        let mut menu = Menu::context(self.label, &shown.edit.response);
        if session.has_placement_menu() {
            menu = menu.side(Side::Above);
        }
        if let Some(choice) = menu.pick(ui, &entries).picked {
            report_choice(choice, self.menu_rows, &mut out);
        }
        out
    }
}

/// Reports a pick in the box's menu: a mode, Warp or a preset as its edit, the app's row as its value, Place as
/// [`ApplyBy::Menu`] and Cancel as a discard.
fn report_choice<W>(choice: TransformChoice, rows: &[Entry<String>], out: &mut TransformOverlayOutput<W>) {
    match choice {
        TransformChoice::Mode(mode) => out.edits.push(TransformEdit::Mode(mode)),
        TransformChoice::Warp => out.edits.push(TransformEdit::WarpRequested),
        TransformChoice::Preset(preset) => out.edits.push(TransformEdit::Preset(preset)),
        TransformChoice::Row(i) => out.menu_row = rows.get(i).and_then(|row| row.value().cloned()),
        TransformChoice::Place => out.apply = Some(ApplyBy::Menu),
        TransformChoice::Cancel => out.discard = true,
        // The Warp phase's rows, and the ones always disabled: the overlay shows its menu only in the Box phase,
        // where none of them can be picked.
        TransformChoice::RotateObject
        | TransformChoice::SplitWarpHorizontally
        | TransformChoice::SplitWarpVertically
        | TransformChoice::SplitWarpCrosswise
        | TransformChoice::RemoveWarpSplit
        | TransformChoice::ConvertWarpAnchorPoint
        | TransformChoice::ToggleGuides => {}
    }
}

/// Keep the context press owned by the box, but do not attach its menu on a distant release.
/// The framework pointer frame contains events only in their input pass, including on a rerun.
fn far_context_click<W: TransformWarp>(
    ui: &Ui,
    response: &egui::Response,
    session: &TransformSession<W>,
    pixels: f32,
) -> Option<craft_behavior::kurbo::Point> {
    let at = Opener::context_release_at(response)?;
    let env = Env::of(ui);
    let space = canvas_space(&env.view())?;
    let doc_at = space.view.to_doc(at);
    if session.state().contains(doc_at) || !space.pixels_per_point.is_finite() || space.pixels_per_point <= 0.0 {
        return None;
    }
    let quad = session.quad().map(|point| {
        let screen = space.view.to_screen(point);
        craft_behavior::kurbo::Point::new(f64::from(screen.x), f64::from(screen.y))
    });
    let distance = super::transform_box::border_distance(&quad, at) * space.pixels_per_point;
    (distance.is_finite() && distance > pixels).then_some(doc_at)
}

/// `entries` (the session's menu) with the app's `rows` as their own group before Rotate Object: the separator after
/// Toggle Guides comes before them and one more after them. Row `i` picks as [`TransformChoice::Row`]`(i)`.
fn splice_rows(mut entries: Vec<Entry<TransformChoice>>, rows: &[Entry<String>]) -> Vec<Entry<TransformChoice>> {
    if rows.is_empty() {
        return entries;
    }
    let app_rows = rows.iter().enumerate().map(|(i, row)| {
        if row.is_separator() {
            return Entry::separator();
        }
        if row.is_heading() {
            return Entry::heading(row.label().clone());
        }
        let entry = Entry::new(TransformChoice::Row(i), row.label().clone()).checked(row.is_checked()).enabled(row.is_enabled());
        match row.why_disabled() {
            Some(reason) => entry.disabled_reason(reason.clone()),
            None => entry,
        }
    });
    match entries.iter().position(|entry| entry.value() == Some(&TransformChoice::RotateObject)) {
        Some(at) => {
            entries.splice(at..at, app_rows.chain(std::iter::once(Entry::separator())));
        }
        None => entries.extend(std::iter::once(Entry::separator()).chain(app_rows)),
    }
    entries
}

/// The canvas tool while a session is open. Presses are the box's parts', so the tool ignores them. In the Box phase
/// the box holds the canvas's keys (Enter, Escape and the arrows reach it first, `KeyUse::session`); in the Warp
/// phase, where no box is shown, Enter applies and Escape discards through the tool. The snap lines the overlay
/// reported in this pass's canvas body reach the host through the tool, which draws and reports them.
pub struct TransformTool<'a, W> {
    session: &'a TransformSession<W>,
    snapped: Vec<SnapLine>,
    apply: bool,
    discard: bool,
}

impl<'a, W: TransformWarp> TransformTool<'a, W> {
    /// The tool of `session` for this pass. `snapped` is what [`TransformOverlay::show_at`] reported in this pass's
    /// canvas body ([`TransformOverlayOutput::snapped`]); empty when the body showed no box (the Warp phase).
    pub fn new(session: &'a TransformSession<W>, snapped: Vec<SnapLine>) -> Self {
        Self { session, snapped, apply: false, discard: false }
    }

    /// What the keys asked for since the last call: whether to apply the session and whether to discard it.
    pub fn take_keys(&mut self) -> (bool, bool) {
        (std::mem::take(&mut self.apply), std::mem::take(&mut self.discard))
    }
}

impl<W: TransformWarp> CanvasTool for TransformTool<'_, W> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        cx.add_snapped(self.snapped.iter().cloned());
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        if self.session.phase() != TransformPhase::Warp {
            return false;
        }
        match key {
            ToolKey::Submit => self.apply = true,
            ToolKey::Cancel => self.discard = true,
            _ => return false,
        }
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Transform fields of the options bar")
    }
}
