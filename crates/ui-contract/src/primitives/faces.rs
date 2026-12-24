//! Document faces: the chapter trait and its content-painter context.

use super::content::ContentPainterCx;
use crate::fonts::document::DocumentFaces;
use crate::fonts::{FaceBytes, FaceState};

/// Where a document face is asked for: a component's context, its measure or a content painter.
pub trait FacesCx {
    /// The face registered under `key` as a family of its own, read from a font catalog. `job` is called only for a
    /// key the registry does not know (a ready face costs nothing) and makes the load, which runs as a background job,
    /// once while the face is kept; the face is ready from the pass after it ends. A load that returns `None` marks the
    /// key unavailable until explicitly retried. Every call marks the face drawn in this frame.
    fn document_face<L>(&self, key: &str, job: impl FnOnce() -> L) -> FaceState
    where
        L: FnOnce() -> Option<FaceBytes> + Send + 'static;

    /// Forget a failed load after its source may have changed. Contexts that do not cache
    /// failures need no action. A loading or ready face must remain registered.
    fn retry_failed_document_face(&self, _key: &str) {}

    /// Let a view that shows the failed face `key` replay: the caller retries it itself (with
    /// `retry_failed_document_face`) whenever its view runs, so the failure need not rerun the view in every pass.
    /// Until then a failed face reruns the views that ask for it. Ends with the next retry.
    fn settle_failed_document_face(&self, _key: &str) {}

    /// The bytes of the face `document_face` registered under `key`, once it is ready: for reading its tables without
    /// loading the file again.
    fn document_face_bytes(&self, key: &str) -> Option<FaceBytes>;

    /// Runs `f` on the state of type `S` the context keeps for callers of `document_face` across passes, made on first
    /// use: what a caller remembers of the faces it drew, such as the last face ready for a sample. A context that keeps
    /// none gives `f` a fresh state on each call.
    fn faces_state<S: Default + Send + 'static, R>(&self, f: impl FnOnce(&mut S) -> R) -> R {
        f(&mut S::default())
    }
}

impl FacesCx for ContentPainterCx<'_> {
    fn document_face<L>(&self, key: &str, job: impl FnOnce() -> L) -> FaceState
    where
        L: FnOnce() -> Option<FaceBytes> + Send + 'static,
    {
        DocumentFaces::face(self.painter.ctx(), key, job)
    }

    fn retry_failed_document_face(&self, key: &str) {
        DocumentFaces::retry_failed(self.painter.ctx(), key)
    }

    fn settle_failed_document_face(&self, key: &str) {
        DocumentFaces::settle_failed(self.painter.ctx(), key)
    }

    fn document_face_bytes(&self, key: &str) -> Option<FaceBytes> {
        DocumentFaces::bytes(self.painter.ctx(), key)
    }

    fn faces_state<S: Default + Send + 'static, R>(&self, f: impl FnOnce(&mut S) -> R) -> R {
        DocumentFaces::kept(self.painter.ctx(), f)
    }
}
