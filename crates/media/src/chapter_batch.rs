//! Batch export by chapters: named markers become export ranges with safe file names, plus the
//! timestamp list for a video description.
//!
//! [`ChapterBatchPlanner`] takes markers (a name at a start time, in the caller's ticks — the
//! movie timescale of an MP4 chapter list, for example) and a total duration, and produces a
//! [`ChapterBatchPlan`]:
//!
//! - one [`BatchRange`] per marker, from its start to the next marker (or the end), with a
//!   sanitized, numbered file name (`01_Intro`, `02_Main_Code`, …): the number prefix keeps the
//!   batch unique even when markers share a name, so a batch never overwrites itself;
//! - a formatted timestamp list (`00:00 Intro`, `02:15 Review`), switching to `HH:MM:SS` for
//!   every line when the program runs an hour or longer, ready to paste into a description.
//!
//! Markers may start anywhere (a first marker after zero simply leaves the head unexported);
//! input order does not matter, but two markers at the same time are an error. Marker names are
//! single-line labels: a name containing a line break is rejected, so every range produces
//! exactly one timestamp line.

use std::fmt;

/// One named marker: a chapter start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterMarker {
    /// Marker name as the user wrote it (used verbatim in the timestamp list).
    pub name: String,
    /// Start time in ticks of the planner's timescale.
    pub start_ticks: u64,
}

impl ChapterMarker {
    /// A marker called `name` at `start_ticks`.
    pub fn new(name: impl Into<String>, start_ticks: u64) -> Self {
        Self { name: name.into(), start_ticks }
    }
}

/// One export range of a batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchRange {
    /// 1-based position in the batch.
    pub number: usize,
    /// The marker's name as written.
    pub name: String,
    /// Sanitized, numbered file name stem (no extension): `01_Intro`.
    pub file_name: String,
    /// Range start in ticks (inclusive).
    pub start_ticks: u64,
    /// Range end in ticks (exclusive; the next marker's start, or the total duration).
    pub end_ticks: u64,
}

/// The result of planning a batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterBatchPlan {
    ranges: Vec<BatchRange>,
    total_ticks: u64,
    timescale: u32,
}

impl ChapterBatchPlan {
    /// The export ranges, in order.
    pub fn ranges(&self) -> &[BatchRange] {
        &self.ranges
    }

    /// Total duration in ticks.
    pub fn total_ticks(&self) -> u64 {
        self.total_ticks
    }

    /// Ticks per second the plan was made in.
    pub fn timescale(&self) -> u32 {
        self.timescale
    }

    /// Whether timestamps need the hour field (program of an hour or longer).
    pub fn uses_hours(&self) -> bool {
        self.total_ticks >= u64::from(self.timescale).saturating_mul(3600)
    }

    /// One `HH:MM:SS`/`MM:SS` line per range: `00:00 Intro`, `02:15 Review`. Hours appear on
    /// every line when the program is an hour or longer. Sub-second parts are truncated.
    pub fn timestamps_text(&self) -> String {
        let hours = self.uses_hours();
        self.ranges.iter().map(|r| format!("{} {}", format_timestamp(r.start_ticks, self.timescale, hours), r.name)).collect::<Vec<_>>().join("\n")
    }
}

/// Format one tick position as `MM:SS`, or `HH:MM:SS` when `hours` is set.
pub fn format_timestamp(ticks: u64, timescale: u32, hours: bool) -> String {
    let secs = if timescale == 0 { 0 } else { ticks / u64::from(timescale) };
    if hours { format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60) } else { format!("{:02}:{:02}", secs / 60, secs % 60) }
}

/// Batch planning errors.
#[derive(Debug)]
pub enum Error {
    /// A marker list, timescale or duration is unusable.
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Invalid(s) => write!(f, "invalid chapter batch: {s}"),
        }
    }
}

impl std::error::Error for Error {}

/// Result alias for this module.
pub type Result<T> = std::result::Result<T, Error>;

fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}

/// Builds batch plans from markers. Stateless.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChapterBatchPlanner;

impl ChapterBatchPlanner {
    /// Plan a batch: `markers` at `timescale` ticks per second over a program of
    /// `total_ticks`. Markers are sorted by start; each range ends at the next marker or at
    /// `total_ticks`.
    pub fn plan(&self, markers: &[ChapterMarker], total_ticks: u64, timescale: u32) -> Result<ChapterBatchPlan> {
        if timescale == 0 {
            return invalid("timescale must be positive".to_string());
        }
        if total_ticks == 0 {
            return invalid("total duration must be positive".to_string());
        }
        if markers.is_empty() {
            return invalid("at least one marker is required".to_string());
        }
        for m in markers {
            if m.name.trim().is_empty() {
                return invalid("a marker name is empty".to_string());
            }
            if m.name.contains(['\n', '\r']) {
                return invalid(format!("marker name {:?} contains a line break", m.name));
            }
            if m.start_ticks >= total_ticks {
                return invalid(format!("marker {:?} starts at or past the end of the program", m.name));
            }
        }
        let mut sorted: Vec<&ChapterMarker> = markers.iter().collect();
        sorted.sort_by_key(|m| m.start_ticks);
        for w in sorted.windows(2) {
            if w[1].start_ticks == w[0].start_ticks {
                return invalid(format!("markers {:?} and {:?} start at the same time", w[0].name, w[1].name));
            }
        }
        let width = number_width(sorted.len());
        let mut ranges = Vec::with_capacity(sorted.len());
        for (i, m) in sorted.iter().enumerate() {
            let end = sorted.get(i + 1).map_or(total_ticks, |next| next.start_ticks);
            // The number prefix makes every name in the batch unique, even when two markers
            // share a name (or sanitize to the same stem). The title is bounded so the
            // completed stem leaves room for the prefix, an extension and a collision
            // suffix inside a 255-byte component.
            let number = i + 1;
            let prefix = format!("{number:0width$}_", width = width);
            let title = sanitize_component(&m.name);
            let title = truncate_title(&title, MAX_FILE_STEM_BYTES.saturating_sub(prefix.len()));
            let file_name = if title.is_empty() { prefix.trim_end_matches('_').to_string() } else { format!("{prefix}{title}") };
            ranges.push(BatchRange { number, name: m.name.trim().to_string(), file_name, start_ticks: m.start_ticks, end_ticks: end });
        }
        Ok(ChapterBatchPlan { ranges, total_ticks, timescale })
    }
}

/// Longest file-name stem the planner emits (`BatchRange::file_name`, without an extension):
/// the number prefix, a downstream extension and a collision suffix must also fit the 255-byte
/// component limit.
const MAX_FILE_STEM_BYTES: usize = 200;

fn number_width(count: usize) -> usize {
    let digits = count.to_string().len();
    digits.max(2)
}

/// `s` cut to at most `max_bytes`, ending on a char boundary and without the trailing
/// characters Windows rejects at the end of a file-name component.
fn truncate_title(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.get(..cut).unwrap_or("").trim_end_matches(['.', ' ', '_'])
}

/// One file-name component: illegal characters and separators become `_`, edge dots/spaces are
/// trimmed, and an empty result becomes `Untitled`.
fn sanitize_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20 {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    let trimmed = out.trim_matches(['.', ' ', '_']);
    // A trailing underscore from trimmed punctuation also goes (names read better without it),
    // but a name that was only punctuation must not vanish.
    let trimmed = trimmed.trim_end_matches('_');
    if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_alphanumeric()) { "Untitled".to_string() } else { trimmed.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(name: &str, secs: u64) -> ChapterMarker {
        // Timescale 1000 ticks/sec in the tests unless stated otherwise.
        ChapterMarker::new(name, secs * 1000)
    }

    #[test]
    fn ranges_and_timestamps_from_zero() {
        let plan = ChapterBatchPlanner.plan(&[marker("Intro", 0), marker("Main", 135), marker("Outro", 400)], 600_000, 1000).unwrap();
        let names: Vec<&str> = plan.ranges().iter().map(|r| r.file_name.as_str()).collect();
        assert_eq!(names, ["01_Intro", "02_Main", "03_Outro"]);
        assert_eq!(plan.ranges()[1].end_ticks, 400_000);
        assert_eq!(plan.ranges()[2].end_ticks, 600_000, "the last range runs to the total");
        assert_eq!(plan.timestamps_text(), "00:00 Intro\n02:15 Main\n06:40 Outro");
        assert!(!plan.uses_hours());
    }

    #[test]
    fn markers_may_start_late_and_out_of_order() {
        // Nothing says the first marker is at zero; input order is irrelevant.
        let plan = ChapterBatchPlanner.plan(&[marker("Review", 135), marker("Intro", 30)], 300_000, 1000).unwrap();
        assert_eq!(plan.ranges()[0].start_ticks, 30_000);
        assert_eq!(plan.ranges()[0].file_name, "01_Intro");
        assert_eq!(plan.timestamps_text(), "00:30 Intro\n02:15 Review");
    }

    #[test]
    fn hour_long_programs_use_hours_on_every_line() {
        let plan = ChapterBatchPlanner.plan(&[marker("Cold open", 0), marker("Deep dive", 3700)], 7_200_000, 1000).unwrap();
        assert!(plan.uses_hours());
        assert_eq!(plan.timestamps_text(), "00:00:00 Cold open\n01:01:40 Deep dive");
        // Just under an hour by total duration stays MM:SS.
        let plan = ChapterBatchPlanner.plan(&[marker("A", 0), marker("B", 3599)], 3_599_999, 1000).unwrap();
        assert!(!plan.uses_hours());
        assert_eq!(plan.timestamps_text(), "00:00 A\n59:59 B");
        // Exactly one hour flips the format.
        let plan = ChapterBatchPlanner.plan(&[marker("A", 0), marker("B", 1800)], 3_600_000, 1000).unwrap();
        assert!(plan.uses_hours());
    }

    #[test]
    fn names_are_sanitized_and_duplicates_disambiguated() {
        let plan = ChapterBatchPlanner
            .plan(
                &[marker("Main: Part 1?", 0), marker("Main: Part 1?", 60), marker("../../evil", 120), marker("!!!", 180), marker("  Spaces  ", 240)],
                300_000,
                1000,
            )
            .unwrap();
        let names: Vec<&str> = plan.ranges().iter().map(|r| r.file_name.as_str()).collect();
        assert_eq!(names, ["01_Main_ Part 1", "02_Main_ Part 1", "03_evil", "04_Untitled", "05_Spaces"], "{names:?}");
        assert_eq!(names.iter().collect::<std::collections::HashSet<_>>().len(), names.len(), "numbering keeps duplicate names unique: {names:?}");
        // The timestamp list keeps the author's names.
        assert!(plan.timestamps_text().contains("Main: Part 1?"));
    }

    #[test]
    fn invalid_inputs_are_errors() {
        let planner = ChapterBatchPlanner;
        assert!(planner.plan(&[], 1000, 1000).is_err(), "no markers");
        assert!(planner.plan(&[marker("A", 0)], 0, 1000).is_err(), "zero total");
        assert!(planner.plan(&[marker("A", 0)], 1000, 0).is_err(), "zero timescale");
        assert!(planner.plan(&[marker("", 0)], 1000, 1000).is_err(), "empty name");
        assert!(planner.plan(&[marker("  ", 0)], 1000, 1000).is_err(), "blank name");
        assert!(planner.plan(&[marker("A", 0), marker("B", 0)], 1000, 1000).is_err(), "duplicate start");
        assert!(planner.plan(&[marker("Intro\n00:30 Injected", 0)], 5000, 1000).is_err(), "name with a line break would forge a timestamp line");
        assert!(planner.plan(&[marker("Intro\rNext", 0)], 5000, 1000).is_err(), "name with a carriage return");
        assert!(planner.plan(&[marker("A", 5)], 5000, 1000).is_err(), "marker at the very end");
        assert!(planner.plan(&[marker("A", 6)], 5000, 1000).is_err(), "marker past the end");
    }

    #[test]
    fn numbering_widens_past_ninety_nine() {
        let markers: Vec<ChapterMarker> = (0..105u64).map(|i| ChapterMarker::new(format!("M{i}"), i * 1000)).collect();
        let plan = ChapterBatchPlanner.plan(&markers, 200_000, 1000).unwrap();
        assert_eq!(plan.ranges()[0].file_name, "001_M0");
        assert_eq!(plan.ranges()[104].file_name, "105_M104");
    }

    #[test]
    fn long_unicode_marker_titles_are_bounded_for_file_names_but_kept_for_display() {
        // 120 CJK characters: 360 bytes, well past the stem budget.
        let long = "章".repeat(120);
        let plan = ChapterBatchPlanner.plan(&[ChapterMarker::new(&long, 0), ChapterMarker::new(format!("{long}続"), 1000)], 5_000, 1000).unwrap();
        for r in plan.ranges() {
            assert!(r.file_name.len() <= 200, "{} bytes: {}", r.file_name.len(), r.file_name);
            assert!(r.file_name.is_char_boundary(r.file_name.len()));
            assert!(r.file_name.starts_with(&format!("{:02}_", r.number)), "{}", r.file_name);
            assert!(r.file_name.len() > 3, "the title is cut, not dropped: {}", r.file_name);
        }
        // The display label is the marker's own name, uncut.
        assert_eq!(plan.ranges()[0].name, long);
        assert_eq!(plan.ranges()[1].name, format!("{long}続"));
        // The number prefix keeps even identically-truncated titles unique.
        assert_ne!(plan.ranges()[0].file_name, plan.ranges()[1].file_name);
    }

    #[test]
    fn subsecond_starts_truncate_in_timestamps_but_keep_their_range() {
        let plan = ChapterBatchPlanner.plan(&[ChapterMarker::new("A", 0), ChapterMarker::new("B", 61_999)], 120_000, 1000).unwrap();
        assert_eq!(plan.ranges()[1].start_ticks, 61_999);
        assert_eq!(plan.timestamps_text(), "00:00 A\n01:01 B");
        assert_eq!(format_timestamp(61_999, 1000, false), "01:01");
        assert_eq!(format_timestamp(61_999, 1000, true), "00:01:01");
        assert_eq!(format_timestamp(0, 0, false), "00:00", "a zero timescale formats as zero, never divides");
    }

    #[test]
    fn other_timescales_work_the_same() {
        // 25 fps movie timescale: marker at frame 50 = 2 seconds.
        let plan = ChapterBatchPlanner.plan(&[ChapterMarker::new("In", 0), ChapterMarker::new("Next", 50)], 250, 25).unwrap();
        assert_eq!(plan.timestamps_text(), "00:00 In\n00:02 Next");
        assert_eq!(plan.ranges()[0].end_ticks, 50);
    }
}
