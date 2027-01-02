//! The widths of dock columns and the heights of the groups stacked in one.

use crate::contract::SizeLimits;
use crate::docking::{DockGrid, DockHeights, DockSizes, PanelSpec};
use craft_behavior::Flow;
use craft_behavior::dock::{Action, Column, DockEdge, Group, Layout};
use egui::{Pos2, Rect};
use std::hash::Hash;

/// The width bounds of an expanded column: no narrower than `least` or the widest minimum of its panels, no wider
/// than the narrowest maximum.
pub fn width_bounds(least: f32, limits: impl IntoIterator<Item = SizeLimits>) -> (f32, f32) {
    let (mut lo, mut hi) = (least, f32::INFINITY);
    for limit in limits {
        lo = lo.max(limit.min.x);
        hi = hi.min(limit.max.map_or(f32::INFINITY, |max| max.x));
    }
    (lo, hi.max(lo))
}

/// Column widths that fit `room`. Each entry is `(width, floor)`: a column with a floor shrinks in proportion, never
/// below its floor; one without keeps its width. A dock saved on a larger screen still fits as far as the floors
/// allow.
pub fn fit_widths(columns: &[(f32, Option<f32>)], room: f32) -> Vec<f32> {
    let total: f32 = columns.iter().map(|(width, _)| *width).sum();
    if total <= room {
        return columns.iter().map(|(width, _)| *width).collect();
    }
    let bounded: Vec<(f32, (f32, f32))> =
        columns.iter().map(|&(width, floor)| (width, (floor.map_or(width, |floor| floor.min(width)), width))).collect();
    scale_widths(&bounded, room)
}

/// The cells of a dock's columns in the dock's `rect`, from its window edge `edge` inwards, each the dock's full
/// height: the columns' natural widths ([`DockSizes::natural`]) fitted into the dock's width ([`fit_widths`]). `flow`
/// is the flow of the area the dock is in, which mirrors the edges for right-to-left.
pub fn column_cells<P>(
    columns: &[Column<P>],
    rect: Rect,
    edge: DockEdge,
    flow: Flow,
    sizes: &DockSizes,
    spec: &dyn Fn(&P) -> PanelSpec,
) -> Vec<Rect> {
    let widths = fit_widths(&sizes.natural(columns, spec), rect.width());
    let reading = flow.to_physical(rect);
    let start = edge == DockEdge::Start;
    let mut cursor = if start { reading.left() } else { reading.right() };
    widths
        .into_iter()
        .map(|width| {
            let span = if start { (cursor, cursor + width) } else { (cursor - width, cursor) };
            cursor = if start { span.1 } else { span.0 };
            flow.to_physical(Rect::from_x_y_ranges(span.0..=span.1, reading.y_range()))
        })
        .collect()
}

impl DockSizes {
    /// The grid and steps of a stepped column: its [`Column::steps`] and the [`DockGrid`] of its first panel that
    /// declares a valid one, in these sizes (a [`DockGrid::rail`] takes their rail widths). `None` for a column without
    /// steps or whose panels declare none, which sizes as any other. Every dock reads a panel's grid through here.
    pub fn stepped<P>(&self, column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> Option<(DockGrid, u16)> {
        let steps = column.steps?;
        let grid = column.panels().find_map(|panel| self.grid(panel, spec))?;
        Some((grid, grid.clamp(steps)))
    }

    /// The valid grid `panel` declares, in these sizes.
    fn grid<P>(&self, panel: &P, spec: &dyn Fn(&P) -> PanelSpec) -> Option<DockGrid> {
        spec(panel).grid.map(|grid| grid.resolved(self)).filter(|grid| grid.valid())
    }

    /// The action that gives steps to the toolbar column that a move of `moved`, from `before` to `after`, left
    /// without them; `moved` is the panel the move names. The column gets one step. In a floating window exactly as wide
    /// as a higher count of steps it gets that count: a dock area opens such a window for a toolbar that is too tall for
    /// the area at one step. The steps are those of the grid the window shows with, of its first panel that is `shown`:
    /// a panel the area hides stays in the column. Where none is shown they are those of its first panel: a revealed dock
    /// hides again as the drop that took a toolbar out of it is applied.
    ///
    /// A toolbar column is one whose panels all declare a valid [`DockGrid`]. Only a column holds steps, so a toolbar
    /// that leaves a frame of the tree (the bottom of the window), or a column it shared with a panel without a grid,
    /// brings none. A toolbar column a host set without steps keeps the width it was given: when it moves, when another
    /// toolbar joins it, and in the column a toolbar that leaves it gets. Apply the action after the move; a dock area
    /// does so for its own moves.
    pub fn missing_steps<P: Clone + Eq + Hash>(
        &self,
        before: &Layout<P>,
        after: &Layout<P>,
        moved: &P,
        spec: &dyn Fn(&P) -> PanelSpec,
        shown: &dyn Fn(&P) -> bool,
    ) -> Option<Action<P>> {
        // The toolbar column without steps that `panel` is in.
        let unstepped = |layout: &Layout<P>, panel: &P| {
            let column = layout.place(panel).and_then(|place| layout.column(&place).cloned())?;
            (column.steps.is_none() && column.panels().all(|panel| self.grid(panel, spec).is_some())).then_some(column)
        };
        if before.same_arrangement(after) {
            return None;
        }
        let made = unstepped(after, moved)?;
        let kept = made.panels().any(|panel| unstepped(before, panel).is_some());
        if kept {
            return None;
        }
        let window = after.floating.iter().find(|window| window.contains(moved)).map(|window| window.rect.width());
        let first = made.panels().find(|panel| shown(panel)).or_else(|| made.panels().next());
        let grid = first.and_then(|panel| self.grid(panel, spec));
        let steps = window.zip(grid).and_then(|(width, grid)| {
            let steps = grid.steps_within(width);
            ((grid.width(steps) - width).abs() <= 0.5).then_some(steps)
        });
        Some(Action::set_column_steps(moved.clone(), steps.unwrap_or(1)))
    }
}

/// Column widths that add up to `total` as far as their bounds allow. Each entry is `(width, (lo, hi))`. The
/// columns that can still move towards `total` scale by one factor; a column that reaches a bound stops there and
/// the others take the rest, so a total past the bounds ends at their sum.
pub fn scale_widths(columns: &[(f32, (f32, f32))], total: f32) -> Vec<f32> {
    let bounds: Vec<(f32, f32)> = columns.iter().map(|&(_, (lo, hi))| (lo, hi.max(lo))).collect();
    let mut widths: Vec<f32> = columns.iter().zip(&bounds).map(|((width, _), (lo, hi))| width.clamp(*lo, *hi)).collect();
    // Every pass that misses the total pins at least one more column to a bound.
    for _ in 0..=columns.len() {
        let sum: f32 = widths.iter().sum();
        let grow = total > sum;
        let free = |(width, (lo, hi)): (&f32, &(f32, f32))| if grow { *width < *hi } else { *width > *lo };
        let flex: f32 = widths.iter().zip(&bounds).filter(|pair| free(*pair)).map(|(width, _)| *width).sum();
        if (total - sum).abs() < 0.01 || flex <= 0.0 {
            break;
        }
        let scale = ((total - (sum - flex)) / flex).max(0.0);
        let free_now: Vec<bool> = widths.iter().zip(&bounds).map(free).collect();
        for ((width, (lo, hi)), free) in widths.iter_mut().zip(&bounds).zip(free_now) {
            if free {
                *width = (*width * scale).clamp(*lo, *hi);
            }
        }
    }
    widths
}

/// A group of a column as [`group_heights`] sizes it. Heights include the tab strip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct GroupSize {
    /// Only the strip shows.
    pub minimized: bool,
    /// The height the user set; `None` or not finite when the group was never resized.
    pub saved: Option<f32>,
    /// The least height.
    pub min: f32,
    /// The most height; `None` or not a number when the group takes any height. One under `min` counts as `min`.
    pub most: Option<f32>,
    /// The heights the panels ask for, with the strip added to `fill` only when it is above 0, so 0 still means the
    /// group asks for no more than its minimum when it fills the column.
    pub content: Option<DockHeights>,
}

impl GroupSize {
    /// The least height while scrolling, including a finite height assigned by the user, within the group's limits.
    pub(super) fn floor(&self, strip: f32) -> f32 {
        if self.minimized { strip } else { self.saved.filter(|height| height.is_finite()).map_or(self.min, |height| self.within(height)) }
    }

    /// The most height of the open group, no less than its minimum; `f32::INFINITY` when it has none.
    pub(super) fn highest(&self) -> f32 {
        self.most.filter(|most| !most.is_nan()).map_or(f32::INFINITY, |most| most.max(self.min))
    }

    /// The height nearest to `height` within the limits of the open group: its minimum for a height that is not a number.
    fn within(&self, height: f32) -> f32 {
        height.max(self.min).min(self.highest())
    }

    /// An open group no shorter than `min` that was never resized, has no most height and asks for no heights.
    pub fn new(min: f32) -> Self {
        GroupSize { minimized: false, saved: None, min, most: None, content: None }
    }
}

/// The heights of stacked groups in a column body `room` high. The column's last open group fills it: it takes what
/// is left, and asks for its fill height (its minimum when its fill is 0). Groups the user never resized that ask
/// for no heights share what is left with it. Minimized groups take `strip`, other groups with a saved height keep
/// it, and the rest take their default height. Default heights shrink towards their compact heights until the
/// filling groups get their fill height, nearest the filling groups first; then every height shrinks in proportion
/// towards its minimum.
///
/// No group is taller than its most height while another open group can take the room. When the filling groups are at
/// theirs, the groups at their default height grow up to their own, then the groups with a saved height, each time
/// nearest the filling groups first. Only when every open group is at its most height does the last one grow past it.
pub fn group_heights(groups: &[GroupSize], strip: f32, room: f32) -> Vec<f32> {
    let saved = |group: &GroupSize| group.saved.filter(|height| height.is_finite());
    let open: Vec<usize> = (0..groups.len()).filter(|at| groups.get(*at).is_some_and(|group| !group.minimized)).collect();
    let last = open.last().copied();
    let shared: Vec<usize> = open
        .iter()
        .copied()
        .filter(|at| Some(*at) == last || groups.get(*at).is_some_and(|group| saved(group).is_none() && group.content.is_none()))
        .collect();
    let sized: Vec<usize> = open.iter().copied().filter(|at| !shared.contains(at)).collect();
    let (mut defaulted, mut kept): (Vec<usize>, Vec<usize>) =
        sized.iter().copied().partition(|at| groups.get(*at).is_some_and(|group| saved(group).is_none()));
    let distance = |at: &usize| shared.iter().map(|shared| shared.abs_diff(*at)).min();
    defaulted.sort_by_cached_key(distance);
    let mut heights: Vec<f32> = groups
        .iter()
        .enumerate()
        .map(|(at, group)| {
            if group.minimized {
                strip
            } else if shared.contains(&at) {
                0.0
            } else {
                group.within(saved(group).or(group.content.map(|content| content.default)).unwrap_or(group.min))
            }
        })
        .collect();
    let mins: Vec<f32> = groups.iter().map(|group| if group.minimized { strip } else { group.min }).collect();
    let compacts: Vec<f32> = groups.iter().zip(&mins).map(|(group, min)| group.content.map_or(*min, |content| content.compact).max(*min)).collect();
    let fill: f32 =
        shared.iter().filter_map(|at| groups.get(*at)).map(|group| group.within(group.content.map_or(group.min, |content| content.fill))).sum();
    let mut deficit = heights.iter().sum::<f32>() + fill - room;
    for at in &defaulted {
        if deficit <= 0.0 {
            break;
        }
        if let (Some(height), Some(floor)) = (heights.get_mut(*at), compacts.get(*at)) {
            let give = (*height - floor).clamp(0.0, deficit);
            *height -= give;
            deficit -= give;
        }
    }
    let shared_min: f32 = shared.iter().filter_map(|at| mins.get(*at)).sum();
    give_way(&mut heights, &sized, &mins, shared_min - room);
    let free = (room - heights.iter().sum::<f32>()).max(0.0);
    share_evenly(&mut heights, &shared, groups, free);
    let Some((last, filling)) = last.and_then(|at| Some((at, groups.get(at)?))) else { return heights };
    // The last group has room left over only at its most height.
    let mut spare = room - heights.iter().sum::<f32>();
    if spare > 0.0 && heights.get(last).is_some_and(|height| *height >= filling.highest()) {
        kept.sort_by_cached_key(distance);
        for at in defaulted.iter().chain(&kept) {
            if let (Some(height), Some(group)) = (heights.get_mut(*at), groups.get(*at)) {
                let grown = (group.highest() - *height).min(spare).max(0.0);
                *height += grown;
                spare -= grown;
            }
        }
        if let Some(height) = heights.get_mut(last) {
            *height += spare.max(0.0);
        }
    }
    heights
}

/// Splits `room` evenly between the `which` groups, each within its limits: what a group held at a limit leaves or
/// takes changes the share of the others. The heights add up to `room` as far as the limits allow.
fn share_evenly(heights: &mut [f32], which: &[usize], groups: &[GroupSize], room: f32) {
    let mut rest = room;
    let mut pending: Vec<(usize, GroupSize)> = which.iter().filter_map(|at| Some((*at, *groups.get(*at)?))).collect();
    while !pending.is_empty() {
        let share = rest / pending.len() as f32;
        // Above 0 the minimums ask for more than the most heights leave, so the groups at their minimum are settled and
        // the others share anew; below 0 those at their most height are.
        let excess: f32 = pending.iter().map(|(_, group)| group.within(share) - share).sum();
        let (settled, open): (Vec<_>, Vec<_>) =
            pending.iter().copied().partition(|(_, group)| (excess > 0.0 && share < group.min) || (excess < 0.0 && share > group.highest()));
        let done = settled.is_empty();
        for (at, group) in if done { &open } else { &settled } {
            if let Some(height) = heights.get_mut(*at) {
                *height = group.within(share);
                rest -= *height;
            }
        }
        if done {
            break;
        }
        pending = open;
    }
}

/// Shrinks the `which` heights in proportion towards their `floors` until the column's heights plus `extra` fit, or
/// every one is at its floor.
fn give_way(heights: &mut [f32], which: &[usize], floors: &[f32], extra: f32) {
    let deficit = heights.iter().sum::<f32>() + extra;
    let slack: f32 = which.iter().filter_map(|at| Some((heights.get(*at)? - floors.get(*at)?).max(0.0))).sum();
    if deficit > 0.0 && slack > 0.0 {
        let take = deficit.min(slack) / slack;
        for at in which {
            if let (Some(height), Some(floor)) = (heights.get_mut(*at), floors.get(*at)) {
                *height -= (*height - floor).max(0.0) * take;
            }
        }
    }
}

/// The rects of groups `heights` high, stacked from the top of `area`.
pub fn stacked(area: Rect, heights: &[f32]) -> Vec<Rect> {
    let mut top = area.top();
    heights
        .iter()
        .map(|height| {
            let rect = Rect::from_min_max(Pos2::new(area.left(), top), Pos2::new(area.right(), top + height));
            top += height;
            rect
        })
        .collect()
}

/// The height of the groups of `column` stacked at their least heights: each minimized group's strip, and each open
/// group's minimum or the height the user gave it, whichever is taller, but no more than its most height. The last open
/// group counts only its minimum, since it fills the column whatever height it was given. A scrolling body needs at least
/// this height to hold those floors. A scrolling [`DockColumn`](super::DockColumn) uses
/// [`saved_height_floors`](super::DockColumn::saved_height_floors) to enforce them in its sizing plan.
pub fn stacked_height<P>(column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec, sizes: &DockSizes) -> f32 {
    floors(&group_sizes(column, spec, sizes), sizes.strip).iter().sum()
}

/// [`stacked_height`] with the last open group at the height the user gave it too: the least height of a body that is
/// sized to its groups, such as a floating window that fits its content. A divider moved up in such a body gives the
/// last group the height it takes from the group above, so the body keeps its height and the divider can go back. A
/// group open alone has no divider, so it counts its minimum as in [`stacked_height`].
pub fn stacked_saved_height<P>(column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec, sizes: &DockSizes) -> f32 {
    if column.groups.iter().filter(|group| !group.minimized).count() < 2 {
        return stacked_height(column, spec, sizes);
    }
    group_sizes(column, spec, sizes).iter().map(|group| group.floor(sizes.strip)).sum()
}

/// The least and the most height of the groups of `column` in a body the user resizes, such as a floating window's: each
/// minimized group's strip, and each open group's strip with the tallest minimum and the tallest maximum of its panels
/// ([`PanelSpec::limits`]). A group's minimum is never under the dock's least group height ([`DockSizes::least`]), and a
/// maximum under its group's minimum counts as that minimum. An open group whose tabs are hidden counts no strip. The
/// most height is `f32::INFINITY` where a panel of an open group has no maximum, or one that is not a number, and where
/// no group is open. The heights the user gave the groups do not count, so a body that is too short for those scrolls
/// its groups ([`stacked_height`]).
pub fn column_height_limits<P>(column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec, sizes: &DockSizes) -> [f32; 2] {
    let limits = column.groups.iter().map(|group| {
        if group.minimized {
            return [sizes.strip; 2];
        }
        let specs: Vec<PanelSpec> = group.panels.iter().map(spec).collect();
        let (strip, least) = (strip_over(group, sizes), least_body(&specs, sizes));
        [strip + least, strip + most_body(&specs, least)]
    });
    let [least, most] = limits.fold([0.0; 2], |[least, most], [low, high]| [least + low, most + high]);
    [least, if column.groups.iter().all(|group| group.minimized) { f32::INFINITY } else { most }]
}

/// The least height of the body of a group of panels with `specs`: the tallest of their minimums
/// ([`PanelSpec::limits`]), and no less than the least height of a group.
pub(in crate::docking) fn least_body<'s>(specs: impl IntoIterator<Item = &'s PanelSpec>, sizes: &DockSizes) -> f32 {
    specs.into_iter().map(|spec| spec.limits.min.y).fold(sizes.least, f32::max)
}

/// The most height of the body of a group of panels with `specs`, whose least height is `least`: the tallest of their
/// maximums ([`PanelSpec::limits`]), and no less than `least`. `f32::INFINITY` where a panel has no maximum, or one that
/// is not a number.
fn most_body(specs: &[PanelSpec], least: f32) -> f32 {
    let most = |spec: &PanelSpec| spec.limits.max.map(|max| max.y).filter(|most| !most.is_nan()).unwrap_or(f32::INFINITY);
    specs.iter().map(most).fold(least, f32::max)
}

/// The height of the tab strip over the body of `group` with the room under it. A group whose tabs are hidden shows no
/// strip, unless it is minimized, when the strip is all it shows.
fn strip_over<P>(group: &Group<P>, sizes: &DockSizes) -> f32 {
    if group.tabs_hidden && !group.minimized { 0.0 } else { sizes.open_strip() }
}

/// The difference in points that counts as none between two heights: above the rounding of sums of heights, below what
/// shows on a screen.
pub(super) const ROUNDING: f32 = 0.1;

/// Whether groups that need the height `least` scroll in a column `room` high. A drag of a divider to its limit makes
/// the two equal, so a rounding error between them does not start a scroll.
pub fn column_scrolls(least: f32, room: f32) -> bool {
    least > room + ROUNDING
}

/// The [`GroupSize::floor`] of each group, except that the last open group counts only its minimum: it fills the
/// column, and [`group_heights`] does not read its saved height.
fn floors(groups: &[GroupSize], strip: f32) -> Vec<f32> {
    let filling = groups.iter().rposition(|group| !group.minimized);
    groups.iter().enumerate().map(|(at, group)| if Some(at) == filling { group.min } else { group.floor(strip) }).collect()
}

/// The heights of stacked groups in a scrolling column body `room` high: their [`floors`], with the room those leave
/// given to the last open group. The other groups take none of it, so while the body keeps its height during a divider
/// drag, only the groups the divider moves change.
pub(super) fn scrolled_heights(groups: &[GroupSize], strip: f32, room: f32) -> Vec<f32> {
    let mut heights = floors(groups, strip);
    let spare = (room - heights.iter().sum::<f32>()).max(0.0);
    if let Some(filling) = groups.iter().rposition(|group| !group.minimized).and_then(|at| heights.get_mut(at)) {
        *filling += spare;
    }
    heights
}

/// The sizes of the groups of `column` for [`group_heights`]: the strip added to the tallest minimum and the tallest
/// maximum of a group's panels (no most height where one of them has no maximum), and the largest of each of their
/// [`DockHeights`] with the strip added; a group whose tabs are hidden adds none.
pub(super) fn group_sizes<P>(column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec, sizes: &DockSizes) -> Vec<GroupSize> {
    column
        .groups
        .iter()
        .map(|group| {
            let specs: Vec<PanelSpec> = group.panels.iter().map(spec).collect();
            let (strip, body) = (strip_over(group, sizes), least_body(&specs, sizes));
            let content = specs
                .iter()
                .filter_map(|spec| spec.heights.filter(|heights| heights.valid()))
                .reduce(|a, b| DockHeights::new(a.default.max(b.default)).compact(a.compact.max(b.compact)).fill(a.fill.max(b.fill)))
                .map(|heights| {
                    DockHeights::new(heights.default + strip).compact(heights.compact.min(heights.default) + strip).fill(if heights.fill > 0.0 {
                        heights.fill + strip
                    } else {
                        0.0
                    })
                });
            let mut size = GroupSize::new(strip + body);
            size.minimized = group.minimized;
            size.saved = group.height;
            size.most = Some(strip + most_body(&specs, body)).filter(|most| most.is_finite());
            size.content = content;
            size
        })
        .collect()
}

#[cfg(feature = "suite")]
pub(crate) mod trials {
    use super::{DockHeights, DockSizes, PanelSpec, SizeLimits, column_height_limits, group_sizes, stacked_height};
    use crate::testing::trial;
    use craft_behavior::dock::{Column, Group};
    use egui::Vec2;

    /// The most width of the panels that have a most height.
    const WIDEST: f32 = 400.0;

    /// The height limits of a column count every group: an open one its strip with the tallest minimum and maximum of its
    /// tabs, no strip where its tabs are hidden, and a minimized one its strip alone. A panel without a maximum takes the
    /// column's away, and so does a column with no open group. A height the user gave a group does not count, though the
    /// column scrolls below it.
    #[trial]
    fn a_columns_height_limits_count_each_groups_strip_and_tallest_panel() {
        let sizes = DockSizes::of(&egui::Context::default());
        let (strip, shut) = (sizes.open_strip(), sizes.strip);
        // Panels 1 and 2 have both limits, panel 3 a maximum under the least height of a group, panel 4 one that is not a
        // number, any other panel none.
        let limited = |least: f32, most: f32| SizeLimits::new(Vec2::new(0.0, least), Vec2::new(WIDEST, most));
        let spec = |panel: &u8| {
            let limits = match panel {
                1 => limited(120.0, 300.0),
                2 => limited(90.0, 500.0),
                3 => limited(0.0, 1.0),
                4 => limited(0.0, f32::NAN),
                _ => SizeLimits::default(),
            };
            PanelSpec::new("Panel").limits(limits)
        };
        let group = |panels: &[u8], change: fn(&mut Group<u8>)| {
            let mut group = Group::new(panels.to_vec(), 0);
            change(&mut group);
            group
        };
        let open = |panels: &[u8]| group(panels, |_| {});
        let minimized = |panels: &[u8]| group(panels, |group| group.minimized = true);
        let hidden = |panels: &[u8]| group(panels, |group| group.tabs_hidden = true);
        let sized = |panels: &[u8]| group(panels, |group| group.height = Some(700.0));
        let endless = f32::INFINITY;
        let cases = [
            ("one panel", vec![open(&[1])], [strip + 120.0, strip + 300.0]),
            ("tabs", vec![open(&[2, 1])], [strip + 120.0, strip + 500.0]),
            ("a tab without limits", vec![open(&[0, 1])], [strip + 120.0, endless]),
            ("no limits", vec![open(&[0])], [strip + sizes.least, endless]),
            ("a low maximum", vec![open(&[3])], [strip + sizes.least, strip + sizes.least]),
            ("a maximum that is not a number", vec![open(&[4])], [strip + sizes.least, endless]),
            ("hidden tabs", vec![hidden(&[1])], [120.0, 300.0]),
            ("two groups", vec![open(&[1]), open(&[2])], [2.0 * strip + 210.0, 2.0 * strip + 800.0]),
            ("a minimized group", vec![minimized(&[2]), open(&[1])], [shut + strip + 120.0, shut + strip + 300.0]),
            ("no open group", vec![minimized(&[1]), minimized(&[2])], [2.0 * shut, endless]),
            ("a height the user gave", vec![sized(&[1]), open(&[2])], [2.0 * strip + 210.0, 2.0 * strip + 800.0]),
        ];
        for (name, groups, [least, most]) in cases {
            let got = column_height_limits(&Column::new(groups), &spec, &sizes);
            assert!((got[0] - least).abs() < 1e-3, "{name}: the least height is {least}: {got:?}");
            assert!(got[1] == most || (got[1] - most).abs() < 1e-3, "{name}: the most height is {most}: {got:?}");
        }
        let column = Column::new(vec![sized(&[1]), open(&[2])]);
        let [least, _] = column_height_limits(&column, &spec, &sizes);
        assert!(stacked_height(&column, &spec, &sizes) > least, "the column scrolls under the height the user gave");
    }

    /// A group whose tabs are hidden counts no strip in its least and asked heights; minimized, it still shows its
    /// strip and counts it.
    #[trial]
    fn a_group_with_hidden_tabs_counts_no_strip_in_its_sizes() {
        let sizes = DockSizes::of(&egui::Context::default());
        assert!(sizes.strip > 0.0, "the strip has a height");
        let mut hidden = Group::new(vec![1_u8], 0);
        hidden.tabs_hidden = true;
        let mut minimized = hidden.clone();
        minimized.minimized = true;
        let column = Column::new(vec![Group::new(vec![0_u8], 0), hidden, minimized]);
        let spec = |_: &u8| PanelSpec::new("Panel").heights(DockHeights::new(200.0));
        let got = group_sizes(&column, &spec, &sizes);
        let default = |at: usize| got[at].content.map(|heights| heights.default);
        assert!((got[0].min - got[1].min - sizes.open_strip()).abs() < 1e-3, "hidden tabs drop the strip from the least height");
        assert_eq!(default(0).zip(default(1)).map(|(shown, hidden)| shown - hidden), Some(sizes.open_strip()), "and from the asked one");
        assert!((got[2].min - got[0].min).abs() < 1e-3, "a minimized group counts its strip");
    }
}
