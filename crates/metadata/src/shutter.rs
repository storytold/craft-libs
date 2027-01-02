//! Which shutter took a photo, and the camera's count of mechanical shutter releases ([`Shutter`]). Sony a7 V
//! (ILCE-7M5) only for now.
//!
//! **Sony a7 V** (the MakerNote IFD, as [`crate::sequence`] reads it). What the values mean comes from real files,
//! not from any implementation: 217 a7 V ARWs, among them single shots taken for the purpose with the electronic
//! shutter, the mechanical shutter with the electronic front curtain, and the mechanical shutter without it.
//!
//! | Where | Layout | Meaning (confirmed) |
//! |---|---|---|
//! | `0x9400` block (436 bytes, enciphered as `p³ mod 249`), bytes `0x43` and `0xd8` | int8u, equal | 1 the electronic shutter, 0 the mechanical one |
//! | `0x201a` ElectronicFrontCurtainShutter | int32u | with the mechanical shutter: 1 the electronic front curtain, 0 a mechanical one |
//! | `0x9050` block (256 bytes, enciphered the same way), bytes `0x0a..0x0e` | int32u, little-endian | the count of mechanical releases, on a mechanical frame; not a count on an electronic one |
//!
//! Byte `0xc4` of the `0x9400` block agreed on every file (0 electronic, 16 mechanical, 48 mechanical with the
//! electronic front curtain); it isn't read. On consecutive mechanical frames the count went up by one; on electronic
//! frames the same bytes held 0, 32 or unrelated values, so no count is given for them.

use crate::focus::{decipher, sony_maker_note};
use craft_tiff::{Ifd, Tiff};
use serde::{Deserialize, Serialize};

/// The shutter a photo was taken with, and the camera's count of mechanical releases when the file holds one.
///
/// Built with [`Shutter::new`]: more of what a camera records about its shutter may be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Shutter {
    pub kind: ShutterKind,
    /// The camera's count of mechanical shutter releases, this one included: only on a mechanical frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

impl Shutter {
    /// A photo taken with the `kind` shutter, and the camera's count of mechanical releases if the file holds one.
    pub fn new(kind: ShutterKind, count: Option<u32>) -> Self {
        Self { kind, count }
    }
}

/// Which shutter exposed the photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShutterKind {
    /// The sensor's readout alone: no moving curtain.
    Electronic,
    /// The mechanical shutter, with the exposure started electronically (electronic front curtain).
    ElectronicFrontCurtain,
    /// The mechanical shutter, both curtains.
    Mechanical,
}

pub(crate) const FRONT_CURTAIN: u16 = 0x201a;
pub(crate) const TAG_9050: u16 = 0x9050;
const A7V_9400_LEN: usize = 436;
pub(crate) const A7V_9050_LEN: usize = 256;
/// More releases than a shutter is rated for many times over: a value past it is not a count.
const MAX_COUNT: u32 = 10_000_000;

/// Whether a camera as the catalog names it (`"SONY ILCE-7M5"`: the Exif Make, a space, the Model) is one whose files
/// are known to say which shutter took them, so a photo from any other camera is never opened to look.
pub fn camera_supported(camera: &str) -> bool {
    let mut words = camera.split_whitespace();
    words.next().is_some_and(|m| m.eq_ignore_ascii_case("SONY"))
        && words.next().is_some_and(|m| m.eq_ignore_ascii_case("ILCE-7M5"))
        && words.next().is_none()
}

/// The shutter a file's maker note records, or `None` (another maker or body, or no record of it). `data` is the
/// TIFF stream the maker note's offsets refer to (a whole raw, or an Exif block).
pub fn read(data: &[u8], tiff: &Tiff, make: Option<&str>, model: Option<&str>) -> Option<Shutter> {
    let mn = sony_maker_note(data, tiff, make?)?;
    sony(&mn.ifd, model)
}

/// The shutter of an a7 V frame from its parsed Sony maker-note IFD; `None` for another body, or blocks of another
/// length or with values this wasn't checked on.
pub(crate) fn sony(ifd: &Ifd, model: Option<&str>) -> Option<Shutter> {
    if model.map(str::trim) != Some("ILCE-7M5") {
        return None;
    }
    let block = ifd.bytes(crate::sequence::TAG_9400).filter(|b| b.len() == A7V_9400_LEN)?;
    let (a, b) = (decipher(*block.get(0x43)?), decipher(*block.get(0xd8)?));
    let kind = match (a, b) {
        (1, 1) => ShutterKind::Electronic,
        (0, 0) => match ifd.value(FRONT_CURTAIN)?.get_u64(0)? {
            1 => ShutterKind::ElectronicFrontCurtain,
            0 => ShutterKind::Mechanical,
            _ => return None,
        },
        _ => return None,
    };
    let count = ifd
        .bytes(TAG_9050)
        .filter(|b| kind != ShutterKind::Electronic && b.len() == A7V_9050_LEN)
        .and_then(|b| {
            let mut v = [0u8; 4];
            for (o, x) in v.iter_mut().zip(b.get(0x0a..0x0e)?) {
                *o = decipher(*x);
            }
            Some(u32::from_le_bytes(v))
        })
        .filter(|n| (1..MAX_COUNT).contains(n));
    Some(Shutter::new(kind, count))
}

#[cfg(test)]
mod tests;
