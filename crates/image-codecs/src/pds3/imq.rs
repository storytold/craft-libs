//! Recover an original Voyager camera exposure from the older IMQ CD-ROM format.
//! A line starts with a literal intensity. Its remaining samples and 36
//! engineering bytes are stored as Huffman-coded differences. See Voyager
//! CD-ROM [volume information, sections 5–7](https://planetarydata.jpl.nasa.gov/img/data/voyager/vg_0029/document/volinfo.txt).
//! This is a separate record format from the later PDS3 labelled VICAR copies.

use super::{CodecError, Limits, invalid};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

const SIDE: usize = 800;
const LINE: usize = 836;

/// One 800 by 800 exposure. The original label records are available as text
/// separated by newlines. Keep the input for engineering and line suffix data.
pub struct Frame {
    pub label: String,
    /// Original sample bytes. No scaling or bit masking has been applied.
    pub pixels: Vec<u8>,
    /// Active bits as declared by the camera. Some Voyager 2 images leave
    /// the least significant bit unused. The line suffix is unaffected.
    pub sample_bit_mask: u8,
    /// Zero-based, end-exclusive usable samples per row. Empty for fill or untrusted lines.
    pub ranges: Vec<std::ops::Range<usize>>,
    /// One-based line numbers with impossible range metadata. Only
    /// [decode_verified] can return these. Their bytes are preserved in
    /// [Self::pixels], but their entries in [Self::ranges] are empty.
    pub invalid_range_lines: Vec<usize>,
    /// True if the supplied histogram describes all pixels or just non-fill samples.
    pub histogram_matches: bool,
}

fn malformed() -> CodecError {
    invalid("inconsistent Voyager IMQ records")
}

fn record<'a>(input: &mut &'a [u8]) -> Result<&'a [u8], CodecError> {
    let (length, rest) = input.split_first_chunk::<2>().ok_or_else(malformed)?;
    let n = usize::from(u16::from_le_bytes(*length));
    if !(1..=LINE).contains(&n) {
        return Err(malformed());
    }
    let (bytes, tail) = rest.split_at_checked(n + (n & 1)).ok_or_else(malformed)?;
    *input = tail;
    Ok(&bytes[..n])
}

fn read_label(input: &mut &[u8], verified: bool) -> Result<(String, u8), CodecError> {
    let mut label = String::new();
    let mut file = BTreeMap::new();
    let mut section = None;
    let mut objects = BTreeMap::new();
    let mut count = 0usize;
    let mut note = false;
    loop {
        count += 1;
        if count > 256 {
            return Err(malformed());
        }
        let line = record(input)?;
        if !line.is_ascii() || line.iter().any(|b| b.is_ascii_control()) {
            return Err(malformed());
        }
        let line = std::str::from_utf8(line).map_err(|_| malformed())?;
        label.push_str(line);
        label.push('\n');
        // Some Voyager volumes omit the closing delimiter at record
        // boundaries. Only the parsed view loses the trailing comment.
        let comment = super::unquoted(line, note.then_some(b'"')).find(|&(i, b)| b == b'/' && line.as_bytes().get(i + 1) == Some(&b'*'));
        let line = comment.map_or(line, |(i, _)| &line[..i]).trim();
        if count == 1 && !line.starts_with("CCSD3ZF0000100000001NJPL3IF0PDS2") && !line.starts_with("NJPL1I00PDS100000000 ") {
            return Err(CodecError::UnknownFormat);
        }
        if note {
            if line.contains('"') && !line.ends_with('"') {
                return Err(malformed());
            }
            note = !line.ends_with('"');
            continue;
        }
        if line == "END" && section.is_none() {
            break;
        }
        if line.is_empty() && comment.is_some() {
            continue;
        }
        if line == "END_OBJECT" {
            section.take().ok_or_else(malformed)?;
            continue;
        }
        let (k, v) = match line.split_once('=') {
            Some(pair) => pair,
            // Some original camera labels contain a bare INSTRUMENT_NAME
            // record. Keep the record verbatim and reserve the key so a
            // duplicate cannot silently supply a different identity.
            None if verified && section.is_none() && line == "INSTRUMENT_NAME" => (line, ""),
            None => return Err(malformed()),
        };
        let (k, v) = (k.trim(), v.trim());
        if k == "NOTE" && v.starts_with('"') && !v[1..].contains('"') {
            note = true;
        }
        if k == "OBJECT" {
            if section.is_some()
                || !matches!(v, "IMAGE" | "IMAGE_HISTOGRAM" | "ENCODING_HISTOGRAM" | "ENGINEERING_TABLE")
                || objects.insert(v, BTreeMap::new()).is_some()
            {
                return Err(malformed());
            }
            section = Some(v);
            continue;
        }
        let fields = if let Some(name) = section { objects.get_mut(name).ok_or_else(malformed)? } else { &mut file };
        if fields.insert(k, v).is_some() {
            return Err(malformed());
        }
    }
    let check = |fields: &BTreeMap<&str, &str>, key: &str, value: &str| {
        if fields.get(key).copied() == Some(value) { Ok(()) } else { Err(malformed()) }
    };
    if !matches!(file.get("CCSD3ZF0000100000001NJPL3IF0PDS200000001").or_else(|| file.get("NJPL1I00PDS100000000")), Some(&"SFDU_LABEL")) {
        return Err(malformed());
    }
    check(&file, "RECORD_TYPE", "VARIABLE_LENGTH")?;
    check(&file, "RECORD_BYTES", "836")?;
    if !matches!(file.get("SPACECRAFT_NAME"), Some(&"VOYAGER_1" | &"VOYAGER_2")) {
        return Err(malformed());
    }
    for (key, rel) in
        [("LABEL_RECORDS", 0), ("^IMAGE_HISTOGRAM", 1), ("^ENCODING_HISTOGRAM", 3), ("^ENGINEERING_TABLE", 6), ("^IMAGE", 7), ("FILE_RECORDS", 806)]
    {
        check(&file, key, &(count + rel).to_string())?;
    }
    for (name, n) in [("IMAGE_HISTOGRAM", "256"), ("ENCODING_HISTOGRAM", "511")] {
        let fields = objects.get(name).ok_or_else(malformed)?;
        check(fields, "ITEMS", n)?;
        check(fields, "ITEM_TYPE", "VAX_INTEGER")?;
        check(fields, "ITEM_BITS", "32")?;
    }
    check(objects.get("ENGINEERING_TABLE").ok_or_else(malformed)?, "BYTES", "242")?;
    let fields = objects.get("IMAGE").ok_or_else(malformed)?;
    for (key, value) in [
        ("ENCODING_TYPE", "HUFFMAN_FIRST_DIFFERENCE"),
        ("LINES", "800"),
        ("LINE_SAMPLES", "800"),
        ("SAMPLE_BITS", "8"),
        ("SAMPLE_TYPE", "UNSIGNED_INTEGER"),
        ("LINE_SUFFIX_BYTES", "36"),
    ] {
        check(fields, key, value)?;
    }
    // VOLINFO.TXT, SAMPLE_BIT_MASK. Both modes store one byte per
    // pixel and use the same byte differences and engineering suffix.
    let sample_bit_mask = match fields.get("SAMPLE_BIT_MASK").copied() {
        Some("2#11111111#") => 0xff,
        Some("2#11111110#") => 0xfe,
        _ => return Err(malformed()),
    };
    Ok((label, sample_bit_mask))
}

fn histogram<const N: usize>(input: &mut &[u8], total: u64) -> Result<[u32; N], CodecError> {
    let mut counts = [0; N];
    for chunk in counts.chunks_mut(LINE / 4) {
        let bytes = record(input)?;
        if bytes.len() != chunk.len() * 4 {
            return Err(malformed());
        }
        for (n, word) in chunk.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *n = u32::from_le_bytes(*word);
        }
    }
    let sum = counts.iter().map(|&n| u64::from(n)).sum::<u64>();
    if sum == 0 || sum > total || (N == 511 && sum != total) {
        return Err(malformed());
    }
    Ok(counts)
}

// Indices 0..511 are leaves representing the preceding byte minus the
// current byte, biased by 255. A flat tree also bounds the call stack.
fn tree(counts: &[u32; 511]) -> Result<Vec<[usize; 2]>, CodecError> {
    let mut queue = BinaryHeap::new();
    for (i, &n) in counts.iter().enumerate() {
        if n > 0 {
            queue.push(Reverse((n, 511 + i, i)))
        }
    }
    let mut nodes = Vec::new();
    while queue.len() > 1 {
        let Reverse((a, _, left)) = queue.pop().ok_or_else(malformed)?;
        let Reverse((b, _, right)) = queue.pop().ok_or_else(malformed)?;
        // Smaller frequency goes on the zero branch. For equal weights
        // a new branch precedes older ones, then leaves in difference order.
        nodes.push([left, right]);
        queue.push(Reverse((a + b, 511 - nodes.len(), 510 + nodes.len())));
    }
    if nodes.is_empty() {
        return Err(malformed());
    }
    Ok(nodes)
}

fn line(bytes: &[u8], tree: &[[usize; 2]], counts: &mut [u32; 511]) -> Result<[u8; LINE], CodecError> {
    let mut row = [0; LINE];
    let (&first, coded) = bytes.split_first().ok_or_else(malformed)?;
    row[0] = first;
    let mut bit = 0;
    for i in 1..LINE {
        let mut node = 510 + tree.len();
        while node >= 511 {
            let b = coded.get(bit / 8).ok_or_else(malformed)?;
            node = tree[node - 511][usize::from((b >> (7 - bit % 8)) & 1)];
            bit += 1;
        }
        counts[node] = counts[node].checked_sub(1).ok_or_else(malformed)?;
        row[i] = u8::try_from(i32::from(row[i - 1]) + 255 - node as i32).map_err(|_| malformed())?;
    }
    // The CD-ROM encoder flushes a final byte even on byte boundaries.
    if coded.len() != bit / 8 + 1 || coded[bit / 8] & (0xff >> (bit % 8)) != 0 {
        return Err(malformed());
    }
    Ok(row)
}

/// Decode one fixed-size Voyager ISS exposure. Verify both the complete
/// difference distribution and the image histogram before returning pixels.
/// These consistency checks do not establish provenance.
pub fn decode(input: &[u8], limits: Limits) -> Result<Frame, CodecError> {
    read(input, limits, false)
}

/// Verify the original CD-ROM file against a trusted SHA-256 before decoding.
/// A bare top-level INSTRUMENT_NAME record is retained verbatim when the
/// archived label lacks the instrument value. No identity is inferred.
/// A few archive products have a discrepant image histogram. Report
/// [Frame::histogram_matches] to the caller even when the digest agrees.
/// If a line has an impossible first or last sample, retain its stored
/// bytes but exclude the whole line from usable data. Inspect
/// [Frame::invalid_range_lines] before display or analysis. The digest
/// must come from an independent record, never from the input itself.
/// The difference histogram and line numbers must still agree exactly.
pub fn decode_verified(input: &[u8], expected: &[u8; 32], limits: Limits) -> Result<Frame, CodecError> {
    use sha2::{Digest, Sha256};
    if Sha256::digest(input)[..] != expected[..] {
        return Err(invalid("IMQ SHA-256 mismatch"));
    }
    read(input, limits, true)
}

fn read(mut input: &[u8], limits: Limits, verified: bool) -> Result<Frame, CodecError> {
    let (label, sample_bit_mask) = read_label(&mut input, verified)?;
    limits.check_bytes(800, 800, 1)?;
    let pixels = histogram::<256>(&mut input, 640_000)?;
    let mut counts = histogram::<511>(&mut input, 668_000)?;
    if record(&mut input)?.len() != 242 {
        return Err(malformed());
    }
    let tree = tree(&counts)?;
    let mut out = Vec::with_capacity(SIDE * SIDE);
    let mut all = [0u32; 256];
    let mut usable = [0u32; 256];
    let mut ranges = Vec::with_capacity(SIDE);
    let mut invalid_range_lines = Vec::new();
    for index in 1..=SIDE {
        let data = line(record(&mut input)?, &tree, &mut counts)?;
        // LABEL/LINESUFX.LBL: MTIS line, first and last sample (one based).
        let word = |i: usize| usize::from(u16::from_le_bytes([data[SIDE + i], data[SIDE + i + 1]]));
        if word(6) != index {
            return Err(malformed());
        }
        let range = match super::voyager::range(word(32), word(34)) {
            Ok(range) => range,
            Err(_) if verified => {
                // A trusted file can itself contain damaged telemetry.
                // Never clamp the endpoints or guess which samples survived.
                invalid_range_lines.push(index);
                0..0
            }
            Err(error) => return Err(error),
        };
        for &sample in &data[..SIDE] {
            all[usize::from(sample)] += 1;
        }
        for &sample in &data[range.clone()] {
            usable[usize::from(sample)] += 1;
        }
        ranges.push(range);
        out.extend_from_slice(&data[..SIDE]);
    }
    let histogram_matches = pixels == all || pixels == usable;
    if !input.is_empty() || counts != [0; 511] || (!verified && !histogram_matches) {
        return Err(malformed());
    }
    Ok(Frame { label, pixels: out, sample_bit_mask, ranges, invalid_range_lines, histogram_matches })
}
