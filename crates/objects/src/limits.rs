//! The bounds a decode checks, so a hostile or broken payload fails instead of exhausting memory.

pub use craft_document_bundle::ReadLimits;

/// Payload limits checked while decoding and encoding. Over a limit, decoding fails with
/// [`crate::Error::Limit`], and a paste falls through to the next flavour; encoding fails the same
/// way, so a copy leaves out a payload its readers would refuse and offers its other flavours.
///
/// Later versions add limits, so the struct is built from [`Limits::DEFAULT`] with the fields to
/// change set on a copy:
///
/// ```
/// let mut limits = craft_objects::Limits::DEFAULT;
/// limits.nodes = 10_000;
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// Most nodes, counting every node in the payload, fallback nodes included.
    pub nodes: usize,
    /// Most groups and fallbacks a node may sit inside. A top-level node has depth 0.
    pub depth: usize,
    /// Most anchors, over every path and clipping path.
    pub anchors: usize,
    /// Most embedded files.
    pub assets: usize,
    /// Most UTF-8 bytes of text, over every story.
    pub text_bytes: usize,
    /// Most text runs and paragraphs, together, over every story.
    pub runs: usize,
    /// Most table cells, over every table, covered cells included.
    pub cells: usize,
    /// Most bytes of memory the payload's lists and maps take as they are read. A list counts the
    /// room it has, as it grows from empty: four elements at its first, then twice as many each time
    /// it fills. A map counts a B-tree node (eleven entries and the node's links) for its first
    /// entry and every fifth after it, at least what it takes. A part of the JSON read into a buffer
    /// and then converted counts until it is converted. It bounds every list, whatever it holds, and
    /// is checked while the JSON is read, so a payload over it is refused before the list that goes
    /// over is built.
    pub decoded_bytes: usize,
    /// The bundle's limits on JSON size, asset size and total expansion.
    pub bundle: ReadLimits,
}

impl Limits {
    /// The format's limits. The bundle limits are sized to a clipboard payload: 128 MiB of JSON,
    /// 1 GiB expanded for one compressed asset (a stored asset is bounded by the archive's size
    /// instead), and the archive's size plus 1 GiB read from all its members together. At about 60
    /// bytes per anchor the JSON limit holds some 2,000,000 anchors, so for the largest payloads it
    /// is reached before the anchor limit. The 1 GiB of decoded lists and maps holds about 450,000
    /// paths with one subpath, fill and stroke each (about 2.3 KB apiece, so about as many as the
    /// JSON limit holds), or as many table cells with a story of one short paragraph (about 2.4 KB).
    pub const DEFAULT: Self = Self {
        nodes: 1_000_000,
        depth: 64,
        anchors: 10_000_000,
        assets: 10_000,
        text_bytes: 64 << 20,
        runs: 1_000_000,
        cells: 1_000_000,
        decoded_bytes: 1 << 30,
        bundle: ReadLimits { json_bytes: 128 << 20, compressed_asset_bytes: 1 << 30, expansion_bytes: 1 << 30 },
    };
}

impl Default for Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Which of the [`Limits`] a payload went over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Limit {
    /// [`Limits::nodes`].
    Nodes,
    /// [`Limits::depth`].
    Depth,
    /// [`Limits::anchors`].
    Anchors,
    /// [`Limits::assets`].
    Assets,
    /// [`Limits::text_bytes`].
    TextBytes,
    /// [`Limits::runs`].
    Runs,
    /// [`Limits::cells`].
    Cells,
    /// [`Limits::decoded_bytes`].
    DecodedBytes,
}

impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Nodes => "node",
            Self::Depth => "nesting depth",
            Self::Anchors => "anchor",
            Self::Assets => "asset",
            Self::TextBytes => "text byte",
            Self::Runs => "text run and paragraph",
            Self::Cells => "table cell",
            Self::DecodedBytes => "decoded byte",
        })
    }
}
