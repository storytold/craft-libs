//! MPEG-1 and MPEG-2 video elementary stream files (`.m2v`, `.m1v`, `.mpv`): no system layer, the
//! file is one video stream of sequence headers, GOP headers and pictures (ISO/IEC 11172-2 §2.4.2,
//! ITU-T H.262 | ISO/IEC 13818-2 §6.2). The file is scanned once in bounded chunks and split into
//! coded frames by the splitter the transport and program stream demuxers use; a unit is read
//! back from the file when it is asked for.

use super::es::{MAX_UNITS, Splitter};
use super::{ByteSource, Codec, Error, MAX_UNIT_BYTES, Result, UNIT_PREALLOC, Unit, read_some};

/// Bytes read at a time while the file is scanned.
const SCAN_CHUNK: usize = 1 << 20;

/// Zero bytes allowed before the first sequence header, as for a program stream's pack header.
const MAX_LEADING_ZEROS: usize = 64;

/// Bytes of the file read to recognise it and tell MPEG-1 from MPEG-2.
const HEAD: usize = 64 * 1024;

/// An MPEG-1 or MPEG-2 video elementary stream split into coded frames.
#[derive(Clone, Debug)]
pub struct VideoEs {
    /// [`Codec::Mpeg2Video`] when the first sequence header is followed by a sequence extension
    /// (H.262 §6.2.2), otherwise [`Codec::Mpeg1Video`].
    pub codec: Codec,
    /// The coded frames in stream (decoding) order, cut as in a transport or program stream: a
    /// frame picture or a pair of field pictures, with the sequence and GOP headers before it.
    /// An elementary stream has no timestamps, so `pts` and `dts` are `None`.
    pub units: Vec<Unit>,
    /// Problems found while scanning.
    pub warnings: Vec<String>,
}

/// Recognise an MPEG-1 or MPEG-2 video elementary stream: a sequence header start code
/// (`00 00 01 B3`) at the start of the file, after at most 64 zero bytes.
pub fn sniff_video_es(head: &[u8]) -> bool {
    sequence_header_at(head).is_some()
}

fn sequence_header_at(head: &[u8]) -> Option<usize> {
    // the two zeros of the start code prefix are not padding
    let zeros = head.iter().take(MAX_LEADING_ZEROS + 2).take_while(|&&b| b == 0).count();
    let at = zeros.saturating_sub(2);
    (head.get(at..at + 4) == Some(&[0, 0, 1, 0xB3][..])).then_some(at)
}

/// The first start code at or after `from`: the index of its `00 00 01`.
fn next_start_code(b: &[u8], from: usize) -> Option<usize> {
    (from..b.len().saturating_sub(3)).find(|&i| b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1)
}

/// Scan an MPEG-1 or MPEG-2 video elementary stream and index its coded frames. A file that does
/// not start with a sequence header ([`sniff_video_es`]) is [`Error::NotMpeg`].
pub fn open_video_es<S: ByteSource + ?Sized>(src: &S) -> Result<VideoEs> {
    scan(src, SCAN_CHUNK)
}

/// [`open_video_es`], reading `chunk` bytes at a time (tests put start codes across chunks).
pub(super) fn scan<S: ByteSource + ?Sized>(src: &S, chunk: usize) -> Result<VideoEs> {
    let mut head = vec![0u8; HEAD];
    let n = read_some(src, 0, &mut head)?;
    head.truncate(n);
    let at = sequence_header_at(&head).ok_or(Error::NotMpeg)?;
    let extension = next_start_code(&head, at + 4).and_then(|k| head.get(k + 3..k + 5));
    let codec = match extension {
        Some(&[0xB5, id]) if id >> 4 == 1 => Codec::Mpeg2Video,
        _ => Codec::Mpeg1Video,
    };
    let mut split = Splitter::new(&codec);
    let mut buf = vec![0u8; chunk.max(1)];
    let mut pos = 0u64;
    loop {
        let n = read_some(src, pos, &mut buf)?;
        if n == 0 {
            break;
        }
        split.feed(pos, &buf[..n]);
        pos += n as u64;
    }
    split.finish();
    let mut warnings = Vec::new();
    if split.truncated {
        warnings.push(format!("more than {MAX_UNITS} coded frames, the rest are not indexed"));
    }
    Ok(VideoEs { codec, units: std::mem::take(&mut split.units), warnings })
}

impl VideoEs {
    /// Read coded frame `i` from `src`, the source it was scanned from.
    pub fn read_unit<S: ByteSource + ?Sized>(&self, src: &S, i: usize) -> Result<Vec<u8>> {
        let u = self.units.get(i).ok_or_else(|| Error::Invalid("no such unit".into()))?;
        if u.size > MAX_UNIT_BYTES {
            return Err(Error::Invalid(format!("unit {i} is {} bytes (limit {MAX_UNIT_BYTES})", u.size)));
        }
        let start = u.pos.checked_add(u64::from(u.offset)).ok_or_else(|| Error::Invalid(format!("unit {i} lies past the end of the file")))?;
        let size = u.size as usize;
        // grow as bytes arrive: a damaged table must not reserve more than the file can supply
        let mut out = Vec::with_capacity(size.min(UNIT_PREALLOC));
        while out.len() < size {
            let have = out.len();
            out.resize(have + (size - have).min(UNIT_PREALLOC), 0);
            let got = read_some(src, start.saturating_add(have as u64), &mut out[have..])?;
            out.truncate(have + got);
            if got == 0 {
                break;
            }
        }
        if out.len() < size {
            return Err(Error::Invalid(format!("unit {i} truncated ({} of {} bytes)", out.len(), u.size)));
        }
        Ok(out)
    }

    /// What a decoder needs: [`Codec::codec_id`]; the configuration is in band, so `extradata`
    /// is empty.
    pub fn codec_params(&self) -> crate::CodecParams {
        crate::CodecParams::new(self.codec.codec_id())
    }
}
