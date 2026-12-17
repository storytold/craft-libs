//! Memory planning for shared GPU images. The host samples its adapter and
//! serializes this decision with reserving the returned bytes. The reservation
//! must stay live while any consumer can still use the images.

const MIB: u64 = 1024 * 1024;
const FALLBACK_ROOM: u64 = 512 * MIB;

/// All sizes are bytes. `frame` is the logical full-precision image size.
/// `allocation` includes padding and any additional cache space per buffer.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Buffers {
    /// A pair of shared buffers for each lane.
    Pair { frame: u64, allocation: u64 },
    /// A pair of buffers plus independent display views when looking ahead.
    BufferedPreview { frame: u64, allocation: u64 },
    /// One finished image per lane, with one renderer shared by all lanes.
    Foreground { frame: u64 },
    /// Each lane holds both its own finished image and its own renderer.
    ParallelForeground { frame: u64 },
}

/// Return (lane count, shared image bytes, working bytes), or `None` if
/// even one lane would exceed the available memory.
///
/// `room` is available GPU memory after the host's driver reserve. `storage`
/// is remaining buffer capacity before the storage margin. `active` accounts
/// for work and allocations the host still needs to charge against `room`.
/// Use `None` for an unknown reading and `Some(0)` for known exhaustion.
/// A second lane requires both readings, even if `double` was requested.
pub fn choose(room: Option<u64>, storage: Option<u64>, active: u64, buffers: Buffers, export: bool, double: bool) -> Option<(usize, u64, u64)> {
    // Shared allocations include native padding. Render targets and transfer
    // counters still use the logical pixel size.
    let (frame, lane) = match buffers {
        Buffers::Pair { frame, allocation } | Buffers::BufferedPreview { frame, allocation } if allocation >= frame => {
            (frame, allocation.checked_mul(2)?)
        }
        Buffers::Foreground { frame } | Buffers::ParallelForeground { frame } if export => (frame, frame),
        _ => return None,
    };
    if frame == 0 {
        return None;
    }
    // Preview: two working images. Export: four renderers,
    // compositing and conversion targets, and a ring of smaller NV12 images.
    // A direct foreground also needs a second RGBA16F render target per
    // renderer for full-precision blending, even on a simple timeline.
    let work = frame.checked_mul(match buffers {
        Buffers::Foreground { .. } | Buffers::ParallelForeground { .. } => 12,
        _ if export => 10,
        _ => 2,
    })?;
    let available = room.unwrap_or(FALLBACK_ROOM).saturating_sub(active);
    // The device and effect pipelines already exist. Protect a fraction
    // of what is still available, even on a small integrated carve-out.
    let storage_limit = storage.map_or(FALLBACK_ROOM, |free| free.saturating_sub((free / 4).clamp(24 * MIB, 128 * MIB)));
    // Buffered lanes share a renderer. Independent renderers each need
    // their own full working set. Never speculate on an unknown budget.
    let two = double && room.is_some() && storage.is_some();
    for lanes in (1..=1 + usize::from(two)).rev() {
        let renderers = if matches!(buffers, Buffers::ParallelForeground { .. }) { lanes } else { 1 };
        let Some(work) = work.checked_mul(renderers as u64) else { continue };
        // Two additional immutable RGBA8 views can outlive the producer
        // slots. A single slot never detaches a view ahead of presentation.
        let extra = if lanes == 2 && matches!(buffers, Buffers::BufferedPreview { .. }) { frame.div_ceil(2) } else { 0 };
        let Some(work) = work.checked_add(extra) else { continue };
        let Some(shared) = lane.checked_mul(lanes as u64) else { continue };
        if shared.checked_add(work).is_some_and(|total| total <= available) && shared <= storage_limit {
            return Some((lanes, shared, work));
        }
    }
    None
}

/// Each headless renderer can retain 1 GiB of media plus working images.
/// Leave half the available physical memory for the project, host and other caches.
pub fn parallel_foreground_fits_ram(free: Option<u64>, frame: u64) -> bool {
    let both = (2_u64 << 30).saturating_add(frame.saturating_mul(4));
    free.is_some_and(|bytes| both <= bytes / 2)
}

#[cfg(test)]
mod tests {
    use super::{Buffers, MIB, choose};

    struct Heap {
        budget: u64,
        usage: u64,
    }

    impl Heap {
        // Model the same driver margin as the original desktop measurements.
        fn room(&self) -> u64 {
            self.budget - self.usage - (self.budget / 8).clamp(128 * MIB, 1024 * MIB)
        }
    }

    #[test]
    fn unknown_memory_limits_export_to_one_lane_and_keeps_decoder_charges() {
        let frame = 1920 * 1080 * 16;
        let buffers = Buffers::Pair { frame, allocation: frame + frame / 2 };
        let request = |active| choose(None, None, active, buffers, true, true);
        let (lanes, shared, work) = request(0).unwrap();
        assert_eq!(lanes, 1);
        assert!(request(192 * MIB).is_none());
        assert_eq!(request(super::FALLBACK_ROOM - shared - work), Some((lanes, shared, work)));
        assert!(request(super::FALLBACK_ROOM - shared - work + 1).is_none());
    }

    #[test]
    fn parallel_foreground_export_requires_known_ram_for_both_caches_and_images() {
        use super::parallel_foreground_fits_ram as fits;

        let hd = 1920 * 1080 * 16;
        let free = Some(5 << 30);
        assert!(!fits(None, hd));
        assert!(!fits(Some(2 << 30), hd));
        assert!(fits(free, hd));
        assert!(!fits(free, 16 * hd));
        assert!(!fits(Some(u64::MAX), u64::MAX));
    }

    #[test]
    fn small_storage_heap_accepts_one_full_hd_pair_but_preserves_growth_room() {
        let frame = 1920 * 1080 * 16;
        let desktop = Heap { budget: 4 * 1024 * MIB, usage: 512 * MIB };
        let request = |free| choose(Some(desktop.room()), Some(free), 0, Buffers::Pair { frame, allocation: frame }, true, true).map(|p| p.0);
        assert_eq!(request(115 * MIB), Some(1));
        assert_eq!(request(2 * frame + 8 * MIB), None);
        assert_eq!(request(0), None);
        assert_eq!(request(256 * MIB), Some(2));
    }

    #[test]
    fn allocation_padding_can_reduce_lane_count_without_changing_render_work() {
        let card = Heap { budget: 4 * 1024 * MIB, usage: 0 };
        let frame = 1921 * 1080 * 16;
        let padded = frame + 4096;
        let room = card.room() - 14 * frame;
        let request = |size| choose(Some(card.room()), Some(card.budget), room, Buffers::Pair { frame, allocation: size }, true, true);
        let (lanes, _, work) = request(frame).unwrap();
        let (reduced, shared, same_work) = request(padded).unwrap();
        assert!(reduced < lanes);
        assert_eq!(shared, padded * 2 * reduced as u64);
        assert_eq!(same_work, work);
        assert!(request(frame - 1).is_none());
        assert!(request(u64::MAX).is_none());
    }

    #[test]
    fn preview_lookahead_yields_its_buffers_before_the_displayed_frame() {
        let frame = 1920 * 1080 * 16;
        let sizes = Buffers::Pair { frame, allocation: frame + frame / 2 };
        let card = Heap { budget: 2048 * MIB, usage: 512 * MIB };
        let preview = |active, storage, double| choose(Some(card.room()), storage, active, sizes, false, double);
        let single = preview(0, Some(card.budget), false).unwrap();
        let pair = preview(0, Some(card.budget), true).unwrap();
        assert!(pair.0 > single.0);
        assert_eq!(pair.1 - single.1, 3 * frame);
        assert_eq!(pair.2, single.2);
        let remaining = card.room() - single.1 - single.2;
        assert_eq!(preview(remaining, Some(card.budget), true), Some(single));
        assert!(preview(remaining + 1, Some(card.budget), true).is_none());
        assert_eq!(preview(0, Some(pair.1), true), Some(single));
        assert_eq!(preview(0, None, true), Some(single));
        assert_eq!(choose(None, None, 0, sizes, false, true), Some(single));
    }

    #[test]
    fn buffered_preview_yields_its_views_and_second_lane_together() {
        let card = Heap { budget: 2048 * MIB, usage: 512 * MIB };
        let frame = 1920 * 1080 * 16;
        let buffers = Buffers::BufferedPreview { frame, allocation: frame + frame / 2 };
        let request = |active, two| choose(Some(card.room()), Some(card.budget), active, buffers, false, two);
        let pair = request(0, true).unwrap();
        let single = request(0, false).unwrap();
        assert!(pair.0 > single.0 && pair.2 > single.2);
        let room = card.room() - pair.1 - pair.2;
        assert_eq!(request(room, true), Some(pair));
        assert_eq!(request(room + 1, true), Some(single));
    }

    #[test]
    fn foreground_export_keeps_full_render_work_and_releases_only_the_extra_image_under_pressure() {
        let card = Heap { budget: 4 * 1024 * MIB, usage: 512 * MIB };
        let frame = 1920 * 1080 * 16;
        let buffers = Buffers::Foreground { frame };
        let request = |active, storage| choose(Some(card.room()), storage, active, buffers, true, true);
        let full = choose(Some(card.room()), Some(card.budget), 0, Buffers::Pair { frame, allocation: frame + frame / 2 }, true, true).unwrap();
        let pair = request(0, Some(card.budget)).unwrap();
        assert_eq!(pair.0, full.0);
        assert_eq!(pair.1 * 3, full.1);
        assert!(pair.2 > full.2 && pair.1 + pair.2 < full.1 + full.2);
        let remaining = card.room() - pair.2 - frame;
        let single = request(remaining, Some(card.budget)).unwrap();
        assert!(single.0 < pair.0);
        assert_eq!((single.1, single.2), (frame, pair.2));
        assert!(request(remaining + 1, Some(card.budget)).is_none());
        assert_eq!(request(0, Some(pair.1)), Some(single));
        assert_eq!(request(0, None), Some(single));
        assert_eq!(choose(None, None, 0, buffers, true, true), Some(single));
    }

    #[test]
    fn parallel_foreground_export_requires_two_complete_renderers_or_charges_only_one() {
        let card = Heap { budget: 4 * 1024 * MIB, usage: 512 * MIB };
        let frame = 1920 * 1080 * 16;
        let single = choose(Some(card.room()), Some(card.budget), 0, Buffers::Foreground { frame }, true, false).unwrap();
        let buffers = Buffers::ParallelForeground { frame };
        let request = |active, storage| choose(Some(card.room()), storage, active, buffers, true, true);
        let pair = request(0, Some(card.budget)).unwrap();
        assert_eq!(pair, (2, single.1 * 2, single.2 * 2));
        let available = card.room() - pair.1 - pair.2;
        assert_eq!(request(available, Some(card.budget)), Some(pair));
        assert_eq!(request(available + 1, Some(card.budget)), Some(single));
        assert_eq!(request(0, Some(pair.1)), Some(single));
        assert_eq!(request(0, None), Some(single));
        assert_eq!(choose(None, None, 0, buffers, true, true), Some(single));
        assert!(request(card.room() - single.1 - single.2 + 1, Some(card.budget)).is_none());
    }

    #[test]
    fn export_buffers_must_fit_storage_and_active_claims() {
        let card = Heap { budget: 8 * 1024 * MIB, usage: 1024 * MIB };
        let frame = 3840 * 2160 * 16;
        let count =
            |active, storage| choose(Some(card.room()), Some(storage), active, Buffers::Pair { frame, allocation: frame }, true, true).map(|p| p.0);
        assert_eq!(count(0, card.budget), Some(2));
        assert_eq!(count(0, 512 * MIB), Some(1));
        assert_eq!(count(0, 128 * MIB), None);
        assert_eq!(count(card.room() - 13 * frame, card.budget), Some(1));
        assert_eq!(count(card.room(), card.budget), None);
        assert!(choose(Some(card.room()), Some(card.budget), 0, Buffers::Pair { frame: u64::MAX, allocation: u64::MAX }, true, true).is_none());
    }
}
