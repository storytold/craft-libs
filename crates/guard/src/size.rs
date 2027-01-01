//! Checked sizes, for allocations whose size is not a constant.

use std::fmt;
use std::io::Read as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::gb;

/// The most values that one tensor or list can have.
pub const MAX_ELEMENTS: usize = 32 << 20;

/// Something was not done, because it would take too much. The text says what and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// The number of values in `shape`, when it is not above [`MAX_ELEMENTS`].
pub fn elements(shape: &[usize]) -> Result<usize, Refused> {
    shape
        .iter()
        .try_fold(1usize, |product, &side| product.checked_mul(side))
        .filter(|n| *n <= MAX_ELEMENTS)
        .ok_or_else(|| Refused(format!("a shape of {shape:?} has more than {MAX_ELEMENTS} values")))
}

/// `n`, when it is not above `most`.
pub fn count(n: usize, most: usize) -> Result<usize, Refused> {
    if n <= most { Ok(n) } else { Err(Refused(format!("{n} is more than the limit of {most}"))) }
}

/// The text of a file that is not longer than `most` bytes.
pub fn read_text(path: &Path, most: u64) -> Result<String, Refused> {
    let failed = |e: std::io::Error| Refused(format!("{}: {e}", path.display()));
    let mut text = String::new();
    let file = std::fs::File::open(path).map_err(failed)?;
    file.take(most.saturating_add(1)).read_to_string(&mut text).map_err(failed)?;
    if text.len() as u64 > most {
        return Err(Refused(format!("{} is longer than {most} bytes", path.display())));
    }
    Ok(text)
}

/// Counts the bytes that were put on a device, and refuses the ones above a limit.
#[derive(Debug)]
pub struct Ledger {
    limit: u64,
    spent: AtomicU64,
}

impl Ledger {
    /// A device that may hold `limit` bytes and holds none.
    pub fn new(limit: u64) -> Self {
        Self { limit, spent: AtomicU64::new(0) }
    }

    /// An error when the device holds more than the limit.
    pub fn holds(&self, bytes: u64) -> Result<(), Refused> {
        if bytes <= self.limit {
            return Ok(());
        }
        Err(Refused(format!("the device holds {}, and the limit is {}", gb(bytes), gb(self.limit))))
    }

    /// Notes `shape` values of `size` bytes each. Returns their number.
    pub fn spend(&self, shape: &[usize], size: usize) -> Result<usize, Refused> {
        let n = elements(shape)?;
        let bytes = (n as u64).checked_mul(size as u64).ok_or_else(|| Refused(format!("a tensor of {n} values of {size} bytes is too large")))?;
        let add = |spent: u64| spent.checked_add(bytes).filter(|sum| *sum <= self.limit);
        match self.spent.try_update(Ordering::Relaxed, Ordering::Relaxed, add) {
            Ok(_) => Ok(n),
            Err(spent) => Err(Refused(format!("a tensor of {} does not fit: {} of {} are in use", gb(bytes), gb(spent), gb(self.limit)))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Ledger, MAX_ELEMENTS, Path, count, elements, read_text};

    #[test]
    fn a_shape_is_checked() {
        assert_eq!(elements(&[2, 3, 4]), Ok(24));
        assert_eq!(elements(&[MAX_ELEMENTS]), Ok(MAX_ELEMENTS));
        assert!(elements(&[MAX_ELEMENTS, 2]).is_err());
        assert!(elements(&[usize::MAX, usize::MAX, 0]).is_err());
        assert_eq!(count(3, 3), Ok(3));
        assert!(count(4, 3).is_err());
    }

    #[test]
    fn a_ledger_refuses_what_does_not_fit() {
        let ledger = Ledger::new(100);
        assert_eq!(ledger.spend(&[5, 4], 4), Ok(20));
        assert!(ledger.spend(&[6], 4).is_err());
        assert_eq!(ledger.spend(&[5], 4), Ok(5));
        assert!(ledger.spend(&[1], 1).is_err());
        assert_eq!(ledger.holds(100), Ok(()));
        assert!(ledger.holds(101).is_err());
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_ledger_refuses_an_overflowing_size_without_spending() {
        let ledger = Ledger::new(u64::MAX);
        assert!(ledger.spend(&[2], usize::MAX).is_err());
        assert_eq!(ledger.spend(&[1], usize::MAX), Ok(1));
    }

    #[test]
    fn a_long_file_is_refused() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert!(read_text(&path, 1 << 20).unwrap().contains("craft-guard"));
        assert!(read_text(&path, 10).is_err());
    }
}
