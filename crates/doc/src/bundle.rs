//! A `.pcraft` bundle that is read by ranges.

use craft_media::ByteSource;
use serde::de::DeserializeOwned;

use crate::source::Src;
use crate::zip::Zip;
use crate::{Budget, Error, Limits, Rendition, RenditionKind, cancel, pcraft};

/// An opened PhotoCraft `.pcraft` bundle, read from a [`ByteSource`] by ranges: its list of entries
/// once, when it is opened, and each entry when a call needs it. The other entries are not read.
/// When the file does not end with the plain ZIP end record, for example because of a ZIP comment,
/// the opening looks for the record in up to about the last 64 KiB, which can hold bytes of other entries.
///
/// Each method gives what the function of the same use gives for the bytes of the whole file, within
/// the same [`Limits`], which cover one call. An entry that is larger packed than unpacked counts with
/// its packed size here. The callback given to [`PcraftBundle::open`] covers
/// every call, as in [`crate::info_with_cancel`]. A source that can't be read gives [`Error::Read`].
///
/// An entry that is damaged is found when it is read. The functions that take bytes check where
/// each entry is first, and give an error for any that is out of place.
///
/// ```
/// # fn read(file: &dyn craft_doc::ByteSource) -> Result<(), craft_doc::Error> {
/// use craft_doc::{Limits, PcraftBundle, RenditionKind};
/// let bundle = PcraftBundle::open(file, &Limits::default(), &|| false)?;
/// let preview = bundle.rendition(RenditionKind::Composite)?;
/// # Ok(())
/// # }
/// ```
pub struct PcraftBundle<'a> {
    zip: Zip<'a>,
    manifest_size: u64,
    limits: Limits,
    cancelled: &'a dyn Fn() -> bool,
}

impl<'a> PcraftBundle<'a> {
    /// Reads the list of entries at the end of `source`. A file that is not a ZIP archive with a
    /// `manifest.json` gives [`Error::Unrecognized`]. When the list is missing or damaged, the header
    /// in front of each entry is read to tell whether the file has a `manifest.json`.
    pub fn open(source: &'a dyn ByteSource, limits: &Limits, cancelled: &'a dyn Fn() -> bool) -> Result<Self, Error> {
        let opened = cancel::run(cancelled, |control| pcraft::open_src(Src::Ranges(source), Some(control)))?;
        let (zip, manifest_size) = opened.ok_or(Error::Unrecognized)?;
        Ok(PcraftBundle { zip, manifest_size, limits: *limits, cancelled })
    }

    fn read<T>(&self, read: impl FnOnce(&Zip<'a>, &mut Budget) -> Result<T, Error>) -> Result<T, Error> {
        cancel::run(self.cancelled, |control| read(&self.zip, &mut Budget::controlled(&self.limits, control)))
    }

    /// The manifest's `document` as [`crate::pcraft_document`] reads it.
    pub fn document<D: DeserializeOwned>(&self) -> Result<D, Error> {
        self.read(|zip, budget| pcraft::document_with_items(zip, budget))
    }

    /// The bundle's preview of `kind`, as [`crate::rendition`] reads it.
    pub fn rendition(&self, kind: RenditionKind) -> Result<Option<Rendition>, Error> {
        self.read(|zip, budget| Ok(pcraft::renditions(zip, Some(kind), budget)?.pop()))
    }

    /// The document's color profile, as [`crate::pcraft_icc_profile`] reads it.
    #[cfg(feature = "pcraft-pixels")]
    pub fn icc_profile(&self) -> Result<Option<Vec<u8>>, Error> {
        self.read(|zip, budget| crate::pcraft_pixels::icc_profile(zip, budget))
    }

    /// The document's layers, as [`crate::PcraftLayers::open_with_cancel`] opens them. It reads the
    /// manifest again but not the list of entries.
    #[cfg(feature = "pcraft-pixels")]
    pub fn layers(&self) -> Result<crate::PcraftLayers<'_>, Error> {
        crate::PcraftLayers::of(self.zip.share(), &self.limits, self.cancelled)
    }

    /// The bytes that `manifest.json` unpacks to, as the list of entries gives them.
    pub fn manifest_size(&self) -> u64 {
        self.manifest_size
    }

    /// The bytes of the list of entries.
    pub fn directory_size(&self) -> u64 {
        self.zip.directory_size()
    }

    /// The bytes by which entries are larger packed than unpacked, added up over all entries.
    pub fn padding(&self) -> u64 {
        self.zip.padding()
    }
}
