//! `BreadcrumbBar`: a path as clickable segments, the current one last. A leaf whose crumbs are parts with plain-text
//! faces in one part roving group. The leading crumbs that do not fit stand behind an ellipsis part that opens a menu
//! of them. A bar with level menus (`BreadcrumbBar::with_menus`) shows its crumbs as labels and makes the chevron
//! after each crumb with a menu, and one after the last, a button that opens that level's menu.

use super::words::BarWords;
use crate::contract::{
    Access, Common, Component, Cx, Entry, MeasureCx, Name, Outcome, OverlayUi, Overlays as _, PaintUi, PartsCx, Props as _, Role, Styled as _,
    WordSetCx as _,
};
use crate::display::{Shade, Text};
use crate::menu::Menu;
use crate::primitives::{IconSpec, TextRun, Wrap};
use crate::runtime::env::Label;
use crate::runtime::focus::{ActivateKeys, KeyUse};
use crate::style::{ComponentStyle, FocusLook, IconLook, Stateful, StyleCx, TextLook, TypeRole, grown};
use craft_behavior::fit::{FitItem, FitKeep, fit_items};
use craft_behavior::{Axis, CursorIcon, Flow, IconId, Metrics, NavShape, PartKey, PartRef, Proposal, Roving, Sense, Value};
use craft_theme::States;
use egui::{Rect, Response, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

const HIDDEN: PartKey = PartKey::new("hidden");
const CRUMB: PartKey = PartKey::new("crumb");
/// The button in the joint after a crumb that opens its level's menu.
const LEVEL: PartKey = PartKey::new("level");

/// What separates crumbs in the whole path a tooltip shows.
const PATH_JOINT: &str = " \u{203a} ";

/// The separator a plain path (`BreadcrumbLook::Plain`) draws between crumbs.
const SLASH: &str = "/";

/// How the current crumb of a `BreadcrumbBar` stands out from its ancestors app-wide. An app sets it once at its root
/// (`RootEnv::values`); the default is `Strong`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum BreadcrumbLook {
    /// The current crumb in strong text.
    #[default]
    Strong,
    /// A plain path: the current crumb in the ancestors' plain text, its place at the end and its lack of a link
    /// marking it, the crumbs joined by a muted `/` in place of the chevron, and no crumb cut short while the whole
    /// path fits. FilmCraft's.
    Plain,
}

/// The style of a breadcrumb bar.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct BreadcrumbBarStyle {
    /// The padding around the path, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The chevron between crumbs; a slash takes its ink.
    #[style(icon)]
    pub separator: IconLook,
    /// On each side of a separator and of the ellipsis: a separator with its gaps is the room between neighbouring
    /// crumbs.
    pub gap: f32,
    /// The width of the ellipsis part beyond its glyph.
    pub ellipsis_pad: f32,
    /// The most room an ancestor crumb asks for; a longer name elides.
    pub crumb_cap: f32,
    /// The crumbs before the current one.
    #[style(text)]
    pub crumb: TextLook,
    /// The current crumb.
    #[style(text)]
    pub current: TextLook,
    /// Whether the crumbs are joined by a slash in the separator's colour instead of the chevron.
    pub slash: bool,
}

/// What a breadcrumb bar reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct BreadcrumbOutput<K> {
    /// The bar's response.
    pub response: Response,
    /// The crumb opened this pass, or the entry a level menu picked. A crumb picked from the ellipsis menu of the
    /// hidden crumbs reports its value with or without level menus. The last crumb, where the user is, never reports.
    pub picked: Option<K>,
}

impl<K> Outcome for BreadcrumbOutput<K> {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Where the parts of one pass sit.
#[derive(Default)]
struct Laid {
    /// How many leading crumbs stand behind the ellipsis.
    hidden: usize,
    ellipsis: Option<Rect>,
    /// The shown crumbs' cells, whether each is cut short, in order.
    cells: Vec<(Rect, bool)>,
    separators: Vec<Rect>,
    /// The level buttons: the level each opens and its cell, a whole joint around its chevron, in order.
    levels: Vec<(usize, Rect)>,
}

/// A path of crumbs, the root first. Each crumb but the last is a link that reports its value in the output; with
/// level menus, the crumbs are labels and the chevrons after them open the menus.
#[derive(crate::contract::Component)]
#[component(overlay, probe(BreadcrumbBar<'static, u8>))]
pub struct BreadcrumbBar<'a, K: Value + 'static> {
    #[common]
    common: Common,
    crumbs: &'a [Entry<K>],
    /// The level menus, one per crumb; empty for a bar of links.
    menus: &'a [Vec<Entry<K>>],
    picked: Option<K>,
    laid: Laid,
    whole: Label,
}

impl<'a, K: Value + 'static> BreadcrumbBar<'a, K> {
    /// A bar named `label` over `crumbs`, the root first.
    pub fn new(label: impl Into<Label>, crumbs: &'a [Entry<K>]) -> Self {
        BreadcrumbBar::with_menus(label, crumbs, &[])
    }

    /// A bar named `label` over `crumbs` with a level menu button in each separator slot and after the last crumb:
    /// `menus[i]` holds the entries of level `i`, and a pick reports in `BreadcrumbOutput::picked`.
    pub fn with_menus(label: impl Into<Label>, crumbs: &'a [Entry<K>], menus: &'a [Vec<Entry<K>>]) -> Self {
        debug_assert!(crumbs.iter().all(|crumb| !crumb.is_separator()), "a `BreadcrumbBar` has no separators");
        BreadcrumbBar { common: Common::new(), crumbs, menus, picked: None, laid: Laid::default(), whole: Label::Empty }.label(label)
    }

    fn part(at: usize) -> PartRef {
        CRUMB.at(at as u64)
    }

    fn level_part(at: usize) -> PartRef {
        LEVEL.at(at as u64)
    }

    fn is_last(&self, at: usize) -> bool {
        at + 1 == self.crumbs.len()
    }

    /// Whether the bar has level menus: its crumbs are then labels, and only the level buttons act.
    fn with_levels(&self) -> bool {
        !self.menus.is_empty()
    }

    /// The menu of the level after crumb `at`, when it has entries: the chevron after the crumb, or after the last
    /// crumb the trailing one, opens it.
    fn level(&self, at: usize) -> Option<&'a [Entry<K>]> {
        let menus = self.menus;
        menus.get(at).map(Vec::as_slice).filter(|entries| !entries.is_empty())
    }

    /// The name of level `at`'s button, its tooltip and its menu, after the crumb's text `crumb`, so that no two
    /// levels of a bar are named alike. The last crumb's level lies inside it.
    fn level_name(&self, at: usize, words: &BarWords, crumb: &str) -> String {
        let word = if self.is_last(at) { &words.breadcrumb_inside } else { &words.breadcrumb_level };
        word.fill(&[("crumb", crumb)])
    }

    /// Whether a trailing joint follows the last crumb: its level has a menu.
    fn trails(&self) -> bool {
        self.crumbs.len().checked_sub(1).is_some_and(|last| self.level(last).is_some())
    }

    /// The look crumb `at` shows in.
    fn crumb_look<'s>(&self, at: usize, style: &'s BreadcrumbBarStyle) -> &'s TextLook {
        if self.is_last(at) { &style.current } else { &style.crumb }
    }

    /// Crumb `at` reading `label`, on one line and cut in the middle.
    fn crumb_run<'t>(&self, at: usize, label: &'t Label, style: &BreadcrumbBarStyle) -> TextRun<'t> {
        TextRun::new(label.as_str()).look(self.crumb_look(at, style)).wrap(Wrap::ElideMiddle)
    }

    /// The width of one separator: the chevron's side, or the slash's text width.
    fn separator_width(style: &BreadcrumbBarStyle, slash: impl FnOnce() -> f32) -> f32 {
        if style.slash { slash() } else { style.separator.side }
    }

    /// The size crumb `at` shows whole, or its readable least where the bar is measured at its least.
    fn natural(&self, at: usize, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let label = cx.env.resolve(self.crumbs[at].label());
        let run = self.crumb_run(at, &label, cx.style);
        if cx.proposal == Proposal::Min { cx.least(&run).size() } else { cx.layout_at(&run, f32::INFINITY).size() }
    }

    /// The width crumb `at` asks for: its natural width, an ancestor's capped so a long name elides.
    fn wanted(&self, at: usize, natural: f32, cap: f32) -> f32 {
        if self.is_last(at) { natural } else { natural.min(cap) }
    }
}

/// Widths for crumbs that want `natural` points each in `room` points: the shortest keep what they want and the rest
/// share what is left equally, each cut share on a whole point. A crumb that fits keeps its whole width, fraction
/// included, so it paints uncut.
fn fair_widths(natural: &[f32], room: f32) -> Vec<f32> {
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by(|&a, &b| natural[a].total_cmp(&natural[b]));
    let mut widths = vec![0.0; natural.len()];
    let mut left = room;
    for (taken, &at) in order.iter().enumerate() {
        let share = left / (natural.len() - taken) as f32;
        widths[at] = if natural[at] <= share { natural[at] } else { share.floor() };
        left -= widths[at];
    }
    widths
}

/// The segments of a file path as crumbs, each valued by the path that opens it, spelled as in `path`: its own
/// separators (`/` or `\`), a leading `/` or a UNC `\\server\share` kept in the values, empty parts skipped. A bare
/// drive (`C:`) as the first crumb gets its separator back in its value, since on its own it means the current folder
/// on that drive.
pub fn path_crumbs(path: &str) -> Vec<Entry<String>> {
    let mut out: Vec<Entry<String>> = Vec::new();
    let mut start = 0;
    for (at, c) in path.char_indices().chain(std::iter::once((path.len(), '/'))) {
        if c != '/' && c != '\\' {
            continue;
        }
        if let Some(part) = path.get(start..at).filter(|part| !part.is_empty()) {
            let mut key = path.get(..at).unwrap_or(path).to_owned();
            if out.is_empty() && part.ends_with(':') && key == part {
                key.push(if path.contains('\\') { '\\' } else { '/' });
            }
            out.push(Entry::new(key, part.to_owned()));
        }
        start = at + c.len_utf8();
    }
    out
}

impl<K: Value + 'static> Component for BreadcrumbBar<'_, K> {
    const ROLE: Role = Role::NAVIGATION;
    const KEYS: KeyUse = KeyUse::of(crate::contract::Input::Pointer).with_activate(ActivateKeys::Both);
    type Style = BreadcrumbBarStyle;
    type Output = BreadcrumbOutput<K>;

    fn style(cx: &StyleCx<'_>, _: BreadcrumbBarStyleKey<K>) -> BreadcrumbBarStyle {
        let icon = cx.tokens.size.icon.sm;
        let gap = cx.tokens.space.gap.tight;
        let muted = cx.color(cx.tokens.color.text.muted);
        let normal = cx.color(cx.tokens.color.text.normal);
        let ink = Stateful::new(normal).off(States::new(normal, normal, normal, cx.color(cx.tokens.color.text.disabled)));
        BreadcrumbBarStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            separator: IconLook::new(icon, Stateful::new(muted)),
            gap,
            ellipsis_pad: 2.0 * gap,
            // A plain path shows each crumb whole while the path fits; only a path too long for its room elides.
            crumb_cap: if cx.env::<BreadcrumbLook>() == BreadcrumbLook::Plain { f32::INFINITY } else { cx.control().field },
            crumb: TextLook::new(TypeRole::Body, ink.clone()),
            current: match cx.env::<BreadcrumbLook>() {
                BreadcrumbLook::Plain => TextLook::new(TypeRole::Body, ink),
                BreadcrumbLook::Strong => TextLook::new(TypeRole::BodyStrong, ink),
            },
            slash: cx.env::<BreadcrumbLook>() == BreadcrumbLook::Plain,
        }
    }

    /// The width of the whole path with every crumb and separator, and the trailing level button when the last crumb's
    /// level has a menu, at most the room the parent offers: a path that does not fit overflows behind the ellipsis
    /// instead of widening the bar past its room.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let faces: Vec<Vec2> = (0..self.crumbs.len()).map(|at| self.natural(at, cx)).collect();
        let crumbs: f32 = faces.iter().map(|face| face.x).sum();
        let height = faces.iter().map(|face| face.y).fold(cx.face(Text::new("x")).y, f32::max);
        let joint = Self::separator_width(cx.style, || cx.face(Text::new(SLASH)).x) + 2.0 * cx.style.gap;
        let joints = (self.crumbs.len().saturating_sub(1) + usize::from(self.trails())) as f32 * joint;
        let height = if cx.style.slash { height } else { height.max(grown(cx.style.separator.side, cx.tokens.size.icon.sm)) };
        let whole = crumbs + joints;
        Vec2::new(cx.room.map_or(whole, |room| whole.min(room)), height)
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn sense(&self) -> Sense {
        Sense::HOVER
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let rect = cx.content_rect;
        let gap = cx.style.gap;
        let chevron_side = Self::separator_width(cx.style, || cx.face(Text::new(SLASH)).x);
        let joint = chevron_side + 2.0 * gap;
        let total = self.crumbs.len();
        let labels: Vec<String> = self.crumbs.iter().map(|crumb| cx.env.resolve(crumb.label()).as_str().to_owned()).collect();
        self.whole = Label::from(labels.join(PATH_JOINT));
        let ellipsis_width = cx.face(Text::new("\u{2026}")).x + cx.style.ellipsis_pad;
        let full: Vec<f32> = (0..total).map(|at| self.natural(at, cx).x).collect();
        let wanted: Vec<f32> = (0..total).map(|at| self.wanted(at, full[at], cx.style.crumb_cap)).collect();
        // The fit runs from the current crumb back, so the root end overflows first.
        let backwards: Vec<FitItem> =
            (0..total).rev().map(|at| FitItem::new(wanted[at], 0, if self.is_last(at) { FitKeep::Pinned } else { FitKeep::Free })).collect();
        // The trailing level button keeps its joint whatever the fit hides.
        let trailing = if self.trails() { joint } else { 0.0 };
        let hidden = fit_items(&backwards, (rect.width() - trailing).max(0.0), joint, joint, ellipsis_width).overflow.len();
        let shown = total - hidden;
        let mut laid = Laid { hidden, ..Laid::default() };
        let mut flow = Flow::new(rect, cx.flow.is_rtl());
        if hidden > 0 {
            let (cell, rest) = flow.take_start(ellipsis_width);
            laid.ellipsis = Some(cell);
            let (_, rest) = rest.take_start(gap);
            let (chevron, rest) = rest.take_start(chevron_side);
            // The chevron after the ellipsis is the joint of the last hidden crumb: its level menu hides with it.
            laid.separators.push(chevron);
            flow = rest.take_start(gap).1;
        }
        let room = (flow.rect().width() - shown.saturating_sub(1) as f32 * joint - trailing).max(0.0);
        let widths = fair_widths(&wanted[hidden..], room);
        for (at, width) in (hidden..total).zip(widths) {
            let (cell, rest) = flow.take_start(width);
            laid.cells.push((cell, width < full[at]));
            flow = rest;
            if !self.is_last(at) || self.trails() {
                let (_, rest) = flow.take_start(gap);
                let (chevron, rest) = rest.take_start(chevron_side);
                laid.separators.push(chevron);
                if self.level(at).is_some() {
                    laid.levels.push((at, chevron.expand2(Vec2::new(gap, 0.0))));
                }
                flow = rest.take_start(gap).1;
            }
        }
        if let Some(cell) = laid.ellipsis {
            cx.part(HIDDEN, cell).sense(Sense::CLICK | Sense::FOCUS).focusable().state_layer().tooltip(self.whole.clone()).toggles("hidden");
        }
        let levels = self.with_levels();
        for (at, (cell, cut)) in (hidden..total).zip(laid.cells.iter().copied()) {
            let part = cx.part(Self::part(at), cell);
            if self.is_last(at) || levels {
                // A crumb of a bar with level menus is a label: the level buttons beside it browse.
                let tip = match (cut, self.is_last(at)) {
                    (true, _) => Some(self.crumbs[at].label().clone()),
                    (false, false) => Some(self.whole.clone()),
                    (false, true) => None,
                };
                let part = part.sense(Sense::HOVER);
                if let Some(tip) = tip {
                    part.tooltip(tip);
                }
            } else {
                let tip = if cut { self.crumbs[at].label().clone() } else { self.whole.clone() };
                part.sense(Sense::CLICK | Sense::FOCUS).focusable().state_layer().cursor(CursorIcon::PointingHand).tooltip(tip);
            }
        }
        for &(at, cell) in &laid.levels {
            let name = self.level_name(at, &cx.words::<BarWords>(), &labels[at]);
            cx.part(Self::level_part(at), cell)
                .sense(Sense::CLICK | Sense::FOCUS)
                .focusable()
                .state_layer()
                .tooltip(Label::from(name))
                .toggles_at("level", at);
        }
        self.laid = laid;
        cx.roving(Roving::new(NavShape::Flat));
    }

    /// An ancestor crumb of a bar of links reports its value; the crumbs a bar with level menus shows report nothing.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.with_levels() {
            return;
        }
        for at in self.laid.hidden..self.crumbs.len().saturating_sub(1) {
            if cx.part_activated(Self::part(at)).is_some() {
                self.picked = self.crumbs[at].value().cloned();
            }
        }
    }

    /// The menu of the hidden crumbs, the root first: one row per crumb. And each shown level button's menu, its
    /// entries as given, so a checked entry shows checked.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        if self.laid.ellipsis.is_some() {
            let popup = cx.popup("hidden");
            let hidden = &self.crumbs[..self.laid.hidden];
            let name = cx.words::<BarWords>().breadcrumb_hidden.clone();
            let picked = ui.show(popup, crate::menu::layer(false), |ui, _| Menu::inline(name.clone()).pick(ui, hidden).picked).flatten();
            if picked.is_some() {
                self.picked = picked;
            }
        }
        let levels: Vec<usize> = self.laid.levels.iter().map(|(at, _)| *at).collect();
        for at in levels {
            let Some(entries) = self.level(at) else { continue };
            let popup = cx.popup("level").at(at);
            let crumb = cx.env.resolve(self.crumbs[at].label());
            let name = Label::from(self.level_name(at, &cx.words::<BarWords>(), crumb.as_str()));
            let picked = ui.show(popup, crate::menu::layer(false), |ui, _| Menu::inline(name.clone()).pick(ui, entries).picked).flatten();
            if picked.is_some() {
                self.picked = picked;
            }
        }
    }

    /// The crumbs of a bar of links are links, the current one a label; with level menus every crumb is a label and
    /// the level buttons are buttons.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        for (at, crumb) in self.crumbs.iter().enumerate().skip(self.laid.hidden) {
            let current = self.is_last(at);
            let node = access.node(Self::part(at), if current || self.with_levels() { Role::LABEL } else { Role::LINK });
            node.name = Name::Text(cx.env.resolve(crumb.label()).as_str().to_owned());
            if current {
                node.current(true);
            }
        }
        if self.laid.ellipsis.is_some() {
            access.node(HIDDEN, Role::BUTTON).name = Name::Text(cx.words::<BarWords>().breadcrumb_hidden.as_str().to_owned());
        }
        for &(at, _) in &self.laid.levels {
            let crumb = cx.env.resolve(self.crumbs[at].label());
            let name = self.level_name(at, &cx.words::<BarWords>(), crumb.as_str());
            access.node(Self::level_part(at), Role::BUTTON).name = Name::Text(name);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.laid.ellipsis.is_some() {
            ui.face(HIDDEN, Text::new("\u{2026}").shade(Shade::Muted));
        }
        for (at, (cell, _)) in (self.laid.hidden..self.crumbs.len()).zip(&self.laid.cells) {
            let label = cx.env.resolve(self.crumbs[at].label());
            let color = cx.resolve(&self.crumb_look(at, cx.style).color);
            ui.draw_part(Self::part(at)).text(*cell, &self.crumb_run(at, &label, cx.style).color(color));
        }
        let side = cx.style.separator.side;
        let color = cx.resolve(&cx.style.separator.color);
        for slot in &self.laid.separators {
            if cx.style.slash {
                ui.draw().text(*slot, &TextRun::new(SLASH).color(color));
            } else {
                let glyph = Rect::from_center_size(slot.center(), Vec2::splat(side));
                ui.draw().icon(glyph, &IconSpec::svg(IconId::new("chevron_right")).color(color));
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> BreadcrumbOutput<K> {
        BreadcrumbOutput { response: cx.response.clone(), picked: self.picked }
    }
}
