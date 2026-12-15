//! Target file size: turn "the export must fit in N bytes" into a video bitrate.
//!
//! [`TargetSizeSolver`] splits a target size over a duration into an overall bitrate, reserves a
//! per-container overhead share and a safety margin (so a variable-bitrate encode lands under the
//! target rather than on it), subtracts the audio bitrate, and reports the video bitrate that is
//! left. It also warns when what is left is far below what the chosen picture size needs to look
//! decent, so a too-small target is caught in the export dialog instead of in the result.
//!
//! The overhead fractions are planning estimates, not measurements of any particular muxer.

use std::fmt;

/// Bytes of each `cost` unit: [`TargetSizeSolver::solve`] reserves this fraction of the target
/// for container overhead and this fraction as a safety margin under the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetSizeSolver {
    /// Fraction of the target reserved for container overhead (headers, indexes, padding).
    /// `0.01` reserves 1%.
    pub overhead_fraction: f64,
    /// Fraction of the target held back so a variable-bitrate encode lands *under* the target.
    /// `0.02` holds back 2%. Set to 0 for a constant-bitrate encode that must spend every bit.
    pub safety_margin_fraction: f64,
    /// Bits per pixel per frame the "minimum adequate" warning is based on: a video bitrate
    /// below `width × height × fps × min_bits_per_pixel_frame` is flagged as too small for the
    /// picture. `0.07` is a rough streaming-quality floor; raise it for demanding content.
    pub min_bits_per_pixel_frame: f64,
}

impl Default for TargetSizeSolver {
    fn default() -> Self {
        Self { overhead_fraction: 0.01, safety_margin_fraction: 0.02, min_bits_per_pixel_frame: 0.07 }
    }
}

/// The container whose overhead the solver reserves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TargetContainer {
    /// ISO BMFF (MP4/M4A).
    Mp4,
    /// QuickTime (MOV).
    Mov,
    /// Matroska (MKV).
    Matroska,
    /// WebM (the Matroska subset).
    Webm,
}

impl TargetContainer {
    /// Default overhead fraction reserved for this container.
    pub fn default_overhead_fraction(self) -> f64 {
        match self {
            TargetContainer::Mp4 | TargetContainer::Mov => 0.01,
            TargetContainer::Matroska | TargetContainer::Webm => 0.005,
        }
    }

    /// Short display name.
    pub fn name(self) -> &'static str {
        match self {
            TargetContainer::Mp4 => "MP4",
            TargetContainer::Mov => "MOV",
            TargetContainer::Matroska => "Matroska",
            TargetContainer::Webm => "WebM",
        }
    }
}

/// What a solve is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetSizeRequest {
    /// The file must not exceed this many bytes.
    pub target_bytes: u64,
    /// Output duration in seconds. Must be positive and finite.
    pub duration_secs: f64,
    /// Audio bitrate in bits per second (0 for silent output).
    pub audio_bitrate_bps: u32,
    /// Container the output is written in; selects its default overhead.
    pub container: TargetContainer,
    /// Coded picture width in pixels, when known (enables the too-small warning).
    pub width: Option<u32>,
    /// Coded picture height in pixels, when known.
    pub height: Option<u32>,
    /// Frame rate, when known (enables the too-small warning; defaults to 30 without it).
    pub frame_rate: Option<f64>,
}

/// Target-size failures: unsatisfiable requests are errors, never a guessed zero bitrate.
#[derive(Debug)]
pub enum TargetSizeError {
    /// A field is out of range (zero/negative/non-finite duration, zero target, an overhead or
    /// margin fraction outside `0..1`).
    Invalid(String),
    /// The audio alone does not fit in the target at this duration.
    AudioExceedsTarget,
}

impl fmt::Display for TargetSizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TargetSizeError::Invalid(s) => write!(f, "invalid target-size request: {s}"),
            TargetSizeError::AudioExceedsTarget => write!(f, "the audio bitrate alone exceeds the target file size"),
        }
    }
}

impl std::error::Error for TargetSizeError {}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, TargetSizeError>;

fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(TargetSizeError::Invalid(msg.into()))
}

/// A non-fatal problem with a solved bitrate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TargetSizeWarning {
    /// The computed video bitrate is below the minimum adequate for the picture size: the target
    /// is too small for this resolution (or the resolution is too large for the target).
    TooSmallForResolution {
        /// Video bitrate the solver computed, bits per second.
        video_bitrate_bps: u32,
        /// Minimum adequate bitrate for the picture, bits per second.
        min_adequate_bps: u32,
    },
    /// The computed video bitrate is extremely low in absolute terms (under 100 kbit/s): even
    /// without a known picture size this will not look acceptable.
    VeryLowBitrate {
        /// Video bitrate the solver computed, bits per second.
        video_bitrate_bps: u32,
    },
}

/// The outcome of a solve.
#[derive(Clone, Debug, PartialEq)]
pub struct TargetSizeSolution {
    /// Video bitrate to encode at, bits per second.
    pub video_bitrate_bps: u32,
    /// Audio bitrate carried in (bits per second).
    pub audio_bitrate_bps: u32,
    /// Total media bitrate (video + audio), bits per second.
    pub total_bitrate_bps: u32,
    /// Bitrate reserved for container overhead, bits per second.
    pub container_overhead_bps: u32,
    /// Bytes the media bitrates are expected to occupy at the requested duration.
    pub estimated_media_bytes: u64,
    /// Non-fatal problems with the solution.
    pub warnings: Vec<TargetSizeWarning>,
}

const VERY_LOW_BITRATE_BPS: u32 = 100_000;

impl TargetSizeSolver {
    /// Solve `request` into a video bitrate. A solver still carrying the default overhead
    /// fraction takes its overhead from `request.container`; any other fraction is an explicit
    /// override and applies as set (as does [`TargetSizeSolver::for_container`]).
    pub fn solve(&self, request: &TargetSizeRequest) -> Result<TargetSizeSolution> {
        let overhead_fraction = if self.overhead_fraction == Self::default().overhead_fraction {
            request.container.default_overhead_fraction()
        } else {
            self.overhead_fraction
        };
        self.solve_with_overhead(request, overhead_fraction)
    }

    /// A solver whose overhead fraction is the default for `container`.
    pub fn for_container(container: TargetContainer) -> Self {
        Self { overhead_fraction: container.default_overhead_fraction(), ..Self::default() }
    }

    fn solve_with_overhead(&self, request: &TargetSizeRequest, overhead_fraction: f64) -> Result<TargetSizeSolution> {
        if request.target_bytes == 0 {
            return invalid("target size must be positive".to_string());
        }
        if !request.duration_secs.is_finite() || request.duration_secs <= 0.0 {
            return invalid("duration must be positive".to_string());
        }
        if !(0.0..1.0).contains(&overhead_fraction) {
            return invalid("container overhead fraction must be in 0..1".to_string());
        }
        if !(0.0..1.0).contains(&self.safety_margin_fraction) {
            return invalid("safety margin fraction must be in 0..1".to_string());
        }
        if !self.min_bits_per_pixel_frame.is_finite() || self.min_bits_per_pixel_frame <= 0.0 {
            return invalid("minimum bits per pixel must be positive".to_string());
        }
        let usable_fraction = (1.0 - overhead_fraction) * (1.0 - self.safety_margin_fraction);
        let total_bits = request.target_bytes as f64 * 8.0 * usable_fraction;
        let total_bps = total_bits / request.duration_secs;
        let audio_bps = f64::from(request.audio_bitrate_bps);
        if audio_bps.partial_cmp(&total_bps) != Some(std::cmp::Ordering::Less) {
            return Err(TargetSizeError::AudioExceedsTarget);
        }
        let video_bps_f = total_bps - audio_bps;
        if video_bps_f < 1.0 {
            return Err(TargetSizeError::AudioExceedsTarget);
        }
        // Round the video budget down: the returned bitrate must never spend more than the
        // target allows. A solution whose bitrates cannot be represented exactly in `u32` is
        // invalid rather than silently saturated.
        let video_bps_floor = video_bps_f.floor();
        if video_bps_floor > f64::from(u32::MAX) {
            return invalid("the solved video bitrate exceeds the representable range".to_string());
        }
        let video_bitrate_bps = video_bps_floor as u32;
        let Some(total_bitrate_bps) = video_bitrate_bps.checked_add(request.audio_bitrate_bps) else {
            return invalid("the solved total bitrate exceeds the representable range".to_string());
        };
        let overhead_bps_f = (request.target_bytes as f64 * 8.0 * overhead_fraction / request.duration_secs).round();
        if overhead_bps_f > f64::from(u32::MAX) {
            return invalid("the solved container overhead exceeds the representable range".to_string());
        }
        let overhead_bps = overhead_bps_f as u32;
        let mut warnings = Vec::new();
        if let (Some(w), Some(h)) = (request.width, request.height)
            && w > 0
            && h > 0
        {
            let fps = request.frame_rate.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(30.0);
            let min_f = f64::from(w) * f64::from(h) * fps * self.min_bits_per_pixel_frame;
            let min_adequate_bps = min_f.round() as u32;
            if video_bitrate_bps < min_adequate_bps {
                warnings.push(TargetSizeWarning::TooSmallForResolution { video_bitrate_bps, min_adequate_bps });
            }
        }
        if video_bitrate_bps < VERY_LOW_BITRATE_BPS {
            warnings.push(TargetSizeWarning::VeryLowBitrate { video_bitrate_bps });
        }
        let estimated_media_bytes = ((f64::from(video_bitrate_bps) + audio_bps) * request.duration_secs / 8.0).floor() as u64;
        Ok(TargetSizeSolution {
            video_bitrate_bps,
            audio_bitrate_bps: request.audio_bitrate_bps,
            total_bitrate_bps,
            container_overhead_bps: overhead_bps,
            estimated_media_bytes,
            warnings,
        })
    }
}

impl TargetSizeRequest {
    /// A request with no picture size known.
    pub fn new(target_bytes: u64, duration_secs: f64, audio_bitrate_bps: u32, container: TargetContainer) -> Self {
        Self { target_bytes, duration_secs, audio_bitrate_bps, container, width: None, height: None, frame_rate: None }
    }

    /// Sets the picture size and frame rate (enables the too-small warning).
    pub fn with_picture(mut self, width: u32, height: u32, frame_rate: f64) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self.frame_rate = Some(frame_rate);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(target_bytes: u64, duration_secs: f64, audio_bps: u32) -> TargetSizeRequest {
        TargetSizeRequest::new(target_bytes, duration_secs, audio_bps, TargetContainer::Mp4)
    }

    #[test]
    fn solve_splits_the_target_between_overhead_safety_audio_and_video() {
        // 10 MB target, 100 s, 128 kbit/s audio, MP4 defaults (1% overhead, 2% safety):
        // usable = 10_000_000 * 8 * 0.99 * 0.98 / 100 = 776_160 bit/s total media.
        let s = TargetSizeSolver::default().solve(&req(10_000_000, 100.0, 128_000)).unwrap();
        assert_eq!(s.video_bitrate_bps, 648_160);
        assert_eq!(s.total_bitrate_bps, 776_160);
        assert_eq!(s.container_overhead_bps, 8_000);
        assert!(s.estimated_media_bytes < 10_000_000, "media lands under the target: {}", s.estimated_media_bytes);
        assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    }

    #[test]
    fn solve_without_audio_and_without_margins_spends_the_whole_target() {
        let solver = TargetSizeSolver { overhead_fraction: 0.0, safety_margin_fraction: 0.0, ..TargetSizeSolver::default() };
        let s = solver.solve(&req(1_000_000, 80.0, 0)).unwrap();
        assert_eq!(s.video_bitrate_bps, 100_000);
        assert_eq!(s.container_overhead_bps, 0);
        assert_eq!(s.estimated_media_bytes, 1_000_000);
    }

    #[test]
    fn per_container_defaults_reserve_less_for_matroska() {
        let mp4 = TargetSizeSolver::for_container(TargetContainer::Mp4);
        let mkv = TargetSizeSolver::for_container(TargetContainer::Matroska);
        assert!(mkv.overhead_fraction < mp4.overhead_fraction);
        let r = req(10_000_000, 100.0, 0);
        assert!(mkv.solve(&r).unwrap().video_bitrate_bps > mp4.solve(&r).unwrap().video_bitrate_bps);
    }

    #[test]
    fn too_small_for_the_resolution_warns_with_both_bitrates() {
        // A 1080p30 picture wants ~4.35 Mbit/s at the default floor; 25 MB over 60 s leaves ~3.26.
        let r = req(25_000_000, 60.0, 192_000).with_picture(1920, 1080, 30.0);
        let s = TargetSizeSolver::default().solve(&r).unwrap();
        assert!(
            s.warnings
                .iter()
                .any(|w| matches!(w, TargetSizeWarning::TooSmallForResolution { min_adequate_bps, .. } if *min_adequate_bps > s.video_bitrate_bps)),
            "{:?}",
            s.warnings
        );
        // The same target for a small picture is comfortable.
        let r = req(25_000_000, 60.0, 192_000).with_picture(640, 360, 30.0);
        let s = TargetSizeSolver::default().solve(&r).unwrap();
        assert!(!s.warnings.iter().any(|w| matches!(w, TargetSizeWarning::TooSmallForResolution { .. })), "{:?}", s.warnings);
    }

    #[test]
    fn very_low_bitrates_warn_even_without_a_picture_size() {
        let s = TargetSizeSolver::default().solve(&req(200_000, 100.0, 0)).unwrap();
        assert!(s.video_bitrate_bps < 100_000);
        assert!(s.warnings.iter().any(|w| matches!(w, TargetSizeWarning::VeryLowBitrate { .. })));
    }

    #[test]
    fn audio_that_does_not_fit_is_an_error_not_a_zero_bitrate() {
        assert!(matches!(TargetSizeSolver::default().solve(&req(100_000, 100.0, 128_000)), Err(TargetSizeError::AudioExceedsTarget)));
    }

    #[test]
    fn invalid_requests_are_errors() {
        let solver = TargetSizeSolver::default();
        for r in [req(0, 100.0, 0), req(1_000_000, 0.0, 0), req(1_000_000, -5.0, 0), req(1_000_000, f64::NAN, 0), req(1_000_000, f64::INFINITY, 0)] {
            assert!(solver.solve(&r).is_err(), "{r:?}");
        }
        for bad in [
            TargetSizeSolver { overhead_fraction: 1.0, ..TargetSizeSolver::default() },
            TargetSizeSolver { overhead_fraction: -0.1, ..TargetSizeSolver::default() },
            TargetSizeSolver { safety_margin_fraction: 1.0, ..TargetSizeSolver::default() },
            TargetSizeSolver { safety_margin_fraction: f64::NAN, ..TargetSizeSolver::default() },
            TargetSizeSolver { min_bits_per_pixel_frame: 0.0, ..TargetSizeSolver::default() },
        ] {
            assert!(bad.solve(&req(1_000_000, 100.0, 0)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn default_solver_takes_overhead_from_the_request_container() {
        // 10 MB, 100 s, 128 kbit/s audio: the Matroska default (0.5% overhead, 2% safety)
        // leaves more for video than the MP4 default (1% overhead).
        let solver = TargetSizeSolver::default();
        let mkv = TargetSizeRequest::new(10_000_000, 100.0, 128_000, TargetContainer::Matroska);
        let s = solver.solve(&mkv).unwrap();
        assert_eq!(s.video_bitrate_bps, 652_080);
        assert_eq!(s.container_overhead_bps, 4_000);
        // An explicit (non-default) solver fraction is an override and still applies as set:
        // 2% overhead leaves 80_000_000 * 0.98 * 0.98 / 100 - 128_000 = 640_320 bit/s.
        let explicit = TargetSizeSolver { overhead_fraction: 0.02, ..TargetSizeSolver::default() };
        assert_eq!(explicit.solve(&mkv).unwrap().video_bitrate_bps, 640_320);
    }

    #[test]
    fn video_budget_rounds_down_so_the_estimate_never_exceeds_the_target() {
        let solver = TargetSizeSolver { overhead_fraction: 0.0, safety_margin_fraction: 0.0, ..TargetSizeSolver::default() };
        let s = solver.solve(&req(1_000_000, 299.0, 0)).unwrap();
        assert_eq!(s.video_bitrate_bps, 26_755, "8,000,000 bits over 299 s floors to 26,755 bit/s (rounding would give 26,756 and overshoot)");
        assert!(s.estimated_media_bytes <= 1_000_000, "{}", s.estimated_media_bytes);
    }

    #[test]
    fn unrepresentable_bitrates_are_errors_not_saturated_values() {
        // 600 MB in 1 s solves far past `u32::MAX` bits per second.
        assert!(TargetSizeSolver::default().solve(&req(600_000_000, 1.0, 192_000)).is_err());
    }

    #[test]
    fn longer_and_shorter_exports_scale_the_bitrate_inversely() {
        let solver = TargetSizeSolver::default();
        let short = solver.solve(&req(10_000_000, 50.0, 0)).unwrap();
        let long = solver.solve(&req(10_000_000, 200.0, 0)).unwrap();
        assert!(short.video_bitrate_bps > long.video_bitrate_bps * 3, "{} vs {}", short.video_bitrate_bps, long.video_bitrate_bps);
        assert_eq!(short.estimated_media_bytes, long.estimated_media_bytes);
    }
}
