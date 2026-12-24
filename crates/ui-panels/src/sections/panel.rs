//! `Panel` (16.5): an inline container on the panel surface that fills the room it is given. Its title names it; a
//! titled panel shows it in a `TitleRow` header with optional icon, subtitle and actions. Its body scrolls vertically
//! and an optional footer sits under the body. The panel is one pane for F6.

use super::title_row::{HeaderAction, HeaderCommand, HeaderStrength, MenuRows, TitleRow};
use super::words::SectionWords;
use super::{FooterBar, FooterEdge};
use crate::contract::overlay::Popup;
use crate::contract::{
    Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, FooterRegion, HeaderRegion, LabelScheme, NoValue, Outcome, Pad, PaintUi,
    PastEnd, Props as _, Role, Scroll, Show as _, ShowContainer as _, Sizing, Styled as _, WordSetCx as _,
};
use crate::primitives::{IconSpec, PaintShape, StrokeWidth};
use crate::runtime::env::Label;
use crate::runtime::focus::FocusPolicy;
use crate::runtime::overlay::CloseReason;
use crate::style::{ComponentStyle, Stateful, StyleColor, StyleCx, SurfaceKind, SurfaceLook, UiTokens};
use craft_behavior::{Metrics, Sense};
use egui::{CornerRadius, Id, Rect, Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of a panel: the surface and padding come from the container.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PanelStyle {
    /// Padding, on top of the container's own, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The ring a selected panel shows inside its edge.
    pub ring: StyleColor,
    /// A framed panel's outline: the frame surface's edge. Its corner radius, `shape.radius.panel`, is also the
    /// ring's.
    pub edge: SurfaceLook,
    corners: CornerRadius,
}

/// What a panel reports: its response, the header action taken this pass and how it closed.
#[derive(Debug)]
#[non_exhaustive]
pub struct PanelOutput {
    /// The panel's response.
    pub response: Response,
    /// The header action part taken this pass. The panel runs Close and Menu itself; Float is the host's.
    pub action: Option<HeaderAction>,
    /// How the panel closed in this pass (`Requested` for the close action); `None` while it stays open.
    pub closed: Option<CloseReason>,
}

impl Outcome for PanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The closure that fills the footer bar.
type FooterFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// The closure that shows a control in the room the title row keeps, at the rect it is given.
type TitleRoomFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>, Rect) + 'a>;

/// A panel of a workspace: scrolling body, optional footer, optional title row.
///
/// - Title: names the panel for assistive technology. A docked panel shows no header, since its dock tab names it.
/// - Header: [`titled`](Panel::titled) or [`band`](Panel::band) shows the title in a header, with the optional icon,
///   note and subtitle, the commands in `commands` and the actions in `actions`; without a header these show nowhere. The Menu
///   action opens the rows given to `menu` under the title row; Close asks the panel to close, which hides its body
///   until the host stops showing it (bind the state with `opened` to keep it); Float is reported in
///   `PanelOutput::action` for the host.
/// - Title room: [`title_room`](Panel::title_room) keeps room in the title row, before the commands and actions, for
///   one control the caller shows there with `show_at` (a strip of tabs); the title elides before the room narrows.
/// - Strip: the closure given to `strip` fills a band under the title row (or at the top edge) that stays put while
///   the body scrolls.
/// - Body: scrolls vertically; the panel fills the width and height offered. `past_end` adds room after its content.
/// - Selected: `selected(true)` draws an accent ring inside the panel's edge, so a host can mark the picked panel.
/// - Framed: `framed()` outlines the panel's edge in the border line colour.
/// - Footer: the closure given to `footer` fills a footer bar under the body; a bar of panel actions draws the rule above it,
///   `footer_edge(FooterEdge::Ruled)` rules off any other footer, and `footer_edge(FooterEdge::Spaced)` stands it a
///   section gap below the body's view.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct Panel<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// A note run on after the title in the header ("· note").
    #[prop(into)]
    note: Option<Label>,
    /// Text at the end of the header's title band: the kind of what the title names.
    #[prop(into)]
    subtitle: Option<Label>,
    /// An icon before the title.
    #[prop]
    icon: Option<IconSpec<'a>>,
    /// The rows of the menu the Menu action opens.
    #[prop(func = "FnMut(&mut Ui, &mut BodyCx<'_>)")]
    menu: Option<MenuRows<'a>>,
    actions: Vec<HeaderAction>,
    commands: Vec<HeaderCommand>,
    footer: Option<FooterFn<'a>>,
    /// A band between the title row (or the top edge) and the scrolling body, outside the scroll view.
    strip: Option<FooterFn<'a>>,
    /// Keeps room this many points wide in the header's title row, a gap before its commands and actions, for one
    /// control of the panel that stands beside its title (a strip of tabs), which
    /// [`title_control`](Panel::title_control) shows. The room is as high as the title row, and the title elides
    /// before the room narrows. Without `titled` or `band` there is no title row and no room; zero or less keeps none.
    #[prop(quantity = "points, the room's width")]
    title_room: f32,
    /// Shows the control in the room [`title_room`](Panel::title_room) keeps. It runs after the title row with the
    /// room's rect, in the row's layer space, and shows the control there with `show_at`, which takes no room in the
    /// header's flow; what it shows is clipped to the room. The control's Tab stops come before those of the commands
    /// and actions. It does not run while the row keeps no room.
    #[prop(boxed = "FnMut(&mut Ui, &mut BodyCx<'_>, Rect) + 'a")]
    title_control: Option<TitleRoomFn<'a>>,
    /// Whether the header draws its title row: set by `titled` and `band`.
    title_row: bool,
    /// What separates the footer from the body.
    #[prop]
    footer_edge: FooterEdge,
    taken: Option<HeaderAction>,
    menu_opener: Option<Id>,
    closed: Option<CloseReason>,
    pickable: bool,
    framed: bool,
    strength: HeaderStrength,
    /// Names the title row for automation with `key`, a whole key the host supplies.
    #[prop(into)]
    header_key: Option<std::sync::Arc<str>>,
}

impl<'a> Panel<'a> {
    /// A panel named `title`, with no header, a vertical scroll and no footer.
    pub fn new(title: impl Into<Label>) -> Self {
        let props = ContainerProps::new()
            .surface(SurfaceKind::Panel)
            .pad(Pad::Regular)
            .sizing(Sizing::Fill)
            .scroll(Scroll::vertical())
            .focus(FocusPolicy::PANE);
        Panel {
            common: Common::new(),
            props,
            open: None,
            note: None,
            subtitle: None,
            icon: None,
            menu: None,
            actions: Vec::new(),
            commands: Vec::new(),
            footer: None,
            strip: None,
            title_room: 0.0,
            title_control: None,
            title_row: false,
            footer_edge: FooterEdge::Open,
            taken: None,
            menu_opener: None,
            closed: None,
            pickable: false,
            framed: false,
            strength: HeaderStrength::Strong,
            header_key: None,
        }
        .label(title)
    }

    /// A header showing the title in a title row, with a rule under it unless the title's weight is a quiet one
    /// ([`strength`](Panel::strength)): for a panel that no dock tab or window names. Where the app's quiet titles head
    /// their body ([`QuietHeader::Heads`](crate::contract::QuietHeader)), the first section under a quiet title draws
    /// no rule above it.
    #[must_use]
    pub fn titled(mut self) -> Self {
        self.props.header = Some(HeaderRegion::new().rule(self.strength.ruled()).heads(true));
        self.title_row = true;
        self
    }

    /// How much weight the header's title carries, a panel title (`HeaderStrength::Strong`) by default. A quiet weight
    /// (`Caption`, `Subheading`, `Quiet`, `Overline`) stands with no rule under a titled header.
    #[must_use]
    pub fn strength(mut self, strength: HeaderStrength) -> Self {
        self.strength = strength;
        // A band header stands with no rule whatever its weight.
        if let Some(header) = self.props.header.as_mut()
            && header.fill.is_none()
        {
            header.rule = strength.ruled();
        }
        self
    }

    /// The labelled rows of the body show their labels in `scheme`: an inspector panel's rows take
    /// `LabelScheme::Inspector`.
    #[must_use]
    pub fn labels(mut self, scheme: LabelScheme) -> Self {
        self.props = self.props.labels(scheme);
        self
    }

    /// The header as a band of `kind` across the panel's width and top edge, with no rule under it. The header's
    /// content keeps the regular padding on its sides whatever padding the body has.
    #[must_use]
    pub fn band(mut self, kind: SurfaceKind) -> Self {
        self.props.header = Some(HeaderRegion::new().fill(kind).inset(Pad::Regular));
        self.title_row = true;
        self
    }

    /// How far the body's scroll goes past its end ([`PastEnd`]).
    #[must_use]
    pub fn past_end(mut self, past_end: PastEnd) -> Self {
        self.props.scroll = self.props.scroll.take().map(|scroll| scroll.past_end(past_end));
        self
    }

    /// A band between the title row (or the top edge) and the scrolling body, in the header region outside the scroll
    /// view, so it stays put while the body scrolls: a strip of jump tabs over a panel's sections. Without `titled` or
    /// `band` the header holds the strip alone, with no title row and no rule.
    #[must_use]
    pub fn strip(mut self, content: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        if self.props.header.is_none() {
            self.props.header = Some(HeaderRegion::new());
        }
        self.strip = Some(Box::new(content));
        self
    }

    /// The action parts at the end of the header, in reading order.
    #[must_use]
    pub fn actions(mut self, actions: impl IntoIterator<Item = HeaderAction>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }

    /// The icon commands at the end of the header, before the actions, in reading order. Each is a Tab stop named and
    /// enabled by its command, which an activation fires.
    #[must_use]
    pub fn commands(mut self, commands: impl IntoIterator<Item = HeaderCommand>) -> Self {
        self.commands = commands.into_iter().collect();
        self
    }

    /// The menu the Menu action opens, as ready-made rows.
    #[doc(hidden)]
    pub fn set_menu_rows(&mut self, rows: MenuRows<'a>) {
        self.menu = Some(rows);
    }

    /// A panel a press picks: a press on its own surface, where no control inside takes it, is reported by
    /// [`BodyCx::surface_pressed`] in the body, so a host can select the panel.
    #[must_use]
    pub fn pickable(mut self) -> Self {
        self.pickable = true;
        self
    }

    /// A panel with a 1 px outline in the border line colour on its edge, over its header band and body.
    #[must_use]
    pub fn framed(mut self) -> Self {
        self.framed = true;
        self
    }

    /// The footer's content: the closure fills a footer bar under the body. A bar of panel actions
    /// (`FooterBar::actions`) draws the rule above it.
    #[must_use]
    pub fn footer(mut self, content: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.props = self.props.footer(FooterRegion::new());
        self.footer = Some(Box::new(content));
        self
    }
}

impl Component for Panel<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = PanelStyle;
    type Output = PanelOutput;

    fn style(cx: &StyleCx<'_>, _: PanelStyleKey) -> PanelStyle {
        let corners = UiTokens::corner(cx.tokens.shape.radius.panel);
        let clear = cx.color(craft_theme::Rgba::TRANSPARENT);
        PanelStyle {
            metrics: Metrics::new(),
            ring: cx.color(cx.tokens.color.accent.indicator),
            edge: SurfaceLook::new(Stateful::new(clear))
                .kind(SurfaceKind::Frame)
                .radius(corners)
                .border(cx.kind_edge(SurfaceKind::Frame, Stateful::new(cx.color(cx.tokens.color.line.border))), cx.tokens.stroke.thin)
                .border_replaces_edge(),
            corners,
        }
    }

    fn sense(&self) -> Sense {
        if self.pickable { Sense::SURFACE } else { Sense::empty() }
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.framed {
            ui.draw().surface_look(cx.rect, &cx.style.edge, cx.state());
        }
        if cx.resolved.selected == Some(true) {
            ui.draw().stroke(&PaintShape::Rect(cx.rect, cx.style.corners), StrokeWidth::Medium, cx.style.ring);
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> PanelOutput {
        if let Some(opener) = self.menu_opener {
            Popup::toggle(opener, &mut cx);
        }
        PanelOutput { response: cx.response.clone(), action: self.taken, closed: self.closed }
    }
}

impl Container for Panel<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        self.open.as_mut().map(Bind::reborrow)
    }

    /// The title row while the panel is `titled` or a `band`, then the strip under it in the same header `Ui`, so the
    /// header region measures both and neither scrolls with the body.
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if self.title_row {
            self.show_title_row(ui, cx);
        }
        if let Some(strip) = self.strip.as_mut() {
            strip(ui, cx);
        }
    }

    fn footer(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if let Some(content) = self.footer.as_mut() {
            FooterBar::body().edge(self.footer_edge).show(ui, |ui, bar| content(ui, bar));
        }
    }

    fn closed(&mut self, why: CloseReason) {
        self.closed.get_or_insert(why);
    }
}

impl Panel<'_> {
    /// The header's title row: the title with its note, subtitle and icon, the commands and the actions; Close asks
    /// the panel to close and Menu hangs the panel's menu from the row.
    fn show_title_row(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let mut row = TitleRow::new(cx.label()).strength(self.strength).actions(self.actions.iter().copied()).commands(self.commands.iter().cloned());
        if let Some(key) = &self.header_key {
            row = row.automation_key(key.clone());
        }
        if let Some(note) = self.note.clone() {
            row = row.note(note);
        }
        if let Some(subtitle) = self.subtitle.clone() {
            row = row.subtitle(subtitle);
        }
        if let Some(icon) = self.icon.clone() {
            row = row.icon(icon);
        }
        // The control in the title row's room is shown after the row, but its stops stand here, before the row's.
        let slot = ui.scope_id().with("title room");
        if self.title_room > 0.0 {
            row = row.end_room(self.title_room);
            crate::runtime::focus::reserve_slot(ui.ctx(), slot);
        }
        let shown = row.show(ui);
        if let (Some(content), Some(room)) = (self.title_control.as_mut(), shown.room) {
            let (ctx, clip) = (ui.ctx().clone(), ui.clip_rect());
            ui.set_clip_rect(room.intersect(clip));
            crate::runtime::focus::fill_slot(&ctx, slot, || content(ui, cx, room));
            ui.set_clip_rect(clip);
        }
        if shown.action == Some(HeaderAction::Close) {
            cx.request_close();
        }
        self.taken = shown.action.or(self.taken);
        if let Some(rows) = self.menu.as_mut() {
            let title = cx.env.resolve(&cx.label());
            self.menu_opener = rows.hang(ui, &shown, cx.words::<SectionWords>().menu_of(title.as_str()), None);
        }
    }
}
