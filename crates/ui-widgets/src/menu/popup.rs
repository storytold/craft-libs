//! `Menu` (11.4, 15.4): the container of menu rows, on a menu layer, inline, or as a submenu.

use super::item::{MenuItem, MenuItemOutput, RowInput, close_on_pick, label_start, leave_level, register_row};
use super::level::{LevelMemory, MenuLevel, level_env};
use super::words::MenuWords;
use crate::contract::overlay::{Anchor, Dismiss, OpenerEscape, Outside, Place, Popup};
use crate::contract::{
    Access, Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, EndRegion, Entry, Focus as _, Gap, Hosted, HostedKey, Hosting,
    InBar, InMenu, LeastWidth, MeasureCx, Meta as _, Mount, Name, NoValue, Outcome, Overlay, POPUP_PAD, Pad, PaintUi, PartsCx, Pointer as _,
    Props as _, Remember as _, Role, Scroll, Show as _, ShowContainer as _, Sizing, Styled as _, Trigger,
};
use crate::display::Divider;
use crate::list::RowStyleCx as _;
use crate::primitives::TextRun;
use crate::runtime::access::part_key;
use crate::runtime::env::{Env, EnvValue, Label, with_env};
use crate::runtime::focus::{FocusPolicy, Initial};
use crate::runtime::frame;
use crate::runtime::overlay::CloseReason;
use crate::style::{ComponentStyle, Flags, StyleCx, SurfaceKind, SurfaceLook, TextLook};
use craft_behavior::overlay::{Align, Side};
use craft_behavior::{Arrows, Flow, Metrics, MotionMode, NavMove, NavShape, Proposal, Roving, Sense, Value};
use craft_keymap::{Chord, Key, mnemonic};
use egui::{Rect, Response, Ui, Vec2, pos2};
use std::sync::Arc;

/// The style of a menu: the surface comes from the container.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct MenuStyle {
    /// No padding beyond the container's, and no least size.
    #[style(metrics)]
    #[style(closed = "a submenu hangs `pad` from its row, the padding of the menu's container; a `TokenAdjust` changes both")]
    metrics: Metrics,
    /// The padding of the popup around the rows.
    #[style(closed = "the menu's container pads the rows by the same token; a `TokenAdjust` changes both")]
    pad: f32,
}

/// The neighbouring menu a top-level menu asks its bar for when Left or Right reaches it unhandled. The directions
/// are the keys', not reading order: `Prev` is the Left key, which a right-to-left bar reads as the next title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuStep {
    /// The Left key.
    Prev,
    /// The Right key.
    Next,
}

/// Whether Up on a menu's first row and Down on its last continue at the other end: the menus of a menu bar do, as a
/// window's menu bar does; a context menu, a button's menu, a value list and their submenus stop at their ends
/// (photocraft#15227). A submenu takes it from the menu its row is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
pub(crate) struct MenuWraps(pub(crate) bool);

impl EnvValue for MenuWraps {
    fn root() -> Self {
        MenuWraps(false)
    }
}

/// Whether a menu taller than its room shows a scroll bar instead of the strips ([`Menu::scroll_bar`]). A submenu takes
/// it from the menu its row is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
pub(crate) struct MenuScrollBar(pub(crate) bool);

impl EnvValue for MenuScrollBar {
    fn root() -> Self {
        MenuScrollBar(false)
    }
}

/// What a menu returns: its response and how it closed in this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct MenuOutput {
    /// The menu's response.
    pub response: Response,
    /// How the menu closed in this pass; `None` while it stays open. Reported once for each close.
    pub closed: Option<CloseReason>,
    /// The Left or Right a top-level menu left unhandled this pass.
    pub step: Option<MenuStep>,
}

impl Outcome for MenuOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    fn unshown(response: Response) -> Option<Self> {
        Some(MenuOutput { response, closed: None, step: None })
    }
}

/// What [`Menu::pick`] returns: the response, how the menu closed and the value of the entry that ran.
#[derive(Debug)]
#[non_exhaustive]
pub struct MenuPick<T> {
    /// The menu's response.
    pub response: Response,
    /// How the menu closed in this pass.
    pub closed: Option<CloseReason>,
    /// The value of the entry that ran this pass.
    pub picked: Option<T>,
}

impl<T: Value> Outcome for MenuPick<T> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The layer of a menu, or of a submenu: a press outside closes it, a primary one reaches nothing below, and running a
/// row closes the chain. A submenu also closes on an Escape at its own row, which keeps the focus while a click or the
/// pointer opened the submenu, so each Escape closes one level.
#[doc(hidden)]
pub fn layer(submenu: bool) -> Overlay {
    let (base, opener) = if submenu { (Overlay::submenu(), OpenerEscape::Close) } else { (Overlay::menu(), OpenerEscape::Default) };
    let dismiss = Dismiss::new().outside(Outside::Absorb).on_activate(true).opener_escape(opener);
    base.dismiss(dismiss).focus(FocusPolicy::MENU.initial(Initial::Default))
}

/// A row of a menu that picks a caller's value: an entry, or a submenu of rows.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum MenuRow<T> {
    /// An entry, shown as [`entry_rows`] shows it.
    Entry(Entry<T>),
    /// An entry with a displayed shortcut. Picking it still returns the entry's value.
    Shortcut(Entry<T>, Label),
    /// A submenu row of the label that shows `rows`, recursively; a submenu with no enabled row is disabled.
    Submenu(Label, Vec<MenuRow<T>>),
}

impl<T> From<Entry<T>> for MenuRow<T> {
    fn from(entry: Entry<T>) -> Self {
        MenuRow::Entry(entry)
    }
}

/// Shows `rows` as `entry_rows` shows entries, a submenu as `Menu::submenu_row_enabled`, and returns the value picked at
/// any depth.
pub fn menu_rows<T: Clone>(ui: &mut Ui, rows: &[MenuRow<T>]) -> Option<T> {
    let level = Env::of(ui).get::<MenuLevel>();
    let (values, owner) = (level.values(), level.owner_key());
    let mut picked = None;
    for row in rows {
        let (entry, shortcut) = match row {
            MenuRow::Entry(entry) => (entry, None),
            MenuRow::Shortcut(entry, text) => (entry, Some(text)),
            MenuRow::Submenu(label, inner) => {
                let mut chosen = None;
                Menu::submenu_row_enabled(ui, label.clone(), has_enabled(inner), |ui, _| {
                    if let Some(value) = menu_rows(ui, inner) {
                        chosen = Some(value);
                    }
                });
                if chosen.is_some() {
                    picked = chosen;
                }
                continue;
            }
        };
        if entry_row(ui, entry, (values, owner.as_deref()), shortcut) {
            picked = entry.value().cloned();
        }
    }
    picked
}

/// Whether any row of `rows`, at any depth, is an enabled entry.
fn has_enabled<T>(rows: &[MenuRow<T>]) -> bool {
    rows.iter().any(|row| match row {
        MenuRow::Entry(entry) | MenuRow::Shortcut(entry, _) => entry.is_enabled() && !entry.is_separator() && !entry.is_heading(),
        MenuRow::Submenu(_, inner) => has_enabled(inner),
    })
}

/// Shows one row per entry, a caption for a heading, a rule for a separator, and returns the index of the entry that
/// ran. In a value menu
/// ([`Menu::values`]) every row is a radio item and the checked entry carries the mark; elsewhere a checked entry
/// carries a check mark. A keyed entry's row is keyed `<menu key>.<entry key>` under the key of the menu (or, in a
/// submenu with none, of the menu it opens from); with no such key the row takes none. A whole key stands as given.
#[doc(hidden)]
pub fn entry_rows<T>(ui: &mut Ui, entries: &[Entry<T>]) -> Option<usize> {
    let level = Env::of(ui).get::<MenuLevel>();
    let values = level.values();
    let owner = level.owner_key();
    let mut ran = None;
    for (at, entry) in entries.iter().enumerate() {
        if entry_row(ui, entry, (values, owner.as_deref()), None) {
            ran = Some(at);
        }
    }
    ran
}

/// One entry's row. `owner` is the menu level's automation key, which an entry's own key is a part of.
fn entry_row<T>(ui: &mut Ui, entry: &Entry<T>, (values, owner): (bool, Option<&str>), shortcut: Option<&Label>) -> bool {
    if entry.is_separator() {
        let divider = if entry.is_emphasized_separator() { Divider::horizontal_emphasized() } else { Divider::horizontal() };
        divider.show(ui);
        return false;
    }
    if entry.is_heading() {
        MenuItem::heading(entry.label().clone()).show(ui);
        return false;
    }
    let mut row = MenuItem::new(entry.label().clone()).enabled(entry.is_enabled()).entry_checked(entry.is_checked());
    if let Some(text) = shortcut {
        row = row.shortcut(text.clone());
    }
    if let Some(icon) = entry.icon_spec() {
        row = row.icon(icon.clone());
    }
    let key = match (entry.full_key_text(), entry.key_text(), owner) {
        (Some(whole), _, _) => Some(Arc::from(whole)),
        (None, Some(key), Some(owner)) => Some(part_key(owner, key)),
        (None, _, _) => None,
    };
    if let Some(key) = key {
        row = row.automation_key(key);
    }
    if let Some(reason) = entry.why_disabled() {
        row = row.disabled_reason(reason.clone());
    }
    // The lead of a value menu starts on the checked entry.
    if values && entry.is_checked() {
        row = row.default_stop();
    }
    row.show(ui).ran
}

/// The value menu that hangs from `opener` and opens on a press of it: every row is a radio item, the checked entry
/// carries the mark and holds the lead when the menu opens.
pub(crate) fn pick_values_from<T: Value + 'static>(ui: &mut Ui, label: impl Into<Label>, opener: &Response, entries: &[Entry<T>]) -> MenuPick<T> {
    Menu::new(label).values().opened_by(opener, Trigger::Press).pick(ui, entries)
}

/// A menu: a popup of [`MenuItem`]s and [`Divider`]s the arrow keys move through, one roving group. Press, context
/// and submenu menus are this container with a different opener.
///
/// - Open state: the menu's open slot, which the opener's trigger and `Popup::open` write; an optional
///   [`open`](Menu::open) binding takes it over. Escape, a press outside, running a row and the other close rules
///   write `false` through the same state, and the output's `closed` says which one.
/// - Opener: [`opened_by`](Menu::opened_by) names the control it hangs from and the trigger that opens it; focus
///   returns to it on a close by key. A context menu hangs from the pointer ([`context`](Menu::context)), a submenu
///   from its row ([`submenu`](Menu::submenu)), whose `MenuItemOutput::submenu_open` says when it shows.
/// - Every row of the body registers with the menu's level: the level gives each its mnemonic and runs the row a
///   typed letter names, with or without a focused row.
/// - The body is one column group: the rows directly in it share the widest lead column (marks and icons), so their
///   labels start at one edge.
/// - A menu over value entries is a value menu ([`values`](Menu::values)) and shows with [`pick`](Menu::pick).
/// - A menu taller than the room its layer has scrolls: strips above and below its rows scroll while the pointer
///   rests on them, the wheel scrolls it, and it keeps the width of its rows. With [`scroll_bar`](Menu::scroll_bar) a
///   scroll bar beside the rows takes the place of the strips.
///
/// Menu-body helpers (`EditMenu`, `PanelMenu`) show their rows in the body and return an output.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct Menu<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// The caller's binding takes the open state over from the menu's slot.
    #[prop]
    open: Option<Bind<'a, bool>>,
    closed: Option<CloseReason>,
    submenu: bool,
    values: bool,
    /// The id of the control the menu hangs from: `Popup` closes the layer through it.
    opener: Option<egui::Id>,
    /// A row of a submenu level took Back.
    back: bool,
    /// The Left or Right key a top-level level left unhandled.
    step: Option<MenuStep>,
    /// The mnemonic letters the level claimed in this run, read from the rows of the run before.
    lettered: Vec<(char, egui::Id, bool)>,
    /// Move keyboard focus to the row named by a mnemonic and wait for
    /// confirmation. The default runs that row as soon as the letter arrives.
    #[prop]
    focus_mnemonics: bool,
    /// The bar shown above the menu in its own modeless layer.
    companion: Option<&'a mut dyn FnMut(&mut Ui)>,
    /// The key the menu's keyed rows are keyed under (`<key>.<row key>`), for a menu whose opener carries the key and
    /// whose own node takes none: the dock's group menu keys its rows under the panel-menu button's key. A menu with
    /// an `automation_key` keys its rows under that key instead.
    #[prop(optional)]
    rows_key: Option<Arc<str>>,
}

impl<'a> Menu<'a> {
    /// Resolves this menu, its rows and the submenus they open through `theme`.
    #[must_use]
    pub fn theme(mut self, theme: crate::contract::ThemeScope) -> Self {
        self.props = self.props.theme(theme);
        self
    }

    /// A modeless bar layer above the menu, in its press family; it closes with the menu, and Escape closes the top
    /// layer first. The bar runs in the menu's end region, which the layer leaves empty in flow, so it takes no room.
    #[must_use]
    pub fn companion(mut self, bar: &'a mut dyn FnMut(&mut Ui)) -> Self {
        self.companion = Some(bar);
        self.props = self.props.end(EndRegion::new());
        self
    }

    /// A menu named `label`. Its open state is the menu's slot until [`open`](Menu::open) binds it.
    pub fn new(label: impl Into<Label>) -> Self {
        let props = ContainerProps::new()
            .surface(SurfaceKind::Popup)
            .pad(POPUP_PAD)
            .body_gap(Gap::None)
            .least_width(LeastWidth::Popup)
            .roving(Roving::new(NavShape::Flat).arrows(Arrows::Vertical))
            .label_column(true)
            .scroll(Scroll::vertical().strips())
            .mount(Mount::Layer(layer(false)));
        Menu {
            common: Common::new(),
            props,
            open: None,
            closed: None,
            submenu: false,
            values: false,
            opener: None,
            back: false,
            step: None,
            lettered: Vec::new(),
            focus_mnemonics: false,
            companion: None,
            rows_key: None,
        }
        .label(label)
    }

    /// Tab leaves this anchored menu in the opener's tab order instead of wrapping in the menu.
    /// Arrow keys still navigate rows. A focus move out closes it without running a row.
    #[must_use]
    pub fn tab_exits(self) -> Self {
        self.with_layer(|mut layer| {
            layer.focus = layer.focus.trap(false);
            layer.dismiss = layer.dismiss.focus_left(true);
            layer
        })
    }

    /// Whether Up on the first row and Down on the last continue at the other end. Off by default: a context menu,
    /// a button's menu and a value list stop at their ends. A menu bar turns it on for its menus, whose submenus
    /// follow.
    #[must_use]
    pub fn wraps(mut self, wraps: bool) -> Self {
        if let Some(roving) = self.props.roving.as_deref_mut() {
            *roving = roving.wrap(wraps);
        }
        self
    }

    /// Whether the menu shows a scroll bar beside its rows, instead of the strips above and below them, while it is
    /// taller than its room. Off by default. The bar takes a lane of its own: the menu is wider by it where the window
    /// has the room, and its rows are narrower where it does not. A menu that fits shows neither. A submenu opened with
    /// [`submenu_row`](Menu::submenu_row) or [`show_submenu_for`](Menu::show_submenu_for) follows the menu its row is
    /// in, and one beside its row opens past the bar; a [`submenu`](Menu::submenu) the caller shows itself takes
    /// its own `scroll_bar` and [`anchor`](Menu::anchor).
    #[must_use]
    pub fn scroll_bar(mut self, bar: bool) -> Self {
        let scroll = if bar { Scroll::vertical() } else { Scroll::vertical().strips() };
        self.props = self.props.scroll(scroll);
        self
    }

    /// Whether the menu shows its overflow as a scroll bar.
    fn has_scroll_bar(&self) -> bool {
        self.props.scroll.is_some_and(|scroll| !scroll.has_strips())
    }

    /// Marks the menu as a value menu: every row is a radio item, whether or not an entry is checked, and the checked
    /// entry holds the lead when the menu opens.
    #[must_use]
    pub fn values(mut self) -> Self {
        self.values = true;
        self
    }

    /// The rows of a menu in the flow of the layer that shows them, with no close rules of their own: the menu of a
    /// control that owns its popup shows its entries through it, on the layer's surface and inside its padding.
    pub fn inline(label: impl Into<Label>) -> Self {
        let props = ContainerProps::new()
            .body_gap(Gap::None)
            .least_width(LeastWidth::Popup)
            .roving(Roving::new(NavShape::Flat).arrows(Arrows::Vertical))
            .label_column(true)
            .scroll(Scroll::vertical().strips());
        Menu {
            common: Common::new(),
            props,
            open: None,
            closed: None,
            submenu: false,
            values: false,
            opener: None,
            back: false,
            step: None,
            lettered: Vec::new(),
            focus_mnemonics: false,
            companion: None,
            rows_key: None,
        }
        .label(label)
    }

    /// A context menu named `label`, hanging from where the pointer was when it opened, with `opener` getting the
    /// focus back when it closes by key. An item's menu hangs from its collection's response and shows while the
    /// collection reports the item's request (`CollectionResponse::menu`), whose key its rows act on.
    pub fn context(label: impl Into<Label>, opener: &Response) -> Self {
        let mut menu = Menu::new(label);
        menu.opener = Some(opener.id);
        menu.with_layer(|overlay| overlay.opened_by(opener, Trigger::Context))
    }

    /// Whether the menu is a context menu: one of its openers opens it with `Trigger::Context` (a right click or the
    /// Menu key).
    fn is_context(&self) -> bool {
        match &self.props.mount {
            Mount::Layer(overlay) => overlay
                .opener
                .as_ref()
                .is_some_and(|first| first.trigger == Trigger::Context || first.others.iter().any(|other| other.trigger == Trigger::Context)),
            _ => false,
        }
    }

    /// The submenu of the row `row`, beside it. It closes with the menu the row sits in.
    pub fn submenu(label: impl Into<Label>, row: &Response) -> Self {
        let mut menu = Menu::new(label).with_layer(|_| layer(true).opened_by(row, Trigger::Click));
        menu.opener = Some(row.id);
        menu.submenu = true;
        menu
    }

    /// A control the menu hangs from, and the trigger on it that opens the menu. The menu closes when the opener is
    /// no longer shown. Called again, it names another opener: the menu opens from any of them, hangs from the
    /// one that opened it (a `Trigger::Context` opener a right click opened, at the pointer), and gives the focus
    /// back to the one the focus was on when it opened.
    #[must_use]
    pub fn opened_by(mut self, opener: &Response, trigger: Trigger) -> Self {
        self.opener.get_or_insert(opener.id);
        self.with_layer(|overlay| overlay.opened_by(opener, trigger))
    }

    /// Where the menu hangs when the opener named last opened it, instead of that opener's rect. A rect or point is
    /// in that opener's layer space.
    #[must_use]
    pub fn anchor(self, anchor: Anchor) -> Self {
        self.with_layer(|overlay| overlay.opener_anchor(anchor))
    }

    /// Shows a [`MenuFieldRow`] named `label` with the leaf `field` at its value place, and returns the field's output;
    /// `None` in a pass that did not show the field (a measuring run).
    // PLAN: ot.F16 says `-> C::Output`; a hosted field has an output only in a pass that shows it.
    pub fn field_row<C: crate::contract::Show>(ui: &mut Ui, label: impl Into<Label>, field: C) -> Option<C::Output> {
        let mut output = None;
        let _ = MenuFieldRow::new(label, field, |shown| output = Some(shown)).show(ui);
        output
    }

    /// Which end of the opener the menu lines up with along the side it hangs from, instead of the reading start:
    /// `Align::End` puts its end edge at the opener's end edge, so it reaches back toward the reading start. The
    /// window still keeps the menu inside it.
    #[must_use]
    pub fn align(self, align: Align) -> Self {
        self.with_layer(|mut overlay| {
            if let Place::Anchored { align: at, .. } = &mut overlay.place {
                *at = align;
            }
            overlay
        })
    }

    /// Which side of its anchor the menu prefers to hang on, instead of below it: `Side::Above` puts a context menu a
    /// right click opened with its bottom edge at the pointer, flush with no gap, so it opens upward. A context menu
    /// covers its anchor, the pointer, so it flips to the other side only when that side holds the whole menu;
    /// otherwise it keeps the requested side, even if the other side is larger, and slides over the pointer. The
    /// window keeps the menu inside it, which can also shift it sideways.
    #[must_use]
    pub fn side(self, side: Side) -> Self {
        self.with_layer(|mut overlay| {
            if let Place::Anchored { side: at, .. } = &mut overlay.place {
                *at = side;
            }
            overlay
        })
    }

    /// A row that opens a submenu showing the rows of `body`, for use inside a menu body. The menu level holds which
    /// submenu row is open, so resting on a second submenu row closes the first.
    pub fn submenu_row(ui: &mut Ui, label: impl Into<Label>, body: impl FnMut(&mut Ui, &mut BodyCx<'_>)) -> MenuItemOutput {
        Menu::submenu_row_enabled(ui, label, true, body)
    }

    /// [`submenu_row`](Menu::submenu_row) with `enabled`: a row with it false draws disabled and does not open (a
    /// submenu none of whose rows can run).
    pub fn submenu_row_enabled(ui: &mut Ui, label: impl Into<Label>, enabled: bool, body: impl FnMut(&mut Ui, &mut BodyCx<'_>)) -> MenuItemOutput {
        Menu::submenu_row_with(ui, label.into(), None, enabled, None, body)
    }

    /// [`submenu_row_enabled`](Menu::submenu_row_enabled) with the head's script name `key` and optional mnemonic.
    pub fn submenu_row_keyed(
        ui: &mut Ui,
        label: impl Into<Label>,
        key: impl Into<Arc<str>>,
        enabled: bool,
        mnemonic: Option<char>,
        body: impl FnMut(&mut Ui, &mut BodyCx<'_>),
    ) -> MenuItemOutput {
        Menu::submenu_row_with(ui, label.into(), Some(key.into()), enabled, mnemonic, body)
    }

    /// [`submenu_row_enabled`](Menu::submenu_row_enabled) whose row takes `mnemonic` in place of the level's pick
    /// ([`MenuItem::mnemonic`]).
    pub fn submenu_row_lettered(
        ui: &mut Ui,
        label: impl Into<Label>,
        enabled: bool,
        mnemonic: Option<char>,
        body: impl FnMut(&mut Ui, &mut BodyCx<'_>),
    ) -> MenuItemOutput {
        Menu::submenu_row_with(ui, label.into(), None, enabled, mnemonic, body)
    }

    /// The one submenu row: its head, keyed `key` and lettered `mnemonic` when given, and the submenu it opens.
    fn submenu_row_with(
        ui: &mut Ui,
        label: Label,
        key: Option<Arc<str>>,
        enabled: bool,
        mnemonic: Option<char>,
        body: impl FnMut(&mut Ui, &mut BodyCx<'_>),
    ) -> MenuItemOutput {
        let mut head = MenuItem::submenu(label.clone()).enabled(enabled);
        if let Some(key) = key {
            head = head.automation_key(key);
        }
        if let Some(letter) = mnemonic {
            head = head.mnemonic(letter);
        }
        let head = head.show(ui);
        Self::show_submenu_for(ui, label, head, body)
    }

    /// Opens a submenu from its drawn head, retaining that row's sizing, bindings and keyboard behavior.
    pub fn show_submenu_for(
        ui: &mut Ui,
        label: impl Into<Label>,
        head: MenuItemOutput,
        body: impl FnMut(&mut Ui, &mut BodyCx<'_>),
    ) -> MenuItemOutput {
        let wraps = Env::of(ui).get::<MenuWraps>().0;
        let scroll_bar = Env::of(ui).get::<MenuScrollBar>().0;
        let mut open = head.submenu_open;
        let show = |ui: &mut Ui| {
            Menu::submenu(label, &head.response)
                .wraps(wraps)
                .scroll_bar(scroll_bar)
                .id(head.response.id.with("submenu"))
                .anchor(Anchor::Rect(head.frame))
                .open(Bind::bound(&mut open))
                .show(ui, body)
        };
        let shown = if head.sibling_submenu_open() { with_env(ui, |env| env.motion = Some(MotionMode::Off), show) } else { show(ui) };
        // `MenuItem::update` does not run in a measuring run, so `open` is false there and would clear the level's
        // open submenu the real run set.
        if crate::runtime::measure::effect(ui.ctx(), "menu::note_submenu") {
            head.note_submenu(open && shown.output.closed.is_none(), shown.output.response.rect);
        }
        head
    }

    /// Closes the whole menu chain for a pick made in a menu body by a control that is no menu row (a swatch in a
    /// submenu), as running a row does: focus returns to the stop that held it before the outermost menu opened, and
    /// the menu the body runs in closes with every menu it opened from. Call it in the body, in the pass of the pick.
    pub fn close_after_pick(ui: &Ui) {
        let ctx = ui.ctx();
        close_on_pick(ctx);
        crate::runtime::overlay::note_pick(ctx);
    }

    fn with_layer(mut self, change: impl FnOnce(Overlay) -> Overlay) -> Self {
        let overlay = match std::mem::take(&mut self.props.mount) {
            Mount::Layer(overlay) => overlay,
            _ => layer(false),
        };
        self.props = self.props.mount(Mount::Layer(change(overlay)));
        self
    }

    /// Shows one row per entry (a rule for a separator) and reports the value of the entry that ran. In a value menu
    /// the checked entry carries the radio mark.
    pub fn pick<T: Value + 'static>(self, ui: &mut Ui, entries: &[Entry<T>]) -> MenuPick<T> {
        let shown = self.show(ui, |ui, _| entry_rows(ui, entries));
        let picked = shown.inner.flatten().and_then(|at| entries.get(at)).and_then(Entry::value).cloned();
        MenuPick { response: shown.output.response, closed: shown.output.closed, picked }
    }
}

impl Component for Menu<'_> {
    const ROLE: Role = Role::MENU;
    const PARTS: bool = false;
    const STOPS: bool = false;
    /// The moves a field that drives the menu routes to it.
    const KEYS: crate::runtime::focus::KeyUse = crate::runtime::focus::KeyUse::of(Self::INPUT).with_moves();
    type Style = MenuStyle;
    type Output = MenuOutput;

    fn style(cx: &StyleCx<'_>, _: MenuStyleKey) -> MenuStyle {
        MenuStyle { metrics: Metrics::default(), pad: crate::contract::pad_of(cx.tokens, POPUP_PAD) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// A pointer move onto an enabled row of the level makes it the active row, before the rows run. A row of a
    /// submenu level that took Back closes the menu. A typed letter runs the row its mnemonic names; the
    /// container claims the letters, so a letter works whichever row is focused. A level the pointer opened with no active row has no lead:
    /// the first key enters it at an end. The active row is the lead, so the first key after the pointer lit a row
    /// moves from that row; a row lit in this pass leads from the next, so only a key in the same frame as the pointer
    /// move that lit it starts from the row lit before.
    ///
    /// A field that drives the menu (Help's search) hands it Up, Down, Page keys, Home and End, which move the active
    /// row, and Enter, which runs the active row, or else the first enabled one; the focus stays in the field.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let level = MenuLevel::of(cx.memory::<LevelMemory>());
        // A menu in a layer opens when its layer shows first; an inline menu never closes.
        let opening = matches!(self.props.mount, Mount::Layer(_)) && crate::runtime::overlay::opening(&cx.core.ctx, cx.core.id);
        level.resume(opening);
        while let Some((mv, _)) = cx.intents().take_move() {
            if level.step_active(mv) {
                frame::request_repaint(&cx.core.ctx);
            }
        }
        // Enter routed from the field arrives as the menu's own activation by key: the row it names runs, and the run
        // closes the menus, not the activation.
        if let Some(activation) = cx.activation().filter(|activation| activation.by_key)
            && let Some(row) = level.active_or_first()
        {
            cx.keep_open();
            level.run(cx.core.ctx.cumulative_pass_nr(), row, activation.repeat);
            frame::request_repaint(&cx.core.ctx);
        }
        // The rows run after this. Follow entry and changed positions, preserving keyboard selection on repeated moves.
        if crate::runtime::pointer::position_changed(&cx.core.ctx) {
            let ctx = cx.core.ctx.clone();
            level.follow_pointer(|row| crate::runtime::pointer::hovers(&ctx, row));
        }
        let keyboard = crate::runtime::focus::keyboard_in_menu(&cx.core.ctx);
        if let Some(roving) = self.props.roving.as_deref_mut() {
            *roving = roving.no_lead(!keyboard && !level.has_active());
        }
        if let Some(row) = level.active() {
            cx.roving_lead(row);
        }
        if level.take_close() {
            match self.opener {
                Some(opener) if self.open.is_none() => Popup::close(opener, cx),
                _ => self.back = true,
            }
        }
        if !self.submenu {
            self.step = level.take_step();
        }
        // The letters the rows' mnemonics name are the level's claims while focus is in it; any other key reaches the
        // app. A greyed row's letter is claimed too and does nothing: the menu stays open and no shortcut runs behind
        // it.
        // A letter several enabled rows share runs none of them: it moves to the next one, which Enter runs. Every press
        // of the frame counts, in the order they were typed: each press of a shared letter moves on by one row, and an Enter
        // typed after it runs that row.
        self.lettered = level.lettered_rows();
        let mut claimed: Vec<(Chord, char)> = Vec::new();
        for &(letter, ..) in &self.lettered {
            if claimed.iter().any(|(_, earlier)| *earlier == letter) {
                continue;
            }
            let Some(key) = Key::from_char(letter) else { continue };
            let chord = Chord::plain(key);
            cx.claim(chord);
            claimed.push((chord, letter));
        }
        let chords: Vec<Chord> = claimed.iter().map(|(chord, _)| *chord).collect();
        let mut typed: Vec<(char, Option<usize>, bool)> = Vec::new();
        while let Some((chord, place)) = crate::runtime::keys::take_first_claimed_placed(&cx.core.ctx, cx.core.id, &chords) {
            let Some(&(_, letter)) = claimed.iter().find(|(claimed, _)| *claimed == chord) else { continue };
            if level.row_of_letter(letter).is_some() {
                typed.push((letter, place, crate::runtime::keys::is_repeat(&cx.core.ctx, place)));
            }
        }
        // A press goes ahead of a held letter's auto-repeat, whichever came first.
        let pressed = typed.iter().any(|(.., repeat)| !repeat);
        for (letter, place, repeat) in typed.into_iter().filter(|(.., repeat)| !(*repeat && pressed)) {
            let Some((row, shared)) = level.row_of_letter(letter) else { continue };
            frame::request_repaint(&cx.core.ctx);
            // Enter or Space typed after the letter in the same frame was routed to the row that held the focus when
            // the frame began: it goes to the row the letter chose.
            if let Some(place) = place {
                crate::runtime::keys::hand_over_activation(&cx.core.ctx, &level.row_ids(), row, place);
            }
            if self.focus_mnemonics || shared {
                level.activate_row(row);
                cx.roving_lead(row);
                crate::runtime::focus::request(&cx.core.ctx, crate::runtime::focus::FocusTarget::Id(row));
            } else {
                // A later press of the frame names the row to run in place of an earlier one: the earlier row may be
                // greyed by now and leave its request unread. The row leaves out a held letter's auto-repeats when each
                // run flips it.
                level.run(cx.core.ctx.cumulative_pass_nr(), row, repeat);
            }
        }
    }

    fn content_env(&self, cx: &Cx<'_, Self>, values: &mut crate::runtime::env::AppValues) {
        level_env(cx, values, self.submenu, self.values, self.is_context(), cx.style.pad, self.rows_key.clone());
        values.set(InMenu(true));
        values.set(MenuWraps(self.props.roving.as_deref().is_some_and(|roving| roving.wrap)));
        values.set(MenuScrollBar(self.has_scroll_bar()));
    }

    /// A level whose rows changed their letters in this run (a submenu's first run registers its rows) asks for one
    /// more pass: the letters it claimed came from the rows before, and a memoized view must not keep that run as
    /// settled, or its replays would keep the old claims.
    fn finish(self, cx: Cx<'_, Self>) -> MenuOutput {
        let level = MenuLevel::of(&cx.recall::<LevelMemory>());
        level.end(cx.core.ctx.cumulative_pass_nr());
        // A measuring run lays the menu out elsewhere than it shows.
        if !crate::runtime::measure::active(&cx.core.ctx) {
            level.note_width(self.has_scroll_bar().then(|| cx.response.rect.x_range()));
        }
        if level.lettered_rows() != self.lettered {
            frame::request_repaint(&cx.core.ctx);
        }
        MenuOutput { response: cx.response.clone(), closed: self.closed.or(self.back.then_some(CloseReason::Requested)), step: self.step }
    }
}

impl Container for Menu<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        self.open.as_mut().map(Bind::reborrow)
    }

    fn closed(&mut self, why: CloseReason) {
        self.closed.get_or_insert(why);
    }

    /// The companion bar, shown as a child layer of the menu's: it is in the menu's press family and closes with the
    /// menu.
    fn end(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let Some(bar) = self.companion.as_mut() else { return };
        if cx.is_exiting() {
            return;
        }
        let label = Env::of(ui).words::<MenuWords>().bar_companion.clone();
        let _ = CompanionLayer::new(label).show(ui, |ui, _| bar(ui));
    }
}

/// The slot of a field row's field.
const FIELD: HostedKey = ("field", 0);

/// The style of a menu's field row: the command highlight and label of every menu row, at a menu row's height.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct MenuFieldRowStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least size and the gap between the label and the field: a [`MenuItemStyle`](super::MenuItemStyle)'s, as
    /// the app adjusts it.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The label.
    #[style(text)]
    pub text: TextLook,
}

/// What a [`MenuFieldRow`] returns. The field's output goes to the closure the row was built with.
#[derive(Debug)]
#[non_exhaustive]
pub struct MenuFieldRowOutput {
    /// The row's response.
    pub response: Response,
}

impl Outcome for MenuFieldRowOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A menu row with a field at its value place: its label at the level's label edge, the field at its end.
///
/// - It is a row of its menu level (its letter, the active row) and one stop of the menu's roving group.
/// - The field is a child of the row's own row group: Tab and the arrows pass over it, the row's activation or its
///   letter moves focus into it, and Escape in the field, once the field no longer claims it for its edit, returns
///   focus to the row; the next Escape closes the menu.
/// - It runs nothing, so the menu stays open while the field is edited.
#[derive(crate::contract::Component)]
pub struct MenuFieldRow<'a> {
    #[common]
    common: Common,
    field: Option<Box<dyn for<'r> Hosted<MenuFieldRow<'r>> + 'a>>,
    /// The field's ideal size in this pass.
    size: Vec2,
    active: bool,
}

impl<'a> MenuFieldRow<'a> {
    /// A row named `label` with the leaf `field`, whose output goes to `output` in the pass that shows it.
    pub fn new<C: crate::contract::Show + 'a>(label: impl Into<Label>, field: C, output: impl FnOnce(C::Output) + 'a) -> Self {
        let field: Box<dyn for<'r> Hosted<MenuFieldRow<'r>> + 'a> = Box::new(Hosting::new(field, output));
        MenuFieldRow { common: Common::new(), field: Some(field), size: Vec2::ZERO, active: false }.label(label)
    }

    fn measure_field(&mut self, cx: &MeasureCx<'_, Self>) {
        if let Some(field) = self.field.as_mut() {
            self.size = field.measure(cx, FIELD, Proposal::Ideal);
        }
    }

    /// The label line of the row: from the level's label edge to the gap before the field.
    fn label_rect(&self, content: Rect, rtl: bool, start: f32, gap: f32) -> Rect {
        let (_, flow) = Flow::new(content, rtl).take_start(start);
        let (_, flow) = flow.take_end(self.size.x + gap);
        flow.rect()
    }

    /// The row's value place, at its end edge, as wide and high as the field measured.
    fn value_rect(&self, content: Rect, rtl: bool) -> Rect {
        let slot = Flow::new(content, rtl).take_end(self.size.x).0;
        Rect::from_center_size(slot.center(), Vec2::new(slot.width(), self.size.y))
    }
}

impl Component for MenuFieldRow<'_> {
    const ROLE: Role = Role::MENU_ITEM;
    const OVERLAYS: bool = false;
    const KEYS: crate::runtime::focus::KeyUse = crate::runtime::focus::KeyUse::of(crate::contract::Input::Pointer).with_moves();
    type Style = MenuFieldRowStyle;
    type Output = MenuFieldRowOutput;

    fn style(cx: &StyleCx<'_>, _: MenuFieldRowStyleKey) -> MenuFieldRowStyle {
        // The label stands on the labels of the menu's other rows, in their type.
        let row = cx.adjusted_style(MenuItem::style(cx, MenuItem::new(Label::default()).style_key()));
        let mut text = row.text;
        text.color = cx.command_row_ink(cx.tokens.color.text.normal);
        MenuFieldRowStyle { surface: cx.command_row_look(), metrics: row.metrics, text }
    }

    /// The label after the level's mark and icon columns, the gap, and the field.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let level = cx.env.get::<MenuLevel>();
        // The measuring run of the menu body registers the rows, so the real run's letters come from this pass's rows.
        register_row(cx.ui.ctx(), &level, cx.id, cx.resolved.label, None, cx.resolved.enabled);
        self.measure_field(cx);
        let text = mnemonic::marked(cx.resolved.label, &cx.env.folder()).0;
        let label = cx.layout_at(&TextRun::new(text.as_str()).look(&cx.style.text), f32::INFINITY).size();
        let width = label_start(cx.ui.ctx()) + label.x + cx.gap() + self.size.x;
        Vec2::new(cx.room.map_or(width, |room| width.min(room)), label.y.max(self.size.y))
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.measure_field(cx);
    }

    /// Registers with the level as every row does and hosts the field's row group. An activation (a click on the row,
    /// Enter, an AccessKit click) or the row's letter moves focus into the field and keeps the menu open.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.join_roving();
        let ctx = cx.core.ctx.clone();
        let level = cx.env.get::<MenuLevel>();
        let enabled = cx.resolved.enabled;
        register_row(&ctx, &level, cx.id, cx.resolved.label, None, enabled);
        let (mut forward, mut back) = (false, false);
        while let Some((step, _)) = cx.intents().take_move() {
            match step {
                NavMove::Forward => forward = true,
                NavMove::Back => back = true,
                _ => {}
            }
        }
        leave_level(&ctx, &level, cx.flow.is_rtl(), back, forward);
        let input = RowInput::of(cx, &level);
        input.activate(&ctx, cx.id, &level, enabled);
        self.active = enabled && level.active() == Some(cx.id);
        cx.host_row_children();
        let typed = enabled && level.take_run(cx.id).is_some();
        let asked = enabled && (typed || (cx.activation().is_some() && !input.withheld));
        if asked {
            cx.keep_open();
            if cx.enter_row_children() {
                frame::request_repaint(&ctx);
            }
        }
    }

    /// The row runs nothing: its activation only moves focus into the field.
    fn activated(&self, _: &Cx<'_, Self>) -> bool {
        false
    }

    fn flags(&self) -> Flags {
        let mut flags = Flags::empty();
        flags.set(Flags::LEAD, self.active);
        flags
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let level = cx.env.get::<MenuLevel>();
        let rtl = cx.flow.is_rtl();
        let text = mnemonic::marked(cx.resolved.label, &cx.env.folder()).0;
        let mnemonic = if level.keyboard() || cx.modifiers().alt { level.mnemonic_of(cx.id).and_then(|(_, at)| at) } else { None };
        let look = &cx.style.text;
        let run = TextRun::mnemonic(text.as_str(), mnemonic).elide().look(look).color(cx.resolve(&look.color));
        let line = self.label_rect(cx.content_rect, rtl, label_start(&cx.core.ctx), cx.style.metrics.gap);
        {
            let draw = ui.draw();
            let layout = draw.layout(&run, line.width());
            let size = layout.size();
            let x = if rtl { line.max.x - size.x } else { line.min.x };
            draw.galley(pos2(x, line.center().y - size.y / 2.0), &layout);
        }
        if let Some(field) = self.field.take() {
            field.show(ui, FIELD, self.value_rect(cx.content_rect, rtl));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        access.name(Name::Text(mnemonic::marked(cx.resolved.label, &cx.env.folder()).0));
        if let Some((letter, _)) = cx.env.get::<MenuLevel>().mnemonic_of(cx.id) {
            access.access_key(letter);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> MenuFieldRowOutput {
        MenuFieldRowOutput { response: cx.response.clone() }
    }
}

/// The style of the layer a menu's companion bar ([`Menu::companion`]) shows in: the surface comes from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CompanionLayerStyle {
    /// Padding around the bar on top of the container's own, and the layer's least size: none.
    #[style(metrics)]
    pub metrics: Metrics,
}

/// What a companion layer reports.
#[derive(Debug)]
struct CompanionOutput {
    response: Response,
}

impl Outcome for CompanionOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The modeless layer a menu's companion bar shows in, above the menu's panel. It takes no focus on open and has no
/// opener of its own: it is open while the menu's body runs it.
#[derive(crate::contract::Component)]
#[component(container, unregistered)]
struct CompanionLayer {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'static, bool>,
}

impl CompanionLayer {
    fn new(label: Label) -> Self {
        let overlay = Overlay::floating()
            .modeless()
            .body_scroll(false)
            .focus(FocusPolicy::NONE)
            .dismiss(Dismiss::new().outside(Outside::Keep))
            .place(Place::anchored(Anchor::Parent, Side::Above, Align::Start));
        let props = ContainerProps::new().mount(Mount::Layer(overlay)).surface(SurfaceKind::Floating).pad(Pad::Control).sizing(Sizing::Content);
        CompanionLayer { common: Common::new(), props, open: Bind::given(true) }.label(label).id_salt("menu-companion")
    }
}

impl Component for CompanionLayer {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = CompanionLayerStyle;
    type Output = CompanionOutput;

    fn style(_: &StyleCx<'_>, _: CompanionLayerStyleKey) -> CompanionLayerStyle {
        CompanionLayerStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn content_env(&self, _: &Cx<'_, Self>, values: &mut crate::runtime::env::AppValues) {
        values.set(InBar(true));
    }

    fn finish(self, cx: Cx<'_, Self>) -> CompanionOutput {
        CompanionOutput { response: cx.response.clone() }
    }
}

impl Container for CompanionLayer {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}
