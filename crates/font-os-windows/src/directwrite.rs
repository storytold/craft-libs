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

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_PROPERTY_ID, DWRITE_FONT_PROPERTY_ID_FULL_NAME, DWRITE_FONT_PROPERTY_ID_POSTSCRIPT_NAME,
    DWRITE_FONT_PROPERTY_ID_STYLE, DWRITE_FONT_PROPERTY_ID_WEIGHT, DWRITE_FONT_PROPERTY_ID_WIN32_FAMILY_NAME, DWriteCreateFactory, IDWriteFactory3,
    IDWriteFontSet,
};
use windows::core::BOOL;

use crate::gdi::file_path;
use crate::listed::{SetFont, family_name, full_name};

/// The longest font property taken, in UTF-16 units. A name in a font file has at most 65,535 bytes.
const MAX_PROPERTY: u32 = 32_767;

pub fn font_files(check: bool, go_on: &dyn Fn() -> bool) -> Option<Vec<PathBuf>> {
    match collection_files(check, go_on).ok()? {
        Some(files) => (!files.is_empty()).then(|| files.into_iter().collect()),
        None => Some(Vec::new()),
    }
}

/// The local files of the collection's fonts. Fonts that can be downloaded are left out. `None` once `go_on`, asked
/// before each font, says no.
fn collection_files(check: bool, go_on: &dyn Fn() -> bool) -> windows::core::Result<Option<BTreeSet<PathBuf>>> {
    let Some(set) = system_set(check)? else { return Ok(Some(BTreeSet::new())) };
    Ok(read_fonts(&set, go_on, |font| font_file(&set, font)).map(BTreeSet::from_iter))
}

/// The fonts of the collection by the names GDI knows them by. DirectWrite does not look for fonts added or removed
/// since its last look, because after such a look its set lacks the fonts that are loaded for the session only. A font
/// whose family names, weight or style can't be read is left out, and one whose full names can't be read has none.
/// `None` once `go_on`, asked before each font, says no.
pub(crate) fn set_fonts(go_on: &dyn Fn() -> bool) -> windows::core::Result<Option<Vec<SetFont>>> {
    let Some(set) = system_set(false)? else { return Ok(Some(Vec::new())) };
    let number = |font, id| {
        let number: f64 = String::from_utf16_lossy(property(&set, font, id)?.first()?).parse().ok()?;
        number.is_finite().then_some(number as i32)
    };
    let named = |font| {
        Some(SetFont {
            families: property(&set, font, DWRITE_FONT_PROPERTY_ID_WIN32_FAMILY_NAME)?.iter().map(|f| family_name(f)).collect(),
            // GDI can give the PostScript name of a font with PostScript outlines as its full name.
            full_names: [DWRITE_FONT_PROPERTY_ID_FULL_NAME, DWRITE_FONT_PROPERTY_ID_POSTSCRIPT_NAME]
                .into_iter()
                .filter_map(|id| property(&set, font, id))
                .flatten()
                .map(|f| full_name(&f))
                .collect(),
            weight: number(font, DWRITE_FONT_PROPERTY_ID_WEIGHT)?,
            // 0 is upright, and 1 and 2 are oblique and italic, which GDI does not tell apart.
            italic: number(font, DWRITE_FONT_PROPERTY_ID_STYLE)? != 0,
            file: font_file(&set, font),
        })
    };
    Ok(read_fonts(&set, go_on, named))
}

/// What `read` gives for the fonts of the set. `None` once `go_on`, asked before each font, says no.
fn read_fonts<T>(set: &IDWriteFontSet, go_on: &dyn Fn() -> bool, read: impl Fn(u32) -> Option<T>) -> Option<Vec<T>> {
    let read: Option<Vec<_>> = fonts(set).map(|font| go_on().then(|| read(font))).collect();
    Some(read?.into_iter().flatten().collect())
}

/// The font set of the system font collection.
#[allow(unsafe_code)]
fn system_set(check: bool) -> windows::core::Result<Option<IDWriteFontSet>> {
    // SAFETY: DirectWrite calls checked for failure, on interfaces that DirectWrite returned.
    unsafe {
        let factory: IDWriteFactory3 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut collection = None;
        factory.GetSystemFontCollection(false, &mut collection, check)?;
        collection.map(|c| c.GetFontSet()).transpose()
    }
}

/// The numbers of the set's fonts.
#[allow(unsafe_code)]
fn fonts(set: &IDWriteFontSet) -> std::ops::Range<u32> {
    // SAFETY: a count of the set's fonts.
    0..unsafe { set.GetFontCount() }
}

/// The local file of a font of the set.
#[allow(unsafe_code)]
fn font_file(set: &IDWriteFontSet, font: u32) -> Option<PathBuf> {
    // SAFETY: both calls are checked for failure, which a number past the set's count is.
    let file = unsafe { set.GetFontFaceReference(font).ok()?.GetFontFile().ok()? };
    file_path(&file)
}

/// A property of a font of the set, in each language it is given in. `None` when the font lacks it or it can't be read.
#[allow(unsafe_code)]
fn property(set: &IDWriteFontSet, font: u32, id: DWRITE_FONT_PROPERTY_ID) -> Option<Vec<Vec<u16>>> {
    let (mut exists, mut values) = (BOOL(0), None);
    // SAFETY: the calls are checked for failure, and each buffer has the length that DirectWrite gives plus the
    // terminating NUL.
    unsafe {
        set.GetPropertyValues3(font, id, &mut exists, &mut values).ok()?;
        let values = values.filter(|_| exists.as_bool())?;
        let value = |v: u32| {
            let len = values.GetStringLength(v).ok().filter(|&len| len <= MAX_PROPERTY)?;
            let mut text = vec![0u16; len as usize + 1];
            values.GetString(v, &mut text).ok()?;
            text.pop();
            Some(text)
        };
        (0..values.GetCount()).map(value).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// The set gives Windows' own fonts the family name, full name, PostScript name, weight, style and file that Windows
    /// installs them with.
    #[test]
    fn the_sets_fonts_have_gdis_names_and_their_files() {
        let fonts = super::set_fonts(&|| true).unwrap().unwrap();
        for (family, full_names, weight, italic, file) in [
            ("Tahoma", ["Tahoma", "Tahoma"], 400, false, "tahoma.ttf"),
            ("Tahoma", ["Tahoma Bold", "Tahoma-Bold"], 700, false, "tahomabd.ttf"),
            ("Arial", ["Arial Italic", "Arial-ItalicMT"], 400, true, "ariali.ttf"),
        ] {
            let name = crate::listed::family_name(&family.encode_utf16().collect::<Vec<_>>());
            let full_names = full_names.map(|full| crate::listed::full_name(&full.encode_utf16().collect::<Vec<_>>()));
            let files: Vec<String> = fonts
                .iter()
                .filter(|f| {
                    f.families.contains(&name) && full_names.iter().all(|n| f.full_names.contains(n)) && (f.weight, f.italic) == (weight, italic)
                })
                .filter_map(|f| Some(f.file.as_ref()?.file_name()?.to_string_lossy().to_lowercase()))
                .collect();
            assert!(files.iter().any(|f| f == file), "{family} {weight}, italic {italic}: {files:?}");
        }
    }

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

    /// A list that is told to stop asks for no further font. It is empty, which tells it from a list that failed. The
    /// fonts by their names stop in the same way.
    #[test]
    fn a_stopped_list_asks_for_no_further_font() {
        let asked = std::cell::Cell::new(0);
        let once = || {
            asked.set(asked.get() + 1);
            asked.get() == 1
        };
        assert_eq!((super::font_files(false, &once), asked.replace(0)), (Some(Vec::new()), 2));
        assert_eq!((super::set_fonts(&once).unwrap().is_none(), asked.get()), (true, 2));
    }
}
