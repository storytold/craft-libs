//! Memory planning for shared GPU images. The host samples its adapter and
//! serializes this decision with reserving the returned bytes. The reservation
//! must stay live while any consumer can still use the images.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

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
    free.is_some_and(|bytes| renderer_ram(frame).is_some_and(|one| one <= bytes / 4))
}

fn renderer_ram(frame: u64) -> Option<u64> {
    (1_u64 << 30).checked_add(frame.checked_mul(2)?)
}

/// One ledger per desktop. Physical free memory alone cannot account for
/// cache growth promised to other open or retiring renderers.
#[derive(Default)]
pub struct RendererMemory(Arc<Mutex<Ledger>>);

#[derive(Default)]
struct Ledger {
    bytes: u64,
    opening: usize,
}

/// One connection attempt, including any admission retries for that same scene.
/// The first worker is already open when the host learns the image size.
#[derive(Clone)]
pub struct RendererStartup {
    first: Arc<Charge>,
}

struct Charge {
    ledger: Arc<Mutex<Ledger>>,
    bytes: OnceLock<u64>,
}

impl Drop for Charge {
    fn drop(&mut self) {
        let mut active = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(bytes) = self.bytes.get() {
            active.bytes -= bytes;
        } else {
            active.opening -= 1;
        }
    }
}

impl RendererMemory {
    /// Use a fresh account for each connection. Attach it to the worker before
    /// opening the scene and use its reserve method inside the callback.
    /// While any extent is unknown, defer speculative second renderers.
    /// The worker holds the account even if its caller stops waiting.
    pub fn startup(&self) -> RendererStartup {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).opening += 1;
        RendererStartup { first: Arc::new(Charge { ledger: self.0.clone(), bytes: OnceLock::new() }) }
    }

    /// Account for one renderer even when several lanes share it. Supply the free
    /// RAM sample only when asking for an independent second renderer. Preserve
    /// the first renderer on unknown or tight RAM. The GPU planner can still
    /// decline a second renderer. Keep the returned lease with every reader.
    pub fn reserve(
        &self,
        frame: u64,
        free_for_pair: Option<u64>,
        admit: impl FnOnce(bool) -> Result<(usize, Arc<dyn Send + Sync>), String>,
    ) -> Result<(usize, Arc<dyn Send + Sync>), String> {
        self.startup().reserve(frame, free_for_pair, admit)
    }
}

impl RendererStartup {
    /// Retry the same renderer without double-counting it. Only a successful
    /// independent second lane needs a second renderer after admission.
    pub fn reserve(
        &self,
        frame: u64,
        free_for_pair: Option<u64>,
        admit: impl FnOnce(bool) -> Result<(usize, Arc<dyn Send + Sync>), String>,
    ) -> Result<(usize, Arc<dyn Send + Sync>), String> {
        let one = renderer_ram(frame).ok_or("renderer memory overflow")?;
        let mut second = {
            let mut active = self.first.ledger.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(first) = self.first.bytes.get() {
                if *first != one {
                    return Err("renderer size changed during admission".into());
                }
            } else {
                active.bytes = active.bytes.checked_add(one).ok_or("renderer memory overflow")?;
                self.first.bytes.get_or_init(|| one);
                active.opening -= 1;
            }
            if active.opening == 0 && free_for_pair.is_some_and(|free| one <= (free / 2).saturating_sub(active.bytes)) {
                active.bytes += one;
                Some(Charge { ledger: self.first.ledger.clone(), bytes: OnceLock::from(one) })
            } else {
                None
            }
        };
        // Never hold the RAM lock across driver queries or GPU admission.
        let (lanes, gpu) = admit(second.is_some())?;
        if lanes == 1 {
            second = None;
        }
        Ok((lanes, Arc::new((gpu, self.first.clone(), second))))
    }
}

#[cfg(test)]
mod tests {
    use super::{Buffers, MIB, choose};

    #[test]
    fn cancelled_open_holds_off_a_second_renderer_until_the_worker_exits() {
        let memory = super::RendererMemory::default();
        let startup = memory.startup();
        let worker = startup.clone();
        let probe = || memory.reserve(1920 * 1080 * 16, Some(16 << 30), |pair| Ok((1 + usize::from(pair), std::sync::Arc::new(())))).unwrap().0;
        drop(startup);
        let limited = probe();
        drop(worker);
        assert!(probe() > limited);
    }

    #[test]
    fn rejected_admission_charges_the_first_renderer_once_across_retries() {
        let memory = super::RendererMemory::default();
        let startup = memory.startup();
        let worker = startup.clone();
        let frame = 1920 * 1080 * 16;
        let one = super::renderer_ram(frame).unwrap();
        let budget = Some(one * 4);
        for _ in 0..2 {
            assert!(
                startup
                    .reserve(frame, budget, |pair| {
                        assert!(pair);
                        Err("device busy".into())
                    })
                    .is_err()
            );
        }
        drop(startup);
        let probe = || memory.reserve(frame, budget, |pair| Ok((if pair { 2 } else { 1 }, std::sync::Arc::new(())))).unwrap().0;
        assert_eq!(probe(), 1, "the rejected worker is still retiring");
        drop(worker);
        assert_eq!(probe(), 2);
    }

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
    fn a_retiring_preview_blocks_speculative_export_until_its_last_reader_leaves() {
        use super::{Arc, RendererMemory};
        let ram = RendererMemory::default();
        let frame = 1920 * 1080 * 16;
        let admit = |pair: bool| Ok((1 + usize::from(pair), Arc::new(()) as Arc<dyn Send + Sync>));
        let export = || ram.reserve(frame, Some(5 << 30), admit).unwrap();
        let (_, preview) = ram.reserve(frame, None, admit).unwrap();
        let reader = preview.clone();
        drop(preview);
        let limited = export().0;
        drop(reader);
        assert!(export().0 > limited);
        assert!(ram.reserve(frame, Some(5 << 30), |_| Err("GPU unavailable".into())).is_err());
        assert!(export().0 > limited);
    }

    #[test]
    fn two_shared_lanes_and_a_gpu_downgrade_each_charge_one_renderer() {
        use super::{Arc, RendererMemory};
        let ram = RendererMemory::default();
        let frame = 1920 * 1080 * 16;
        let free = Some(7 << 30);
        for parallel in [false, true] {
            let (_, lease) = ram
                .reserve(frame, parallel.then_some(7 << 30), |pair| {
                    assert_eq!(pair, parallel);
                    Ok((if parallel { 1 } else { 2 }, Arc::new(())))
                })
                .unwrap();
            let (lanes, _) = ram.reserve(frame, free, |pair| Ok((1 + usize::from(pair), Arc::new(())))).unwrap();
            assert!(lanes > 1, "one active renderer leaves room for a pair");
            drop(lease);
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
