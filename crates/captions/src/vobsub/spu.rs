//! Subpicture units: the run-length coded 2-bit picture and its display control sequences.
//!
//! A unit starts with its size and the offset of its control sequence table (two big-endian
//! 16-bit words). The picture follows as two fields, even lines then odd lines, each line run
//! length coded in 4, 8, 12 or 16 bits and padded to a byte. Each control sequence holds a delay
//! (in units of 1024 / 90 000 s after the unit's presentation time), the offset of the next
//! sequence (its own offset for the last one) and commands ended by `0xFF`.

use super::{Error, Result};

/// The largest unit [`encode_spu`] writes: DVD-Video's limit on a subpicture unit.
pub const MAX_ENCODED_SIZE: usize = 53_220;

/// The most control sequences read from one unit.
const MAX_SEQUENCES: usize = 64;

/// SET_DAREA's coordinates are 12-bit.
const MAX_COORDINATE: u16 = 0x0FFF;

const HEADER_SIZE: usize = 4;
const CMD_FORCED_START: u8 = 0x00;
const CMD_START: u8 = 0x01;
const CMD_STOP: u8 = 0x02;
const CMD_COLOR: u8 = 0x03;
const CMD_CONTRAST: u8 = 0x04;
const CMD_AREA: u8 = 0x05;
const CMD_FIELDS: u8 = 0x06;
const CMD_CHANGE_COLOR_CONTRAST: u8 = 0x07;
const CMD_END: u8 = 0xFF;

/// One subpicture unit: a 2-bit picture, the palette entries and contrasts its four pixel values
/// use, where it goes, and when it shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spu {
    /// Left edge on the frame.
    pub x: u16,
    /// Top edge on the frame.
    pub y: u16,
    pub width: u16,
    pub height: u16,
    /// Pixel values 0 to 3 (background, pattern, emphasis 1, emphasis 2), row by row.
    pub pixels: Vec<u8>,
    /// The palette entry (0 to 15) of each pixel value.
    pub colors: [u8; 4],
    /// The contrast of each pixel value, 0 (transparent) to 15 (opaque).
    pub contrast: [u8; 4],
    /// Started with the forced start command: shown even when subtitles are off.
    pub forced: bool,
    /// The display start, in delay units ([`delay_to_tick`](super::delay_to_tick)) after the unit's
    /// presentation time.
    pub start: u16,
    /// The display stop, in the same units; `None` when the unit has no stop command.
    pub stop: Option<u16>,
}

/// Decodes a subpicture unit.
///
/// The unit's parameters are those in force after its last control sequence (a later sequence's
/// colours, contrast or area replace an earlier one's). Per-pixel colour and contrast changes
/// (`CHG_COLCON`) are not decoded: a unit that has them is refused with [`Error::Unsupported`].
pub fn decode_spu(data: &[u8]) -> Result<Spu> {
    let total = usize::from(read_u16(data, 0).ok_or(Error::Truncated("subpicture unit header"))?);
    if total < HEADER_SIZE {
        return Err(Error::Invalid("subpicture unit size"));
    }
    let unit = data.get(..total).ok_or(Error::Truncated("subpicture unit"))?;
    let table = usize::from(read_u16(unit, 2).ok_or(Error::Truncated("subpicture unit header"))?);
    if table < HEADER_SIZE || table >= total {
        return Err(Error::Invalid("control sequence table offset"));
    }

    let mut state = State::default();
    let mut offset = table;
    for _ in 0..MAX_SEQUENCES {
        let delay = read_u16(unit, offset).ok_or(Error::Truncated("control sequence"))?;
        let next = usize::from(read_u16(unit, offset + 2).ok_or(Error::Truncated("control sequence"))?);
        let last = next == offset;
        if !last && (next < offset + 4 || next >= total) {
            return Err(Error::Invalid("next control sequence offset"));
        }
        // A sequence's commands, end command included, lie before the next sequence.
        let sequence = unit.get(..if last { total } else { next }).ok_or(Error::Invalid("next control sequence offset"))?;
        commands(sequence, offset + 4, delay, &mut state)?;
        if last {
            return finish(unit, table, state);
        }
        offset = next;
    }
    Err(Error::TooLarge("control sequences"))
}

#[derive(Default)]
struct State {
    area: Option<(u16, u16, u16, u16)>,
    fields: Option<(u16, u16)>,
    colors: [u8; 4],
    contrast: [u8; 4],
    forced: bool,
    start: Option<u16>,
    stop: Option<u16>,
}

fn commands(unit: &[u8], mut pos: usize, delay: u16, state: &mut State) -> Result<()> {
    loop {
        let command = *unit.get(pos).ok_or(Error::Truncated("control sequence without an end command"))?;
        pos += 1;
        match command {
            CMD_END => return Ok(()),
            CMD_FORCED_START | CMD_START => {
                if state.start.is_none() {
                    state.start = Some(delay);
                    state.forced = command == CMD_FORCED_START;
                }
            }
            CMD_STOP => {
                if state.stop.is_none() {
                    state.stop = Some(delay);
                }
            }
            CMD_COLOR | CMD_CONTRAST => {
                let v = read_u16(unit, pos).ok_or(Error::Truncated("colour or contrast command"))?;
                // Emphasis 2, emphasis 1, pattern, background: the highest nibble is pixel value 3.
                let values = [(v & 0xF) as u8, ((v >> 4) & 0xF) as u8, ((v >> 8) & 0xF) as u8, (v >> 12) as u8];
                if command == CMD_COLOR {
                    state.colors = values;
                } else {
                    state.contrast = values;
                }
                pos += 2;
            }
            CMD_AREA => {
                let b = unit.get(pos..pos + 6).ok_or(Error::Truncated("display area command"))?;
                let x1 = (u16::from(b[0]) << 4) | u16::from(b[1] >> 4);
                let x2 = (u16::from(b[1] & 0xF) << 8) | u16::from(b[2]);
                let y1 = (u16::from(b[3]) << 4) | u16::from(b[4] >> 4);
                let y2 = (u16::from(b[4] & 0xF) << 8) | u16::from(b[5]);
                if x1 > x2 || y1 > y2 {
                    return Err(Error::Invalid("display area"));
                }
                state.area = Some((x1, y1, x2, y2));
                pos += 6;
            }
            CMD_FIELDS => {
                let top = read_u16(unit, pos).ok_or(Error::Truncated("pixel data address command"))?;
                let bottom = read_u16(unit, pos + 2).ok_or(Error::Truncated("pixel data address command"))?;
                state.fields = Some((top, bottom));
                pos += 4;
            }
            CMD_CHANGE_COLOR_CONTRAST => return Err(Error::Unsupported("per-pixel colour and contrast changes (CHG_COLCON)")),
            _ => return Err(Error::Invalid("display control command")),
        }
    }
}

/// Decodes the picture the state describes from the pixel data, which lies between the header
/// and the control sequence table at `table`.
fn finish(unit: &[u8], table: usize, state: State) -> Result<Spu> {
    let (x1, y1, x2, y2) = state.area.ok_or(Error::Invalid("subpicture unit without a display area"))?;
    let (top, bottom) = state.fields.ok_or(Error::Invalid("subpicture unit without pixel data addresses"))?;
    let start = state.start.unwrap_or(0);
    if state.stop.is_some_and(|stop| stop < start) {
        return Err(Error::Invalid("stop before start"));
    }
    let width = x2 - x1 + 1;
    let height = y2 - y1 + 1;
    let count = usize::from(width) * usize::from(height);
    if count > crate::bitmap::MAX_BITMAP_PIXELS {
        return Err(Error::TooLarge("picture"));
    }
    let w = usize::from(width);
    let h = usize::from(height);
    let (top, bottom) = (usize::from(top), usize::from(bottom));
    let (top_lines, bottom_lines) = (h.div_ceil(2), h / 2);
    // Each field's data runs to the other field's, when that has lines and starts after it, and
    // never past the table. A field without lines has no data, so its address bounds nothing.
    let end_of = |start: usize, other: usize, other_lines: usize| if other_lines > 0 && other > start { other.min(table) } else { table };
    let fields = [(top, end_of(top, bottom, bottom_lines), top_lines), (bottom, end_of(bottom, top, top_lines), bottom_lines)];
    for &(offset, end, lines) in &fields {
        // Every line takes at least a byte, so the field's data must hold as many bytes as lines.
        if lines > 0 && (offset < HEADER_SIZE || lines > end.saturating_sub(offset)) {
            return Err(Error::Invalid("pixel data address"));
        }
    }
    let mut pixels = vec![0u8; count];
    for (first, &(offset, end, lines)) in fields.iter().enumerate() {
        let data = unit.get(..end).ok_or(Error::Invalid("pixel data address"))?;
        decode_field(data, offset, first, lines, w, &mut pixels)?;
    }
    Ok(Spu { x: x1, y: y1, width, height, pixels, colors: state.colors, contrast: state.contrast, forced: state.forced, start, stop: state.stop })
}

/// Encodes a subpicture unit: the picture, then one control sequence at [`Spu::start`] that sets
/// the colours, contrast, area and pixel data addresses and starts the display (forced or not),
/// and, with [`Spu::stop`], a second one that stops it. A unit is an even number of bytes, as
/// DVD-Video requires: when the sequences end on an odd count, one more end command follows them.
pub fn encode_spu(spu: &Spu) -> Result<Vec<u8>> {
    validate(spu)?;
    let w = usize::from(spu.width);
    let h = usize::from(spu.height);
    let top = encode_field(&spu.pixels, w, 0, h.div_ceil(2))?;
    let bottom = encode_field(&spu.pixels, w, 1, h / 2)?;

    let top_offset = HEADER_SIZE;
    let bottom_offset = top_offset + top.len();
    let first = bottom_offset + bottom.len();
    let first_len = 24;
    let second = first + first_len;
    let end = if spu.stop.is_some() { second + 6 } else { second };
    // DVD-Video units are an even number of bytes: an odd one ends with a second end command.
    let total = end + end % 2;
    if total > MAX_ENCODED_SIZE {
        return Err(Error::TooLarge("subpicture unit"));
    }

    let mut out = Vec::with_capacity(total);
    push_u16(&mut out, total)?;
    push_u16(&mut out, first)?;
    out.extend_from_slice(&top);
    out.extend_from_slice(&bottom);

    out.extend_from_slice(&spu.start.to_be_bytes());
    push_u16(&mut out, if spu.stop.is_some() { second } else { first })?;
    let [c0, c1, c2, c3] = spu.colors;
    out.extend_from_slice(&[CMD_COLOR, (c3 << 4) | c2, (c1 << 4) | c0]);
    let [a0, a1, a2, a3] = spu.contrast;
    out.extend_from_slice(&[CMD_CONTRAST, (a3 << 4) | a2, (a1 << 4) | a0]);
    let (x1, y1) = (spu.x, spu.y);
    let x2 = spu.x + spu.width - 1;
    let y2 = spu.y + spu.height - 1;
    out.extend_from_slice(&[
        CMD_AREA,
        (x1 >> 4) as u8,
        (((x1 & 0xF) << 4) | (x2 >> 8)) as u8,
        (x2 & 0xFF) as u8,
        (y1 >> 4) as u8,
        (((y1 & 0xF) << 4) | (y2 >> 8)) as u8,
        (y2 & 0xFF) as u8,
    ]);
    out.push(CMD_FIELDS);
    push_u16(&mut out, top_offset)?;
    push_u16(&mut out, bottom_offset)?;
    out.push(if spu.forced { CMD_FORCED_START } else { CMD_START });
    out.push(CMD_END);

    if let Some(stop) = spu.stop {
        out.extend_from_slice(&stop.to_be_bytes());
        push_u16(&mut out, second)?;
        out.push(CMD_STOP);
        out.push(CMD_END);
    }
    out.resize(total, CMD_END);
    Ok(out)
}

fn validate(spu: &Spu) -> Result<()> {
    if spu.width == 0 || spu.height == 0 {
        return Err(Error::Invalid("empty picture"));
    }
    let x2 = u32::from(spu.x) + u32::from(spu.width) - 1;
    let y2 = u32::from(spu.y) + u32::from(spu.height) - 1;
    if x2 > u32::from(MAX_COORDINATE) || y2 > u32::from(MAX_COORDINATE) {
        return Err(Error::TooLarge("display area"));
    }
    if spu.pixels.len() != usize::from(spu.width) * usize::from(spu.height) {
        return Err(Error::Invalid("pixel count"));
    }
    if spu.pixels.iter().any(|&p| p > 3) {
        return Err(Error::Invalid("pixel value"));
    }
    if spu.colors.iter().chain(&spu.contrast).any(|&v| v > 15) {
        return Err(Error::Invalid("colour or contrast"));
    }
    if spu.stop.is_some_and(|stop| stop < spu.start) {
        return Err(Error::Invalid("stop before start"));
    }
    Ok(())
}

fn push_u16(out: &mut Vec<u8>, value: usize) -> Result<()> {
    let v = u16::try_from(value).map_err(|_| Error::TooLarge("subpicture unit"))?;
    out.extend_from_slice(&v.to_be_bytes());
    Ok(())
}

fn read_u16(data: &[u8], pos: usize) -> Option<u16> {
    let b = data.get(pos..pos.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

// --- Run-length coding -------------------------------------------------------------------------

/// Codes the lines `first, first + 2, …` (`count` of them) of a `width`-wide picture.
fn encode_field(pixels: &[u8], width: usize, first: usize, count: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for i in 0..count {
        let start = (first + 2 * i) * width;
        let line = pixels.get(start..start + width).ok_or(Error::Invalid("pixel count"))?;
        encode_line(line, &mut out);
        if out.len() > MAX_ENCODED_SIZE {
            return Err(Error::TooLarge("subpicture unit"));
        }
    }
    Ok(out)
}

/// Codes one line: each run in the shortest of the four forms (a run longer than 255 is split, or
/// at the end of the line coded as "to the end of the line"), then padded to a byte.
fn encode_line(line: &[u8], out: &mut Vec<u8>) {
    let mut nibbles = Vec::new();
    let mut i = 0;
    while let Some(&value) = line.get(i) {
        let run = line[i..].iter().take_while(|&&p| p == value).count();
        let at_end = i + run == line.len();
        if at_end && run > 255 {
            nibbles.extend_from_slice(&[0, 0, 0, value]);
        } else {
            let mut left = run;
            while left > 0 {
                let n = left.min(255);
                push_run(&mut nibbles, n, value);
                left -= n;
            }
        }
        i += run;
    }
    if !nibbles.len().is_multiple_of(2) {
        nibbles.push(0);
    }
    out.extend(nibbles.as_chunks::<2>().0.iter().map(|&[hi, lo]| (hi << 4) | lo));
}

/// One run of 1 to 255 pixels in its shortest form: two bits of count in 4 bits, four in 8, six
/// in 12 or eight in 16, each followed by the 2-bit pixel value.
fn push_run(nibbles: &mut Vec<u8>, run: usize, value: u8) {
    let code = (run << 2) | usize::from(value);
    let digits: &[u8] = match run {
        0..=3 => &[code as u8],
        4..=15 => &[(code >> 4) as u8, (code & 0xF) as u8],
        16..=63 => &[0, (code >> 4) as u8, (code & 0xF) as u8],
        _ => &[0, (code >> 8) as u8, ((code >> 4) & 0xF) as u8, (code & 0xF) as u8],
    };
    nibbles.extend_from_slice(digits);
}

/// Reads nibbles from `data`, high nibble first.
struct Nibbles<'a> {
    data: &'a [u8],
    /// Position in nibbles.
    pos: usize,
}

impl Nibbles<'_> {
    fn next(&mut self) -> Result<u8> {
        let byte = *self.data.get(self.pos / 2).ok_or(Error::Truncated("pixel data"))?;
        let n = if self.pos.is_multiple_of(2) { byte >> 4 } else { byte & 0xF };
        self.pos += 1;
        Ok(n)
    }

    /// Skips the padding nibble at the end of a line.
    fn align(&mut self) {
        self.pos += self.pos % 2;
    }
}

/// Decodes the lines `first, first + 2, …` (`count` of them) from the data at `offset`.
fn decode_field(unit: &[u8], offset: usize, first: usize, count: usize, width: usize, pixels: &mut [u8]) -> Result<()> {
    if count == 0 {
        return Ok(());
    }
    let data = unit.get(offset..).ok_or(Error::Invalid("pixel data address"))?;
    let mut reader = Nibbles { data, pos: 0 };
    for i in 0..count {
        let start = (first + 2 * i) * width;
        let line = pixels.get_mut(start..start + width).ok_or(Error::Invalid("pixel count"))?;
        decode_line(&mut reader, line)?;
    }
    Ok(())
}

/// Decodes one line. A run past the end of the line is cut there; a count of zero in the 16-bit
/// form fills the rest of the line.
fn decode_line(reader: &mut Nibbles<'_>, line: &mut [u8]) -> Result<()> {
    let mut x = 0;
    while x < line.len() {
        let a = reader.next()?;
        let code = if a >= 4 {
            usize::from(a)
        } else if a > 0 {
            (usize::from(a) << 4) | usize::from(reader.next()?)
        } else {
            let b = reader.next()?;
            if b >= 4 {
                (usize::from(b) << 4) | usize::from(reader.next()?)
            } else {
                let c = reader.next()?;
                let d = reader.next()?;
                (usize::from(b) << 8) | (usize::from(c) << 4) | usize::from(d)
            }
        };
        let run = code >> 2;
        let value = (code & 3) as u8;
        let end = if run == 0 { line.len() } else { (x + run).min(line.len()) };
        line[x..end].fill(value);
        x = end;
    }
    reader.align();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Nibbles, decode_line, encode_line};

    fn coded(line: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        encode_line(line, &mut out);
        out
    }

    #[test]
    fn each_run_takes_the_shortest_form() {
        // The four forms of US 5,721,720: 4, 8, 12 and 16 bits, and 16 zero-led bits to the end.
        assert_eq!(coded(&[1, 1]), [0x90]);
        assert_eq!(coded(&[3; 10]), [0x2B]);
        assert_eq!(coded(&[2; 40]), [0x0A, 0x20]);
        assert_eq!(coded(&[0; 100]), [0x01, 0x90]);
        assert_eq!(coded(&[1; 720]), [0x00, 0x01]);
    }

    #[test]
    fn a_run_past_the_line_end_is_cut_at_the_end() {
        // 15 pixels of value 1 coded for a line of 4.
        let mut line = [9u8; 4];
        decode_line(&mut Nibbles { data: &[0x3D], pos: 0 }, &mut line).expect("decodes");
        assert_eq!(line, [1; 4]);
    }
}
