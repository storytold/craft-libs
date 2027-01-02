//! The marquee of a collection (17.4, 8.7): a drag from empty space between rows sweeps a rectangle, and the items
//! it touches become the selection the drag started from, changed the way the held modifiers say.

use super::ItemsHooks;
use crate::contract::collection::{CollectionEvent, CollectionProps, SelectMode};
use crate::contract::{Collection, Cx};
use crate::runtime::env::Env;
use craft_behavior::{ItemLayout, MarqueeSelect, PointerButton, PressPhase, ScrollPos, SelectionChange};
use egui::{Pos2, Rect, Ui, Vec2};

/// A marquee in progress. Its corners are in the layout's logical content coordinates, so a scroll during the drag
/// moves the rectangle with the rows.
#[derive(Clone)]
pub(super) struct MarqueeDrag<K> {
    select: MarqueeSelect<K>,
    origin: Pos2,
    /// The selection last reported, so a pass that sweeps the same items reports nothing.
    last: Vec<K>,
    live: bool,
}

/// `at`, logical and relative to the rows' rect, in content coordinates at `offset`.
fn content_point(at: Pos2, offset: ScrollPos) -> Pos2 {
    at + Vec2::new(offset.x as f32, offset.y as f32)
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Step 9: starts a marquee on a primary press on empty space of a collection with `marquee` and a multiple
    /// selection, follows the drag, selects through `MarqueeSelect` over the items it sweeps and scrolls at the edges.
    /// It ends with the release, and a cancel restores the selection the press found; either end is reported.
    pub(super) fn marquee_step(
        &mut self,
        comp: &C,
        cx: &mut Cx<'_, C>,
        layout: &C::ItemLayout,
        (rect, offset, rtl): (Rect, ScrollPos, bool),
        props: &CollectionProps,
    ) {
        let xf = self.xf;
        let layer = |point: Pos2| xf.map_or(point, |map| map.to_layer(point));
        match cx.core.press.phase {
            PressPhase::Down { start, .. }
                if props.marquee && start.button == PointerButton::Primary && Self::select_mode(comp) == SelectMode::Multi =>
            {
                let origin = layer(start.origin);
                // The press lands on the rows the user saw: the offset of the last pass.
                let seen = ScrollPos { x: self.offset_x_at_read, y: self.offset_at_read };
                let local = Self::logical(layout, rect, rtl, origin);
                if rect.contains(origin) && layout.hit(local, seen).is_none() {
                    let selected: Vec<C::Key> = self.selected_keys(&self.selection_at_read);
                    let mods = crate::runtime::pointer::frame_raw(&cx.core.ctx).mods;
                    let origin = content_point(local, seen);
                    let select = MarqueeSelect::begin(origin, mods, selected.clone());
                    self.drags.marquee = Some(MarqueeDrag { select, origin, last: selected, live: false });
                }
            }
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                if let Some(mut marquee) = self.drags.marquee.take() {
                    // A host can answer a pick mid-drag. Sweep from the picks it accepted, even
                    // if the pointer is still over the same tiles. A host keeping its current
                    // item selected automatically is not a new set of picks.
                    if props.picks_beside_current {
                        let selected = self.selected_keys(&self.selection_at_read);
                        let current = props.current.as_ref().and_then(|keys| keys.downcast_ref::<Vec<C::Key>>());
                        let picks = |keys: &[C::Key]| {
                            keys.iter().filter(|k| !current.is_some_and(|shown| shown.contains(k))).cloned().collect::<std::collections::HashSet<_>>()
                        };
                        if selected != marquee.last && picks(&selected) != picks(&marquee.last) {
                            marquee.select = MarqueeSelect::begin_as(marquee.origin, marquee.select.mode(), selected.clone());
                            marquee.last = selected;
                        }
                    }
                    marquee.live = true;
                    let at = Self::logical(layout, rect, rtl, layer(pos));
                    self.edge_scroll(cx, layout, rect.height(), at.y);
                    let now = ScrollPos { x: offset.x, y: self.offset };
                    marquee.select.update(content_point(at, now));
                    self.sweep_marquee(layout, &mut marquee);
                    self.drags.marquee = Some(marquee);
                }
            }
            PressPhase::Release { .. } => {
                if self.drags.marquee.take().is_some_and(|marquee| marquee.live) {
                    self.events.push(CollectionEvent::MarqueeEnded { cancelled: false });
                }
            }
            PressPhase::Cancel { .. } => {
                if let Some(marquee) = self.drags.marquee.take()
                    && marquee.live
                {
                    self.report_selection(marquee.select.cancel());
                    self.events.push(CollectionEvent::MarqueeEnded { cancelled: true });
                }
            }
            _ => {}
        }
    }

    fn report_selection(&mut self, keys: Vec<C::Key>) {
        self.change(if keys.is_empty() { SelectionChange::Clear } else { SelectionChange::Set(keys) });
    }

    /// Reports the selection the marquee makes of the items in its rectangle, when it differs from the last report.
    fn sweep_marquee(&mut self, layout: &C::ItemLayout, marquee: &mut MarqueeDrag<C::Key>) {
        let swept = marquee.select.rect();
        let mut touched = Vec::new();
        layout.visible(ScrollPos { x: f64::from(swept.min.x), y: f64::from(swept.min.y) }, swept.size(), &mut touched);
        let items = touched
            .into_iter()
            .filter(|&at| self.source.enabled(at) && !self.source.is_section(at))
            .map(|at| (self.source.key(at), layout.rect(at, ScrollPos::default())));
        let keys = marquee.select.selection(items);
        if keys != marquee.last {
            marquee.last = keys.clone();
            self.report_selection(keys);
        }
    }

    /// Paints the marquee rectangle over the rows with the overlay marquee look.
    pub(super) fn paint_marquee(&self, ui: &Ui, env: &Env, layout: &C::ItemLayout, (rect, offset, rtl): (Rect, ScrollPos, bool)) {
        let Some(marquee) = self.drags.marquee.as_ref().filter(|marquee| marquee.live) else { return };
        let swept = marquee.select.rect().translate(-Vec2::new(offset.x as f32, offset.y as f32));
        let shown = self.to_screen(layout, rect, swept, rtl);
        let corners = [shown.left_top(), shown.right_top(), shown.right_bottom(), shown.left_bottom()].map(|corner| self.on_screen(corner));
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        painter.extend(crate::primitives::marching_ants(&env.tokens, &corners, true, 0.0, painter.clip_rect(), painter.pixels_per_point()));
    }
}
