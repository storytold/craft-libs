//! Opt-in replay of a passive fixed-size row. Run the normal item closure first so the host can
//! withdraw its generation token on any change to the leaf, even when its placement is unchanged.

use crate::runtime::{access::SetPosition, keys, replay};
use egui::{Context, Event, Id, LayerId, RecordShift, Rect};
use std::sync::Arc;

/// A per-context limit. A pass which no longer shows the leaf releases its recording.
const MAX_ROWS: usize = 4096;

#[derive(Default)]
struct Rows(egui::IdMap<Row>);

struct Row {
    generation: Arc<()>,
    place: Place,
    used: bool,
    record: Arc<replay::Record>,
}

impl egui::cache::CacheTrait for Rows {
    fn update(&mut self) {
        self.0.retain(|_, row| std::mem::take(&mut row.used));
    }

    fn len(&self) -> usize {
        self.0.len()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Place {
    pub layer: LayerId,
    pub rect: Rect,
    pub clip: Rect,
    pub view: Rect,
    pub position: SetPosition,
    pub read_only: bool,
    pub accessible: bool,
}

/// The input router can have taken the event before we get here. In particular, a port can be
/// invoked through its accessibility node without the pointer ever entering the row.
pub(super) fn idle(ctx: &Context) -> bool {
    !ctx.input(|input| input.pointer.any_down() || input.events.iter().any(|event| matches!(event, Event::Touch { .. })))
        && !keys::pass_events(ctx).iter().any(|(_, event)| matches!(event, Event::Key { .. } | Event::PointerButton { .. }))
}

/// Only a recorded run opens a journal, which must close after the row UI is dropped.
pub(super) enum Pass {
    Live,
    Replayed,
    Recording(Place, Arc<()>),
}

impl Place {
    pub(super) fn begin(self, ctx: &Context, id: Id, generation: Arc<()>, routed: &[Id]) -> Pass {
        let record = ctx.memory_mut(|memory| {
            let rows = memory.caches.cache::<Rows>();
            let cached = rows.0.get_mut(&id)?;
            if !Arc::ptr_eq(&cached.generation, &generation) || cached.place != self {
                return None;
            }
            let record = &cached.record;
            if routed.iter().any(|owner| *owner == id || record.widgets.contains(owner) || record.facts.node_owners.contains(owner)) {
                return None;
            }
            cached.used = true;
            Some(cached.record.clone())
        });
        if let Some(record) = record {
            replay::replay(ctx, &record, &RecordShift::none(Rect::EVERYTHING));
            Pass::Replayed
        } else {
            replay::open(ctx);
            Pass::Recording(self, generation)
        }
    }
}

impl Pass {
    pub(super) fn finish(self, ctx: &Context, id: Id) {
        let Self::Recording(place, generation) = self else { return };
        let record = replay::close(ctx, place.layer);
        let facts = &record.facts;
        if facts.blocked || facts.discards || facts.unsettled || facts.wake.is_some() || !record.movable() || record.needs_cross_layer_run() {
            return;
        }
        let row = Row { generation, place, used: true, record: Arc::new(record) };
        let old = ctx.memory_mut(|memory| {
            let rows = &mut memory.caches.cache::<Rows>().0;
            if rows.len() < MAX_ROWS || rows.contains_key(&id) { rows.insert(id, row) } else { None }
        });
        drop(old);
    }
}
