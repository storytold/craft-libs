//! `Bar`: the container of a toolbar, an options bar or a status bar.

use super::words::BarWords;
use crate::buttons::{ControlPlace, IconButton};
use crate::contract::{
    Access, BodyCx, BodyLayout, Common, Component, Container, ContainerProps, Cx, EndRegion, Gap, HeaderRegion, InBar, NoValue, Outcome, Pad,
    PadEdges, PanelRules, Politeness, PressKeepsFocus, Props as _, Role, Scroll, Show as _, ShowContainer as _, Sizing, WordSetCx as _,
};
use crate::layout::RowAlign;
use crate::layout_components::Row;
use crate::runtime::access::Name;
use crate::runtime::commands::{CommandSet as _, Commands as _};
use crate::runtime::env::Label;
use crate::style::{BarRules, ComponentStyle, GlyphRole, Stateful, StyleColor, StyleCx, SurfaceKind, SurfaceLook};
use craft_behavior::{IconId, Metrics, NavShape, Roving, Sense};
use craft_theme::ControlSize;
use egui::{Response, Ui};
use std::num::NonZeroU8;

/// The bar's surface, keeping the same arrangement in each look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BarLook {
    /// The standard chrome surface.
    #[default]
    Chrome,
    /// A pill scrim with ghost members in `text.on_picture` text.
    OverPicture,
}

/// A group of a bar shown with [`Bar::show_middle_drops`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BarGroup {
    /// The group at the start edge, on the first line.
    Start,
    /// The group between the others, on a centred line of its own when the three do not fit one line.
    Middle,
    /// The group at the end edge, on the first line.
    End,
}

/// The edge around a bar's chrome surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BarEdge {
    /// The surface's own edge: none on the chrome, the line border on a floating or popup surface.
    #[default]
    Surface,
    /// An outline in `accent.border` in place of the surface's own edge, with the surface's corners: a floating bar
    /// that acts on the selection, as a canvas's task bar.
    Accent,
}

/// Ownership of a press on empty bar space, below member interactions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum BarBackgroundPress {
    /// Lets a background gesture pass through.
    #[default]
    PassThrough,
    /// Owns the initiating press through drag and release without taking keyboard focus.
    Absorb,
    /// Takes a click on the bar's bare surface, where no member takes it, without taking keyboard focus: the click is
    /// [`BarOutput::surface_clicked`] (a status bar whose host dismisses its message).
    Click,
}

/// The trailing group's content.
type TrailingFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;

/// What a bar is for; it picks the bar's role, spacing and name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum BarKind {
    /// A strip of tools or commands. They act on what holds the keyboard, so a pointer press on one leaves key focus
    /// there (`PressKeepsFocus`): Space after a tool pick still reaches the app's chord.
    Tool,
    /// The options of the active tool.
    Options,
    /// Status messages and readouts.
    Status,
}

/// The commands of a bar's end region. They belong to the bar that shows them: a chord reaches the bar that holds
/// key focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, craft_ui_macros::CommandSet)]
#[command(prefix = "bar", scope = "bar")]
#[non_exhaustive]
pub enum BarCommands {
    /// Accept the edit the options bar belongs to.
    #[command(label = "Commit", icon = "check", default = "Enter")]
    Commit,
    /// Abandon the edit the options bar belongs to.
    #[command(label = "Cancel", icon = "ban", default = "Escape")]
    Cancel,
}

/// The style of a bar: it paints its surface and takes its spacing from the body gap its props name.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BarStyle {
    #[style(metrics)]
    metrics: Metrics,
    #[style(surface)]
    surface: Option<SurfaceLook>,
}

/// What a bar reports: its response and the commit and cancel buttons clicked this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct BarOutput {
    /// The bar's response.
    pub response: Response,
    /// The commit button was clicked.
    pub committed: bool,
    /// The cancel button was clicked.
    pub cancelled: bool,
    /// The bar's own surface was clicked, where no member took the click; only a bar that takes such clicks
    /// ([`BarBackgroundPress::Click`]) reports one.
    pub surface_clicked: bool,
}

impl Outcome for BarOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A bar over a chrome surface whose body holds the members in reading order: a tool or options bar's at the standard
/// control size, a status bar's at the small one. They are one roving group unless the bar is made of
/// [`tab_stops`](Bar::tab_stops). The bar is as tall as its tallest member plus the control padding, and takes the
/// width it is offered. On the line of a row given its height (a top or bottom slot of the shell) it fills that height
/// and its members sit on the line's middle, with its padding at the start and end only. A bar of one row lays its body out as a row; a bar of several rows as a stack whose rows the
/// caller makes with `Row`. A member that fills (a leaf with `Sizing::FillWidth`, a fill-width `Row`) takes the room the view
/// leaves. A row too long for the bar first narrows its selects and elidable text, the last first, down to their
/// readable least (`TextRun::READABLE_CHARACTERS`), then scrolls under an overlay bar (`Scroll::overlay`), so a member
/// past the edge is reached by Tab and
/// revealed. A member the view shows only in part (a control, or a captioned
/// field with its caption) is not shown until a scroll brings it in whole. Under right-to-left the bar is the mirror of
/// left-to-right. A select in a bar fits its widest entry, up to a field length. A rule between groups of members is a
/// `Divider::vertical()`; it shows only with the member after it. A bar with `commit_cancel` ends with a
/// cancel and a commit button in its end region, outside the scroll, `space.gap.stack` from the body and on the
/// members' line; they run `BarCommands`. A bar made [`wrap`](Bar::wrap) continues on a new line instead of scrolling.
///
/// The bar is a plain container; its members are the host's. A host memoizes them with a `MemoView` inside the body
/// closure, over props that hold what the members read (`BarItem`, `StatusMessage`, `StatusProgress` and the other
/// member types derive `MemoProps`), and sends the members' events through an `Outbox`.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct Bar<'a> {
    #[common]
    common: Common,
    // The bar writes its container props itself (`surface` keeps the over-picture scrim): no builder is forwarded.
    #[container()]
    props: ContainerProps,
    kind: BarKind,
    /// The surface and member placement of the bar.
    #[style_key]
    look: BarLook,
    /// The surface the chrome look paints.
    #[style_key]
    chrome_surface: SurfaceKind,
    /// The edge around the chrome look's surface.
    #[style_key]
    edge: BarEdge,
    /// Whether empty bar space owns background presses through drag and release.
    #[prop]
    background_press: BarBackgroundPress,
    /// The look of the rules between the bar's groups, upright and level ones alike, on the bar's own surface: the
    /// theme's divider unless set. No line of a bar glows: with [`PanelRules::AccentGlow`] the rules look as with
    /// [`PanelRules::Accent`]. Layers opened from the bar and a bar [`over_picture`](Bar::over_picture) keep the
    /// theme's divider, and so does every bar with the high contrast setting.
    #[prop]
    rules: PanelRules,
    commit_cancel: Option<(Label, Label)>,
    committed: bool,
    cancelled: bool,
    /// The bar's own surface was clicked this pass (`BodyCx::surface_clicked`).
    surface_clicked: bool,
    trailing: Option<TrailingFn<'a>>,
    /// The group at the reading start, outside the scroll.
    leading: Option<TrailingFn<'a>>,
}

impl<'a> Bar<'a> {
    /// Stands the bar over a picture ([`BarLook::OverPicture`]): a pill scrim with ghost members in place of the
    /// chrome surface, with the same member arrangement.
    #[must_use]
    pub fn over_picture(mut self) -> Self {
        self.look = BarLook::OverPicture;
        self.apply_surface();
        self
    }

    fn apply_surface(&mut self) {
        // The styled scrim and the accent edge supply their own look; a props surface would paint over them.
        self.props.surface = (self.look == BarLook::Chrome && self.edge == BarEdge::Surface).then_some(self.chrome_surface);
    }

    /// A bar named `label` of `kind`.
    pub fn new(label: impl Into<Label>, kind: BarKind) -> Self {
        let gap = match kind {
            BarKind::Tool => Gap::Tight,
            BarKind::Options => Gap::Item,
            BarKind::Status => Gap::Section,
        };
        let pad = if kind == BarKind::Options { Pad::Regular } else { Pad::Control };
        let size = if kind == BarKind::Status { ControlSize::Sm } else { ControlSize::Md };
        let mut props = ContainerProps::new()
            .surface(SurfaceKind::Chrome)
            .pad(pad)
            .sizing(Sizing::FillWidth)
            .body_gap(gap)
            .child_size(size)
            .roving(Roving::new(NavShape::Flat))
            .layout(BodyLayout::row())
            .scroll(Scroll::horizontal().overlay());
        if kind == BarKind::Status {
            props = props.live(Politeness::Polite);
        }
        if kind == BarKind::Options {
            props = props.child_glyphs(GlyphRole::Tool);
        }
        Bar {
            common: Common::new(),
            props,
            kind,
            look: BarLook::Chrome,
            chrome_surface: SurfaceKind::Chrome,
            edge: BarEdge::Surface,
            background_press: BarBackgroundPress::PassThrough,
            rules: PanelRules::Theme,
            commit_cancel: None,
            committed: false,
            cancelled: false,
            surface_clicked: false,
            trailing: None,
            leading: None,
        }
        .label(label)
    }

    /// Sets the number of rows the body holds.
    #[must_use]
    pub fn rows(mut self, rows: NonZeroU8) -> Self {
        if rows.get() > 1 {
            // Each row fits the bar's width, its members shrinking as a one-row bar's do, so a row that fills the bar
            // spans it: a bar that scrolled along x would offer its rows no width and each would take its content's.
            self.props = self.props.layout(BodyLayout::stack());
            self.props.scroll = None;
        }
        self
    }

    /// Places the members of a bar of one row along it by `align` (`Start` by default): a transport bar centres its
    /// buttons in the room its end region leaves.
    #[must_use]
    pub fn align(mut self, align: RowAlign) -> Self {
        self.props.layout = self.props.layout.clone().align(align);
        self
    }

    /// Lays out the members as a row that wraps instead of scrolling under an overlay bar: no horizontal scroll, no row
    /// cap. A row too long for the bar first narrows its selects and elidable text to fit one line, the last first, and
    /// continues on a new line only when they do not fit it even at their least; a member wider than the bar narrows
    /// and elides by the shared rules.
    #[must_use]
    pub fn wrap(mut self) -> Self {
        self.props.layout = self.props.layout.clone().wrap(true);
        self.props.scroll = None;
        self
    }

    /// Shows the bar as three groups in reading order, each filled by `group`: [`BarGroup::Start`] at the start edge,
    /// [`BarGroup::End`] at the end edge and [`BarGroup::Middle`] in the room between them, on one line while the three
    /// fit it at the widths they ask for. When they do not, the start and end groups keep the first line and the middle
    /// group takes a line of its own under it, centred: a monitor keeps its time readouts on one line and moves its
    /// view choices under them in a narrow panel. The fit is the groups' own widths against the bar's room
    /// ([`fits_one_line`](crate::layout::fits_one_line)), found when the bar measures.
    pub fn show_middle_drops(self, ui: &mut Ui, mut group: impl FnMut(&mut Ui, BarGroup)) -> BarOutput {
        self.show_middle_drops_moving(ui, |ui, which, _| group(ui, which))
    }

    /// [`show_middle_drops`](Self::show_middle_drops), with `group` also told whether the three groups share one line
    /// (`true`, as they do in the probe that finds whether they fit) or the middle group has a line of its own
    /// (`false`). A group can so hold members on the shared line that move to the middle line in a narrow bar: a
    /// monitor keeps its zoom choice by the current time and its resolution choice by the duration while they fit, and
    /// sets both, together, on the centred line under the times when they do not.
    pub fn show_middle_drops_moving(mut self, ui: &mut Ui, mut group: impl FnMut(&mut Ui, BarGroup, bool)) -> BarOutput {
        self.props = self.props.layout(BodyLayout::stack());
        self.props.scroll = None;
        let gap = self.props.body_gap;
        let part = move |ui: &mut Ui, group: &mut dyn FnMut(&mut Ui, BarGroup, bool), which: BarGroup, one_line: bool| {
            Row::new().gap(gap).show(ui, |ui, _| group(ui, which, one_line));
        };
        self.show(ui, |ui, cx| {
            let fits = crate::layout::fits_one_line(ui, cx.id.with("middle_drops"), |ui| {
                Row::new().gap(gap).show(ui, |ui, _| {
                    for which in [BarGroup::Start, BarGroup::Middle, BarGroup::End] {
                        part(ui, &mut group, which, true);
                    }
                });
            });
            let first: &[BarGroup] = if fits { &[BarGroup::Start, BarGroup::Middle, BarGroup::End] } else { &[BarGroup::Start, BarGroup::End] };
            Row::new().fill_width().gap(gap).align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                for which in first {
                    part(ui, &mut group, *which, fits);
                }
            });
            if !fits {
                Row::new().fill_width().gap(gap).align(RowAlign::Center).show(ui, |ui, _| part(ui, &mut group, BarGroup::Middle, false));
            }
        })
        .output
    }

    /// Stands the bar between a picture and what lies under it in the picture's own panel, as a monitor's controls row
    /// does: the kind's pad at its sides only, so the row sits close under the picture and over the time strip below
    /// it, and the picture keeps the height.
    #[must_use]
    pub fn under_picture(mut self) -> Self {
        self.props = self.props.pad_edges(PadEdges::Inline);
        self
    }

    /// Makes each member its own Tab stop, in reading order, as media controls are; the arrows no longer move between
    /// them.
    #[must_use]
    pub fn tab_stops(mut self) -> Self {
        self.props.roving = None;
        self
    }

    /// Makes the bar compact: its members at the small control size and a tight pad around them, as a small floating
    /// action bar beside an edit (PdfCraft's text box Done and Discard).
    #[must_use]
    pub fn compact(mut self) -> Self {
        self.props = self.props.child_size(ControlSize::Sm).pad(Pad::Tight);
        self
    }

    /// Sets its members at `size` in place of the kind's control size, keeping the kind's padding: a dense strip of
    /// many tool buttons (MaterialCraft's graph toolbar) holds them at the small size, so they sit closer together.
    #[must_use]
    pub fn control_size(mut self, size: ControlSize) -> Self {
        self.props = self.props.child_size(size);
        self
    }

    /// Spaces the members `gap` apart in place of the kind's spacing: a canvas's task bar can set its members the bar's
    /// control gap (`Gap::Item`) apart.
    #[must_use]
    pub fn gap(mut self, gap: Gap) -> Self {
        self.props = self.props.body_gap(gap);
        self
    }

    /// Sets the bar's inset without changing the size or spacing of its controls.
    /// A two-line transport can keep full-sized keys inside a smaller frame.
    #[must_use]
    pub fn pad(mut self, pad: Pad) -> Self {
        self.props = self.props.pad(pad);
        self
    }

    /// Applies the kind's padding to `edges` only: a bar of several rows set in a container that gives it a pad of its
    /// own above and under it (a media bin's header) keeps the kind's padding at its ends alone.
    #[must_use]
    pub fn pad_edges(mut self, edges: PadEdges) -> Self {
        self.props = self.props.pad_edges(edges);
        self
    }

    /// Paints `kind` behind the bar instead of the chrome: a bar that floats on its own, as a canvas's task bar does,
    /// is a floating surface with its corners and shadow. The over-picture look keeps its scrim.
    #[must_use]
    pub fn surface(mut self, kind: SurfaceKind) -> Self {
        self.chrome_surface = kind;
        self.apply_surface();
        self
    }

    /// Draws `edge` around the chrome look's surface in place of the surface's own edge: `BarEdge::Accent` outlines a
    /// floating task bar in the accent. The over-picture look keeps its scrim.
    #[must_use]
    pub fn edge(mut self, edge: BarEdge) -> Self {
        self.edge = edge;
        self.apply_surface();
        self
    }

    /// Ends the bar with a cancel and a commit button named `cancel` and `commit`. They run `BarCommands::Cancel`
    /// and `BarCommands::Commit`, so their tooltips carry the chords the registry binds.
    #[must_use]
    pub fn commit_cancel(mut self, commit: impl Into<Label>, cancel: impl Into<Label>) -> Self {
        self.commit_cancel = Some((commit.into(), cancel.into()));
        self.props = self.props.end(EndRegion::new().gap(Gap::Stack)).command_scope(BarCommands::SCOPE);
        self
    }

    /// Puts the end group (the [`commit_cancel`](Self::commit_cancel) buttons, the [`trailing`](Self::trailing) group)
    /// right after the last member while the bar has room for both, instead of at the bar's end edge. In a shorter bar
    /// the group stays in view at the end edge while the members scroll. Call it after the calls that add the group; a
    /// bar without one is unchanged.
    #[must_use]
    pub fn end_after_members(mut self) -> Self {
        self.props.end = self.props.end.map(|end| end.after_body(true));
        self
    }

    /// Starts the bar with a group of controls that stays at the reading start, outside the scroll, as
    /// [`trailing`](Self::trailing) does at the end; the group gets the bar's body context and runs before the body in
    /// a measuring run.
    #[must_use]
    pub fn leading(mut self, group: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.leading = Some(Box::new(group));
        self.props = self.props.header(HeaderRegion::new().inline(true));
        self
    }

    /// Ends the bar with a group of controls that stays at the reading end, outside the scroll, while the members
    /// before it scroll. The group sits after the cancel and commit buttons and gets the bar's body context, so it can
    /// read and write the state the body reads. In a measuring run it runs before the body. The group joins the body's
    /// fit: on a bar too short for the body's members, the group's members that carry a `fit_rank` (a `Row` given one)
    /// leave first, lowest rank first, before any member of the body narrows or leaves, as a status bar drops its
    /// readouts at its end before its message.
    #[must_use]
    pub fn trailing(mut self, group: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.trailing = Some(Box::new(group));
        self.props = self.props.end(EndRegion::new().gap(Gap::Stack).fit(true));
        self
    }
}

impl Component for Bar<'_> {
    const ROLE: Role = Role::TOOLBAR;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::GROUP, Role::STATUS];
    const OVERLAYS: bool = false;
    type Style = BarStyle;
    type Output = BarOutput;

    fn style(cx: &StyleCx<'_>, key: BarStyleKey) -> BarStyle {
        let surface = match (key.look, key.edge) {
            (BarLook::OverPicture, _) => Some(cx.over_picture_surface()),
            (BarLook::Chrome, BarEdge::Accent) => {
                // The chrome surface's fill, corners and shadow, with the accent outline on the same corners.
                let own = cx.surface(key.chrome_surface);
                let edge = Stateful::new(cx.color(cx.tokens.color.accent.border));
                Some(
                    SurfaceLook::new(Stateful::new(StyleColor(own.fill)))
                        .kind(key.chrome_surface)
                        .radius(own.radius)
                        .border(edge, cx.tokens.stroke.thin)
                        .border_replaces_edge(),
                )
            }
            (BarLook::Chrome, _) => None,
        };
        BarStyle { metrics: Metrics::new(), surface }
    }

    /// The bar's own surface, where no member takes a press: a bar of `BarBackgroundPress::Click` reads a click there
    /// as `BarOutput::surface_clicked`.
    fn sense(&self) -> Sense {
        // `sensing::background_shape` ranks below members; its press machine keeps ownership outside the rect.
        match self.background_press {
            BarBackgroundPress::PassThrough => Sense::empty(),
            BarBackgroundPress::Absorb => Sense::CLICK | Sense::DRAG | Sense::KEEP_FOCUS,
            BarBackgroundPress::Click => Sense::SURFACE,
        }
    }

    /// An options bar is a group and a status bar a status region; a bar the caller did not label is named by the
    /// words of the family.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        match self.kind {
            BarKind::Tool => {}
            BarKind::Options => {
                access.role(Role::GROUP);
            }
            BarKind::Status => {
                access.role(Role::STATUS);
            }
        }
        if cx.resolved.label.is_empty() {
            let words = cx.words::<BarWords>();
            let name = match self.kind {
                BarKind::Tool => &words.bar_tool,
                BarKind::Options => &words.bar_options,
                BarKind::Status => &words.bar_status,
            };
            access.name(Name::Text(name.as_str().to_owned()));
        }
    }

    /// Sets the look of the bar's dividers. Dividers on a picture scrim use the theme's look.
    fn content_env(&self, cx: &Cx<'_, Self>, values: &mut crate::runtime::env::AppValues) {
        values.set(InBar(true));
        let framed = self.chrome_surface == SurfaceKind::Frame;
        let on_scrim = self.look == BarLook::OverPicture || (framed && cx.env.get::<ControlPlace>() == ControlPlace::OverPicture);
        let rules = if on_scrim { PanelRules::Theme } else { self.rules };
        // A frame has no fill, so its rules stand on what is around the bar.
        let ground = if framed { cx.env.surface() } else { self.chrome_surface };
        values.set(BarRules::new(rules, ground));
        if self.kind == BarKind::Tool {
            values.set(PressKeepsFocus::new(true));
        }
        if self.look == BarLook::OverPicture {
            values.set(ControlPlace::OverPicture);
            // A track over a picture fills in the accent, as a player's progress does, so it reads on the scrim.
            values.set(crate::style::TrackFill::Accent);
        }
    }

    /// The commit and cancel commands that ran this pass, from the buttons or from their chords.
    fn finish(mut self, mut cx: Cx<'_, Self>) -> BarOutput {
        while let Some((command, _)) = cx.take_command::<BarCommands>() {
            match command {
                BarCommands::Commit => self.committed = true,
                BarCommands::Cancel => self.cancelled = true,
            }
        }
        BarOutput { response: cx.response.clone(), committed: self.committed, cancelled: self.cancelled, surface_clicked: self.surface_clicked }
    }
}

impl Container for Bar<'_> {
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if let Some(group) = &mut self.leading {
            // The inline header measures the group as one horizontal row, like the end region.
            Row::new().show(ui, |ui, _| group(ui, cx));
        }
    }

    /// Reads the surface click once the members ran: a press a member took is none.
    fn body_end(&mut self, _ui: &mut Ui, cx: &mut BodyCx<'_>) {
        self.surface_clicked |= cx.surface_clicked();
    }

    /// The cancel button and the commit button, then the trailing group, on one row as the body's members are, so a
    /// rule in the group is as tall as the row.
    fn end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let (commit_cancel, trailing) = (&self.commit_cancel, &mut self.trailing);
        Row::new().show(ui, |ui, _| {
            if let Some((commit, cancel)) = commit_cancel {
                IconButton::command(IconId::new("ban"), BarCommands::Cancel).label(cancel.clone()).show(ui);
                IconButton::command(IconId::new("check"), BarCommands::Commit).label(commit.clone()).show(ui);
            }
            if let Some(group) = trailing {
                group(ui, cx);
            }
        });
    }
}
