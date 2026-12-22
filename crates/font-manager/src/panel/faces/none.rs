//! Without the subsetter (the web, and builds without the `subset` feature): no cuts, so a face whose file is too
//! large to draw whole is not drawn.

use craft_ui::fonts::FaceBytes;

use crate::{Catalog, FaceInfo};

/// No cut is ever made.
#[derive(Clone)]
pub(super) enum Cut {}

impl Cut {
    pub(super) const MADE: bool = false;

    pub(super) fn of(_: &str) -> Option<Cut> {
        None
    }

    pub(super) fn within(&self, _: &Cut) -> bool {
        match *self {}
    }

    pub(super) fn key(&self) -> String {
        match *self {}
    }

    pub(super) fn load(&self, _: &Catalog, _: &FaceInfo) -> Option<FaceBytes> {
        match *self {}
    }

    pub(super) fn chosen(_: &Catalog, _: &FaceInfo, _: impl Fn(&FaceBytes) -> String) -> Option<FaceBytes> {
        None
    }
}
