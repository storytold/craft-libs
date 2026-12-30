//! JSON lines and bulk frame records. No sockets live here.

use std::io::{BufRead, Read, Write};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::error::LinkError;

/// Longest accepted control line, without the newline. Matches the app control servers.
pub const MAX_LINE: usize = 4 * 1024 * 1024;
/// Authenticated connections per server. Bulk connections count.
pub const MAX_CONNECTIONS: usize = 16;
/// Connections beside [`MAX_CONNECTIONS`] that have not authenticated yet. When this many wait, a
/// new one closes the one that has waited longest.
pub const MAX_UNAUTHENTICATED: usize = 4;
pub const EVENT_QUEUE: usize = 256;
pub const REPLY_DEADLINE_SECS: u64 = 60;
/// `link.open` payload ceiling. The control line cap is the real limit: a longer request line
/// closes the connection. This number is the same, so `OpenPayload` gives `payload_too_large`
/// to a caller that does not come through the line reader.
pub const MAX_LINK_PAYLOAD: u64 = MAX_LINE as u64;
pub const BULK_HEADER_MAX: u32 = 1024 * 1024;
pub const FRAME_PAYLOAD_MAX: u64 = 256 * 1024 * 1024;
/// Pictures that one control connection may have open (`picture.open`). One more is refused with
/// `busy` until `picture.close`.
pub const MAX_PICTURES: usize = 8;
pub const PROTOCOL_MIN: u32 = 1;
pub const PROTOCOL_MAX: u32 = 1;
pub const AUTH_ERROR: &str = "authentication required";
/// The error of a peer that finds [`MAX_CONNECTIONS`] authenticated ones open.
pub(crate) const TOO_MANY_CONNECTIONS: &str = "too many control connections";
/// The error of a peer that has not authenticated and finds no slot to wait in, or lost it to a newer one.
pub(crate) const TOO_MANY_UNAUTHENTICATED: &str = "too many unauthenticated connections";

const CFRQ: &[u8; 4] = b"CFRQ";
const CFRM: &[u8; 4] = b"CFRM";
const CFPT: &[u8; 4] = b"CFPT";

/// One control request. `id` is JSON null when the caller omitted it.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
}

/// Read one line of at most `max` bytes. `Ok(None)` is a clean end of stream.
///
/// This keeps no state between calls. A read timeout drops the bytes read so far, so use it only
/// on a stream that cannot time out. A server loop that polls with a receive timeout uses
/// [`LineReader`].
pub fn read_line(reader: &mut impl BufRead, max: usize) -> Result<Option<Vec<u8>>, LinkError> {
    LineReader::new(max).read(reader)
}

/// Reads lines from a stream whose reads can time out. Bytes read before a timeout stay in the
/// reader, so a line that arrives in pieces more than one poll apart is not lost.
#[derive(Debug)]
pub struct LineReader {
    buf: Vec<u8>,
    max: usize,
    started: Option<Instant>,
    patience: Option<Duration>,
}

impl LineReader {
    pub fn new(max: usize) -> Self {
        Self { buf: Vec::new(), max, started: None, patience: None }
    }

    /// How long the current unfinished line has been open. `None` when no line is in progress.
    pub fn partial_age(&self) -> Option<Duration> {
        self.started.map(|start| start.elapsed())
    }

    /// Return `Err(Timeout)` once a line has been open this long, even when bytes keep arriving.
    /// Without it a peer that sends one byte per poll holds the connection for ever.
    pub fn with_patience(mut self, patience: Duration) -> Self {
        self.patience = Some(patience);
        self
    }

    /// Change the limit that [`LineReader::with_patience`] sets.
    pub fn set_patience(&mut self, patience: Duration) {
        self.patience = Some(patience);
    }

    /// Read the next line. A receive timeout retains the partial line so the next call can
    /// continue it. An expired patience limit also retains the line and its age so the caller
    /// can close the connection. `Ok(None)` is a clean end of stream with no partial line.
    pub fn read(&mut self, reader: &mut impl BufRead) -> Result<Option<Vec<u8>>, LinkError> {
        loop {
            let available = match reader.fill_buf() {
                Ok(bytes) => bytes,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err.into()),
            };
            // A blocking read may return the rest of a line, or EOF, after its deadline.
            // Keep the unfinished line so the caller can recognize and close an expired request.
            if self.patience.zip(self.partial_age()).is_some_and(|(limit, age)| age >= limit) {
                return Err(LinkError::Timeout);
            }
            if available.is_empty() {
                // End of stream. A final line without a newline is still a line.
                if self.buf.is_empty() {
                    return Ok(None);
                }
                let line = self.finish();
                if line.len() > self.max {
                    return Err(LinkError::TooLarge);
                }
                return Ok(Some(line));
            }
            let newline = available.iter().position(|byte| *byte == b'\n');
            let take = newline.map_or(available.len(), |at| at + 1);
            if self.buf.len().saturating_add(take) > self.max.saturating_add(1) {
                return Err(LinkError::TooLarge);
            }
            self.buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            if self.started.is_none() {
                self.started = Some(Instant::now());
            }
            if self.patience.zip(self.partial_age()).is_some_and(|(limit, age)| age >= limit) {
                return Err(LinkError::Timeout);
            }
            if newline.is_some() {
                let mut line = self.finish();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if line.len() > self.max {
                    return Err(LinkError::TooLarge);
                }
                return Ok(Some(line));
            }
        }
    }

    fn finish(&mut self) -> Vec<u8> {
        self.started = None;
        std::mem::take(&mut self.buf)
    }
}

/// Parse one control line.
///
/// `Ok(None)` is a blank line (the caller skips it). `Err` is the existing
/// control-server reject text: one reply, then close.
pub fn parse_request(bytes: &[u8]) -> Result<Option<Request>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not a control request (invalid UTF-8); closing the connection".to_string())?;
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let msg: Value =
        serde_json::from_str(text).map_err(|err| format!("bad JSON ({err}); expected one JSON request object per line; closing the connection"))?;
    let Some(obj) = msg.as_object() else {
        return Err("not a control request (expected a JSON object); closing the connection".into());
    };
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Err("not a control request (missing string `method`); closing the connection".into());
    };
    if method.is_empty() {
        return Err("not a control request (missing string `method`); closing the connection".into());
    }
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    if !(id.is_null() || id.is_number() || id.is_string()) {
        return Err("not a control request (id must be a number, string, or null); closing the connection".into());
    }
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
    Ok(Some(Request { id, method: method.to_string(), params }))
}

pub fn params_object(params: &Value) -> Result<&Map<String, Value>, LinkError> {
    params.as_object().ok_or_else(|| LinkError::BadParams("params must be an object".into()))
}

pub fn auth_failure() -> Value {
    json!({"id": 0, "ok": false, "error": AUTH_ERROR})
}

pub fn auth_success(id: &Value) -> Value {
    let id = if id.is_null() { json!(0) } else { id.clone() };
    json!({"id": id, "ok": true, "result": {"authenticated": true}})
}

pub fn reply_ok(id: &Value, result: Value) -> Value {
    json!({"id": id, "ok": true, "result": result})
}

pub fn reply_err_text(id: &Value, error: &str) -> Value {
    json!({"id": id, "ok": false, "error": error})
}

pub fn reply_err(id: &Value, err: &LinkError) -> Value {
    json!({"id": id, "ok": false, "error": err.to_object()})
}

pub fn push_event(event: &str, seq: u64, data: Value) -> Value {
    json!({"event": event, "seq": seq, "data": data})
}

/// Write a reply line that a peer will read with the [`MAX_LINE`] limit. A value longer than the
/// limit is replaced by a `payload_too_large` reply that keeps the request `id`. When even that
/// does not fit, or the value has no `id` to answer, nothing is written and the result is
/// `Err(TooLarge)`. The limit counts the content without the newline, as the readers do.
pub fn write_reply_line(writer: &mut impl Write, value: &Value) -> Result<(), LinkError> {
    let mut bytes = serde_json::to_vec(value)?;
    if bytes.len() > MAX_LINE {
        let id = value.get("id").ok_or(LinkError::TooLarge)?;
        bytes = serde_json::to_vec(&reply_err(id, &LinkError::TooLarge))?;
        if bytes.len() > MAX_LINE {
            return Err(LinkError::TooLarge);
        }
    }
    bytes.push(b'\n');
    writer.write_all(&bytes)?;
    writer.flush()?;
    Ok(())
}

pub fn write_line(writer: &mut impl Write, value: &Value) -> Result<(), LinkError> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    writer.write_all(&bytes)?;
    writer.flush()?;
    Ok(())
}

pub fn protocols_overlap(min: u32, max: u32) -> bool {
    min <= max && min <= PROTOCOL_MAX && max >= PROTOCOL_MIN
}

pub fn write_cfrq(writer: &mut impl Write, header: &Value) -> Result<(), LinkError> {
    write_magic(writer, CFRQ, header)?;
    Ok(())
}

pub fn read_cfrq(reader: &mut impl Read) -> Result<Value, LinkError> {
    read_magic(reader, CFRQ)
}

/// The checks that [`write_cfrm`] makes before it writes a byte: the header is an object that fits
/// `BULK_HEADER_MAX`, and the payload fits `FRAME_PAYLOAD_MAX`. A record that fails them has put
/// nothing on the wire, so a caller may still send a different record. An error from `write_cfrm`
/// after this check passed came from the stream and may have left part of a record on it.
pub fn check_cfrm(header: &Value, payload: &[u8]) -> Result<(), LinkError> {
    cfrm_parts(header, payload).map(|_| ())
}

fn cfrm_parts(header: &Value, payload: &[u8]) -> Result<(Vec<u8>, u64), LinkError> {
    let header_bytes = header_bytes(header)?;
    let payload_len = u64::try_from(payload.len()).map_err(|_| LinkError::TooLarge)?;
    if payload_len > FRAME_PAYLOAD_MAX {
        return Err(LinkError::TooLarge);
    }
    Ok((header_bytes, payload_len))
}

pub fn write_cfrm(writer: &mut impl Write, header: &Value, payload: &[u8]) -> Result<(), LinkError> {
    let (header_bytes, payload_len) = cfrm_parts(header, payload)?;
    writer.write_all(CFRM)?;
    writer.write_all(&u32_len(&header_bytes)?.to_le_bytes())?;
    writer.write_all(&payload_len.to_le_bytes())?;
    writer.write_all(&header_bytes)?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

/// Read a `CFRM` record and reserve memory for its whole payload within the size limits.
/// The caller checks the header fields.
pub fn read_cfrm(reader: &mut impl Read) -> Result<(Value, Vec<u8>), LinkError> {
    let (header, payload_len) = read_cfrm_head(reader)?;
    let mut payload = vec![0u8; usize::try_from(payload_len).map_err(|_| LinkError::TooLarge)?];
    reader.read_exact(&mut payload)?;
    Ok((header, payload))
}

/// Everything of a `CFRM` record before its payload: the header and the payload's length.
pub(crate) fn read_cfrm_head(reader: &mut impl Read) -> Result<(Value, u64), LinkError> {
    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic)?;
    if &magic != CFRM {
        return Err(LinkError::Invalid("bulk reply magic".into()));
    }
    let header_len = read_u32(reader)?;
    if header_len > BULK_HEADER_MAX {
        return Err(LinkError::TooLarge);
    }
    let payload_len = read_u64(reader)?;
    if payload_len > FRAME_PAYLOAD_MAX {
        return Err(LinkError::TooLarge);
    }
    Ok((read_header(reader, header_len)?, payload_len))
}

/// Everything of a `CFPT` record before its payload.
pub(crate) fn write_cfpt_head(writer: &mut impl Write, header: &Value, payload_len: u64) -> Result<(), LinkError> {
    if payload_len > FRAME_PAYLOAD_MAX {
        return Err(LinkError::TooLarge);
    }
    let bytes = header_bytes(header)?;
    writer.write_all(CFPT)?;
    writer.write_all(&u32_len(&bytes)?.to_le_bytes())?;
    writer.write_all(&payload_len.to_le_bytes())?;
    writer.write_all(&bytes)?;
    Ok(())
}

/// What a peer sends on a bulk connection that is attached to a picture's ticket.
#[derive(Debug, PartialEq)]
pub(crate) enum PictureRecord {
    /// `CFPT`: a picture. Its payload of `payload_len` bytes has not been read yet.
    Put { header: Value, payload_len: u64 },
    /// `CFRQ`: a request for a result.
    Get { header: Value },
}

pub(crate) fn read_picture_record(reader: &mut impl Read) -> Result<PictureRecord, LinkError> {
    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic)?;
    let put = match &magic {
        CFPT => true,
        CFRQ => false,
        _ => return Err(LinkError::Invalid("bulk request magic".into())),
    };
    let header_len = read_u32(reader)?;
    if header_len > BULK_HEADER_MAX {
        return Err(LinkError::TooLarge);
    }
    if !put {
        return Ok(PictureRecord::Get { header: read_header(reader, header_len)? });
    }
    let payload_len = read_u64(reader)?;
    if payload_len > FRAME_PAYLOAD_MAX {
        return Err(LinkError::TooLarge);
    }
    Ok(PictureRecord::Put { header: read_header(reader, header_len)?, payload_len })
}

/// Read a payload of `len` bytes. The caller has compared `len` with the record's header. A payload
/// that there is no memory for is `Err(TooLarge)`.
pub(crate) fn read_payload(reader: &mut impl Read, len: u64) -> Result<Vec<u8>, LinkError> {
    let want = usize::try_from(len).map_err(|_| LinkError::TooLarge)?;
    let mut payload = Vec::new();
    payload.try_reserve_exact(want).map_err(|_| LinkError::TooLarge)?;
    if reader.take(len).read_to_end(&mut payload)? != want {
        return Err(LinkError::Io("the connection ended in the middle of a picture".into()));
    }
    Ok(payload)
}

fn write_magic(writer: &mut impl Write, magic: &[u8; 4], header: &Value) -> Result<(), LinkError> {
    let bytes = header_bytes(header)?;
    writer.write_all(magic)?;
    writer.write_all(&u32_len(&bytes)?.to_le_bytes())?;
    writer.write_all(&bytes)?;
    writer.flush()?;
    Ok(())
}

fn read_magic(reader: &mut impl Read, expect: &[u8; 4]) -> Result<Value, LinkError> {
    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic)?;
    if &magic != expect {
        return Err(LinkError::Invalid("bulk request magic".into()));
    }
    let len = read_u32(reader)?;
    if len > BULK_HEADER_MAX {
        return Err(LinkError::TooLarge);
    }
    read_header(reader, len)
}

fn header_bytes(header: &Value) -> Result<Vec<u8>, LinkError> {
    if !header.is_object() {
        return Err(LinkError::BadParams("bulk header must be an object".into()));
    }
    let bytes = serde_json::to_vec(header)?;
    if bytes.len() > usize::try_from(BULK_HEADER_MAX).unwrap_or(usize::MAX) {
        return Err(LinkError::TooLarge);
    }
    Ok(bytes)
}

fn u32_len(bytes: &[u8]) -> Result<u32, LinkError> {
    u32::try_from(bytes.len()).map_err(|_| LinkError::TooLarge)
}

fn read_u32(reader: &mut impl Read) -> Result<u32, LinkError> {
    let mut buf = [0u8; 4];
    reader.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

fn read_u64(reader: &mut impl Read) -> Result<u64, LinkError> {
    let mut buf = [0u8; 8];
    reader.read_exact(&mut buf)?;
    Ok(u64::from_le_bytes(buf))
}

fn read_header(reader: &mut impl Read, len: u32) -> Result<Value, LinkError> {
    let mut buf = vec![0u8; len as usize];
    reader.read_exact(&mut buf)?;
    let value: Value = serde_json::from_slice(&buf)?;
    if !value.is_object() {
        return Err(LinkError::BadParams("bulk header must be an object".into()));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn blank_and_request_round_trip() {
        assert!(parse_request(b"  \n").unwrap().is_none());
        let req = parse_request(br#"{"id":1,"method":"engine.execute","params":{"command":"x"}}"#).unwrap().unwrap();
        assert_eq!(req.method, "engine.execute");
        assert_eq!(req.id, json!(1));
        assert!(parse_request(b"[]").is_err());
        assert!(parse_request(b"{").is_err());
    }

    #[test]
    fn a_reply_over_the_line_limit_becomes_a_too_large_error_with_the_same_id() {
        let mut out = Vec::new();
        let small = reply_ok(&json!(3), json!({"a": 1}));
        write_reply_line(&mut out, &small).unwrap();
        assert_eq!(out, [serde_json::to_vec(&small).unwrap(), b"\n".to_vec()].concat(), "a reply inside the limit is written as it is");

        // The content is exactly MAX_LINE bytes: still inside.
        let overhead = serde_json::to_vec(&reply_ok(&json!(3), json!(""))).unwrap().len();
        let exact = reply_ok(&json!(3), json!("x".repeat(MAX_LINE - overhead)));
        assert_eq!(serde_json::to_vec(&exact).unwrap().len(), MAX_LINE);
        let mut out = Vec::new();
        write_reply_line(&mut out, &exact).unwrap();
        assert_eq!(out.len(), MAX_LINE + 1);

        let big = reply_ok(&json!(3), json!("x".repeat(MAX_LINE - overhead + 1)));
        let mut out = Vec::new();
        write_reply_line(&mut out, &big).unwrap();
        let line = read_line(&mut Cursor::new(out), MAX_LINE).unwrap().unwrap();
        let reply: Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(reply["id"], json!(3));
        assert_eq!(reply["ok"], json!(false));
        assert_eq!(reply["error"]["code"], json!("payload_too_large"));

        // No id to answer: nothing is written.
        let mut out = Vec::new();
        let anonymous = json!({"ok": true, "result": "x".repeat(MAX_LINE)});
        assert!(matches!(write_reply_line(&mut out, &anonymous), Err(LinkError::TooLarge)));
        assert!(out.is_empty());
        // An id so long that the error reply does not fit either.
        let huge_id = json!({"id": "i".repeat(MAX_LINE + 1), "ok": true});
        assert!(matches!(write_reply_line(&mut out, &huge_id), Err(LinkError::TooLarge)));
        assert!(out.is_empty());
    }

    #[test]
    fn a_last_line_without_a_newline_obeys_the_limit() {
        let at_limit = vec![b'a'; 8];
        let line = read_line(&mut Cursor::new(at_limit.clone()), 8).unwrap().unwrap();
        assert_eq!(line, at_limit);
        let over = vec![b'a'; 9];
        assert!(matches!(read_line(&mut Cursor::new(over), 8), Err(LinkError::TooLarge)));
        // The same bytes with a newline are refused too, so the two paths agree.
        let mut with_newline = vec![b'a'; 9];
        with_newline.push(b'\n');
        assert!(matches!(read_line(&mut Cursor::new(with_newline), 8), Err(LinkError::TooLarge)));
    }

    #[test]
    fn line_limit_and_crlf() {
        let mut cur = Cursor::new(b"abc\r\n".to_vec());
        let line = read_line(&mut cur, 8).unwrap().unwrap();
        assert_eq!(line, b"abc");
        let mut huge = vec![b'a'; 20];
        huge.push(b'\n');
        let mut cur = Cursor::new(huge);
        assert!(matches!(read_line(&mut cur, 8), Err(LinkError::TooLarge)));
    }

    /// A reader that hands out `chunks` and fails with a timeout after each one, like a socket
    /// with a receive timeout and a slow peer.
    struct Stuttering {
        chunks: std::collections::VecDeque<Vec<u8>>,
        pending_timeout: bool,
        current: Vec<u8>,
        pos: usize,
    }

    impl Stuttering {
        fn new(chunks: Vec<Vec<u8>>) -> Self {
            Self { chunks: chunks.into(), pending_timeout: false, current: Vec::new(), pos: 0 }
        }
    }

    impl Read for Stuttering {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            if self.pos >= self.current.len() {
                if self.pending_timeout {
                    self.pending_timeout = false;
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                let Some(next) = self.chunks.pop_front() else { return Ok(0) };
                self.current = next;
                self.pos = 0;
                if self.current.is_empty() {
                    return Err(std::io::ErrorKind::WouldBlock.into());
                }
                self.pending_timeout = true;
            }
            let n = out.len().min(self.current.len() - self.pos);
            out[..n].copy_from_slice(&self.current[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    fn collect_lines(chunks: Vec<Vec<u8>>, max: usize) -> Vec<Vec<u8>> {
        let mut reader = std::io::BufReader::with_capacity(4, Stuttering::new(chunks));
        let mut lines = LineReader::new(max);
        let mut got = Vec::new();
        loop {
            match lines.read(&mut reader) {
                Ok(Some(line)) => got.push(line),
                Ok(None) => return got,
                Err(LinkError::Timeout) => {}
                Err(other) => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_line_split_at_every_offset_survives_a_timeout() {
        let text = b"{\"id\":1,\"method\":\"link.hello\"}\r\n{\"id\":2}\n";
        let want = vec![b"{\"id\":1,\"method\":\"link.hello\"}".to_vec(), b"{\"id\":2}".to_vec()];
        for cut in 0..=text.len() {
            let chunks = vec![text[..cut].to_vec(), text[cut..].to_vec()];
            assert_eq!(collect_lines(chunks, 1024), want, "cut {cut}");
        }
        // Two cuts, and one byte at a time.
        for a in 0..text.len() {
            for b in a..text.len() {
                let chunks = vec![text[..a].to_vec(), text[a..b].to_vec(), text[b..].to_vec()];
                assert_eq!(collect_lines(chunks, 1024), want, "cuts {a} {b}");
            }
        }
        let bytes: Vec<Vec<u8>> = text.iter().map(|byte| vec![*byte]).collect();
        assert_eq!(collect_lines(bytes, 1024), want);
    }

    #[test]
    fn the_line_cap_holds_across_timeouts() {
        let mut reader = std::io::BufReader::new(Stuttering::new(vec![vec![b'a'; 6], vec![b'b'; 6], b"\n".to_vec()]));
        let mut lines = LineReader::new(8);
        let mut result = None;
        for _ in 0..8 {
            match lines.read(&mut reader) {
                Err(LinkError::Timeout) => {}
                other => {
                    result = Some(other);
                    break;
                }
            }
        }
        assert!(matches!(result, Some(Err(LinkError::TooLarge))), "{result:?}");
    }

    const TRICKLE_PAUSE: Duration = Duration::from_millis(10);

    /// One byte per read, a pause of at least [`TRICKLE_PAUSE`] each, and never a newline: a
    /// slow-loris peer whose reads never time out. After `budget` bytes the stream ends, so a
    /// reader that ignores its patience gets the bytes as a final line instead of waiting for ever.
    struct Trickle {
        reads: usize,
        budget: usize,
    }

    impl Read for Trickle {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            if self.reads == self.budget {
                return Ok(0);
            }
            std::thread::sleep(TRICKLE_PAUSE);
            self.reads += 1;
            out[0] = b'a';
            Ok(1)
        }
    }

    #[test]
    fn a_trickling_line_is_cut_by_patience() {
        let patience = Duration::from_millis(100);
        let mut reader = std::io::BufReader::with_capacity(1, Trickle { reads: 0, budget: 200 });
        let mut lines = LineReader::new(MAX_LINE).with_patience(patience);
        let got = lines.read(&mut reader);
        assert!(matches!(got, Err(LinkError::Timeout)), "{got:?}");
        // The line starts at the first byte, and each later byte arrives at least one pause after
        // the one before it, so the line is at least `patience` old once this many bytes are in.
        let most = 1 + usize::try_from(patience.as_millis() / TRICKLE_PAUSE.as_millis()).unwrap();
        let reads = reader.get_ref().reads;
        assert!(reads <= most, "patience let {reads} bytes in, at most {most} expected");
        assert!(lines.partial_age().is_some_and(|age| age >= patience));
    }

    fn assert_expired_partial_line(suffix: &[u8]) {
        let mut reader = std::io::BufReader::new(Stuttering::new(vec![b"abc".to_vec()]));
        let mut lines = LineReader::new(64).with_patience(Duration::from_secs(60));
        assert!(matches!(lines.read(&mut reader), Err(LinkError::Timeout)));
        // Age the first chunk without a timing-dependent sleep.
        lines.started = Some(Instant::now() - Duration::from_secs(120));
        let mut reader = Cursor::new(suffix);
        assert!(matches!(lines.read(&mut reader), Err(LinkError::Timeout)), "suffix {suffix:?}");
        assert!(lines.partial_age().is_some());
        assert_eq!(lines.buf, b"abc", "the expired partial line must stay available to the caller");
    }

    #[test]
    fn an_expired_partial_line_cannot_finish_with_newline() {
        assert_expired_partial_line(b"d\n");
    }

    #[test]
    fn an_expired_partial_line_cannot_finish_with_eof() {
        assert_expired_partial_line(b"");
    }

    #[test]
    fn zero_patience_rejects_even_a_complete_first_chunk() {
        let mut lines = LineReader::new(64).with_patience(Duration::ZERO);
        assert!(matches!(lines.read(&mut Cursor::new(b"abc\n")), Err(LinkError::Timeout)));
        assert!(lines.partial_age().is_some());
    }

    #[test]
    fn a_timely_partial_line_finishes_with_newline_or_eof() {
        for suffix in [b"d\r\n".as_slice(), b"".as_slice()] {
            let mut reader = std::io::BufReader::new(Stuttering::new(vec![b"abc".to_vec()]));
            let mut lines = LineReader::new(64).with_patience(Duration::from_secs(3600));
            // A receive timeout preserves the line and its deadline.
            assert!(matches!(lines.read(&mut reader), Err(LinkError::Timeout)));
            assert!(lines.partial_age().is_some());
            let mut reader = Cursor::new(suffix);
            let expected = if suffix.is_empty() { b"abc".as_slice() } else { b"abcd".as_slice() };
            assert_eq!(lines.read(&mut reader).unwrap().unwrap(), expected);
            assert!(lines.partial_age().is_none());
            assert!(matches!(lines.read(&mut reader), Ok(None)));
        }
    }

    #[test]
    fn partial_age_tracks_an_open_line() {
        let mut reader = std::io::BufReader::new(Stuttering::new(vec![b"abc".to_vec(), b"d\n".to_vec()]));
        let mut lines = LineReader::new(64);
        assert!(lines.partial_age().is_none());
        assert!(matches!(lines.read(&mut reader), Err(LinkError::Timeout)));
        assert!(lines.partial_age().is_some());
        assert_eq!(lines.read(&mut reader).unwrap().unwrap(), b"abcd");
        assert!(lines.partial_age().is_none());
    }

    #[test]
    fn bulk_round_trip() {
        let header = json!({"req": 7, "time_s": 1.5, "epoch": 3, "region": null});
        let mut buf = Vec::new();
        write_cfrq(&mut buf, &header).unwrap();
        let got = read_cfrq(&mut Cursor::new(&buf)).unwrap();
        assert_eq!(got["req"], json!(7));

        let mut buf = Vec::new();
        let reply = json!({"req": 7, "error": "no"});
        write_cfrm(&mut buf, &reply, b"").unwrap();
        let (h, payload) = read_cfrm(&mut Cursor::new(&buf)).unwrap();
        assert_eq!(h["error"], json!("no"));
        assert!(payload.is_empty());

        let mut buf = Vec::new();
        write_cfrm(&mut buf, &json!({"req": 1, "w": 2}), &[9, 8, 7]).unwrap();
        let (_h, payload) = read_cfrm(&mut Cursor::new(buf)).unwrap();
        assert_eq!(payload, vec![9, 8, 7]);
    }

    #[test]
    fn protocol_window() {
        assert!(protocols_overlap(1, 1));
        assert!(!protocols_overlap(2, 2));
        assert!(!protocols_overlap(2, 1));
    }
}
