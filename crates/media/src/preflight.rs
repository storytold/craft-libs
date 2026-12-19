//! Export pre-flight: the checks an export dialog runs before it starts, so problems are found
//! while they are still cheap to fix.
//!
//! [`PreflightCheck`] runs a [`PreflightInput`] (estimated size, free disk space, measured audio
//! peak and loudness, colour descriptions, frame-timing) into a [`PreflightReport`] of
//! [`PreflightIssue`]s at three levels. Errors block an export by default; warnings are shown but
//! do not block. The checks are pure functions of the input — measuring loudness or free disk
//! space is the caller's job (`craft-audio`'s `preflight` module feeds measured peaks in).

/// Severity of a [`PreflightIssue`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PreflightLevel {
    /// Worth knowing; never blocks.
    Info,
    /// Likely a problem; shown, export may proceed.
    Warning,
    /// A problem that will waste the export (no room for the output, audio already clipping,
    /// nothing to export); blocks by default.
    Error,
}

/// Which check produced an issue, so interfaces can label and localize without parsing text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreflightCode {
    /// The estimated output does not fit in the free disk space.
    InsufficientDiskSpace,
    /// The output fits, but leaves little headroom next to it.
    LowDiskHeadroom,
    /// Probing free disk space was not possible, so the fit is unknown.
    DiskSpaceUnknown,
    /// Audio peaks above 0 dBTP: it is already clipping.
    AudioClipping,
    /// Audio peaks close to 0 dBTP: encoding may push it over.
    TruePeakNearCeiling,
    /// Integrated loudness is measurably off the target.
    LoudnessOffTarget,
    /// Source and target colour transfers disagree in kind (SDR vs HDR).
    HdrSdrMismatch,
    /// Source and target primaries disagree.
    PrimariesMismatch,
    /// The source frame rate varies; constant-rate outputs will duplicate or drop frames.
    VariableFrameRateSource,
    /// The estimated output is empty, or the duration is not positive.
    EmptyOutput,
}

/// One pre-flight finding.
#[derive(Clone, Debug, PartialEq)]
pub struct PreflightIssue {
    /// Severity.
    pub level: PreflightLevel,
    /// Which check fired.
    pub code: PreflightCode,
    /// Human-readable detail (measured values included where the check has them).
    pub message: String,
}

impl PreflightIssue {
    fn new(level: PreflightLevel, code: PreflightCode, message: String) -> Self {
        Self { level, code, message }
    }
}

/// The outcome of a pre-flight run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreflightReport {
    /// Every finding, in check order.
    pub issues: Vec<PreflightIssue>,
}

impl PreflightReport {
    /// Whether any issue is an error.
    pub fn has_errors(&self) -> bool {
        self.issues.iter().any(|i| i.level == PreflightLevel::Error)
    }

    /// Whether an export may proceed: no errors.
    pub fn is_exportable(&self) -> bool {
        !self.has_errors()
    }

    /// Number of issues at `level`.
    pub fn count(&self, level: PreflightLevel) -> usize {
        self.issues.iter().filter(|i| i.level == level).count()
    }

    /// Issues with `code`, if the check fired.
    pub fn find(&self, code: PreflightCode) -> Option<&PreflightIssue> {
        self.issues.iter().find(|i| i.code == code)
    }
}

/// Colour transfer kind, for the HDR/SDR check. Built from H.273 codes with
/// [`TransferKind::from_h273`] (16 = PQ, 18 = HLG, the usual SDR codes are SDR).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransferKind {
    /// SDR transfer (BT.709, sRGB, gamma family).
    Sdr,
    /// HDR PQ (SMPTE ST 2084).
    HdrPq,
    /// HDR HLG (ARIB STD-B67).
    HdrHlg,
    /// Unspecified or unrecognised.
    Unknown,
}

impl TransferKind {
    /// Classify an H.273 `transfer_characteristics` code.
    pub fn from_h273(code: u8) -> Self {
        match code {
            16 => TransferKind::HdrPq,
            18 => TransferKind::HdrHlg,
            1 | 4 | 5 | 6 | 7 | 8 | 13 | 14 | 15 => TransferKind::Sdr,
            _ => TransferKind::Unknown,
        }
    }

    /// Whether this is an HDR transfer.
    pub fn is_hdr(self) -> bool {
        matches!(self, TransferKind::HdrPq | TransferKind::HdrHlg)
    }
}

/// Colour primaries kind, for the primaries check. Built from H.273 codes with
/// [`PrimariesKind::from_h273`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrimariesKind {
    /// BT.709 primaries.
    Bt709,
    /// BT.2020 primaries.
    Bt2020,
    /// Display P3 primaries.
    DisplayP3,
    /// Unspecified or unrecognised.
    Unknown,
}

impl PrimariesKind {
    /// Classify an H.273 `colour_primaries` code.
    pub fn from_h273(code: u8) -> Self {
        match code {
            9 => PrimariesKind::Bt2020,
            12 => PrimariesKind::DisplayP3,
            1 => PrimariesKind::Bt709,
            _ => PrimariesKind::Unknown,
        }
    }
}

/// Everything the checks measure. `None` means "not measured": that check stays silent (except
/// disk space, which reports itself unknown) instead of guessing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreflightInput {
    /// Estimated output size in bytes (from the target-size solver or the encoder settings).
    pub estimated_output_bytes: u64,
    /// Free bytes on the output volume; `None` when it could not be probed.
    pub free_disk_bytes: Option<u64>,
    /// Measured peak true-peak level in dBTP, when audio was measured.
    pub peak_true_peak_dbtp: Option<f64>,
    /// Measured gated integrated loudness in LUFS, when audio was measured.
    pub integrated_loudness_lufs: Option<f64>,
    /// Loudness the output should land at, in LUFS (for example -14 or -23), when a target applies.
    pub target_loudness_lufs: Option<f64>,
    /// Colour transfer of the source material.
    pub source_transfer: Option<TransferKind>,
    /// Colour transfer the output will be written with.
    pub target_transfer: Option<TransferKind>,
    /// Colour primaries of the source material.
    pub source_primaries: Option<PrimariesKind>,
    /// Colour primaries the output will be written with.
    pub target_primaries: Option<PrimariesKind>,
    /// Whether the source frame rate varies (a VFR recording).
    pub source_is_vfr: bool,
    /// Output duration in seconds; non-positive means there is nothing to export.
    pub duration_secs: f64,
}

impl PreflightInput {
    /// An input with only the estimate and duration known.
    pub fn new(estimated_output_bytes: u64, duration_secs: f64) -> Self {
        Self { estimated_output_bytes, duration_secs, ..Self::default() }
    }
}

/// The pre-flight checks, with their thresholds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreflightCheck {
    /// Headroom after the output, as a fraction of the estimated size, below which the disk
    /// check warns. `0.10` warns when free space is under 110% of the output.
    pub disk_headroom_fraction: f64,
    /// True-peak level in dBTP above which audio is reported clipping. `0.0` by default.
    pub true_peak_ceiling_dbtp: f64,
    /// True-peak level in dBTP above which (but not over the ceiling) audio is reported near it.
    /// `-1.0` by default.
    pub true_peak_warning_dbtp: f64,
    /// Loudness deviation in LU from the target that is still accepted. `1.0` by default.
    pub loudness_tolerance_lu: f64,
}

impl Default for PreflightCheck {
    fn default() -> Self {
        Self { disk_headroom_fraction: 0.10, true_peak_ceiling_dbtp: 0.0, true_peak_warning_dbtp: -1.0, loudness_tolerance_lu: 1.0 }
    }
}

impl PreflightCheck {
    /// Run every check over `input`.
    pub fn run(&self, input: &PreflightInput) -> PreflightReport {
        let mut issues = Vec::new();
        self.check_output(&mut issues, input);
        self.check_disk(&mut issues, input);
        self.check_audio(&mut issues, input);
        self.check_color(&mut issues, input);
        if input.source_is_vfr {
            issues.push(PreflightIssue::new(
                PreflightLevel::Warning,
                PreflightCode::VariableFrameRateSource,
                "The source has a variable frame rate; a constant-rate output will duplicate or drop frames.".into(),
            ));
        }
        PreflightReport { issues }
    }

    fn check_output(&self, issues: &mut Vec<PreflightIssue>, input: &PreflightInput) {
        if input.estimated_output_bytes == 0 {
            issues.push(PreflightIssue::new(PreflightLevel::Error, PreflightCode::EmptyOutput, "The estimated output size is zero bytes.".into()));
        } else if !input.duration_secs.is_finite() || input.duration_secs <= 0.0 {
            issues.push(PreflightIssue::new(
                PreflightLevel::Error,
                PreflightCode::EmptyOutput,
                "The output duration is not positive; there is nothing to export.".into(),
            ));
        }
    }

    fn check_disk(&self, issues: &mut Vec<PreflightIssue>, input: &PreflightInput) {
        let Some(free) = input.free_disk_bytes else {
            issues.push(PreflightIssue::new(
                PreflightLevel::Info,
                PreflightCode::DiskSpaceUnknown,
                "Free disk space could not be determined; the output size was not checked against it.".into(),
            ));
            return;
        };
        let est = input.estimated_output_bytes;
        if est == 0 {
            return;
        }
        if free < est {
            issues.push(PreflightIssue::new(
                PreflightLevel::Error,
                PreflightCode::InsufficientDiskSpace,
                format!("The output needs about {est} bytes but only {free} bytes are free on the output volume."),
            ));
            return;
        }
        let needed = est as f64 * (1.0 + self.disk_headroom_fraction.max(0.0));
        if (free as f64) < needed {
            issues.push(PreflightIssue::new(
                PreflightLevel::Warning,
                PreflightCode::LowDiskHeadroom,
                format!("The output fits ({est} of {free} free bytes) but leaves little headroom."),
            ));
        }
    }

    fn check_audio(&self, issues: &mut Vec<PreflightIssue>, input: &PreflightInput) {
        if let Some(peak) = input.peak_true_peak_dbtp
            && peak.is_finite()
        {
            if peak > self.true_peak_ceiling_dbtp {
                issues.push(PreflightIssue::new(
                    PreflightLevel::Error,
                    PreflightCode::AudioClipping,
                    format!(
                        "Audio peaks at {peak:.1} dBTP, above the {ceiling:.1} dBTP ceiling: it is clipping.",
                        ceiling = self.true_peak_ceiling_dbtp
                    ),
                ));
            } else if peak > self.true_peak_warning_dbtp {
                issues.push(PreflightIssue::new(
                    PreflightLevel::Warning,
                    PreflightCode::TruePeakNearCeiling,
                    format!(
                        "Audio peaks at {peak:.1} dBTP, close to the {ceiling:.1} dBTP ceiling; encoding may push it over.",
                        ceiling = self.true_peak_ceiling_dbtp
                    ),
                ));
            }
        }
        if let (Some(measured), Some(target)) = (input.integrated_loudness_lufs, input.target_loudness_lufs)
            && measured.is_finite()
            && target.is_finite()
        {
            let deviation = (measured - target).abs();
            if deviation > self.loudness_tolerance_lu.max(0.0) {
                issues.push(PreflightIssue::new(
                    PreflightLevel::Warning,
                    PreflightCode::LoudnessOffTarget,
                    format!("Integrated loudness is {measured:.1} LUFS, {deviation:.1} LU from the {target:.1} LUFS target."),
                ));
            }
        }
    }

    fn check_color(&self, issues: &mut Vec<PreflightIssue>, input: &PreflightInput) {
        let (Some(src), Some(dst)) = (input.source_transfer, input.target_transfer) else {
            // Primaries can still disagree when transfers are unmeasured.
            self.check_primaries(issues, input);
            return;
        };
        if src != TransferKind::Unknown && dst != TransferKind::Unknown && src.is_hdr() != dst.is_hdr() {
            issues.push(PreflightIssue::new(
                PreflightLevel::Warning,
                PreflightCode::HdrSdrMismatch,
                format!("Source transfer is {src:?} but the output transfer is {dst:?}: converting between HDR and SDR needs tone mapping, which changes the picture."),
            ));
        }
        self.check_primaries(issues, input);
    }

    fn check_primaries(&self, issues: &mut Vec<PreflightIssue>, input: &PreflightInput) {
        if let (Some(src), Some(dst)) = (input.source_primaries, input.target_primaries)
            && src != PrimariesKind::Unknown
            && dst != PrimariesKind::Unknown
            && src != dst
        {
            issues.push(PreflightIssue::new(
                PreflightLevel::Warning,
                PreflightCode::PrimariesMismatch,
                format!("Source primaries are {src:?} but the output primaries are {dst:?}: without conversion the colours will shift."),
            ));
        }
    }
}

/// Run the default checks over `input`.
pub fn run_preflight(input: &PreflightInput) -> PreflightReport {
    PreflightCheck::default().run(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean() -> PreflightInput {
        PreflightInput {
            estimated_output_bytes: 10_000_000,
            free_disk_bytes: Some(100_000_000),
            peak_true_peak_dbtp: Some(-3.0),
            integrated_loudness_lufs: Some(-14.0),
            target_loudness_lufs: Some(-14.0),
            duration_secs: 60.0,
            ..PreflightInput::default()
        }
    }

    #[test]
    fn a_clean_export_has_no_errors() {
        let r = run_preflight(&clean());
        assert!(r.is_exportable(), "{:?}", r.issues);
        assert_eq!(r.count(PreflightLevel::Error), 0);
        assert_eq!(r.count(PreflightLevel::Warning), 0, "{:?}", r.issues);
    }

    #[test]
    fn disk_space_is_checked_against_the_estimate() {
        let mut input = clean();
        input.free_disk_bytes = Some(9_999_999);
        let r = run_preflight(&input);
        assert!(r.has_errors());
        assert!(r.find(PreflightCode::InsufficientDiskSpace).is_some());

        // Fits, but under 110% headroom: a warning, not an error.
        input.free_disk_bytes = Some(10_500_000);
        let r = run_preflight(&input);
        assert!(r.is_exportable());
        assert!(r.find(PreflightCode::LowDiskHeadroom).is_some(), "{:?}", r.issues);

        input.free_disk_bytes = None;
        let r = run_preflight(&input);
        assert!(r.is_exportable());
        assert_eq!(r.find(PreflightCode::DiskSpaceUnknown).unwrap().level, PreflightLevel::Info);
    }

    #[test]
    fn clipping_and_near_ceiling_are_distinguished() {
        let mut input = clean();
        input.peak_true_peak_dbtp = Some(0.4);
        let r = run_preflight(&input);
        assert!(r.has_errors(), "{:?}", r.issues);
        assert!(r.find(PreflightCode::AudioClipping).is_some());

        input.peak_true_peak_dbtp = Some(-0.5);
        let r = run_preflight(&input);
        assert!(r.is_exportable());
        assert!(r.find(PreflightCode::TruePeakNearCeiling).is_some());
        assert!(r.find(PreflightCode::AudioClipping).is_none());

        input.peak_true_peak_dbtp = Some(-6.0);
        assert!(run_preflight(&input).find(PreflightCode::TruePeakNearCeiling).is_none());
    }

    #[test]
    fn loudness_deviation_beyond_tolerance_warns() {
        let mut input = clean();
        input.integrated_loudness_lufs = Some(-23.0); // against the -14 target
        let r = run_preflight(&input);
        assert!(r.is_exportable());
        let issue = r.find(PreflightCode::LoudnessOffTarget).unwrap();
        assert_eq!(issue.level, PreflightLevel::Warning);
        assert!(issue.message.contains("-23.0"), "{}", issue.message);

        // Within tolerance (+/- 1 LU by default) is silent, as is an unmeasured loudness.
        input.integrated_loudness_lufs = Some(-14.8);
        assert!(run_preflight(&input).find(PreflightCode::LoudnessOffTarget).is_none());
        input.integrated_loudness_lufs = None;
        assert!(run_preflight(&input).find(PreflightCode::LoudnessOffTarget).is_none());
    }

    #[test]
    fn hdr_sdr_and_primaries_mismatches_warn() {
        let mut input = clean();
        input.source_transfer = Some(TransferKind::HdrPq);
        input.target_transfer = Some(TransferKind::Sdr);
        let r = run_preflight(&input);
        assert!(r.find(PreflightCode::HdrSdrMismatch).is_some(), "{:?}", r.issues);

        input.target_transfer = Some(TransferKind::HdrHlg);
        assert!(run_preflight(&input).find(PreflightCode::HdrSdrMismatch).is_none(), "HDR to HDR is not a mismatch");

        input.source_transfer = Some(TransferKind::Unknown);
        input.target_transfer = Some(TransferKind::Sdr);
        assert!(run_preflight(&input).find(PreflightCode::HdrSdrMismatch).is_none(), "unknown stays silent");

        input.source_primaries = Some(PrimariesKind::Bt2020);
        input.target_primaries = Some(PrimariesKind::Bt709);
        assert!(run_preflight(&input).find(PreflightCode::PrimariesMismatch).is_some());
        input.target_primaries = Some(PrimariesKind::Bt2020);
        assert!(run_preflight(&input).find(PreflightCode::PrimariesMismatch).is_none());
    }

    #[test]
    fn vfr_and_empty_outputs_are_reported() {
        let mut input = clean();
        input.source_is_vfr = true;
        assert!(run_preflight(&input).find(PreflightCode::VariableFrameRateSource).is_some());

        input = clean();
        input.estimated_output_bytes = 0;
        let r = run_preflight(&input);
        assert!(r.has_errors());
        assert!(r.find(PreflightCode::EmptyOutput).is_some());

        input = clean();
        input.duration_secs = 0.0;
        assert!(run_preflight(&input).find(PreflightCode::EmptyOutput).is_some());
        input.duration_secs = f64::NAN;
        assert!(run_preflight(&input).find(PreflightCode::EmptyOutput).is_some());
    }

    #[test]
    fn non_finite_measurements_are_ignored_not_reported_as_clipping() {
        let mut input = clean();
        input.peak_true_peak_dbtp = Some(f64::INFINITY);
        input.integrated_loudness_lufs = Some(f64::NAN);
        let r = run_preflight(&input);
        assert!(r.find(PreflightCode::AudioClipping).is_none(), "{:?}", r.issues);
        assert!(r.find(PreflightCode::LoudnessOffTarget).is_none());
    }

    #[test]
    fn h273_classification() {
        assert_eq!(TransferKind::from_h273(16), TransferKind::HdrPq);
        assert_eq!(TransferKind::from_h273(18), TransferKind::HdrHlg);
        assert_eq!(TransferKind::from_h273(1), TransferKind::Sdr);
        assert_eq!(TransferKind::from_h273(13), TransferKind::Sdr);
        // BT.2020 10-bit / 12-bit transfers are SDR transfers, not PQ/HLG and not unknown.
        assert_eq!(TransferKind::from_h273(14), TransferKind::Sdr);
        assert_eq!(TransferKind::from_h273(15), TransferKind::Sdr);
        assert_eq!(TransferKind::from_h273(2), TransferKind::Unknown);
        assert!(TransferKind::HdrPq.is_hdr());
        assert!(!TransferKind::Sdr.is_hdr());
        assert_eq!(PrimariesKind::from_h273(9), PrimariesKind::Bt2020);
        assert_eq!(PrimariesKind::from_h273(12), PrimariesKind::DisplayP3);
        assert_eq!(PrimariesKind::from_h273(1), PrimariesKind::Bt709);
        assert_eq!(PrimariesKind::from_h273(0), PrimariesKind::Unknown);
    }

    #[test]
    fn custom_thresholds_move_the_lines() {
        let strict_ceiling = PreflightCheck { true_peak_ceiling_dbtp: -1.0, true_peak_warning_dbtp: -3.0, ..PreflightCheck::default() };
        let mut input = clean();
        input.peak_true_peak_dbtp = Some(-0.5);
        assert!(strict_ceiling.run(&input).find(PreflightCode::AudioClipping).is_some());
        assert!(strict_ceiling.run(&input).has_errors());
    }
}
