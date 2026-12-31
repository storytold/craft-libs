//! The process's memory use, for a status readout ("Scratch: 1.2G/8.0G") and the Efficiency item.

/// One sample of memory use, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemorySample {
    /// The process's resident memory.
    pub used: u64,
    /// Physical memory the process may use in all: the system's available memory plus the part of
    /// `used` that is not counted in it, and never less than `used`.
    pub available: u64,
}

/// Samples memory use now; `None` where the platform gives no reading (the web) or the reading
/// fails. `craft-memory` reads the figures. Cheap enough to call once a second, not every frame.
pub fn sample() -> Option<MemorySample> {
    sample_of(craft_memory::held(), craft_memory::held_beyond_available(), craft_memory::available())
}

/// The sample of the `held` and the `free` memory, `None` without either reading. `beyond` is the
/// part of `held` that `free` does not count, nothing where that isn't known.
fn sample_of(held: Option<u64>, beyond: Option<u64>, free: Option<u64>) -> Option<MemorySample> {
    let used = held?;
    Some(MemorySample { used, available: free?.saturating_add(beyond.unwrap_or(0)).max(used) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_counts_the_held_memory_as_available() {
        assert_eq!(sample_of(Some(2), Some(2), Some(5)), Some(MemorySample { used: 2, available: 7 }));
        assert_eq!(sample_of(Some(2), Some(2), Some(0)), Some(MemorySample { used: 2, available: 2 }));
        assert_eq!(sample_of(None, None, Some(5)), None);
        assert_eq!(sample_of(Some(2), Some(2), None), None);
    }

    #[test]
    fn held_memory_that_the_free_memory_counts_is_added_once() {
        assert_eq!(sample_of(Some(8), Some(5), Some(20)), Some(MemorySample { used: 8, available: 25 }));
        assert_eq!(sample_of(Some(8), None, Some(20)), Some(MemorySample { used: 8, available: 20 }), "how much it counts is not known");
        assert_eq!(sample_of(Some(8), Some(5), Some(1)), Some(MemorySample { used: 8, available: 8 }), "never less than is used");
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    fn this_system_gives_a_sample() {
        assert!(sample().is_some_and(|sample| sample.used > 0));
    }
}
