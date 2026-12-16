//! Where the subsetter does not build: no cuts, so a face whose file is too large to draw whole is not drawn.

use std::path::Path;

use craft_ui::fonts::FaceBytes;

use crate::FaceInfo;

/// No cut is ever made.
pub(super) enum Cut {}

impl Cut {
    pub(super) fn of(_: &Path, _: &str) -> Option<Cut> {
        None
    }

    pub(super) fn key(&self) -> String {
        match *self {}
    }

    pub(super) fn load(&self, _: &FaceInfo) -> Option<FaceBytes> {
        match *self {}
    }
}
