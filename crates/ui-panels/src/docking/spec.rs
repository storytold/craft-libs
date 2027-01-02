//! `PanelSpec`: what the dock asks of a panel before it shows its body.

use super::DockSizes;
use crate::contract::{Pad, SizeLimits};
use crate::primitives::IconSpec;
use crate::rails::RailDensity;
use crate::runtime::commands::{CommandRef, CommandScope};
use crate::runtime::env::Label;
use craft_host::target::WindowKind;
use craft_theme::Srgba;
use egui::Vec2;

/// Body heights a panel asks for in a dock column while the user has not resized its group. Like [`SizeLimits`]
/// they exclude the tab strip, and a group takes the largest of each among its panels. The dock picks the group that
/// fills a column: its last open group.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DockHeights {
    /// The height the group gets when the column has room.
    pub default: f32,
    /// The height it gives way down to, so the group that fills the column keeps its `fill`.
    pub compact: f32,
    /// The height it asks for when it is the column's last open group, which fills the column: groups at their
    /// default shrink towards `compact` before it gets less.
    pub fill: f32,
}

impl DockHeights {
    /// A `default` height that does not give way (`compact` is `default`) and asks for no more than its minimum when
    /// it fills the column (`fill` is 0).
    pub const fn new(default: f32) -> Self {
        DockHeights { default, compact: default, fill: 0.0 }
    }

    /// The height the group gives way down to.
    #[must_use]
    pub const fn compact(mut self, compact: f32) -> Self {
        self.compact = compact;
        self
    }

    /// The height the group asks for when it fills the column.
    #[must_use]
    pub const fn fill(mut self, fill: f32) -> Self {
        self.fill = fill;
        self
    }

    /// Whether every height is finite, non-negative and at most [`SizeLimits::BOUND`].
    pub fn valid(self) -> bool {
        [self.default, self.compact, self.fill].iter().all(|height| height.is_finite() && (0.0..=SizeLimits::BOUND).contains(height))
    }
}

/// How tall the flyout of a panel in a column collapsed to icons opens while the user has not resized its group. Either
/// way the flyout is at least as tall as its body measures, within the room below its top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FlyoutHeight {
    /// At least the panel's [`DockHeights::default`], the height its group takes docked in a column.
    #[default]
    Docked,
    /// As tall as the body measures, at least the dock's least group height and the panel's own
    /// ([`PanelSpec::limits`]): the panel's [`DockHeights`] size its group docked in a column only.
    Content,
}

/// How tall a tool rail is that the docked tree shows alone in a group above or below its neighbor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum RailRow {
    /// The dock has not shown the rail there yet: it takes one row of its buttons.
    #[default]
    Unmeasured,
    /// The least and the most height the rail measured at the width it shows, its grip included.
    Heights([f32; 2]),
    /// The host leaves the panel to the dock, which shows it in a group with tabs, at the heights of any other panel.
    Group,
}

/// How a panel that lays its content in a grid of equal columns (a toolbar) sizes its dock column. The column is a
/// whole number of content columns wide, its steps ([`Column::steps`](craft_behavior::dock::Column::steps)), and as
/// tall as the content measures at that width: docked from the top of the dock, floating under the title row. A drag
/// of the column's edge sets whole steps; the content lays out as many columns as fit the width it gets.
///
/// A tool rail's grid is [`DockGrid::rail`]: the dock computes its widths from its own style
/// ([`resolved`](Self::resolved)), so the grid follows the theme and density without the panel's spec reading them.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DockGrid {
    widths: GridWidths,
    rail: bool,
    /// The most columns the content fills, its cell count: more steps show it no wider.
    pub most: u16,
}

/// The widths of a [`DockGrid`]'s columns.
#[derive(Clone, Copy, Debug, PartialEq)]
enum GridWidths {
    /// `first`: the content's width at one column, a cell and the content's own padding on both sides; `step`: the
    /// width each further column adds, a cell and the gap before it.
    Content { first: f32, step: f32 },
    /// A tool rail's cells at a density, sized by the dock's style.
    Rail(RailDensity),
}

impl DockGrid {
    /// A grid `first` wide at one column, `step` wider for each further column, up to `most` columns.
    pub const fn new(first: f32, step: f32, most: u16) -> Self {
        DockGrid { widths: GridWidths::Content { first, step }, rail: false, most }
    }

    /// The grid of a tool rail of `cells` cells: a rail button and the control padding on both sides at one column,
    /// a button and the tight gap for each further column, in the style the dock shows it in.
    pub fn rail(cells: usize) -> Self {
        DockGrid { widths: GridWidths::Rail(RailDensity::Regular), rail: true, most: u16::try_from(cells).unwrap_or(u16::MAX).max(1) }
    }

    /// Whether the grid lays out a tool rail's icons, including after its widths are resolved.
    pub(crate) fn is_rail(self) -> bool {
        self.rail
    }

    /// A [`rail`](Self::rail) grid whose cells are the buttons of a rail at `density`, as the rail shows them
    /// ([`ToolRail::density`](crate::rails::ToolRail::density)); a content grid or an already resolved rail is left as
    /// it is. The grid keeps its rail identity.
    #[must_use]
    pub fn density(mut self, density: RailDensity) -> Self {
        if let GridWidths::Rail(at) = &mut self.widths {
            *at = density;
        }
        self
    }

    /// The grid with its widths in points: an unresolved [`rail`](Self::rail) grid takes the rail widths of `sizes`.
    /// It keeps its rail identity, so the dock keeps a dragged panel's name off its icons.
    pub fn resolved(mut self, sizes: &DockSizes) -> Self {
        self.widths = match self.widths {
            GridWidths::Content { .. } => self.widths,
            GridWidths::Rail(density) => {
                let (button, first, step) = if density.is_dense() {
                    (sizes.dense_rail_button, sizes.dense_rail_first, sizes.dense_rail_step)
                } else {
                    (sizes.rail_button, sizes.rail_first, sizes.rail_step)
                };
                // Only the button in each cell is scaled: the padding and the gaps keep their size.
                let grown = density.scale(button) - button;
                GridWidths::Content { first: first + grown, step: step + grown }
            }
        };
        self
    }

    /// The content's width at one column and the width each further column adds; zero for a rail grid not yet
    /// [`resolved`](Self::resolved).
    fn first_step(self) -> (f32, f32) {
        match self.widths {
            GridWidths::Content { first, step } => (first, step),
            GridWidths::Rail(_) => (0.0, 0.0),
        }
    }

    /// Whether the widths are finite and positive and the grid has a column. A rail grid not yet
    /// [`resolved`](Self::resolved) is not.
    pub fn valid(self) -> bool {
        let (first, step) = self.first_step();
        first.is_finite() && first > 0.0 && step.is_finite() && step > 0.0 && self.most > 0
    }

    /// `steps` kept between one column and [`most`](Self::most).
    pub fn clamp(self, steps: u16) -> u16 {
        steps.clamp(1, self.most.max(1))
    }

    /// The content's width at `steps` columns, kept within the grid's columns.
    pub fn width(self, steps: u16) -> f32 {
        let (first, step) = self.first_step();
        first + f32::from(self.clamp(steps) - 1) * step
    }

    /// The most columns whose width fits `width`, at least one.
    pub fn steps_within(self, width: f32) -> u16 {
        (1..=self.most.max(1)).rev().find(|steps| self.width(*steps) <= width + WIDTH_SLACK).unwrap_or(1)
    }

    /// Whether the cells of a tool rail `width` wide fill fewer rows than the width has columns: the rail lies flat, as
    /// a bar above or below its neighbor does, and its grip goes to the start of its row. False for a grid of content, for
    /// a rail grid not yet [`resolved`](Self::resolved) and for a width that is not finite.
    pub fn lies_flat(self, width: f32) -> bool {
        let (first, step) = self.first_step();
        if !self.rail || !self.valid() || !width.is_finite() {
            return false;
        }
        let columns = ((width - first + WIDTH_SLACK) / step).floor().max(0.0) + 1.0;
        (f32::from(self.most) / columns).ceil() < columns
    }

    /// The fewest columns at which `height`, the content's height at a width ([`width`](Self::width)), fits `room`;
    /// the most columns when none fits.
    pub fn steps_for_height(self, room: f32, mut height: impl FnMut(f32) -> f32) -> u16 {
        let most = self.most.max(1);
        (1..=most).find(|steps| height(self.width(*steps)) <= room + WIDTH_SLACK).unwrap_or(most)
    }

    /// The fewest columns more than `steps` at which `height`, the content's height at a width
    /// ([`width`](Self::width)), fits `room`; the most columns when none fits. The height need not fall as the width
    /// grows, so counts at or below `steps` are not tried.
    pub fn steps_above_for_height(self, steps: u16, room: f32, mut height: impl FnMut(f32) -> f32) -> u16 {
        let most = self.most.max(1);
        if steps >= most {
            return most;
        }
        (steps + 1..=most).find(|steps| height(self.width(*steps)) <= room + WIDTH_SLACK).unwrap_or(most)
    }
}

/// How far a width or height may pass the room and still fit it: the rounding of laid-out sizes.
const WIDTH_SLACK: f32 = 0.5;

/// A document a panel shows (a composition in a Timeline): a tab of the panel's group after the group's panel tabs,
/// whichever panel the group shows. Picking the tab shows the panel and reports
/// [`DockEvent::DocumentPicked`](super::DockEvent::DocumentPicked); its close button and a middle click report
/// [`DockEvent::DocumentClosed`](super::DockEvent::DocumentClosed); dragging it among the panel's other documents reports
/// [`DockEvent::DocumentMoved`](super::DockEvent::DocumentMoved). The host opens, shows, orders and closes documents by
/// editing the panel's spec; the dock never changes them. A document tab is not torn off and takes no panel tab drop.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct PanelDocument {
    /// The document's id, unique among the panel's documents.
    pub id: u64,
    /// The tab's text.
    pub label: Label,
    /// The data colour shown before the label ([`PanelSpec::swatch`]).
    pub swatch: Option<Option<Srgba>>,
    /// The tab shows a close button, where the group's tabs close.
    pub closable: bool,
    /// The panel shows this document: its tab is the selected tab while the panel is the one its group shows.
    pub shown: bool,
}

impl PanelDocument {
    /// The document `id` titled `label`: no swatch, not closable, not shown.
    pub fn new(id: u64, label: impl Into<Label>) -> Self {
        PanelDocument { id, label: label.into(), swatch: None, closable: false, shown: false }
    }

    /// The data colour before the label; `None` is the theme's empty swatch.
    #[must_use]
    pub fn swatch(mut self, color: Option<Srgba>) -> Self {
        self.swatch = Some(color);
        self
    }

    /// Whether the tab shows a close button.
    #[must_use]
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    /// Whether the panel shows this document.
    #[must_use]
    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }
}

/// What the dock reads of a panel: its name and icon, its size policy and how its floating window behaves. The
/// permissions of a panel (movable, floatable, closable, takes tabs, takes splits) belong to the dock model, not
/// to this spec.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PanelSpec {
    /// The panel's name: its tab text, its menu rows' target and the accessible name of its handles.
    pub label: Label,
    /// The icon of the panel's iconic form and flyout cell.
    pub icon: Option<IconSpec<'static>>,
    /// Body size limits. The heights are those of the room under the group's tab strip: the panel's own
    /// [`strip`](Self::strip) and [`footer`](Self::footer) are inside them, and the tab strip and a floating window's
    /// title row come on top. A docked group, a floating window and a flyout are no lower than that where the room around
    /// them allows it. The most height of a group of a dock column or a floating window is the tallest maximum of its
    /// panels; a group with a panel that has no maximum has none, whichever tab is active. Only the last open group grows
    /// past its most height: where every open group of the column is at its own, and during a drag of a divider in a
    /// column that scrolls. A tool rail alone in a compact floating window whose title band is its grip takes its measured
    /// height, even below the panel's least height.
    pub limits: SizeLimits,
    /// Padding around a dock group's panel body. Defaults to [`Pad::Regular`]. Document and
    /// [host](Self::host_body) bodies always use the whole body. Headers keep their own insets.
    pub body_pad: Pad,
    /// The panel's group is at least as wide as it measures at its least (`Proposal::Min`) with the panel shown, its
    /// padding included, on top of [`limits`](Self::limits): a dock area keeps a split, a dock column and a floating
    /// window holding the panel at least that wide, so the floor follows the body's content and the tokens it lays out
    /// with. The area measures the group once more in each pass that runs it as a dock group with the panel in front (a
    /// pass that replays a kept view keeps the width measured before), and applies the width from the next pass. It
    /// does not measure a minimized group, a group the host's `group_view` shows, or a `host_body` panel, whose
    /// measuring run takes the size it last took. A stepped column (one with steps and a valid panel
    /// [`grid`](Self::grid)) takes the widths of its steps and not the limits, so the measured width does not change it
    /// either.
    pub least_width_from_content: bool,
    /// How the panel's group sizes itself in a dock column until the user resizes it, and under
    /// [`FlyoutHeight::Docked`] the least height of its flyout. `None` shares the column's free height with the
    /// column's last open group, which fills it, and with the other groups that have none.
    pub heights: Option<DockHeights>,
    /// How tall the panel's flyout opens: at least its docked default height, or as tall as its body measures.
    pub flyout_height: FlyoutHeight,
    /// How much taller than its body measures the panel's flyout may be made, for a body that uses only so much more
    /// (a Color panel's ramp): a taller height the user gave the group, or one saved, shows at that limit while the
    /// panel is the one its group shows. A limit below the least height that the panel's [`limits`](Self::limits) give
    /// the flyout counts as that least height. `None` has no limit: a list uses any height.
    pub flyout_growth: Option<f32>,
    /// The least width the panel's flyout opens with, in points, for a body that needs more than its column of icons
    /// asks for when expanded. It applies while the panel is the one the flyout shows and until the user sizes the
    /// group's flyout, and is held to the most width of the panel's [`limits`](Self::limits). The flyout of a panel that
    /// asks is also at least the least width of those limits, both when it opens and after the user sizes it: when that
    /// least width is wider, it wins over the ask. `None`, like a width that is not a positive finite number, asks for
    /// none: the flyout opens with the column's expanded width, and the user can size it down to the dock's least width.
    pub flyout_width: Option<f32>,
    /// The size the panel floats at: its width and the most height it takes. `None`: the size of the group it floats
    /// out of, else `FloatSpace`'s default size.
    pub float_size: Option<Vec2>,
    /// The panel's floating window is as wide and as tall as its body measures (`Proposal::Ideal`), its title row
    /// above, at most the float area's size, and its edges do not resize it: a window of controls laid out once (a
    /// plugin editor), at least as wide as the panel's [`limits`](Self::limits) ask. It applies while every panel of
    /// the window has it. The body is measured in each pass that shows the window, so the window follows its content,
    /// at the place it keeps.
    pub float_fits_content: bool,
    /// Whether the panel's floating window may be an OS window of its own. A panel that disallows it keeps its
    /// window in the main window.
    pub allow_native: bool,
    /// Whether the edge grips can resize a floating window containing this panel. A window is resizable
    /// only when every panel in it allows resizing.
    pub allow_float_resize: bool,
    /// What an OS window holding the panel is for. A window holding any `WindowKind::Document` panel is a document
    /// window; the rest are tool windows.
    pub window_kind: WindowKind,
    /// A floating window that holds only such panels shows a compact title band: Close and the column's arrow on one
    /// line with no rule under it, and before them the grip mark while the band has room for it. The band moves the
    /// window and opens its menu as a title row does. A tool rail (a panel with a [`grid`](Self::grid)) that is the only
    /// group of such a window, in a column with steps (`Column::steps`), which the window fits to the rail's rows, shows
    /// no grip strip of its own while the band shows the grip mark: the window is then the band and the rail's rows. In a
    /// band too narrow for the mark, the rail keeps its grip strip, which moves the window.
    pub compact_window: bool,
    /// The panel is a document canvas: its group shows it without the tab and side drops of a panel group, and the
    /// host draws it with `DockPanels::group_view`.
    pub canvas: bool,
    /// The grid the panel lays its content in, which makes a column with steps whole content columns wide and as
    /// tall as its content. `None` for a panel that fills the width it gets.
    pub grid: Option<DockGrid>,
    /// What a dock area measured of a tool rail the docked tree shows above or below its neighbor
    /// ([`rail_heights`](Self::rail_heights)).
    pub rail_row: RailRow,
    /// The panel's toggle command: an iconic cell's face is `IconButton::command` of it, so the marker and the hint
    /// follow the command.
    pub command: Option<CommandRef>,
    /// The panel has a footer pinned under its body, which `DockPanels::footer` fills: it stays in view while the
    /// body scrolls.
    pub footer: bool,
    /// The panel has a strip pinned above its body, which `DockPanels::strip` fills (a strip of jump tabs over the
    /// body's sections): it stays in view while the body scrolls. The group then scrolls the body itself, so the body
    /// shows no scrolling container of its own, and the strip reads the body's scroll from its context.
    pub strip: bool,
    /// Centers the title and shows the panel menu at the reading start when
    /// [`DockConfig::titled_headers`](super::DockConfig::titled_headers) is enabled.
    pub menu_at_start: bool,
    /// A number after the panel's name on its tab, in faint type and in its accessible name ("Comments, 3"): what
    /// the panel lists.
    pub count: Option<usize>,
    /// A line of small faint text under the header row while the panel is the one its group shows ("2 replies").
    pub caption: Option<Label>,
    /// A data colour shown as a swatch before the name on the panel's tab: what the panel shows is labelled with it
    /// (a composition's label colour). `Some(None)` is the theme's empty swatch, for something without a colour; the
    /// swatch is not part of the tab's accessible name.
    pub swatch: Option<Option<Srgba>>,
    /// The documents the panel shows, as tabs of its group after the panel tabs ([`PanelDocument`]).
    pub documents: Vec<PanelDocument>,
    /// The panel shows no tab while it is alone in its group: the host's items in the group's header already name what
    /// it shows (a timeline's sequence tabs). The group is still dragged by its header's empty room, and among other
    /// panels the tab shows, as it is how the panel is reached.
    pub hide_lone_tab: bool,
    /// A double click on the panel's tab minimizes or restores its group where the dock turns that on
    /// ([`DockConfig::tab_double_click_minimizes`](super::DockConfig::tab_double_click_minimizes)); on by default. A
    /// panel turns it off for its own tab only: the group's other tabs, the strip's empty room, the drag band and the
    /// menus still minimize the group.
    pub tab_double_click_minimizes: bool,
    /// The panel's body is the app's own egui code: the dock hands `DockPanels::body`, `footer`, `group_header`,
    /// `rail_footer` and the group's `group_view` (while the panel is the one its group shows) a `Ui` with the style
    /// of the `Ui` the dock was shown in, so the code lays out as it does outside the dock, and runs them once per pass,
    /// in the pass's real run (a measuring run takes the size they last took). Other bodies lay out with
    /// the group's spacing, which framework components expect. An app moves onto the framework panel by panel by
    /// clearing it on each panel it ports.
    pub host_body: bool,
    /// The command scope the panel's body is an instance of: the scope's bindings match while focus is inside the
    /// body, as they do inside any container of the scope. `None` leaves the body in its group's scope.
    pub command_scope: Option<CommandScope>,
}

impl PanelSpec {
    /// A panel named `label` with no icon, no limits, no height policy and a tool window of its own when floated.
    pub fn new(label: impl Into<Label>) -> Self {
        PanelSpec {
            label: label.into(),
            icon: None,
            limits: SizeLimits::default(),
            body_pad: Pad::Regular,
            least_width_from_content: false,
            heights: None,
            flyout_height: FlyoutHeight::Docked,
            flyout_growth: None,
            flyout_width: None,
            float_size: None,
            float_fits_content: false,
            allow_native: true,
            allow_float_resize: true,
            window_kind: WindowKind::Tool,
            compact_window: false,
            canvas: false,
            grid: None,
            rail_row: RailRow::Unmeasured,
            command: None,
            footer: false,
            strip: false,
            menu_at_start: false,
            count: None,
            caption: None,
            swatch: None,
            documents: Vec::new(),
            hide_lone_tab: false,
            tab_double_click_minimizes: true,
            host_body: false,
            command_scope: None,
        }
    }

    /// Centers the title and puts the panel menu at the reading start when
    /// [`DockConfig::titled_headers`](super::DockConfig::titled_headers) is enabled.
    #[must_use]
    pub fn menu_at_start(mut self) -> Self {
        self.menu_at_start = true;
        self
    }

    /// The least and the most height of the panel where it is a tool rail alone in a group of the docked tree that lies
    /// above or below its neighbor ([`FrameRules::rail_heights`](super::tree::FrameRules::rail_heights)): the measured
    /// ones, else a row of its buttons at `sizes`. `None` for a rail the host leaves to the dock's own group, for heights
    /// [`FrameRules::rail_heights`](super::tree::FrameRules::rail_heights) does not take, and for any other panel.
    pub fn rail_heights(&self, sizes: &DockSizes) -> Option<[f32; 2]> {
        let grid = self.rail_grid(sizes)?;
        let heights = match self.rail_row {
            // A rail pads its buttons the same on every side, so one row is as tall as one column is wide.
            RailRow::Unmeasured => Some([grid.width(1); 2]),
            RailRow::Heights(heights) => Some(heights),
            RailRow::Group => None,
        };
        heights.filter(super::tree::valid_heights)
    }

    /// The panel's grid at `sizes` where it is a tool rail; `None` for any other panel.
    pub fn rail_grid(&self, sizes: &DockSizes) -> Option<DockGrid> {
        self.grid.filter(|grid| grid.is_rail()).map(|grid| grid.resolved(sizes)).filter(|grid| grid.valid())
    }

    /// The icon the panel shows in a collapsed column: its own, or the first letter of its name in a box.
    pub(crate) fn column_icon(&self) -> IconSpec<'static> {
        self.icon.clone().unwrap_or_else(|| IconSpec::initial(self.label.as_str()))
    }

    /// The command scope the panel's body is an instance of.
    #[must_use]
    pub fn command_scope(mut self, scope: Option<CommandScope>) -> Self {
        self.command_scope = scope;
        self
    }

    /// Shows `n` after the panel's name on its tab.
    #[must_use]
    pub fn count(mut self, n: usize) -> Self {
        self.count = Some(n);
        self
    }

    /// Shows `text` under the header row while the panel is shown.
    #[must_use]
    pub fn caption(mut self, text: impl Into<Label>) -> Self {
        self.caption = Some(text.into());
        self
    }

    /// Shows a swatch of `color` before the panel's name on its tab; `None` is the theme's empty swatch.
    #[must_use]
    pub fn swatch(mut self, color: Option<Srgba>) -> Self {
        self.swatch = Some(color);
        self
    }

    /// The documents the panel shows, as tabs of its group after the panel tabs.
    #[must_use]
    pub fn documents(mut self, documents: Vec<PanelDocument>) -> Self {
        self.documents = documents;
        self
    }

    /// Whether the panel shows no tab while it is alone in its group.
    #[must_use]
    pub fn hide_lone_tab(mut self, hide: bool) -> Self {
        self.hide_lone_tab = hide;
        self
    }

    /// Whether a double click on the panel's tab minimizes or restores its group
    /// ([`tab_double_click_minimizes`](Self::tab_double_click_minimizes)).
    #[must_use]
    pub fn tab_double_click_minimizes(mut self, on: bool) -> Self {
        self.tab_double_click_minimizes = on;
        self
    }

    /// The panel has a footer pinned under its body, which `DockPanels::footer` fills.
    #[must_use]
    pub fn footer(mut self) -> Self {
        self.footer = true;
        self
    }

    /// The panel has a strip pinned above its body, which `DockPanels::strip` fills, and its group scrolls the body.
    #[must_use]
    pub fn strip(mut self) -> Self {
        self.strip = true;
        self
    }

    /// The panel's toggle command.
    #[must_use]
    pub fn command(mut self, command: impl Into<CommandRef>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// The panel's icon.
    #[must_use]
    pub fn icon(mut self, icon: IconSpec<'static>) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Allows or disables edge resizing for a floating window containing this panel.
    #[must_use]
    pub fn allow_float_resize(mut self, allow: bool) -> Self {
        self.allow_float_resize = allow;
        self
    }

    /// Body size limits.
    #[must_use]
    pub fn limits(mut self, limits: SizeLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Insets the panel body by `pad`, including when the dock measures its content.
    #[must_use]
    pub fn body_pad(mut self, pad: Pad) -> Self {
        self.body_pad = pad;
        self
    }

    /// Sets the field `least_width_from_content`: the panel's group is at least as wide as it measures at its least.
    #[must_use]
    pub fn least_width_from_content(mut self) -> Self {
        self.least_width_from_content = true;
        self
    }

    /// The heights the panel asks for in a dock column.
    #[must_use]
    pub fn heights(mut self, heights: DockHeights) -> Self {
        self.heights = Some(heights);
        self
    }

    /// How tall the panel's flyout opens.
    #[must_use]
    pub fn flyout_height(mut self, height: FlyoutHeight) -> Self {
        self.flyout_height = height;
        self
    }

    /// How much taller than its body measures the panel's flyout may be made, in points. A limit below the least height
    /// that the panel's [`limits`](Self::limits) give the flyout counts as that least height. A non-finite or negative
    /// growth sets no limit.
    #[must_use]
    pub fn flyout_growth(mut self, growth: f32) -> Self {
        self.flyout_growth = (growth.is_finite() && growth >= 0.0).then_some(growth);
        self
    }

    /// The least width the panel's flyout opens with, in points, until the user sizes it, held to the most width of the
    /// panel's [`limits`](Self::limits); their least width wins when it is wider. A width that is not a positive finite
    /// number asks for none.
    #[must_use]
    pub fn flyout_width(mut self, width: f32) -> Self {
        self.flyout_width = (width.is_finite() && width > 0.0).then_some(width);
        self
    }

    /// The size the panel floats at.
    #[must_use]
    pub fn float_size(mut self, size: Vec2) -> Self {
        self.float_size = Some(size);
        self
    }

    /// Sets the field `float_fits_content`: the panel's floating window is its body's size and does not resize.
    #[must_use]
    pub fn float_fits_content(mut self) -> Self {
        self.float_fits_content = true;
        self
    }

    /// Whether the floating window may be an OS window of its own.
    #[must_use]
    pub fn allow_native(mut self, allow: bool) -> Self {
        self.allow_native = allow;
        self
    }

    /// What an OS window holding the panel is for.
    #[must_use]
    pub fn window_kind(mut self, kind: WindowKind) -> Self {
        self.window_kind = kind;
        self
    }

    /// A floating window holding only such panels shows a compact title band ([`compact_window`](Self::compact_window)).
    #[must_use]
    pub fn compact_window(mut self) -> Self {
        self.compact_window = true;
        self
    }

    /// The panel is a document canvas.
    #[must_use]
    pub fn canvas(mut self) -> Self {
        self.canvas = true;
        self
    }

    /// The panel's body is the app's own egui code (`host_body`).
    #[must_use]
    pub fn host_body(mut self) -> Self {
        self.host_body = true;
        self
    }

    /// The grid the panel lays its content in.
    #[must_use]
    pub fn grid(mut self, grid: DockGrid) -> Self {
        self.grid = Some(grid);
        self
    }
}
