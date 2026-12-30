use crate::cos::object::Stream;
use crate::filters::Params;

/// What [`Document::open_with_limits`](crate::cos::Document::open_with_limits) reads of a file.
///
/// All fields but [`stream_bytes`](Self::stream_bytes) are totals for the whole file. An app that
/// opens larger files raises them after it has checked the file's size and the free memory. Change
/// the fields it needs and take the rest from [`Default`]:
///
/// ```
/// use craft_pdf::cos::OpenLimits;
///
/// let limits = OpenLimits { xref_rows: 20_000_000, ..OpenLimits::default() };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenLimits {
    /// The most bytes one object stream or cross-reference stream may decode to. The default,
    /// [`MAX_DECODED`](crate::cos::MAX_DECODED), is also the highest value: a larger one counts as
    /// that. A document opened with a lower value is read-only: objects in a larger object stream
    /// read as missing, so the writers refuse to save it
    /// ([`CosError::ReadOnlyLimit`](crate::cos::CosError::ReadOnlyLimit)).
    pub stream_bytes: usize,
    /// The most rows all cross-reference sections of the file may list together, repeated rows
    /// included. A file with more is read from its object headers instead, as one with damaged
    /// cross-reference data is. A hybrid stream named by several sections counts only once, and a
    /// row that a stream lists but does not contain does not count. The default is 8,388,607.
    pub xref_rows: usize,
    /// The most cross-reference rows that are looked up in place. A file with more, up to
    /// [`xref_rows`](Self::xref_rows), opens the same but keeps a map of its objects, which takes
    /// more memory. The default is 2,000,000.
    pub compact_xref_rows: usize,
    /// The most cross-reference sections in the chain reached through `startxref` and `/Prev`.
    /// A hybrid stream (`/XRefStm`) is part of its table's section and does not count separately.
    /// A file with more sections is read from its object headers, and
    /// [`Document::rebuilt_at_limit`](crate::cos::Document::rebuilt_at_limit) is true, as it is past
    /// [`xref_rows`](Self::xref_rows). The next save then writes the whole file, and its signatures
    /// do not hold any more. The default is 10,000.
    pub xref_sections: usize,
    /// The most references that are followed in a file rebuilt from its object headers, to find
    /// which generation of a reused object number the document reaches. If the limit is exceeded,
    /// each reused number keeps the object chosen during the rebuild. The rebuild chooses the last
    /// generation 0 object, or the last object of any generation if there is no generation 0.
    /// When the limit is exceeded,
    /// [`Document::rebuilt_with_unsettled_generations`](crate::cos::Document::rebuilt_with_unsettled_generations)
    /// is true. The default is 2,097,152.
    pub followed_references: usize,
}

impl Default for OpenLimits {
    fn default() -> Self {
        OpenLimits {
            stream_bytes: crate::cos::object::MAX_DECODED,
            // The most indirect objects a document can have (the classic implementation limit, ISO
            // 32000-1 Annex C).
            xref_rows: 8_388_607,
            compact_xref_rows: 2_000_000,
            xref_sections: 10_000,
            followed_references: 1 << 21,
        }
    }
}

impl OpenLimits {
    /// The most rows one subsection of a cross-reference table may list.
    pub(super) fn subsection_rows(&self) -> usize {
        self.xref_rows.max(10_000_000)
    }

    /// The most bytes `stream`, a cross-reference stream with rows of `row` bytes, may decode to:
    /// the rows, and the byte a PNG predictor puts before each of its lines. A line is normally one
    /// row, but `/DecodeParms` can make it shorter. The limit holds for what every filter makes, so
    /// it is never under 64 KiB: the compressed form of a few rows can be longer than they are.
    pub(super) fn xref_stream_bytes(&self, row: usize, stream: &Stream) -> usize {
        let lines = stream.filters().into_iter().filter(|(_, params)| params.predictor >= 10).map(|(_, params)| line_bytes(&params));
        let tags = lines.min().map_or(1, |line| row.div_ceil(line));
        self.xref_rows.saturating_mul(row.saturating_add(tags)).max(64 * 1024).min(self.stream_bytes)
    }

    /// The most rows the compact reader takes, never more than the file may list.
    pub(super) fn compact_rows(&self) -> usize {
        self.compact_xref_rows.min(self.xref_rows)
    }

    /// The most decoded bytes of cross-reference streams the compact reader keeps, 32 a row: a row
    /// takes 24 at most.
    pub(super) fn compact_bytes(&self) -> usize {
        self.compact_rows().saturating_mul(32).max(64 * 1024 * 1024)
    }
}

/// The bytes of one predictor line, without the byte that names its PNG filter (ISO 32000-2
/// Table 8). At least 1, also for values the predictor refuses.
fn line_bytes(params: &Params) -> usize {
    let bits = params.columns.max(1).saturating_mul(params.colors.max(1)).saturating_mul(params.bits_per_component.max(1));
    usize::try_from(bits).unwrap_or(usize::MAX).div_ceil(8)
}
