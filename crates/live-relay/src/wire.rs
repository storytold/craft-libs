//! The relay's wire envelope.
//!
//! The shared contract carries an opaque [`Body`]; a transport still has to put
//! it on a wire and keep its position in the relay's sequence. The envelope is
//! the smallest thing that does both: a format version, the durable
//! [`Sequence`], and one of the three body tags with their byte strings. It is
//! little-endian and length-prefixed, has no dependencies and never parses a
//! payload.

use std::fmt;

use craft_live::{Body, Frame, Scope, Sequence};

/// The four bytes at the start of every envelope.
pub const MAGIC: [u8; 4] = *b"CLVE";
/// The envelope format this crate writes and accepts.
pub const VERSION: u16 = 1;

const HEADER: usize = MAGIC.len() + 2 + 8 + 1;
const MAX_FIELD: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    TooShort,
    Magic,
    Version(u16),
    Kind(u8),
    TooLarge,
    Length,
    Utf8,
    Trailing,
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::TooShort => f.write_str("envelope is truncated"),
            WireError::Magic => f.write_str("envelope does not start with CLVE"),
            WireError::Version(version) => write!(f, "unsupported envelope format {version}"),
            WireError::Kind(kind) => write!(f, "unknown body kind {kind}"),
            WireError::TooLarge => f.write_str("a field is larger than the envelope limit"),
            WireError::Length => f.write_str("a field length overflows the envelope"),
            WireError::Utf8 => f.write_str("a name is not UTF-8"),
            WireError::Trailing => f.write_str("bytes follow the envelope"),
        }
    }
}

impl std::error::Error for WireError {}

/// One sequenced operation as the relay journals and replays it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub sequence: Sequence,
    pub body: Body,
}

impl Envelope {
    pub fn new(sequence: Sequence, body: Body) -> Self {
        Self { sequence, body }
    }

    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.sequence.0.to_le_bytes());
        match &self.body {
            Body::Command { scope, payload } => {
                out.push(0);
                put_str(&mut out, scope.as_str())?;
                put_bytes(&mut out, payload)?;
            }
            Body::Crdt { kind, payload } => {
                out.push(1);
                put_str(&mut out, kind)?;
                put_bytes(&mut out, payload)?;
            }
            Body::Frame(frame) => {
                out.push(2);
                put_bytes(&mut out, frame.bytes())?;
            }
        }
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        if bytes.len() < HEADER {
            return Err(WireError::TooShort);
        }
        if bytes[..MAGIC.len()] != MAGIC {
            return Err(WireError::Magic);
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != VERSION {
            return Err(WireError::Version(version));
        }
        let mut sequence = [0u8; 8];
        sequence.copy_from_slice(&bytes[6..14]);
        let sequence = Sequence(u64::from_le_bytes(sequence));
        let mut at = HEADER;
        let body = match bytes[14] {
            0 => {
                let scope = read_str(bytes, &mut at)?;
                Body::Command { scope: Scope::new(scope), payload: read_field(bytes, &mut at)?.to_vec() }
            }
            1 => {
                let kind = read_str(bytes, &mut at)?;
                Body::Crdt { kind: kind.to_owned(), payload: read_field(bytes, &mut at)?.to_vec() }
            }
            2 => Body::Frame(Frame::new(read_field(bytes, &mut at)?.to_vec())),
            kind => return Err(WireError::Kind(kind)),
        };
        if at != bytes.len() {
            return Err(WireError::Trailing);
        }
        Ok(Self { sequence, body })
    }
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), WireError> {
    if bytes.len() > MAX_FIELD {
        return Err(WireError::TooLarge);
    }
    let length = u32::try_from(bytes.len()).map_err(|_| WireError::TooLarge)?;
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn put_str(out: &mut Vec<u8>, value: &str) -> Result<(), WireError> {
    put_bytes(out, value.as_bytes())
}

fn take<'a>(bytes: &'a [u8], at: &mut usize, length: usize) -> Result<&'a [u8], WireError> {
    let end = at.checked_add(length).ok_or(WireError::Length)?;
    if end > bytes.len() {
        return Err(WireError::TooShort);
    }
    let field = &bytes[*at..end];
    *at = end;
    Ok(field)
}

fn read_field<'a>(bytes: &'a [u8], at: &mut usize) -> Result<&'a [u8], WireError> {
    let mut length = [0u8; 4];
    length.copy_from_slice(take(bytes, at, 4)?);
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FIELD {
        return Err(WireError::TooLarge);
    }
    take(bytes, at, length)
}

fn read_str<'a>(bytes: &'a [u8], at: &mut usize) -> Result<&'a str, WireError> {
    std::str::from_utf8(read_field(bytes, at)?).map_err(|_| WireError::Utf8)
}
