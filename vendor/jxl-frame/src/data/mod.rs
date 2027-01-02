mod toc;
pub use toc::{Toc, TocGroup, TocGroupKind};

mod hf_global;
mod lf_global;
mod lf_group;
mod pass_group;
pub use hf_global::*;
pub use lf_global::*;
pub use lf_group::*;
pub use pass_group::*;

mod noise;
mod patch;
mod spline;
pub use noise::*;
pub use patch::*;
pub use spline::*;

use jxl_grid::{AllocHandle, AllocTracker};

// Craft patch (tracked splines and patches). Both capacities count while a list grows.
fn reserve_tracked<T>(
    list: &mut Vec<T>,
    limit: usize,
    tracker: Option<&AllocTracker>,
    handle: &mut Option<AllocHandle>,
) -> crate::Result<()> {
    if list.len() >= limit {
        return Err(crate::Error::OutOfMemory);
    }
    if list.len() == list.capacity() {
        let capacity = list.capacity().saturating_mul(2).max(1).min(limit);
        let bytes = capacity
            .checked_mul(std::mem::size_of::<T>())
            .ok_or(crate::Error::OutOfMemory)?;
        let new_handle = tracker
            .map(|tracker| tracker.alloc::<u8>(bytes))
            .transpose()?;
        list.try_reserve_exact(capacity - list.len())?;
        *handle = new_handle;
    }
    Ok(())
}

// Craft patch (tracked splines and patches). The list of records is tracked as well.
#[derive(Debug, Default)]
struct AllocHandles {
    records: Vec<AllocHandle>,
    capacity_handle: Option<AllocHandle>,
}

impl AllocHandles {
    fn keep(
        &mut self,
        handle: &mut Option<AllocHandle>,
        tracker: Option<&AllocTracker>,
    ) -> crate::Result<()> {
        if handle.is_some() {
            reserve_tracked(
                &mut self.records,
                usize::MAX,
                tracker,
                &mut self.capacity_handle,
            )?;
            self.records.extend(handle.take());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
