//! `Dialog` (16.5): `DialogFrame`'s chrome on an egui layer: modal or modeless, movable by its header, with a
//! focus trap, placement and size remembered under a `SaveKey`.

use super::frame::{self, DialogOutput, FOOTER, FooterCx, FooterFn, FooterHooks, HEADER, REGION_GAP, SIDE_BUTTONS};
use crate::contract::Remember as _;
use crate::contract::overlay::{DragBounds, FloatPlace, Outside, OverlayFit, Place, ResizeEdges, UnfocusedEscape};
use crate::contract::{
    Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, DragBand, FooterPlace, FooterRegion, Gap, HeaderRegion, Mount, Overlay,
    Pad, Props as _, Role, SaveKey, Show as _, ShowContainer as _,
};
use crate::edit::outer::{self, OuterEnd};
use crate::notices::{Notice, NoticeLayout};
use crate::runtime::access::Access;
use crate::runtime::env::{Env, Label};
use crate::runtime::focus::Initial;
use crate::runtime::memory::sub;
use crate::runtime::overlay::{self, Backdrop, CloseReason, Rank};
use crate::runtime::windows::{self, WindowHost};
use crate::runtime::words::CommonWords;
use crate::sections::{DialogRole, FooterButton};
use crate::style::{ComponentStyle, StyleCx};
use craft_behavior::{CancelRule, Metrics, Sense};
use craft_theme::variant::Tone;
use egui::{Align2, Context, Id, Pos2, Rangef, Rect, Response, Ui, Vec2, ViewportId};

/// The least size a resize leaves a `Dialog::new` at, room for its title band and a footer of two buttons;
/// `.overlay(|o| o.min_size(..))` sets another.
const LEAST: Vec2 = Vec2::new(240.0, 120.0);

/// The layer of a `Dialog::new`: sized from its content up to the dialog share of the window, with grips on its sides
/// and bottom; the top strip stays the move band. A remembered size is fitted to the room it opens in, so a dialog
/// enlarged in a big window does not run past the edge of a smaller one.
fn default_overlay() -> Overlay {
    Overlay::dialog()
        .resize_edges(ResizeEdges::LEFT.union(ResizeEdges::RIGHT).union(ResizeEdges::BOTTOM))
        .min_size(LEAST)
        .fit_saved_layer_size_to_room(true)
}

/// The style of a dialog: the surface and padding come from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DialogStyle {
    /// Padding, on top of the container's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
}

type GuardFn<'a> = Box<dyn FnMut(&FooterButton, &mut BodyCx<'_>) -> bool + 'a>;

type OnPickFn<'a> = Box<dyn FnMut(&FooterButton, &mut BodyCx<'_>) + 'a>;

type SettleFn<'a> = Box<dyn FnMut(&mut BodyCx<'_>, &mut [FooterButton]) + 'a>;

type RefusalFn<'a> = Box<dyn FnMut() -> Option<Label> + 'a>;

/// Where dialogs open unless the caller chooses a viewport explicitly. Setting this in `RootEnv::values`
/// also applies to dialogs built by patterns and prompts. A narrower scope can restore the layer default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum DialogPlacement {
    /// On a layer inside the current window.
    #[default]
    Layer,
    /// In a window of its own where available, with the same fallback layer as [`Dialog::viewport`].
    Viewport,
}

/// Where a dialog's buttons stand. Wherever they stand, the dialog shows them: their roles, the platform's order,
/// Enter and Escape, access keys, the close guard and `on_pick` are the dialog's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ButtonPlace {
    /// Across the dialog's foot, in a row at the end edge.
    #[default]
    Foot,
    /// In a column at the end edge, beside the whole body and at its top: `Accept`, `Cancel`, then the others, each as
    /// wide as the widest, with the footer content under them.
    Side,
    /// In a column at the cell the body keeps for them with a `FooterSlot`, as wide as the cell: the Color Picker's
    /// buttons above its second field group. The body shows exactly one slot.
    Body,
}

/// A dialog on a layer or in its own window ([`DialogPlacement`]). By default it opens in the middle of the window,
/// moves by its title band, scrolls its body when the window is smaller and traps the keyboard focus while open.
///
/// - Open state: bound with [`opened`](Dialog::opened) to the app's value or the host's entry, else kept in a
///   session slot that starts open. The close action, Escape and `BodyCx::request_close` write `false`.
/// - Placement and size: saved across runs under [`remember`](Dialog::remember); a resizable dialog also saves the
///   size the user left it at.
/// - A modal dialog blocks input below it in every window; a press outside nudges it (a short damped shake, or two
///   accent edge flashes under reduced motion) and changes nothing else.
/// - A refusal ([`refusal`](Dialog::refusal)) shows as a bad-tone notice under the body, above the footer.
/// - Escape closes a modal dialog, and a modeless one with a footer; a modeless tool window without one ignores it.
///   A modeless dialog closes on Escape while the focus is inside it; with [`unfocused_escape`](Dialog::unfocused_escape)
///   also while nothing has the focus, ahead of the window's commands bound to Escape.
/// - Focus starts on the body's first text or number field, else on the default button, else nowhere.
/// - A [`title_note`](Dialog::title_note) runs on after the title in muted text ("· 3 comments selected"), and is
///   dropped before the title elides.
/// - A [`title_room`](Dialog::title_room) keeps room in the title row, left of the close action, for one control the
///   body shows there through [`Dialog::title_slot`] (a preferences window's search field); its Tab stop comes
///   before the close action's.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct Dialog<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    footer: Option<FooterFn<'a>>,
    /// Lets the host refuse the close of a picked button: `allows` gets every picked button but `Cancel`
    /// and the dialog's body context, so a host reads its kept state, and returns whether a button that closes the
    /// dialog may. It is not the place to act on a pick (see `on_pick`). On `false` the dialog stays open, with `DialogOutput::picked` still reporting the pick; the host shows why. A button marked `stays_open` never closes, whatever it returns.
    #[prop(boxed = "FnMut(&FooterButton, &mut BodyCx<'_>) -> bool + 'a", name = "close_guard")]
    guard: Option<GuardFn<'a>>,
    /// Sets the buttons' state each pass: `settle` gets the dialog's body context and the buttons when the footer is
    /// shown, after the body ran, so a button's `enabled` can follow what the body wrote in the same pass (through
    /// `BodyCx::memory`, say). Enter's routing is decided from the buttons given to `buttons`.
    #[prop(boxed = "FnMut(&mut BodyCx<'_>, &mut [FooterButton]) + 'a", name = "settle_buttons")]
    settle: Option<SettleFn<'a>>,
    /// Acts on a picked footer button in the footer step, before the close is decided: `act` gets the button and the
    /// dialog's body context. `ResetFooter::install` sets it.
    #[prop(boxed = "FnMut(&FooterButton, &mut BodyCx<'_>) + 'a", name = "on_pick")]
    on_pick: Option<OnPickFn<'a>>,
    buttons: Vec<FooterButton>,
    button_row_spacing: Option<(Pad, Gap)>,
    /// Whether Enter closes the dialog as its OK.
    enter: bool,
    /// Whether the title row has a close action.
    #[prop]
    closable: bool,
    /// Where the buttons stand.
    place: ButtonPlace,
    /// A muted note after the title.
    #[prop(into)]
    title_note: Option<Label>,
    /// Keeps room this many points wide in the title row, between the title and the close action, for one control
    /// the body shows there through [`Dialog::title_slot`]. On a narrow row the title elides first. A dialog whose
    /// title the OS title bar shows draws no title row and keeps no room: the body shows the control in its own flow
    /// then. Zero keeps none.
    #[prop(quantity = "points, the room's width")]
    title_room: f32,
    /// An icon of the catalog before the title, in the accent ink (a lock before "Password required").
    #[prop]
    title_icon: Option<craft_behavior::IconId>,
    /// While the body reports its fields unchanged ([`Dialog::report_changed`]), a Close button stands in place of the
    /// OK and Cancel pair.
    #[prop]
    close_unchanged: bool,
    closed: Option<CloseReason>,
    picked: Option<usize>,
    /// The body ran in this pass: the header region marks it.
    body_shown: bool,
    alert: bool,
    /// Shows only the content, for a window of its own ([`bare`](Dialog::bare)).
    bare: bool,
    /// Shows the label `reason` gives as an inline bad-tone notice in the body-end hook, above the footer: the one
    /// display of a held answer's refusal. The closure is called in that hook in every run that shows it, after the
    /// body ran, so a notice never trails an edit by a pass; `None` shows no notice.
    #[prop(boxed = "FnMut() -> Option<Label> + 'a")]
    refusal: Option<RefusalFn<'a>>,
}

impl<'a> Dialog<'a> {
    /// A modal dialog titled `title`, with a close action; it moves by its title band, and edge grips resize it from
    /// the size its content gives until `resizable(false)` says not.
    pub fn new(title: impl Into<Label>) -> Self {
        let overlay = default_overlay();
        Dialog::on(title, overlay, HEADER.band(DragBand::Move))
    }

    /// A prompt titled `title`: a dialog centred with its content capped and not remembered. It moves by its title band,
    /// as every dialog does, so it can be moved off what the user needs to see while answering it.
    pub fn prompt(title: impl Into<Label>) -> Self {
        Dialog::on(title, Overlay::dialog().resizable(false), HEADER.band(DragBand::Move))
    }

    fn on(title: impl Into<Label>, overlay: Overlay, header: HeaderRegion) -> Self {
        // The dialog is an instance of the application scope, so its edit commands reach it while a modal layer blocks the
        // application's own.
        let props = frame::chrome_props().mount(Mount::Layer(overlay)).header(header).command_scope(crate::runtime::commands::CommandScope::APP);
        Dialog {
            common: Common::new(),
            props,
            open: None,
            footer: None,
            guard: None,
            on_pick: None,
            settle: None,
            buttons: Vec::new(),
            button_row_spacing: None,
            enter: false,
            closable: true,
            place: ButtonPlace::Foot,
            title_note: None,
            title_room: 0.0,
            title_icon: None,
            close_unchanged: false,
            closed: None,
            picked: None,
            body_shown: false,
            alert: false,
            bare: false,
            refusal: None,
        }
        .label(title)
    }

    /// Changes the layer the dialog shows in, for the settings without a setter of their own: the size a resizable
    /// dialog has until the user resizes it (`Overlay::size`) and the least it may be resized to (`Overlay::min_size`).
    #[must_use]
    pub fn overlay(self, change: impl FnOnce(Overlay) -> Overlay) -> Self {
        let footer = self.props.footer.is_some();
        self.map_overlay(|overlay| escape_rule(change(overlay), footer))
    }

    /// Leaves this dialog open when it owns Escape.
    pub(super) fn ignore_escape(self) -> Self {
        self.map_overlay(|mut overlay| {
            overlay.focus = overlay.focus.cancel(CancelRule::Ignore);
            overlay
        })
    }

    fn map_overlay(mut self, change: impl FnOnce(Overlay) -> Overlay) -> Self {
        self.props.restore_layer();
        self.props = match std::mem::take(&mut self.props.mount) {
            Mount::Layer(overlay) => self.props.mount(Mount::Layer(change(overlay))),
            Mount::Viewport { fallback, spec } => self.props.mount(Mount::Viewport { fallback: change(fallback), spec }),
            _ => self.props.mount(Mount::Layer(change(default_overlay()))),
        };
        self
    }

    /// Shows only the dialog's content in the flow of its parent: the body, its refusal notice and the buttons, without
    /// the surface, the title row or the close action. For a dialog in a window of its own, which has those
    /// (`DialogHost::run_windowed`). Escape still cancels and Enter still answers, through a dialog focus scope. Enter
    /// answers through an enabled `Accept` button only: without one, [`close_on_enter`](Dialog::close_on_enter) has no
    /// overlay to close and Enter does nothing; the window's close action stays. Call it last:
    /// [`overlay`](Dialog::overlay) and [`viewport`](Dialog::viewport) mount the dialog again.
    #[must_use]
    pub fn bare(mut self) -> Self {
        self.bare = true;
        if let Mount::Layer(overlay) | Mount::Viewport { fallback: overlay, .. } = &self.props.mount {
            self.props.focus = crate::runtime::focus::FocusPolicy {
                initial: overlay.focus.initial,
                escape_keeps_typing: overlay.focus.escape_keeps_typing,
                escape_leaves_fields: overlay.focus.escape_leaves_fields,
                holds_edits: overlay.focus.holds_edits,
                ..crate::runtime::focus::FocusPolicy::DIALOG
            };
        }
        self.props.mount = Mount::Inline;
        self.props.surface = None;
        self.props.pad = Pad::None;
        self.props.header = Some(HeaderRegion::new());
        // An inline container closes on Escape only with an open state; the layer kept one of its own.
        if self.open.is_none() {
            self.open = Some(Bind::kept());
        }
        self
    }

    /// Shows the dialog in its own OS window, with the layer it has so far as the fallback where windows are
    /// unavailable. Call it after the settings that shape that layer, or before: later settings shape the fallback.
    #[must_use]
    pub fn viewport(self) -> Self {
        self.request_viewport(None)
    }

    /// [`viewport`](Self::viewport), with the OS window opening as `spec` says. The last explicit spec wins.
    #[must_use]
    pub fn viewport_with(self, spec: windows::WindowSpec) -> Self {
        self.request_viewport(Some(spec))
    }

    fn request_viewport(mut self, spec: Option<windows::WindowSpec>) -> Self {
        self.props.restore_layer();
        self.props.mount = match std::mem::take(&mut self.props.mount) {
            Mount::Layer(layer) => Mount::Viewport { fallback: layer.window_from_content(), spec },
            Mount::Viewport { fallback, spec: current } => Mount::Viewport { fallback, spec: spec.or(current) },
            explicit => explicit,
        };
        self
    }

    /// A window of the app rather than a dialog: the body fills the window edge to edge, unpadded, and where the dialog
    /// stands in an OS window of its own with the OS's frame, the OS title bar stands for its title row
    /// (`HeaderRegion::os_title`). As a layer it keeps the title row.
    #[must_use]
    pub fn fills_os_window(mut self) -> Self {
        self.props.pad = Pad::None;
        self.props.header = self.props.header.map(|header| header.os_title(true));
        self
    }

    /// Whether a rule and the region gap under it separate the title row from the body (on by default): off for a body
    /// whose own first row heads it at once, such as a row of tabs.
    #[must_use]
    pub fn title_rule(mut self, on: bool) -> Self {
        self.props.header = self.props.header.map(|header| header.rule(on).gap(if on { REGION_GAP } else { Gap::None }));
        self
    }

    /// A tool window: no modal layer and no backdrop; its edits are the app's normal edits.
    #[must_use]
    pub fn modeless(self) -> Self {
        self.overlay(Overlay::modeless)
    }

    /// Whose an Escape pressed while nothing has the focus is while the dialog is on top: the window's
    /// ([`UnfocusedEscape::Window`], the default), so a modeless dialog closes on Escape only while the focus is inside
    /// it, or the dialog's ([`UnfocusedEscape::Layer`]), so it closes ahead of the window's commands bound to Escape
    /// and of every other reader of the window's Escape. For a modeless dialog on top of the window that the window's
    /// Escape answers, as one that offers itself at start-up before the user clicked into it. A modal dialog owns that
    /// Escape either way; a modeless tool window without a footer ignores Escape either way.
    #[must_use]
    pub fn unfocused_escape(self, escape: UnfocusedEscape) -> Self {
        self.overlay(|mut overlay| {
            overlay.dismiss = overlay.dismiss.unfocused_escape(escape);
            overlay
        })
    }

    /// How much of the dialog stays inside the window when the user moves it by its title band: the whole dialog
    /// ([`DragBounds::Inside`], the default), or only a strip of its title ([`DragBounds::TitleVisible`]), so a dialog
    /// that previews its change in the document behind it moves mostly aside and is taken back by its title.
    #[must_use]
    pub fn drag_bounds(self, bounds: DragBounds) -> Self {
        self.overlay(|overlay| overlay.drag_bounds(bounds))
    }

    /// What is drawn behind a modal dialog.
    #[must_use]
    pub fn backdrop(self, backdrop: Backdrop) -> Self {
        self.overlay(|mut overlay| {
            if overlay.rank.is_modal() {
                overlay.rank = Rank::modal(backdrop);
            }
            overlay
        })
    }

    /// Whether edge grips resize the dialog. A `Dialog::new` starts with grips on its sides and bottom and a least size
    /// of 240x120; on puts grips on every edge, drops that default least size (a least size set with `overlay` stays)
    /// and keeps the size the user leaves it at, saved with `remember`. A dialog shown in the window as a
    /// layer, with no size or position from its caller, opens from its content, up to the share of the window's height
    /// every dialog is capped at; the user may resize it past that. In an OS window of its own
    /// ([`viewport`](Self::viewport)), with no size or position from its caller, it opens at its content's size, which
    /// is the least size the user may resize the window to; a size from its caller opens it at that size, with the
    /// overlay's least size. Off, the dialog keeps the size its content gives, and a `Dialog::new` does not restore a
    /// size saved while it had grips, only its saved position.
    #[must_use]
    pub fn resizable(self, on: bool) -> Self {
        let fit = if on { OverlayFit::Resizable } else { Overlay::dialog().fit };
        self.overlay(|mut overlay| {
            // The default least size belongs to the default grips alone: with grips on every edge a dialog has the least
            // size it had before (none), and a dialog without grips would be widened by it when small.
            if overlay.size_limits.min == LEAST {
                overlay.size_limits.min = Vec2::ZERO;
            }
            overlay.resizable(on).fit(fit)
        })
    }

    /// The size a resizable dialog's body has until the user resizes the dialog, its title and footer around it
    /// (`Overlay::body_size`): for a body that fills its room (a split area), which gives the dialog no size of its own.
    /// The size the user leaves it at is saved and wins, as for every resizable dialog.
    #[must_use]
    // design: allow[props/point-size](the host's first size for a body that fills its room and has none of its own)
    pub fn default_body_size(self, size: Vec2) -> Self {
        self.overlay(|overlay| overlay.body_size(size))
    }

    /// What takes the keyboard focus when the dialog opens.
    #[must_use]
    pub fn initial_focus(self, initial: Initial) -> Self {
        self.overlay(|overlay| {
            let focus = overlay.focus.initial(initial);
            overlay.focus(focus)
        })
    }

    /// Whether Escape keeps the typing in the focused field: the field commits its draft and the dialog closes. Off
    /// (the default), one Escape cancels the typing with the dialog. For a dialog that applies its fields as they
    /// change, where the dialog's Escape takes nothing back (`FocusPolicy::escape_keeps_typing`).
    #[must_use]
    pub fn escape_keeps_typing(self, on: bool) -> Self {
        self.overlay(|overlay| {
            let focus = overlay.focus.escape_keeps_typing(on);
            overlay.focus(focus)
        })
    }

    /// Whether Escape in a focused text field of the dialog leaves the field first: the field reverts its typing and
    /// gives up the focus, the dialog stays open, and the next Escape closes it. Off (the default), the field keeps the
    /// focus and an Escape it does not take for its typing closes the dialog. For a tool window whose fields the user
    /// steps out of by Escape (`FocusPolicy::escape_leaves_fields`).
    #[must_use]
    pub fn escape_leaves_fields(self, on: bool) -> Self {
        self.overlay(|overlay| {
            let focus = overlay.focus.escape_leaves_fields(on);
            overlay.focus(focus)
        })
    }

    /// The dialog holds its rows' values until OK (a form's draft): one Escape cancels the typing with the dialog, also
    /// when it is modeless, as in a modal one (`FocusPolicy::holds_edits`). Off (the default), a modeless dialog's field
    /// takes the first Escape back, since a tool window's edits are the app's.
    #[must_use]
    pub fn holds_edits(self, on: bool) -> Self {
        self.overlay(|overlay| {
            let focus = overlay.focus.holds_edits(on);
            overlay.focus(focus)
        })
    }

    /// Where the dialog first opens, as a screen position of its `corner`; the middle of the window without it. A saved
    /// placement comes first.
    #[must_use]
    pub fn first_place(self, at: Pos2, corner: Align2) -> Self {
        self.overlay(|overlay| overlay.place(Place::Float(FloatPlace::corner_at(at, corner))))
    }

    /// Saves the placement and size under `key`, so a reopened dialog sits where the user left it.
    #[must_use]
    pub fn remember(mut self, key: SaveKey) -> Self {
        self.props = self.props.save(key);
        self
    }

    /// Whether Enter, pressed with the focus inside and left untaken by the focused part, is the OK of the dialog.
    /// With an enabled `Accept` button in the footer, Enter activates that button, so a click and Enter take the same
    /// way (`close_guard` included) and `DialogOutput::picked` says so. Without one, Enter closes the dialog with
    /// `CloseReason::Enter`, except in a [`bare`](Dialog::bare) dialog, which has no overlay to close.
    #[must_use]
    pub fn close_on_enter(mut self, on: bool) -> Self {
        self.enter = on;
        self.route_enter()
    }

    /// Sets the overlay's own Enter dismissal for the dialogs whose footer has no default button to take it.
    fn route_enter(self) -> Self {
        let dismiss = self.enter && !self.buttons.iter().any(|button| button.role() == DialogRole::Accept && button.is_enabled());
        self.overlay(|mut overlay| {
            overlay.dismiss = overlay.dismiss.enter(dismiss);
            overlay
        })
    }

    /// Whether the dialog holds one outer gesture over its body's fields, from open to close: the app's `GestureHost`
    /// keeps one undo step for the dialog, named by its title. OK commits it; Cancel, Escape, the close action and the
    /// app closing the dialog take its edits back. The host folds every gesture it handles while the dialog is open
    /// into the step, so it takes effect for a modal dialog only; a modeless dialog holds none.
    #[must_use]
    pub fn outer_gesture(mut self, on: bool) -> Self {
        self.props = self.props.outer_edit(on);
        self
    }

    /// A message box's margins (`Pad::Message`).
    #[must_use]
    pub(super) fn message_margins(mut self) -> Self {
        self.props = self.props.pad(crate::contract::Pad::Message);
        self
    }

    /// The larger frame margin.
    #[must_use]
    pub fn roomy(mut self, on: bool) -> Self {
        self.props = self.props.pad(if on { crate::contract::Pad::Roomy } else { crate::contract::Pad::Dialog });
        self
    }

    /// A message prompt's width: at least a paragraph's line wide (`size.dialog.wrap`), its sentences breaking at
    /// the message line (`size.dialog.message`), so a short message keeps a narrow prompt and a longer sentence stays
    /// on one line up to the message line. `Prompt` takes it under `PromptLook::Message`; a prompt of its own build
    /// (`Dialog::prompt`) takes it there too.
    #[must_use]
    pub fn message_line(mut self) -> Self {
        self.props = self.props.least_width(crate::contract::LeastWidth::Line).wrap_width(crate::contract::WrapWidth::Message);
        self
    }

    /// Resolves the dialog's frame, body, footer and every layer opened from it through `scope`: a prompt in an app's
    /// brand accent.
    #[must_use]
    pub fn theme(mut self, scope: crate::runtime::env::ThemeScope) -> Self {
        self.props = self.props.theme(scope);
        self
    }

    /// The dialog reports the alert-dialog role instead of the dialog role.
    #[must_use]
    pub(super) fn alert(mut self) -> Self {
        self.alert = true;
        self
    }

    /// The dialog buttons in the footer, in the platform's order for their roles. A click closes the dialog: `Cancel`
    /// as `CloseReason::Requested`, every other role as `CloseReason::Activated` unless the button `stays_open`;
    /// `DialogOutput::picked` says which.
    #[must_use]
    pub fn buttons(mut self, buttons: impl IntoIterator<Item = FooterButton>) -> Self {
        let region = self.footer_region();
        self.props = self.props.footer(region);
        self.buttons = buttons.into_iter().collect();
        self.route_enter()
    }

    /// The footer's content: the closure fills the start of the buttons' line (under the buttons' column with
    /// [`ButtonPlace::Side`] and [`ButtonPlace::Body`]), or a line of its own when there are no buttons.
    #[must_use]
    pub fn footer(mut self, content: impl FnMut(&mut Ui, &mut FooterCx<'_, '_, '_>) + 'a) -> Self {
        let region = self.footer_region();
        self.props = self.props.footer(region);
        self.footer = Some(Box::new(content));
        self.overlay(|overlay| overlay)
    }

    /// Extra space beside and below a row of dialog buttons, and the gap between them.
    /// Only applies to a plain button row across the foot. A footer with leading content
    /// or a column of side buttons keeps its own layout.
    #[must_use]
    pub fn button_row_spacing(mut self, inset: Pad, gap: Gap) -> Self {
        self.button_row_spacing = Some((inset, gap));
        self
    }

    /// Where the buttons and the footer content stand; across the foot by default.
    #[must_use]
    pub fn button_place(mut self, place: ButtonPlace) -> Self {
        self.place = place;
        self.props.end = (place == ButtonPlace::Side).then_some(SIDE_BUTTONS);
        if self.props.footer.is_some() {
            let region = self.footer_region();
            self.props = self.props.footer(region);
        }
        self
    }

    /// Reports from the body whether the dialog's fields differ from the ones it opened with; read by a dialog that
    /// [`close_unchanged`](Dialog::close_unchanged).
    pub fn report_changed(cx: &mut BodyCx<'_>, changed: bool) {
        cx.memory::<Reported>().unchanged = !changed;
    }

    /// The room the title row kept in this pass ([`Dialog::title_room`]), for the body to show its control in; `None`
    /// when the row kept none, as under an OS title bar.
    pub fn title_slot(cx: &mut BodyCx<'_>, ui: &Ui) -> Option<TitleSlot> {
        let pass = ui.ctx().cumulative_pass_nr();
        cx.memory::<KeptRoom>().0.filter(|kept| kept.pass == pass).map(|kept| kept.slot)
    }

    /// The footer region: in the end region's column, in the body's slot, or across the foot.
    fn footer_region(&self) -> FooterRegion {
        match self.place {
            ButtonPlace::Foot => FOOTER,
            ButtonPlace::Side => FooterRegion::new().place(FooterPlace::EndTop),
            ButtonPlace::Body => FooterRegion::new().place(FooterPlace::Body),
        }
    }
}

impl Dialog<'_> {
    /// Whether the dialog is a modeless window, on a layer or in an OS window of its own.
    fn is_modeless(&self) -> bool {
        match &self.props.mount {
            Mount::Layer(overlay) | Mount::Viewport { fallback: overlay, .. } => !overlay.rank.is_modal(),
            _ => false,
        }
    }

    /// A modeless dialog allows edits elsewhere. Holding a gesture would undo those edits on Cancel.
    fn holds_outer_gesture(&self) -> bool {
        self.props.outer_edit && !self.is_modeless()
    }

    /// Keeps the window draggable under a modal dialog: while the dialog is the top layer, each drag area of its
    /// window that the modal covers, less the caption buttons and the dialog itself, gets a [`ModalDragStrip`]. The
    /// dialog is the layer whose body runs, and its rect is the one the layer stack holds.
    fn keep_window_draggable(&self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let Some(dialog) = overlay::drawing_parent(ctx) else { return };
        let host = WindowHost::of(ctx);
        let viewport = host.current();
        // A viewport mount covers the opener's title bar only when it runs on its fallback layer.
        let layer = match &self.props.mount {
            Mount::Layer(layer) => layer,
            Mount::Viewport { fallback, .. } if host.viewport_of(dialog) != Some(viewport) => fallback,
            _ => return,
        };
        // An absorbing backdrop owns presses over the window's title bar too. A drag strip would count
        // as a child of the dialog and turn that part of the backdrop into an inside press.
        if !layer.rank.is_modal() || layer.dismiss.outside == Outside::Absorb || !on_top(ctx, dialog) {
            return;
        }
        let Some(entry) = overlay::entry(ctx, dialog) else { return };
        for (at, strip) in covered_strips(ctx, viewport, entry.rect).into_iter().enumerate() {
            ModalDragStrip::new(strip).id(sub(dialog, ("drag_strip", at))).show(ui, |_, _| {});
        }
    }
}

/// Escape closes a modal dialog, and a modeless one whose footer answers it; a modeless tool window without a footer
/// ignores it.
fn escape_rule(mut overlay: Overlay, footer: bool) -> Overlay {
    let cancel = if overlay.rank.is_modal() || footer { CancelRule::Close } else { CancelRule::Ignore };
    overlay.focus = overlay.focus.cancel(cancel);
    overlay
}

/// Whether the dialog `id` is the layer that takes the keys: no popup of the dialog and no other modal is open above
/// it. Its modal chrome takes no keys, so the strips never hide the dialog from this test.
fn on_top(ctx: &Context, id: Id) -> bool {
    overlay::top(ctx) == Some(id)
}

/// The strips of `viewport`'s window that stay draggable under a modal whose dialog lies at `dialog`: each drag area
/// of the window's last complete pass that one of its own covers hides whole (the modal's cover), less the caption
/// buttons and the dialog, so a dialog moved into the title bar stays in front. A drag area that lies inside another
/// adds no strip. The strips themselves are drag areas no hit covers, so they never count.
fn covered_strips(ctx: &Context, viewport: ViewportId, dialog: Rect) -> Vec<Rect> {
    let Some(regions) = WindowHost::of(ctx).caption_regions(viewport) else { return Vec::new() };
    let covered: Vec<Rect> = regions
        .moves
        .iter()
        .zip(&regions.covers)
        .filter(|(area, covers)| covers.iter().any(|cover| cover.contains_rect(**area)))
        .map(|(area, _)| *area)
        .collect();
    let inside_another = |at: usize, area: Rect| {
        covered.iter().enumerate().any(|(other, wider)| other != at && wider.contains_rect(area) && (!area.contains_rect(*wider) || other < at))
    };
    let kept: Vec<Rect> = regions.buttons.iter().map(|(_, rect)| *rect).chain([dialog]).collect();
    covered.iter().enumerate().filter(|(at, area)| !inside_another(*at, **area)).flat_map(|(_, area)| free_spans(*area, &kept)).collect()
}

/// The parts of the horizontal strip `area` that lie beside every rect of `kept` that meets it.
fn free_spans(area: Rect, kept: &[Rect]) -> Vec<Rect> {
    let mut cuts: Vec<Rangef> = kept
        .iter()
        .filter(|rect| rect.intersects(area))
        .map(|rect| Rangef::new(rect.left().max(area.left()), rect.right().min(area.right())))
        .collect();
    cuts.sort_by(|a, b| a.min.total_cmp(&b.min));
    let mut spans = Vec::new();
    let mut from = area.left();
    for cut in cuts {
        if cut.min > from {
            spans.push(Rect::from_x_y_ranges(Rangef::new(from, cut.min), area.y_range()));
        }
        from = from.max(cut.max);
    }
    if area.right() > from {
        spans.push(Rect::from_x_y_ranges(Rangef::new(from, area.right()), area.y_range()));
    }
    spans
}

/// The style of a modal drag strip: it paints nothing.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "an unpainted strip that only moves the window under a modal dialog")]
#[non_exhaustive]
pub(crate) struct ModalDragStripStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The chrome a modal dialog puts over a drag area of the window it covers, so that the window still moves by it.
/// It sits at the strip on the modal-chrome layer (`Overlay::modal_chrome`), paints nothing, takes no keys and is no
/// Tab stop: a drag moves the window, and a double click acts on it as the title bar does.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub(crate) struct ModalDragStrip {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    rect: Rect,
}

impl ModalDragStrip {
    /// A strip over `rect`, in the coordinates of the window's layers.
    pub(crate) fn new(rect: Rect) -> Self {
        let props =
            ContainerProps::new().pad(Pad::None).mount(Mount::Layer(Overlay::modal_chrome(rect))).header(HeaderRegion::new().band(DragBand::Move));
        ModalDragStrip { common: Common::new(), props, rect }
    }
}

impl Component for ModalDragStrip {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ModalDragStripStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ModalDragStripStyleKey) -> ModalDragStripStyle {
        ModalDragStripStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for ModalDragStrip {
    /// The header is the strip, so the move band covers it. A double click on it acts on the window as one on the
    /// title bar under it does.
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if cx.band_double_pressed() {
            let host = WindowHost::of(ui.ctx());
            let viewport = host.current();
            let setting = windows::shell_of(ui.ctx(), viewport).double_click;
            if let Some(action) = windows::double_click_action(&host.frame(), setting, host.maximized_now(viewport)) {
                host.act(viewport, action);
            }
        }
        ui.set_min_size(self.rect.size());
    }
}

impl Component for Dialog<'_> {
    const ROLE: Role = Role::DIALOG;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::ALERT_DIALOG];
    type Style = DialogStyle;
    type Output = DialogOutput;

    fn style(_: &StyleCx<'_>, _: DialogStyleKey) -> DialogStyle {
        DialogStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        if self.alert {
            access.role(Role::ALERT_DIALOG);
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> DialogOutput {
        let output = DialogOutput { response: cx.response.clone(), closed: self.closed, picked: self.picked };
        // A modeless dialog stands among the floating windows, so the front-to-back report names it: a host's dialog
        // by the host's id, a tool window by its own. A dialog opened inside another layer's body (a tool window shown
        // from a host dialog) is not the host's own dialog, so it keeps its own name.
        if self.is_modeless() && self.closed.is_none() {
            let core = &cx.core;
            let name = if overlay::drawing_parent(&core.ctx).is_none() { overlay::running_dialog(&core.ctx).unwrap_or(core.id) } else { core.id };
            crate::contract::overlay::note_floating_dialog(&core.ctx, name, core.id);
        }
        if self.holds_outer_gesture() {
            // The dialog's answer decides the end: an OK commits, every other close cancels.
            let end = output.result(|| OuterEnd::Commit).map(|answer| answer.ok().unwrap_or(OuterEnd::Cancel));
            let core = &mut cx.core;
            outer::settle(&core.ctx, core.memory, core.id, self.body_shown, end);
        }
        output
    }
}

impl Container for Dialog<'_> {
    /// Only side buttons can move from their column into a row.
    fn footer_reflow_labels(&self) -> Option<Vec<Label>> {
        (self.place == ButtonPlace::Side && !self.buttons.is_empty()).then(|| self.buttons.iter().map(|button| button.label().clone()).collect())
    }

    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        self.open.as_mut().map(Bind::reborrow)
    }

    fn adapt(&mut self, env: &Env) {
        match env.get::<DialogPlacement>() {
            DialogPlacement::Layer => self.props.restore_layer(),
            DialogPlacement::Viewport => self.props.prefer_viewport(),
        }
        frame::adapt_header(&mut self.props, env);
        if self.place != ButtonPlace::Foot || self.footer.is_some() {
            self.button_row_spacing = None;
        }
        if let (Some((inset, _)), Some(footer)) = (self.button_row_spacing, self.props.footer.as_mut()) {
            footer.inset = inset;
        }
    }

    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        self.body_shown = true;
        if self.holds_outer_gesture() {
            // A bare dialog is inline: no layer opens to begin the gesture, and its body may run after it closed.
            if !self.bare {
                outer::keep(ui.ctx(), cx);
            } else if self.open.as_ref().and_then(Bind::value) != Some(&false) {
                outer::keep_inline(ui.ctx(), cx);
            }
        }
        if self.bare {
            return;
        }
        // The control in the title row's room is the body's, but its stop stands here, before the close action's.
        let slot = ui.scope_id().with("title room");
        if self.title_room > 0.0 {
            crate::runtime::focus::reserve_slot(ui.ctx(), slot);
        }
        let room = frame::header_in(
            ui,
            cx,
            frame::close_action(self.closable && frame::close_button(ui.ctx())),
            self.title_note.as_ref(),
            self.title_icon.as_ref(),
            Some(self.props.pad),
            self.title_room,
        );
        let pass = ui.ctx().cumulative_pass_nr();
        cx.memory::<KeptRoom>().0 = room.map(|rect| Kept { pass, slot: TitleSlot { rect, slot } });
        self.keep_window_draggable(ui);
    }

    /// The refusal notice, under the body and above the footer: the reason is read in every run, after the body ran.
    /// Then, in an OS window of its own, the dialogs a host opened over this one.
    fn body_end(&mut self, ui: &mut Ui, _cx: &mut BodyCx<'_>) {
        if let Some(reason) = self.refusal.as_mut().and_then(|reason| reason()) {
            Notice::new(Tone::Bad, reason).layout(NoticeLayout::Inline).show(ui);
        }
        if matches!(self.props.mount, Mount::Viewport { .. }) {
            super::host::show_in_window(ui);
        }
    }

    fn footer(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        // An unchanged dialog has nothing to accept: one Close button answers as the Cancel button would.
        let cancel_at = self.buttons.iter().position(|button| button.role() == DialogRole::Cancel);
        let has_accept = self.buttons.iter().any(|button| button.role() == DialogRole::Accept);
        let close = cancel_at.filter(|_| self.close_unchanged && has_accept && cx.memory::<Reported>().unchanged);
        let closing;
        let held;
        // An Accept waits while a text draft in the dialog does not parse, replayed fields included, as a form dialog's
        // OK does, so a half-typed value is never answered.
        let parses = crate::runtime::focus::open_scope(ui.ctx()).is_none_or(|scope| crate::contract::drafts_parse(ui.ctx(), scope));
        let buttons = if close.is_some() {
            let label = Env::of(ui).words::<CommonWords>().close.clone();
            closing = [FooterButton::new(label, DialogRole::Cancel)];
            &closing[..]
        } else if !parses {
            held = self
                .buttons
                .iter()
                .map(|button| if button.role() == DialogRole::Accept { button.clone().enabled(false) } else { button.clone() })
                .collect::<Vec<_>>();
            &held[..]
        } else {
            &self.buttons[..]
        };
        // Side buttons in a window too short for their column stand in a row.
        let column = match self.place {
            ButtonPlace::Foot => false,
            ButtonPlace::Side => !cx.footer_across(),
            ButtonPlace::Body => true,
        };
        let shown = frame::footer_in(
            ui,
            cx,
            &mut self.footer,
            buttons,
            self.enter,
            frame::FooterHost { picked: &mut self.picked, guard: &mut self.guard, on_pick: &mut self.on_pick, settle: &mut self.settle },
            frame::FooterLayout { column, record_labels: self.place == ButtonPlace::Side, button_gap: self.button_row_spacing.map(|(_, gap)| gap) },
        );
        // Side buttons move between a column and a row, so their fit keys on the labels they showed.
        if self.place == ButtonPlace::Side {
            cx.shown_footer_labels(shown);
        }
        if let (Some(at), Some(0)) = (close, self.picked) {
            self.picked = Some(at);
        }
    }

    fn closed(&mut self, why: CloseReason) {
        self.closed.get_or_insert(why);
    }
}

impl<'a> FooterHooks<'a> for Dialog<'a> {
    fn buttons(self, buttons: impl IntoIterator<Item = FooterButton>) -> Self {
        Dialog::buttons(self, buttons)
    }

    fn settle_buttons<T: FnMut(&mut BodyCx<'_>, &mut [FooterButton]) + 'a>(self, settle: T) -> Self {
        Dialog::settle_buttons(self, settle)
    }

    fn on_pick<T: FnMut(&FooterButton, &mut BodyCx<'_>) + 'a>(self, act: T) -> Self {
        Dialog::on_pick(self, act)
    }

    fn close_guard<T: FnMut(&FooterButton, &mut BodyCx<'_>) -> bool + 'a>(self, allows: T) -> Self {
        Dialog::close_guard(self, allows)
    }
}

/// What the body reported about its fields in this pass.
#[derive(Clone, Copy, Default)]
struct Reported {
    unchanged: bool,
}

/// The room the title row kept for the body's control, and the pass it was kept in.
#[derive(Clone, Copy, Default)]
struct KeptRoom(Option<Kept>);

#[derive(Clone, Copy)]
struct Kept {
    pass: u64,
    slot: TitleSlot,
}

/// The room a dialog's title row keeps for one control of its body ([`Dialog::title_room`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TitleSlot {
    rect: Rect,
    slot: Id,
}

impl TitleSlot {
    /// Where the room stands, in the dialog's layer space.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Runs `add` from the body with the room's rect, clipped to the room, for it to show its control there with
    /// `show_at`, which takes no room in the body's flow. The control's focus stops take the place the title row
    /// reserved for them, before the close action.
    pub fn hold<R>(&self, ui: &mut Ui, add: impl FnOnce(&mut Ui, Rect) -> R) -> R {
        let ctx = ui.ctx().clone();
        let rect = self.rect;
        let clip = ui.clip_rect();
        ui.set_clip_rect(rect);
        let out = crate::runtime::focus::fill_slot(&ctx, self.slot, || add(ui, rect));
        ui.set_clip_rect(clip);
        out
    }
}
