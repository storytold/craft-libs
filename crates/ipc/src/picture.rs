//! Pictures from the client to the server, and results back (contract section 6.1).
//!
//! Server side. An app implements [`Pictures`] and starts its server with
//! [`Server::start_with_pictures`](crate::server::Server::start_with_pictures). The server mints the
//! tickets, compares every record with the layout that the client announced before it reserves
//! memory, and hands over whole pictures only.
//!
//! Client side. [`Client::picture_open`] announces a picture and asks for a ticket.
//! [`PictureClient`] opens the second connection, sends the picture and reads results.

use std::io::{BufReader, ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::InstanceRecord;
use crate::auth::is_lower_hex;
use crate::bulk::{attach_bulk, error_text};
use crate::client::{Client, Transport, is_timeout};
use crate::error::{ErrorObject, LinkError};
use crate::wire;

/// A server that takes pictures lists this capability in the `caps` of its instance record.
pub const PICTURES_CAP: &str = "pictures";

/// The time a transfer gets on top of its fixed limit: one second for each of these many bytes.
const BYTES_PER_SECOND: u64 = 8 * 1024 * 1024;
/// The longest one read or write of [`PictureClient`] waits before it looks at the stop flag again.
const SLICE: Duration = Duration::from_millis(100);
/// The most bytes that [`PictureClient`] hands to one write.
const WRITE_CHUNK: usize = 64 * 1024;

/// The extra time that a payload of `len` bytes gets.
pub(crate) fn transfer_time(len: u64) -> Duration {
    Duration::from_secs(len / BYTES_PER_SECOND)
}

/// How the bytes of a picture are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PictureFormat {
    /// Red, green, blue and alpha, 8 bits each, premultiplied alpha. On the wire `rgba8_premul`.
    Rgba8Premul,
    /// One value of 8 bits, such as a mask. On the wire `gray8`.
    Gray8,
}

impl PictureFormat {
    /// The name on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rgba8Premul => "rgba8_premul",
            Self::Gray8 => "gray8",
        }
    }

    /// The format with this name on the wire.
    pub fn parse(text: &str) -> Result<Self, LinkError> {
        match text {
            "rgba8_premul" => Ok(Self::Rgba8Premul),
            "gray8" => Ok(Self::Gray8),
            other => Err(LinkError::BadParams(format!("unknown picture format {other}"))),
        }
    }

    /// Bytes one pixel takes in a row.
    pub const fn bytes_per_pixel(self) -> u32 {
        match self {
            Self::Rgba8Premul => 4,
            Self::Gray8 => 1,
        }
    }
}

/// The size and format of a picture. A value of this type has passed the checks of
/// [`PictureLayout::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureLayout {
    w: u32,
    h: u32,
    stride: u32,
    format: PictureFormat,
}

impl PictureLayout {
    /// A picture of `w` by `h` pixels whose rows are `stride` bytes apart. `Err` when a side is 0, a
    /// row does not fit in `stride`, or the picture is larger than [`wire::FRAME_PAYLOAD_MAX`].
    pub fn new(w: u32, h: u32, stride: u32, format: PictureFormat) -> Result<Self, LinkError> {
        if w == 0 || h == 0 {
            return Err(LinkError::PayloadInvalid("a picture must be at least 1 by 1 pixel".into()));
        }
        if u64::from(stride) < u64::from(w) * u64::from(format.bytes_per_pixel()) {
            return Err(LinkError::PayloadInvalid("stride is smaller than one row of w pixels".into()));
        }
        let layout = Self { w, h, stride, format };
        if layout.byte_len() > wire::FRAME_PAYLOAD_MAX {
            return Err(LinkError::TooLarge);
        }
        Ok(layout)
    }

    /// Like [`PictureLayout::new`], with no bytes between the rows.
    pub fn packed(w: u32, h: u32, format: PictureFormat) -> Result<Self, LinkError> {
        let stride = w.checked_mul(format.bytes_per_pixel()).ok_or(LinkError::TooLarge)?;
        Self::new(w, h, stride, format)
    }

    /// Width in pixels.
    pub const fn w(&self) -> u32 {
        self.w
    }

    /// Height in pixels.
    pub const fn h(&self) -> u32 {
        self.h
    }

    /// Bytes from the start of one row to the start of the next.
    pub const fn stride(&self) -> u32 {
        self.stride
    }

    /// The pixel format.
    pub const fn format(&self) -> PictureFormat {
        self.format
    }

    /// `stride * h`, the length of the pixels in bytes.
    pub fn byte_len(&self) -> u64 {
        u64::from(self.stride) * u64::from(self.h)
    }

    /// Read `w`, `h`, `stride` and `format` from the parameters or the header of a record.
    pub(crate) fn from_object(object: &Map<String, Value>) -> Result<Self, LinkError> {
        let side = |key: &str| {
            object
                .get(key)
                .and_then(Value::as_u64)
                .and_then(|number| u32::try_from(number).ok())
                .ok_or_else(|| LinkError::BadParams(format!("{key} must be a 32 bit unsigned integer")))
        };
        let format = object.get("format").and_then(Value::as_str).ok_or_else(|| LinkError::BadParams("format is required".into()))?;
        Self::new(side("w")?, side("h")?, side("stride")?, PictureFormat::parse(format)?)
    }

    pub(crate) fn to_object(self) -> Map<String, Value> {
        let mut object = Map::new();
        object.insert("w".into(), self.w.into());
        object.insert("h".into(), self.h.into());
        object.insert("stride".into(), self.stride.into());
        object.insert("format".into(), self.format.as_str().into());
        object
    }

    /// The header of a record that carries this picture and answers or makes request `req`.
    pub(crate) fn to_header(self, req: &Value) -> Value {
        let mut header = self.to_object();
        header.insert("req".into(), req.clone());
        Value::Object(header)
    }
}

/// Pixels and their layout. The number of bytes always fits the layout.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    layout: PictureLayout,
    pixels: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture").field("layout", &self.layout).finish_non_exhaustive()
    }
}

impl Picture {
    /// `Err(PayloadInvalid)` when `pixels` is not `stride * h` bytes.
    pub fn new(layout: PictureLayout, pixels: Vec<u8>) -> Result<Self, LinkError> {
        if u64::try_from(pixels.len()).ok() != Some(layout.byte_len()) {
            return Err(LinkError::PayloadInvalid("the pixels are not stride * h bytes".into()));
        }
        Ok(Self { layout, pixels })
    }

    /// The size and format.
    pub const fn layout(&self) -> PictureLayout {
        self.layout
    }

    /// The rows, `stride` bytes each.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The rows, without a copy.
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }
}

/// The app side of pictures. The server answers `picture.open` and `picture.close` and serves the
/// connections that are attached to a ticket.
///
/// Every method runs on a connection thread with no time limit, like the methods of
/// [`Frames`](crate::server::Frames), and must return in bounded time. Calls can come from several
/// threads at once.
pub trait Pictures: Send + Sync {
    /// A client announced a picture. The layout is valid. On `Err` the client gets the error, no
    /// ticket exists and [`Pictures::close`] is not called for it.
    fn open(&self, ticket: &str, layout: &PictureLayout) -> Result<(), LinkError>;

    /// The whole picture arrived. Its layout is the one that was announced. On `Err` the client gets
    /// the error and may send the picture again. When the connection ends in the middle of a
    /// picture, this is not called.
    fn receive(&self, ticket: &str, picture: Picture) -> Result<(), LinkError>;

    /// The result `id` that was made from this picture.
    fn result(&self, ticket: &str, id: &str) -> Result<Picture, LinkError>;

    /// The client closed the picture or its control connection ended. Release everything held for
    /// the ticket. This is called a second time when the ticket closed during [`Pictures::receive`],
    /// after `receive` has returned, also when it returned an error.
    fn close(&self, ticket: &str);
}

impl Client {
    /// `picture.open`. Announces a picture and gives its ticket, which is valid until
    /// [`Client::picture_close`] or until this connection ends. The two failures are those of
    /// [`Client::call_reply`].
    pub fn picture_open(&mut self, layout: &PictureLayout, timeout: Duration) -> Result<Result<String, ErrorObject>, LinkError> {
        let mut params = layout.to_object();
        params.insert("len".into(), layout.byte_len().into());
        let result = match self.call_reply("picture.open", Value::Object(params), timeout)? {
            Ok(result) => result,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let ticket = result.get("ticket").and_then(Value::as_str).filter(|text| text.len() == 32 && is_lower_hex(text));
        ticket.map(|text| Ok(text.to_string())).ok_or_else(|| LinkError::Invalid("picture.open ticket is not 32 hex characters".into()))
    }

    /// `picture.close`. The server releases the picture and everything made from it.
    pub fn picture_close(&mut self, ticket: &str, timeout: Duration) -> Result<Result<(), ErrorObject>, LinkError> {
        Ok(self.call_reply("picture.close", json!({"ticket": ticket}), timeout)?.map(|_| ()))
    }
}

/// The second connection of contract section 6.1, attached to one picture's ticket.
///
/// The methods wait for the server, so call them on a thread that may wait. Each has a time limit
/// and looks at a `stop` flag about ten times a second. The outer `Err` of a method is the
/// connection: drop the client. The inner `Err` is the text the server answered.
pub struct PictureClient {
    reader: BufReader<Transport>,
    next_req: u64,
    timeout: Duration,
}

impl PictureClient {
    /// Open a bulk connection for `ticket` with one timeout for authentication and attach. Each
    /// later call gets that timeout plus one second for each 8 MiB of the picture. The base
    /// timeout is capped at [`wire::REPLY_DEADLINE_SECS`].
    pub fn attach(record: &InstanceRecord, ticket: &str, timeout: Duration) -> Result<Self, LinkError> {
        let timeout = timeout.min(Duration::from_secs(wire::REPLY_DEADLINE_SECS));
        Ok(Self { reader: attach_bulk(record, ticket, timeout)?, next_req: 1, timeout })
    }

    /// Send the picture and wait until the server has it. When `stop` is set, the call ends with
    /// `Err`. The server drops a picture of which only a part arrived. It keeps one that arrived whole
    /// before the call ended, so close the ticket with [`Client::picture_close`] to be sure that the
    /// picture is released.
    ///
    /// The server closes the connection if it refuses the header. If the app refuses the picture,
    /// the client can send it again on the same connection.
    pub fn send(&mut self, picture: &Picture, stop: &AtomicBool) -> Result<Result<(), String>, LinkError> {
        let layout = picture.layout();
        let req = self.request_id()?;
        let mut paced = self.paced(layout.byte_len(), stop);
        wire::write_cfpt_head(&mut paced, &layout.to_header(&json!(req)), layout.byte_len())?;
        if let Err(err) = paced.write_all(picture.pixels()) {
            // A server that refused the header can close while the client is still writing.
            if matches!(err.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::InvalidInput)
                && !stop.load(Ordering::SeqCst)
                && let Ok(Err(refusal)) = read_answer(&mut paced, req)
            {
                return Ok(Err(refusal));
            }
            return Err(err.into());
        }
        match read_answer(&mut paced, req)? {
            Ok((_, 0)) => Ok(Ok(())),
            Ok(_) => Err(LinkError::Invalid("the answer to a picture has a payload".into())),
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    /// Read the result `id`. A result whose layout is not `expect` is refused before memory is
    /// reserved for it, as `Err(PayloadInvalid)`.
    pub fn result(&mut self, id: &str, expect: &PictureLayout, stop: &AtomicBool) -> Result<Result<Picture, String>, LinkError> {
        let req = self.request_id()?;
        let mut paced = self.paced(expect.byte_len(), stop);
        wire::write_cfrq(&mut paced, &json!({"req": req, "id": id}))?;
        let (header, payload_len) = match read_answer(&mut paced, req)? {
            Ok(answer) => answer,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if PictureLayout::from_object(&header)? != *expect || payload_len != expect.byte_len() {
            return Err(LinkError::PayloadInvalid("the result does not have the expected size and format".into()));
        }
        Picture::new(*expect, wire::read_payload(&mut paced, payload_len)?).map(Ok)
    }

    fn request_id(&mut self) -> Result<u64, LinkError> {
        let req = self.next_req;
        self.next_req = req.checked_add(1).ok_or_else(|| LinkError::Invalid("request id overflow".into()))?;
        Ok(req)
    }

    fn paced<'a>(&'a mut self, len: u64, stop: &'a AtomicBool) -> Paced<'a> {
        Paced { deadline: Instant::now() + self.timeout + transfer_time(len), reader: &mut self.reader, stop }
    }
}

/// The header of a record and the length of its payload.
type Head = (Map<String, Value>, u64);

/// The start of the answer to request `req`, or the text of an error record.
fn read_answer(reader: &mut impl Read, req: u64) -> Result<Result<Head, String>, LinkError> {
    let (header, payload_len) = wire::read_cfrm_head(reader)?;
    let Value::Object(header) = header else {
        return Err(LinkError::Invalid("bulk header must be an object".into()));
    };
    if header.get("req").and_then(Value::as_u64) != Some(req) {
        return Err(LinkError::Invalid("reply req does not match the request".into()));
    }
    match header.get("error") {
        Some(_) if payload_len != 0 => Err(LinkError::Invalid("an error record has a payload".into())),
        Some(message) => error_text(message).map(Err),
        None => Ok(Ok((header, payload_len))),
    }
}

/// Reads and writes until a deadline, and ends early when the stop flag is set.
struct Paced<'a> {
    reader: &'a mut BufReader<Transport>,
    deadline: Instant,
    stop: &'a AtomicBool,
}

impl Paced<'_> {
    /// How long the next read or write may wait.
    fn turn(&self) -> std::io::Result<Duration> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "the transfer was stopped"));
        }
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        // A socket timeout of less than a microsecond is rounded to 0, which means no timeout.
        Ok(left.clamp(Duration::from_millis(1), SLICE))
    }
}

impl Read for Paced<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let wait = self.turn()?;
            self.reader.get_ref().arm_recv_timeout(Some(wait))?;
            match self.reader.read(out) {
                Err(err) if is_timeout(&err) => {}
                other => return other,
            }
        }
    }
}

impl Write for Paced<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let chunk = &buf[..buf.len().min(WRITE_CHUNK)];
        loop {
            let wait = self.turn()?;
            self.reader.get_ref().arm_send_timeout(Some(wait))?;
            match self.reader.get_mut().write(chunk) {
                Err(err) if is_timeout(&err) => {}
                other => return other,
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.reader.get_mut().flush()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn a_layout_holds_whole_rows_and_stays_under_the_limit() {
        let rgba = PictureFormat::Rgba8Premul;
        for (w, h, stride, format, accepted) in [
            (4, 3, 16, rgba, true),
            (4, 3, 20, rgba, true),
            (4, 3, 15, rgba, false),
            (4, 3, 4, PictureFormat::Gray8, true),
            (0, 3, 16, rgba, false),
            (4, 0, 16, rgba, false),
            (8192, 8192, 32768, rgba, true),
            (8192, 8193, 32768, rgba, false),
            (u32::MAX, u32::MAX, u32::MAX, PictureFormat::Gray8, false),
        ] {
            assert_eq!(PictureLayout::new(w, h, stride, format).is_ok(), accepted, "{w} x {h}, stride {stride}, {format:?}");
        }
        assert!(matches!(PictureLayout::packed(u32::MAX, 1, rgba), Err(LinkError::TooLarge)));
        assert!(Picture::new(PictureLayout::packed(2, 2, rgba).unwrap(), vec![0; 15]).is_err());
    }

    /// The bytes of a whole `CFPT` record, as section 6.1 gives them.
    const RECORD: &[u8] = b"CFPT\x38\0\0\0\x08\0\0\0\0\0\0\0{\"format\":\"rgba8_premul\",\"h\":1,\"req\":7,\"stride\":8,\"w\":2}abcdefgh";

    #[test]
    fn a_picture_record_has_these_bytes() {
        let layout = PictureLayout::packed(2, 1, PictureFormat::Rgba8Premul).unwrap();
        let mut written = Vec::new();
        wire::write_cfpt_head(&mut written, &layout.to_header(&json!(7)), 8).unwrap();
        written.extend(b"abcdefgh");
        let mut reader = Cursor::new(RECORD);
        let wire::PictureRecord::Put { header, payload_len } = wire::read_picture_record(&mut reader).unwrap() else {
            panic!("the record is a picture");
        };
        assert_eq!(PictureLayout::from_object(header.as_object().unwrap()).unwrap(), layout);
        assert_eq!(payload_len, 8);
        assert_eq!(wire::read_payload(&mut reader, payload_len).unwrap(), b"abcdefgh");
        // The order of the keys in a JSON object is free, so the head and the header are compared apart.
        assert_eq!(written.len(), RECORD.len());
        assert_eq!(written[..16], RECORD[..16]);
        assert_eq!(serde_json::from_slice::<Value>(&written[16..written.len() - 8]).unwrap(), header);
    }

    #[test]
    fn a_picture_that_ends_early_is_an_error() {
        let mut reader = Cursor::new(&RECORD[..RECORD.len() - 1]);
        assert!(wire::read_picture_record(&mut reader).is_ok());
        assert!(matches!(wire::read_payload(&mut reader, 8), Err(LinkError::Io(_))));
        let mut long = b"CFPT\x02\0\0\0".to_vec();
        long.extend((wire::FRAME_PAYLOAD_MAX + 1).to_le_bytes());
        long.extend(b"{}");
        assert!(matches!(wire::read_picture_record(&mut Cursor::new(long)), Err(LinkError::TooLarge)));
    }
}
