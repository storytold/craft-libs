//! Persistent preview identity. Length-prefix each named input and distinguish a missing file from an empty one.
use super::{Revision, ThumbRequest};
use sha2::{Digest, Sha256};

#[derive(Clone)]
/// A persistent fingerprint of the inputs used to render one asset.
pub struct AssetRevision(Sha256);
impl AssetRevision {
    /// Include the renderer/version and the source data that affect this asset's picture.
    pub fn new(renderer: &[u8], source: &[u8]) -> Self {
        let mut key = Self(Sha256::new());
        key.0.update(b"craft-thumbnail-v1");
        key.field(renderer);
        key.field(source);
        key
    }
    /// Add dependencies in the asset's deterministic resolution order. Values can be precomputed content digests.
    pub fn dependency(&mut self, name: &[u8], value: Option<&[u8]>) {
        self.field(name);
        self.0.update([u8::from(value.is_some())]);
        if let Some(value) = value {
            self.field(value)
        }
    }
    fn field(&mut self, v: &[u8]) {
        self.0.update((v.len() as u64).to_le_bytes());
        self.0.update(v);
    }
    /// Full content digest for a disk cache. The normalized request also distinguishes crops and output sizes.
    pub fn request_digest(&self, request: &ThumbRequest) -> [u8; 32] {
        let mut h = self.0.clone();
        h.update(request.side.to_le_bytes());
        let region = super::thumbnails::region_bits(request.region);
        h.update([u8::from(region.is_some())]);
        for value in region.into_iter().flatten() {
            h.update(value.to_le_bytes())
        }
        h.finalize().into()
    }
    /// In-memory revision for ThumbSource::revision. Thumbnails appends the requested size and region.
    pub fn revision(&self) -> Revision {
        let digest = self.0.clone().finalize();
        let mut first = [0; 8];
        first.copy_from_slice(&digest[..8]);
        Revision::new(u64::from_le_bytes(first))
    }
}
