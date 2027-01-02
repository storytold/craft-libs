//! `MenuItem` (11.4, 12.3): one row of a menu, and the level it shares with the rows around it.

use super::popup::MenuStep;
use crate::contract::{
    Access, Common, Component, Cx, Focus as _, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props, Remember as _, Resolved,
    Role, Styled as _,
};
use crate::display::{Kbd, KbdStyle};
use crate::list::RowStyleCx as _;
use crate::primitives::{HAlign, IconSpec, TextRun};
use crate::runtime::access::PopupKind;
use crate::runtime::commands::{CommandKind, CommandRef, FireSource, ResolvedCommand};
use crate::runtime::env::{EnvView, Label};
use crate::runtime::frame;
use crate::style::{ComponentStyle, Flags, FocusLook, IconLook, StyleCx, SurfaceLook, TextLook, TypeRole};
use craft_behavior::{AccessAction, ColumnKey, Flow, IconId, Insets, Metrics, NavMove, PartKey, Proposal, Sense};
use craft_keymap::mnemonic;
use craft_theme::{Contrast, MenuTint, Rgba, States};
use egui::{Context, Id, Rect, Response, Vec2, pos2};
use std::borrow::Cow;

use super::level::{MenuLevel, ValueMark};

/// The part a row's shortcut text shows in, as the face of a `Kbd`.
const SHORTCUT: PartKey = PartKey::new("shortcut");

/// The column of a level's check and radio marks and row icons, and the gap after it, in the menu body's column group.
/// A mark and an icon share one slot, as a native menu's check and bitmap do; the column is two slots wide only when a
/// row of the level has both, and then marks keep the first slot and icons the second.
const LEADS: ColumnKey = ColumnKey::new("menu_leads");

/// The column of a level's samples, and the gap before it, between the label and the shortcut.
const SAMPLES: ColumnKey = ColumnKey::new("menu_samples");

/// The seconds the pointer rests on a row it crossed on its way to another row's open submenu before the row takes
/// over: opens its own submenu, or closes the open one. A row the pointer does not cross that way takes over at once.
const AIM_REST: f64 = 0.3;

/// Closes the menus out from the one a picked row runs in. Focus leaves them first, so a command the row fires after
/// this reaches the stop focus returns to. Every row that runs on a pick (`MenuItem`, `MenuIconRow`) closes through
/// this one path, and so does a pick in a menu body that is no row (`Menu::close_after_pick`).
pub(crate) fn close_on_pick(ctx: &Context) {
    if let Some(menu) = crate::runtime::focus::running_menu(ctx) {
        crate::runtime::focus::return_from_pick(ctx, crate::runtime::focus::PickedIn::Menus(menu));
    }
}

/// Registers the row `id` named `label` with its menu level for this pass: the level gives it its mnemonic (`own`, or
/// its pick from the label) and runs it on a typed letter. Every row the level counts registers through here, in the
/// measuring run of the menu body and in its real run.
pub(super) fn register_row(ctx: &Context, level: &MenuLevel, id: Id, label: &str, own: Option<mnemonic::Own>, enabled: bool) {
    level.register(ctx.cumulative_pass_nr(), id, label, own, enabled);
}

/// The Back or Forward a row of `level` took this pass and does not use itself: Back in a submenu closes it, and in a
/// top-level menu either one asks the bar for the neighbouring menu, in the keys' direction.
pub(super) fn leave_level(ctx: &Context, level: &MenuLevel, rtl: bool, back: bool, forward: bool) {
    if back && level.is_submenu() {
        level.request_close();
    } else if !level.is_submenu() && (back || forward) {
        level.request_step(if back != rtl { MenuStep::Prev } else { MenuStep::Next });
        frame::request_repaint(ctx);
    }
}

/// Where a label of the menu body around `ctx`'s running row starts: past the level's shared lead column (its gaps
/// included), so a row with no mark or icon lines its label up with the rows that have them. A row reporting no mark
/// or icon of its own adds nothing to the column.
pub(super) fn label_start(ctx: &Context) -> f32 {
    shared_width(ctx, &LEADS, 0.0)
}

/// The width the column group of the menu body gives `column`, or the row's `own` outside a group.
fn shared_width(ctx: &Context, column: &ColumnKey, own: f32) -> f32 {
    crate::layout::ambient_width(ctx, column, own).unwrap_or(own)
}

/// The metrics of a menu row. Its content sits `space.pad.regular` in from the popup's own padding, so a label starts
/// clear of the edge; under [`MenuGutters::Both`] the slots at the row's two ends are that inset. The text line sets a
/// `compact` row's height, as in a classic menu; any other row stands a menu row high.
fn row_metrics(cx: &StyleCx<'_>, compact: bool) -> Metrics {
    let pad = if cx.env::<MenuGutters>() == MenuGutters::Both { 0.0 } else { cx.tokens.space.pad.regular };
    let mut metrics = cx.control().metrics();
    metrics.padding = Insets::new(pad, pad, metrics.padding.top, metrics.padding.bottom);
    metrics.min_size.y = if compact { 0.0 } else { cx.menu_row_height() };
    metrics
}

/// What the pointer and the keyboard did to a menu row in this pass. Every row that can be the level's active row
/// (`MenuItem`, `MenuIconRow`) reads it through [`RowInput::of`] and makes itself active by [`RowInput::activate`], so
/// the rules live once: which row is active, and what the first key in a menu the pointer opened does.
pub(crate) struct RowInput {
    /// The pointer moved in this pass.
    pub moving: bool,
    /// The pointer is over the row.
    pub hovered: bool,
    /// The row holds the focus.
    pub focused: bool,
    /// The row took Enter or Space as the first key in a menu the pointer opened, holding the focus the menu gave it
    /// as it opened, while the pointer had not lit it: the row does not run on it and is not made active by it.
    /// [`RowInput::of`] answers the key instead.
    pub withheld: bool,
    keyboard: bool,
    gained: bool,
    started: bool,
}

impl RowInput {
    /// The row's input in this pass; the row's memory keeps the focus and keyboard facts of the pass before, to see
    /// when focus lands on the row or the keyboard starts driving the menu.
    ///
    /// Enter or Space as the first key in a menu the pointer opened reaches the focused row, which the pointer may never
    /// have lit: the row withholds it, and the key runs the row the pointer lit, or with none lit only closes the menu,
    /// as a native menu does. A submenu row is no exception: the first key opens no submenu the pointer did not light.
    /// Only the focus the menu gave as it opened is withheld from: a row or part that a request focused (an AccessKit
    /// `Focus`, the app) was aimed at, and the key runs it.
    pub(crate) fn of<C: Component>(cx: &mut Cx<'_, C>, level: &MenuLevel) -> RowInput {
        // The rest restarts at each move: a tracked read.
        let moving = crate::runtime::pointer::position_changed(&cx.core.ctx);
        // A disabled row's response is never hovered, yet the pointer on it still closes another row's open submenu:
        // the pass's resolution of what lies under the pointer answers for it.
        // While the press that opened the menu is held only its opener hovers: the row under the drag stands in for it.
        let hovered = cx.response.hovered() || crate::runtime::pointer::hovers(&cx.core.ctx, cx.id) || cx.opening_drag_over();
        let focused = cx.is_focused();
        let keyboard = level.keyboard();
        let key = cx.activation().filter(|activation| activation.by_key);
        let id = cx.id;
        let rest = cx.memory::<Rest>();
        let gained = focused && !rest.focused;
        rest.focused = focused;
        let started = keyboard && !rest.keyboard;
        rest.keyboard = keyboard;
        let opened = focused && crate::runtime::focus::focus_came_with_open(&cx.core.ctx);
        let lit = level.active_enabled();
        let withheld = started && key.is_some() && opened && lit != Some(id);
        if withheld {
            match lit {
                Some(row) => level.run(cx.core.ctx.cumulative_pass_nr(), row, key.is_some_and(|key| key.repeat)),
                None => {
                    let ctx = &cx.core.ctx;
                    if let Some(menu) = crate::runtime::focus::running_menu(ctx) {
                        crate::runtime::focus::return_from_pick(ctx, crate::runtime::focus::PickedIn::Menus(menu));
                        crate::runtime::overlay::request_close(ctx, menu, crate::runtime::overlay::CloseReason::Requested);
                    }
                }
            }
        }
        RowInput { moving, hovered, focused, withheld, keyboard, gained, started }
    }

    /// Makes the row `id` the level's active row when it `runs` and the keyboard landed on it. The pointer's row is
    /// made active by its `Menu` before the rows run (`MenuLevel::follow_pointer`); the focused row of a menu the
    /// pointer opened is not active until the keyboard lands on it, and a withheld first key does not make it so.
    /// A focused row that is disabled, when the keyboard landed on it, clears the active row instead, so arrows
    /// continue from the focus rather than from the row the menu had active before it; focus from opening with the
    /// pointer does not drop the row the pointer picked. Rerun the pass when it changes the active row, so rows drawn
    /// earlier use the same selection.
    pub(crate) fn activate(&self, ctx: &Context, id: Id, level: &MenuLevel, runs: bool) {
        let keyboard_landed = self.focused && self.keyboard && (self.gained || self.started);
        let changed = if runs {
            !self.withheld && keyboard_landed && level.activate_row(id)
        } else {
            // A disabled row is never active; keyboard focus landing on it makes the focused row the lead so the
            // next move continues past it.
            !self.withheld && keyboard_landed && level.clear_active()
        };
        if changed {
            frame::request_repaint(ctx);
            frame::discard_pass(ctx, "menu: focus changed the active row");
        }
    }
}

/// The state of a check mark in the mark column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkState {
    /// The tick.
    On,
    /// No mark, but the column is reserved.
    Off,
    /// The mixed dash: on for some of the targets and off for others.
    Mixed,
}

impl From<bool> for MarkState {
    fn from(on: bool) -> MarkState {
        if on { MarkState::On } else { MarkState::Off }
    }
}

/// The mark a row shows in its mark column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    /// A check mark: the tick, the mixed dash, or nothing.
    Check(MarkState),
    /// A radio mark, shown while the value is true.
    Radio(bool),
}

/// The style of a menu row: the hover fill, the label, the row's icon and its detail.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct MenuItemStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// The focus ring. The command highlight can be as quiet as a pointer hover, so the key focus has a look of its own.
    #[style(focus)]
    pub focus: FocusLook,
    /// Padding, the least size, and the gap after a mark or an icon and before the end slot. The field rows and the icon rows
    /// of a menu take their side padding from here. A row stands as much higher than the least height as its icon's side
    /// exceeds the control's icon.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The label and the marks.
    #[style(text)]
    pub text: TextLook,
    /// The row's icon, the check and radio marks and the submenu arrow, and their side.
    #[style(icon)]
    pub icon: IconLook,
    /// The detail, in `text.muted`: a line under the label in this type, or after the label in the label's type
    /// ([`MenuDetailPlace::After`]).
    #[style(text)]
    pub detail: TextLook,
    /// The label of a heading row.
    #[style(text)]
    pub heading: TextLook,
    /// The least space between the label and the shortcut, a sample or a detail after it: `space.gap.section`.
    pub shortcut_gap: f32,
    /// The gap between a submenu and its parent menu: `space.gap.tight`.
    pub submenu_gap: f32,
    /// The shortcut reads in the label's type, not the `Kbd`'s own caption: [`MenuShortcutType::Label`] and
    /// [`MenuShortcutType::Slanted`].
    pub shortcut_in_label_type: bool,
    /// The shortcut is slanted: [`MenuShortcutType::Slanted`].
    pub shortcut_slanted: bool,
    /// The height of the shortcut where an adjustment made it higher than the tokens do, else 0.
    #[style(closed = "it is the shortcut's; an `Adjust` of `KbdStyle` changes both")]
    shortcut: f32,
}

/// What a row reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct MenuItemOutput {
    /// The row's response.
    pub response: Response,
    /// The row ran this pass: a click, Enter or Space on it, or its mnemonic letter. A submenu row never runs; it
    /// asks for its submenu.
    pub ran: bool,
    /// A submenu row asks for its submenu to open: the pointer rested on it, Forward (Right, mirrored under
    /// right-to-left) was pressed on it, or it was activated.
    pub opens_submenu: bool,
    /// A submenu row's submenu is the open one of its level: show the `Menu` after the row.
    pub submenu_open: bool,
    /// The row is its level's active row: the pointer moved onto it, or the keyboard moved to it.
    pub active: bool,
    /// The row's rect grown by the menu's padding and by the lane of the menu's scroll bar: where a submenu hangs from,
    /// so its first row is level with this one and it starts at the popup's edge.
    pub(crate) frame: Rect,
    level: MenuLevel,
    id: Id,
}

impl MenuItemOutput {
    pub(super) fn sibling_submenu_open(&self) -> bool {
        self.level.sibling_submenu_open(self.id)
    }

    /// A submenu row's menu was shown at `rect` (`open`), or closed itself (`!open`).
    pub(crate) fn note_submenu(&self, open: bool, rect: Rect) {
        self.level.note_submenu(self.id, open, rect);
    }
}

impl Outcome for MenuItemOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        crate::testing::StoryOutput { id: Some(self.response.id), clicked: self.ran, ..crate::testing::StoryOutput::default() }
    }
}

/// The widths of a row's columns and its trailing items, in points; zero for a column the row does not show. The lead
/// column (marks and icons) includes the gap after it, the sample column the gap before it, the end slot
/// ([`MenuGutters::Both`]) the gap before it.
struct Columns {
    lead: f32,
    sample: f32,
    trail: f32,
    end: f32,
}

/// Where the parts of a row's label line lie.
struct Placed {
    lead: Rect,
    label: Rect,
    sample: Rect,
    trail: Rect,
    end: Rect,
}

/// The label line of a row's content `area`: all of it but the detail line of height `detail` under it.
fn label_line(area: Rect, detail: f32) -> Rect {
    Rect::from_min_max(area.min, pos2(area.max.x, (area.max.y - detail).max(area.min.y)))
}

/// Where a menu row's detail ([`MenuItem::detail`]) stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MenuDetailPlace {
    /// On a second line under the label, in the caption type: the row is a line taller.
    #[default]
    Under,
    /// On the label's line after it, in the label's type and the detail's muted ink, the shortcut gap apart: a
    /// one-line row whose detail cuts first when the row is narrow. LoopCraft's Recent rows (the file, then its
    /// folder).
    After,
}

/// What a menu row shows as its shortcut.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum MenuShortcut {
    /// The bound command's chord; none for a row with no command.
    #[default]
    Command,
    /// The caller's text, which wins over the command's chord.
    Text(Label),
    /// No shortcut.
    Hidden,
}

/// Whether the rows of a context menu show their shortcuts. An app sets it once at its root (`RootEnv::values`); a
/// menu is a context menu when a right click or the Menu key opens it (an opener with `Trigger::Context`, as
/// [`Menu::context`](super::Menu::context) names), and its submenus are too. The rows of every other menu (a menu
/// bar's, a button's) show theirs whatever it says, and a hidden shortcut still runs its command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ContextMenuShortcuts {
    /// A context menu's rows show their shortcuts, as every other menu's.
    #[default]
    Shown,
    /// A context menu's rows show no shortcut column; the menu bar keeps it. FilmCraft's, as production drew them.
    Hidden,
}

impl crate::runtime::env::EnvValue for ContextMenuShortcuts {
    fn root() -> Self {
        ContextMenuShortcuts::Shown
    }
}

/// Whether menu rows show icons. An app sets it once at its root (`RootEnv::values`); it holds for every menu (a menu
/// bar's, a button's, a context menu's) and their submenus. Marks and swatches stay: they carry state, not decoration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum MenuIcons {
    /// A row shows its own icon, or the one its bound command names.
    #[default]
    Shown,
    /// No row shows an icon and no level reserves an icon column: text-only menus. FilmCraft's, as production drew them.
    Hidden,
}

impl crate::runtime::env::EnvValue for MenuIcons {
    fn root() -> Self {
        MenuIcons::Shown
    }
}

/// The side of the icons and marks in menu rows as a percentage of the control's icon: 100 (the default) keeps the
/// control's. Larger icons make the rows higher by as much. A tool rail sets it for its slots' flyouts, so their rows
/// show the tools at the rail's own size (`RailDensity::scaled`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
pub struct MenuIconScale(u16);

impl Default for MenuIconScale {
    fn default() -> Self {
        MenuIconScale(100)
    }
}

impl MenuIconScale {
    /// Icons at `percent` of the control's icon, from 100 to 300; one outside them becomes the nearer end.
    pub const fn new(percent: u16) -> Self {
        MenuIconScale(match percent {
            0..=99 => 100,
            100..=300 => percent,
            _ => 300,
        })
    }

    /// The side of a row's icon where the control's is `side`; a scaled side is in whole points, and no less than
    /// `side`.
    fn side(self, side: f32) -> f32 {
        if self.0 == 100 { side } else { (side * f32::from(self.0) / 100.0).round().max(side.ceil()) }
    }
}

/// Which slots at a menu row's two ends a level reserves. An app sets it once at its root (`RootEnv::values`); it holds
/// for every menu (a menu bar's, a button's, a context menu's) and their submenus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum MenuGutters {
    /// A level reserves a lead slot only when one of its rows has a mark or an icon, and a submenu row's arrow ends
    /// where the level's shortcuts end.
    #[default]
    Fit,
    /// Every row keeps a slot at both ends, as a classic desktop menu does, so a level's labels start as far in from
    /// one edge as its shortcuts end from the other: marks (or icons) in the start slot, whether or not a row of the
    /// level has one, and a submenu row's arrow in the end slot, past the shortcuts. The slots are the row's inset
    /// from the popup's padding: the row adds no `space.pad.regular` of its own. A level with a row that has both a
    /// mark and an icon widens only its start side by the icon's slot, as a native menu widens only its check and
    /// bitmap side; the end slot stays one arrow wide. PhotoCraft's.
    Both,
}

/// The type a menu row's shortcut reads in. An app sets it once at its root (`RootEnv::values`); it holds for every
/// menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum MenuShortcutType {
    /// In the caption type of a `Kbd`, smaller than the label.
    #[default]
    Caption,
    /// In the row label's type, as a native menu's shortcut reads. FilmCraft's.
    Label,
    /// In the row label's type, slanted, so it reads apart from the label without being smaller. LoopCraft's.
    Slanted,
}

impl MenuShortcutType {
    /// The shortcut reads in the row label's type.
    fn in_label_type(self) -> bool {
        matches!(self, MenuShortcutType::Label | MenuShortcutType::Slanted)
    }
}

/// Whether menu rows and menu bar titles underline their mnemonic letters while the keyboard drives the menus or Alt is
/// held. An app sets it once at its root (`RootEnv::values`). The letters run their rows either way, and AccessKit still
/// reports each row's access key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum MenuMnemonics {
    /// The letter is underlined while it is in use, never on macOS.
    #[default]
    Underlined,
    /// No letter is underlined: menus whose rows carry no marks but their text. LoopCraft's.
    Hidden,
}

impl crate::runtime::env::EnvValue for MenuMnemonics {
    fn root() -> Self {
        MenuMnemonics::Underlined
    }
}

/// How a menu's headings ([`MenuItem::heading`], `Entry::heading`) read. An app sets it once at its root
/// (`RootEnv::values`); it holds for every menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum MenuHeadingLook {
    /// In the detail's look, as written ("Add effect").
    #[default]
    Caption,
    /// In the detail's look, in capitals ("ADD EFFECT"), as a small overline over the rows it names: TextureCraft's.
    /// The heading's accessible name stays as written.
    Overline,
}

/// A row of a menu: a label, an optional icon, a check or radio mark, shortcut text and a detail line under the label.
/// A row bound to a command takes its label, shortcut, enabled and checked state from the command and fires it as a
/// menu row.
///
/// - Running a row (click, Enter or Space, its mnemonic letter) closes the whole chain of menus it sits in and
///   returns focus to where it was before the menus opened (before a menu bar took it, or the Help search field),
///   and only then fires the command: Undo picked from a menu undoes in the text field that held focus.
/// - A submenu row opens a submenu instead: the output's `opens_submenu` asks the caller to open the `Menu` it shows
///   after the row.
/// - [`keep_open`](MenuItem::keep_open) keeps the menus open when the row runs (a check row that toggles).
/// - The mnemonic is the `&` letter of the label, else the first letter no earlier row of the level uses. The
///   underline sits under that letter while Alt is held or the keyboard drives the menu, never on macOS. A label the
///   bound command gives has no `&` markers: "Mirror & Cut" shows its `&`.
/// - The level's active row paints with the shared row fill: the row the pointer moved onto (its `Menu` sets it
///   before the rows run), or the one the keyboard moved to.
/// - A [`tint`](MenuItem::tint) (a user label colour) fills the row behind its content at a strength the theme keeps
///   the text readable on (`MenuTint`); the active, open and disabled looks win over it. The row keeps its text, so the
///   colour is never the only cue.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(content_painter)]
pub struct MenuItem<'a> {
    #[common]
    common: Common,
    command_ref: Option<CommandRef>,
    submenu: bool,
    heading: bool,
    /// An icon before the label.
    #[prop(into)]
    icon: Option<IconSpec<'a>>,
    /// The row shows no icon, not even the one its command names: a text-only menu's row, which is also a line shorter.
    #[prop]
    no_icon: bool,
    /// The row is its label's line plus the menu's padding, not a control's height: a dense classic menu.
    #[style_key]
    #[prop]
    compact: bool,
    /// A check mark, shown while the value is true; the row reserves the mark column either way.
    #[prop]
    check: Option<bool>,
    /// The row's check mark is the mixed dash: checked, but not one value across the targets.
    #[prop(flag)]
    mixed: bool,
    /// A radio mark, shown while the value is true; the row reserves the mark column either way.
    #[prop]
    radio_mark: Option<bool>,
    /// The letter that runs the row, in place of the level's own pick. A letter the label lacks still runs the row,
    /// with nothing underlined. [`Own::Shared`](craft_keymap::mnemonic::Own::Shared) rows may hold one letter together:
    /// typing it moves to the next of them, and Enter runs that row.
    /// [`Own::Unlettered`](craft_keymap::mnemonic::Own::Unlettered) is a row with no letter.
    #[prop(into)]
    mnemonic: Option<mnemonic::Own>,
    /// A muted second line under the label, in the caption role: the row is a line taller and as wide as the longer
    /// line. It is the row's accessible description unless the row has a tooltip.
    #[prop(into)]
    detail: Option<Label>,
    /// Where the detail stands: under the label (the default) or after it on its line.
    #[prop]
    detail_place: MenuDetailPlace,
    /// A swatch of a data colour in the mark column, which a text-only menu keeps (it hides the icon column); a checked
    /// row draws its check instead, so a row shows one mark.
    #[prop]
    swatch: Option<craft_theme::Srgba>,
    /// A user label colour behind the row.
    #[style_key]
    #[prop(into)]
    tint: Option<Rgba>,
    /// What the row shows as its shortcut: the bound command's chord, the caller's text, or nothing.
    shortcut: MenuShortcut,
    /// The sample (`sample`) is painted in place of the label, across the label's room and the sample column; the
    /// label stays the row's accessible name and its mnemonic source.
    #[prop(flag)]
    sample_only: bool,
    /// Running the row leaves the menus open.
    #[prop]
    keep_open: bool,
    /// The checked state of the entry the row shows: a radio mark in a value menu, a check mark elsewhere while true.
    #[prop(name = "entry_checked")]
    entry: Option<bool>,
    sample: Option<(crate::list::ThumbAspect, crate::primitives::FacePaint)>,
    /// The row is the current value of a value menu that marks it with the selection fill (`ValueMark::Fill`).
    chosen: bool,
    ran: bool,
    /// The row took a key activation it does not run: the first key in a menu the pointer opened (`update`).
    withheld: bool,
    opens: bool,
    open: bool,
    active: bool,
    active_highlight: bool,
    submenu_engaged: bool,
}

impl<'a> MenuItem<'a> {
    /// Disables the row and sets its description and its tooltip's disabled text to `reason`.
    #[must_use]
    pub fn disabled_reason(self, reason: impl Into<Label>) -> Self {
        let reason: Label = reason.into();
        self.enabled(false).description(reason.as_str()).tooltip(crate::contract::TooltipSpec::new(reason.clone()).disabled_text(reason))
    }

    /// A row showing `label`, which is also its accessible name.
    pub fn new(label: impl Into<Label>) -> Self {
        MenuItem {
            common: Common::new(),
            command_ref: None,
            submenu: false,
            heading: false,
            icon: None,
            no_icon: false,
            compact: false,
            check: None,
            mixed: false,
            radio_mark: None,
            mnemonic: None,
            detail: None,
            detail_place: MenuDetailPlace::default(),
            swatch: None,
            tint: None,
            shortcut: MenuShortcut::default(),
            sample_only: false,
            keep_open: false,
            entry: None,
            sample: None,
            chosen: false,
            ran: false,
            withheld: false,
            opens: false,
            open: false,
            active: false,
            active_highlight: false,
            submenu_engaged: false,
        }
        .label(label)
    }

    /// A content-painted cell after the label and before the shortcut, in a column shared by the level's rows: as high
    /// as the row's text line and as wide as that height times `aspect`.
    #[must_use]
    pub fn sample(mut self, aspect: crate::list::ThumbAspect, face: crate::primitives::FacePaint) -> Self {
        self.sample = Some((aspect, face));
        self
    }

    /// A row bound to `command`: its label, chord, enabled state and checked state follow the command, and running it
    /// fires the command.
    pub fn command(command: impl Into<CommandRef>) -> Self {
        let command = command.into();
        let mut item = MenuItem::new(Label::Empty);
        item.command_ref = Some(command.clone());
        <MenuItem as Props>::command(item, command)
    }

    /// A row that opens a submenu, with an arrow at its end.
    pub fn submenu(label: impl Into<Label>) -> Self {
        MenuItem { submenu: true, ..MenuItem::new(label) }
    }

    /// A caption over the rows after it, in the detail's look, its text starting where the row labels start. It is no
    /// row: it senses nothing, takes no focus and no mnemonic, and its AccessKit node is a heading.
    pub fn heading(label: impl Into<Label>) -> Self {
        MenuItem { heading: true, ..MenuItem::new(label) }
    }

    /// The label as the row draws it: a heading in capitals under [`MenuHeadingLook::Overline`], else as written.
    fn drawn_label(&self, resolved: &Resolved<'_>, env: &EnvView<'_>) -> String {
        let text = Self::shown_label(resolved, env);
        if self.heading && env.get::<MenuHeadingLook>() == MenuHeadingLook::Overline { craft_i18n::to_display_upper(&text) } else { text }
    }

    /// The look of the label: a heading's is the detail's.
    fn label_look<'s>(&self, style: &'s MenuItemStyle) -> &'s TextLook {
        if self.heading { &style.heading } else { &style.text }
    }

    /// The icon a bound command names, when it names one with a static name.
    fn command_icon(command: Option<&ResolvedCommand>) -> Option<IconSpec<'static>> {
        match command?.icon.as_ref()? {
            Cow::Borrowed(name) => Some(IconSpec::svg(IconId::new(name))),
            Cow::Owned(_) => None,
        }
    }

    /// The icon before the label: none for a `no_icon` row or in an app whose menus show none (`MenuIcons::Hidden`).
    fn lead_icon(&self, command: Option<&ResolvedCommand>, icons: MenuIcons) -> Option<IconSpec<'_>> {
        if self.no_icon || icons == MenuIcons::Hidden {
            return None;
        }
        self.icon.clone().or_else(|| MenuItem::command_icon(command))
    }

    /// Whether each run of the row switches something on or off: its toggle command, or the entry of a marked row that
    /// leaves its menu open. Any other row, such as one that zooms in, runs again while its key is held.
    fn switches(&self, command: Option<&ResolvedCommand>) -> bool {
        command.is_some_and(|command| command.kind == CommandKind::Toggle || command.checked.is_some())
            || (self.keep_open && (self.mixed || self.check.is_some() || self.entry.is_some()))
    }

    /// The mark in the mark column: the caller's own, the bound command's, or the entry's. A `mixed` row shows the
    /// dash whatever the bound command reports: the dash is the caller's statement about its targets.
    fn mark(&self, command: Option<&ResolvedCommand>, level: &MenuLevel) -> Option<Mark> {
        if let Some(on) = self.radio_mark {
            return Some(Mark::Radio(on));
        }
        if self.mixed {
            return Some(Mark::Check(MarkState::Mixed));
        }
        if let Some(on) = self.check {
            return Some(Mark::Check(MarkState::from(on)));
        }
        if let Some(on) = command.and_then(|command| command.checked) {
            return Some(Mark::Check(MarkState::from(on)));
        }
        match self.entry {
            // A filled value menu marks its current row with the selection fill (`flags`), not a mark.
            Some(_) if level.values() && level.value_mark() == ValueMark::Fill => None,
            Some(on) if level.values() => Some(Mark::Radio(on)),
            Some(true) => Some(Mark::Check(MarkState::On)),
            _ => None,
        }
    }

    /// The shortcut as the `Kbd` that shows it: the caller's text, even on a row whose command has a chord; nothing
    /// when hidden, or when the row's level is a context menu whose shortcuts the app hides
    /// ([`ContextMenuShortcuts::Hidden`]); else the bound command's chord, and nothing for a row with no command or
    /// no chord. The caller's text is resolved through `env`, so it draws in the language the access name reads.
    fn keys(&self, command: Option<&ResolvedCommand>, level: &MenuLevel, style: &MenuItemStyle, env: &EnvView<'_>) -> Option<Kbd> {
        if level.shortcuts_hidden() {
            return None;
        }
        // Under `MenuShortcutType::Label` the shortcut reads at the label's size, as a native menu's does.
        let keys = match &self.shortcut {
            MenuShortcut::Text(text) => Some(Kbd::new(env.resolve(text))),
            MenuShortcut::Hidden => None,
            MenuShortcut::Command => match (&self.command_ref, command) {
                (Some(reference), Some(resolved)) if resolved.chord.is_some() => Some(Kbd::command(reference.clone())),
                _ => None,
            },
        };
        let keys = if style.shortcut_in_label_type { keys.map(|keys| keys.set_in(&style.text)) } else { keys };
        keys.map(|keys| keys.slanted(style.shortcut_slanted))
    }

    /// The shortcut text the caller set.
    fn shortcut_text(&self) -> Option<&Label> {
        match &self.shortcut {
            MenuShortcut::Text(text) => Some(text),
            MenuShortcut::Command | MenuShortcut::Hidden => None,
        }
    }

    /// Shortcut text at the end of the row, written by the caller; it wins over the bound command's chord.
    #[must_use]
    pub fn shortcut(mut self, text: impl Into<Label>) -> Self {
        self.shortcut = MenuShortcut::Text(text.into());
        self
    }

    /// Shows no shortcut on the row, whatever the bound command's chord is.
    #[must_use]
    pub fn hide_shortcut(mut self) -> Self {
        self.shortcut = MenuShortcut::Hidden;
        self
    }

    /// Whether the sample takes the label's place: a `sample_only` row that has a sample.
    fn sample_replaces_label(&self) -> bool {
        self.sample_only && self.sample.is_some()
    }

    /// The parts of the label line `line`.
    fn place(&self, columns: &Columns, line: Rect, rtl: bool, trail_gap: f32) -> Placed {
        let step = |width: f32, gap: f32| if width > 0.0 { width + gap } else { 0.0 };
        let (lead, flow) = Flow::new(line, rtl).take_start(columns.lead);
        let (end, flow) = flow.take_end(columns.end);
        let (trail, flow) = flow.take_end(step(columns.trail, trail_gap));
        let (sample, flow) = flow.take_end(columns.sample);
        Placed { lead, label: flow.rect(), sample, trail, end }
    }

    /// The row's label as menu text with `&` markers. A label the bound command gives (its label, or its state's
    /// title) is plain text: each `&` in it shows as written and marks no letter. A label the row was given keeps its
    /// markers.
    fn marked_label<'l>(resolved: &Resolved<'l>) -> Cow<'l, str> {
        if resolved.label_from_command { Cow::Owned(mnemonic::literal(resolved.label)) } else { Cow::Borrowed(resolved.label) }
    }

    /// The text the row shows for its label: its markers dropped.
    fn shown_label(resolved: &Resolved<'_>, env: &EnvView<'_>) -> String {
        mnemonic::marked(&Self::marked_label(resolved), &env.folder()).0
    }

    /// The row's lead column with the gap after each of its slots: a slot for a mark (a check, a radio or a swatch) or
    /// an icon, two for both, as wide as the column group of the menu body gives it (the widest of its rows, from this
    /// pass's measuring run), or the row's own outside a group. Under [`MenuGutters::Both`] a row has at least one slot.
    fn lead_column(&self, ctx: &Context, (side, gap): (f32, f32), command: Option<&ResolvedCommand>, level: &MenuLevel, env: &EnvView<'_>) -> f32 {
        let marked = self.mark(command, level).is_some() || self.swatch.is_some();
        let slots = u8::from(marked) + u8::from(self.lead_icon(command, env.get::<MenuIcons>()).is_some());
        let slots = if env.get::<MenuGutters>() == MenuGutters::Both { slots.max(1) } else { slots };
        let own = f32::from(slots) * (side + gap);
        shared_width(ctx, &LEADS, own)
    }

    /// The row's end slot with the gap before it, where a submenu row's arrow sits: one slot under
    /// [`MenuGutters::Both`], none otherwise.
    fn end_column(env: &EnvView<'_>, (side, gap): (f32, f32)) -> f32 {
        if env.get::<MenuGutters>() == MenuGutters::Both { gap + side } else { 0.0 }
    }

    /// The width of the trailing column a row's arrow or shortcut takes, given the width of its shortcut: the arrow's
    /// slot for a submenu row unless the end slot holds the arrow.
    fn trail_width(&self, side: f32, end: f32, shortcut: impl FnOnce() -> f32) -> f32 {
        match (self.submenu, end > 0.0) {
            (true, true) => 0.0,
            (true, false) => side,
            (false, _) => shortcut(),
        }
    }

    /// The row's sample column with the gap before it: as wide as the column group of the menu body gives it (the
    /// widest sample of its rows), or the row's own outside a group. A sample is as high as the label line, `line`
    /// high; a level with no sample has no column.
    fn sample_column(&self, ctx: &Context, line: f32, gap: f32) -> f32 {
        let own = self.sample.as_ref().map_or(0.0, |(aspect, _)| gap + aspect.of(line));
        shared_width(ctx, &SAMPLES, own)
    }

    /// The row's columns, for a label line `line` high.
    fn columns(&self, cx: &MeasureCx<'_, Self>, level: &MenuLevel, line: f32) -> Columns {
        let side = cx.style.icon.side;
        let command = cx.command();
        let lead = self.lead_column(cx.ui.ctx(), (side, cx.gap()), command, level, &cx.env);
        let sample = self.sample_column(cx.ui.ctx(), line, cx.style.shortcut_gap.max(cx.gap()));
        let end = Self::end_column(&cx.env, (side, cx.gap()));
        let trail = self.trail_width(side, end, || {
            self.keys(command, level, cx.style, &cx.env).map_or(0.0, |keys| {
                let least = cx.proposal == Proposal::Min;
                level.shortcut_width(cx.ui.ctx().cumulative_pass_nr(), cx.id, least, || cx.face(keys).x)
            })
        });
        Columns { lead, sample, trail, end }
    }

    /// The look the detail is set in: after the label it takes the label's type, and its own case, weight and factor.
    fn detail_look(&self, style: &MenuItemStyle) -> TextLook {
        match self.detail_place {
            MenuDetailPlace::Under => style.detail.clone(),
            MenuDetailPlace::After => style.detail.in_role_of(self.label_look(style)),
        }
    }

    /// The size of the detail; zero without one.
    fn detail_size(&self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.detail.as_ref().map_or(Vec2::ZERO, |detail| {
            let detail = cx.env.resolve(detail);
            cx.layout_at(&TextRun::new(detail.as_str()).look(&self.detail_look(cx.style)), f32::INFINITY).size()
        })
    }

    /// A submenu opens on click, hover or forward navigation. Assistive technology can also
    /// ask explicitly to close it, even while the pointer still rests on its row.
    fn update_submenu(&mut self, cx: &mut Cx<'_, Self>, level: &MenuLevel, asked: bool, forward: bool, takes_over: bool) {
        let ctx = cx.core.ctx.clone();
        let enabled = cx.resolved.enabled;
        let focused = cx.is_focused();
        let request = cx.intents().take_access_where(|r| r.target.is_none() && matches!(r.action, AccessAction::Expand | AccessAction::Collapse));
        if enabled && request.as_ref().is_some_and(|r| r.action == AccessAction::Collapse) {
            if level.submenu_open(cx.id) {
                level.clear_submenu();
                level.activate_row(cx.id);
                cx.request_focus(crate::runtime::focus::FocusRequest::Take);
                frame::request_repaint(&ctx);
            }
            return;
        }
        let asked = asked || (enabled && request.is_some());
        // A disabled submenu row opens nothing, yet the pointer resting on it still closes another row's submenu.
        if !enabled && takes_over && level.clear_submenu() {
            frame::request_repaint(&ctx);
        }
        // As the pointer takes over once per move, one Escape closed under a resting pointer stays closed until the
        // pointer moves again.
        let pointed = enabled && takes_over;
        self.opens = asked || (enabled && forward) || pointed;
        // A click or a typed letter lands on the row as a pointer resting on it does: it becomes the level's active
        // row and takes the focus, so the lead of a row the keyboard focused before does not shut the submenu.
        if asked {
            if level.activate_row(cx.id) {
                frame::request_repaint(&ctx);
            }
            if !focused {
                cx.request_focus(crate::runtime::focus::FocusRequest::Take);
            }
        }
        if self.opens {
            let replaces_sibling = level.sibling_submenu_open(cx.id);
            if level.open_submenu(cx.id) {
                // An earlier row may already have drawn the old submenu in this pass.
                if replaces_sibling && frame::discardable(&ctx) {
                    frame::discard_pass(&ctx, "menu: a sibling replaced the open submenu");
                }
                frame::request_repaint(&ctx);
            }
        }
        self.open = level.submenu_open(cx.id);
        if self.open && level.descended(cx.id, focused) {
            // The active row is in the submenu. Keep the accent on its parent so the active path stays visible.
            self.active = false;
            self.submenu_engaged = enabled;
        }
    }

    /// The size of the detail line under the label; zero without one or with the detail after the label.
    fn detail_under(&self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.detail_place == MenuDetailPlace::Under { self.detail_size(cx) } else { Vec2::ZERO }
    }
}

impl Component for MenuItem<'_> {
    const ROLE: Role = Role::MENU_ITEM;
    const ALT_ROLES: &'static [Role] = &[Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO, Role::HEADING];
    const OVERLAYS: bool = false;
    const KEYS: crate::runtime::focus::KeyUse = crate::runtime::focus::KeyUse::of(crate::contract::Input::Pointer).with_moves();
    type Style = MenuItemStyle;
    type Output = MenuItemOutput;

    fn style(cx: &StyleCx<'_>, key: MenuItemStyleKey) -> MenuItemStyle {
        let tokens = cx.tokens;
        let text = &tokens.color.text;
        let c = |rgba: Rgba| cx.color(rgba);
        // A label colour over the popup card, with the text inks moved until they read on it.
        let tint = key.tint.map(|color| MenuTint::derive(color, tokens.color.surface.panel, &tokens.color, cx.contrast() == Contrast::High));
        let (normal, muted) = tint.map_or((text.normal, text.muted), |tint| (tint.text, tint.shortcut));
        // A checked row shows its mark, not a selection fill; a disabled row keeps the tint (`update` draws it plain while the pointer rests on it). The current row of a filled
        // value menu (`SELECTED`, `ValueMark::Fill`) takes the app's chosen-option fill and its ink, under the active row's.
        let (chosen, chosen_ink) = cx.env::<crate::list::ChosenOption>().fill_and_ink(&tokens.color);
        let clear = c(Rgba::TRANSPARENT);
        let rest = tint.map_or(clear, |tint| c(tint.fill));
        let mut surface = cx.command_row_look();
        surface.fill =
            surface.fill.off(States::new(rest, rest, rest, rest)).on(States::new(rest, rest, rest, clear)).when(Flags::SELECTED, c(chosen));
        // A checked row keeps its base ink: its mark shows the check.
        // A tinted row's disabled ink is moved until it reads on the tint; the `on` look draws the row without it.
        let greyed = tint.map_or(text.disabled, |tint| {
            craft_theme::ensure_contrast(
                craft_theme::over(text.disabled, tint.fill),
                tint.fill,
                if cx.contrast() == Contrast::High { 4.5 } else { 3.0 },
            )
        });
        let ink = |base: Rgba| {
            cx.command_row_ink(base)
                .off(States::new(c(base), c(base), c(base), c(greyed)))
                .on(States::new(c(base), c(base), c(base), c(text.disabled)))
                .when(Flags::SELECTED, c(chosen_ink))
        };
        let control = cx.control();
        let side = cx.env::<MenuIconScale>().side(control.icon);
        MenuItemStyle {
            surface,
            focus: cx.focus_look(),
            metrics: row_metrics(cx, key.compact),
            text: TextLook::new(TypeRole::Body, ink(normal)),
            icon: IconLook::new(side, ink(normal)),
            detail: TextLook::new(TypeRole::Caption, ink(muted)),
            heading: TextLook::new(TypeRole::Caption, ink(muted)),
            shortcut_gap: tokens.space.gap.section,
            submenu_gap: tokens.space.gap.tight,
            shortcut_in_label_type: cx.env::<MenuShortcutType>().in_label_type(),
            shortcut_slanted: cx.env::<MenuShortcutType>() == MenuShortcutType::Slanted,
            shortcut: KbdStyle::grown_height(cx, cx.env::<MenuShortcutType>().in_label_type().then_some(TypeRole::Body)),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let level = cx.env.get::<MenuLevel>();
        // The measuring run of the menu body registers the rows, so the real run's letters come from this pass's rows.
        if !self.heading {
            register_row(cx.ui.ctx(), &level, cx.id, &Self::marked_label(cx.resolved), self.mnemonic, cx.resolved.enabled);
        }
        let detail = self.detail_under(cx);
        let text = self.drawn_label(cx.resolved, &cx.env);
        let run = TextRun::new(text.as_str()).look(self.label_look(cx.style));
        let label = if text.is_empty() { Vec2::ZERO } else { cx.layout_at(&run, f32::INFINITY).size() };
        let metrics = &cx.style.metrics;
        let padding = metrics.padding;
        // A larger icon keeps the margin above and below it that the control's icon has. The style's least height leaves
        // this out, as the menu's rows without an icon copy that.
        let least = metrics.min_size.y + (cx.style.icon.side - cx.icon()).max(0.0);
        // The label line paint finds (`label_line`): the row is at least its least height, and the sample is as high
        // as that line.
        let line = label.y.max(cx.style.icon.side).max(least - padding.top - padding.bottom - detail.y);
        let shortcut = cx.style.shortcut > 0.0 && !self.submenu && !self.heading && self.keys(cx.command(), &level, cx.style, &cx.env).is_some();
        let line = if shortcut { line.max(cx.style.shortcut) } else { line };
        let columns = self.columns(cx, &level, line);
        let gap = cx.gap();
        let step = |width: f32, gap: f32| if width > 0.0 { width + gap } else { 0.0 };
        // A sample-only row's sample stands in the label's place: the label takes no width.
        let shown = if self.sample_replaces_label() { 0.0 } else { label.x };
        // A detail after the label stands on its line, the shortcut gap after it.
        let after = if self.detail_place == MenuDetailPlace::After { step(self.detail_size(cx).x, cx.style.shortcut_gap.max(gap)) } else { 0.0 };
        let rest = (shown + after).max(detail.x) + step(columns.trail, cx.style.shortcut_gap.max(gap)) + columns.end;
        // A row measured before the level's widest lead or sample read narrower columns: the body's group adds the
        // widest columns to what the rows reach past them.
        crate::layout::report_beyond(cx.ui.ctx(), &[LEADS, SAMPLES], padding.start + padding.end + rest);
        let width = columns.lead + columns.sample + rest;
        Vec2::new(cx.room.map_or(width, |room| width.min(room)), line + detail.y)
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    fn sense(&self) -> Sense {
        if self.heading { Sense::empty() } else { Sense::CLICK | Sense::FOCUS }
    }

    /// The shortcut's slot, which paints as the face of a `Kbd`.
    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let level = cx.env.get::<MenuLevel>();
        let line = label_line(cx.content_rect, self.detail_under(cx).y);
        let columns = self.columns(cx, &level, line.height());
        if columns.trail == 0.0 || self.submenu || self.heading {
            return;
        }
        let rtl = cx.flow.is_rtl();
        let placed = self.place(&columns, line, rtl, cx.style.shortcut_gap.max(cx.gap()));
        let (rect, _) = Flow::new(placed.trail, rtl).take_end(columns.trail);
        cx.part(SHORTCUT, rect);
    }

    fn flips_on_activation(&self, cx: &Cx<'_, Self>, _: Option<craft_behavior::PartRef>) -> bool {
        self.switches(cx.command.as_deref())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.heading {
            return;
        }
        cx.join_roving();
        let ctx = cx.core.ctx.clone();
        let level = cx.env.get::<MenuLevel>();
        self.chosen = self.entry == Some(true) && level.values() && level.value_mark() == ValueMark::Fill;
        let enabled = cx.resolved.enabled;
        register_row(&ctx, &level, cx.id, &Self::marked_label(cx.resolved), self.mnemonic, enabled);
        let (mut forward, mut back) = (false, false);
        while let Some((step, _)) = cx.intents().take_move() {
            match step {
                NavMove::Forward => forward = true,
                NavMove::Back => back = true,
                _ => {}
            }
        }
        leave_level(&ctx, &level, cx.flow.is_rtl(), back, forward && !self.submenu);
        let now = frame::clock(&ctx);
        let input = RowInput::of(cx, &level);
        let (moving, hovered) = (input.moving, input.hovered);
        // The pointer's last move headed for the open submenu of another row: this row is one it crosses on the way.
        let heading = level.aimed(cx.id);
        let rested = {
            let rest = cx.memory::<Rest>();
            // Scrolling can put a submenu under a still pointer. Only start the rest when the pointer
            // moves over the row, or the child can take focus and pin the row while the user wheels past.
            if !hovered {
                rest.since = None;
                rest.taken = false;
            } else if moving {
                rest.since = Some(now);
                rest.taken = false;
            }
            rest.since.map(|since| now - since)
        };
        // The pointer takes the level over once per stay on the row, when the aim lets it: a pointer resting since then
        // does not take it back from a row that a click, a letter or a key made active after.
        let takes_over = rested.is_some_and(|time| !heading || time >= AIM_REST) && !cx.memory::<Rest>().taken;
        if takes_over {
            cx.memory::<Rest>().taken = true;
        }
        // The pointer resting on a greyed tinted row draws it plain, without its tint and without a highlight: the fill's
        // `on` look of a disabled row is clear, and the row shows it while the pointer is on it.
        if hovered && !enabled && self.tint.is_some() {
            cx.show_on_look();
        }
        // The first key in a menu the pointer opened, on a row the pointer did not light, is answered by `RowInput::of`.
        let first_key = input.withheld;
        // The focused row of a menu that the pointer opened is not active: the keyboard makes it so when focus lands on
        // it or the keyboard starts driving the menu.
        input.activate(&ctx, cx.id, &level, enabled);
        // A disabled row is never active.
        let (active, active_highlight) = level.row_activity(cx.id);
        self.active = enabled && active;
        self.active_highlight = enabled && (active_highlight || cx.opening_drag_over());
        // A crossed row waits for the rest to end: one pass when it does.
        if heading
            && let Some(rested) = rested
            && rested < AIM_REST
        {
            frame::request_repaint_after(&ctx, AIM_REST - rested);
        }
        // A field that drives the menu hands the row its held key's repeats too.
        let typed = enabled && level.take_run(cx.id).is_some_and(|repeat| !(repeat && self.switches(cx.command.as_deref())));
        self.withheld = first_key;
        let asked = enabled && (typed || (cx.activation().is_some() && !first_key));
        if self.submenu {
            self.update_submenu(cx, &level, asked, forward, takes_over);
            return;
        }
        if takes_over && level.clear_submenu() {
            frame::request_repaint(&ctx);
        }
        if asked && !self.keep_open {
            close_on_pick(&ctx);
        }
        // Every activation of a menu row reaches its command as `FireSource::Menu`, whether it was typed, clicked or keyed.
        // A typed letter also runs a row that has no command: the injected activation closes the menu.
        if typed || (asked && cx.command.is_some()) {
            cx.activate(FireSource::Menu);
        }
        if asked && self.keep_open {
            cx.keep_open();
        }
        self.ran = asked;
    }

    /// A submenu row never runs: it opens its submenu, and the menus stay open. Nor does a row whose key activation it
    /// withheld: the row the pointer lit runs instead, or none.
    fn activated(&self, cx: &Cx<'_, Self>) -> bool {
        !self.submenu && !self.withheld && cx.activation().is_some()
    }

    fn flags(&self) -> Flags {
        let mut flags = Flags::empty();
        // A mixed row reports Mixed, not Checked, as the list's and the tile grid's toggles do. Only the mark the row
        // really shows counts: a radio mark wins the mark column, so such a row reports Checked.
        let mixed = self.mixed && self.radio_mark.is_none();
        flags.set(Flags::CHECKED, !mixed && (self.check == Some(true) || self.radio_mark == Some(true) || self.entry == Some(true)));
        flags.set(Flags::MIXED, mixed);
        flags.set(Flags::SELECTED, self.chosen);
        let highlighted = self.active_highlight || self.submenu_engaged;
        flags.set(Flags::LEAD, highlighted);
        // If aim holds an open submenu while a sibling takes the highlight, keep the parent's quieter tint.
        flags.set(Flags::EMPHASIZED, self.open && !highlighted);
        flags
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (rtl, side, gap) = (cx.flow.is_rtl(), cx.style.icon.side, cx.style.metrics.gap);
        let level = cx.env.get::<MenuLevel>();
        let command = cx.command.as_deref();
        let icons = cx.env.get::<MenuIcons>();
        let lead_column = self.lead_column(&cx.core.ctx, (side, gap), command, &level, &cx.env);
        let end = Self::end_column(&cx.env, (side, gap));
        let text = self.drawn_label(cx.resolved, &cx.env);
        let mark = self.mark(command, &level);
        let draw = ui.draw();
        let detail = self.detail.as_ref().map(|detail| cx.env.resolve(detail));
        let detail_run =
            detail.as_ref().map(|detail| TextRun::new(detail.as_str()).look(&self.detail_look(cx.style)).color(cx.resolve(&cx.style.detail.color)));
        let detail_after = self.detail_place == MenuDetailPlace::After;
        let detail_height = if detail_after { 0.0 } else { detail_run.as_ref().map_or(0.0, |run| draw.layout(run, f32::INFINITY).size().y) };
        let trail = self.trail_width(side, end, || cx.part_if_declared(SHORTCUT).map_or(0.0, |part| part.rect.width()));
        let line = label_line(cx.content_rect, detail_height);
        let sample_gap = cx.style.shortcut_gap.max(gap);
        let sample_column = self.sample_column(&cx.core.ctx, line.height(), sample_gap);
        let columns = Columns { lead: lead_column, sample: sample_column, trail, end };
        let placed = self.place(&columns, line, rtl, cx.style.shortcut_gap.max(gap));
        let ink = cx.resolve(&cx.style.icon.color);
        let centred = |slot: Rect| Rect::from_center_size(slot.center(), Vec2::splat(side));
        // A mark takes the lead column's first slot, an icon its last: the same slot unless a row of the level has both.
        if columns.lead > 0.0 {
            let square = Rect::from_center_size(Flow::new(placed.lead, rtl).take_start(side).0.center(), Vec2::splat(side));
            // One mark per row: a checked row's check wins over its swatch, which the swatch painter every icon swatch
            // uses draws otherwise.
            match (mark, self.swatch) {
                (Some(Mark::Radio(true)), _) => draw.filled_radio_mark(square.center(), side, ink),
                (Some(Mark::Check(MarkState::On)), _) => draw.check_mark(square, ink),
                (Some(Mark::Check(MarkState::Mixed)), _) => draw.mixed_mark(square, ink),
                (_, Some(color)) => draw.icon(square, &IconSpec::swatch(color)),
                (Some(Mark::Radio(false)), None) => draw.empty_radio_mark(square.center(), side, ink),
                _ => {}
            }
        }
        if columns.lead > 0.0
            && let Some(icon) = self.lead_icon(command, icons)
        {
            let slot = Flow::new(placed.lead, rtl).take_end(side + gap).0;
            let slot = Flow::new(slot, rtl).take_start(side).0;
            let icon = if icon.color.is_some() { icon } else { icon.color(ink) };
            draw.icon(centred(slot), &icon);
        }
        let underlines = cx.env.get::<MenuMnemonics>() == MenuMnemonics::Underlined;
        let mnemonic = if underlines && (level.keyboard() || cx.modifiers().alt) { level.mnemonic_of(cx.id).and_then(|(_, at)| at) } else { None };
        let look = self.label_look(cx.style);
        let run = TextRun::mnemonic(text.as_str(), mnemonic).elide().look(look).color(cx.resolve(&look.color));
        // A sample-only row draws no label: the label stays its accessible name and its mnemonic source.
        let label = (!self.sample_replaces_label()).then(|| draw.layout(&run, placed.label.width()));
        let label_width = label.as_ref().map_or(0.0, |layout| layout.size().x);
        // A detail after the label takes what the label leaves of its room, the shortcut gap after it, and cuts first.
        let after_gap = cx.style.shortcut_gap.max(gap);
        let left = placed.label.width() - label_width - after_gap;
        let after = detail_run.as_ref().filter(|_| detail_after && left > 0.0).map(|run| {
            let (room, _) = Flow::new(placed.label, rtl).take_end(left);
            (room, draw.layout(&run.clone().elide(), room.width()))
        });
        // A look that centres the label or ends it moves the two as one line.
        let aligned = run.align != HAlign::Start;
        let label_room = match &after {
            Some((_, detail)) if aligned => Flow::new(placed.label, rtl).take_end(after_gap + detail.size().x).1.rect(),
            _ => placed.label,
        };
        let mut moved = 0.0;
        if let Some(layout) = &label {
            let size = layout.size();
            let x = draw.text_x(label_room, &run, layout);
            if aligned {
                moved = x - if rtl { placed.label.max.x - size.x } else { placed.label.min.x };
            }
            draw.galley(pos2(x, placed.label.center().y - size.y / 2.0), layout);
        }
        if let Some((room, layout)) = &after {
            let size = layout.size();
            let x = if rtl { room.max.x - size.x } else { room.min.x };
            draw.galley(pos2(x + moved, room.center().y - size.y / 2.0), layout);
        }
        // The detail under the label starts where the label starts, under the label line.
        if !detail_after && let Some(run) = &detail_run {
            let run = run.clone().elide();
            let layout = draw.layout(&run, placed.label.width());
            draw.galley(pos2(draw.text_x(placed.label, &run, &layout), line.max.y), &layout);
        }
        // Samples start at one edge of the shared column, after its gap, so a level's samples line up; a sample-only
        // row's sample takes the label's room and the column.
        if let Some((aspect, face)) = &self.sample {
            let rect = if self.sample_only {
                placed.label.union(placed.sample)
            } else {
                Flow::new(placed.sample, rtl).span(sample_gap, aspect.of(line.height()))
            };
            face.paint(&ui.content_painter(cx), rect);
        }
        if self.submenu {
            // The arrow ends the row: in the end slot past the shortcuts when the row has one, else at the trailing column's end.
            let slot = Flow::new(if columns.end > 0.0 { placed.end } else { placed.trail }, rtl).take_end(side).0;
            let arrow = cx.env.get::<crate::controls::disclosure::SubmenuArrow>();
            draw.icon(centred(slot), &crate::controls::disclosure::DisclosureGlyph::submenu_of(arrow).color(ink));
        } else if cx.part_if_declared(SHORTCUT).is_some()
            && let Some(keys) = self.keys(command, &level, cx.style, &cx.env)
        {
            ui.face(SHORTCUT, keys);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let level = cx.env.get::<MenuLevel>();
        access.name(Name::Text(Self::shown_label(cx.resolved, &cx.env)));
        if self.heading {
            access.role(Role::HEADING);
            return;
        }
        match self.mark(cx.command.as_deref(), &level) {
            Some(Mark::Radio(_)) => {
                access.role(Role::MENU_ITEM_RADIO);
            }
            Some(Mark::Check(_)) => {
                access.role(Role::MENU_ITEM_CHECK_BOX);
            }
            // The fill replaces the painted radio mark only. Keep the same choice and checked state for assistive technology.
            None if self.entry.is_some() && level.values() => {
                access.role(Role::MENU_ITEM_RADIO);
            }
            None => {}
        }
        if self.submenu {
            access.has_popup(PopupKind::Menu).expanded(self.open);
        }
        if let Some((letter, _)) = level.mnemonic_of(cx.id) {
            access.access_key(letter);
        }
        if let Some(text) = self.shortcut_text() {
            access.shortcut(cx.env.resolve(text).as_str().to_owned());
        } else if self.shortcut == MenuShortcut::Hidden {
            access.no_shortcut();
        }
        if cx.resolved.tooltip.is_none()
            && let Some(detail) = &self.detail
        {
            access.description(cx.env.resolve(detail).as_str().to_owned());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> MenuItemOutput {
        let level = cx.env.get::<MenuLevel>();
        // The frame is where a submenu hangs: the row with the popup padding and the scroll bar beside it, widened by
        // `gap.tight` on both sides so a submenu that flips to the other side keeps the gap.
        let frame = level.submenu_frame(cx.response.rect).expand2(egui::vec2(cx.style.submenu_gap, 0.0));
        MenuItemOutput {
            response: cx.response.clone(),
            ran: self.ran,
            opens_submenu: self.opens,
            submenu_open: self.open,
            active: self.active,
            frame,
            level,
            id: cx.id,
        }
    }
}

/// Since when the pointer has rested on a row (its last move over the row), and whether the row had the focus in the
/// last pass.
#[derive(Clone, Default)]
struct Rest {
    since: Option<f64>,
    /// The pointer took the level over for the row since its last move over the row (`MenuItem::update`).
    taken: bool,
    focused: bool,
    /// Whether the keyboard drove the menu in the last pass.
    keyboard: bool,
}
