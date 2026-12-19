//! Read-only variable frame rate (VFR) analysis for a video track: whether its frames are
//! spaced evenly (constant frame rate, CFR) or not, and the rates its spacing implies.
//!
//! [`FrameRateInfo`] is built from frame durations, either directly
//! ([`from_durations_secs`](FrameRateInfo::from_durations_secs),
//! [`from_durations_ticks`](FrameRateInfo::from_durations_ticks)) or as the gaps between
//! successive presentation timestamps
//! ([`from_timestamps_secs`](FrameRateInfo::from_timestamps_secs)). Adapters for the two
//! containers this crate demuxes read a track's samples:
//! [`from_mp4_track`](FrameRateInfo::from_mp4_track) (feature `isobmff`) uses each sample's
//! duration in the track timescale, and
//! [`from_matroska_track`](FrameRateInfo::from_matroska_track) (feature `matroska`) uses the
//! gaps between the track's sorted sample timestamps.
//!
//! Durations are grouped by exact equality: there is no tolerance, so spacings that differ
//! by one tick of a coarse container timescale (millisecond timestamps, for instance) read
//! as more than one distinct duration. Zero, negative and non-finite durations are skipped
//! (they carry no spacing), and with fewer than two usable durations no rate is reported.

#![warn(missing_docs)]

/// The frame-rate picture of one track: whether it is variable, and the rates its frame
/// spacings imply. All rates are in frames per second.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameRateInfo {
    /// True when the usable durations take more than one distinct value, so the track is
    /// not evenly spaced. False when they are all equal, and also when fewer than two are
    /// usable (nothing is known either way).
    pub is_vfr: bool,
    /// Rate of the most common duration, or `None` when fewer than two durations are
    /// usable. Ties go to the shortest duration (the highest rate).
    pub nominal_fps: Option<f64>,
    /// Slowest rate: the reciprocal of the longest duration. `None` like `nominal_fps`.
    pub min_fps: Option<f64>,
    /// Fastest rate: the reciprocal of the shortest duration. `None` like `nominal_fps`.
    pub max_fps: Option<f64>,
    /// How many usable (positive, finite) durations the rates were computed from. For
    /// timestamp-derived analysis this counts the intervals between successive frames, so
    /// it is one less than the frame count. Durations skipped as zero or invalid are not
    /// counted.
    pub frame_count: usize,
    /// How many distinct values the usable durations take. When rates are reported, this is
    /// more than 1 exactly when [`is_vfr`](Self::is_vfr) is true.
    pub distinct_durations: usize,
}

impl FrameRateInfo {
    /// Rates from frame durations in seconds, in any order.
    ///
    /// Durations that are zero, negative or non-finite are skipped: a zero duration says
    /// nothing about spacing and would otherwise read as an infinite rate. With fewer than
    /// two usable durations every rate is `None` and `is_vfr` is false.
    #[must_use]
    pub fn from_durations_secs(durations: &[f64]) -> Self {
        let usable: Vec<f64> = durations.iter().copied().filter(|d| d.is_finite() && *d > 0.0).collect();
        Self::from_usable_secs(usable)
    }

    /// Rates from frame durations in ticks of `ticks_per_second` (a container timescale).
    ///
    /// Equal tick counts are the same duration, whatever the timescale, so rates such as
    /// 30000/1001 come out exact. A zero timescale carries no spacing and reports no rates.
    #[must_use]
    pub fn from_durations_ticks(durations: &[u64], ticks_per_second: u64) -> Self {
        if ticks_per_second == 0 {
            let mut nonzero: Vec<u64> = durations.iter().copied().filter(|d| *d > 0).collect();
            nonzero.sort_unstable();
            nonzero.dedup();
            return Self { frame_count: durations.iter().filter(|d| **d > 0).count(), distinct_durations: nonzero.len(), ..Self::default() };
        }
        let scale = ticks_per_second as f64;
        // Group by the integer tick counts first: converting every duration to f64 up front
        // would merge distinct counts above 2^53 (9007199254740992 and ...93 alike).
        let ticks: Vec<u64> = durations.iter().copied().filter(|d| *d > 0).collect();
        Self::from_usable_ticks(ticks, |d| {
            let fps = 1.0 / (d as f64 / scale);
            fps.is_finite().then_some(fps)
        })
    }

    /// Rates from presentation timestamps in seconds: the durations are the gaps between
    /// successive timestamps, which are sorted first, so the input order does not matter.
    ///
    /// Gaps that are zero (repeated timestamps), negative (impossible after sorting) or
    /// non-finite are skipped, as are non-finite timestamps. Fewer than two usable gaps
    /// report no rates.
    #[must_use]
    pub fn from_timestamps_secs(timestamps: &[f64]) -> Self {
        let mut stamps: Vec<f64> = timestamps.iter().copied().filter(|t| t.is_finite()).collect();
        stamps.sort_by(|a, b| a.total_cmp(b));
        let gaps: Vec<f64> = stamps.windows(2).map(|w| w[1] - w[0]).filter(|g| g.is_finite() && *g > 0.0).collect();
        Self::from_usable_secs(gaps)
    }

    /// Rates from an ISO BMFF (MP4/MOV) track: each sample's `duration`, in the track's
    /// media timescale. Samples with a zero duration are skipped, as elsewhere.
    #[cfg(feature = "isobmff")]
    #[must_use]
    pub fn from_mp4_track(track: &crate::isobmff::Track) -> Self {
        let durations: Vec<u64> = track.samples.iter().map(|s| u64::from(s.duration)).collect();
        Self::from_durations_ticks(&durations, u64::from(track.timescale))
    }

    /// Rates from a Matroska track: the gaps between its samples' presentation timestamps,
    /// sorted. The track timebase is a reduced seconds-per-tick fraction `(num, den)`, so a
    /// gap of `d` ticks lasts `d * num / den` seconds (a rate of `den / (d * num)`).
    /// Repeated timestamps give a zero gap and are skipped. A zero timebase part carries no
    /// spacing and reports no rates.
    #[cfg(feature = "matroska")]
    #[must_use]
    pub fn from_matroska_track(track: &crate::matroska::Track) -> Self {
        let (num, den) = track.timebase;
        if num == 0 || den == 0 {
            return Self::default();
        }
        let mut pts: Vec<i64> = track.samples.iter().map(|s| s.pts).collect();
        pts.sort_unstable();
        let secs_per_tick = num as f64 / den as f64;
        // As in from_durations_ticks, group the integer gaps before any f64 conversion.
        let gaps: Vec<u64> = pts
            .windows(2)
            .filter_map(|w| {
                let delta = i128::from(w[1]) - i128::from(w[0]);
                u64::try_from(delta).ok().filter(|d| *d > 0)
            })
            .collect();
        // frame_count counts the usable gaps, matching the other constructors.
        Self::from_usable_ticks(gaps, |d| {
            let fps = 1.0 / (d as f64 * secs_per_tick);
            fps.is_finite().then_some(fps)
        })
    }

    /// Rates from usable (positive) durations in ticks, already collected. Grouping and
    /// mode selection happen on the integers, so tick counts that would merge as f64
    /// (above 2^53) still count as distinct durations; only the selected shortest,
    /// longest and most common counts are converted, by `rate`, when the FPS values are
    /// computed. Ties for the mode go to the shortest duration, as in
    /// [`from_usable_secs`](Self::from_usable_secs).
    fn from_usable_ticks(mut ticks: Vec<u64>, rate: impl Fn(u64) -> Option<f64>) -> Self {
        ticks.sort_unstable();
        let frame_count = ticks.len();
        let mut distinct_durations = 0usize;
        let mut best_count = 0usize;
        let mut best_ticks = 0u64;
        let mut start = 0usize;
        while start < ticks.len() {
            let duration = ticks[start];
            let mut end = start + 1;
            while end < ticks.len() && ticks[end] == duration {
                end += 1;
            }
            distinct_durations += 1;
            if end - start > best_count {
                best_count = end - start;
                best_ticks = duration;
            }
            start = end;
        }
        if frame_count < 2 {
            return Self { frame_count, distinct_durations, ..Self::default() };
        }
        Self {
            is_vfr: distinct_durations > 1,
            nominal_fps: rate(best_ticks),
            min_fps: rate(ticks[ticks.len() - 1]),
            max_fps: rate(ticks[0]),
            frame_count,
            distinct_durations,
        }
    }

    /// Rates from usable (positive, finite) durations in seconds, already collected.
    fn from_usable_secs(mut usable: Vec<f64>) -> Self {
        usable.sort_by(|a, b| a.total_cmp(b));
        let frame_count = usable.len();
        let mut distinct_durations = 0usize;
        let mut best_count = 0usize;
        let mut best_duration = 0.0f64;
        let mut start = 0usize;
        while start < usable.len() {
            let duration = usable[start];
            let mut end = start + 1;
            while end < usable.len() && usable[end] == duration {
                end += 1;
            }
            distinct_durations += 1;
            // Strictly greater wins, so a tie keeps the shortest duration seen first.
            if end - start > best_count {
                best_count = end - start;
                best_duration = duration;
            }
            start = end;
        }
        if frame_count < 2 {
            return Self { frame_count, distinct_durations, ..Self::default() };
        }
        let rate = |duration: f64| {
            let fps = 1.0 / duration;
            fps.is_finite().then_some(fps)
        };
        Self {
            is_vfr: distinct_durations > 1,
            nominal_fps: rate(best_duration),
            min_fps: rate(usable[usable.len() - 1]),
            max_fps: rate(usable[0]),
            frame_count,
            distinct_durations,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: Option<f64>, want: f64) -> bool {
        actual.is_some_and(|a| (a - want).abs() < 1e-9)
    }

    #[test]
    fn constant_rates_are_not_vfr() {
        // (ticks per second, ticks per frame, frames per second)
        let cases = [
            (2400u64, 100u64, 24.0),
            (2500, 100, 25.0),
            (3000, 100, 30.0),
            (6000, 100, 60.0),
            (30000, 1001, 30000.0 / 1001.0),
            (60000, 1001, 60000.0 / 1001.0),
        ];
        for (timescale, duration, fps) in cases {
            let info = FrameRateInfo::from_durations_ticks(&[duration; 12], timescale);
            assert!(!info.is_vfr, "timescale {timescale}");
            assert!(close(info.nominal_fps, fps), "nominal {:?} for {timescale}/{duration}", info.nominal_fps);
            assert!(close(info.min_fps, fps), "min {:?}", info.min_fps);
            assert!(close(info.max_fps, fps), "max {:?}", info.max_fps);
            assert_eq!(info.frame_count, 12);
            assert_eq!(info.distinct_durations, 1);
        }
    }

    #[test]
    fn tick_counts_above_f64_precision_stay_distinct() {
        // 9007199254740992 and ...93 are the same f64; grouping must happen on the
        // integers (as the docs' exact-equality rule promises), not after conversion.
        let info = FrameRateInfo::from_durations_ticks(&[9_007_199_254_740_992, 9_007_199_254_740_993], 1);
        assert!(info.is_vfr, "{info:?}");
        assert_eq!(info.distinct_durations, 2, "{info:?}");
        assert_eq!(info.frame_count, 2, "{info:?}");
        assert!(info.nominal_fps.is_some_and(|f| f > 0.0), "{info:?}");
    }

    #[test]
    fn uneven_durations_are_vfr_with_the_commonest_rate_as_nominal() {
        // Mostly 1/30 s, some 1/60 s and some 1/24 s, at a 60000 ticks/second timescale.
        let mut durations = vec![2000u64; 10];
        durations.extend([1000; 3]);
        durations.extend([2500; 2]);
        let info = FrameRateInfo::from_durations_ticks(&durations, 60000);
        assert!(info.is_vfr);
        assert!(close(info.nominal_fps, 30.0), "nominal {:?}", info.nominal_fps);
        assert!(close(info.min_fps, 24.0), "min {:?}", info.min_fps);
        assert!(close(info.max_fps, 60.0), "max {:?}", info.max_fps);
        let (min, nominal, max) = (info.min_fps.unwrap_or_default(), info.nominal_fps.unwrap_or_default(), info.max_fps.unwrap_or_default());
        assert!(min < nominal && nominal < max);
        assert_eq!(info.frame_count, 15);
        assert_eq!(info.distinct_durations, 3);
    }

    #[test]
    fn irregular_second_durations_are_vfr() {
        // Phone-like spacing in seconds: a common 1/30 s with shorter and longer gaps.
        let durations = [1.0 / 30.0, 0.021, 1.0 / 30.0, 0.041, 1.0 / 30.0, 1.0 / 60.0, 1.0 / 30.0];
        let info = FrameRateInfo::from_durations_secs(&durations);
        assert!(info.is_vfr);
        assert!(close(info.nominal_fps, 30.0), "nominal {:?}", info.nominal_fps);
        assert_eq!(info.distinct_durations, 4);
        assert_eq!(info.frame_count, durations.len());
    }

    #[test]
    fn too_few_usable_durations_report_no_rates() {
        for info in [
            FrameRateInfo::from_durations_secs(&[]),
            FrameRateInfo::from_durations_secs(&[1.0 / 30.0]),
            FrameRateInfo::from_durations_ticks(&[], 30000),
            FrameRateInfo::from_durations_ticks(&[1001], 30000),
            FrameRateInfo::from_timestamps_secs(&[]),
            FrameRateInfo::from_timestamps_secs(&[12.5]),
        ] {
            assert!(!info.is_vfr, "{info:?}");
            assert_eq!(info.nominal_fps, None, "{info:?}");
            assert_eq!(info.min_fps, None, "{info:?}");
            assert_eq!(info.max_fps, None, "{info:?}");
        }
        assert_eq!(FrameRateInfo::from_durations_secs(&[]).frame_count, 0);
        assert_eq!(FrameRateInfo::from_durations_secs(&[1.0 / 30.0]).frame_count, 1);
        assert_eq!(FrameRateInfo::from_durations_secs(&[1.0 / 30.0]).distinct_durations, 1);
    }

    #[test]
    fn zero_and_invalid_durations_are_skipped() {
        let info = FrameRateInfo::from_durations_secs(&[0.0, 0.04, 0.04, -1.0, f64::NAN, f64::INFINITY, 0.04]);
        assert!(!info.is_vfr);
        assert!(close(info.nominal_fps, 25.0), "nominal {:?}", info.nominal_fps);
        assert_eq!(info.frame_count, 3);
        assert_eq!(info.distinct_durations, 1);

        let info = FrameRateInfo::from_durations_ticks(&[0, 0, 0], 30000);
        assert!(!info.is_vfr);
        assert_eq!(info.nominal_fps, None);
        assert_eq!(info.frame_count, 0);
        assert_eq!(info.distinct_durations, 0);

        // A zero timescale reports no rates but still counts the nonzero durations.
        let info = FrameRateInfo::from_durations_ticks(&[100, 100, 200], 0);
        assert_eq!(info.nominal_fps, None);
        assert_eq!(info.frame_count, 3);
        assert_eq!(info.distinct_durations, 2);
    }

    #[test]
    fn timestamps_sort_and_skip_repeated_stamps() {
        // Out of order, with one repeated stamp: gaps are 0.25, 0.25, 0.125 and 0.25 seconds
        // (binary fractions, so the equal gaps are exactly equal).
        let info = FrameRateInfo::from_timestamps_secs(&[0.875, 0.0, 0.625, 0.5, 0.25, 0.5]);
        assert!(info.is_vfr);
        assert!(close(info.nominal_fps, 4.0), "nominal {:?}", info.nominal_fps);
        assert!(close(info.max_fps, 8.0), "max {:?}", info.max_fps);
        assert_eq!(info.frame_count, 4);
        assert_eq!(info.distinct_durations, 2);
    }

    #[cfg(feature = "isobmff")]
    fn mp4_track(timescale: u32, durations: &[u32]) -> crate::isobmff::Track {
        use crate::isobmff::{AvcConfig, Brand, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
        use std::io::Cursor;
        let entry = SampleEntry::avc(AvcConfig::new(vec![vec![0x67, 0x42, 0, 0x1E]], vec![vec![0x68, 0xCE]], 4), 64, 48);
        let mut writer = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).unwrap();
        let video = writer.add_track(TrackConfig::new(entry, timescale)).unwrap();
        for &duration in durations {
            writer.write_sample(video, WriteSample { data: &[1, 2, 3], duration, composition_offset: 0, is_sync: true }).unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        let file = crate::isobmff::open(bytes.as_slice()).unwrap();
        file.tracks.into_iter().next().unwrap()
    }

    #[cfg(feature = "isobmff")]
    #[test]
    fn mp4_track_adapter_reads_sample_durations() {
        // Even 1001-tick samples at a 30000 ticks/second timescale: constant 29.97 fps.
        let track = mp4_track(30000, &[1001; 8]);
        let info = FrameRateInfo::from_mp4_track(&track);
        assert!(!info.is_vfr, "{info:?}");
        assert!(close(info.nominal_fps, 30000.0 / 1001.0), "nominal {:?}", info.nominal_fps);
        assert_eq!(info.frame_count, 8);

        // Mostly 1001 ticks, some twice and some half as long: variable, nominal still 29.97.
        let mut durations = vec![1001u32; 6];
        durations.extend([2002, 501]);
        let track = mp4_track(30000, &durations);
        let info = FrameRateInfo::from_mp4_track(&track);
        assert!(info.is_vfr, "{info:?}");
        assert!(close(info.nominal_fps, 30000.0 / 1001.0), "nominal {:?}", info.nominal_fps);
        assert!(close(info.min_fps, 30000.0 / 2002.0), "min {:?}", info.min_fps);
        assert!(close(info.max_fps, 30000.0 / 501.0), "max {:?}", info.max_fps);
        assert_eq!(info.frame_count, 8);
        assert_eq!(info.distinct_durations, 3);
    }

    #[cfg(feature = "matroska")]
    fn mkv_track(pts_ms: &[i64]) -> crate::matroska::Track {
        use crate::matroska::{MuxOptions, TrackKind, TrackSpec};
        use std::io::Cursor;
        let mut spec = TrackSpec::new(TrackKind::Video, "V_MJPEG");
        spec.video_size = Some((64, 48));
        let mut writer = crate::matroska::MkvWriter::new(Cursor::new(Vec::new()), vec![spec], MuxOptions::default()).unwrap();
        for &ms in pts_ms {
            writer.write_frame(0, ms * 1_000_000, true, &[1, 2, 3], None).unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        let file = crate::matroska::open(bytes.as_slice()).unwrap();
        file.tracks.into_iter().next().unwrap()
    }

    #[cfg(feature = "matroska")]
    #[test]
    fn matroska_track_adapter_reads_pts_gaps() {
        // Even 33 ms gaps at the writer's millisecond timescale: constant spacing.
        let track = mkv_track(&[0, 33, 66, 99, 132]);
        assert_eq!(track.timebase, (1, 1000), "milliseconds per tick");
        let info = FrameRateInfo::from_matroska_track(&track);
        assert!(!info.is_vfr, "{info:?}");
        assert!(close(info.nominal_fps, 1000.0 / 33.0), "nominal {:?}", info.nominal_fps);
        assert_eq!(info.frame_count, 4, "one gap per pair of frames");

        // Mostly 33 ms gaps, one of 66 ms and one of 17 ms: variable, nominal unchanged.
        let track = mkv_track(&[0, 33, 66, 132, 165, 198, 215]);
        let info = FrameRateInfo::from_matroska_track(&track);
        assert!(info.is_vfr, "{info:?}");
        assert!(close(info.nominal_fps, 1000.0 / 33.0), "nominal {:?}", info.nominal_fps);
        assert!(close(info.min_fps, 1000.0 / 66.0), "min {:?}", info.min_fps);
        assert!(close(info.max_fps, 1000.0 / 17.0), "max {:?}", info.max_fps);
        assert_eq!(info.frame_count, 6);
        assert_eq!(info.distinct_durations, 3);
    }
}
