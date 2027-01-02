//! The files of the fonts GDI has loaded.
//!
//! Font services load their fonts with GDI at run time from files in their own folders, without
//! installing them, so the font folders and the registry don't list them. Since Windows 10 version
//! 1607 DirectWrite's system font collection is meant to hold them, but on some machines such fonts
//! are in GDI's font list and not in the collection. The files of installed fonts come from the
//! collection's font set ([`crate::listed`]). Each other face GDI lists is selected into a device
//! context, and `IDWriteGdiInterop::CreateFontFaceFromHdc` gives the DirectWrite face GDI uses for
//! it and that face its files.
//!
//! DirectWrite is a COM API and GDI a C API, and the Windows crates offer both only as unsafe
//! calls, so each function that calls them allows `unsafe_code`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::ops::ControlFlow;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::LPARAM;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory, IDWriteFontFile, IDWriteGdiInterop, IDWriteLocalFontFileLoader,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontIndirectW, DEFAULT_CHARSET, DeleteDC, DeleteObject, ENUMLOGFONTEXW, EnumFontFamiliesExW, GetFontData, HDC, HGDIOBJ,
    LOGFONTW, RASTER_FONTTYPE, SelectObject, TEXTMETRICW,
};
use windows::core::Interface;

use crate::listed::{Entry, Family, FontName, FontSet, Looks, Plan, family_name, full_name, plan, without_deleted};

/// The most families and faces taken from GDI's font list.
const MAX_GDI_FONTS: usize = 1 << 16;
/// The most files one font face is made of (one, but for a few Type 1 fonts).
const MAX_FACE_FILES: u32 = 8;
/// The longest file path taken, in UTF-16 units (Windows' own path limit).
const MAX_LEN: u32 = 32_767;

pub fn gdi_font_files(refresh: bool, go_on: &dyn Fn() -> bool) -> Vec<PathBuf> {
    gdi_files(refresh, go_on).unwrap_or_default()
}

/// The path of `file`, when it is a local file.
#[allow(unsafe_code)]
pub(crate) fn file_path(file: &IDWriteFontFile) -> Option<PathBuf> {
    // SAFETY: the key DirectWrite hands back stays valid while `file` (which owns it) lives, and is
    // passed back with its own size; the path buffer is sized from DirectWrite's answer plus the
    // terminating NUL.
    unsafe {
        let loader: IDWriteLocalFontFileLoader = file.GetLoader().ok()?.cast().ok()?;
        let (mut key, mut size) = (std::ptr::null_mut(), 0u32);
        file.GetReferenceKey(&mut key, &mut size).ok()?;
        let len = loader.GetFilePathLengthFromKey(key, size).ok()?;
        if len == 0 || len > MAX_LEN {
            return None;
        }
        let mut path = vec![0u16; len as usize + 1];
        loader.GetFilePathFromKey(key, size, &mut path).ok()?;
        Some(PathBuf::from(OsString::from_wide(path.get(..len as usize)?)))
    }
}

/// A memory device context, deleted when dropped.
struct MemoryDc(HDC);

impl MemoryDc {
    #[allow(unsafe_code)]
    fn new() -> windows::core::Result<Self> {
        // SAFETY: a device context compatible with the screen, owned by the guard.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() { Err(windows::core::Error::from_thread()) } else { Ok(Self(dc)) }
    }
}

impl Drop for MemoryDc {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the guard's own device context, with its first font back in it. Failing to
        // delete it leaks a handle, which there's nothing to do about.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// The files of the faces GDI lists. With `refresh`, no files of an earlier look are taken. The list is empty once
/// `go_on` says no, and the faces asked for until then are remembered.
#[allow(unsafe_code)]
fn gdi_files(refresh: bool, go_on: &dyn Fn() -> bool) -> windows::core::Result<Vec<PathBuf>> {
    // SAFETY: DirectWrite calls checked for failure.
    let interop = unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        factory.GetGdiInterop()?
    };
    let dc = MemoryDc::new()?;
    let mut families = BTreeSet::new();
    enum_fonts(&dc, [0; 32], add_family, &mut families);
    let mut faces: Vec<Entry<LOGFONTW>> = Vec::new();
    for family in &families {
        if !go_on() {
            return Ok(Vec::new());
        }
        if faces.len() >= MAX_GDI_FONTS {
            break;
        }
        enum_fonts(&dc, *family, add_face, &mut faces);
    }
    faces.truncate(MAX_GDI_FONTS);
    let ControlFlow::Continue(set) = font_set(refresh, go_on) else { return Ok(Vec::new()) };
    let Plan { mut files, ask } = plan(faces, set.as_ref());
    // Asking for a face's files takes about a third of a millisecond, and apps look at the fonts
    // every few seconds: a face still asked for keeps the files it had while those exist and GDI's
    // font for it still has the same `head` table. A face no longer listed is forgotten, so one
    // activated again is asked for anew, and one whose files couldn't be read is asked again at
    // the next look.
    let mut known = KNOWN_FACES.lock().unwrap_or_else(PoisonError::into_inner);
    if refresh {
        known.clear();
    }
    let mut now = BTreeMap::new();
    for entry in &ask {
        if !go_on() {
            *known = now;
            return Ok(Vec::new());
        }
        #[cfg(test)]
        ASKED.with_borrow_mut(|asked| asked.push(entry.name));
        let key = (entry.name, entry.charset);
        let cached = known.remove(&key);
        let face = with_font(&dc, &entry.font, || {
            let head = head_table(&dc);
            let files = match cached {
                Some(KnownFace { head: Some(was), files })
                    if head.as_ref() == Some(&was) && !files.is_empty() && files.iter().all(|p| p.is_file()) =>
                {
                    files
                }
                _ => face_files(&interop, &dc),
            };
            KnownFace { head, files }
        });
        now.insert(key, face.unwrap_or(KnownFace { head: None, files: Vec::new() }));
    }
    *known = now;
    files.extend(known.values().flat_map(|f| &f.files).cloned());
    Ok(files.into_iter().collect())
}

/// DirectWrite's font set by GDI's names. With `refresh`, without the fonts whose file no longer exists, which the set can
/// hold for a moment. `None` when DirectWrite gives no set, as before Windows 10. It breaks off once `go_on`, asked before
/// each font, says no.
fn font_set(refresh: bool, go_on: &dyn Fn() -> bool) -> ControlFlow<(), Option<FontSet>> {
    #[cfg(test)]
    if NO_SET.get() {
        return ControlFlow::Continue(None);
    }
    let mut fonts = match crate::directwrite::set_fonts(go_on) {
        Ok(Some(fonts)) => fonts,
        Ok(None) => return ControlFlow::Break(()),
        Err(_) => return ControlFlow::Continue(None),
    };
    if refresh {
        fonts = without_deleted(fonts);
    }
    ControlFlow::Continue((!fonts.is_empty()).then(|| FontSet::new(fonts, &installed_folders())))
}

/// The folders where Windows keeps the fonts installed for all users and for this user.
fn installed_folders() -> Vec<PathBuf> {
    [("WINDIR", "Fonts"), ("LOCALAPPDATA", r"Microsoft\Windows\Fonts")]
        .into_iter()
        .filter_map(|(variable, folder)| Some(PathBuf::from(std::env::var_os(variable)?).join(folder)))
        .filter(|folder| folder.is_absolute())
        .collect()
}

#[cfg(test)]
thread_local! {
    /// The names [`gdi_files`] asked GDI for on this thread.
    static ASKED: std::cell::RefCell<Vec<FontName>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Whether [`font_set`] gives no set on this thread.
    static NO_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A GDI face: its name and its character set.
type FaceKey = (FontName, u8);

/// What the last look found for a face: the `head` table of GDI's font for it, and its files.
struct KnownFace {
    head: Option<Vec<u8>>,
    files: Vec<PathBuf>,
}

/// The faces GDI was asked for at the last look ([`gdi_files`]).
static KNOWN_FACES: Mutex<BTreeMap<FaceKey, KnownFace>> = Mutex::new(BTreeMap::new());

/// Runs `f` with a font made from `font` selected into the guard's device context, then puts the
/// context's own font back and deletes the font. `None` when GDI can't make or select the font.
#[allow(unsafe_code)]
fn with_font<R>(dc: &MemoryDc, font: &LOGFONTW, f: impl FnOnce() -> R) -> Option<R> {
    // SAFETY: the font is selected into the guard's device context only while `f` runs, then the
    // context's own font goes back and the font is deleted.
    unsafe {
        let gdi_font = CreateFontIndirectW(font);
        if gdi_font.is_invalid() {
            return None;
        }
        let first = SelectObject(dc.0, HGDIOBJ::from(gdi_font));
        if first.is_invalid() {
            let _ = DeleteObject(HGDIOBJ::from(gdi_font));
            return None;
        }
        let out = f();
        SelectObject(dc.0, first);
        // Failing to delete it leaks a handle, which there's nothing to do about.
        let _ = DeleteObject(HGDIOBJ::from(gdi_font));
        Some(out)
    }
}

/// The `head` table of the font selected into the guard's device context, which tells one font
/// file from another (its checksum, revision and dates). `None` for fonts without one.
#[allow(unsafe_code)]
fn head_table(dc: &MemoryDc) -> Option<Vec<u8>> {
    const HEAD: u32 = u32::from_le_bytes(*b"head");
    /// A `head` table is 54 bytes long.
    const MAX_HEAD: u32 = 256;
    // SAFETY: the buffer is sized from GDI's answer, which is checked against its limit.
    unsafe {
        let len = GetFontData(dc.0, HEAD, 0, None, 0);
        if len == 0 || len > MAX_HEAD {
            return None;
        }
        let mut head = vec![0u8; len as usize];
        (GetFontData(dc.0, HEAD, 0, Some(head.as_mut_ptr().cast()), len) == len).then_some(head)
    }
}

/// Have GDI call `add` with `out` for each font of the family named `family` (NUL-padded), or for
/// one font of each family when it's empty.
#[allow(unsafe_code)]
fn enum_fonts<T>(
    dc: &MemoryDc,
    family: Family,
    add: unsafe extern "system" fn(*const LOGFONTW, *const TEXTMETRICW, u32, LPARAM) -> i32,
    out: &mut T,
) {
    let query = LOGFONTW { lfCharSet: DEFAULT_CHARSET, lfFaceName: family, ..Default::default() };
    // SAFETY: `add` reads the fonts GDI passes and casts the LPARAM back to the `T` it is, which
    // outlives the call (GDI calls back before returning). Its answer is the last callback's.
    let _ = unsafe { EnumFontFamiliesExW(dc.0, &query, Some(add), LPARAM(std::ptr::from_mut(out) as isize), 0) };
}

/// A GDI font list callback adding the font's family name to the `BTreeSet<Family>` in `out`.
#[allow(unsafe_code)]
unsafe extern "system" fn add_family(font: *const LOGFONTW, _: *const TEXTMETRICW, kind: u32, out: LPARAM) -> i32 {
    // SAFETY: GDI passes a valid font, and `out` is the set `enum_fonts` was given.
    let (Some(font), Some(out)) = (unsafe { font.as_ref() }, unsafe { (out.0 as *mut BTreeSet<Family>).as_mut() }) else {
        return 0;
    };
    // Bitmap fonts have no file DirectWrite reads; `@` names are vertical writing's copies.
    if kind & RASTER_FONTTYPE == 0 && font.lfFaceName.first().is_some_and(|&c| c != 0 && c != u16::from(b'@')) {
        out.insert(family_name(&font.lfFaceName));
    }
    i32::from(out.len() < MAX_GDI_FONTS)
}

/// A GDI font list callback adding the font to the `Vec<Entry<LOGFONTW>>` in `out`.
#[allow(unsafe_code)]
unsafe extern "system" fn add_face(font: *const LOGFONTW, metrics: *const TEXTMETRICW, kind: u32, out: LPARAM) -> i32 {
    // SAFETY: `EnumFontFamiliesExW` passes an ENUMLOGFONTEXW, whose first member is the LOGFONTW, and metrics that start
    // as a TEXTMETRICW does, and `out` is the list `enum_fonts` was given.
    let (font, metrics, out) = unsafe { (font.cast::<ENUMLOGFONTEXW>().as_ref(), metrics.as_ref(), (out.0 as *mut Vec<Entry<LOGFONTW>>).as_mut()) };
    let (Some(font), Some(metrics), Some(out)) = (font, metrics, out) else {
        return 0;
    };
    if kind & RASTER_FONTTYPE == 0 && out.len() < MAX_GDI_FONTS {
        let logfont = font.elfLogFont;
        out.push(Entry {
            name: FontName { family: family_name(&logfont.lfFaceName), weight: logfont.lfWeight, italic: logfont.lfItalic != 0 },
            charset: logfont.lfCharSet.0,
            looks: looks(&font.elfFullName, metrics, kind),
            font: logfont,
        });
    }
    i32::from(out.len() < MAX_GDI_FONTS)
}

/// What GDI says about a font besides its name and its character set, which is a member of `m` too.
fn looks(name: &[u16], m: &TEXTMETRICW, kind: u32) -> Looks {
    let metrics = [
        i64::from(m.tmHeight),
        i64::from(m.tmAscent),
        i64::from(m.tmDescent),
        i64::from(m.tmInternalLeading),
        i64::from(m.tmExternalLeading),
        i64::from(m.tmAveCharWidth),
        i64::from(m.tmMaxCharWidth),
        i64::from(m.tmWeight),
        i64::from(m.tmOverhang),
        i64::from(m.tmDigitizedAspectX),
        i64::from(m.tmDigitizedAspectY),
        i64::from(m.tmFirstChar),
        i64::from(m.tmLastChar),
        i64::from(m.tmDefaultChar),
        i64::from(m.tmBreakChar),
        i64::from(m.tmItalic),
        i64::from(m.tmPitchAndFamily.0),
        i64::from(kind),
    ];
    // GDI does not set what follows the end of the name.
    Looks { full_name: full_name(name), metrics }
}

/// The local files of the DirectWrite font face GDI uses for the font selected into the guard's
/// device context.
#[allow(unsafe_code)]
fn face_files(interop: &IDWriteGdiInterop, dc: &MemoryDc) -> Vec<PathBuf> {
    // SAFETY: DirectWrite reads the font selected into the guard's device context; the files
    // array is sized from DirectWrite's count.
    unsafe {
        let Ok(face) = interop.CreateFontFaceFromHdc(dc.0) else { return Vec::new() };
        let mut count = 0;
        if face.GetFiles(&mut count, None).is_err() || count == 0 || count > MAX_FACE_FILES {
            return Vec::new();
        }
        let mut files = vec![None; count as usize];
        if face.GetFiles(&mut count, Some(files.as_mut_ptr())).is_err() {
            return Vec::new();
        }
        files.iter().flatten().filter_map(file_path).filter(|p| p.is_absolute()).collect()
    }
}

/// A font file loaded with GDI for this process only (`AddFontResourceExW` with `FR_PRIVATE`),
/// unloaded when dropped. DirectWrite's system font collection never holds such a font.
#[cfg(any(test, feature = "test-support"))]
pub struct PrivateFont(windows::core::HSTRING);

#[cfg(any(test, feature = "test-support"))]
impl PrivateFont {
    /// Loads the font file at `path` for this process.
    #[allow(unsafe_code)]
    pub fn load(path: &std::path::Path) -> std::io::Result<Self> {
        use windows::Win32::Graphics::Gdi::{AddFontResourceExW, FR_PRIVATE};
        let path = windows::core::HSTRING::from(path.as_os_str());
        // SAFETY: a NUL-terminated path that outlives the call.
        if unsafe { AddFontResourceExW(&path, FR_PRIVATE, None) } == 0 {
            return Err(std::io::Error::other("GDI loaded no font from the file"));
        }
        Ok(Self(path))
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for PrivateFont {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        use windows::Win32::Graphics::Gdi::{FR_PRIVATE, RemoveFontResourceExW};
        // SAFETY: the NUL-terminated path the font was loaded from. Failing to unload it leaves it
        // loaded until the process ends.
        let _ = unsafe { RemoveFontResourceExW(&self.0, FR_PRIVATE.0, None) };
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use super::{FontName, PrivateFont};

    /// Held by each test that looks at GDI's fonts, so one test's refresh doesn't clear the
    /// remembered faces another test relies on.
    static LOOKS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn one_look_at_a_time() -> std::sync::MutexGuard<'static, ()> {
        LOOKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Writes the test font, renamed to `family` (as many letters as "Ubuntu"), to `name` in
    /// `dir`. With `touch`, the modified date in its `head` table differs from the original's.
    fn renamed_font(dir: &Path, name: &str, family: &str, touch: bool) -> PathBuf {
        assert_eq!(family.len(), "Ubuntu".len());
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../font-subset/tests/data/ubuntu/Ubuntu-Regular.ttf");
        let mut data = std::fs::read(source).unwrap();
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
        for (from, to) in [(utf16("Ubuntu"), utf16(family)), (b"Ubuntu".to_vec(), family.as_bytes().to_vec())] {
            let mut i = 0;
            while let Some(at) = data[i..].windows(from.len()).position(|w| w == from) {
                data[i + at..i + at + to.len()].copy_from_slice(&to);
                i += at + to.len();
            }
        }
        if touch {
            let tables = usize::from(u16::from_be_bytes([data[4], data[5]]));
            let head = (0..tables).map(|t| 12 + 16 * t).find(|&r| &data[r..r + 4] == b"head").unwrap();
            let offset = u32::from_be_bytes(data[head + 8..head + 12].try_into().unwrap()) as usize;
            // The low byte of `modified`, a LONGDATETIME at offset 28.
            data[offset + 35] ^= 1;
        }
        let file = dir.join(name);
        std::fs::write(&file, data).unwrap();
        file
    }

    /// Loads the test font, renamed to `family`, with GDI for this process only, from a file
    /// without an extension outside the font folders, and returns [`super::gdi_font_files`] and
    /// the file's path while it is loaded.
    fn files_with_private_font(family: &str) -> (Vec<PathBuf>, PathBuf) {
        let temp = tempfile::Builder::new().prefix("craft-gdi-fonts-").tempdir().unwrap();
        let file = renamed_font(temp.path(), "29457", family, false);
        let _look = one_look_at_a_time();
        let font = PrivateFont::load(&file).unwrap();
        let files = super::gdi_font_files(true, &|| true);
        drop(font);
        (files, file)
    }

    fn listed(files: &[PathBuf], file: &Path) -> bool {
        let wanted = file.to_string_lossy().to_lowercase();
        files.iter().any(|f| f.to_string_lossy().to_lowercase() == wanted)
    }

    /// GDI lists the installed fonts, by their files' full paths.
    #[test]
    fn gdi_lists_the_installed_font_files() {
        let _look = one_look_at_a_time();
        let files = super::gdi_font_files(true, &|| true);
        assert!(files.iter().all(|f| f.is_absolute()), "{:?}", files.first());
        let fonts = Path::new(&std::env::var("WINDIR").unwrap()).join("Fonts").to_string_lossy().to_lowercase();
        assert!(files.iter().any(|f| f.to_string_lossy().to_lowercase().starts_with(&fonts)), "{} files, {:?}", files.len(), files.first());
    }

    /// A look that is told to stop at its first, its middle or its last question asks for no further font and gives no
    /// files, with DirectWrite's font set and without it. The next look is whole.
    #[test]
    fn a_stopped_look_asks_for_no_further_font() {
        let _look = one_look_at_a_time();
        // The question at which the look is told to stop; 0 for never.
        let look = |refresh: bool, stop_at: usize| {
            let asked = std::cell::Cell::new(0);
            let files = super::gdi_font_files(refresh, &|| {
                asked.set(asked.get() + 1);
                asked.get() != stop_at
            });
            (files, asked.get())
        };
        for with_set in [true, false] {
            super::NO_SET.set(!with_set);
            let (whole, questions) = look(true, 0);
            assert!(!whole.is_empty() && questions > 1, "{} files, {questions} questions", whole.len());
            for stop_at in [1, questions / 2, questions] {
                assert_eq!(look(true, stop_at), (Vec::new(), stop_at), "with the set: {with_set}");
                assert_eq!(look(false, 0), (whole.clone(), questions), "with the set: {with_set}");
            }
        }
        super::NO_SET.set(false);
    }

    /// A look that remembers nothing, with DirectWrite's font set or without it: the files in lower case, and the names
    /// that GDI was asked for.
    fn look(with_set: bool) -> (BTreeSet<String>, BTreeSet<FontName>) {
        super::ASKED.take();
        super::NO_SET.set(!with_set);
        let files = super::gdi_font_files(true, &|| true);
        super::NO_SET.set(false);
        let files = files.iter().map(|f| f.to_string_lossy().to_lowercase()).collect();
        (files, super::ASKED.take().into_iter().collect())
    }

    /// GDI is not asked for Windows' own fonts, which DirectWrite's set has, and the list has every file that GDI gives
    /// when it is asked for all fonts. A file that only the set gives shares its font name with another installed file, or
    /// GDI was asked for that name too.
    #[test]
    fn installed_fonts_are_listed_without_asking_gdi_for_them() {
        let _look = one_look_at_a_time();
        let (files, asked) = look(true);
        let (all_files, all_names) = look(false);
        assert!(!all_files.is_empty());
        assert!(asked.len() < all_names.len(), "asked for {} of {} names", asked.len(), all_names.len());

        for (family, weight, italic) in [("Tahoma", 400, false), ("Tahoma", 700, false), ("Arial", 400, false), ("Arial", 400, true)] {
            let name = FontName { family: super::family_name(&family.encode_utf16().collect::<Vec<_>>()), weight, italic };
            assert!(all_names.contains(&name), "GDI does not list {family} {weight}, italic {italic}");
            assert!(!asked.contains(&name), "asked for {family} {weight}, italic {italic}");
        }
        let set = super::font_set(true, &|| true).continue_value().flatten().unwrap();

        let missing: Vec<_> = all_files.difference(&files).collect();
        assert!(missing.is_empty(), "{missing:?}");
        let shared: BTreeSet<String> = all_names
            .iter()
            .filter(|name| set.installed(name).len() > 1 || asked.contains(*name))
            .flat_map(|name| set.installed(name))
            .map(|f| f.to_string_lossy().to_lowercase())
            .collect();
        let added: Vec<_> = files.difference(&all_files).filter(|f| !shared.contains(*f)).collect();
        assert!(added.is_empty(), "{added:?}");
    }

    /// A copy of an installed font, which GDI describes as it does the installed one, is listed by its own file as long
    /// as it is loaded.
    #[test]
    fn a_loaded_copy_of_an_installed_font_is_listed_by_its_file() {
        let temp = tempfile::Builder::new().prefix("craft-gdi-fonts-").tempdir().unwrap();
        let copy = temp.path().join("29461");
        std::fs::copy(Path::new(&std::env::var("WINDIR").unwrap()).join(r"Fonts\tahoma.ttf"), &copy).unwrap();
        let _look = one_look_at_a_time();
        let font = PrivateFont::load(&copy).unwrap();
        let files = super::gdi_font_files(false, &|| true);
        drop(font);
        assert!(listed(&files, &copy), "{} not in {} files", copy.display(), files.len());
        assert!(!listed(&super::gdi_font_files(false, &|| true), &copy), "{} still listed", copy.display());
    }

    /// A font only GDI has loaded is listed by its file: DirectWrite's system collection never
    /// holds a font loaded for one process.
    #[test]
    fn fonts_only_gdi_has_loaded_are_listed_by_their_files() {
        let (files, file) = files_with_private_font("GdiOnl");
        assert!(listed(&files, &file), "{} not in {} files", file.display(), files.len());
    }

    /// A font loaded with the family name, weight and style of an installed font is listed by its
    /// own file, which GDI uses in its place. The installed font's file stays listed.
    #[test]
    fn a_gdi_font_named_like_an_installed_one_is_listed_by_its_file() {
        let (files, file) = files_with_private_font("Tahoma");
        assert!(listed(&files, &file), "{} not in {} files", file.display(), files.len());
        let installed = Path::new(&std::env::var("WINDIR").unwrap()).join(r"Fonts\tahoma.ttf");
        assert!(listed(&files, &installed), "{} not in {} files", installed.display(), files.len());
    }

    /// A face GDI now takes from another file is listed by the new file at the next look, even
    /// while the file it came from still exists.
    #[test]
    fn a_face_that_moves_to_another_file_is_listed_by_the_new_one() {
        let temp = tempfile::Builder::new().prefix("craft-gdi-fonts-").tempdir().unwrap();
        let first = renamed_font(temp.path(), "first", "GdiMov", false);
        let second = renamed_font(temp.path(), "second", "GdiMov", true);
        let _look = one_look_at_a_time();
        let font = PrivateFont::load(&first).unwrap();
        let files = super::gdi_font_files(false, &|| true);
        drop(font);
        assert!(listed(&files, &first), "{} not in {} files", first.display(), files.len());
        let font = PrivateFont::load(&second).unwrap();
        let files = super::gdi_font_files(false, &|| true);
        drop(font);
        assert!(listed(&files, &second), "{} not in {} files", second.display(), files.len());
        assert!(!listed(&files, &first), "{} still listed", first.display());
    }
}
