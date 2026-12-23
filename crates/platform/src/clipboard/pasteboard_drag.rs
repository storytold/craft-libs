//! The macOS side of a drag to another app: the pasteboard types a [`ClipCopy`](crate::clipboard::ClipCopy)'s parts go
//! under before their bytes are made, and a type's data when it is asked for. The names and the data come from the code
//! a clipboard write uses, so a drop and a paste give another app the same formats.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use super::backend::Decode;
use super::pasteboard::{Item, PNG_TYPE, item, type_names};
use super::plan::Plan;
use super::types::{Flavor, RGBA8, URI_LIST};
use crate::drag_out::DragPart;

/// What a drag offers on the pasteboard.
pub(crate) struct PasteboardDrag {
    parts: Vec<DragPart>,
    decode: Option<Mutex<Decode>>,
}

impl PasteboardDrag {
    /// An offer of `parts`, best first, with the app's PNG decoder.
    pub(crate) fn new(parts: Vec<DragPart>, decode: Option<Decode>) -> Self {
        Self { parts, decode: decode.map(Mutex::new) }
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
                Plan::new(made.iter().copied(), decode.as_deref())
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

    /// `picture` in the format the drag's picture is given to the system in.
    #[cfg(target_os = "macos")]
    pub(crate) fn picture(picture: &crate::clipboard::ClipboardImage) -> Option<Vec<u8>> {
        super::pasteboard::tiff(picture)
    }
}
