//! Cuts: a face whose file is too large to draw whole is drawn from a font that holds only a sample's characters.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use craft_font_catalog::composition_characters;
use craft_font_subset::closure::closure;
use craft_font_subset::codepoints::of_text;
use craft_ui::fonts::FaceBytes;

use crate::{Catalog, FaceInfo};

/// The ellipsis a sample's layout ends with where the sample does not fit its room.
const ELLIPSIS: u32 = 0x2026;

/// The cut of a face for a sample: the sample's characters and the ellipsis, the letters that compose with their marks,
/// the decompositions of all these and the characters every subset carries.
#[derive(Clone)]
pub(super) struct Cut {
    codepoints: BTreeSet<u32>,
}

impl Cut {
    /// Whether cuts are made: the subsetter builds here.
    pub(super) const MADE: bool = true;

    /// The cut for `text`.
    pub(super) fn of(text: &str) -> Option<Cut> {
        let composed = composition_characters(text).into_iter().map(u32::from);
        let chars: Vec<u32> = of_text(text).into_iter().chain(composed).chain([ELLIPSIS]).collect();
        Some(Cut { codepoints: closure(&chars) })
    }

    /// Whether `other` holds every character of this cut, so it draws what this cut draws.
    pub(super) fn within(&self, other: &Cut) -> bool {
        self.codepoints.is_subset(&other.codepoints)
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
        self.of_face(&single(catalog, face)?, face)
    }

    /// `face` cut for the text `choose` picks from the whole face, read as [`Cut::load`] reads it.
    pub(super) fn chosen(catalog: &Catalog, face: &FaceInfo, choose: impl Fn(&FaceBytes) -> String) -> Option<FaceBytes> {
        let whole = single(catalog, face)?;
        Cut::of(&choose(&whole))?.of_face(&whole, face)
    }

    /// `whole`, the face `face` as a single font, cut to the characters at `face`'s variation setting.
    fn of_face(&self, whole: &FaceBytes, face: &FaceInfo) -> Option<FaceBytes> {
        let cut = craft_font_subset::cut_face(&whole.bytes, whole.index, &self.codepoints)
            .inspect_err(|e| log::debug!("cut of {:?}#{}: {e}", face.path, face.index))
            .ok()?;
        Some(FaceBytes::new(cut.into(), 0).coords(face.variations.iter().map(|(tag, v)| (*tag, *v))))
    }
}

/// `face` as a font of its own, read from its own tables ([`Catalog::load_single`]); `None`, logged, when it can't be.
fn single(catalog: &Catalog, face: &FaceInfo) -> Option<FaceBytes> {
    let data = catalog.load_single(face).inspect_err(|e| log::debug!("cut of {:?}#{}: {e}", face.path, face.index)).ok()?;
    Some(FaceBytes::new(data.bytes, data.index))
}
