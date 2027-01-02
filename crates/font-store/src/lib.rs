#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! The suite's font store: the font indexes of every source (Google Fonts, Noto, Craft Fonts, indexes the user
//! adds), exact lookup of a missing font, verified installs into the one folder every app's font
//! catalog reads, installs of the fonts an app makes itself ([`FontStore::install_own_family`]),
//! and, per family at the user's request, copies in the OS user font folder for every other
//! program ([`FontStore::make_available`]).
//!
//! ```no_run
//! # #[cfg(not(target_arch = "wasm32"))] {
//! use craft_font_store::{Cancel, FontStore, Index, PINNED_INDEX};
//! use craft_font_catalog::{Catalog, FontEnv};
//!
//! let store = FontStore::for_user(&FontEnv::from_process()).unwrap().with_catalog(Catalog::global().clone());
//! let index = store.cached_indexes(&PINNED_INDEX).unwrap();
//! if let Ok(face) = index.find_face("Lato", "Bold Italic") {
//!     store.enable_network().unwrap(); // the user clicked Install
//!     store.install_face(&index, face, &Cancel::new(), &mut |p| println!("{}/{}", p.done, p.total)).unwrap();
//! }
//! # }
//! ```
//!
//! The index and its lookups, [`verify_font`], [`verify_face`], [`IndexPin`], the signed index
//! records ([`Trust`], [`SignedIndex`]) and [`Cancel`] build on every target. The store,
//! the HTTP client, the preview service's client ([`preview`]) and Language packs (the store's
//! second item kind, `language-pack`: see [`FontStore::install_language_pack`]) are native only.

mod cancel;
mod collection;
mod coverage;
mod index;
mod pin;
mod preflight;
mod service;
mod signed;
mod source;
mod sources;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod verify;
mod webfont;

#[cfg(not(target_arch = "wasm32"))]
mod http;
#[cfg(not(target_arch = "wasm32"))]
mod language_packs;
#[cfg(not(target_arch = "wasm32"))]
pub mod preview;
#[cfg(not(target_arch = "wasm32"))]
mod store;

pub use cancel::Cancel;
pub use collection::{FontCollectionError, FontCollectionFace, FontCollectionReadError, encode_font_collection, list_collection_faces};
pub use coverage::{FontCharacterCoverage, FontCoverageError, font_character_coverage};
pub use index::{
    ArchiveMember, Axis, Face, Family, FontFile, FontSource, GOOGLE_FONTS, Index, IndexError, Instance, LICENSES, Language, LicenseFile,
    MAJOR_VERSION, MAX_ARCHIVE_BYTES, MAX_FILE_BYTES, MAX_INDEX_BYTES, MAX_LICENSE_BYTES, ProblemKind, Sample, Script, SourceProblem, Unavailable,
    parse_style,
};
pub use pin::{IndexPin, PINNED_INDEX};
pub use preflight::{FontBinaryFormat, FontInspection, FontMapping, FontPreflight, FontPreflightError, inspect_font, preflight_font};
pub use service::{Conflict, LegalText, PREVIEW_SERVICE_ENV, PreviewServiceSource, PreviewStore};
pub use signed::{
    Accepted, Algorithm, KEY_LIST, KeyList, MAX_AHEAD, MAX_ENVELOPE_BYTES, MAX_KEY_LIST_BYTES, MAX_RECORD_BYTES, PIN_RECORD, PublicKey, READER_MINOR,
    SIGNATURE_SUFFIX, SignedError, SignedIndex, SignedRecord, Signer, Trust, Verified,
};
pub use source::{is_source_address, same_source_address};
pub use sources::{SourceEntry, SourcesFile};
pub use verify::{VerifyError, is_font, sha256_hex, verify_face, verify_font};
pub use webfont::{Woff2BoundedDecodeError, Woff2DecodeError, WoffDecodeError, decode_woff, decode_woff2, decode_woff2_bounded};

/// A source the user added: an index file at an https URL, never curated. Plain data, so it builds on every target
/// for the interfaces that list the sources.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UserSource {
    /// The index file (format 1.x, JSON or gzipped JSON).
    pub url: String,
    /// When it was added, in seconds since 1970.
    pub added_at: u64,
    /// The sha256 of the file first fetched from it. A different file later shows as
    /// [`FontSource::changed`].
    #[serde(default)]
    pub last_sha256: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
pub use crate::http::{Client, FetchError, SERVICE_BACKOFF, SERVICE_PAUSED, Timeouts, USER_AGENT};
#[cfg(not(target_arch = "wasm32"))]
pub use language_packs::{
    InstalledLanguagePack, LANGUAGE_PACK_INDEX_ENV, LANGUAGE_PACKS, MAX_PACK_ARCHIVE_BYTES, MAX_PACK_ENTRIES, MAX_PACK_FILE_BYTES,
    MAX_PACK_INDEX_BYTES, MAX_PACK_UNPACKED_BYTES, PackEntry, PackIndex, PackIndexPin, language_pack_index_overridden,
};
#[cfg(not(target_arch = "wasm32"))]
pub use store::{
    CHECK_INTERVAL, Caller, Error, FontStore, InstalledFamily, InstalledFile, MAX_OWN_FAMILY_BYTES, MAX_OWN_FILES, Network, OsFontFolder,
    OsFontLayout, OwnFontError, OwnInstallError, Problem, Progress, check_preview_service, own_source,
};

#[cfg(test)]
mod tests;
