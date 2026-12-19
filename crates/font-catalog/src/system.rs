//! The platform's font service through fontique: CoreText's available fonts on macOS (fonts that
//! Adobe Fonts, RightFont and other managers activate from their own folders included),
//! DirectWrite's system font collection on Windows (per-user fonts and font-service fonts
//! included, with the files of fonts GDI has loaded that the collection leaves out), and fontconfig on Linux and FreeBSD (Flatpak's host fonts included).
//!
//! One fontique collection serves the whole process: the catalog lists its files, and the UI's
//! font fallback ([`collection`]) queries the same collection, so the system's fonts are
//! enumerated once.

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
mod imp {
    use std::path::PathBuf;
    use std::sync::{Mutex, PoisonError};

    use fontique::{Collection, CollectionOptions, GenericFamily, SourceKind};

    struct Shared {
        generation: u64,
        collection: Collection,
    }

    static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

    /// A new collection of the system's fonts. `None` when fontique panics (its DirectWrite
    /// backend unwraps a failed factory). The font store is not loaded: the catalog's scan walks
    /// it directly.
    fn build() -> Option<Collection> {
        std::panic::catch_unwind(|| Collection::new(CollectionOptions { shared: false, system_fonts: true })).ok()
    }

    fn with<R>(refresh: bool, f: impl FnOnce(&mut Shared) -> R) -> R {
        let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        let generation = guard.as_ref().map_or(0, |s| s.generation);
        let shared = match &mut *guard {
            Some(shared) if !refresh => shared,
            slot => {
                let collection = build().unwrap_or_else(|| Collection::new(CollectionOptions { shared: false, system_fonts: false }));
                slot.insert(Shared { generation: generation + 1, collection })
            }
        };
        f(shared)
    }

    pub fn collection() -> Collection {
        with(false, |s| s.collection.clone())
    }

    pub fn generation() -> u64 {
        SHARED.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map_or(0, |s| s.generation)
    }

    pub fn refresh() {
        with(true, |_| ());
    }

    pub fn font_files(refresh: bool) -> Vec<PathBuf> {
        let mut files = with(refresh, |s| {
            let names: Vec<String> = s.collection.family_names().map(str::to_owned).collect();
            names
                .iter()
                .filter_map(|name| s.collection.family_by_name(name))
                .flat_map(|family| {
                    family
                        .fonts()
                        .iter()
                        .filter_map(|font| match font.source().kind() {
                            SourceKind::Path(path) => Some(path.to_path_buf()),
                            SourceKind::Memory(_) => None,
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<PathBuf>>()
        });
        // Fonts a font service loads with GDI from its own folders, which DirectWrite's collection
        // doesn't always hold. Read after the shared collection's lock is released.
        #[cfg(windows)]
        files.extend(craft_font_os_windows::gdi_font_files(refresh));
        files.sort();
        files.dedup();
        files
    }

    pub fn generic_family_names(generic: crate::Generic) -> Vec<String> {
        let generic = match generic {
            crate::Generic::SansSerif => GenericFamily::SansSerif,
            crate::Generic::Serif => GenericFamily::Serif,
            crate::Generic::Monospace => GenericFamily::Monospace,
            crate::Generic::SystemUi => GenericFamily::SystemUi,
        };
        with(false, |s| {
            let ids: Vec<_> = s.collection.generic_families(generic).collect();
            ids.into_iter().filter_map(|id| s.collection.family_name(id).map(str::to_owned)).collect()
        })
    }

    #[cfg(test)]
    mod tests {
        #[cfg(windows)]
        use super::*;
        #[cfg(windows)]
        use std::path::Path;

        /// DirectWrite lists the installed fonts, by their files' full paths.
        #[cfg(windows)]
        #[test]
        fn directwrite_lists_the_installed_font_files() {
            let files = font_files(true);
            assert!(files.iter().all(|f| f.is_absolute()), "{:?}", files.first());
            let fonts = Path::new(&std::env::var("WINDIR").unwrap()).join("Fonts").to_string_lossy().to_lowercase();
            assert!(files.iter().any(|f| f.to_string_lossy().to_lowercase().starts_with(&fonts)), "{} files, {:?}", files.len(), files.first());
        }

        /// A font only GDI has loaded, from a file without an extension outside the font folders,
        /// is in the catalog's families after a scan with the font service.
        #[cfg(windows)]
        #[test]
        fn a_font_only_gdi_has_loaded_is_in_the_catalog() {
            let dir = std::env::temp_dir().join(format!("craft-font-catalog-gdi-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../font-subset/tests/data/ubuntu/Ubuntu-Regular.ttf");
            let mut data = std::fs::read(source).unwrap();
            let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
            for (from, to) in [(utf16("Ubuntu"), utf16("GdiCat")), (b"Ubuntu".to_vec(), b"GdiCat".to_vec())] {
                let mut i = 0;
                while let Some(at) = data[i..].windows(from.len()).position(|w| w == from) {
                    data[i + at..i + at + to.len()].copy_from_slice(&to);
                    i += at + to.len();
                }
            }
            let file = dir.join("29458");
            std::fs::write(&file, data).unwrap();
            let font = craft_font_os_windows::PrivateFont::load(&file).unwrap();
            let catalog = crate::Catalog::new(crate::FontEnv::from_process()).with_font_service(true).with_registry(false);
            catalog.rescan();
            drop(font);
            let families = catalog.families();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(families.iter().any(|f| f == "GdiCat"), "GdiCat not in {} families", families.len());
        }
    }
}

#[cfg(not(all(feature = "system", not(target_arch = "wasm32"))))]
mod imp {
    use std::path::PathBuf;

    pub fn font_files(_refresh: bool) -> Vec<PathBuf> {
        Vec::new()
    }

    pub fn generic_family_names(_generic: crate::Generic) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
/// The process's fontique collection of the system's fonts, built on the
/// first call (which waits for the enumeration; later calls are cheap clones that share it).
/// Clones taken before a rescan keep the fonts as they were: compare [`generation`] to know when
/// to take a new one.
pub fn collection() -> fontique::Collection {
    imp::collection()
}

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
/// Counts the builds of [`collection`]: 0 before the first, one more after each rescan that asked
/// the font service again.
pub fn generation() -> u64 {
    imp::generation()
}

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
/// Enumerate the system's fonts again (a catalog's [`crate::Catalog::rescan`] does this).
pub fn refresh() {
    imp::refresh();
}

/// The font files the platform's font service lists, enumerating again first with `refresh`.
pub(crate) fn font_files(refresh: bool) -> Vec<std::path::PathBuf> {
    imp::font_files(refresh)
}

/// The families the platform's font service lists for `generic`, most preferred first; none
/// without the `system` feature.
pub(crate) fn generic_family_names(generic: crate::Generic) -> Vec<String> {
    imp::generic_family_names(generic)
}
