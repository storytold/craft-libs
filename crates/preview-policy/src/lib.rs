//! Shared policy for interactive CPU previews. The renderer owns the actual
//! scale, cache identity, and any restrictions imposed by the source format.
use serde::{Deserialize, Serialize};

pub mod snapshot;

/// Coalesce thumbnail uploads and disk indicator updates within one 60 Hz
/// interval. Input, the current frame and playback deadlines wake immediately.
pub const BACKGROUND_REPAINT: std::time::Duration = std::time::Duration::from_millis(16);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Adaptive,
    Performance,
    Accuracy,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Adaptive, Self::Performance, Self::Accuracy];

    pub fn label(self) -> &'static str {
        match self {
            Self::Adaptive => "Adaptive",
            Self::Performance => "Performance first",
            Self::Accuracy => "Accuracy first",
        }
    }

    /// Maximum scale relative to the app's normal resolution. A manual
    /// selection or a paused viewer always retains its requested scale.
    pub fn scale_limit(self, auto: bool, active: bool, under_pressure: bool) -> f64 {
        if !auto || !active {
            return 1.0;
        }
        match self {
            Self::Performance => 0.25,
            Self::Adaptive if under_pressure => 0.5,
            _ => 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_and_paused_quality_survive_pressure() {
        for mode in Mode::ALL {
            for pressure in [false, true] {
                assert_eq!(mode.scale_limit(false, true, pressure), 1.0);
                assert_eq!(mode.scale_limit(true, false, pressure), 1.0);
            }
        }
    }

    #[test]
    fn only_adaptive_reacts_to_pressure() {
        let scale = |m: Mode, busy| m.scale_limit(true, true, busy);
        assert!(scale(Mode::Adaptive, true) < scale(Mode::Adaptive, false));
        assert!(scale(Mode::Performance, false) < scale(Mode::Adaptive, true));
        assert_eq!(scale(Mode::Accuracy, true), 1.0);
        assert_eq!(scale(Mode::Performance, false), scale(Mode::Performance, true));
    }
}
