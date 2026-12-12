//! `DialogFrame` (16.5) and the chrome every dialog shell shares: the title row with its close action, the footer
//! region and the footer closure's context.

use super::host::DialogResult;
use crate::contract::{
    BodyCx, Common, Component, Container, ContainerProps, Cx, EndRegion, FooterRegion, Gap, HeaderRegion, HeaderRoom, LeastWidth, Pad, Props as _,
    Role, Scroll, Show as _, ShowContainer as _, WordSetCx as _, WrapWidth,
};
use crate::contract::{NoValue, Outcome};
use crate::primitives::IconSpec;
use crate::runtime::env::Label;
use crate::runtime::overlay::CloseReason;
use crate::sections::{DialogRole, FooterBar, FooterButton, HeaderAction, HeaderStrength, TitleActionLook, TitleAlign, TitleOutput, TitleRow};
use crate::style::Ink;
use crate::style::{ComponentStyle, StyleCx, SurfaceKind};
use craft_behavior::{Metrics, Sense};
use egui::{Response, Ui};

/// What a dialog shell returns: its response, how it closed in this pass, and the footer button that was picked.
#[derive(Debug)]
pub struct DialogOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass: `Escape` is the cancel, `Enter` the OK of `close_on_enter` in a dialog without an enabled
    /// `Accept` button, `Activated` and `Requested` what a footer button asked for (Enter activates the `Accept` button). `None` while it stays open. Reported once for each close.
    pub closed: Option<CloseReason>,
    /// The index, in the order given to `buttons`, of the footer button clicked, or activated by Enter, in this pass.
    pub picked: Option<usize>,
}

impl Outcome for DialogOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    /// A closed dialog runs no pipeline: it neither closed nor picked in this pass.
    fn unshown(response: Response) -> Option<Self> {
        Some(DialogOutput { response, closed: None, picked: None })
    }
}

impl DialogOutput {
    /// The dialog's answer for a [`DialogHost`](super::DialogHost) entry: `Ok(answer())` when it closed as an OK
    /// (Enter or an accepting button), `Cancel` when it closed any other way, `None` while it is open.
    pub fn result<T>(&self, answer: impl FnOnce() -> T) -> Option<DialogResult<T>> {
        match self.closed? {
            CloseReason::Enter | CloseReason::Activated => Some(DialogResult::Ok(answer())),
            _ => Some(DialogResult::Cancel),
        }
    }
}

/// The heading level AccessKit reports for a dialog's title.
const TITLE_LEVEL: usize = 1;

/// What a footer closure reaches: the footer bar's body context, the dialog's, and a request to close the dialog.
pub struct FooterCx<'a, 'b, 'c> {
    bar: &'a mut BodyCx<'b>,
    dialog: &'a mut BodyCx<'c>,
    close: &'a mut Option<CloseReason>,
}

impl<'b, 'c> FooterCx<'_, 'b, 'c> {
    /// The footer bar's body context.
    pub fn bar(&mut self) -> &mut BodyCx<'b> {
        self.bar
    }

    /// The dialog's body context, the one its body closure gets: footer content that edits what the body shows
    /// reads and writes its memory and its bindings through it.
    pub fn dialog(&mut self) -> &mut BodyCx<'c> {
        self.dialog
    }

    /// Asks the dialog to close, as `CloseReason::Requested`: step 15 closes it.
    pub fn request_close(&mut self) {
        self.request_close_as(CloseReason::Requested);
    }

    /// Asks the dialog to close and tells it why: `Activated` for the OK button, `Requested` for Cancel. The first
    /// request of a pass keeps its reason.
    pub fn request_close_as(&mut self, why: CloseReason) {
        self.close.get_or_insert(why);
    }
}

/// The footer closure of a dialog shell.
#[doc(hidden)]
pub type FooterFn<'a> = Box<dyn FnMut(&mut Ui, &mut FooterCx<'_, '_, '_>) + 'a>;

/// The host's answer to a picked button: given the button and the dialog's body context, whether the dialog may
/// close.
pub(crate) type CloseGuard<'a> = Box<dyn FnMut(&FooterButton, &mut BodyCx<'_>) -> bool + 'a>;

/// The host's rule for the enabled state of the buttons: given the dialog's body context and the buttons, it runs
/// when the footer is shown, after the body, so it reads what the body wrote in the same pass.
pub(crate) type ButtonState<'a> = Box<dyn FnMut(&mut BodyCx<'_>, &mut [FooterButton]) + 'a>;

/// What the host of a dialog shell does when a footer button is picked, given the button and the dialog's body
/// context. It acts on the pick (a Reset restores the values) and never decides the close.
pub(crate) type PickHook<'a> = Box<dyn FnMut(&FooterButton, &mut BodyCx<'_>) + 'a>;

/// The footer hooks every dialog shell with buttons takes: the buttons themselves, the rule for their state, the
/// action on a pick and the close guard. `Dialog` and `FullWindowDialog` implement it, so a footer pattern such as
/// `ResetFooter::install` works on either.
pub trait FooterHooks<'a>: Sized {
    /// The footer buttons, in the platform's order for their roles.
    #[must_use]
    fn buttons(self, buttons: impl IntoIterator<Item = FooterButton>) -> Self;

    /// Sets the buttons' state each pass, after the body ran: `settle` gets the body context and the buttons.
    #[must_use]
    fn settle_buttons<T: FnMut(&mut BodyCx<'_>, &mut [FooterButton]) + 'a>(self, settle: T) -> Self;

    /// Acts on a picked footer button in the footer step, before the close is decided: `act` gets the button and the
    /// dialog's body context.
    #[must_use]
    fn on_pick<T: FnMut(&FooterButton, &mut BodyCx<'_>) + 'a>(self, act: T) -> Self;

    /// Lets the host refuse the close of a picked button: `allows` gets every picked button but `Cancel` and the
    /// body context, and returns whether a button that closes the dialog may.
    #[must_use]
    fn close_guard<T: FnMut(&FooterButton, &mut BodyCx<'_>) -> bool + 'a>(self, allows: T) -> Self;
}

/// What the host of a dialog shell decides about its footer buttons, and where the pick goes.
#[doc(hidden)]
pub struct FooterHost<'s, 'a> {
    #[doc(hidden)]
    pub picked: &'s mut Option<usize>,
    #[doc(hidden)]
    pub guard: &'s mut Option<CloseGuard<'a>>,
    #[doc(hidden)]
    pub on_pick: &'s mut Option<PickHook<'a>>,
    #[doc(hidden)]
    pub settle: &'s mut Option<ButtonState<'a>>,
}

/// Where every dialog's title stands in its title row. An app sets it once at its root (`RootEnv::values`); the default
/// is the start edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialogTitleAlign {
    /// At the start edge, a title note running on after it.
    #[default]
    Start,
    /// Centred over the dialog, with no title note: FilmCraft's.
    Centre,
}

/// How every dialog's close x is drawn. An app sets it once at its root (`RootEnv::values`); the default is the bare
/// glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialogCloseLook {
    /// A bare x: a ghost icon button, filled only under the pointer.
    #[default]
    Plain,
    /// An outlined square: the x in an icon button whose edge shows at rest.
    Framed,
}

/// How every dialog's title stands over its body. An app sets it once at its root (`RootEnv::values`); the default
/// is the ruled title row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DialogHeaderLook {
    /// The title row on the dialog's surface, a rule under it inside the padding and the region gap before the body.
    #[default]
    Ruled,
    /// A title bar: the title row on a band of the chrome surface (`surface.chrome`) across the dialog's top, the rule
    /// under it and the row gap before the body: FilmCraft's.
    Band,
    /// A clear title strip flush with the top edge, with a close button in the end corner.
    Flat,
}

/// Applies the app's header look to a stacked dialog header for this pass.
pub(crate) fn adapt_header(props: &mut ContainerProps, env: &crate::runtime::env::Env) {
    if let Some(header) = props.header.as_mut()
        && !header.inline
        && header.fill.is_none()
    {
        let look = env.get::<DialogHeaderLook>();
        header.hide_rule = look == DialogHeaderLook::Flat;
        header.gap = Some(if look == DialogHeaderLook::Band { Gap::Row } else { header_gap(header.rule) });
    }
}

/// The dialog's top padding when its header keeps no separate ruled room.
fn header_padding_y(tokens: &crate::style::UiTokens, pad: Pad) -> f32 {
    if pad == Pad::Message { tokens.tokens().space.pad.message_y } else { crate::contract::pad_of(tokens, pad) }
}

/// Paints the band of a dialog's title bar under [`DialogHeaderLook::Band`] behind the header region `ui` fills: the
/// chrome surface from the dialog's inner edge at the top and the sides, `pad` out from the region, down across the
/// room the header keeps under the row to the header's rule: one `pad` under [`HEADER`]'s `HeaderRoom::Full`, less on
/// a screen too short for it (`BodyCx::header_room`), with as much above the row.
fn title_band(ui: &Ui, pad: Pad, room: Option<f32>) {
    let env = crate::runtime::env::Env::of(ui);
    if env.get::<DialogHeaderLook>() != DialogHeaderLook::Band || ui.is_sizing_pass() {
        return;
    }
    let tokens = &env.tokens;
    let colors = &tokens.color;
    let pad_y = room.unwrap_or_else(|| header_padding_y(tokens, pad));
    let pad = crate::contract::pad_of(tokens, pad);
    let region = ui.max_rect();
    // Inside the dialog's one-point edge, which stays drawn round the band.
    let edge = tokens.stroke.thin;
    let band = egui::Rect::from_min_max(
        egui::pos2(region.min.x - pad + edge, region.min.y - pad_y + edge),
        egui::pos2(region.max.x + pad - edge, region.max.y + pad_y),
    );
    if !band.is_positive() {
        return;
    }
    let radius = tokens.shape.radius.surface;
    let corner = crate::style::UiTokens::corner(radius - edge);
    let fill = crate::style::rgba_color(colors.surface.chrome);
    let rounding = egui::CornerRadius { sw: 0, se: 0, ..corner };
    ui.painter().rect_filled(band, rounding, fill);
}

/// Fills the header region: the title, the muted `note` after it when there is one and, for a closable shell, the
/// close action.
#[doc(hidden)]
pub fn header(ui: &mut Ui, cx: &mut BodyCx<'_>, actions: &[HeaderAction], note: Option<&Label>, icon: Option<&craft_behavior::IconId>) {
    header_in(ui, cx, actions, note, icon, None);
}

/// [`header`], on the title band of [`DialogHeaderLook::Band`] when the app asks for it and the shell is padded by
/// `band`'s tier. The title row is a title bar, as high as its close x's part, so the x stands no farther from the
/// dialog's top edge than from its end edge.
pub(crate) fn header_in(
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    actions: &[HeaderAction],
    note: Option<&Label>,
    icon: Option<&craft_behavior::IconId>,
    band: Option<Pad>,
) {
    let env = crate::runtime::env::Env::of(ui);
    let flat = band.filter(|_| env.get::<DialogHeaderLook>() == DialogHeaderLook::Flat);
    let room = cx.header_room();
    let align = match (flat.is_some(), env.get::<DialogTitleAlign>()) {
        (true, _) | (_, DialogTitleAlign::Centre) => TitleAlign::Centre,
        _ => TitleAlign::Start,
    };
    let look = match (flat.is_some(), env.get::<DialogCloseLook>()) {
        (true, _) => TitleActionLook::CornerClose,
        (_, DialogCloseLook::Framed) => TitleActionLook::Framed,
        _ => TitleActionLook::Plain,
    };
    if let Some(pad) = band {
        title_band(ui, pad, room);
    }
    let mut row = TitleRow::new(cx.label()).strength(HeaderStrength::Heading).level(TITLE_LEVEL).align(align).action_look(look).bar(true);
    if let Some(icon) = icon {
        row = row.icon(IconSpec::svg(icon.clone())).icon_ink(Ink::Accent);
    }
    if let Some(note) = note {
        row = row.note(note.clone());
    }
    let row = row.actions(actions.iter().copied());
    let shown = match flat {
        Some(pad) if !ui.is_sizing_pass() => flat_title(ui, row, pad, room),
        _ => row.show(ui),
    };
    if shown.action == Some(HeaderAction::Close) {
        cx.request_close();
    }
}

/// Shows the title over the dialog's padding while keeping the header's existing layout allocation.
fn flat_title(ui: &mut Ui, row: TitleRow<'_>, pad: Pad, room: Option<f32>) -> TitleOutput {
    let env = crate::runtime::env::Env::of(ui);
    let stroke = env.tokens.stroke.thin;
    let bleed = (crate::contract::pad_of(&env.tokens, pad) - stroke).max(0.0);
    let region = ui.available_rect_before_wrap();
    if !region.is_finite() || !region.is_positive() {
        return row.show(ui);
    }
    let inset = room.unwrap_or_else(|| header_padding_y(&env.tokens, pad));
    let bounds = region.expand2(egui::vec2(bleed, 0.0)).translate(egui::vec2(0.0, stroke - inset));
    row.show_at_in_slot(ui, bounds, region.size())
}

/// Fills the footer region: the caller's content closure in a footer bar, and under it the dialog buttons, whose
/// roles decide the close reason (`Accept` and the other outcomes close as `Activated`, `Cancel` as `Requested`). A
/// button that stays open never closes; `on_pick` acts on every picked button first; `guard` runs for every picked
/// button but Cancel and can refuse the close of one that closes. `settle` may change the buttons' state first. With `enter`, an
/// Enter the focused part left untaken picks the default button, so it takes the way of a click on it, guard included.
#[doc(hidden)]
pub fn footer(ui: &mut Ui, cx: &mut BodyCx<'_>, content: &mut Option<FooterFn<'_>>, buttons: &[FooterButton], enter: bool, host: FooterHost<'_, '_>) {
    let _shown = footer_in(ui, cx, content, buttons, enter, host, FooterLayout::default());
}

/// How [`footer_in`] lays out the buttons: in a `column` beside the body, and whether it returns the labels it showed
/// (`record_labels`, for side buttons whose fit keys on them).
#[derive(Default)]
pub(crate) struct FooterLayout {
    pub column: bool,
    pub record_labels: bool,
}

/// [`footer`], with the buttons in a `column` beside the body when asked: the buttons on top, each as wide as the
/// widest, and the content closure under them. Returns the labels after `settle` when `record_labels` is set.
pub(crate) fn footer_in(
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    content: &mut Option<FooterFn<'_>>,
    buttons: &[FooterButton],
    enter: bool,
    host: FooterHost<'_, '_>,
    layout: FooterLayout,
) -> Vec<Label> {
    let FooterLayout { column, record_labels } = layout;
    let FooterHost { picked, guard, on_pick, settle } = host;
    let mut settled;
    let buttons = match settle.as_mut() {
        Some(settle) => {
            settled = buttons.to_vec();
            settle(cx, &mut settled);
            &settled[..]
        }
        None => buttons,
    };
    let shown = if record_labels { buttons.iter().map(|button| button.label().clone()).collect() } else { Vec::new() };
    let mut close = None;
    let show_content = |ui: &mut Ui, cx: &mut BodyCx<'_>, content: &mut Option<FooterFn<'_>>, close: &mut Option<CloseReason>| {
        if let Some(content) = content.as_mut() {
            // Under side buttons that stand in a row, the content stays stacked as it is under their column.
            let stacked = column || cx.footer_across();
            let bar = if stacked { FooterBar::body().column() } else { FooterBar::body() };
            let bar = bar.id(cx.resolved.id.with("footer content"));
            bar.show(ui, |ui, bar| content(ui, &mut FooterCx { bar, dialog: cx, close }));
        }
    };
    if buttons.is_empty() {
        show_content(ui, cx, content, &mut close);
    } else {
        let mut bar = FooterBar::buttons(buttons.iter().cloned()).id(cx.resolved.id.with("footer buttons")).enter_activates(enter);
        if let Some(key) = cx.resolved.automation_key {
            bar = bar.owner_key(std::sync::Arc::from(key));
        }
        // Side buttons that stand in a row in a short window (`BodyCx::footer_across`) keep their content under them,
        // in the place and scope it has under their column, so its controls keep their state and focus.
        let across = cx.footer_across();
        // Their row stays on one line, so it measures as wide as it stands and is not taken when it does not fit.
        let bar = if across { bar.one_line() } else { bar };
        *picked = if column {
            bar.column().show_footer(ui).picked
        } else if content.is_some() && !across {
            // The content stands at the start of the buttons' line.
            bar.show_footer_leading(ui, |ui, bar| {
                if let Some(content) = content.as_mut() {
                    content(ui, &mut FooterCx { bar, dialog: cx, close: &mut close });
                }
            })
            .0
            .picked
        } else {
            bar.show_footer(ui).picked
        };
        if let Some(at) = *picked {
            if let Some(act) = on_pick.as_mut() {
                act(&buttons[at], cx);
            }
            if buttons[at].role() == DialogRole::Cancel {
                close.get_or_insert(CloseReason::Requested);
            } else {
                let allowed = guard.as_mut().is_none_or(|allows| allows(&buttons[at], cx));
                if buttons[at].closes() && allowed {
                    close.get_or_insert(CloseReason::Activated);
                }
            }
        }
        if column || across {
            show_content(ui, cx, content, &mut close);
        }
    }
    if let Some(why) = close {
        cx.request_close_as(why);
    }
    shown
}

/// Whether dialogs show the close x in their title row (true until an app turns it off).
pub fn close_button(ctx: &egui::Context) -> bool {
    !crate::runtime::memory::with_session(ctx, close_button_id(), |hidden: &mut CloseButtonHidden| hidden.0)
}

/// Turns the close x of every dialog's title row on or off, as an app's look decides; Escape and the footer buttons
/// still close a dialog. Call it every pass or once at start.
pub fn set_close_button(ctx: &egui::Context, on: bool) {
    crate::runtime::memory::with_session(ctx, close_button_id(), |hidden: &mut CloseButtonHidden| hidden.0 = !on);
}

/// The session slot of the app's close-x choice.
fn close_button_id() -> egui::Id {
    crate::runtime::memory::unique(("craft_ui::dialog", "close button"))
}

/// The app turned the dialogs' close x off; the default shows it.
#[derive(Clone, Copy, Default)]
struct CloseButtonHidden(bool);

/// The header actions of a shell: the close action when it has one.
#[doc(hidden)]
pub fn close_action(closable: bool) -> &'static [HeaderAction] {
    if closable { &[HeaderAction::Close] } else { &[] }
}

/// The space between a dialog's regions: under the header's rule, above the footer and beside a column of buttons.
pub(super) const REGION_GAP: Gap = Gap::Section;

/// The configured gap for a title row that draws or reserves space for its rule.
pub(super) const fn header_gap(rule: bool) -> Gap {
    if rule { REGION_GAP } else { Gap::None }
}

/// The header region of a dialog shell: the title row centered between the dialog's top edge and the rule under it, the
/// whole padding above and under it (`HeaderRoom::Full`), so the close x stands as far from the top edge as from the end
/// edge and off the rule by the dialog's padding (photocraft#22763), and the region gap before the body. On a screen too
/// short for the header with that room, the footer, the end region and a control row of the body (`size.control.md`),
/// or the body's own height when shorter, as shown, the title row keeps half the padding above and under it.
#[doc(hidden)]
pub const HEADER: HeaderRegion = HeaderRegion::new().rule(true).room(HeaderRoom::Full).gap(REGION_GAP);

/// The footer region of a shell that has footer content: the region gap above it, and no rule.
#[doc(hidden)]
pub const FOOTER: FooterRegion = FooterRegion::new().gap(REGION_GAP);

/// The end region of a dialog whose buttons stand in a column beside the body, the region gap away from it.
#[doc(hidden)]
pub const SIDE_BUTTONS: EndRegion = EndRegion::new().gap(REGION_GAP);

/// The props every dialog shell starts from: the dialog surface, the dialog header and the dialog width, at least
/// `size.dialog.least` with paragraphs wrapping at `size.dialog.wrap`. A layer scrolls its body vertically unless the
/// body is a collection; a frame in a parent's flow asks for the scroll itself.
pub(crate) fn chrome_props() -> ContainerProps {
    ContainerProps::new().surface(SurfaceKind::Dialog).pad(Pad::Dialog).header(HEADER).least_width(LeastWidth::Dialog).wrap_width(WrapWidth::Dialog)
}

/// The style of a dialog frame: the surface and padding come from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DialogFrameStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The look of a dialog in the flow of its parent: the dialog surface, a title row, the body and a footer. It has no
/// layer, no focus scope and no placement; `Dialog` is the same chrome on an egui layer.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct DialogFrame<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    footer: Option<FooterFn<'a>>,
    /// Whether the title row has a close action; the container closes itself when it is taken.
    #[prop]
    closable: bool,
}

impl<'a> DialogFrame<'a> {
    /// A frame titled `title`.
    pub fn new(title: impl Into<Label>) -> Self {
        DialogFrame { common: Common::new(), props: chrome_props().scroll(Scroll::vertical()), footer: None, closable: false }.label(title)
    }

    /// The larger frame margin.
    #[must_use]
    pub fn roomy(mut self, on: bool) -> Self {
        self.props = self.props.pad(if on { Pad::Roomy } else { Pad::Dialog });
        self
    }

    /// The footer's content: the closure fills a footer bar under the body.
    #[must_use]
    pub fn footer(mut self, content: impl FnMut(&mut Ui, &mut FooterCx<'_, '_, '_>) + 'a) -> Self {
        self.props = self.props.footer(FOOTER);
        self.footer = Some(Box::new(content));
        self
    }
}

impl Component for DialogFrame<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = DialogFrameStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: DialogFrameStyleKey) -> DialogFrameStyle {
        DialogFrameStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for DialogFrame<'_> {
    fn adapt(&mut self, env: &crate::runtime::env::Env) {
        adapt_header(&mut self.props, env);
    }

    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        header_in(ui, cx, close_action(self.closable && close_button(ui.ctx())), None, None, Some(self.props.pad));
    }

    fn footer(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        footer(ui, cx, &mut self.footer, &[], false, FooterHost { picked: &mut None, guard: &mut None, on_pick: &mut None, settle: &mut None });
    }
}
