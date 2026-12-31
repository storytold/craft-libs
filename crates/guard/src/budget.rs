//! How much memory a job may use.

use std::time::Duration;

use crate::{Limits, Refused, gb};

/// The most that a job gets of the computer's memory, however much is free.
const CEILING: u64 = 16_000_000_000;

/// The most that is kept free: a quarter of 48 GB. More memory in the computer does not raise it.
const MOST_RESERVED: u64 = 12_000_000_000;

/// The computer's memory, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Machine {
    /// All of it.
    pub total: u64,
    /// What programs can still take.
    pub free: u64,
}

impl Machine {
    /// The figures of [`craft_memory`]. `None` when the system does not say.
    pub fn read() -> Option<Self> {
        Some(Self { total: craft_memory::installed()?, free: craft_memory::available()? })
    }

    /// The memory that stays for the system and the other programs: a quarter of all of it, and at most
    /// 12 GB.
    pub fn reserve(&self) -> u64 {
        (self.total / 4).min(MOST_RESERVED)
    }

    /// Below this much free memory a running job is ended: half of the reserve.
    pub fn floor(&self) -> u64 {
        self.reserve() / 2
    }
}

/// The memory of the card that a job runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardMemory {
    /// The card has memory of its own.
    Own {
        /// The bytes that are free on it, when it says so.
        free: Option<u64>,
        /// All of its bytes, when it says so.
        total: Option<u64>,
    },
    /// The card shares the computer's memory, or the job runs on the processor.
    Shared,
}

/// What a job takes, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    /// On the card.
    pub card: u64,
    /// In the computer's memory, besides that.
    pub host: u64,
}

/// What a job may take, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Budget {
    /// Of the computer's memory.
    pub computer: u64,
    /// On a card with memory of its own. `None` for a card that shares the computer's memory.
    pub card: Option<u64>,
}

fn share(bytes: u64, percent: u64) -> u64 {
    (bytes / 100).saturating_mul(percent)
}

impl Budget {
    /// The computer's part is the smallest of three: 60 % of what is free, 16 GB, and what is free without
    /// [`Machine::reserve`]. A card's part is 75 % of what is free on it, or 60 % of all its memory when
    /// it does not say what is free.
    pub fn new(machine: Option<Machine>, card: CardMemory) -> Result<Self, Refused> {
        let machine = machine.ok_or_else(|| Refused("the system does not say how much memory is free".to_owned()))?;
        let computer = share(machine.free, 60).min(CEILING).min(machine.free.saturating_sub(machine.reserve()));
        let card = match card {
            CardMemory::Shared => None,
            CardMemory::Own { free: Some(free), .. } => Some(share(free, 75)),
            CardMemory::Own { free: None, total: Some(total) } => Some(share(total, 60)),
            CardMemory::Own { free: None, total: None } => {
                return Err(Refused("the card does not say how much memory it has".to_owned()));
            }
        };
        Ok(Self { computer, card })
    }

    /// The limits for a job, or the reason why it does not fit.
    pub fn admit(&self, need: Need, time: Duration) -> Result<Limits, Refused> {
        let (computer, why) = match self.card {
            Some(card) if need.card > card => {
                return Err(Refused(format!("it needs {} on the card, and it may use {}", gb(need.card), gb(card))));
            }
            Some(_) => (need.host, ""),
            None => (need.card.saturating_add(need.host), "it uses the computer's memory: "),
        };
        if computer > self.computer {
            return Err(Refused(format!("{why}it needs {}, and it may use {} of what is free now", gb(computer), gb(self.computer))));
        }
        Ok(Limits {
            time,
            quiet: time,
            device: self.card.unwrap_or(self.computer),
            // a driver can count memory on the card as the process's own
            process: self.computer.saturating_add(self.card.unwrap_or(0)),
            computer: self.computer,
            machine: Machine::read,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;
    const MINUTE: Duration = Duration::from_secs(60);

    fn machine(total: u64, free: u64) -> Option<Machine> {
        Some(Machine { total: total.saturating_mul(GB), free: free.saturating_mul(GB) })
    }

    #[test]
    fn a_shared_card_leaves_memory_for_the_system() {
        let computer = |total, free| Budget::new(machine(total, free), CardMemory::Shared).unwrap().computer;
        assert_eq!(computer(16, 10), 6 * GB);
        assert_eq!(computer(16, 5), GB);
        assert_eq!(computer(16, 3), 0);
        assert_eq!(computer(48, 20), 8 * GB);
        assert_eq!(computer(512, 500), CEILING);
    }

    #[test]
    fn a_computer_with_much_memory_keeps_no_more_than_the_most_free() {
        let computer = |total, free| Budget::new(machine(total, free), CardMemory::Shared).unwrap().computer;
        assert_eq!(computer(135, 26), 14 * GB);
        assert_eq!(computer(135, 12), 0);
        for (total, reserve) in [(16, 4), (48, 12), (135, 12)] {
            let machine = machine(total, 0).unwrap();
            assert_eq!((machine.reserve(), machine.floor()), (reserve * GB, reserve * GB / 2), "{total}");
        }
    }

    #[test]
    fn a_job_that_does_not_fit_is_refused() {
        let need = Need { card: 3 * GB, host: 2 * GB };
        let shared = Budget::new(machine(16, 10), CardMemory::Shared).unwrap();
        assert_eq!(shared.admit(need, MINUTE).unwrap().process, 6 * GB);
        let shared = Budget::new(machine(16, 8), CardMemory::Shared).unwrap();
        assert!(shared.admit(need, MINUTE).unwrap_err().0.contains("the computer's memory"));

        let own = |free, total| Budget::new(machine(16, 8), CardMemory::Own { free, total });
        assert_eq!(own(Some(8 * GB), None).unwrap().admit(need, MINUTE).unwrap().device, 6 * GB);
        assert!(own(Some(3 * GB), Some(8 * GB)).unwrap().admit(need, MINUTE).unwrap_err().0.contains("on the card"));
        assert!(own(None, Some(4 * GB)).unwrap().admit(need, MINUTE).is_err());
        assert!(own(None, None).is_err());
        assert!(Budget::new(None, CardMemory::Shared).is_err());
    }
}
