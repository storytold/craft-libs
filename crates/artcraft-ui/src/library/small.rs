//! The small pictures of the tiles: which ones the panel wants, and the ones it keeps.

use std::collections::{HashMap, HashSet};
use std::fmt;

use egui::TextureHandle;

use super::view::{LibraryPicture, LibraryPictureId};

/// How many small pictures are kept at most, unless more tiles are in view.
const MOST: usize = 200;

/// The small version of a picture, for its tile.
#[derive(Clone)]
#[non_exhaustive]
pub enum SmallPicture {
    /// The picture, decoded by the app off the interface thread. The tile shows its middle square.
    Ready(TextureHandle),
    /// It could not be loaded. The tile shows a picture icon until the person presses Refresh.
    Failed,
}

impl fmt::Debug for SmallPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SmallPicture::Ready(texture) => f.debug_tuple("Ready").field(&texture.size()).finish(),
            SmallPicture::Failed => f.write_str("Failed"),
        }
    }
}

#[derive(Clone, Debug)]
struct Kept {
    picture: SmallPicture,
    /// The last look at the tiles in which the picture was in view.
    seen: u64,
}

/// The small pictures the panel keeps: [`MOST`] of them, or as many as there are tiles in view when that is more.
#[derive(Clone, Debug, Default)]
pub(crate) struct SmallPictures {
    kept: HashMap<LibraryPictureId, Kept>,
    /// The ones the app was asked for and has not given.
    asked: HashSet<LibraryPictureId>,
    /// The pictures of the tiles in view that can have a small version.
    in_view: Vec<LibraryPictureId>,
    /// How many looks at the tiles there were.
    looks: u64,
}

impl SmallPictures {
    /// Notes that the tiles of `pictures` are in view.
    pub(crate) fn look<'p>(&mut self, pictures: impl Iterator<Item = &'p LibraryPicture>) {
        self.looks += 1;
        self.in_view = pictures.filter(|picture| !picture.webp).map(|picture| picture.id.clone()).collect();
        for id in &self.in_view {
            if let Some(kept) = self.kept.get_mut(id) {
                kept.seen = self.looks;
            }
        }
    }

    /// The small picture of `id`.
    pub(crate) fn of(&self, id: &LibraryPictureId) -> Option<&SmallPicture> {
        self.kept.get(id).map(|kept| &kept.picture)
    }

    /// The pictures in view that have no small version yet, each one once until it is given or forgotten.
    pub(crate) fn take_wanted(&mut self) -> Vec<LibraryPictureId> {
        let wanted: Vec<_> = self.in_view.iter().filter(|id| !self.kept.contains_key(id) && !self.asked.contains(id)).cloned().collect();
        self.asked.extend(wanted.iter().cloned());
        wanted
    }

    /// Keeps `picture` for `id`, when the app was asked for it. When there is no room, the one that has been out of view
    /// the longest makes place; when all are in view, `picture` is not kept.
    pub(crate) fn give(&mut self, id: LibraryPictureId, picture: SmallPicture) {
        if !self.asked.remove(&id) {
            return;
        }
        while self.kept.len() >= MOST.max(self.in_view.len()) {
            let hidden = self.kept.iter().filter(|(_, kept)| kept.seen < self.looks);
            let Some(oldest) = hidden.min_by_key(|(_, kept)| kept.seen).map(|(id, _)| id.clone()) else { return };
            self.kept.remove(&oldest);
        }
        let seen = if self.in_view.contains(&id) { self.looks } else { 0 };
        self.kept.insert(id, Kept { picture, seen });
    }

    /// The app does not load the small version of `id` after all: it is wanted again when its tile is in view.
    pub(crate) fn forget(&mut self, id: &LibraryPictureId) {
        self.asked.remove(id);
    }

    /// The ones that failed are wanted again.
    pub(crate) fn retry_failed(&mut self) {
        self.kept.retain(|_, kept| !matches!(kept.picture, SmallPicture::Failed));
    }
}
