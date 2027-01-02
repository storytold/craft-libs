//! Which press of the shutter a photo came from: the frame number a camera records within one press
//! in continuous drive ([`CaptureSequence`]). Sony only for now.
//!
//! **Sony** (the MakerNote IFD: header-less in ARWs, after a 12-byte `SONY DSC ` header in JPEGs and
//! HEIFs). The tag names come from the public ExifTool tag-name documentation (Sony table); what their
//! values mean comes from real files, not from any implementation: 911 HIFs from an ILCE-7M5 (a7 V),
//! one week shot in continuous drive, and an earlier 220 from the same card that include single shots.
//!
//! | Tag | Layout | Meaning (confirmed) |
//! |---|---|---|
//! | `0xb049` ReleaseMode | int16u | 0 a single shot, 2 continuous drive |
//! | `0xb04a` SequenceNumber | int16u | the frame's number within one press of the shutter: 1, 2, 3…, back to 1 on the next press; 0 for a single shot |
//!
//! On those files the frame number never skipped: 475 presses in the 911, from 1 to 32 frames each.
//! Other drive modes' values are kept as they are ([`Drive::Other`]) and not interpreted.
//!
//! **Pre-capture** (the a7 V only). The enciphered `0x9400` block (each byte stored as `p³ mod 249`) is 436
//! bytes on that body; its byte `0x0182` is 255 on a frame the camera buffered before the shutter was fully
//! pressed, and 0 otherwise. Found on 214 a7 V ARWs shot for the purpose: in the two pre-capture bursts
//! (half-pressed, then fully pressed after 1 s) the first 12 and 13 frames read 255 and every frame from
//! the full press on reads 0; no frame of any other set (single shots, bursts with pre-capture off, or on
//! without a half-press) reads 255. Another body, or another block length, isn't read.

use crate::focus::sony_maker_note;
use craft_tiff::{Ifd, Tiff};
use serde::{Deserialize, Serialize};

/// How the shutter was released, and the photo's frame number within that press.
///
/// Built with [`CaptureSequence::new`]: more of what a camera records about a press may be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CaptureSequence {
    /// The drive mode the photo was taken in.
    pub drive: Drive,
    /// The photo's frame within one press of the shutter, from 1; 0 for a single shot.
    pub frame: u32,
    /// Whether the camera buffered this frame before the shutter was fully pressed (pre-capture):
    /// `None` when the body's records aren't known to say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_capture: Option<bool>,
}

/// The camera's drive mode (Sony ReleaseMode).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Drive {
    /// One photo per press (0).
    Single,
    /// Photos for as long as the shutter is held (2).
    Continuous,
    /// Another value, kept as the camera wrote it: its meaning hasn't been checked on files.
    Other(u16),
}

impl CaptureSequence {
    /// A photo taken in `drive` as frame `frame` of its press (0 for a single shot).
    pub fn new(drive: Drive, frame: u32) -> Self {
        Self { drive, frame, pre_capture: None }
    }

    /// The same, with whether the frame was pre-captured (`None`: the body's records aren't known to say).
    #[must_use]
    pub fn with_pre_capture(mut self, pre_capture: Option<bool>) -> Self {
        self.pre_capture = pre_capture;
        self
    }

    /// The frame number within a press of the shutter, when the photo was taken in continuous drive as
    /// part of one (1 is a press's first frame); `None` for a single shot or another drive mode.
    pub fn press_frame(&self) -> Option<u32> {
        (self.drive == Drive::Continuous && self.frame >= 1).then_some(self.frame)
    }
}

/// Whether a camera as the catalog names it (`"SONY ILCE-7M5"`: the Exif Make, a space, the Model) is
/// one whose files can carry a frame number, so a photo from any other camera is never opened to look.
pub fn camera_supported(camera: &str) -> bool {
    camera.trim().get(..4).is_some_and(|m| m.eq_ignore_ascii_case("SONY"))
}

/// Names what [`read`] decodes, so a record of "looked, found nothing" made by this decoder is not
/// trusted by one that knows more.
pub fn decoder_tag() -> String {
    "sony-sequence-v2".to_string()
}

pub(crate) const RELEASE_MODE: u16 = 0xb049;
pub(crate) const SEQUENCE_NUMBER: u16 = 0xb04a;
pub(crate) const TAG_9400: u16 = 0x9400;
/// The `0x9400` block's length on the a7 V, and the offset of its pre-capture byte.
pub(crate) const A7V_9400_LEN: usize = 436;
const A7V_PRE_CAPTURE: usize = 0x0182;

/// The drive mode and frame number a file's maker note records, or `None` (another maker, or either
/// tag missing). `data` is the TIFF stream the maker note's offsets refer to (a whole raw, or an Exif block).
pub fn read(data: &[u8], tiff: &Tiff, make: Option<&str>, model: Option<&str>) -> Option<CaptureSequence> {
    let mn = sony_maker_note(data, tiff, make?)?;
    sony(&mn.ifd, model)
}

/// Whether an a7 V frame was pre-captured, from its `0x9400` block; `None` for another body, or a block of
/// another length or with another value at the offset (a layout this wasn't checked on).
fn pre_capture(ifd: &Ifd, model: Option<&str>) -> Option<bool> {
    if model.map(str::trim) != Some("ILCE-7M5") {
        return None;
    }
    let block = ifd.bytes(TAG_9400).filter(|b| b.len() == A7V_9400_LEN)?;
    match crate::focus::decipher(*block.get(A7V_PRE_CAPTURE)?) {
        0 => Some(false),
        255 => Some(true),
        _ => None,
    }
}

/// Decode the tags of a parsed Sony maker-note IFD.
pub(crate) fn sony(ifd: &Ifd, model: Option<&str>) -> Option<CaptureSequence> {
    let short = |tag: u16| ifd.value(tag)?.get_u64(0).and_then(|v| u16::try_from(v).ok());
    let drive = match short(RELEASE_MODE)? {
        0 => Drive::Single,
        2 => Drive::Continuous,
        v => Drive::Other(v),
    };
    Some(CaptureSequence::new(drive, u32::from(short(SEQUENCE_NUMBER)?)).with_pre_capture(pre_capture(ifd, model)))
}

#[cfg(test)]
mod tests;
