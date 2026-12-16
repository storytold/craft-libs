//! Cuts: a face whose file is too large to draw whole is drawn from a font that holds only a sample's characters.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use craft_font_subset::closure::closure;
use craft_font_subset::codepoints::of_text;
use craft_ui::fonts::FaceBytes;

use crate::FaceInfo;
use crate::craft_font_catalog::MAX_LOAD;

/// The cut of a face's file for a sample: the sample's characters, their decompositions and the characters every
/// subset carries.
pub(super) struct Cut {
    path: PathBuf,
    codepoints: BTreeSet<u32>,
}

impl Cut {
    /// The cut of the file at `path` for `text`.
    pub(super) fn of(path: &Path, text: &str) -> Option<Cut> {
        let chars: Vec<u32> = of_text(text).into_iter().collect();
        Some(Cut { path: path.to_path_buf(), codepoints: closure(&chars) })
    }

    /// The cut's characters as a part of a registry key: texts with the same characters share one cut.
    pub(super) fn key(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.codepoints.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    /// Face `face.index` of the file cut to the characters, at `face`'s variation setting: a single font, whose
    /// variations stay. The file is mapped only while the cut is made ([`craft_font_map::with_mapped`]). `None`,
    /// logged, when the file can't be read or changes while it is cut, or the face can't be cut.
    pub(super) fn load(&self, face: &FaceInfo) -> Option<FaceBytes> {
        let path = self.path.display();
        let cut = craft_font_map::with_mapped(&self.path, MAX_LOAD, |file| craft_font_subset::cut_face(file, face.index, &self.codepoints))
            .inspect_err(|e| log::debug!("cut of {path}: {e}"))
            .ok()?
            .inspect_err(|e| log::debug!("cut of {path}#{}: {e}", face.index))
            .ok()?;
        Some(FaceBytes::new(cut.into(), 0).coords(face.variations.iter().map(|(tag, v)| (*tag, *v))))
    }
}
