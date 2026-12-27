//! The macOS side of a drag to another app: the pasteboard types a [`ClipCopy`](crate::clipboard::ClipCopy)'s parts go
//! under before their bytes are made, and a type's data when it is asked for. The names and the data come from the code
//! a clipboard write uses, so a drop and a paste give another app the same formats.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::backend::Decode;
use super::pasteboard::{Item, PNG_TYPE, TIFF_TYPE, item, type_names};
use super::plan::{Plan, ReadPng};
use super::types::{ClipboardImage, Flavor, RGBA8, URI_LIST};
use crate::drag_out::DragPart;

/// What the app's decoder made of the drag's PNGs. A receiver asks for each type on its own, and each request plans the
/// parts again.
#[derive(Default)]
struct Decoded {
    pngs: Vec<DecodedPng>,
    /// Whether the drag has ended, after which no pixels are kept.
    ended: bool,
}

/// One PNG the decoder was given.
struct DecodedPng {
    /// Where its bytes are and how many. The drag's parts keep them there.
    place: (usize, usize),
    /// Whether the decoder read it.
    readable: bool,
    /// Its pixels, when it was read for another type than the bitmap's, until the bitmap is made from them.
    pixels: Option<ClipboardImage>,
}

/// What a drag offers on the pasteboard.
pub(crate) struct PasteboardDrag {
    parts: Vec<DragPart>,
    decode: Option<Mutex<Decode>>,
    /// Never locked while the decoder runs, so the end of the drag does not wait for it.
    decoded: Mutex<Decoded>,
}

impl PasteboardDrag {
    /// An offer of `parts`, best first, with the app's PNG decoder.
    pub(crate) fn new(parts: Vec<DragPart>, decode: Option<Decode>) -> Self {
        Self { parts, decode: decode.map(Mutex::new), decoded: Mutex::default() }
    }

    fn decoded(&self) -> MutexGuard<'_, Decoded> {
        self.decoded.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets go of the pixels held for a type not asked for yet, and holds none from now on. The system can keep the
    /// offer long after the drag, until its pasteboard is used again. Every type can still be asked for.
    pub(crate) fn release_pixels(&self) {
        let mut decoded = self.decoded();
        decoded.ended = true;
        for png in &mut decoded.pngs {
            png.pixels = None;
        }
    }

    /// The pixels `decode` reads from `png`, or a single pixel in their place when only whether it can be read matters
    /// (`whole` is `false`). `None` when it can't. Called with the decoder locked, so one PNG is read at a time.
    fn read(&self, decode: &Decode, png: &[u8], whole: bool) -> Option<ClipboardImage> {
        let stand_in = || ClipboardImage { width: 1, height: 1, rgba: vec![0; 4] };
        let place = (png.as_ptr().addr(), png.len());
        let mut known = false;
        if let Some(held) = self.decoded().pngs.iter_mut().find(|held| held.place == place) {
            if !held.readable {
                return None;
            }
            if !whole {
                return Some(stand_in());
            }
            if let Some(pixels) = held.pixels.take() {
                return Some(pixels);
            }
            known = true;
        }
        let image = decode(png).filter(ClipboardImage::is_whole);
        let readable = image.is_some();
        let (given, pixels) = if whole { (image, None) } else { (readable.then(stand_in), image) };
        if !known {
            let mut decoded = self.decoded();
            let pixels = pixels.filter(|_| !decoded.ended);
            decoded.pngs.push(DecodedPng { place, readable, pixels });
        }
        given
    }

    /// The pasteboard types of the parts, best first, each once, with the index of the part it was first named by. No
    /// part is made. A part known to hold nothing gives none. The order is known only from the parts' MIME types,
    /// so a PNG the decoder can't read may put the bitmap's type earlier than a write would.
    fn named(&self) -> Vec<(usize, &'static str)> {
        let mut named: Vec<(usize, &'static str)> = Vec::new();
        for (index, part) in self.parts.iter().enumerate().filter(|(_, part)| part.may_hold()) {
            for name in type_names(part.mime(), self.decode.is_some()) {
                if !named.iter().any(|&(_, held)| held == name) {
                    named.push((index, name));
                }
            }
        }
        named
    }

    /// The pasteboard types of the drag's one typed item, best first.
    pub(crate) fn types(&self) -> Vec<String> {
        self.named().into_iter().map(|(_, name)| name.to_owned()).collect()
    }

    /// The files of the first file list that names an existing one, and whether they come before every type, as a write
    /// orders them. The system takes a file item per file when the drag starts, so this makes the file lists.
    pub(crate) fn files(&self) -> Option<(Vec<PathBuf>, bool)> {
        let first = self.named().first().map(|&(index, _)| index);
        self.parts.iter().enumerate().filter(|(_, part)| part.mime() == URI_LIST).find_map(|(index, part)| {
            let plan = Plan::new(part.flavor(), None);
            let (_, paths) = plan.files()?;
            Some((paths.to_vec(), first.is_none_or(|first| index < first)))
        })
    }

    /// The data of the pasteboard type `name`: what a write of the parts sets it to. Parts are made in order, only
    /// those the type's data depends on, and only until one gives data. `None` when none does.
    pub(crate) fn data(&self, name: &str) -> Option<Vec<u8>> {
        // Whether a write keeps a PNG its decoder can't read depends on whether pixels come before it.
        let decides =
            |mime: &str| type_names(mime, self.decode.is_some()).contains(&name) || (self.decode.is_some() && name == PNG_TYPE && mime == RGBA8);
        let mut made: Vec<&Flavor> = Vec::new();
        for part in self.parts.iter().filter(|part| decides(part.mime())) {
            made.extend(part.flavor());
            // The plan of the parts made so far picks the same flavor for the type as the plan of them all: later
            // flavors never replace an earlier one that gives data.
            let plan = {
                let decode = self.decode.as_ref().map(|decode| decode.lock().unwrap_or_else(PoisonError::into_inner));
                // Only the TIFF is made from the pixels.
                let read = decode.as_deref().map(|decode| move |png: &[u8]| self.read(decode, png, name == TIFF_TYPE));
                Plan::with_reader(made.iter().copied(), read.as_ref().map(|read| read as &ReadPng<'_>))
            };
            let data = plan.parts.iter().find_map(|part| item(part, name)).map(|(_, item)| match item {
                Item::String(text) => text.into_owned().into_bytes(),
                Item::Data(data) => data.into_owned(),
            });
            if data.is_some() {
                return data;
            }
        }
        None
    }

    #[cfg(all(test, feature = "clipboard-system"))]
    pub(super) fn decoder_is_unlocked(&self) -> bool {
        self.decode.as_ref().is_none_or(|decode| decode.try_lock().is_ok())
    }

    #[cfg(all(test, feature = "clipboard-system"))]
    pub(super) fn can_release_pixels(&self) -> bool {
        self.decoded.try_lock().is_ok()
    }

    /// `picture` in the format the drag's picture is given to the system in.
    #[cfg(target_os = "macos")]
    pub(crate) fn picture(picture: &crate::clipboard::ClipboardImage) -> Option<Vec<u8>> {
        super::pasteboard::tiff(picture)
    }
}
