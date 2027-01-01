//! `BarItems`: a strip of command items that overflows into a menu of command rows.

use super::words::BarWords;
use crate::buttons::{Button, IconButton, ToggleButton};
use crate::contract::overlay::{Dismiss, Outside};
use crate::contract::{
    Access, Common, Component, ContextMenuRequest, Cx, MeasureCx, Name, Overlay, OverlayUi, Overlays as _, PaintUi, PartsCx, Props as _,
    Remember as _, Role, Scroll, Show as _, ShowContainer as _, WordSetCx as _,
};
use crate::display::{Divider, Shade, Text};
use crate::layout_components::Stack;
use crate::menu::{Menu, MenuItem};
use crate::primitives::IconSpec;
use crate::runtime::commands::{CommandRef, FireSource, ResolvedCommand};
use crate::runtime::env::Label;
use crate::runtime::focus::{FocusPolicy, Initial};
use crate::style::{ComponentStyle, FocusLook, GlyphRole, StyleCx};
use craft_behavior::fit::{FitItem, FitKeep, fit_items};
use craft_behavior::{Axis, CancelRule, IconId, Metrics, NavShape, PartKey, PartRef, Proposal, Roving, Sense};
use craft_theme::{Flags, Variant};
use egui::{Rect, Response, Vec2, pos2};

const ITEM: PartKey = PartKey::new("item");
const MORE: PartKey = PartKey::new("more");

/// What an item shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ItemDisplay {
    /// The command's icon; the label is the tooltip and the accessible name. A command with no icon shows `Text`.
    #[default]
    Icon,
    /// The command's label.
    Text,
    /// The command's icon before its label. A command with no icon shows `Text`.
    IconText,
    /// The command's label on a framed button, for a strip of actions that read as buttons (a dialog's set row);
    /// `Text` is the label alone.
    Button,
}

/// What the "More" menu of a `BarItems` strip lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum MoreMenu {
    /// The items the strip has no room for, and the `Menu` items; "More" shows only when there are any.
    #[default]
    Overflow,
    /// Every item, shown on the strip or not; "More" always shows.
    Every,
}

/// One command of a `BarItems` strip.
#[derive(Clone, Debug, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct BarItem {
    /// The command the item shows and runs.
    pub command: CommandRef,
    /// The item's name in place of its command's label.
    pub label: Option<Label>,
    /// The item's icon in place of its command's icon.
    pub icon: Option<IconId>,
    /// The section: neighbouring items of one section are a group, which the strip shows or moves into "More" whole.
    /// A rule separates the groups of a horizontal strip, extra space those of a vertical one.
    pub section: u16,
    /// What the item shows.
    pub display: ItemDisplay,
    /// Whether the item may overflow.
    pub keep: FitKeep,
    /// The item's own automation key.
    pub automation_key: Option<std::sync::Arc<str>>,
    /// Whether this item can run its command.
    pub enabled: bool,
    /// Short text a text face paints in place of the command's label (a node's "F1"), which stays the item's tooltip
    /// and accessible name.
    pub painted: Option<Label>,
    /// The item's tooltip in place of the one its display implies: an item that shows its label whole has none of
    /// its own.
    pub tooltip: Option<Label>,
}

impl BarItem {
    /// Uses the item's own name in place of its command's.
    pub fn label(mut self, label: impl Into<Label>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Uses the item's own icon in place of its command's.
    pub fn icon(mut self, icon: IconId) -> Self {
        self.icon = Some(icon);
        self
    }

    /// An item for `command` in section 0, shown as its icon.
    pub fn new(command: impl Into<CommandRef>) -> Self {
        BarItem {
            command: command.into(),
            label: None,
            icon: None,
            section: 0,
            display: ItemDisplay::Icon,
            keep: FitKeep::Free,
            automation_key: None,
            enabled: true,
            painted: None,
            tooltip: None,
        }
    }

    /// Puts the item in `section`.
    #[must_use]
    pub const fn section(mut self, section: u16) -> Self {
        self.section = section;
        self
    }

    /// Sets what the item shows.
    #[must_use]
    pub const fn display(mut self, display: ItemDisplay) -> Self {
        self.display = display;
        self
    }

    /// Sets whether the item may overflow.
    #[must_use]
    pub const fn keep(mut self, keep: FitKeep) -> Self {
        self.keep = keep;
        self
    }

    /// Names this item for automation.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.automation_key = Some(key.into());
        self
    }

    /// Enables or disables this item independently of its command.
    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Paints `text` on a text face in place of the command's label, which stays the tooltip and accessible name.
    #[must_use]
    pub fn painted(mut self, text: impl Into<Label>) -> Self {
        self.painted = Some(text.into());
        self
    }

    /// Shows `text` as the item's tooltip, with the command's chord after it, on any display: what the command does
    /// in other words than its label ("Create slices from guides" on "Slices From Guides"). The label stays the
    /// accessible name. The item's row in the More menu shows the same tooltip.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<Label>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
}

/// A headed group of icons in the panel "More" opens ([`BarItems::panel`]).
#[derive(Clone, Debug, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct PanelGroup {
    /// The heading, which also names the group's icons as one group.
    pub heading: Label,
    /// The group's items, in order.
    pub items: Vec<BarItem>,
}

impl PanelGroup {
    /// A group of `items` under `heading`.
    pub fn new(heading: impl Into<Label>, items: Vec<BarItem>) -> Self {
        PanelGroup { heading: heading.into(), items }
    }
}

/// The layer of a "More" panel. The user works in it rather than picks from it: a command run from it and Escape leave
/// it open, and its opener, a press outside or the keyboard focus leaving it closes it. A pointer that opens it leaves
/// the focus where it is; opened from the keyboard, it takes the focus.
fn panel_layer() -> Overlay {
    let focus = FocusPolicy::POPUP.trap(false).initial(Initial::FirstUnlessPointed).cancel(CancelRule::Ignore);
    Overlay::popover().focus(focus).dismiss(Dismiss::new().outside(Outside::Absorb).focus_left(true))
}

/// The style of a bar item strip: the gap between items, the space around the rule of a section change and the
/// space between the groups of a vertical strip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BarItemsStyle {
    /// The gap between items, the padding around the strip, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// Between an item and the rule of a section change, on each side of the rule.
    pub joint: f32,
    /// Between the groups of a vertical strip, which draws no rule: an item gap and `space.gap.stack`.
    pub stack_gap: f32,
    /// The strip's glyph role, which its item faces show their icons in.
    pub glyphs: GlyphRole,
}

/// An item whose command resolved this pass.
#[derive(Clone)]
struct Present {
    item: BarItem,
    resolved: std::sync::Arc<ResolvedCommand>,
}

/// Where the parts of a strip sit this pass.
struct Laid {
    present: Vec<Present>,
    shown: Vec<(usize, Rect)>,
    rules: Vec<Rect>,
    overflow: Vec<usize>,
    more: Option<Rect>,
}

/// The sizes the faces of a strip measure.
struct Sizes {
    items: Vec<Vec2>,
    rule: f32,
    more: Vec2,
}

/// A run of neighbouring items of one section: the items it shows on the strip, in order, and its length there.
struct Group {
    items: Vec<usize>,
    extent: f32,
    keep: FitKeep,
}

/// What an item's part wears.
enum Face {
    // Boxed: each button face is several hundred bytes.
    Action(Box<IconButton<'static>>),
    Toggle(Box<ToggleButton<'static>>),
    Text(Box<Button<'static>>),
}

impl Face {
    fn size<C: Component>(self, cx: &MeasureCx<'_, C>) -> Vec2 {
        match self {
            Face::Action(face) => cx.face(*face),
            Face::Toggle(face) => cx.face(*face),
            Face::Text(face) => cx.face(*face),
        }
    }

    fn paint(self, ui: &mut PaintUi<'_>, part: PartRef) {
        match self {
            Face::Action(face) => ui.face(part, *face),
            Face::Toggle(face) => ui.face(part, *face),
            Face::Text(face) => ui.face(part, *face),
        }
    }
}

/// The icon of a command, when the registry names one.
fn icon_of(resolved: &ResolvedCommand) -> Option<IconSpec<'static>> {
    resolved.icon.clone().map(|name| IconSpec::svg(IconId::from(name)))
}

fn item_icon(present: &Present) -> Option<IconSpec<'static>> {
    present.item.icon.clone().map(IconSpec::svg).or_else(|| icon_of(&present.resolved))
}

fn item_label(present: &Present) -> Label {
    present.item.label.clone().unwrap_or_else(|| Label::Shared(present.resolved.label.clone()))
}

/// What the item shows: its display, or its label when the command has no icon for it.
fn display_of(present: &Present) -> ItemDisplay {
    match present.item.display {
        ItemDisplay::Icon | ItemDisplay::IconText if item_icon(present).is_none() => ItemDisplay::Text,
        display => display,
    }
}

/// The face of an item: an icon button, a toggle for a command with a checked state, or a text button. Icon-only faces
/// take the strip's glyph role.
fn face_of(present: &Present, glyphs: GlyphRole) -> Face {
    let (item, resolved) = (&present.item, &present.resolved);
    let icon = item_icon(present);
    let toggle = resolved.checked.is_some();
    let face = match (display_of(present), icon) {
        (ItemDisplay::Icon, Some(icon)) if toggle => {
            Face::Toggle(Box::new(ToggleButton::command(item.command.clone()).icon(icon).icon_only().glyphs(glyphs).enabled(item.enabled)))
        }
        (ItemDisplay::Icon, Some(icon)) => {
            Face::Action(Box::new(IconButton::command(icon, item.command.clone()).glyphs(glyphs).enabled(item.enabled)))
        }
        (ItemDisplay::IconText, Some(icon)) if toggle => {
            Face::Toggle(Box::new(painted_toggle(ToggleButton::command(item.command.clone()).icon(icon).enabled(item.enabled), item)))
        }
        (ItemDisplay::IconText, Some(icon)) => {
            Face::Text(Box::new(painted(Button::command(item.command.clone()).variant(Variant::GHOST).icon(icon).enabled(item.enabled), item)))
        }
        (_, _) if toggle => Face::Toggle(Box::new(painted_toggle(ToggleButton::command(item.command.clone()).enabled(item.enabled), item))),
        (ItemDisplay::Button, _) => Face::Text(Box::new(painted(Button::command(item.command.clone()).enabled(item.enabled), item))),
        (_, _) => Face::Text(Box::new(painted(Button::command(item.command.clone()).variant(Variant::GHOST).enabled(item.enabled), item))),
    };
    let Some(label) = &item.label else { return face };
    match face {
        Face::Action(face) => Face::Action(Box::new((*face).label(label.clone()))),
        Face::Toggle(face) => Face::Toggle(Box::new((*face).label(label.clone()))),
        Face::Text(face) => Face::Text(Box::new((*face).label(label.clone()))),
    }
}

fn painted_toggle(button: ToggleButton<'static>, item: &BarItem) -> ToggleButton<'static> {
    match &item.painted {
        Some(text) => button.painted(text.clone()),
        None => button,
    }
}

/// A short painted label preserves the accessible command name.
fn painted(button: Button<'static>, item: &BarItem) -> Button<'static> {
    match &item.painted {
        Some(text) => button.painted(text.clone()).tight(),
        None => button,
    }
}

fn along(axis: Axis, size: Vec2) -> f32 {
    match axis {
        Axis::Y => size.y,
        _ => size.x,
    }
}

fn across(axis: Axis, size: Vec2) -> f32 {
    match axis {
        Axis::Y => size.x,
        _ => size.y,
    }
}

/// The part of `rect` that starts `from` points from the strip's start and runs `length` along it, across the
/// whole rect.
fn slot(rect: Rect, axis: Axis, rtl: bool, from: f32, length: f32) -> Rect {
    match axis {
        Axis::Y => Rect::from_min_max(pos2(rect.left(), rect.top() + from), pos2(rect.right(), rect.top() + from + length)),
        _ if rtl => Rect::from_min_max(pos2(rect.right() - from - length, rect.top()), pos2(rect.right() - from, rect.bottom())),
        _ => Rect::from_min_max(pos2(rect.left() + from, rect.top()), pos2(rect.left() + from + length, rect.bottom())),
    }
}

/// A strip of command items. Each item is a part that wears the face of a button resolved from its command: an
/// icon button, a toggle for a command with a checked state, or a text button. The items are one Tab stop with
/// arrow keys between them, and the strip joins the roving group of the body it is shown in. An icon item's tooltip
/// is the command's label and its chord. Neighbouring items of one section are a group. When the room is too short,
/// the last group with no `Pinned` item moves into a menu behind a "More" part, whole, as rows of the same commands,
/// a rule between the groups; `Menu` items are always there. With `MoreMenu::Every` the menu lists every item.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(overlay)]
pub struct BarItems {
    #[common]
    common: Common,
    items: Vec<BarItem>,
    /// The axis the strip runs along.
    #[prop]
    axis: Axis,
    /// What the "More" menu lists.
    #[prop]
    more: MoreMenu,
    /// Makes "More" open a compact panel of these groups, each a heading over a row of icons, in place of the menu.
    /// "More" then always shows. An item the strip has no room for that is in no group follows them in a row of its
    /// own. Every item of a row shows in it, whatever its `keep`; a row wider than the panel scrolls sideways. A
    /// group's item is disabled where a strip item of its command is. An item the strip has no room for that can run
    /// where its group's item can't also shows in that last row. A group's item takes the automation key of a hidden
    /// strip item of its command that is enabled as it is. The panel stays open while its commands run and on Escape;
    /// "More", a press outside or the focus leaving closes it. Its commands fire as the menu's rows did (from the
    /// menu, whether clicked or keyed), not as a press of a strip button, so a focused component that claims a
    /// command's chord is offered it first, and a paste asks for the clipboard first.
    #[prop]
    panel: Vec<PanelGroup>,
    /// The source every command of this strip fires with, in place of where the activation came from: the menu for
    /// a panel's row, which stands where the menu's rows stood.
    fire_as: Option<FireSource>,
    laid: Option<Laid>,
}

impl BarItems {
    /// A strip of `items`, in the order given, running along the horizontal axis.
    pub fn new(items: Vec<BarItem>) -> Self {
        BarItems { common: Common::new(), items, axis: Axis::X, more: MoreMenu::Overflow, panel: Vec::new(), fire_as: None, laid: None }
    }

    /// The items whose command the registry knows.
    fn present(&self, cx: &MeasureCx<'_, Self>) -> Vec<Present> {
        let resolve = |item: &BarItem| cx.resolve_command(item.command.clone()).map(|resolved| Present { item: item.clone(), resolved });
        self.items.iter().filter_map(resolve).collect()
    }

    fn sizes(&self, cx: &MeasureCx<'_, Self>, present: &[Present]) -> Sizes {
        let axis = self.axis;
        let items = present.iter().map(|present| face_of(present, cx.style.glyphs).size(cx)).collect();
        let rule = if axis == Axis::Y { cx.face(Divider::horizontal()).y } else { cx.face(Divider::vertical()).x };
        let more = cx.face(IconButton::new(IconId::new("more")).label(cx.env.words::<BarWords>().items_more.clone()).glyphs(cx.style.glyphs));
        Sizes { items, rule, more }
    }

    /// The space between two groups on the strip: around the rule of a horizontal strip, or the stack gap of a
    /// vertical one.
    fn group_gap(&self, style: &BarItemsStyle, sizes: &Sizes) -> f32 {
        if self.axis == Axis::Y { style.stack_gap } else { style.joint * 2.0 + sizes.rule }
    }

    /// The groups of the items the strip can show, in order. `Menu` items are in no group.
    fn groups(&self, sizes: &Sizes, present: &[Present], gap: f32) -> Vec<Group> {
        let mut groups: Vec<(u16, Group)> = Vec::new();
        for (at, present) in present.iter().enumerate().filter(|(_, present)| present.item.keep != FitKeep::Menu) {
            let length = along(self.axis, sizes.items[at]);
            match groups.last_mut() {
                Some((section, group)) if *section == present.item.section => {
                    group.items.push(at);
                    group.extent += gap + length;
                }
                _ => groups.push((present.item.section, Group { items: vec![at], extent: length, keep: FitKeep::Free })),
            }
            if present.item.keep == FitKeep::Pinned
                && let Some((_, group)) = groups.last_mut()
            {
                group.keep = FitKeep::Pinned;
            }
        }
        groups.into_iter().map(|(_, group)| group).collect()
    }

    /// Whether "More" shows whatever the room.
    fn more_always(&self, present: &[Present]) -> bool {
        !self.panel.is_empty() || self.more == MoreMenu::Every || present.iter().any(|present| present.item.keep == FitKeep::Menu)
    }

    /// The groups the strip shows, by index, fitted into `available`.
    fn fit(&self, groups: &[Group], present: &[Present], available: f32, gap: f32, group_gap: f32, more: f32) -> Vec<usize> {
        // Each group is one fit item of a section of its own; a `Menu` item at the end keeps "More" on the strip.
        let mut items: Vec<FitItem> = groups.iter().enumerate().map(|(at, group)| FitItem::new(group.extent, at as u16, group.keep)).collect();
        if self.more_always(present) {
            items.push(FitItem::new(0.0, u16::MAX, FitKeep::Menu));
        }
        fit_items(&items, available, gap, group_gap, more).shown.into_iter().filter(|&at| at < groups.len()).collect()
    }
}

impl Component for BarItems {
    const ROLE: Role = Role::GROUP;
    type Style = BarItemsStyle;
    type Output = BarItemsOutput;

    fn style(cx: &StyleCx<'_>, _: BarItemsStyleKey) -> BarItemsStyle {
        let gap = cx.tokens.space.gap.inline;
        BarItemsStyle {
            metrics: Metrics::new().gap(gap),
            focus: cx.focus_look(),
            joint: gap,
            stack_gap: gap + cx.tokens.space.gap.stack,
            glyphs: cx.glyph_role(),
        }
    }

    /// The whole strip, or the room along the strip when that is shorter. Asked for the narrowest it takes (a
    /// `Proposal::Min`), it gives the least that shows a group: the first group and the "More" part. The real run fits
    /// the groups into the width it is given, so the strip moves groups into "More" only when that is narrower than
    /// the whole strip. The strip with one group and no "More" is as long as its items.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let present = self.present(cx);
        if present.is_empty() && self.panel.is_empty() {
            return Vec2::ZERO;
        }
        let sizes = self.sizes(cx, &present);
        let gap = cx.gap();
        let groups = self.groups(&sizes, &present, gap);
        let group_gap = self.group_gap(cx.style, &sizes);
        let more = along(self.axis, sizes.more);
        let run: f32 = groups.iter().map(|group| group.extent).sum::<f32>() + group_gap * groups.len().saturating_sub(1) as f32;
        let more_after = |run: f32| if run > 0.0 { run + gap + more } else { more };
        let natural = if self.more_always(&present) { more_after(run) } else { run };
        let least = if cx.proposal == Proposal::Min {
            let first = groups.first().map_or(0.0, |group| group.extent);
            (groups.len() > 1 || self.more_always(&present)).then(|| more_after(first).min(natural))
        } else {
            None
        };
        let natural = least.unwrap_or(natural);
        let cross = sizes.items.iter().map(|size| across(self.axis, *size)).fold(across(self.axis, sizes.more), f32::max);
        match self.axis {
            Axis::Y => Vec2::new(cross, natural),
            _ => Vec2::new(cx.room.map_or(natural, |room| natural.min(room)), cross),
        }
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    /// Fits the items into the rect, places the shown items, the rules between sections and the "More" part, and
    /// declares the items and "More" as one roving group in reading order.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        let axis = self.axis;
        let present = self.present(cx);
        let sizes = self.sizes(cx, &present);
        let (gap, joint, rtl, os) = (cx.gap(), cx.style.joint, cx.flow.is_rtl(), cx.env.os());
        let group_gap = self.group_gap(cx.style, &sizes);
        let more_length = along(axis, sizes.more);
        let groups = self.groups(&sizes, &present, gap);
        let fitted = self.fit(&groups, &present, along(axis, rect.size()), gap, group_gap, more_length);
        let mut at = 0.0;
        let (mut shown, mut rules) = (Vec::new(), Vec::new());
        for (n, group) in fitted.iter().map(|&index| &groups[index]).enumerate() {
            if n > 0 {
                if axis != Axis::Y {
                    rules.push(slot(rect, axis, rtl, at + joint, sizes.rule));
                }
                at += group_gap;
            }
            for (k, &index) in group.items.iter().enumerate() {
                if k > 0 {
                    at += gap;
                }
                let length = along(axis, sizes.items[index]);
                shown.push((index, slot(rect, axis, rtl, at, length)));
                at += length;
            }
        }
        let on_strip: Vec<usize> = shown.iter().map(|&(index, _)| index).collect();
        let overflow: Vec<usize> = match self.more {
            MoreMenu::Every => (0..present.len()).collect(),
            MoreMenu::Overflow => (0..present.len()).filter(|index| !on_strip.contains(index)).collect(),
        };
        let more = (!overflow.is_empty() || !self.panel.is_empty()).then(|| {
            let from = if shown.is_empty() { at } else { at + gap };
            slot(rect, axis, rtl, from, more_length)
        });
        for &(index, cell) in &shown {
            // An edit command's item keeps the focus where it is, so the edit reaches the focused component.
            let enabled = present[index].item.enabled && present[index].resolved.enabled;
            let sense = Sense::CLICK | Sense::FOCUS | Sense::CONTEXT_CLICK;
            let sense = if !enabled {
                Sense::HOVER
            } else if present[index].resolved.edit {
                sense | Sense::KEEP_FOCUS
            } else {
                sense
            };
            let own = present[index].item.tooltip.as_ref();
            let tooltip = if own.is_some() || display_of(&present[index]) == ItemDisplay::Icon || present[index].item.painted.is_some() {
                let resolved = &present[index].resolved;
                let label = cx.env.resolve(&own.cloned().unwrap_or_else(|| item_label(&present[index])));
                Some(match &*resolved.chords {
                    [] => label,
                    chords => Label::from(crate::contract::tooltip::with_chords(label.as_str(), chords, os)),
                })
            } else {
                None
            };
            let mut part = cx.part(ITEM.at(index as u64), cell).sense(sense).inactive(!enabled);
            if enabled {
                part = part.focusable();
            }
            // A toggle item's face paints on, and its node reads on, from the part's state.
            if present[index].resolved.checked == Some(true) {
                part = part.flags(Flags::CHECKED);
            }
            if let Some(tooltip) = tooltip {
                part.tooltip(tooltip);
            }
        }
        if let Some(more) = more {
            // A panel does not give the focus back as a menu does: the press that opens it leaves the focus where it
            // is, so an edit command in the panel reaches the focused component.
            let keep = if self.panel.is_empty() { Sense::CLICK } else { Sense::CLICK | Sense::KEEP_FOCUS };
            cx.part(MORE, more).sense(keep | Sense::FOCUS).focusable().toggles("menu");
        }
        cx.roving(Roving::new(NavShape::Flat));
        self.laid = Some(Laid { present, shown, rules, overflow, more });
    }

    /// The strip joins the body's roving group; a click or the activation key on an item runs its command.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        let Some(laid) = &self.laid else { return };
        for &(index, _) in &laid.shown {
            if laid.present[index].item.enabled
                && let Some(source) = cx.part_activated(ITEM.at(index as u64))
            {
                cx.fire(laid.present[index].item.command.clone(), self.fire_as.unwrap_or(source));
            }
        }
    }

    /// The "More" menu: one command row per item it lists, a rule between sections. With panel groups, the panel.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let Some(laid) = self.laid.as_ref().filter(|laid| laid.more.is_some()) else { return };
        let popup = cx.popup("menu");
        let (present, overflow) = (&laid.present, &laid.overflow);
        if !self.panel.is_empty() {
            let on_strip = |index: usize| laid.shown.iter().any(|&(shown, _)| shown == index);
            // A group's item can't run where a strip item of its command can't.
            let mut groups = self.panel.clone();
            for item in groups.iter_mut().flat_map(|group| &mut group.items) {
                item.enabled &= present.iter().filter(|present| present.item.command == item.command).all(|present| present.item.enabled);
            }
            // A group's item stands for the strip's items of its command that are enabled as it is. Any other item the
            // menu would list, one that can run where the group's can't among them, keeps a button of its own.
            let stands_for = |grouped: &BarItem, item: &BarItem| grouped.command == item.command && grouped.enabled == item.enabled;
            let ungrouped = |item: &&BarItem| !groups.iter().flat_map(|group| &group.items).any(|grouped| stands_for(grouped, item));
            let mut rest: Vec<BarItem> = overflow.iter().map(|&index| &present[index].item).filter(ungrouped).cloned().collect();
            // A key names one button: the strip's while it shows the item, else the panel's button for that item.
            let mut keys: Vec<_> = laid.shown.iter().filter_map(|&(index, _)| present[index].item.automation_key.clone()).collect();
            let mut claim = |key: Option<std::sync::Arc<str>>| {
                let key = key.filter(|key| !keys.contains(key))?;
                keys.push(key.clone());
                Some(key)
            };
            for item in &mut rest {
                item.automation_key = claim(item.automation_key.take());
            }
            // A group's item takes the key of a hidden item it stands for.
            for item in groups.iter_mut().flat_map(|group| &mut group.items) {
                let hidden = present
                    .iter()
                    .enumerate()
                    .filter(|&(index, present)| !on_strip(index) && stands_for(item, &present.item))
                    .find_map(|(_, present)| claim(present.item.automation_key.clone()));
                item.automation_key = hidden.or_else(|| claim(item.automation_key.take()));
            }
            // Every item shows in its row, none behind a "More" of the row's own; a row wider than the panel scrolls
            // sideways.
            let row = |ui: &mut egui::Ui, items: &[BarItem], name: Option<&Label>| {
                Stack::new().scroll(Scroll::horizontal()).show(ui, |ui, _| {
                    let mut strip = BarItems::new(items.iter().map(|item| item.clone().keep(FitKeep::Free)).collect()).glyphs(cx.style.glyphs);
                    strip.fire_as = Some(FireSource::Menu);
                    match name {
                        Some(name) => strip.label(name.clone()).show(ui),
                        None => strip.show(ui),
                    };
                });
            };
            ui.show(popup, panel_layer(), |ui, _| {
                // A popup's body does not scroll: the rows scroll themselves in a window too short for them.
                Stack::new().scroll(Scroll::vertical()).show(ui, |ui, _| {
                    for (at, group) in groups.iter().enumerate() {
                        if at > 0 {
                            Divider::horizontal().show(ui);
                        }
                        Text::new(group.heading.clone()).shade(Shade::Muted).show(ui);
                        row(ui, &group.items, Some(&group.heading));
                    }
                    if !rest.is_empty() {
                        Divider::horizontal().show(ui);
                        row(ui, &rest, None);
                    }
                });
            });
            return;
        }
        let name = cx.label();
        ui.show(popup, crate::menu::layer(false), |ui, _| {
            Menu::inline(name.clone()).show(ui, |ui, _| {
                let mut previous: Option<u16> = None;
                for &index in overflow {
                    let item = &present[index].item;
                    if previous.is_some_and(|section| section != item.section) {
                        Divider::horizontal().show(ui);
                    }
                    let mut row = MenuItem::command(item.command.clone()).enabled(item.enabled);
                    if !laid.shown.iter().any(|(shown, _)| *shown == index)
                        && let Some(key) = &item.automation_key
                    {
                        row = row.automation_key(key.clone());
                    }
                    if let Some(label) = &item.label {
                        row = row.label(label.clone());
                    }
                    if let Some(icon) = &item.icon {
                        row = row.icon(IconSpec::svg(icon.clone()));
                    }
                    if let Some(tooltip) = &item.tooltip {
                        row = row.tooltip(crate::contract::TooltipSpec::new(tooltip.clone()));
                    }
                    row.show(ui);
                    previous = Some(item.section);
                }
            });
        });
    }

    /// A strip the caller did not label is named by the words of the family.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.label.is_empty() {
            access.name(Name::Text(cx.words::<BarWords>().items_actions.as_str().to_owned()));
        }
        if self.laid.as_ref().is_some_and(|laid| laid.more.is_some()) {
            access.node(MORE, Role::BUTTON).name = Name::Text(cx.words::<BarWords>().items_more.as_str().to_owned());
        }
        if let Some(laid) = &self.laid {
            for &(index, _) in &laid.shown {
                if let Some(key) = &laid.present[index].item.automation_key {
                    access.node(ITEM.at(index as u64), Role::BUTTON).full_key(key.clone());
                }
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(laid) = &self.laid else { return };
        for &(index, _) in &laid.shown {
            face_of(&laid.present[index], cx.style.glyphs).paint(ui, ITEM.at(index as u64));
        }
        for (at, rule) in laid.rules.iter().enumerate() {
            if self.axis == Axis::Y {
                ui.child(("rule", at), *rule, Divider::horizontal());
            } else {
                ui.child(("rule", at), *rule, Divider::vertical());
            }
        }
        if laid.more.is_some() {
            ui.face(MORE, IconButton::new(IconId::new("more")).label(cx.words::<BarWords>().items_more.clone()).glyphs(cx.style.glyphs));
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> BarItemsOutput {
        let request = cx.context_part().and_then(|part| {
            let laid = self.laid.as_ref()?;
            let &(index, rect) = laid.shown.iter().find(|&&(index, _)| ITEM.at(index as u64) == part)?;
            Some(ContextMenuRequest::new(laid.present[index].item.command.clone(), rect.left_bottom()))
        });
        let open = crate::contract::overlay::opened_from(&cx.ctx, cx.response.id);
        let held = cx.memory::<Option<ContextMenuRequest<CommandRef>>>();
        // A pass reports only its own request; an open menu keeps its request between passes.
        if request.is_some() || !open {
            *held = request;
        }
        if held
            .as_ref()
            .is_some_and(|request| !self.laid.as_ref().is_some_and(|laid| laid.present.iter().any(|present| present.item.command == request.key)))
        {
            *held = None;
        }
        let menu = held.clone();
        BarItemsOutput { response: cx.response.clone(), menu }
    }
}

/// The strip's response and the item whose context menu is open.
#[non_exhaustive]
pub struct BarItemsOutput {
    /// The strip's response.
    pub response: Response,
    /// The item whose context menu is open, held while its menu stays open.
    pub menu: Option<ContextMenuRequest<CommandRef>>,
}

impl crate::contract::Outcome for BarItemsOutput {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}
