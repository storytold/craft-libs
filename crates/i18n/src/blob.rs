//! Preserve every locale byte while avoiding raw provider blobs in browser binaries.

use icu_provider::DataError;
use icu_provider_blob::BlobDataProvider;

#[cfg(any(test, target_arch = "wasm32"))]
include!(concat!(env!("OUT_DIR"), "/locale_blobs.rs"));

pub(crate) fn numbers() -> Result<BlobDataProvider, DataError> {
    #[cfg(target_arch = "wasm32")]
    {
        owned(NUMBERS)
    }
    #[cfg(not(target_arch = "wasm32"))]
    BlobDataProvider::try_new_from_static_blob(include_bytes!("../data/numbers.postcard"))
}

pub(crate) fn dates() -> Result<BlobDataProvider, DataError> {
    #[cfg(target_arch = "wasm32")]
    {
        owned(DATES)
    }
    #[cfg(not(target_arch = "wasm32"))]
    BlobDataProvider::try_new_from_static_blob(include_bytes!("../data/dates.postcard"))
}

#[cfg(feature = "collate")]
pub(crate) fn collation() -> Result<BlobDataProvider, DataError> {
    #[cfg(target_arch = "wasm32")]
    {
        owned(COLLATION)
    }
    #[cfg(not(target_arch = "wasm32"))]
    BlobDataProvider::try_new_from_static_blob(include_bytes!("../data/collation.postcard"))
}

#[cfg(target_arch = "wasm32")]
fn owned((bytes, len): (&[u8], usize)) -> Result<BlobDataProvider, DataError> {
    let bytes = unpack(bytes, len).ok_or_else(|| DataError::custom("Invalid compressed locale data"))?;
    BlobDataProvider::try_new_from_blob(bytes.into_boxed_slice())
}

#[cfg(any(test, target_arch = "wasm32"))]
#[expect(clippy::disallowed_methods, reason = "the build script makes the stream, and `take` stops the read one byte past `len`")]
fn unpack(bytes: &[u8], len: usize) -> Option<Vec<u8>> {
    use std::io::Read as _;
    // Generated blobs are currently below 1 MiB. Bound allocation and decoding even for corrupt metadata.
    if len == 0 || len > 2 * 1024 * 1024 {
        return None;
    }
    let mut decoded = Vec::new();
    decoded.try_reserve_exact(len).ok()?;
    brotli_decompressor::Decompressor::new(bytes, 4096).take(len as u64 + 1).read_to_end(&mut decoded).ok()?;
    (decoded.len() == len).then_some(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_catalogs_preserve_every_locale_byte_and_load_as_owned_providers() {
        for (packed, original) in [
            (NUMBERS, include_bytes!("../data/numbers.postcard").as_slice()),
            (DATES, include_bytes!("../data/dates.postcard").as_slice()),
            (COLLATION, include_bytes!("../data/collation.postcard").as_slice()),
        ] {
            let decoded = unpack(packed.0, packed.1).unwrap();
            assert_eq!(decoded, original);
            assert!(packed.0.len() < original.len());
            BlobDataProvider::try_new_from_blob(decoded.into_boxed_slice()).unwrap();
        }
    }

    #[test]
    fn corrupt_or_wrong_sized_catalogs_are_unavailable() {
        assert!(unpack(b"not compressed locale data", NUMBERS.1).is_none());
        assert!(unpack(&NUMBERS.0[..NUMBERS.0.len() / 2], NUMBERS.1).is_none());
        for len in [0, NUMBERS.1 - 1, NUMBERS.1 + 1, usize::MAX] {
            assert!(unpack(NUMBERS.0, len).is_none());
        }
    }
}
