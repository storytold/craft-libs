//! The data of a tool rail: tools, slots and the tool each slot showed last.

use crate::contract::{Props as _, Show, TooltipSpec};
use crate::primitives::IconSpec;
use crate::runtime::commands::CommandRef;
use crate::runtime::env::Label;
use egui::Ui;

/// Names a slot of the rail. The host numbers its slots; [`LastUsed`] remembers a tool under it.
pub type SlotId = u32;

/// One tool of a slot. A tool is a command: the command gives the label, the icon, the chord and the enabled state,
/// and picking the tool runs it. An [`icon`](RailTool::icon) of the tool's own replaces the command's.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps, crate::contract::PlainData)]
#[non_exhaustive]
pub struct RailTool<T> {
    /// The host's identifier for the tool, reported when the tool is selected.
    pub id: T,
    /// The command the tool runs.
    #[plain_data(assume = "a command reference owns its id and JSON parameters and has no interior mutability")]
    pub command: CommandRef,
    /// The tool's script name, the per-entry key of its slot button and flyout row under the rail's key.
    pub key: Option<std::sync::Arc<str>>,
    /// The icon the tool shows in place of its command's: the app's own artwork, a value glyph, where the icon sets
    /// have none.
    #[plain_data(assume = "an icon is a value: an SVG name, a colour or a 'static glyph compared by address, never written through")]
    pub icon: Option<IconSpec<'static>>,
    /// The name of the row that a right click on the tool's button adds under the slot's tools.
    pub settings: Option<Label>,
}

impl<T> RailTool<T> {
    /// A tool reported as `id` that runs `command`, showing its command's icon.
    pub fn new(id: T, command: impl Into<CommandRef>) -> Self {
        RailTool { id, command: command.into(), key: None, icon: None, settings: None }
    }

    /// A right click or the Menu key on the button that shows the tool opens a menu that ends with a row named `label`,
    /// for the tool's settings. Running the row reports the tool in [`ToolRailOutput::settings`]. The row comes after the
    /// slot's tools and a rule; a slot with this tool alone shows only the row. A flyout opened any other way has no such
    /// row, and the button of a tool alone in its slot keeps no corner triangle.
    ///
    /// [`ToolRailOutput::settings`]: super::ToolRailOutput::settings
    #[must_use]
    pub fn settings(mut self, label: impl Into<Label>) -> Self {
        self.settings = Some(label.into());
        self
    }

    /// The tool's script name: the slot button that shows it is `<rail key>.<key>` and its flyout row
    /// `<rail key>.select.<key>`.
    #[must_use]
    pub fn key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Shows `icon` for the tool, on its rail button, its flyout row and its drawer row, in place of its command's
    /// icon: an app's own tool artwork (`IconSpec::glyph`).
    #[must_use]
    pub fn icon(mut self, icon: impl Into<IconSpec<'static>>) -> Self {
        self.icon = Some(icon.into());
        self
    }
}

/// A group of tools that share one button; its flyout lists them.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps, crate::contract::PlainData)]
#[non_exhaustive]
pub struct ToolSlot<T> {
    /// The slot's name, chosen by the host; keys the remembered last-used tool.
    pub id: SlotId,
    /// The tools the slot's flyout lists. The button shows the current or last-used tool, else the first enabled one.
    pub tools: Vec<RailTool<T>>,
    /// The slot ends a group of tools: the rail leaves a gap after it.
    pub group_end: bool,
    /// The caption of the group the slot starts.
    pub caption: Option<Label>,
}

impl<T> ToolSlot<T> {
    /// A slot that does not end a group.
    pub fn new(id: SlotId, tools: Vec<RailTool<T>>) -> Self {
        ToolSlot { id, tools, group_end: false, caption: None }
    }

    /// A slot that ends a group of tools: the rail leaves a gap after it, before the next slot. In two columns the
    /// gap follows the row that holds the slot.
    pub fn ending_group(id: SlotId, tools: Vec<RailTool<T>>) -> Self {
        ToolSlot { id, tools, group_end: true, caption: None }
    }

    /// The slot starts a group captioned `caption`.
    #[must_use]
    pub fn captioned(mut self, caption: impl Into<Label>) -> Self {
        self.caption = Some(caption.into());
        self
    }
}

/// The tips of a rail's tools: where a tool `has` one, its button (and the flyout's row) shows it in place of the
/// command tooltip.
///
/// The rail's grid replays its last run while the pointer is away from it and its inputs are unchanged. Its key holds
/// which tools `has` a tip and the [`revision`](ToolTips::revision). A tip's body shows while the pointer rests on a
/// button, when the grid runs in every pass, or while a button holds keyboard focus, when the grid may replay the tip
/// it showed: change the revision when a body changes then.
pub trait ToolTips<T> {
    /// Whether `tool` has a tip.
    fn has(&self, tool: &T) -> bool;

    /// Shows the tip of `tool`.
    fn show(&self, tool: &T, ui: &mut Ui);

    /// Whether these rich tips follow a separate host preference and may show when plain tooltips are disabled.
    /// Only tools for which [`has`](Self::has) is true can show independently.
    fn independent_of_plain_tooltips(&self) -> bool {
        false
    }

    /// Seconds the pointer rests on a tool before its tip shows, in place of the delay every tooltip has. `None` keeps
    /// that delay. A tip that follows another one still shows at once.
    ///
    /// Only tips [independent of plain tooltips](Self::independent_of_plain_tooltips) have a delay of their own: the
    /// others stand in for the tool's plain tooltip and wait as it does.
    fn delay(&self) -> Option<f64> {
        None
    }

    /// A number the host changes when a tip's body changes while the tip may show without the pointer over the rail.
    /// `0` unless the host sets one.
    fn revision(&self) -> u64 {
        0
    }
}

/// Shows a toolbar control with the host's rich tip for `tool`, or with its normal tooltip.
pub(crate) fn show_tooltip<T, C: Show>(control: C, ui: &mut Ui, tips: Option<&dyn ToolTips<T>>, tool: &T) -> C::Output {
    let Some(tips) = tips.filter(|tips| tips.has(tool)) else { return control.show(ui) };
    let control = if tips.independent_of_plain_tooltips() {
        let spec = TooltipSpec::new(Label::Empty).independent_rich_content();
        control.tooltip(match tips.delay() {
            Some(delay) => spec.delay(delay),
            None => spec,
        })
    } else {
        control
    };
    control.show_with_tip(ui, |ui| tips.show(tool, ui))
}

/// The tool each slot showed last. Plain data the host keeps with its workspace.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, crate::contract::MemoProps, crate::contract::PlainData)]
pub struct LastUsed<T> {
    tools: Vec<(SlotId, T)>,
}

impl<T> Default for LastUsed<T> {
    fn default() -> Self {
        LastUsed { tools: Vec::new() }
    }
}

impl<T: PartialEq> LastUsed<T> {
    /// The tool remembered for `slot`.
    pub fn get(&self, slot: SlotId) -> Option<&T> {
        self.tools.iter().find(|(id, _)| *id == slot).map(|(_, tool)| tool)
    }

    /// Remembers `tool` for `slot`.
    pub fn set(&mut self, slot: SlotId, tool: T) {
        match self.tools.iter_mut().find(|(id, _)| *id == slot) {
            Some(entry) => entry.1 = tool,
            None => self.tools.push((slot, tool)),
        }
    }
}

/// The slots with their tools that are not hidden, each with its index in `slots`. A slot keeps only its visible
/// tools, so its flyout lists just those; a slot with none left is dropped.
pub fn visible_slots<'a, T: PartialEq>(slots: &'a [ToolSlot<T>], hidden: &[T]) -> Vec<(usize, Vec<&'a RailTool<T>>)> {
    slots
        .iter()
        .enumerate()
        .filter_map(|(index, slot)| {
            let tools: Vec<&RailTool<T>> = slot.tools.iter().filter(|tool| !hidden.contains(&tool.id)).collect();
            (!tools.is_empty()).then_some((index, tools))
        })
        .collect()
}

/// The rows of a rail of `cells` cells in `columns` columns, as the first cell of each row, split into groups: a row
/// ends its group when one of its visible slots (`visible`, the slot indices in order) ends a group, or a hidden slot
/// after it and before the next visible one does. Cells past the visible slots (the Edit Toolbar button) end nothing.
pub(crate) fn row_groups<T>(slots: &[ToolSlot<T>], visible: &[usize], cells: usize, columns: usize) -> Vec<Vec<usize>> {
    let columns = columns.max(1);
    let ends = |k: usize| {
        let Some(&from) = visible.get(k) else { return false };
        let to = visible.get(k + 1).copied().unwrap_or(slots.len());
        slots[from..to.max(from + 1).min(slots.len())].iter().any(|slot| slot.group_end)
    };
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut group = Vec::new();
    for first in (0..cells).step_by(columns) {
        group.push(first);
        if (first..(first + columns).min(cells)).any(ends) {
            groups.push(std::mem::take(&mut group));
        }
    }
    if !group.is_empty() {
        groups.push(group);
    }
    groups
}

/// The tool a slot shows: the current tool when the slot has it, else the one remembered in `last_used` if it is
/// still among the visible `tools` and `enabled`, else the first enabled tool, else the first. `None` for an empty
/// slot. `enabled` is the command state of a tool.
pub fn shown_tool<'a, T: PartialEq>(
    current: &T,
    slot: SlotId,
    tools: &[&'a RailTool<T>],
    last_used: &LastUsed<T>,
    enabled: impl Fn(&RailTool<T>) -> bool,
) -> Option<&'a RailTool<T>> {
    shown_of(Some(current), last_used.get(slot), tools, enabled)
}

/// [`shown_tool`] from the current tool and the slot's remembered tool alone, either `None` when the caller knows the
/// slot does not hold it: a slot's view keys on just these, not on the whole current tool and `LastUsed`.
pub(crate) fn shown_of<'a, T: PartialEq>(
    current: Option<&T>,
    stored: Option<&T>,
    tools: &[&'a RailTool<T>],
    enabled: impl Fn(&RailTool<T>) -> bool,
) -> Option<&'a RailTool<T>> {
    let find = |id: &T| tools.iter().copied().find(|tool| tool.id == *id);
    let stored = stored.and_then(find).filter(|tool| enabled(tool));
    current.and_then(find).or(stored).or_else(|| tools.iter().copied().find(|tool| enabled(tool))).or_else(|| tools.first().copied())
}

/// `last_used` with the slot that holds `current` remembering it; `None` when nothing changes.
pub fn remembered<T: Clone + PartialEq>(slots: &[ToolSlot<T>], current: &T, last_used: &LastUsed<T>) -> Option<LastUsed<T>> {
    let mut next = last_used.clone();
    for slot in slots.iter().filter(|slot| slot.tools.iter().any(|tool| tool.id == *current)) {
        next.set(slot.id, current.clone());
    }
    (next != *last_used).then_some(next)
}
