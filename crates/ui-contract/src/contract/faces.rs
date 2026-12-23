//! Document faces on the contexts a component sees.

use super::{Component, Cx, MeasureCx};
use crate::fonts::document::DocumentFaces;
use crate::fonts::{FaceBytes, FaceState};
use crate::primitives::FacesCx;

impl<C: Component> FacesCx for Cx<'_, C> {
    fn document_face<L>(&self, key: &str, job: impl FnOnce() -> L) -> FaceState
    where
        L: FnOnce() -> Option<FaceBytes> + Send + 'static,
    {
        DocumentFaces::face(&self.core.ctx, key, job)
    }

    fn retry_failed_document_face(&self, key: &str) {
        DocumentFaces::retry_failed(&self.core.ctx, key)
    }

    fn settle_failed_document_face(&self, key: &str) {
        DocumentFaces::settle_failed(&self.core.ctx, key)
    }

    fn document_face_bytes(&self, key: &str) -> Option<FaceBytes> {
        DocumentFaces::bytes(&self.core.ctx, key)
    }

    fn faces_state<S: Default + Send + 'static, R>(&self, f: impl FnOnce(&mut S) -> R) -> R {
        DocumentFaces::kept(&self.core.ctx, f)
    }
}

impl<C: Component> FacesCx for MeasureCx<'_, C> {
    fn document_face<L>(&self, key: &str, job: impl FnOnce() -> L) -> FaceState
    where
        L: FnOnce() -> Option<FaceBytes> + Send + 'static,
    {
        DocumentFaces::face(self.ui.ctx(), key, job)
    }

    fn retry_failed_document_face(&self, key: &str) {
        DocumentFaces::retry_failed(self.ui.ctx(), key)
    }

    fn settle_failed_document_face(&self, key: &str) {
        DocumentFaces::settle_failed(self.ui.ctx(), key)
    }

    fn document_face_bytes(&self, key: &str) -> Option<FaceBytes> {
        DocumentFaces::bytes(self.ui.ctx(), key)
    }

    fn faces_state<S: Default + Send + 'static, R>(&self, f: impl FnOnce(&mut S) -> R) -> R {
        DocumentFaces::kept(self.ui.ctx(), f)
    }
}
