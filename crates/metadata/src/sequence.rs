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
        Self { drive, frame }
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
    "sony-sequence-v1".to_string()
}

pub(crate) const RELEASE_MODE: u16 = 0xb049;
pub(crate) const SEQUENCE_NUMBER: u16 = 0xb04a;

/// The drive mode and frame number a file's maker note records, or `None` (another maker, or either
/// tag missing). `data` is the TIFF stream the maker note's offsets refer to (a whole raw, or an Exif block).
pub fn read(data: &[u8], tiff: &Tiff, make: Option<&str>) -> Option<CaptureSequence> {
    let mn = sony_maker_note(data, tiff, make?)?;
    sony(&mn.ifd)
}

/// Decode the tags of a parsed Sony maker-note IFD.
pub(crate) fn sony(ifd: &Ifd) -> Option<CaptureSequence> {
    let short = |tag: u16| ifd.value(tag)?.get_u64(0).and_then(|v| u16::try_from(v).ok());
    let drive = match short(RELEASE_MODE)? {
        0 => Drive::Single,
        2 => Drive::Continuous,
        v => Drive::Other(v),
    };
    Some(CaptureSequence::new(drive, u32::from(short(SEQUENCE_NUMBER)?)))
}

#[cfg(test)]
mod tests;
