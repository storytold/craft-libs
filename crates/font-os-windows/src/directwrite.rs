//! The files of the fonts in DirectWrite's system font collection.
//!
//! The collection's font set (`IDWriteFontCollection1::GetFontSet`) refers to each font without making a font face, and
//! `IDWriteFontFaceReference::GetFontFile` gives the file of such a reference without opening it. These interfaces are in
//! every version of Windows 10 and later, and in Windows Server 2016 and later.
//!
//! DirectWrite is a COM API that the Windows crates offer only as unsafe calls, so each function that calls it allows
//! `unsafe_code`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory3};

use crate::gdi::file_path;

pub fn font_files(check: bool, go_on: &dyn Fn() -> bool) -> Option<Vec<PathBuf>> {
    match collection_files(check, go_on).ok()? {
        Some(files) => (!files.is_empty()).then(|| files.into_iter().collect()),
        None => Some(Vec::new()),
    }
}

/// The local files of the collection's fonts. Fonts that can be downloaded are left out. `None` once `go_on`, asked
/// before each font, says no.
#[allow(unsafe_code)]
fn collection_files(check: bool, go_on: &dyn Fn() -> bool) -> windows::core::Result<Option<BTreeSet<PathBuf>>> {
    // SAFETY: DirectWrite calls checked for failure, on interfaces that DirectWrite returned.
    let set = unsafe {
        let factory: IDWriteFactory3 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut collection = None;
        factory.GetSystemFontCollection(false, &mut collection, check)?;
        let Some(collection) = collection else { return Ok(Some(BTreeSet::new())) };
        collection.GetFontSet()?
    };
    // SAFETY: a count of the set's fonts.
    let count = unsafe { set.GetFontCount() };
    let file = |font: u32| {
        // SAFETY: `font` is below the set's count, and both calls are checked for failure.
        let file = unsafe { set.GetFontFaceReference(font).ok()?.GetFontFile().ok()? };
        file_path(&file)
    };
    let mut files = BTreeSet::new();
    for font in 0..count {
        if !go_on() {
            return Ok(None);
        }
        files.extend(file(font));
    }
    Ok(Some(files))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// The installed fonts are listed by their files' full paths, each file once.
    #[test]
    fn the_collections_font_files_are_listed_once() {
        for check in [false, true] {
            let files = super::font_files(check, &|| true).unwrap();
            assert!(files.iter().all(|f| f.is_absolute()), "{:?}", files.first());
            assert!(files.is_sorted_by(|a, b| a < b), "a file is listed twice");
            let fonts = Path::new(&std::env::var("WINDIR").unwrap()).join("Fonts").to_string_lossy().to_lowercase();
            assert!(files.iter().any(|f| f.to_string_lossy().to_lowercase().starts_with(&fonts)), "{} files, {:?}", files.len(), files.first());
        }
    }

    /// A list that is told to stop asks for no further font. It is empty, which tells it from a list that failed.
    #[test]
    fn a_stopped_list_asks_for_no_further_font() {
        let asked = std::cell::Cell::new(0);
        let once = || {
            asked.set(asked.get() + 1);
            asked.get() == 1
        };
        assert_eq!((super::font_files(false, &once), asked.get()), (Some(Vec::new()), 2));
    }
}
