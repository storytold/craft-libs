//! [`PageViewRulers`]: read-only rulers along the top and left of a [`PageView`](super::PageView) that count from the
//! page under the pointer, for a document viewer (PdfCraft) that measures pages, not a text column.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{HitLevel, HitPriority, Intent, Metrics, PartKey, PointerButton, PressPhase, Sense};
use craft_text::ui::DocUnit;
use craft_text::ui::ruler::ruler_text;
use craft_ui::canvas::{CanvasWords, RulerTick, Rulers, TickRule, context_click};
use craft_ui::contract::overlay::Anchor;
use craft_ui::contract::{
    Access, Common, Component, Cx, Entry, Focus as _, Input, MeasureCx, Name, NoValue, Outcome, OverlayUi, Overlays as _, PaintUi, PartsCx,
    Pointer as _, Props as _, Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::menu::Menu;
use craft_ui::primitives::{PaintShape, RectSide, RulerFace, TextRun, Tick, TickEdge, TickRank};
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::runtime::focus::{ActivateKeys, KeyUse};
use craft_ui::style::{ComponentStyle, FocusLook, RuleKind, StyleColor, StyleCx, TextLook, TypeRole};
use egui::{CornerRadius, Pos2, Rangef, Rect, Response, Vec2, pos2};

use super::view::PlacedPage;

/// The strips: `STRIP.at(0)` along the top, `STRIP.at(1)` along the left.
const STRIP: PartKey = PartKey::new("strip");
/// The square where the strips meet, which shows the unit and opens the units menu.
const CORNER: PartKey = PartKey::new("corner");

/// Two pages share a spread when their rows overlap by more than this many screen points and they do not overlap
/// side to side by more than it.
const SAME_ROW: f32 = 0.5;

/// The side of the square the style lays the canvas rulers' strips in to read their thickness, points: any side
/// larger than a strip.
const THICKNESS_PROBE: f32 = 1000.0;

/// The type role of the tick labels and the corner's unit, as the canvas rulers'.
const LABEL_ROLE: TypeRole = TypeRole::Caption;

/// A stretch of one ruler that counts from one page edge.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RulerSpan {
    /// The screen range along the ruler the stretch covers; unbounded toward a ruler end with no other stretch.
    pub along: Rangef,
    /// The screen coordinate along the ruler where the stretch counts from (zero).
    pub zero: f32,
    /// Screen points per page point.
    pub scale: f64,
}

impl RulerSpan {
    /// Page points from the zero point to the screen coordinate `at`, negative before it.
    pub fn points_at(&self, at: f32) -> f64 {
        f64::from(at - self.zero) / self.scale
    }

    /// The screen coordinate `points` page points from the zero point.
    pub fn screen_at(&self, points: f64) -> f32 {
        self.zero + (points * self.scale) as f32
    }
}

/// What the rulers count from in a pass: the page, and the stretches of each ruler.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RulerOrigin {
    /// The page the rulers count from (0-based): the page under the pointer, else the current page, else the page at
    /// the middle of the view, else the page that shows most.
    pub page: usize,
    /// The top ruler: one stretch from the page's left edge or, for a page of a spread with
    /// [`spreads`](PageViewRulers::spreads), one stretch per page counting out from the spine, so the gap between the
    /// pages, which is not on paper, has no length.
    pub horizontal: Vec<RulerSpan>,
    /// The left ruler: from the page's top edge.
    pub vertical: RulerSpan,
}

impl RulerOrigin {
    /// Page points along the top ruler at screen x `x`: `None` in a spread's gap.
    pub fn x_points(&self, x: f32) -> Option<f64> {
        self.horizontal.iter().find(|span| span.along.contains(x)).map(|span| span.points_at(x))
    }

    /// Page points along the left ruler at screen y `y`.
    pub fn y_points(&self, y: f32) -> f64 {
        self.vertical.points_at(y)
    }
}

/// Whether `page` can be measured: a finite placement with a positive scale.
fn measurable(page: &PlacedPage) -> bool {
    page.rect.is_finite() && page.rect.is_positive() && page.scale.is_finite() && page.scale > 0.0
}

/// The part of `page` that shows: its band of the page's rectangle, the whole page when the band is not a stretch. With
/// Hide White Space the full rectangles of neighbouring pages overlap in the margins that are hidden, so only the
/// shown part says which page the pointer is on.
fn shown_rect(page: &PlacedPage) -> Rect {
    let (top, bottom) = page.band;
    if top.is_finite() && bottom.is_finite() && bottom > top {
        Rect::from_min_max(pos2(page.rect.min.x, page.rect.min.y + top), pos2(page.rect.max.x, page.rect.min.y + bottom))
    } else {
        page.rect
    }
}

/// The page of `pages` the rulers count from (see [`RulerOrigin::page`]); ties of shown area go to the lower page. The
/// pointer, the middle of the view and the shown area are read from each page's shown part, not its full rectangle.
fn anchor(pages: &[PlacedPage], content: Rect, pointer: Option<Pos2>, current: Option<usize>) -> Option<&PlacedPage> {
    let usable = || pages.iter().filter(|page| measurable(page));
    let pointed = pointer.filter(|at| content.contains(*at)).and_then(|at| usable().find(|page| shown_rect(page).contains(at)));
    pointed
        .or_else(|| current.and_then(|current| usable().find(|page| page.page == current)))
        .or_else(|| usable().find(|page| shown_rect(page).contains(content.center())))
        .or_else(|| {
            let shown = |page: &PlacedPage| {
                let seen = shown_rect(page).intersect(content);
                if seen.is_positive() { seen.area() } else { 0.0 }
            };
            usable().max_by(|a, b| shown(a).total_cmp(&shown(b)).then_with(|| b.page.cmp(&a.page)))
        })
}

/// The page of `others` beside `page` in its row: the nearest one that overlaps its rows and does not overlap it side
/// to side. The page view uses this to place each page's [`partner`](PlacedPage::partner).
pub(super) fn nearest_beside<'p>(page: &PlacedPage, others: impl IntoIterator<Item = &'p PlacedPage>) -> Option<&'p PlacedPage> {
    let rect = page.rect;
    let gap = |other: &PlacedPage| {
        if other.rect.center().x < rect.center().x { rect.left() - other.rect.right() } else { other.rect.left() - rect.right() }
    };
    others
        .into_iter()
        .filter(|other| other.page != page.page && measurable(other))
        .filter(|other| {
            let overlap = rect.bottom().min(other.rect.bottom()) - rect.top().max(other.rect.top());
            let beside = other.rect.right() <= rect.left() + SAME_ROW || other.rect.left() >= rect.right() - SAME_ROW;
            overlap > SAME_ROW && beside
        })
        .min_by(|a, b| gap(a).abs().total_cmp(&gap(b).abs()))
}

/// The other page of `page`'s spread: the partner the page view placed with it, which stays known while that page is
/// off screen, else the nearest page beside it among `pages`.
fn partner<'p>(pages: &'p [PlacedPage], page: &'p PlacedPage) -> Option<&'p PlacedPage> {
    page.partner.as_deref().filter(|other| measurable(other)).or_else(|| nearest_beside(page, pages))
}

/// What the rulers count from over `pages` shown in `content` (the view inside the strips), with the pointer at
/// `pointer` and the app's current page `current`; `spreads` counts a spread out from its spine. `None` when no page
/// can be measured.
pub fn ruler_origin(pages: &[PlacedPage], content: Rect, pointer: Option<Pos2>, current: Option<usize>, spreads: bool) -> Option<RulerOrigin> {
    let page = anchor(pages, content, pointer, current)?;
    let everywhere = Rangef::new(f32::NEG_INFINITY, f32::INFINITY);
    let horizontal = match partner(pages, page).filter(|_| spreads) {
        Some(other) => {
            let (left, right) = if other.rect.center().x < page.rect.center().x { (other, page) } else { (page, other) };
            vec![
                RulerSpan { along: Rangef::new(f32::NEG_INFINITY, left.rect.right()), zero: left.rect.right(), scale: left.scale },
                RulerSpan { along: Rangef::new(right.rect.left(), f32::INFINITY), zero: right.rect.left(), scale: right.scale },
            ]
        }
        None => vec![RulerSpan { along: everywhere, zero: page.rect.left(), scale: page.scale }],
    };
    let vertical = RulerSpan { along: everywhere, zero: page.rect.top(), scale: page.scale };
    Some(RulerOrigin { page: page.page, horizontal, vertical })
}

/// What [`PageViewRulers`] did this pass.
#[non_exhaustive]
pub struct PageViewRulersOutput {
    /// The rulers' response.
    pub response: Response,
    /// A unit picked from the units menu ([`PageViewRulers::units`]): the app keeps it as its measurement unit.
    pub unit_picked: Option<UnitKind>,
    /// A strip or the corner asked for the units menu: a secondary click, a click on the corner, or the Menu key or
    /// Shift+F10 on the focused corner.
    pub context: bool,
    /// What the rulers counted from, `None` when no page could be measured.
    pub origin: Option<RulerOrigin>,
}

impl Outcome for PageViewRulersOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The style of the page view rulers.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PageViewRulersStyle {
    /// The padding and the least size.
    #[style(metrics)]
    #[style(closed = "the rulers are shown over the page view's rect, whatever the padding and the least size say")]
    metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The strips' thickness and the corner's side: the canvas rulers'.
    #[style(closed = "the page view keeps the strips free by the same tokens; a `TokenAdjust` changes both")]
    thickness: f32,
    /// Between a tick and its label, and the least between two labels.
    pub pad: f32,
    /// How far a vertical label's next character sits below the one before: the size of the `Caption` role.
    #[style(closed = "the strips are as thick as the same role needs")]
    pitch: f32,
    /// The face: the prop's, else the component set's.
    pub face: RulerFace,
    /// The strips and the corner.
    pub fill: StyleColor,
    /// The centred face's bar.
    pub well: StyleColor,
    /// The tick numbers and the corner's unit. One that does not fit its strip is left out. The
    /// characters of a vertical number stand the `Caption` role's size apart, whatever the role here.
    #[style(text)]
    pub label: TextLook,
    /// The pointer marker.
    pub marker: StyleColor,
}

/// Where the units menu hangs from.
#[derive(Clone, Copy, Default)]
struct MenuAt(Option<Pos2>);

/// The rulers of a page view, which count from the page under the pointer.
///
/// - Show them over [`PageBody::rect`](super::PageBody::rect) of a [`PageView`](super::PageView) built with
///   [`rulers`](super::PageView::rulers), which leaves the strips free; they are as thick as the canvas's
///   [`Rulers`] and tick and label by the same rule ([`Rulers::ticks`], [`TickRule::of_unit`]).
/// - Zero is the top-left corner of the page under the pointer, else the [`current`](Self::current) page, else the
///   page at the middle of the view, else the page that shows most, in the page's displayed orientation (a turned
///   view's page rects are already turned). With [`spreads`](Self::spreads), a page beside another counts out from
///   their spine: the left page leftward from its right edge, the right page from its left edge, and the gap between
///   them, which is not on paper, has no ticks. The spine stays where it is while one page of a spread is scrolled
///   out of view ([`PlacedPage::partner`]). [`ruler_origin`] gives the same answer to an app that measures on its own
///   (a guide, a readout).
/// - A marker on each strip follows the pointer over the view.
/// - A secondary click on a strip or the corner, a click on the corner, or the Menu key or Shift+F10 on the focused
///   corner opens the units menu when [`units`](Self::units) lists units, the shown unit checked; the pick is reported
///   in [`PageViewRulersOutput::unit_picked`]. The corner shows the unit's symbol.
/// - There is no zero point to drag and no guide drag-out: the canvas's [`Rulers`] have those.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter, overlay)]
#[must_use = "show the rulers with `show_at`"]
pub struct PageViewRulers<'a> {
    #[common]
    common: Common,
    pages: &'a [PlacedPage],
    /// The unit the ticks, the numbers and the corner show.
    #[prop]
    unit: DocUnit,
    /// The app's current page, which the rulers count from while the pointer is off the pages.
    #[prop]
    current: Option<usize>,
    /// Whether a page beside another counts out from the spine of their spread.
    #[prop]
    spreads: bool,
    /// The units the menu offers; without it the rulers open no menu.
    #[prop]
    units: Option<&'a [UnitKind]>,
    /// Whether the rulers take the pointer; `false` paints them only.
    #[prop]
    interactive: bool,
    /// The face; unset, the scope's component set picks it ([`RulerFace::of`]).
    #[style_key]
    #[prop]
    face: Option<RulerFace>,
    picked: Option<UnitKind>,
    context: bool,
    origin: Option<RulerOrigin>,
}

impl<'a> PageViewRulers<'a> {
    /// The rulers named `label` over `pages`, the pages the view placed this pass ([`PageBody::pages`](super::PageBody)).
    pub fn new(label: impl Into<Label>, pages: &'a [PlacedPage]) -> Self {
        PageViewRulers {
            common: Common::new(),
            pages,
            unit: DocUnit::points(),
            current: None,
            spreads: false,
            units: None,
            interactive: true,
            face: None,
            picked: None,
            context: false,
            origin: None,
        }
        .label(label)
        .ltr_axis()
    }

    /// The top strip, the left strip and the corner inside `rect`, `thickness` thick.
    fn strips(rect: Rect, thickness: f32) -> (Rect, Rect, Rect) {
        let top = Rect::from_min_max(pos2(rect.left() + thickness, rect.top()), pos2(rect.right(), rect.top() + thickness));
        let left = Rect::from_min_max(pos2(rect.left(), rect.top() + thickness), pos2(rect.left() + thickness, rect.bottom()));
        (top, left, Rect::from_min_size(rect.min, Vec2::splat(thickness)))
    }

    /// The view inside the strips.
    fn content(rect: Rect, thickness: f32) -> Rect {
        Rect::from_min_max(rect.min + Vec2::splat(thickness), rect.max)
    }

    /// The pointer this pass.
    fn pointer(cx: &Cx<'_, Self>) -> Option<Pos2> {
        craft_ui::runtime::pointer::frame(&cx.core.ctx).pos
    }
}

impl Component for PageViewRulers<'_> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_activate(ActivateKeys::Neither);
    type Style = PageViewRulersStyle;
    type Output = PageViewRulersOutput;

    fn style(cx: &StyleCx<'_>, key: PageViewRulersStyleKey) -> PageViewRulersStyle {
        let tokens = cx.tokens;
        let c = &tokens.color;
        // The canvas rulers' thickness, read off the room they leave inside a rect.
        let probe = Rect::from_min_size(Pos2::ZERO, Vec2::splat(THICKNESS_PROBE));
        PageViewRulersStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            thickness: Rulers::content_rect(cx, probe).min.x - probe.min.x,
            pad: tokens.space.gap.tight,
            pitch: tokens.typography.get(LABEL_ROLE).size,
            face: key.face.unwrap_or(RulerFace::of(cx.set())),
            fill: cx.color(c.surface.chrome),
            well: cx.color(c.surface.sunken),
            label: TextLook::new(LABEL_ROLE, craft_ui::style::Stateful::new(cx.color(c.text.muted))),
            marker: cx.color(c.text.normal),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.thickness)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let (top, left, corner) = Self::strips(rect, cx.style.thickness);
        let handle = HitPriority::new(HitLevel::Handle, 0);
        let menu = self.interactive && self.units.is_some();
        for (index, strip) in [top, left].into_iter().enumerate() {
            let declared =
                cx.part(STRIP.at(index as u64), strip).priority(handle).pointer_only("the rulers only show; the corner opens the units menu");
            if menu {
                declared.sense(Sense::CONTEXT_CLICK);
            }
        }
        let declared = cx.part(CORNER, corner).priority(handle);
        if menu {
            declared.sense(Sense::CLICK | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS).focusable();
        } else {
            declared.pointer_only("the rulers only show");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let content = Self::content(cx.rect, cx.style.thickness);
        self.origin = ruler_origin(self.pages, content, Self::pointer(cx), self.current, self.spreads);
        let popup = cx.popup("menu");
        if !(self.interactive && self.units.is_some()) {
            return;
        }
        let mut opened = None;
        for part in [STRIP.at(0), STRIP.at(1), CORNER.into()] {
            let Some(result) = cx.part_if_declared(part) else { continue };
            let (press, rect) = (result.press, result.rect);
            let clicked = match press.phase {
                PressPhase::Release { start, pos, click: true, .. } if part == CORNER.into() && start.button == PointerButton::Primary => Some(pos),
                _ => None,
            };
            if let Some(at) = context_click(&press).or(clicked) {
                opened = Some(at);
            } else if cx.active_part() == Some(part) && cx.intents().take(Intent::ContextMenu) {
                opened = Some(rect.left_bottom());
            }
        }
        if let Some(at) = opened {
            self.context = true;
            cx.memory::<MenuAt>().0 = Some(at);
            popup.open(cx);
        }
    }

    /// The units menu, the shown unit checked.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let Some(units) = self.units.filter(|_| self.interactive) else { return };
        let popup = cx.popup("menu");
        let numbers = cx.env.units();
        let words = cx.words::<CanvasWords>();
        // A menu row's `&` marks its mnemonic, so the `&` of a unit's name ("Feet & Inches") is doubled to show as written.
        let row_name = |kind: UnitKind| Label::from(numbers.name(kind).as_str().replace('&', "&&"));
        let entries: Vec<Entry<UnitKind>> = units.iter().map(|&kind| Entry::new(kind, row_name(kind)).checked(kind == self.unit.kind)).collect();
        let name = Label::from(words.ruler_menu.as_str().to_owned());
        let at = cx.memory::<MenuAt>().0.unwrap_or(cx.rect.min);
        let layer = craft_ui::menu::layer(false).anchor(Anchor::Point(at));
        if let Some(pick) = ui.show(popup, layer, |ui, _| Menu::inline(name.clone()).pick(ui, &entries)) {
            self.picked = pick.picked;
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        let (top, left, corner) = Self::strips(cx.rect, style.thickness);
        let shape = |rect: Rect| PaintShape::Rect(rect, CornerRadius::ZERO);
        let numbers = cx.env.units();
        let text = ruler_text(self.unit, &numbers);
        let per_doc = text.units.per_doc;
        let rule = TickRule::of_unit(self.unit.kind);
        let face = style.face;
        let color: StyleColor = cx.resolve(&style.label.color);

        let draw = ui.draw();
        draw.fill(&shape(top), style.fill);
        draw.fill(&shape(left), style.fill);
        draw.fill(&shape(corner), style.fill);
        let band = draw.rule_width(RuleKind::Divider);
        let tick_strip = |vertical: bool, strip: Rect| {
            if vertical {
                Rect::from_min_max(strip.min, pos2(strip.right() - band, strip.bottom()))
            } else {
                Rect::from_min_max(strip.min, pos2(strip.right(), strip.bottom() - band))
            }
        };
        let parts = [(false, top, TickEdge::Bottom), (true, left, TickEdge::Right)];
        let painter = ui.content_painter(cx);
        let bars = parts.map(|(vertical, strip, edge)| painter.ruler_bar(tick_strip(vertical, strip), edge, face));
        if face == RulerFace::Centred {
            for bar in &bars {
                draw.fill(&shape(*bar), style.well);
            }
        }

        if let Some(origin) = self.origin.as_ref().filter(|_| per_doc.is_finite() && per_doc > 0.0) {
            for ((vertical, strip, edge), bar) in parts.into_iter().zip(bars) {
                let spans: &[RulerSpan] = if vertical { std::slice::from_ref(&origin.vertical) } else { &origin.horizontal };
                let (lo, hi) = if vertical { (strip.top(), strip.bottom()) } else { (strip.left(), strip.right()) };
                // The ticks of every stretch, each with its screen coordinate, kept inside its stretch and the strip.
                let mut ticks: Vec<(RulerTick, f32)> = Vec::new();
                for span in spans {
                    let (from, to) = (span.along.min.max(lo), span.along.max.min(hi));
                    if from.partial_cmp(&to) != Some(std::cmp::Ordering::Less) {
                        continue;
                    }
                    let values = (span.points_at(from) * per_doc, span.points_at(to) * per_doc);
                    let found = Rulers::ticks(&text.units, rule, span.scale, values.0.min(values.1)..=values.0.max(values.1));
                    ticks.extend(
                        found.into_iter().map(|tick| (tick, span.screen_at(tick.value / per_doc))).filter(|(_, at)| (from..=to).contains(at)),
                    );
                }
                // A spread has two origins. Near the spine their major ticks may be much
                // closer than the normal label spacing on either page.
                let spread = !vertical && spans.len() > 1;
                if spread {
                    ticks.sort_by(|a, b| a.1.total_cmp(&b.1));
                }
                let origin_at = if vertical { bar.top() } else { bar.left() };
                let marks: Vec<Tick> = ticks.iter().map(|(tick, at)| Tick::new(*at - origin_at, tick.rank)).collect();
                let majors: Vec<f32> = ticks.iter().filter(|(tick, _)| tick.rank == TickRank::Major).map(|(_, at)| *at).collect();
                let room = majors.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(f32::INFINITY, f32::min);
                let fits = |label: Rect| (if vertical { label.height() } else { label.width() }) + style.pad < room;
                let shows = |label: Rect| label.intersects(strip) && strip.contains_rect(label);
                let mut galleys = Vec::new();
                let mut previous_right = f32::NEG_INFINITY;
                for (tick, at) in ticks.iter().filter(|(tick, _)| tick.rank == TickRank::Major) {
                    let label = text.tick_label(&numbers, tick.value, tick.step);
                    if vertical {
                        // One character per line, centred in the strip, as the canvas rulers write them.
                        let layouts: Vec<_> = label
                            .chars()
                            .map(|ch| draw.layout(&TextRun::new(ch.to_string()).look(&style.label).color(color), f32::INFINITY))
                            .collect();
                        let mut y = match face {
                            RulerFace::Edge => at + style.pad,
                            RulerFace::Centred => at - style.pitch * layouts.len() as f32 / 2.0,
                        };
                        let middle = match face {
                            RulerFace::Edge => strip.center().x,
                            RulerFace::Centred => bar.center().x,
                        };
                        let placed: Vec<_> = layouts
                            .into_iter()
                            .map(|layout| {
                                let at = pos2(middle - layout.size().x / 2.0, y);
                                y += style.pitch;
                                (at, layout)
                            })
                            .collect();
                        let column = placed.iter().fold(Rect::NOTHING, |all, (at, layout)| all.union(Rect::from_min_size(*at, layout.size())));
                        if fits(column) && shows(column) {
                            galleys.extend(placed);
                        }
                    } else {
                        let layout = draw.layout(&TextRun::new(label).look(&style.label).color(color), f32::INFINITY);
                        let boxed = match face {
                            RulerFace::Edge => Rect::from_min_size(pos2(at + style.pad, strip.top() + style.pad), layout.size()),
                            RulerFace::Centred => RulerFace::centred_number(bar, edge, *at, layout.size()),
                        };
                        let fits_here = if spread { boxed.left() >= previous_right + style.pad } else { fits(boxed) };
                        if fits_here && shows(boxed) {
                            previous_right = boxed.right();
                            galleys.push((boxed.min, layout));
                        }
                    }
                }
                let boxes: Vec<Rect> = galleys.iter().map(|(at, layout)| Rect::from_min_size(*at, layout.size())).collect();
                let marks = face.beside_numbers(edge, origin_at, marks, &boxes, style.pad);
                painter.ticks(bar, edge, face, &marks);
                for (at, layout) in &galleys {
                    draw.galley(*at, layout);
                }
            }
        }

        // The corner names the unit the rulers count.
        let symbol = draw.layout(&TextRun::new(text.unit_name(&numbers)).look(&style.label).color(color), f32::INFINITY);
        // The corner is made for the caption role, whose line may be as high as the strips are thick.
        let caption = draw.layout(&TextRun::new("x").role(LABEL_ROLE), f32::INFINITY).size().y;
        let fits = symbol.size().y <= style.thickness.max(caption);
        if symbol.size().x <= corner.width() && fits {
            draw.galley(corner.center() - symbol.size() / 2.0, &symbol);
        }

        let content = Self::content(cx.rect, style.thickness);
        if let Some(at) = Self::pointer(cx).filter(|at| content.contains(*at)) {
            for marker in [[pos2(at.x, top.top()), pos2(at.x, top.bottom())], [pos2(left.left(), at.y), pos2(left.right(), at.y)]] {
                draw.stroke(&PaintShape::Path(marker.to_vec()), craft_ui::primitives::StrokeWidth::Thin, style.marker);
            }
        }
        draw.edge_rule(RuleKind::Divider, top, RectSide::Bottom);
        draw.edge_rule(RuleKind::Divider, left, RectSide::Right);
        draw.edge_rule(RuleKind::Divider, corner, RectSide::Right);
        draw.edge_rule(RuleKind::Divider, corner, RectSide::Bottom);
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<CanvasWords>();
        let names = [
            (STRIP.at(0), Role::GROUP, &words.ruler_horizontal),
            (STRIP.at(1), Role::GROUP, &words.ruler_vertical),
            (CORNER.into(), if self.units.is_some() && self.interactive { Role::BUTTON } else { Role::GROUP }, &words.ruler_menu),
        ];
        for (part, role, name) in names {
            access.node(part, role).name = Name::Text(name.as_str().to_owned());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> PageViewRulersOutput {
        PageViewRulersOutput { response: cx.response.clone(), unit_picked: self.picked, context: self.context, origin: self.origin }
    }
}
