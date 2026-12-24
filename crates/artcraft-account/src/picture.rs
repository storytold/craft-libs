//! One picture in the library: what a tile shows, and its file.
use crate::{
    account::plain_text,
    clock::CancelToken,
    config::is_this_computer,
    error::{Error, ErrorKind},
    http::{Wait, too_large},
    service::Core,
};
use craft_image_codecs::{Format, detect, probe_allocation_size};
use craft_suite_account::Secret;
use serde_json::Value;
use std::{
    fmt,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The only remote host a picture is downloaded from.
const PICTURE_HOST: &str = "https://cdn-2.fakeyou.com/";
/// Longer than any address the server builds.
const MAX_ADDRESS: usize = 4096;
/// Longer than a title anyone reads in a tile.
const MAX_TITLE: usize = 1000;
/// What stands in the address of a small picture where its width goes.
const WIDTH: &str = "{WIDTH}";
/// How wide a small picture is, in pixels.
const SMALL: &str = "256";

/// The most a file may hold.
#[derive(Clone, Copy)]
struct Limits {
    bytes: u64,
    pixels: u64,
    wait: Wait,
}

const WHOLE: Limits = Limits { bytes: 32 * 1024 * 1024, pixels: 100_000_000, wait: Wait::Picture };
const THUMBNAIL: Limits = Limits { bytes: 2 * 1024 * 1024, pixels: 4_194_304, wait: Wait::Request };
/// A picture made here. There is no other way for the app to get it, so the limits are higher.
#[cfg(feature = "generate")]
const MADE: Limits = Limits { bytes: 128 * 1024 * 1024, pixels: 100_000_000, wait: Wait::MadePicture };

/// Downloads a picture that was made here.
#[cfg(feature = "generate")]
pub(crate) fn fetch_made(core: &Core, address: &Secret, cancel: &CancelToken) -> Result<PictureFile, Error> {
    fetch(core, address, MADE, cancel)
}

/// The kinds of picture the library gives to an app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PictureFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
}

impl PictureFormat {
    /// From the name the server gives a file's type.
    fn named(name: &str) -> Option<Self> {
        match name {
            "png" => Some(Self::Png),
            "jpg" => Some(Self::Jpeg),
            "gif" => Some(Self::Gif),
            "webp" => Some(Self::WebP),
            _ => None,
        }
    }

    /// From the file itself.
    fn of(bytes: &[u8]) -> Option<Self> {
        match detect(bytes)? {
            Format::Png => Some(Self::Png),
            Format::Jpeg => Some(Self::Jpeg),
            Format::Gif => Some(Self::Gif),
            Format::WebP => Some(Self::WebP),
            _ => None,
        }
    }
}

/// A picture in a list. [`crate::Library::thumbnail`] and [`crate::Library::download`] get its files.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Picture {
    /// The server's identifier. It tells two pictures apart.
    pub id: String,
    /// The person's title for it. Many pictures have none.
    pub title: Option<String>,
    /// When it was made or uploaded.
    pub created: Option<SystemTime>,
    /// The width and height in pixels. The list of all pictures does not give them.
    pub size: Option<(u32, u32)>,
    /// What the list says the file is. The downloaded file has the final say.
    pub format: Option<PictureFormat>,
    /// Where the file is. `Debug` does not show it.
    address: Secret,
    /// Where the small version is.
    small: Option<Secret>,
}

impl Picture {
    /// Whether ArtCraft has a small version of it. There is none of a WebP picture.
    pub fn has_thumbnail(&self) -> bool {
        self.small.is_some()
    }

    /// `None` when the entry does not say that it is a picture, or has no identifier or no address.
    pub(crate) fn read(entry: &Value) -> Option<Self> {
        entry.get("media_class").and_then(Value::as_str).filter(|class| *class == "image")?;
        let text = |field: &str| entry.pointer(field)?.as_str();
        let pixels = |field: &str| u32::try_from(entry.get(field)?.as_u64()?).ok().filter(|&n| n > 0);
        let created = |time: &str| {
            let second = time.parse::<jiff::Timestamp>().ok()?.as_second();
            UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(second).ok()?))
        };
        Some(Self {
            id: plain_text(entry.get("token")?)?,
            title: text("/maybe_title").map(|title| for_one_line(title, MAX_TITLE)).filter(|title| !title.is_empty()),
            created: text("/created_at").and_then(created),
            size: pixels("maybe_frame_width").zip(pixels("maybe_frame_height")),
            format: text("/media_type").and_then(PictureFormat::named),
            address: Secret::new(text("/media_links/cdn_url")?),
            small: text("/media_links/maybe_thumbnail_template").map(|pattern| Secret::new(pattern.replace(WIDTH, SMALL))),
        })
    }

    pub(crate) fn whole(&self, core: &Core, cancel: &CancelToken) -> Result<PictureFile, Error> {
        fetch(core, &self.address, WHOLE, cancel)
    }

    pub(crate) fn thumbnail(&self, core: &Core, cancel: &CancelToken) -> Result<Option<PictureFile>, Error> {
        self.small.as_ref().map(|address| fetch(core, address, THUMBNAIL, cancel)).transpose()
    }
}

/// Text of a person as one line of up to `longest` characters.
pub(crate) fn for_one_line(text: &str, longest: usize) -> String {
    let line: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(longest).collect();
    line.trim().to_owned()
}

/// A downloaded picture. Its first bytes were checked. The pixels were not decoded.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PictureFile {
    pub format: PictureFormat,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for PictureFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PictureFile").field("format", &self.format).field("bytes", &self.bytes.len()).finish()
    }
}

fn fetch(core: &Core, address: &Secret, limits: Limits, cancel: &CancelToken) -> Result<PictureFile, Error> {
    if !is_picture_address(address.expose(), core.local) {
        return Err(Error::new(ErrorKind::UnknownAddress, "ArtCraft gave an address for this picture that is not known, so it was not opened"));
    }
    checked(core.http.picture(address.expose(), limits.bytes, limits.wait, cancel)?, limits.pixels)
}

/// Whether a picture may be downloaded from there. With a `local` service only this computer is
/// asked, so a test never reaches the picture host.
fn is_picture_address(address: &str, local: bool) -> bool {
    let plain = address.len() <= MAX_ADDRESS && address.bytes().all(|b| b.is_ascii_graphic());
    let known = if local {
        address.strip_prefix("http://").and_then(|rest| rest.split_once('/')).is_some_and(|(host, _)| is_this_computer(host))
    } else {
        address.starts_with(PICTURE_HOST)
    };
    plain && known
}

/// Accepts a picture of a known kind with up to `pixels` pixels in every frame.
fn checked(bytes: Vec<u8>, pixels: u64) -> Result<PictureFile, Error> {
    let unusable = || Error::new(ErrorKind::NotAPicture, "the file from ArtCraft is not a picture that can be read");
    let format = PictureFormat::of(&bytes).ok_or_else(unusable)?;
    let (width, height) = probe_allocation_size(&bytes).map_err(|_| unusable())?;
    if u64::from(width) * u64::from(height) > pixels {
        return Err(too_large());
    }
    Ok(PictureFile { format, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_picture_host_is_asked() {
        assert!(is_picture_address("https://cdn-2.fakeyou.com/media/a.png", false));
        for other in [
            "http://cdn-2.fakeyou.com/media/a.png",
            "https://cdn-2.fakeyou.com.example/a.png",
            "https://cdn-2.fakeyou.com@example.com/a.png",
            "https://cdn-2.fakeyou.com:444/a.png",
            "https://example.com/https://cdn-2.fakeyou.com/a.png",
            "https://cdn-2.fakeyou.com/a b.png",
            "http://127.0.0.1:80/a.png",
            "",
        ] {
            assert!(!is_picture_address(other, false), "{other}");
        }
    }

    #[test]
    fn a_service_on_this_computer_gives_pictures_of_this_computer_only() {
        assert!(is_picture_address("http://127.0.0.1:80/a.png", true));
        for other in ["https://cdn-2.fakeyou.com/a.png", "http://192.0.2.1:80/a.png", "http://127.0.0.1:80@example.com/a.png"] {
            assert!(!is_picture_address(other, true), "{other}");
        }
    }
}
