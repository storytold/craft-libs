//! Cuts: a face whose file is too large to draw whole is drawn from a font that holds only a sample's characters.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use craft_font_subset::closure::closure;
use craft_font_subset::codepoints::of_text;
use craft_ui::fonts::FaceBytes;

use crate::{Catalog, FaceInfo};

/// The ellipsis a sample's layout ends with where the sample does not fit its room.
const ELLIPSIS: u32 = 0x2026;

/// The cut of a face for a sample: the sample's characters and the ellipsis, their decompositions and the characters
/// every subset carries.
pub(super) struct Cut {
    codepoints: BTreeSet<u32>,
}

impl Cut {
    /// Whether cuts are made: the subsetter builds here.
    pub(super) const MADE: bool = true;

    /// The cut for `text`.
    pub(super) fn of(text: &str) -> Option<Cut> {
        let chars: Vec<u32> = of_text(text).into_iter().chain([ELLIPSIS]).collect();
        Some(Cut { codepoints: closure(&chars) })
    }

    /// The cut's characters as a part of a registry key: texts with the same characters share one cut.
    pub(super) fn key(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.codepoints.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    /// `face` cut to the characters, at `face`'s variation setting: a single font, whose variations stay. Only the
    /// face's own tables are read from its file ([`Catalog::load_single`]), and they are dropped once the cut is made.
    /// `None`, logged, when the face can't be read or cut.
    pub(super) fn load(&self, catalog: &Catalog, face: &FaceInfo) -> Option<FaceBytes> {
        let at = || format!("{:?}#{}", face.path, face.index);
        let data = catalog.load_single(face).inspect_err(|e| log::debug!("cut of {}: {e}", at())).ok()?;
        let cut = craft_font_subset::cut_face(&data.bytes, data.index, &self.codepoints).inspect_err(|e| log::debug!("cut of {}: {e}", at())).ok()?;
        Some(FaceBytes::new(cut.into(), 0).coords(face.variations.iter().map(|(tag, v)| (*tag, *v))))
    }
}
