//! The memory `hayro-jpeg2000` takes for a codestream, apart from the planes of its image.
//!
//! A header of about a hundred bytes sets the number of tiles, precincts, code blocks and layers, and
//! the decoder allocates records for all of them without a limit of its own.

use std::collections::{BTreeMap, BTreeSet};

/// The most components the decoder can count.
pub(super) const MAX_COMPONENTS: u64 = 255;
// The sizes of the decoder's records with 64-bit pointers, in bytes.
const TILE: u64 = 96;
/// A component's parameters, without its precinct sizes and quantization step sizes.
const COMPONENT: u64 = 88;
const PRECINCT_SIZE: u64 = 2;
const STEP_SIZE: u64 = 4;
/// A resolution level: three subbands and the decomposition that joins them.
const RESOLUTION: u64 = 3 * 56 + 40;
const TAG_TREE_NODE: u64 = 48;
/// A precinct, the roots of its two tag trees, and its entry in a position-based progression.
const PRECINCT: u64 = 48 + 2 * TAG_TREE_NODE + 24;
/// A code block and up to three nodes per block in each tag tree, with roots counted in `PRECINCT`.
const CODE_BLOCK: u64 = 48 + 2 * 3 * TAG_TREE_NODE;
const LAYER: u64 = 24;
const SEGMENT: u64 = 24;
/// What a progression order change takes in each tile for itself.
const CHANGE: u64 = 384;
/// A packet in the list of a progression order change, or among those that earlier changes gave.
const LISTED_PACKET: u64 = 48;
/// For each byte of packed packet headers: the copies of the byte, and the list of headers, which has an
/// entry of 24 bytes for the 4 bytes that give the length of a header.
const PACKED_HEADER_BYTE: u64 = 1 + GROWTH + GROWTH * 24 / 4;

/// The most coding passes, and so the most segments, that the decoder reads for a code block.
const MAX_PASSES: u64 = 94;
/// The fewest bits a segment takes in a packet header: its length.
const MIN_SEGMENT_BITS: u64 = 3;
/// A list that grows can have twice the capacity it needs.
const GROWTH: u64 = 2;
/// The copies of the parameters that the main header takes: the one it keeps, and the lists that it
/// was read into, which grew.
const HEADER_COPIES: u64 = 1 + GROWTH;

/// What a codestream takes in the decoder beside the planes of its image.
pub(super) struct Needs {
    /// An estimate of the bytes of the records for tiles, precincts, code blocks, layers, segments and
    /// progression order changes.
    ///
    /// Coding lists count once at their largest size across tiles, using the finest component. The
    /// main header is sized for the largest tile and used as the default. Resolution levels and
    /// quantization steps take the maximum across all headers. A progression order change counts for
    /// every packet of each tile that it applies to, because the decoder goes through all of them for
    /// each change. The changes of the main header apply to the tiles that have none in their own
    /// headers. The estimate excludes tile-part data.
    pub(super) records: u64,
    /// The samples that the three buffers for a component of a tile have room for: before the wavelet
    /// transform, after it, and at the resolution level below. The last two have one more row and one
    /// more column. The first two can grow for a larger tile, and the output can also grow for a
    /// larger component in the same tile.
    pub(super) tile_buffers: [u64; 3],
    /// Whether the data ends before a tile part does. The decoder leaves such a part incomplete.
    pub(super) cut: bool,
}

/// Measures `stream`, a codestream that starts with its SOC and SIZ markers.
///
/// `None` when SIZ cannot be read, or when a tile or a precinct ends past the 32-bit reference grid:
/// the decoder computes those ends in 32 bits, and one that wraps gives billions of samples or code
/// blocks.
pub(super) fn needs(stream: &[u8]) -> Option<Needs> {
    // SOC, SIZ, Lsiz and Rsiz (2 bytes each), then the grid's fields (4 bytes each), Csiz (2), and
    // Ssiz, XRsiz and YRsiz (1 byte each) for each component.
    let mut siz = Reader(stream);
    siz.skip(8)?;
    let mut pair = || Some((siz.u32()?, siz.u32()?));
    let (end, start, tile, offset) = (pair()?, pair()?, pair()?, pair()?);
    let components = siz.u16()?;
    let steps = siz.take(3 * usize::from(components))?.as_chunks::<3>().0;
    let x_step = steps.iter().map(|&[_, x, _]| x).min().filter(|&step| step > 0)?;
    let y_step = steps.iter().map(|&[_, _, y]| y).min().filter(|&step| step > 0)?;
    let x = Axis::new(start.0, end.0, offset.0, tile.0, x_step)?;
    let y = Axis::new(start.1, end.1, offset.1, tile.1, y_step)?;

    let mut most = Counts { x: x.largest(), y: y.largest(), ..Counts::default() };
    let _ = most.read_headers(&mut siz, |tile| {
        let (tile, across) = (u32::from(tile), x.count);
        Some((x.span(tile % across)?, y.span(tile / across)?))
    });
    let components = u64::from(components);
    let parameters = COMPONENT + most.resolutions * PRECINCT_SIZE + most.steps * STEP_SIZE;
    let tiles = u64::from(x.count) * u64::from(y.count);
    let main = (tiles > most.tiles.len() as u64).then_some(&most.main);
    let codings = || most.tiles.values().chain(main);
    if codings().any(|coding| coding.precinct_wraps) {
        return None;
    }
    let tile_bytes = tiles.saturating_add(HEADER_COPIES).saturating_mul(TILE + components * parameters);
    let largest = |count: fn(&Coding) -> u64| codings().map(count).fold(0, u64::max).saturating_mul(components);
    let file_segments = stream.len() as u64 * 8 / MIN_SEGMENT_BITS;
    let lists = [
        (most.resolutions * components, RESOLUTION),
        (largest(|coding| coding.precincts), PRECINCT),
        (largest(|coding| coding.code_blocks), CODE_BLOCK),
        (largest(Coding::layer_entries), LAYER),
        (largest(Coding::segments).min(file_segments), SEGMENT),
    ];
    let lists = lists.iter().fold(tile_bytes, |total, &(count, size)| total.saturating_add(count.saturating_mul(GROWTH * size)));
    let listed = |changes: u64, coding: &Coding| {
        if changes == 0 {
            return 0;
        }
        let packets = coding.precincts.saturating_mul(coding.layers).saturating_mul(components);
        (changes + 1).saturating_mul(packets.saturating_mul(LISTED_PACKET).saturating_add(CHANGE))
    };
    let in_main = most.changes.get(&None).copied().unwrap_or(0);
    // The tiles with parameters or changes of their own.
    let own: BTreeSet<u16> = most.tiles.keys().copied().chain(most.changes.keys().flatten().copied()).collect();
    let others = tiles.saturating_sub(own.len() as u64);
    let changes = own.iter().fold(listed(in_main, &most.main).saturating_mul(others), |total, tile| {
        let changes = most.changes.get(&Some(*tile)).copied().filter(|&changes| changes > 0).unwrap_or(in_main);
        total.saturating_add(listed(changes, most.tiles.get(tile).unwrap_or(&most.main)))
    });
    let packed_headers = most.packed_headers * PACKED_HEADER_BYTE;
    let (width, height) = (x.largest().length, y.largest().length);
    let padded = |halving: u32| (u64::from(width.div_ceil(halving)) + 1).saturating_mul(u64::from(height.div_ceil(halving)) + 1);
    let image = u64::from((x.end - x.start).div_ceil(x.step)) * u64::from((y.end - y.start).div_ceil(y.step));
    let samples = u64::from(width) * u64::from(height);
    let grown = samples.saturating_mul(GROWTH).min(image);
    let [_, first_x, first_y] = *steps.first()?;
    let first = x.first_samples(first_x).checked_mul(y.first_samples(first_y))?;
    // Without decomposition levels the samples are copied to the buffer after the transform. Its room can
    // double when a later component or tile has more samples than the first one.
    let copied = if samples > first { (samples - 1).saturating_mul(GROWTH) } else { 0 };
    Some(Needs {
        records: lists.saturating_add(changes).saturating_add(packed_headers),
        tile_buffers: [grown, copied.max(padded(1)), padded(2)],
        cut: most.cut,
    })
}

/// The samples of a component of a tile along one axis.
#[derive(Clone, Copy, Default)]
struct Span {
    length: u32,
    /// Where they end on the component's grid.
    end: u32,
}

/// The tiles along one axis of the reference grid.
struct Axis {
    /// Where the image area starts and ends.
    start: u32,
    end: u32,
    /// Where the first tile starts.
    offset: u32,
    /// The length of a tile before the image area cuts it.
    tile: u32,
    /// The distance between the samples of the finest component.
    step: u32,
    /// The number of tiles, at least 1.
    count: u32,
}

impl Axis {
    /// `None` when the image area is empty or a tile ends past the 32-bit grid.
    fn new(start: u32, end: u32, offset: u32, tile: u32, step: u8) -> Option<Self> {
        if tile == 0 || start >= end {
            return None;
        }
        let count = end.checked_sub(offset).filter(|&length| length > 0)?.div_ceil(tile);
        offset.checked_add(count.checked_mul(tile)?)?;
        Some(Self { start, end, offset, tile, step: step.into(), count })
    }

    /// The tile at `index`. `None` when there is none, or when it is outside the image area.
    fn span(&self, index: u32) -> Option<Span> {
        if index >= self.count {
            return None;
        }
        let start = self.offset + index * self.tile;
        let end = self.end.min(start + self.tile);
        let length = end.checked_sub(start.max(self.start))?.div_ceil(self.step);
        Some(Span { length, end: end.div_ceil(self.step) })
    }

    /// The samples in the first tile of a component with the sampling step `step`, which is not 0.
    fn first_samples(&self, step: u8) -> u64 {
        let (start, end) = (self.offset.max(self.start), self.end.min(self.offset.saturating_add(self.tile)));
        end.div_ceil(step.into()).saturating_sub(start.div_ceil(step.into())).into()
    }

    /// A tile as long as any and as far as any.
    fn largest(&self) -> Span {
        Span { length: self.tile.min(self.end - self.start).div_ceil(self.step), end: self.end.div_ceil(self.step) }
    }
}

/// Coding list counts for a tile component.
#[derive(Clone, Copy, Default)]
struct Coding {
    precincts: u64,
    code_blocks: u64,
    layers: u64,
    /// Whether a code block can have several segments in a layer.
    terminated: bool,
    /// Whether a precinct ends past the 32-bit grid.
    precinct_wraps: bool,
}

impl Coding {
    fn layer_entries(&self) -> u64 {
        self.code_blocks.saturating_mul(self.layers)
    }

    fn segments(&self) -> u64 {
        self.code_blocks.saturating_mul(if self.terminated { MAX_PASSES } else { self.layers })
    }

    /// Merges another component's counts without changing the tile's layer count.
    fn add(&mut self, other: Self) {
        self.precincts = self.precincts.max(other.precincts);
        self.code_blocks = self.code_blocks.max(other.code_blocks);
        self.terminated |= other.terminated;
        self.precinct_wraps |= other.precinct_wraps;
    }
}

/// Coding counts by tile and parameter maxima across all headers.
#[derive(Default)]
struct Counts {
    /// The tile that the current header is for: the largest one for the main header.
    x: Span,
    y: Span,
    resolutions: u64,
    /// Quantization step sizes.
    steps: u64,
    /// From the main header.
    main: Coding,
    /// The tiles whose tile-part headers have coding parameters, by tile index.
    tiles: BTreeMap<u16, Coding>,
    /// The number of progression order changes in the headers of each tile, or in the main header
    /// (`None`).
    changes: BTreeMap<Option<u16>, u64>,
    /// The bytes of packed packet headers in the main header.
    packed_headers: u64,
    /// Whether the data ends before a tile part does.
    cut: bool,
}

impl Counts {
    /// Reads the main header after SIZ and all tile-part headers (ISO 15444-1 A.3 and A.4), each at the
    /// size that `spans` gives its tile. It stops at the first error, which is no earlier than where the
    /// decoder stops.
    fn read_headers(&mut self, reader: &mut Reader<'_>, spans: impl Fn(u16) -> Option<(Span, Span)>) -> Option<()> {
        const SOT: u8 = 0x90;
        const SOD: u8 = 0x93;
        const EOC: u8 = 0xd9;

        while reader.peek_marker()? != SOT {
            self.read_segment(reader, None)?;
        }
        while reader.peek_marker()? == SOT {
            // SOT, Lsot and Isot (2 bytes each), Psot (4), TPsot and TNsot (1 each).
            reader.skip(4)?;
            let tile = reader.u16()?;
            (self.x, self.y) = spans(tile)?;
            let length = reader.u32()? as usize;
            reader.skip(2)?;
            let left = reader.0.len();
            // Psot counts from the SOT marker, and 0 means the rest of the data.
            let length = if length == 0 { left } else { length.checked_sub(12)? };
            self.cut = length > left;
            // A header can take the whole tile part and have no SOD marker.
            while left - reader.0.len() < length {
                match reader.peek_marker()? {
                    SOD => {
                        reader.skip(2)?;
                        break;
                    }
                    EOC => break,
                    _ => self.read_segment(reader, Some(tile))?,
                }
            }
            // The decoder goes on after a header longer than its tile part.
            if let Some(body) = length.checked_sub(left - reader.0.len()) {
                reader.skip(body)?;
            }
        }
        Some(())
    }

    /// Reads a marker segment of the main header or, with a tile index, of a tile-part header, and
    /// moves as far as the decoder does, which ignores the length of a COD, COC or RGN segment.
    fn read_segment(&mut self, reader: &mut Reader<'_>, tile: Option<u16>) -> Option<()> {
        /// The decoder refuses more layers.
        const MAX_LAYERS: u16 = 32;

        let marker = reader.peek_marker()?;
        reader.skip(2)?;
        match marker {
            // COD: Lcod (2), Scod (1), progression order (1), layers (2), component transform (1).
            0x52 => {
                reader.skip(2)?;
                let style = reader.byte()?;
                reader.skip(1)?;
                let layers = Some(reader.u16()?).filter(|&layers| layers <= MAX_LAYERS)?;
                reader.skip(1)?;
                let read = Coding { layers: layers.into(), ..self.read_coding_style(reader, style)? };
                match tile {
                    // It replaces the parameters of every component of the tile.
                    Some(tile) => {
                        self.tiles.insert(tile, read);
                    }
                    // A COC before or after it keeps those of its component.
                    None => {
                        self.main.layers = read.layers;
                        self.main.add(read);
                    }
                }
                Some(())
            }
            // COC: Lcoc (2), Ccoc (1 with at most 255 components), Scoc (1).
            0x53 => {
                reader.skip(3)?;
                let style = reader.byte()?;
                let read = self.read_coding_style(reader, style)?;
                match tile {
                    Some(tile) => self.tiles.entry(tile).or_insert(self.main).add(read),
                    None => self.main.add(read),
                }
                Some(())
            }
            // QCD: Lqcd (2), Sqcd (1). QCC has Cqcc (1 with at most 255 components) between them.
            0x5c | 0x5d => {
                let component = u16::from(marker == 0x5d);
                let rest = reader.u16()?.checked_sub(3 + component)?;
                reader.skip(component.into())?;
                let (steps, size) = match reader.byte()? & 0x1f {
                    0 => (rest, 1),
                    1 => (1, 2),
                    2 => (rest / 2, 2),
                    _ => return None,
                };
                self.steps = self.steps.max(steps.into());
                reader.skip(usize::from(steps) * size)
            }
            // RGN: Lrgn (2), Crgn (1 with at most 255 components), Srgn (1), SPrgn (1).
            0x5e => reader.skip(5),
            // POC: Lpoc (2), then 7 bytes for each change with at most 255 components.
            0x5f => {
                let length = reader.u16()?.checked_sub(2)?;
                *self.changes.entry(tile).or_default() += u64::from(length / 7);
                reader.skip(length.into())
            }
            // PPM: Lppm (2), Zppm (1), then the packed packet headers.
            0x60 => {
                let length = reader.u16()?.checked_sub(2)?;
                self.packed_headers += u64::from(length);
                reader.skip(length.into())
            }
            // These have no segment.
            0x30..=0x3f => Some(()),
            _ => {
                let length = usize::from(reader.u16()?);
                let skipped = length.checked_sub(2).and_then(|rest| reader.skip(rest));
                // The decoder goes on after the length of a CRG segment that it cannot skip.
                if marker == 0x63 { Some(()) } else { skipped }
            }
        }
    }

    /// Reads the coding parameters of a COD or COC segment with Scod or Scoc `style`, and counts the
    /// precincts and code blocks they give a component of a tile (ISO 15444-1 B.5 to B.7).
    fn read_coding_style(&mut self, reader: &mut Reader<'_>, style: u8) -> Option<Coding> {
        /// The decoder refuses more decomposition levels.
        const MAX_LEVELS: u8 = 32;
        /// Arithmetic coding bypass and termination on each coding pass.
        const TERMINATED: u8 = 0b101;

        let levels = Some(reader.byte()?).filter(|&levels| levels <= MAX_LEVELS)?;
        let block = (reader.byte()?.checked_add(2)?, reader.byte()?.checked_add(2)?);
        let terminated = reader.byte()? & TERMINATED != 0;
        // The wavelet transform.
        reader.skip(1)?;
        let sizes: &[u8] = if style & 1 != 0 { reader.take(usize::from(levels) + 1)? } else { &[] };

        let (mut precincts, mut code_blocks) = (0u64, 0u64);
        let mut precinct_wraps = false;
        for resolution in 0..=levels {
            let size = sizes.get(usize::from(resolution)).copied().unwrap_or(0xff);
            let (x, y) = (size & 0xf, size >> 4);
            // Above the lowest resolution a precinct is halved in each of the three subbands, which
            // are one decomposition level further down.
            let (subbands, halved) = if resolution == 0 { (1, 0) } else { (3, 1) };
            if x < halved || y < halved {
                // The decoder stops here.
                break;
            }
            let level = levels - resolution;
            // Any halving, of the resolution or of its subbands, leaves room for the longest precinct.
            if levels == 0 {
                let wraps = |end: u32, precinct: u8| end.checked_next_multiple_of(1 << precinct).is_none();
                precinct_wraps = wraps(self.x.end, x) || wraps(self.y.end, y);
            }
            let blocks = |length: u32, precinct: u8, block: u8| cells(length, level + halved, block.min(precinct - halved));
            let area = |across: u64, down: u64| across.saturating_mul(down).saturating_mul(subbands);
            precincts = precincts.saturating_add(area(cells(self.x.length, level, x), cells(self.y.length, level, y)));
            code_blocks = code_blocks.saturating_add(area(blocks(self.x.length, x, block.0), blocks(self.y.length, y, block.1)));
        }
        self.resolutions = self.resolutions.max(u64::from(levels) + 1);
        Some(Coding { precincts, code_blocks, layers: 0, terminated, precinct_wraps })
    }
}

/// The most cells of 2^`exponent` samples that `length` samples can touch, wherever they start, after
/// `level` halvings that each round up.
fn cells(length: u32, level: u8, exponent: u8) -> u64 {
    let length = u64::from(length).div_ceil(1 << level);
    if length == 0 { 0 } else { ((length + (1 << exponent) - 2) >> exponent) + 1 }
}

/// The bytes that are left to read.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.take(count).map(|_| ())
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    /// The code of the marker that comes next.
    fn peek_marker(&self) -> Option<u8> {
        match self.0 {
            &[0xff, code, ..] => Some(code),
            _ => None,
        }
    }
}
