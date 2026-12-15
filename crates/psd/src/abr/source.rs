//! Incremental ABR reading from a random-access source.

use super::{
    AbrFile, AbrSample, Budget, LegacyBrush, MAX_BRUSHES, MAX_TOTAL_BYTES, PsdError, Result, parse_legacy_brush, parse_samp_entry, read_desc,
    read_phry_bounded,
};
use crate::descriptor::Descriptor;
use crate::patterns::{PatternBudget, PsdPattern, parse_pattern_block_with};
use crate::source::{ReadAt, Source};

/// Memory limits for [`visit_source`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct AbrVisitLimits {
    /// Maximum total encoded bytes staged from `desc`, `patt` and `phry` sections.
    /// This cumulative ceiling must be positive. Exceeding it returns a limit error without
    /// silently dropping metadata. Format-specific descriptor, pattern and folder limits also
    /// apply.
    max_metadata_bytes: usize,
    /// Maximum bytes read into the temporary buffer for one sampled record. This counts the
    /// complete v1/v2 record body or the complete padded v6 entry body, including ABR-local
    /// headers and padding. The outer v6 u32 length is read separately into a fixed stack array.
    /// Oversized sampled records are skipped with a warning.
    max_sample_staging_bytes: usize,
}

impl AbrVisitLimits {
    /// Sets the cumulative metadata and per-record staging ceilings. Both must be positive.
    pub fn new(max_metadata_bytes: usize, max_sample_staging_bytes: usize) -> Result<Self> {
        if max_metadata_bytes == 0 || max_sample_staging_bytes == 0 {
            return Err(PsdError::LimitExceeded("ABR visitor limits must be positive"));
        }
        Ok(Self { max_metadata_bytes, max_sample_staging_bytes })
    }

    /// Returns the cumulative metadata-section ceiling.
    pub const fn max_metadata_bytes(&self) -> usize {
        self.max_metadata_bytes
    }

    /// Returns the maximum staged sampled-record body size.
    pub const fn max_sample_staging_bytes(&self) -> usize {
        self.max_sample_staging_bytes
    }
}

/// One item produced by [`visit_source`]. Sample events own one decoded sample and are emitted
/// in file order. Consumers that need bounded decoded memory should map the sample during the
/// callback and retain only their bounded result, keyed by its stable ID for v6 descriptors that
/// follow the sample section.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AbrVisitEvent {
    /// One v1/v2 brush, including its sampled tip when present.
    LegacyBrush(LegacyBrush),
    /// One v6+ sampled tip in section order.
    Sample(AbrSample),
    /// Brush settings from one `desc` section, in descriptor order.
    Presets(Vec<Descriptor>),
    /// Patterns from one `patt` section.
    Patterns(Vec<PsdPattern>),
    /// The final `phry` hierarchy paired with all parsed presets.
    Folders(Vec<Vec<String>>),
    /// A recoverable issue in file order.
    Warning(String),
}

/// Counts of readable records emitted by [`visit_source`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct AbrVisitSummary {
    /// File version (1, 2, 6…10).
    pub version: u16,
    /// v6+ subversion, or zero for v1/v2.
    pub subversion: u16,
    /// Successfully parsed v1/v2 brushes.
    pub legacy_brushes: usize,
    /// Successfully decoded v6+ samples.
    pub samples: usize,
    /// Presets read from all `desc` sections.
    pub presets: usize,
}

/// Parses an ABR from a seekable source, delivering one decoded sampled record at a time.
///
/// Unlike [`super::parse`], this API does not retain all encoded file bytes or all decoded samples.
/// Metadata sections are staged one at a time, under the caller-supplied cumulative metadata
/// ceiling. One encoded sample record is staged and decoded at a time, under
/// `limits.max_sample_staging_bytes()`. The existing decoded-sample and dimension limits apply.
///
/// The visitor is called in file order. For v6 files, sample events can precede their `desc` and
/// `phry` metadata. A consumer that joins by sample ID may retain bounded mapped tips until the
/// later descriptors arrive. Callback errors stop the read immediately. Cancellation is checked
/// before each section or record and after each bounded read, before parsing or emitting it.
/// Events are provisional until this function returns a successful summary. A consumer should
/// stage mapped results and apply them only after success, because cancellation or a later parse
/// error can occur after earlier events have been delivered.
///
/// The old slice parser remains available for browser and byte-buffer callers.
pub fn visit_source(
    source: &Source,
    limits: AbrVisitLimits,
    mut cancelled: impl FnMut() -> bool,
    mut visit: impl FnMut(AbrVisitEvent) -> Result<()>,
) -> Result<AbrVisitSummary> {
    let mut r = Cursor::new(source, 0, source.len())?;
    check_cancelled(&mut cancelled)?;
    let version = r.u16()?;
    check_cancelled(&mut cancelled)?;
    let (summary, first_warning) = {
        let mut first_warning = None;
        let summary = {
            let mut emit_event = |event: AbrVisitEvent| {
                if let AbrVisitEvent::Warning(text) = &event
                    && first_warning.is_none()
                {
                    first_warning = Some(text.clone());
                }
                visit(event)
            };
            match version {
                1 | 2 => visit_v12(source, r, version, limits, &mut cancelled, &mut emit_event),
                6..=10 => visit_v6(source, r, version, limits, &mut cancelled, &mut emit_event),
                v => Err(PsdError::Unsupported(format!("brush file version {v}"))),
            }?
        };
        (summary, first_warning)
    };
    if summary.legacy_brushes == 0 && summary.samples == 0 && summary.presets == 0 {
        let why = first_warning.map(|text| format!(" ({text})")).unwrap_or_default();
        return Err(PsdError::invalid(format!("the brush file holds no readable brushes{why}")));
    }
    Ok(summary)
}

fn check_cancelled(cancelled: &mut impl FnMut() -> bool) -> Result<()> {
    if cancelled() { Err(PsdError::Cancelled) } else { Ok(()) }
}

fn emit(cancelled: &mut impl FnMut() -> bool, visit: &mut impl FnMut(AbrVisitEvent) -> Result<()>, event: AbrVisitEvent) -> Result<()> {
    check_cancelled(cancelled)?;
    visit(event)
}

fn warning(cancelled: &mut impl FnMut() -> bool, visit: &mut impl FnMut(AbrVisitEvent) -> Result<()>, text: impl Into<String>) -> Result<()> {
    emit(cancelled, visit, AbrVisitEvent::Warning(text.into()))
}

fn visit_v12(
    source: &Source,
    mut r: Cursor<'_>,
    version: u16,
    limits: AbrVisitLimits,
    cancelled: &mut impl FnMut() -> bool,
    visit: &mut impl FnMut(AbrVisitEvent) -> Result<()>,
) -> Result<AbrVisitSummary> {
    let count = r.u16()?;
    check_cancelled(cancelled)?;
    let mut budget = Budget(MAX_TOTAL_BYTES);
    let mut legacy_brushes = 0usize;
    for i in 0..count {
        check_cancelled(cancelled)?;
        if r.left() == 0 {
            warning(cancelled, visit, format!("file ends after {i} of {count} brushes"))?;
            break;
        }
        let ty = r.u16()?;
        check_cancelled(cancelled)?;
        let len = u64::from(r.u32()?);
        check_cancelled(cancelled)?;
        let record_start = r.offset();
        if len > r.left() {
            warning(cancelled, visit, format!("brush {}: truncated", i + 1))?;
            break;
        }
        let parsed = match ty {
            1 => {
                // Computed records consume only their fixed 14-byte prefix in the slice parser.
                let bytes = source.read_vec(record_start, len.min(14))?;
                check_cancelled(cancelled)?;
                parse_legacy_brush(ty, version, &bytes, &mut budget)
            }
            2 => {
                if len > u64::try_from(limits.max_sample_staging_bytes).unwrap_or(u64::MAX) {
                    Err(PsdError::LimitExceeded("ABR sampled brush exceeds the caller's staging limit"))
                } else {
                    let bytes = source.read_vec(record_start, len)?;
                    check_cancelled(cancelled)?;
                    parse_legacy_brush(ty, version, &bytes, &mut budget)
                }
            }
            other => {
                r.skip(len)?;
                warning(cancelled, visit, format!("brush {}: unknown brush type {other} skipped", i + 1))?;
                continue;
            }
        };
        r.skip(len)?;
        match parsed {
            Ok(Some(brush)) => {
                legacy_brushes += 1;
                emit(cancelled, visit, AbrVisitEvent::LegacyBrush(brush))?;
            }
            Ok(None) => {}
            Err(PsdError::LimitExceeded(m)) if m.contains("MAX_TOTAL_BYTES") => return Err(PsdError::LimitExceeded(m)),
            Err(e) => warning(cancelled, visit, format!("brush {}: {e}; skipped", i + 1))?,
        }
    }
    Ok(AbrVisitSummary { version, subversion: 0, legacy_brushes, samples: 0, presets: 0 })
}

fn visit_v6(
    source: &Source,
    mut r: Cursor<'_>,
    version: u16,
    limits: AbrVisitLimits,
    cancelled: &mut impl FnMut() -> bool,
    visit: &mut impl FnMut(AbrVisitEvent) -> Result<()>,
) -> Result<AbrVisitSummary> {
    let subversion = r.u16()?;
    check_cancelled(cancelled)?;
    if !matches!(subversion, 1 | 2) {
        return Err(PsdError::Unsupported(format!("brush file subversion {subversion}")));
    }
    let mut summary = AbrVisitSummary { version, subversion, legacy_brushes: 0, samples: 0, presets: 0 };
    let mut budget = Budget(MAX_TOTAL_BYTES);
    let mut patterns = PatternBudget::default();
    let mut metadata_left = limits.max_metadata_bytes;
    let mut hierarchy: Option<Vec<u8>> = None;

    while r.left() >= 12 {
        check_cancelled(cancelled)?;
        let sig = r.arr::<4>()?;
        check_cancelled(cancelled)?;
        if &sig != b"8BIM" {
            warning(cancelled, visit, format!("unexpected data at offset {} ignored", r.offset() - 4))?;
            break;
        }
        let key = r.arr::<4>()?;
        let len = u64::from(r.u32()?);
        check_cancelled(cancelled)?;
        let data_start = r.offset();
        let actual_len = len.min(r.left());
        let truncated = actual_len < len;
        if truncated {
            warning(cancelled, visit, format!("section {} truncated", String::from_utf8_lossy(&key)))?;
        }

        match &key {
            b"samp" => {
                visit_samp(source, data_start, actual_len, subversion, limits, &mut summary, &mut budget, cancelled, visit)?;
            }
            b"patt" => {
                let data = read_metadata(source, data_start, actual_len, &mut metadata_left)?;
                check_cancelled(cancelled)?;
                let limit = u64::try_from(budget.0).unwrap_or(u64::MAX);
                patterns.cap_decoded_to(limit);
                let left = patterns.decoded_left();
                let parsed = parse_pattern_block_with(&data, &mut patterns);
                check_cancelled(cancelled)?;
                let spent = usize::try_from(left.saturating_sub(patterns.decoded_left())).unwrap_or(usize::MAX);
                budget.spend(spent)?;
                match parsed {
                    Ok(items) if !items.is_empty() => emit(cancelled, visit, AbrVisitEvent::Patterns(items))?,
                    Ok(_) => {}
                    Err(e) => warning(cancelled, visit, format!("embedded patterns unreadable: {e}"))?,
                }
            }
            b"desc" => {
                let data = read_metadata(source, data_start, actual_len, &mut metadata_left)?;
                check_cancelled(cancelled)?;
                let mut out = AbrFile::default();
                read_desc(&data, &mut out);
                check_cancelled(cancelled)?;
                for text in out.warnings {
                    warning(cancelled, visit, text)?;
                }
                if !out.presets.is_empty() {
                    summary.presets = summary.presets.saturating_add(out.presets.len());
                    emit(cancelled, visit, AbrVisitEvent::Presets(out.presets))?;
                }
            }
            b"phry" => {
                hierarchy = Some(read_metadata(source, data_start, actual_len, &mut metadata_left)?);
            }
            b"lPdc" => {}
            k => warning(cancelled, visit, format!("section {} ignored", String::from_utf8_lossy(k)))?,
        }

        r.skip(actual_len)?;
        if truncated {
            break;
        }
        let pad = (4 - len % 4) % 4;
        if pad > 0 {
            let current = r.peek::<4>()?;
            let after_pad = r.peek_at::<4>(pad)?;
            if current != Some(*b"8BIM") && after_pad == Some(*b"8BIM") {
                r.skip(pad)?;
            }
        }
        check_cancelled(cancelled)?;
    }

    if let Some(data) = hierarchy {
        let mut warnings = Vec::new();
        let folders = read_phry_bounded(&data, summary.presets, summary.presets, std::mem::size_of::<String>(), &mut warnings);
        check_cancelled(cancelled)?;
        for text in warnings {
            warning(cancelled, visit, text)?;
        }
        if let Some(folders) = folders.filter(|folders| folders.iter().any(|folder| !folder.is_empty())) {
            emit(cancelled, visit, AbrVisitEvent::Folders(folders))?;
        }
    }
    Ok(summary)
}

fn read_metadata(source: &Source, offset: u64, len: u64, remaining: &mut usize) -> Result<Vec<u8>> {
    let n = usize::try_from(len).map_err(|_| PsdError::LimitExceeded("ABR metadata exceeds caller-supplied budget"))?;
    *remaining = remaining.checked_sub(n).ok_or(PsdError::LimitExceeded("ABR metadata exceeds caller-supplied budget"))?;
    source.read_vec(offset, len)
}

fn visit_samp(
    source: &Source,
    offset: u64,
    len: u64,
    subversion: u16,
    limits: AbrVisitLimits,
    summary: &mut AbrVisitSummary,
    budget: &mut Budget,
    cancelled: &mut impl FnMut() -> bool,
    visit: &mut impl FnMut(AbrVisitEvent) -> Result<()>,
) -> Result<()> {
    let mut r = Cursor::new(source, offset, len)?;
    while r.left() >= 4 {
        check_cancelled(cancelled)?;
        if summary.samples >= MAX_BRUSHES {
            warning(cancelled, visit, "too many sampled tips; the rest were skipped")?;
            break;
        }
        let body_len = u64::from(r.u32()?);
        check_cancelled(cancelled)?;
        if body_len == 0 {
            break;
        }
        let padded = body_len.checked_add(3).ok_or(PsdError::LimitExceeded("abr sample length"))? & !3;
        let actual = padded.min(r.left());
        if actual < body_len {
            warning(cancelled, visit, format!("sampled tip {}: truncated", summary.samples + 1))?;
            break;
        }
        if actual > u64::try_from(limits.max_sample_staging_bytes).unwrap_or(u64::MAX) {
            warning(
                cancelled,
                visit,
                format!("sampled tip {}: limit exceeded: ABR sampled tip exceeds the caller's staging limit; skipped", summary.samples + 1),
            )?;
            r.skip(actual)?;
            continue;
        }
        let body = source.read_vec(r.offset(), actual)?;
        check_cancelled(cancelled)?;
        let parsed = parse_samp_entry(&body, subversion, budget);
        r.skip(actual)?;
        match parsed {
            Ok(sample) => {
                summary.samples += 1;
                emit(cancelled, visit, AbrVisitEvent::Sample(sample))?;
            }
            Err(PsdError::LimitExceeded(m)) if m.contains("MAX_TOTAL_BYTES") => return Err(PsdError::LimitExceeded(m)),
            Err(e) => warning(cancelled, visit, format!("sampled tip {}: {e}; skipped", summary.samples + 1))?,
        }
    }
    Ok(())
}

struct Cursor<'a> {
    source: &'a Source,
    start: u64,
    len: u64,
    pos: u64,
}

impl<'a> Cursor<'a> {
    fn new(source: &'a Source, start: u64, len: u64) -> Result<Self> {
        if start.checked_add(len).is_none_or(|end| end > source.len()) {
            return Err(PsdError::UnexpectedEof {
                offset: usize::try_from(start).unwrap_or(usize::MAX),
                needed: usize::try_from(len).unwrap_or(usize::MAX),
            });
        }
        Ok(Self { source, start, len, pos: 0 })
    }

    fn left(&self) -> u64 {
        self.len.saturating_sub(self.pos)
    }

    fn offset(&self) -> u64 {
        self.start.saturating_add(self.pos)
    }

    fn read_vec(&mut self, len: u64) -> Result<Vec<u8>> {
        if len > self.left() {
            return Err(PsdError::UnexpectedEof {
                offset: usize::try_from(self.offset()).unwrap_or(usize::MAX),
                needed: usize::try_from(len - self.left()).unwrap_or(usize::MAX),
            });
        }
        let bytes = self.source.read_vec(self.offset(), len)?;
        self.pos = self.pos.checked_add(len).ok_or(PsdError::LimitExceeded("abr offset overflow"))?;
        Ok(bytes)
    }

    fn arr<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut out = [0; N];
        let len = N as u64;
        if len > self.left() {
            return Err(PsdError::UnexpectedEof {
                offset: usize::try_from(self.offset()).unwrap_or(usize::MAX),
                needed: usize::try_from(len - self.left()).unwrap_or(usize::MAX),
            });
        }
        ReadAt::read_at(self.source.get(), self.offset(), &mut out)?;
        self.pos = self.pos.checked_add(len).ok_or(PsdError::LimitExceeded("abr offset overflow"))?;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.arr()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.arr()?))
    }

    fn skip(&mut self, len: u64) -> Result<()> {
        if len > self.left() {
            return Err(PsdError::UnexpectedEof {
                offset: usize::try_from(self.offset()).unwrap_or(usize::MAX),
                needed: usize::try_from(len - self.left()).unwrap_or(usize::MAX),
            });
        }
        self.pos = self.pos.checked_add(len).ok_or(PsdError::LimitExceeded("abr offset overflow"))?;
        Ok(())
    }

    fn peek<const N: usize>(&self) -> Result<Option<[u8; N]>> {
        self.peek_at(0)
    }

    fn peek_at<const N: usize>(&self, offset: u64) -> Result<Option<[u8; N]>> {
        let Some(at) = self.offset().checked_add(offset) else {
            return Ok(None);
        };
        let Some(end) = at.checked_add(N as u64) else {
            return Ok(None);
        };
        if end > self.source.len() {
            return Ok(None);
        }
        let mut bytes = [0; N];
        ReadAt::read_at(self.source.get(), at, &mut bytes)?;
        Ok(Some(bytes))
    }
}
