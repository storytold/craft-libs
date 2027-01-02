//! `FlyoutButton`: a rail button that stands for a group of tools and opens them as a flyout.

use super::tool::{RailDensity, RailTool, SlotDrop, SlotId, ToolDrag, ToolDropped, ToolTips, show_tooltip};
use super::words::RailWords;
use crate::buttons::{IconButton, PopupMark};
use crate::contract::overlay::{Anchor, HoverOpen, HoverOpener, HoverStep, Place};
use crate::contract::{
    Access, Common, Component, Cx, DragPreview, Focus as _, MeasureCx, Meta as _, Name, NoValue, Outcome, OverlayUi, Overlays as _, PaintUi, PartsCx,
    Pointer as _, PopupKind, Props as _, Remember as _, Role, Show as _, ShowContainer as _, Sizing, Trigger, WordSetCx as _,
};
use crate::display::{Divider, TargetMark};
use crate::layout_components::Row;
use crate::menu::{self, Menu, MenuIconScale, MenuItem};
use crate::primitives::{IconSpec, PaintShape, StrokeWidth};
use crate::runtime::commands::{CommandRef, FireSource, ResolvedCommand};
use crate::runtime::env::{Label, Overrides, with_env};
use crate::style::{ComponentStyle, FocusLook, GlyphRole, StyleColor, StyleCx};
use craft_behavior::overlay::{Align, Side};
use craft_behavior::{CursorIcon, HitLevel, HitPriority, IconId, Intent, Metrics, PartKey, PointerButton, PressPhase, Sense, Value};
use craft_host::target::Os;
use egui::{Pos2, Rect, Response, Vec2};
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// What the release of the press that opened a [`FlyoutButton`]'s flyout does away from the flyout and the button. An
/// app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum FlyoutReleaseAway {
    /// The flyout closes and picks nothing, as the reference application's flyouts do (photocraft#17831).
    #[default]
    Closes,
    /// The flyout stays open and picks nothing: only a release over a row or the tear-off bar ends it. FilmCraft's,
    /// whose tool flyouts stayed open.
    StaysOpen,
}

/// Which rail buttons draw the corner triangle of a tool group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum FlyoutMarks {
    /// The buttons that stand for more than one tool, or have a lead row.
    #[default]
    Groups,
    /// Every button with a tool or a lead row, a one-tool button included. On a one-tool button it is a mark only: a press
    /// there is a press on the button, and what opens its one-row flyout is up to `double_click_opens` and `hover_opens`.
    Every,
    /// None. The buttons keep their flyouts, and the corner is then part of the button like the rest of it.
    None,
}

/// The face over the whole button.
const FACE: PartKey = PartKey::new("face");
/// Tool slots reveal their flyout after this long, and a held second press is told from a click by the same deadline;
/// other popup holds keep the shared default. On Linux a touchpad tap with tap-to-drag on holds the button for 150-250 ms,
/// so the deadline is 300 ms to keep a tap a click; elsewhere it is 150 ms. `os` is the one egui reports,
/// so a browser build follows the browser's system.
fn tool_hold(os: Os) -> f64 {
    if matches!(os, Os::Linux) { 0.3 } else { 0.15 }
}
/// The corner mark: a press on it opens the flyout at once, and releasing over a row picks it.
const MARK: PartKey = PartKey::new("mark");
/// The tear-off bar's one part, over the whole bar.
const BAR: PartKey = PartKey::new("bar");

/// The style of a flyout button: it paints through its face, so it holds no look of its own besides its side, the rail
/// button's, its focus ring, and the size of the corner mark's press area, which is the size and the inset of the mark
/// the face paints.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FlyoutButtonStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(
        closed = "the dock sizes the rail's column and its steps from the tokens, whatever an `Adjust` gives a button; a `TokenAdjust` changes both"
    )]
    metrics: Metrics,
    /// The ring the button shows while it has keyboard focus: a face paints none.
    #[style(focus)]
    pub focus: FocusLook,
    /// The side of the corner square a press opens the flyout from: the painted triangle's side with its inset on
    /// either side.
    #[style(closed = "it is the size of the mark the face paints; an `Adjust` of `IconButtonStyle` changes both")]
    mark: f32,
    /// The side of the painted triangle with its inset from the corner: the corner square never shrinks below it.
    #[style(closed = "it is the size of the mark the face paints; an `Adjust` of `IconButtonStyle` changes both")]
    painted: f32,
    /// The side of the glyph the face draws in the button's middle, which the corner square's padding stays clear of.
    #[style(closed = "it is the side of the glyph the face draws; an `Adjust` of `IconButtonStyle` changes both")]
    glyph: f32,
    /// The button's glyph role, which its face shows the icon in.
    #[style(closed = "the corner square keeps clear of the glyph of the same role, which the rail sets for its buttons")]
    glyphs: GlyphRole,
}

/// A rail button that is dragged and takes drops while the toolbar is edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SlotEdit {
    /// What dragging the button carries.
    pub drag: ToolDrag,
    /// The slot the button stands for.
    pub slot: SlotId,
    /// The slot's index among the host's slots.
    pub index: usize,
    /// How many tools the slot holds.
    pub tools: usize,
    /// The rail has one column, so buttons are placed one under another.
    pub vertical: bool,
}

impl SlotEdit {
    /// The edit state of the button of `slot`, the `index`-th of the host's slots, which holds `tools` tools.
    pub fn new(slot: SlotId, index: usize, tools: usize, vertical: bool) -> Self {
        SlotEdit { drag: ToolDrag::rail(slot, 0), slot, index, tools, vertical }
    }
}

/// What a flyout button reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct FlyoutOutput<T> {
    /// The button's response.
    pub response: Response,
    /// The tool made current this pass: the shown tool of a click, Enter, Space or a hold that selects, or the tool
    /// picked in the flyout. Its command has run.
    pub select: Option<T>,
    /// The button was double clicked; the host decides what that means.
    pub double_clicked: bool,
    /// The flyout is open after this pass.
    pub opened: bool,
    /// A drag dropped on the button while the toolbar is edited.
    pub dropped: Option<ToolDropped>,
    /// The pointer where the flyout was torn off by its tear-off bar; `None` when it was not.
    pub torn_off: Option<Pos2>,
    /// The flyout's lead row ([`FlyoutButton::lead_row`]) ran this pass.
    pub lead_ran: bool,
    /// The settings row of the shown tool ([`RailTool::settings`]) ran this pass.
    pub settings_ran: bool,
    /// A click, Enter or Space activated the button this pass; the release that ends a hold or a drag away does not.
    pub activated: bool,
}

impl<T: Value> Outcome for FlyoutOutput<T> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Whether the ongoing press opened the flyout, including its row/bar release routing.
#[derive(Clone, Copy, Default)]
struct Held(bool);

/// How the open flyout came to be, which decides whether it shows the settings row. The answers stay until the next
/// opening, so the rows do not change while the closed flyout fades.
#[derive(Clone, Copy, Default)]
struct OpenedBy {
    /// A right click or the Menu key asked for it.
    context: bool,
    /// A double-click or the pointer's hover opened it.
    pointer: bool,
    /// The flyout was open in the last pass.
    open: bool,
    /// A double-click or the pointer's hover opened it in the last pass, which did not show it open yet.
    opening: bool,
}

impl OpenedBy {
    /// Takes in a pass: the flyout was open at its start (`before`) and is after the button's own steps (`open`), one of
    /// which opened it for a double-click or the pointer's hover (`by_pointer`).
    fn follow(&mut self, before: bool, open: bool, by_pointer: bool) {
        // Closed at the end of the last pass and open again now is an opening too.
        if open && !(self.open && before) {
            self.context = false;
            self.pointer = by_pointer || self.opening;
        }
        self.open = open;
        self.opening = by_pointer && !open;
    }
}

/// Whether the second press of an ongoing double-click opened the flyout, so its release still activates as a click.
#[derive(Clone, Copy, Default)]
struct DoubleOpen {
    click_opening: bool,
}

impl DoubleOpen {
    /// Whether this pass is the second press of a plain primary double-click on an `eligible` button, which opens the
    /// flyout whether or not the first click selected the tool. `presses` counts the presses in a row on the button
    /// (`Cx::press_count`): a click on something else is not the first.
    fn opens(&mut self, phase: PressPhase, presses: u32, plain: bool, eligible: bool) -> bool {
        let opens = plain && presses == 2 && eligible;
        if matches!(phase, PressPhase::Down { .. }) {
            self.click_opening = opens;
        }
        if !plain
            || matches!(
                phase,
                PressPhase::Idle
                    | PressPhase::Hover
                    | PressPhase::Cancel { .. }
                    | PressPhase::DragStart { .. }
                    | PressPhase::Drag { .. }
                    | PressPhase::Release { click: false, .. }
            )
        {
            self.click_opening = false;
        }
        opens
    }

    /// A double-click opens on press but still activates on a click release. A real hold or drag
    /// loses that exception. Only a pass with the button still `down` times the hold: a quick release
    /// the press machine delivers in a later pass must not become a hold by that delay, and neither must a release
    /// seen while a newer press holds the button: `down` then belongs to that press, not to the one that ended.
    fn activates_as_click(&mut self, phase: PressPhase, down: bool, now: f64, hold_delay: f64) -> bool {
        if down && phase.button_down() && phase.start().is_some_and(|start| now >= start.time + hold_delay) {
            self.click_opening = false;
        }
        self.click_opening
    }
}

/// What the parts step resolved for the tools this pass.
struct Laid {
    resolved: Vec<Option<Arc<ResolvedCommand>>>,
    /// The click command as resolved, when the button has one.
    click: Option<Arc<ResolvedCommand>>,
    /// The label of the `current` command as resolved.
    current: Option<Arc<str>>,
    /// The host's title for the face, resolved, when it supplies a non-empty one.
    title: Option<Arc<str>>,
    shown: usize,
}

/// One rail button that may stand for a group of tools. The face shows the tool `shown` with a mark at the corner
/// when there is a flyout. A click, Enter or Space selects the shown tool and runs its command; holding the press,
/// dragging it away from the button, a right click or the Menu key opens the flyout; a press on the corner mark opens it
/// at once; after a press that opened it, releasing over a row picks it. Rows are the tools' commands, the shown tool
/// with a check mark and the others with none. A hold selects the shown tool unless `hold_selects` is off, as for a
/// command button. An Alt-click selects the next enabled tool of the slot, wrapping, and opens no flyout. With a `click` command, a click fires that command and selects nothing, and the
/// release that ends a hold fires nothing. With `double_click_opens` a double-click opens the flyout on its second press,
/// a one-row flyout on a one-tool button, and still activates as a click on release. A modified press is never a double
/// click.
///
/// With `hover_opens` the flyout opens as soon as the pointer is over the button and closes once the pointer has left
/// both. A press on the button closes such a flyout, and so does Escape; it then stays closed until the pointer has left
/// the button. A disabled button opens no flyout under the pointer. A flyout opened any other way ignores the pointer
/// leaving.
///
/// A primary press on the button while its flyout is open closes the flyout, and its release is the click it is with
/// the flyout closed. Held past the hold deadline, the press opens the flyout again on a button that has a flyout: not
/// on a one-tool button with no lead row, whose one-row flyout only a double-click opens, so a hold there leaves it
/// closed. A right click counts toward the double-click: a double-click that follows one at once ends with the flyout
/// closed.
///
/// With `tear_off` a bar runs down the flyout's end edge, named by `RailWords::tear_off`: a press on it dragged past
/// the press slop, a click on it, or the release over it of the press that opened the flyout closes the flyout and
/// reports the pointer in `torn_off`, once per press. The bar is the pointer's: the rows are the keyboard's way to the
/// tools. With `tips` a row whose tool has a tip shows it, and the button leaves its command tooltip to the host, which
/// shows the shown tool's tip with `Show::show_with_tip`.
///
/// With a `lead_row` the flyout starts with a row of the host's above the tools, which reports `lead_ran`, and the
/// button has a flyout even with no tools; the lead row then stands for the button and wears the check mark. With an `idle_icon` the button shows that icon while it is not selected, named
/// and tipped by its own label. With `context_selects` a right click or the Menu key also selects the shown tool on a button
/// that opens a menu for it.
///
/// Where the shown tool has [`settings`](RailTool::settings), the flyout of a right click or the Menu key ends with a rule
/// and that row, which reports `settings_ran`. A one-tool button, which has no other flyout, then opens a menu of that row
/// alone. A right click on a button whose flyout is open for another reason adds the row to it. An idle button stands for
/// no tool and shows no such row.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(overlay, probe(FlyoutButton<'static, u8>))]
pub struct FlyoutButton<'a, T: Value + 'static> {
    #[common]
    common: Common,
    tools: &'a [RailTool<T>],
    shown: &'a T,
    /// An ordinary double-click opens the flyout on its second press, also when the first click selected the tool.
    /// Off by default; click, hold, context and double-click output are unchanged.
    #[prop]
    double_click_opens: bool,
    /// The flyout opens as soon as the pointer is over the button, a one-row flyout on a one-tool button, and closes once
    /// the pointer has left both ([`HoverOpen`]). Off by default; click, hold, context and drag-away are unchanged.
    #[prop]
    hover_opens: bool,
    /// Whether the button draws the corner triangle. Without it a press on the corner is a press on the button; what
    /// the button reports to assistive technology is the same either way.
    #[prop]
    marks: FlyoutMarks,
    /// Whether holding the press also selects the shown tool.
    #[prop]
    hold_selects: bool,
    /// The side of the button the flyout opens on, the side of the canvas.
    #[prop]
    opens: Side,
    /// The button is dragged and takes drops: the toolbar is being edited, and it has no flyout.
    #[prop(into)]
    edit: Option<SlotEdit>,
    /// A click, Enter or Space fires this command in place of selecting the shown tool; the flyout opens by a hold, a
    /// drag away, a right click or the Menu key.
    #[prop(into)]
    click: Option<CommandRef>,
    /// A primary pointer click with only Shift fires this command instead of `click`. Keyboard and accessibility
    /// activation keep `click`; hold, drag-away, context and Alt behavior are unchanged. Has no effect without `click`.
    #[prop(into)]
    shift_click: Option<CommandRef>,
    /// A tear-off bar along the flyout's end edge: a drag past slop, a click, or a hold-release over it closes the flyout
    /// and reports the pointer.
    #[prop(flag)]
    tear_off: bool,
    /// The tips of the tools: where one `has` a tip, its row shows it, and while it is the shown tool the button leaves
    /// its command tooltip to the tip the host shows the button with.
    #[prop]
    tips: Option<&'a dyn ToolTips<T>>,
    /// The accessible name and tooltip title of the button, whichever tool it shows: the command still supplies its
    /// shortcut and description. The title stays on the button when the user picks another tool, so the host keeps it
    /// in step with the shown tool. A button showing its `idle_icon` ignores it and uses its own label.
    #[prop(into)]
    button_title: Option<Label>,
    /// A row above the tools in the flyout, named by the label and showing the idle icon (an ellipsis unless set):
    /// running it reports `lead_ran` and closes the flyout.
    #[prop(into)]
    lead_row: Option<Label>,
    /// The icon the button shows while it is not selected, in place of the shown tool's; the button is then named and
    /// tipped by its own label.
    #[prop(into)]
    idle_icon: Option<IconId>,
    /// The icon the button shows with a `click` command, in place of that command's: what the shown row stands for, as a
    /// mode button shows the current mode. Has no effect without `click`, nor while the button shows its `idle_icon`.
    #[prop(into)]
    face_icon: Option<IconId>,
    /// The flyout's rows show the key of the `click` command, each row whose own command has no key: the click steps
    /// through the rows, so its key reaches them all. Has no effect without `click`.
    #[prop(flag)]
    click_key_on_rows: bool,
    /// The command of the state a button with a `click` command stands in, as a mode button's current mode: its label is
    /// the button's accessible value. It need not be one of the tools. Has no effect without `click`, nor while the
    /// button shows its `idle_icon`.
    #[prop(into)]
    current: Option<CommandRef>,
    /// A right click selects the shown tool as well as opening the flyout.
    #[prop(flag)]
    context_selects: bool,
    /// A request of the pass, the index of a tool among `tools`: the button comes into view in its scroll owner and,
    /// when the tool is not the shown one, opens its flyout.
    #[prop(vis = "pub(crate)")]
    reveal_row: Option<usize>,
    /// The key the flyout's rows are keyed under: `<row_keys>.<tool key>`.
    #[prop(vis = "pub(crate)")]
    row_keys: Option<std::sync::Arc<str>>,
    /// The index of the tool among `tools` whose row wears the target mark while the flyout is open.
    #[prop(vis = "pub(crate)")]
    marked_row: Option<usize>,
    /// The tools' commands as the rail resolved them in this pass, one per tool in order: the button shows these in
    /// place of resolving each command again.
    #[prop(vis = "pub(crate)")]
    resolved: Option<&'a [Option<Arc<ResolvedCommand>>]>,
    laid: Option<Laid>,
    picked: Option<T>,
    open: bool,
    double: bool,
    /// The press of this pass opened the flyout (`Held`): its release over the bar tears the group off.
    held: bool,
    /// Up or Down moves the focus into the flyout this pass.
    enter: bool,
    /// The Menu key, Shift+F10 or assistive technology asked for the menu this pass.
    context_key: bool,
    dropped: Option<ToolDropped>,
    torn_off: Option<Pos2>,
    lead_ran: bool,
    settings_ran: bool,
    activated: bool,
}

impl<'a, T: Value + 'static> FlyoutButton<'a, T> {
    /// A button for `tools` showing the tool `shown`. With fewer than two tools it is a plain button.
    pub fn new(tools: &'a [RailTool<T>], shown: &'a T) -> Self {
        FlyoutButton {
            common: Common::new(),
            tools,
            shown,
            double_click_opens: false,
            hover_opens: false,
            marks: FlyoutMarks::Groups,
            hold_selects: true,
            opens: Side::End,
            edit: None,
            click: None,
            shift_click: None,
            tear_off: false,
            tips: None,
            button_title: None,
            lead_row: None,
            idle_icon: None,
            face_icon: None,
            click_key_on_rows: false,
            current: None,
            context_selects: false,
            reveal_row: None,
            row_keys: None,
            marked_row: None,
            resolved: None,
            laid: None,
            picked: None,
            open: false,
            double: false,
            held: false,
            enter: false,
            context_key: false,
            dropped: None,
            torn_off: None,
            lead_ran: false,
            settings_ran: false,
            activated: false,
        }
    }

    /// The name of the shown tool's settings row, unless the toolbar is being edited.
    fn settings_label(&self) -> Option<&'a Label> {
        let tools: &'a [RailTool<T>] = self.tools;
        tools.get(self.shown_at()).filter(|_| self.edit.is_none()).and_then(|tool| tool.settings.as_ref())
    }

    /// Whether a right click or the Menu key opens a menu: the flyout, or the settings row of a one-tool button that is
    /// not `idle`.
    fn has_context_menu(&self, idle: bool) -> bool {
        self.has_flyout() || (!idle && self.settings_label().is_some())
    }

    /// Whether the button has a flyout: two tools or more, or a lead row.
    fn has_flyout(&self) -> bool {
        self.edit.is_none() && (self.lead_row.is_some() || self.tools.len() > 1)
    }

    /// Whether the button draws the corner triangle.
    fn marked(&self) -> bool {
        match self.marks {
            FlyoutMarks::Groups => self.has_flyout(),
            FlyoutMarks::Every => self.has_flyout() || (self.edit.is_none() && !self.tools.is_empty()),
            FlyoutMarks::None => false,
        }
    }

    /// `face` with the button's popup and corner triangle.
    fn with_mark(&self, face: IconButton<'static>) -> IconButton<'static> {
        // The face draws its mark only with a popup; the button's own node is what reports one (`access`).
        if !self.marked() {
            return if self.has_flyout() { face.popup(PopupKind::Menu) } else { face };
        }
        face.popup(PopupKind::Menu).popup_mark(PopupMark::ToolGroup)
    }

    /// Whether the flyout can show: the button has one, a right click opens the settings row, or it is a one-tool button
    /// whose double-click or hover opens a one-row flyout, as the reference application's Zoom tool does. Only those two
    /// open that one.
    fn can_open(&self, idle: bool) -> bool {
        self.has_context_menu(idle) || self.opens_one_row()
    }

    /// Whether a double-click or the pointer's hover opens a flyout of one row or more.
    fn opens_one_row(&self) -> bool {
        (self.double_click_opens || self.hover_opens) && self.edit.is_none() && !self.tools.is_empty()
    }

    /// The icon of the lead row, of the idle face, and of the selected face of a button with no tools.
    fn idle_glyph(&self) -> IconId {
        self.idle_icon.clone().unwrap_or_else(|| IconId::new("more"))
    }

    /// Whether the button shows its idle face: it has an idle icon and is not selected.
    fn idle(&self, selected: bool) -> bool {
        self.idle_icon.is_some() && !selected
    }

    fn shown_at(&self) -> usize {
        self.tools.iter().position(|tool| tool.id == *self.shown).unwrap_or(0)
    }

    /// The face the button shows: the shown tool's icon in the button's glyph role, in the look of its command (label,
    /// enabled state, marked dot).
    /// The button itself runs the command, so the face only wears it, and the button's selected state with it.
    fn face(&self, laid: &Laid, selected: bool, glyphs: GlyphRole) -> IconButton<'static> {
        if self.idle(selected) {
            let face = IconButton::new(IconSpec::svg(self.idle_glyph())).glyphs(glyphs);
            return self.with_mark(face);
        }
        // The shown tool's own icon, when it has one and the face stands for it, or the host's face icon beside a click
        // command, else the command's.
        let own = if self.click.is_none() {
            self.tools.get(laid.shown).and_then(|tool| tool.icon.clone())
        } else {
            self.face_icon.clone().map(IconSpec::svg)
        };
        let icon = own.unwrap_or_else(|| {
            IconSpec::svg(
                self.lead(laid)
                    .and_then(|resolved| resolved.icon.clone())
                    .map_or_else(|| if self.tools.is_empty() { self.idle_glyph() } else { IconId::new("more") }, IconId::from),
            )
        });
        let command = self.click.clone().or_else(|| self.tools.get(laid.shown).map(|tool| tool.command.clone()));
        let face = match command {
            Some(command) => IconButton::command(icon, command),
            None => IconButton::new(icon),
        };
        self.with_mark(face.selected(selected).glyphs(glyphs))
    }

    fn resolve(&self, cx: &MeasureCx<'_, Self>) -> Laid {
        let resolved = match self.resolved.filter(|resolved| resolved.len() == self.tools.len()) {
            Some(resolved) => resolved.to_vec(),
            None => self.tools.iter().map(|tool| cx.resolve_command(tool.command.clone())).collect(),
        };
        let title = self.button_title.as_ref().map(|title| cx.env.resolve(title)).filter(|title| !title.as_str().is_empty());
        Laid {
            resolved,
            click: self.click.clone().and_then(|command| cx.resolve_command(command)),
            current: self.current.clone().and_then(|command| cx.resolve_command(command)).map(|resolved| resolved.label.clone()),
            title: title.map(|title| Arc::from(title.as_str())),
            shown: self.shown_at(),
        }
    }

    /// The command the face stands for: the click command when there is one, else the shown tool's.
    fn lead<'l>(&self, laid: &'l Laid) -> Option<&'l ResolvedCommand> {
        if self.click.is_some() { laid.click.as_deref() } else { laid.resolved.get(laid.shown).and_then(Option::as_deref) }
    }

    /// The name of the face for a command: the host's title when it supplies one, else the command's label.
    fn face_title(laid: &Laid, command: &ResolvedCommand) -> Arc<str> {
        laid.title.clone().unwrap_or_else(|| command.label.clone())
    }
}

impl<T: Value + 'static> Component for FlyoutButton<'_, T> {
    const ROLE: Role = Role::BUTTON;
    const SHOWS_LABEL: bool = false;
    type Style = FlyoutButtonStyle;
    type Output = FlyoutOutput<T>;

    fn style(cx: &StyleCx<'_>, _: FlyoutButtonStyleKey<T>) -> FlyoutButtonStyle {
        let side = cx.env::<RailDensity>().button(cx.tokens);
        let face = IconButton::new(IconId::new("more"));
        let face = cx.adjusted_style(IconButton::style(cx, face.style_key()));
        FlyoutButtonStyle {
            metrics: Metrics::new().min_size(Vec2::splat(side)),
            focus: cx.focus_look(),
            mark: face.mark + face.mark_inset * 2.0,
            painted: face.mark + face.mark_inset,
            glyph: face.glyph.side,
            glyphs: cx.glyph_role(),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let laid = self.resolve(cx);
        cx.face(self.face(&laid, cx.resolved.selected == Some(true), cx.style.glyphs))
    }

    /// A button that is edited is dragged; one with a flyout senses a drag away from it and a right click, which open
    /// the flyout. A one-tool button with a settings row senses the right click alone. Without `CONTEXT_CLICK` the press
    /// machine never takes a secondary press, so `Trigger::Context` has nothing to fire on.
    fn sense(&self) -> Sense {
        let base = Sense::CLICK | Sense::FOCUS;
        match (self.edit.is_some(), self.has_flyout()) {
            (_, true) => base | Sense::DRAG | Sense::CONTEXT_CLICK,
            (true, false) => base | Sense::DRAG,
            (false, false) if self.has_context_menu(false) => base | Sense::CONTEXT_CLICK,
            (false, false) => base,
        }
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let laid = self.resolve(cx);
        let os = cx.env.os();
        let (idle, own) = (self.idle(cx.resolved.selected == Some(true)), cx.resolved.label.to_owned());
        let face = cx.part(FACE, rect).priority(HitPriority::new(HitLevel::Body, 0));
        let tipped = self.tips.is_some_and(|tips| tips.has(self.shown));
        if idle {
            if !own.is_empty() {
                face.tooltip(Label::from(own));
            }
        } else if let Some(resolved) = self.lead(&laid).filter(|_| !tipped) {
            let title = Self::face_title(&laid, resolved);
            face.tooltip(match &*resolved.chords {
                [] => Label::Shared(title),
                chords => Label::from(crate::contract::tooltip::with_chords(&title, chords, os)),
            });
        }
        if self.has_context_menu(idle) {
            // The corner square holds the painted triangle and its inset. Its padding around them ends where the
            // centered glyph begins, so a press on the glyph picks the shown tool, while a press on the painted
            // triangle always opens the flyout.
            let short = rect.width().min(rect.height());
            let third = (short / 3.0).max(0.0);
            // The glyph is snapped to whole points, so the clear band is rounded down.
            let clear = ((short - cx.style.glyph) / 2.0).floor().max(0.0);
            let side = cx.style.mark.min(third).min(clear).max(cx.style.painted.min(third));
            let mark = if cx.flow.is_rtl() {
                Rect::from_min_size(egui::pos2(rect.left(), rect.bottom() - side), Vec2::splat(side))
            } else {
                Rect::from_min_size(rect.max - Vec2::splat(side), Vec2::splat(side))
            };
            // Without the triangle the corner takes no press of its own. The part stays: it is what gives the button's
            // node its open state, Expand and Collapse, and Alt+Down.
            cx.part(MARK, mark)
                .sense(if self.has_flyout() && self.marked() { Sense::CLICK } else { Sense::empty() })
                .priority(HitPriority::new(HitLevel::Handle, 0))
                .pointer_only("the Menu key and a right click open the flyout")
                .toggles("menu");
        }
        self.laid = Some(laid);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        let Some(laid) = &self.laid else { return };
        let shown_at = laid.shown;
        let enabled = self.lead(laid).is_some_and(|resolved| resolved.enabled);
        let phase = cx.press().phase;
        let plain = cx.press().mods.is_none();
        // The flyout reaches every tool, so a slot opens on a double-click while any of its tools is enabled, also when
        // the shown one is not; activation below still needs the shown tool enabled.
        let any_enabled = laid.resolved.iter().flatten().any(|resolved| resolved.enabled);
        let eligible = self.double_click_opens && any_enabled;
        let presses = cx.press_count();
        let double_open = cx.memory::<DoubleOpen>().opens(phase, presses, plain, eligible);
        // Only a held double-click needs the buttons: the read runs the view again on every press in the window.
        let down = cx.memory::<DoubleOpen>().click_opening
            && crate::runtime::pointer::press_state(&cx.ctx).buttons.contains(craft_behavior::Buttons::PRIMARY);
        let now = crate::runtime::frame::clock(&cx.ctx);
        let hold = tool_hold(Os::of_egui(cx.ctx.os()));
        let click_opening = cx.memory::<DoubleOpen>().activates_as_click(phase, down, now, hold);
        let alt = self.has_flyout() && cx.activation().is_some_and(|activation| !activation.by_key && activation.mods.alt);
        let stepped = if alt {
            let len = self.tools.len();
            (1..len)
                .map(|step| (shown_at + step) % len)
                .find(|at| laid.resolved.get(*at).and_then(Option::as_ref).is_some_and(|resolved| resolved.enabled))
        } else {
            None
        };
        let (mut open_before, mut open, mut by_pointer) = (false, false, false);
        let idle = self.idle(cx.resolved.selected == Some(true));
        if self.can_open(idle) {
            let menu = cx.popup("menu");
            open_before = menu.is_open(cx);
            if self.has_flyout() {
                menu.trigger_hold(hold, cx);
            }
            if self.has_context_menu(idle) {
                // The trigger takes the key's request, so `overlay` does not find it.
                self.context_key = cx.intents().untaken(&Intent::ContextMenu);
                menu.trigger(Trigger::Context, cx);
            }
            let away = match cx.press().phase {
                PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } => {
                    start.button == PointerButton::Primary && !cx.rect.contains(pos)
                }
                _ => false,
            };
            // A reveal of another tool than the shown one opens the flyout on its row; it selects nothing.
            let reveal = self.reveal_row.is_some_and(|at| at != shown_at);
            // A press on the slot closes the open flyout at once, so its release is a plain click; held on, the hold above
            // opens the flyout again. A press right after a right click counts as a double-click's second, and closes too.
            let pressed = matches!(phase, PressPhase::Down { start, .. } if start.button == PointerButton::Primary);
            if pressed && menu.is_open(cx) {
                menu.close(cx);
            } else if (double_open || (self.has_flyout() && (away || reveal))) && !menu.is_open(cx) {
                // One-tool slots opt in to double-click only, never ordinary drag or reveal.
                menu.open(cx);
                by_pointer = double_open;
            }
            if self.hover_opens {
                let on_button = cx.press().phase.is_press() || self.has_flyout() && cx.part(MARK).press.phase.is_press();
                // A disabled button still senses hover, but it opens nothing: the press triggers need an enabled one too.
                let over = cx.response.hovered() && cx.response.enabled();
                let seen = HoverOpener::new(cx.id, Some(menu.id())).pointer(over, on_button).open(menu.is_open(cx));
                let ctx = cx.ctx.clone();
                match cx.memory::<HoverOpen>().follow(&ctx, &seen) {
                    Some(HoverStep::Open) => {
                        menu.open(cx);
                        by_pointer = true;
                    }
                    Some(HoverStep::Close) => menu.close_and_refresh(cx),
                    Some(HoverStep::Enter) => self.enter = true,
                    _ => {}
                }
            } else {
                // What the pointer opened before the option went off is no longer its own once the option is back on.
                *cx.memory::<HoverOpen>() = HoverOpen::default();
            }
            open = menu.is_open(cx);
        }
        cx.memory::<OpenedBy>().follow(open_before, open, by_pointer);
        if self.reveal_row.is_some() {
            cx.reveal(cx.rect);
        }
        let pressing = cx.press().phase.is_press();
        let activated = cx.activation().is_some();
        let held = {
            let new_press = matches!(cx.press().phase, PressPhase::Down { .. });
            let slot = cx.memory::<Held>();
            // A press can follow a release with no pass between them: what the last press opened is not this one's.
            if new_press {
                slot.0 = false;
            }
            if pressing {
                slot.0 |= open;
            }
            let held = slot.0;
            if !pressing {
                slot.0 = false;
            }
            held
        };
        self.open = open;
        self.held = held;
        self.double = presses >= 2 && plain;
        // The second click of a double-click that opened the flyout is still a click, not a hold.
        self.activated = activated && (!held || click_opening);
        if alt {
            // The release that ends a hold or a drag away fires nothing, with Alt held or not.
            if let Some(at) = stepped.filter(|_| !held) {
                let tool = &self.tools[at];
                cx.fire(tool.command.clone(), FireSource::Pointer);
                self.picked = Some(tool.id.clone());
            }
        } else if activated && enabled && !(held && !click_opening && (!self.hold_selects || self.click.is_some())) {
            if let Some(click) = &self.click {
                let shift = cx.activation().is_some_and(|activation| !activation.by_key && activation.mods == craft_keymap::Mods::SHIFT);
                let command = if shift { self.shift_click.as_ref().unwrap_or(click) } else { click };
                cx.fire(command.clone(), FireSource::Pointer);
            } else {
                let tool = &self.tools[shown_at];
                cx.fire(tool.command.clone(), FireSource::Pointer);
                self.picked = Some(tool.id.clone());
            }
        }
        if let Some(edit) = self.edit {
            if matches!(cx.press().phase, PressPhase::DragStart { .. }) {
                cx.start_drag(ToolDrag::rail(edit.slot, shown_at), DragPreview::None);
            }
            let target =
                SlotDrop { rect: cx.rect, slot: edit.slot, index: edit.index, tools: edit.tools, vertical: edit.vertical, rtl: cx.flow.is_rtl() };
            self.dropped = cx.drop_target::<ToolDrag, _>(&target);
        }
    }

    /// The flyout: one row per tool, each the tool's command, the shown tool with a check mark and the others with
    /// none, and with `tear_off` the bar beside the rows. Running a row reports its tool and closes the flyout; tearing
    /// it off by the bar reports the pointer and closes it.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        // An idle button stands for none of its tools, so no row is checked.
        let idle = self.idle(cx.resolved.selected == Some(true));
        if !self.can_open(idle) {
            return;
        }
        // A right click is recorded after `update`, so it is read here. It is also recorded on a disabled button, whose
        // menu does not open.
        let asked = self.has_context_menu(idle) && cx.response.enabled() && (self.context_key || cx.context_requested());
        if asked {
            // A flyout that a hold, a double-click or the pointer opened gets the settings row too.
            cx.memory::<OpenedBy>().context = true;
        }
        // The request selects the shown tool too. A one-tool button without a settings row has nothing for the request to
        // open, so the request selects nothing there.
        if self.context_selects && asked && self.picked.is_none() {
            // The shown tool's own command is what runs, not the button's click command.
            let enabled =
                self.laid.as_ref().and_then(|laid| laid.resolved.get(laid.shown)).and_then(Option::as_deref).is_some_and(|resolved| resolved.enabled);
            let tool = self.laid.as_ref().and_then(|laid| self.tools.get(laid.shown)).filter(|_| enabled).cloned();
            if let Some(tool) = tool {
                cx.fire(tool.command, FireSource::Pointer);
                self.picked = Some(tool.id);
            }
        }
        let popup = cx.popup("menu");
        let hover = if self.hover_opens { *cx.memory::<HoverOpen>() } else { HoverOpen::default() };
        let enter = self.enter;
        // A one-tool button has a flyout only for a double-click and the pointer's hover: opened in any other way (Alt+Down,
        // Expand), its popup is the settings row.
        let opened_by = *cx.memory::<OpenedBy>();
        let asked = opened_by.context || !(self.has_flyout() || opened_by.pointer);
        let settings = self.settings_label().cloned().filter(|_| !idle && asked);
        // The menu of a button with no flyout of its own holds the settings row alone: a flyout's rows and bar are left out.
        let alone = settings.is_some() && !self.has_flyout();
        let (tools, shown, tips, marked) = (self.tools, self.shown, self.tips, self.marked_row);
        let tear_off = self.tear_off && !alone;
        let row_keys = self.row_keys.clone();
        let lead = self.lead_row.clone().map(|label| (label, self.idle_glyph()));
        let name = self.laid.as_ref().and_then(|laid| laid.resolved.get(laid.shown)).and_then(Option::as_ref).map(|resolved| resolved.label.clone());
        let name = name.map_or(Label::Empty, Label::Shared);
        // The click command's key as the keymap has it, for the rows whose own command has none.
        let laid = self.laid.as_ref();
        let click_key = laid.filter(|_| self.click_key_on_rows).and_then(|laid| laid.click.as_ref()?.chord_text.clone());
        let own_key = |at: usize| laid.and_then(|laid| laid.resolved.get(at)?.as_ref()).is_some_and(|row| row.chord.is_some());
        let row_keys_shown: Vec<Option<Label>> = (0..tools.len()).map(|at| click_key.clone().filter(|_| !own_key(at)).map(Label::Shared)).collect();
        let bar_name = cx.words::<RailWords>().tear_off.clone();
        let layer = menu::layer(false).place(Place::anchored(Anchor::Response, self.opens, Align::Start));
        // The rows show their tools' icons at the size of a scaled rail they open from, else at the scope's own.
        let percent = cx.env.get::<RailDensity>().percent();
        // PLAN: dp.T2 asks the flyout to bring `reveal_row` into view, but a menu row has no reveal request of its own
        // (`MenuItem` calls no `Focus::reveal`); the rows show from the top, which holds a tool group in every window
        // the rail fits. Owner of the menu rows: ui-widgets.
        let list = |ui: &mut egui::Ui| {
            let row = Row::new().show(ui, |ui, _| {
                let scaled = |overrides: &mut Overrides| {
                    if percent != 100 {
                        overrides.values.set(MenuIconScale::new(percent));
                    }
                };
                let menu = Menu::inline(name.clone());
                let rows = with_env(ui, scaled, |ui| {
                    menu.show(ui, |ui, _| {
                        let mut ran = None;
                        // Without tools the lead row stands for the button, as the shown tool's row does, and is checked.
                        if let Some((label, icon)) = &lead {
                            let item = MenuItem::new(label.clone()).icon(IconSpec::svg(icon.clone()));
                            let item = if tools.is_empty() { item.check(true) } else { item };
                            if item.show(ui).ran {
                                ran = Some(FlyoutRow::Lead);
                            }
                        }
                        for (at, tool) in tools.iter().enumerate().filter(|_| !alone) {
                            // A check before the shown tool and nothing before the others, as the reference application's
                            // flyouts do: an unchosen radio row would draw an empty ring before every other tool.
                            let mut item = MenuItem::command(tool.command.clone()).check(tool.id == *shown && !idle);
                            if let Some(icon) = &tool.icon {
                                item = item.icon(icon.clone());
                            }
                            if let Some(key) = row_keys_shown.get(at).cloned().flatten() {
                                item = item.shortcut(key);
                            }
                            // A keyed tool's row is `<row keys>.<tool key>`; a tool without a key has none.
                            if let (Some(owner), Some(key)) = (row_keys.as_deref(), tool.key.as_deref()) {
                                item = item.automation_key(crate::runtime::access::part_key(owner, key));
                            }
                            let row = show_tooltip(item, ui, tips, &tool.id);
                            if marked == Some(at) {
                                TargetMark::new(row.response.rect).id_salt("marked_row").show_mark(ui);
                            }
                            if row.ran {
                                ran = Some(FlyoutRow::Tool(at));
                            }
                        }
                        if let Some(label) = &settings {
                            if !alone {
                                Divider::horizontal().show(ui);
                            }
                            if MenuItem::new(label.clone()).show(ui).ran {
                                ran = Some(FlyoutRow::Settings);
                            }
                        }
                        ran
                    })
                });
                let bar = tear_off.then(|| TearOffBar::new().label(bar_name.clone()).show(ui));
                (rows.inner.flatten(), bar)
            });
            let flyout = row.output.rect;
            row.inner.map(|(ran, bar)| (ran, bar, flyout))
        };
        let shown_rows = ui.show(popup, hover.layer(layer), |ui, _| {
            let ctx = ui.ctx().clone();
            if enter { crate::runtime::focus::request_first_in(&ctx, || list(ui)).0 } else { list(ui) }
        });
        let Some((ran, bar, flyout)) = shown_rows.flatten() else { return };
        // The release of the press that opened the flyout tears it off over the bar, as a click on the bar does.
        let released = match cx.press().phase {
            PressPhase::Release { pos, .. } if self.held => Some(pos),
            _ => None,
        };
        let torn = bar.and_then(|bar| bar.torn.or(released.filter(|pos| bar.response.rect.contains(*pos))));
        if let Some(row) = ran {
            match row {
                FlyoutRow::Lead => self.lead_ran = true,
                FlyoutRow::Tool(at) => self.picked = Some(tools[at].id.clone()),
                FlyoutRow::Settings => self.settings_ran = true,
            }
            popup.close(cx);
        } else if let Some(pointer) = torn {
            self.torn_off = Some(pointer);
            popup.close(cx);
        } else if released.is_some_and(|pos| !flyout.contains(pos) && !cx.rect.contains(pos))
            && cx.env.get::<FlyoutReleaseAway>() == FlyoutReleaseAway::Closes
        {
            // The press that opened the flyout, released away from it and from the button, closes it and picks
            // nothing, as the reference application's flyouts do (photocraft#17831); `FlyoutReleaseAway::StaysOpen`
            // keeps it open. With the pointer away from the rail, nothing else runs its view again to show the
            // flyout closed.
            popup.close_and_refresh(cx);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let idle = self.idle(cx.resolved.selected == Some(true));
        let laid = self.laid.as_ref();
        let resolved = laid.and_then(|laid| self.lead(laid)).filter(|_| !idle);
        // A command that does not resolve leaves the button's own label as its name.
        let own = (!cx.resolved.label.is_empty()).then(|| cx.resolved.label.to_owned());
        let name = laid.zip(resolved).map(|(laid, resolved)| Self::face_title(laid, resolved).as_ref().to_owned()).or(own);
        if let Some(name) = &name {
            access.name(Name::Text(name.clone()));
        }
        if let Some(hint) = resolved.and_then(|resolved| resolved.hint.as_ref()) {
            access.description(hint.as_ref().to_owned());
        }
        // A click command names the button, so its current state is the button's value.
        if self.click.is_some()
            && !idle
            && let Some(current) = laid.and_then(|laid| laid.current.as_ref())
        {
            access.value(current.as_ref().to_owned());
        }
        // The face covers the whole button, so the button's own node is the face's node. The corner mark is the
        // pointer's and has no node: the button's node reports the flyout open or closed and serves Expand and Collapse.
        access.node(FACE, Role::None);
        if self.has_context_menu(idle) {
            access.has_popup(PopupKind::Menu);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(laid) = &self.laid else { return };
        let face = self.face(laid, cx.resolved.selected == Some(true), cx.style.glyphs);
        ui.face(FACE, face);
    }

    fn finish(self, cx: Cx<'_, Self>) -> FlyoutOutput<T> {
        FlyoutOutput {
            response: cx.response.clone(),
            select: self.picked,
            double_clicked: self.double,
            opened: self.open,
            dropped: self.dropped,
            torn_off: self.torn_off,
            lead_ran: self.lead_ran,
            settings_ran: self.settings_ran,
            activated: self.activated,
        }
    }
}

/// A row of the flyout that ran.
#[derive(Clone, Copy)]
enum FlyoutRow {
    /// The lead row.
    Lead,
    /// The tool at this index.
    Tool(usize),
    /// The shown tool's settings row.
    Settings,
}

/// The style of a tear-off bar: a large handle's width, its grip in the faint ink.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TearOffBarStyle {
    /// Padding and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The bar's width: `size.handle.md`.
    pub width: f32,
    /// The length of the grip's three lines.
    pub grip: f32,
    /// Between two of the grip's lines: `stroke.thick`. Change `width` with it, so the bar holds the three lines.
    pub gap: f32,
    /// The grip's lines: `text.faint`.
    pub ink: StyleColor,
}

/// What a tear-off bar reports.
struct TearOffOutput {
    response: Response,
    /// Where the pointer tore the group off this pass: the drag past slop began, or a click ended.
    torn: Option<Pos2>,
}

impl Outcome for TearOffOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The bar down a flyout's end edge that tears the group off, as tall as the rows it runs beside: a press on it
/// dragged past the press slop reports where the drag began, a click where it ended, so a press reports once. It is
/// the pointer's alone and takes no focus.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(sample = TearOffBar::sample)]
struct TearOffBar {
    #[common]
    common: Common,
    torn: Option<Pos2>,
}

impl TearOffBar {
    /// A bar as tall as the row it stands in, and never shorter than its grip.
    fn new() -> Self {
        TearOffBar { common: Common::new(), torn: None }.sizing(Sizing::Fill)
    }

    fn sample() -> Self {
        TearOffBar::new().label("Tear Off Group")
    }
}

impl Component for TearOffBar {
    const ROLE: Role = Role::BUTTON;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = TearOffBarStyle;
    type Output = TearOffOutput;

    fn style(cx: &StyleCx<'_>, _: TearOffBarStyleKey) -> TearOffBarStyle {
        let tokens = cx.tokens;
        TearOffBarStyle {
            metrics: Metrics::new(),
            width: tokens.size.handle.md,
            grip: tokens.size.icon.sm,
            gap: tokens.stroke.thick,
            ink: cx.color(tokens.color.text.faint),
        }
    }

    /// The bar's width and its grip's height, in the measuring run and the real run alike: the row it fills gives it the
    /// height of the rows beside it.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.style.width, cx.style.grip)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let _ = cx
            .part(BAR, rect)
            .sense(Sense::DRAG | Sense::CLICK)
            .cursor(CursorIcon::Grab)
            .drag_cursor(CursorIcon::Grabbing)
            .state_layer()
            .pointer_only("the flyout's rows reach its tools from the keys");
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.torn = match cx.part(BAR).press.phase {
            PressPhase::DragStart { pos, .. } | PressPhase::Release { pos, click: true, .. } => Some(pos),
            _ => None,
        };
    }

    /// Three short lines across the middle of the bar.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let centre = cx.content_rect.center();
        for step in [-1.0, 0.0, 1.0] {
            let x = centre.x + step * style.gap;
            let line = vec![Pos2::new(x, centre.y - style.grip / 2.0), Pos2::new(x, centre.y + style.grip / 2.0)];
            ui.draw().stroke(&PaintShape::Path(line), StrokeWidth::Thin, style.ink);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TearOffOutput {
        TearOffOutput { response: cx.response.clone(), torn: self.torn }
    }
}
