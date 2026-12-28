//! RFB 3.8 (VNC) client wire protocol codec covering `SecurityType::None`, Raw pixel updates,
//! DesktopSize (`-223`), ExtendedDesktopSize (`-308`), QEMU pointer-mode (`-257`), and QEMU
//! extended clipboard (`0xC0A1E5CE`).
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_gzip::InflateError;
use std::io::{self, Read, Write};

/// RFB 3.8 protocol version banner.
pub const PROTOCOL_VERSION: &[u8; 12] = b"RFB 003.008\n";

/// Maximum framebuffer width or height accepted by [`dimensions_valid`] and [`Frame::new_checked`].
pub const MAX_DIMENSION: usize = 8192;

/// Maximum pixel count (`width * height`) accepted by [`dimensions_valid`] and [`Frame::new_checked`].
pub const MAX_PIXELS: usize = 16_777_216;

/// Maximum server desktop name or clipboard payload size read from the wire (1 MiB).
pub const MAX_SERVER_STRING_BYTES: usize = 1024 * 1024;

/// QEMU pointer-mode (`-257`) neutral relative coordinate payload (`(0x7fff, 0x7fff)`), used to
/// report button presses without injecting relative cursor motion.
pub const RELATIVE_POINTER_STILL: [u8; 4] = [0x7f, 0xff, 0x7f, 0xff];

/// Return true when `width × height` is non-empty and within [`MAX_DIMENSION`] and [`MAX_PIXELS`].
pub const fn dimensions_valid(width: usize, height: usize) -> bool {
    width > 0
        && height > 0
        && width <= MAX_DIMENSION
        && height <= MAX_DIMENSION
        && match width.checked_mul(height) {
            Some(pixels) => pixels <= MAX_PIXELS,
            None => false,
        }
}

/// A dirty sub-rectangle within a framebuffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl DirtyRect {
    /// Return the smallest rectangle enclosing both `self` and `other`.
    pub fn union(self, other: Self) -> Self {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self.x.saturating_add(self.width).max(other.x.saturating_add(other.width));
        let y1 = self.y.saturating_add(self.height).max(other.y.saturating_add(other.height));
        Self { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }
    }
}

/// Tightly packed 8-bit RGBA framebuffer (alpha forced to `255` on incoming Raw updates).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Frame {
    /// Allocate a zeroed RGBA framebuffer if `width × height` passes [`dimensions_valid`].
    pub fn new_checked(width: usize, height: usize) -> io::Result<Self> {
        check(dimensions_valid(width, height))?;
        Ok(Self { width, height, pixels: vec![0; width * height * 4] })
    }
}

/// Options for [`handshake_none`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HandshakeOptions {
    /// Advertise the QEMU extended clipboard pseudo-encoding (`0xC0A1E5CE`).
    pub extended_clipboard: bool,
}

impl HandshakeOptions {
    /// Construct handshake options with explicit extended-clipboard advertisement.
    pub const fn new(extended_clipboard: bool) -> Self {
        Self { extended_clipboard }
    }
}

fn read_bytes<const N: usize>(s: &mut impl Read) -> io::Result<[u8; N]> {
    let mut buf = [0u8; N];
    s.read_exact(&mut buf)?;
    Ok(buf)
}

fn read_u16(s: &mut impl Read) -> io::Result<usize> {
    Ok(u16::from_be_bytes(read_bytes(s)?) as usize)
}

fn check(valid: bool) -> io::Result<()> {
    if valid { Ok(()) } else { Err(io::Error::new(io::ErrorKind::InvalidData, "unsupported RFB response")) }
}

fn skip_server_string(s: &mut impl Read) -> io::Result<()> {
    let len = u32::from_be_bytes(read_bytes(s)?) as usize;
    check(len <= MAX_SERVER_STRING_BYTES)?;
    let mut remaining = len;
    let mut scratch = [0u8; 4096];
    while remaining > 0 {
        let take = remaining.min(scratch.len());
        s.read_exact(&mut scratch[..take])?;
        remaining -= take;
    }
    Ok(())
}

/// Perform an RFB 3.8 `SecurityType::None` shared handshake, configure 32-bit RGBX little-endian
/// pixel format, and advertise supported encodings. Returns the server's initial `(width, height)`.
pub fn handshake_none(stream: &mut (impl Read + Write), options: HandshakeOptions) -> io::Result<(usize, usize)> {
    check(&read_bytes::<12>(stream)? == PROTOCOL_VERSION)?;
    stream.write_all(PROTOCOL_VERSION)?;
    stream.flush()?;
    // Server sends security-type count followed by that many type codes; select None (1) if offered.
    let count = read_bytes::<1>(stream)?[0] as usize;
    check(count > 0)?;
    let mut offered = vec![0u8; count];
    stream.read_exact(&mut offered)?;
    check(offered.contains(&1))?;
    stream.write_all(&[1])?;
    stream.flush()?;
    check(read_bytes::<4>(stream)? == [0; 4])?;
    // Shared viewer (`shared-flag = 1`).
    stream.write_all(&[1])?;
    stream.flush()?;
    let width = read_u16(stream)?;
    let height = read_u16(stream)?;
    read_bytes::<16>(stream)?;
    skip_server_string(stream)?;
    // SetPixelFormat: 32bpp, depth 24, little-endian, true-color, RGB shifts 0/8/16.
    stream.write_all(&[0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0])?;
    // SetEncodings: Raw (0), DesktopSize (-223), ExtendedDesktopSize (-308), QEMU pointer mode (-257).
    let mut encodings = vec![2, 0, 0, 4, 0, 0, 0, 0, 255, 255, 255, 33, 255, 255, 254, 204, 255, 255, 254, 255];
    if options.extended_clipboard {
        encodings[3] = 5;
        encodings.extend([0xc0, 0xa1, 0xe5, 0xce]);
    }
    stream.write_all(&encodings)?;
    stream.flush()?;
    Ok((width, height))
}

/// Encode an RFB `FramebufferUpdateRequest` (message type `3`).
pub fn framebuffer_update_request(incremental: bool, width: u16, height: u16) -> [u8; 10] {
    let [a, b] = width.to_be_bytes();
    let [c, d] = height.to_be_bytes();
    [3, incremental as u8, 0, 0, 0, 0, a, b, c, d]
}

/// Encode an RFB `KeyEvent` (message type `4`).
pub fn key_event(keysym: u32, down: bool) -> [u8; 8] {
    let [a, b, c, d] = keysym.to_be_bytes();
    [4, down as u8, 0, 0, a, b, c, d]
}

/// Encode an RFB `PointerEvent` (message type `5`).
pub fn pointer_event(x: u16, y: u16, buttons: u8) -> [u8; 6] {
    let [a, b] = x.to_be_bytes();
    let [c, d] = y.to_be_bytes();
    [5, buttons, a, b, c, d]
}

/// Encode an RFB `PointerEvent` carrying button state only while the guest pointer is relative.
pub const fn relative_pointer_buttons_event(buttons: u8) -> [u8; 6] {
    let [a, b, c, d] = RELATIVE_POINTER_STILL;
    [5, buttons, a, b, c, d]
}

/// Encode an RFB `SetDesktopSize` request (message type `251`) for one screen, returning `None`
/// if `width × height` is outside [`dimensions_valid`].
pub fn set_desktop_size_request(width: u16, height: u16) -> Option<[u8; 24]> {
    if !dimensions_valid(width as usize, height as usize) {
        return None;
    }
    let mut msg = [0u8; 24];
    msg[0] = 251;
    msg[6] = 1;
    for at in [2, 16] {
        msg[at..at + 2].copy_from_slice(&width.to_be_bytes());
        msg[at + 2..at + 4].copy_from_slice(&height.to_be_bytes());
    }
    Some(msg)
}

/// Encode a standard RFB `ClientCutText` message (message type `6`) carrying ISO 8859-1 (Latin-1)
/// text per RFC 6143 §7.5.6. Returns `None` if any character is outside Latin-1 or the byte length
/// exceeds `u32::MAX`.
pub fn client_cut_text(text: &str) -> Option<Vec<u8>> {
    let mut latin1 = Vec::with_capacity(text.len());
    for ch in text.chars() {
        latin1.push(u8::try_from(u32::from(ch)).ok()?);
    }
    let len = u32::try_from(latin1.len()).ok()?;
    let mut msg = Vec::with_capacity(8 + latin1.len());
    msg.extend_from_slice(&[6, 0, 0, 0]);
    msg.extend_from_slice(&len.to_be_bytes());
    msg.extend_from_slice(&latin1);
    Some(msg)
}

/// Encode a QEMU extended clipboard request asking the server to provide plain UTF-8 text.
pub const fn extended_clipboard_request_text() -> [u8; 12] {
    [6, 0, 0, 0, 255, 255, 255, 252, 2, 0, 0, 1]
}

/// Result of parsing a QEMU extended `ServerCutText` payload (where the RFB length was negative).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardEvent {
    /// Non-text, capability advertisement, empty, or malformed message to ignore.
    Ignore,
    /// Server advertised plain text availability; client may send [`extended_clipboard_request_text`].
    NotifyTextAvailable,
    /// Server provided valid plain UTF-8 text within the byte cap.
    ProvideText(String),
    /// Decompressed clipboard payload exceeded `max_text_bytes`.
    TooLarge { limit: usize },
    /// Clipboard text contained an interior NUL byte.
    ContainsNul,
}

/// Parse one QEMU extended clipboard message payload (`data` is the `len.unsigned_abs()` bytes
/// following the negative `ServerCutText` length field).
pub fn parse_extended_clipboard(data: &[u8], max_text_bytes: usize) -> ClipboardEvent {
    const TEXT: u32 = 1;
    const CAPS: u32 = 1 << 24;
    const NOTIFY: u32 = 1 << 27;
    const PROVIDE: u32 = 1 << 28;

    let Some((flags, packed)) = data.split_first_chunk::<4>() else {
        return ClipboardEvent::Ignore;
    };
    let flags = u32::from_be_bytes(*flags);
    if flags & CAPS != 0 || flags & TEXT == 0 {
        return ClipboardEvent::Ignore;
    }
    if flags & NOTIFY != 0 {
        return ClipboardEvent::NotifyTextAvailable;
    }
    if flags & PROVIDE == 0 {
        return ClipboardEvent::Ignore;
    }
    let limit = max_text_bytes.saturating_add(4);
    let plain = match craft_gzip::inflate_zlib(packed, limit) {
        Ok(bytes) => bytes,
        Err(InflateError::LimitExceeded { .. }) => return ClipboardEvent::TooLarge { limit: max_text_bytes },
        Err(_) => return ClipboardEvent::Ignore,
    };
    let Some((len, text)) = plain.split_first_chunk::<4>() else {
        return ClipboardEvent::Ignore;
    };
    let Some(text) = text.get(..u32::from_be_bytes(*len) as usize) else {
        return ClipboardEvent::Ignore;
    };
    let Ok(text) = std::str::from_utf8(text) else {
        return ClipboardEvent::Ignore;
    };
    let text = text.trim_end_matches('\0');
    if text.is_empty() {
        ClipboardEvent::Ignore
    } else if text.contains('\0') {
        ClipboardEvent::ContainsNul
    } else {
        ClipboardEvent::ProvideText(text.to_owned())
    }
}

/// Server-to-client RFB message header decoded by [`read_server_message`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ServerMessage {
    /// Message type `0`: a framebuffer update follows; call [`read_framebuffer_update`].
    FramebufferUpdate,
    /// Message type `2`: terminal bell.
    Bell,
    /// Message type `3`: clipboard text (`len < 0` marks a QEMU extended clipboard payload).
    ServerCutText { len: i32, data: Vec<u8> },
}

/// Read the next server-to-client RFB message. For [`ServerMessage::FramebufferUpdate`], the
/// caller must immediately consume the update body with [`read_framebuffer_update`].
pub fn read_server_message(stream: &mut impl Read) -> io::Result<ServerMessage> {
    match read_bytes::<1>(stream)?[0] {
        0 => Ok(ServerMessage::FramebufferUpdate),
        2 => Ok(ServerMessage::Bell),
        3 => {
            read_bytes::<3>(stream)?;
            let len = i32::from_be_bytes(read_bytes(stream)?);
            let abs = len.unsigned_abs() as usize;
            check(abs <= MAX_SERVER_STRING_BYTES)?;
            let mut data = vec![0u8; abs];
            stream.read_exact(&mut data)?;
            Ok(ServerMessage::ServerCutText { len, data })
        }
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected RFB message")),
    }
}

/// Pseudo-rectangle event observed during [`read_framebuffer_update`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RectangleEvent {
    /// Guest pointer mode changed (`true` = relative PS/2 movement only, `false` = absolute).
    PointerMode { relative: bool },
    /// Framebuffer was resized to `(width, height)`.
    Resized { width: usize, height: usize },
    /// Server rejected a client `SetDesktopSize` request with non-zero status (`!= 4`).
    ResizeRejected { status: usize },
}

/// Summary returned by [`read_framebuffer_update`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct UpdateSummary {
    /// Number of non-pointer-mode rectangles in this update.
    pub picture_rectangles: usize,
    /// Bounding box of Raw pixel rectangles applied, or `None` if resized or empty.
    pub dirty: Option<DirtyRect>,
    /// True when a `DesktopSize` or `ExtendedDesktopSize` resize occurred (caller should request
    /// a non-incremental full frame next).
    pub resized: bool,
}

/// Consume the body of an RFB `FramebufferUpdate` (after message type `0` has been read),
/// updating `frame` in place for Raw rectangles and resizes and reporting pseudo-rectangle events
/// to `on_event`.
pub fn read_framebuffer_update(stream: &mut impl Read, frame: &mut Frame, on_event: &mut impl FnMut(RectangleEvent)) -> io::Result<UpdateSummary> {
    read_bytes::<1>(stream)?;
    let count = read_u16(stream)?;
    let mut picture_rectangles = count;
    let mut dirty: Option<DirtyRect> = None;
    let mut resized = false;

    for _ in 0..count {
        let x = read_u16(stream)?;
        let y = read_u16(stream)?;
        let w = read_u16(stream)?;
        let h = read_u16(stream)?;
        match i32::from_be_bytes(read_bytes(stream)?) {
            -257 => {
                picture_rectangles -= 1;
                on_event(RectangleEvent::PointerMode { relative: x == 0 });
            }
            -223 => {
                *frame = Frame::new_checked(w, h)?;
                dirty = None;
                resized = true;
                on_event(RectangleEvent::Resized { width: w, height: h });
            }
            -308 => {
                let screens = read_bytes::<4>(stream)?[0] as usize;
                let mut skip = vec![0u8; screens * 16];
                stream.read_exact(&mut skip)?;
                if y == 0 {
                    if (w, h) != (frame.width, frame.height) {
                        *frame = Frame::new_checked(w, h)?;
                        dirty = None;
                        resized = true;
                        on_event(RectangleEvent::Resized { width: w, height: h });
                    }
                } else if x == 1 && y != 4 {
                    on_event(RectangleEvent::ResizeRejected { status: y });
                }
            }
            0 => {
                check(x + w <= frame.width && y + h <= frame.height)?;
                if w > 0 && h > 0 {
                    let rect = DirtyRect { x, y, width: w, height: h };
                    dirty = Some(dirty.map_or(rect, |prev| prev.union(rect)));
                    for line in y..y + h {
                        let offset = (line * frame.width + x) * 4;
                        let dst = &mut frame.pixels[offset..offset + w * 4];
                        stream.read_exact(dst)?;
                        for alpha in dst.iter_mut().skip(3).step_by(4) {
                            *alpha = 255;
                        }
                    }
                }
            }
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected RFB encoding")),
        }
    }

    Ok(UpdateSummary { picture_rectangles, dirty, resized })
}

/// Tracks Shift state and active shifted ASCII letters so an RFB server (such as QEMU) does not
/// infer a mismatched guest Caps Lock state when a client sends lowercase ASCII letter keysyms
/// while Shift is held.
#[derive(Clone, Debug, Default)]
pub struct ShiftLetterState {
    shift: [bool; 2],
    capitals: u32,
    lowers: u32,
}

impl ShiftLetterState {
    /// Translate a keysym press/release, returning the uppercase ASCII keysym when Shift is held
    /// on initial press, keeping the same case across auto-repeat presses while held, and
    /// releasing the exact matching keysym on release.
    pub fn translate(&mut self, sym: u32, down: bool) -> u32 {
        const SHIFTS: [u32; 2] = [0xffe1, 0xffe2];
        if let Some(side) = SHIFTS.iter().position(|shift| *shift == sym) {
            self.shift[side] = down;
            return sym;
        }
        let Some(bit) = sym.checked_sub(u32::from(b'a')).filter(|letter| *letter < 26).map(|letter| 1u32 << letter) else {
            return sym;
        };
        let capital = if down {
            if self.capitals & bit != 0 {
                true
            } else if self.lowers & bit != 0 {
                false
            } else if self.shift.contains(&true) {
                self.capitals |= bit;
                true
            } else {
                self.lowers |= bit;
                false
            }
        } else {
            let was_capital = self.capitals & bit != 0;
            self.capitals &= !bit;
            self.lowers &= !bit;
            was_capital
        };
        if capital { sym - 32 } else { sym }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ClipboardEvent, DirtyRect, Frame, HandshakeOptions, RectangleEvent, ServerMessage, ShiftLetterState, framebuffer_update_request,
        handshake_none, parse_extended_clipboard, read_framebuffer_update, read_server_message, set_desktop_size_request,
    };
    use craft_gzip::Level;
    use std::io::{self, Cursor, Read, Write};

    struct MockWire {
        rx: Cursor<Vec<u8>>,
        tx: Vec<u8>,
    }

    impl Read for MockWire {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.rx.read(buf)
        }
    }

    impl Write for MockWire {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.tx.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn validates_canvas_bounds_and_resize_requests() {
        assert!(Frame::new_checked(0, 480).is_err());
        assert!(Frame::new_checked(8192, 8192).is_err());
        assert!(Frame::new_checked(1920, 1080).is_ok());

        let msg = set_desktop_size_request(1024, 768).unwrap();
        assert_eq!(msg, [251, 0, 4, 0, 3, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 0, 3, 0, 0, 0, 0, 0]);
        assert!(set_desktop_size_request(0, 768).is_none());
        assert!(set_desktop_size_request(8192, 8192).is_none());
        assert_eq!(framebuffer_update_request(true, 640, 480), [3, 1, 0, 0, 0, 0, 2, 128, 1, 224]);
    }

    #[test]
    fn handshake_and_framebuffer_update_decode_raw_and_pseudo_rectangles() {
        // Multi-type security offer [2, 2, 1] still selects None (1).
        let mut wire =
            MockWire { rx: Cursor::new([b"RFB 003.008\n\x02\x02\x01\0\0\0\0\x00\x02\x00\x01".as_slice(), &[0; 20]].concat()), tx: Vec::new() };
        let (w, h) = handshake_none(&mut wire, HandshakeOptions::new(true)).unwrap();
        assert_eq!((w, h), (2, 1));
        assert!(wire.tx.ends_with(&[0xc0, 0xa1, 0xe5, 0xce]));

        let mut frame = Frame::new_checked(2, 1).unwrap();
        let mut stream = Cursor::new(
            [
                // Type 0 update with 3 rects: PointerMode(relative=true) + Raw 1x1 at (1,0) + unchanged ExtendedDesktopSize (2x1)
                &[0u8, 0, 0, 3][..],
                &[0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 254, 255][..],
                &[0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0][..],
                &[10, 20, 30, 0][..],
                &[0, 0, 0, 0, 0, 2, 0, 1, 255, 255, 254, 204][..],
                &[0, 0, 0, 0][..],
            ]
            .concat(),
        );
        assert_eq!(read_server_message(&mut stream).unwrap(), ServerMessage::FramebufferUpdate);
        let mut events = Vec::new();
        let summary = read_framebuffer_update(&mut stream, &mut frame, &mut |ev| events.push(ev)).unwrap();
        assert_eq!(summary.picture_rectangles, 2);
        assert_eq!(summary.dirty, Some(DirtyRect { x: 1, y: 0, width: 1, height: 1 }));
        assert!(!summary.resized);
        assert_eq!(events, vec![RectangleEvent::PointerMode { relative: true }]);
        assert_eq!(&frame.pixels[4..8], &[10, 20, 30, 255]);
    }

    #[test]
    fn extended_clipboard_messages_are_text_only_and_bounded() {
        const MAX: usize = 64 * 1024;
        let provide = |text: &[u8]| {
            let mut body = Vec::with_capacity(4 + text.len());
            body.extend_from_slice(&(text.len() as u32).to_be_bytes());
            body.extend_from_slice(text);
            let mut msg = vec![0x10, 0, 0, 1];
            msg.extend_from_slice(&craft_gzip::deflate_zlib(&body, Level::Fast).unwrap());
            msg
        };
        assert_eq!(parse_extended_clipboard(&[0x1b, 0, 0, 1, 0, 0, 0, 0], MAX), ClipboardEvent::Ignore);
        assert_eq!(parse_extended_clipboard(&[8, 0, 0, 1], MAX), ClipboardEvent::NotifyTextAvailable);
        for ignored in [&[8, 0, 0, 2][..], &[8, 0, 0], &[0x10, 0, 0, 1, 1, 2, 3], &provide(b"")] {
            assert_eq!(parse_extended_clipboard(ignored, MAX), ClipboardEvent::Ignore);
        }
        assert_eq!(parse_extended_clipboard(&provide("caf\u{e9}\0".as_bytes()), MAX), ClipboardEvent::ProvideText("caf\u{e9}".into()));
        assert_eq!(parse_extended_clipboard(&provide(b"\xff\0"), 2), ClipboardEvent::Ignore);
        assert_eq!(parse_extended_clipboard(&provide(b"a\0b"), MAX), ClipboardEvent::ContainsNul);
        assert_eq!(parse_extended_clipboard(&provide(&vec![b'a'; MAX + 1]), MAX), ClipboardEvent::TooLarge { limit: MAX });

        // Standard ClientCutText encodes Latin-1 and rejects non-Latin-1 code points.
        assert_eq!(super::client_cut_text("caf\u{e9}"), Some(vec![6, 0, 0, 0, 0, 0, 0, 4, b'c', b'a', b'f', 0xe9]));
        assert_eq!(super::client_cut_text("\u{2603}"), None);
    }

    #[test]
    fn shift_letter_state_tracks_uppercase_press_and_release() {
        const SHIFT: u32 = 0xffe1;
        let mut state = ShiftLetterState::default();
        assert_eq!([state.translate(0x61, true), state.translate(0x61, false)], [0x61, 0x61]);
        assert_eq!([state.translate(SHIFT, true), state.translate(0x72, true)], [SHIFT, 0x52]);
        // Auto-repeat after Shift release preserves the active uppercase keysym until release.
        assert_eq!([state.translate(SHIFT, false), state.translate(0x72, true), state.translate(0x72, false)], [SHIFT, 0x52, 0x52]);
        assert_eq!([state.translate(0xffe2, true), state.translate(0x7a, true)], [0xffe2, 0x5a]);
    }
}
