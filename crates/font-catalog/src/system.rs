//! The platform's font service through fontique: CoreText's available fonts on macOS (fonts that
//! Adobe Fonts, RightFont and other managers activate from their own folders included),
//! DirectWrite's system font collection on Windows (per-user fonts and font-service fonts
//! included, with the files of fonts GDI has loaded that the collection leaves out), and
//! fontconfig on Linux and FreeBSD (Flatpak's host fonts included).
//!
//! One fontique collection serves the whole process: the catalog lists its files, and the UI's
//! font fallback ([`collection`]) queries the same collection. On Windows the catalog lists
//! DirectWrite's files and the font store's without the collection, which is then built when
//! something else asks for it; only when DirectWrite gives no list are the collection's files
//! listed. On Linux and FreeBSD each build
//! loads fontconfig's fonts twice, once through fontique and once to list the files directly.
//! If fontconfig has no fonts, the build leaves out fontique's system fonts.
//! Fontique lists files one family at a time, and each family costs a sort of every installed
//! font. The shared collection and file list are kept until a refresh.

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
mod imp {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    use fontique::{Collection, CollectionOptions, GenericFamily, SourceKind};

    use crate::env::is_store_working_folder;
    use crate::{FontEnv, font_store_dir};

    struct Shared {
        generation: u64,
        collection: Collection,
        /// The font files listed when `collection` was built.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        files: Vec<PathBuf>,
        /// What [`loaded_files`] gave right before `collection` was built. A font loaded meanwhile is then in the
        /// collection and not in here, so the next change check sees it as new instead of missing it.
        #[cfg(target_os = "macos")]
        loaded: Vec<PathBuf>,
    }

    static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

    /// A new collection of the font store's fonts, and with `system_fonts` of the system's, with
    /// the store's files handed to it. `None` when fontique panics: its DirectWrite backend unwraps
    /// a failed factory, and its fontconfig backend a sort of no fonts.
    fn build(system_fonts: bool) -> Option<(Collection, Vec<PathBuf>)> {
        std::panic::catch_unwind(|| {
            #[cfg(test)]
            assert!(!(system_fonts && SYSTEM_FAILS.get()), "the test's system collection fails");
            let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts });
            let store = font_store_dir(&FontEnv::from_process()).filter(|d| d.is_dir());
            let files = store.map(|dir| load_store(&mut collection, &dir)).unwrap_or_default();
            (collection, files)
        })
        .ok()
    }

    /// Adds the font store `dir`'s fonts ([`store_files`]) to `collection`, one file at a time, and
    /// returns the files: fontique 0.11 adds every font gathered in one `load_fonts_from_paths` call
    /// to its family again for each face it registers, so one call over the whole store repeats its
    /// fonts quadratically in the number of files.
    fn load_store(collection: &mut Collection, dir: &Path) -> Vec<PathBuf> {
        let files = store_files(dir);
        for file in &files {
            collection.load_fonts_from_paths([file]);
        }
        files
    }

    /// Most faces a font-store collection may have to be handed to fontique. fontique 0.11
    /// registers a collection file once for every face in it, each time scanning all its faces
    /// again and rebuilding the family's font list, so the work grows with the fourth power of
    /// the face count. Larger collections are left to the catalog's own scan, which reads each
    /// face once.
    const MAX_COLLECTION_FACES: u32 = 64;
    /// Most font-store files handed to fontique.
    const MAX_STORE_FILES: usize = 20_000;
    /// Most font-store folder entries looked at, as the catalog's scan bounds its own walk.
    const MAX_STORE_ENTRIES: usize = 200_000;
    /// How deep the store's folders are walked: fontique's own depth for a folder it is given.
    const MAX_STORE_DEPTH: u32 = 16;

    /// The regular files under the font store `dir` that fontique may import, in the order
    /// fontique walks a folder: at most [`MAX_STORE_FILES`] of the first [`MAX_STORE_ENTRIES`]
    /// entries, no deeper than [`MAX_STORE_DEPTH`], without collections of more than
    /// [`MAX_COLLECTION_FACES`] faces, without the store's working folders
    /// ([`is_store_working_folder`]) and without pipes, devices or other special files. Links
    /// are followed, as fontique and the catalog's scan follow them; a folder reached again
    /// through a link is walked once.
    fn store_files(dir: &Path) -> Vec<PathBuf> {
        StoreWalk::of(dir, |path| collection_faces(path) <= MAX_COLLECTION_FACES, &|| true)
    }

    /// The font files under the font store `dir`, found as [`store_files`] finds files, collections
    /// of any size included: the files with a font file's extension, which are not opened, and the
    /// other files that start with a font header. It stops before the next entry once `go_on` says no.
    #[cfg(any(windows, test))]
    fn store_fonts(dir: &Path, go_on: &dyn Fn() -> bool) -> Vec<PathBuf> {
        StoreWalk::of(dir, |path| crate::is_font_file(path) || has_font_header(path), go_on)
    }

    struct StoreWalk<'a> {
        /// Whether a regular file is taken.
        takes: fn(&Path) -> bool,
        /// Asked before each entry. Once it says no the walk ends.
        go_on: &'a dyn Fn() -> bool,
        files: Vec<PathBuf>,
        entries: usize,
        seen_dirs: HashSet<PathBuf>,
    }

    impl<'a> StoreWalk<'a> {
        fn of(dir: &Path, takes: fn(&Path) -> bool, go_on: &'a dyn Fn() -> bool) -> Vec<PathBuf> {
            let mut walk = Self { takes, go_on, files: Vec::new(), entries: 0, seen_dirs: HashSet::new() };
            walk.dir(dir, 0);
            walk.files
        }

        fn dir(&mut self, dir: &Path, depth: u32) {
            if !self.seen_dirs.insert(std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())) {
                return;
            }
            let Ok(rd) = std::fs::read_dir(dir) else { return };
            for entry in rd.flatten() {
                self.entries += 1;
                if !(self.go_on)() || self.entries > MAX_STORE_ENTRIES || self.files.len() >= MAX_STORE_FILES {
                    return;
                }
                if depth == 0 && is_store_working_folder(&entry.file_name()) {
                    continue;
                }
                let path = entry.path();
                let Ok(meta) = std::fs::metadata(&path) else { continue };
                if meta.is_dir() {
                    if depth < MAX_STORE_DEPTH {
                        self.dir(&path, depth + 1);
                    }
                } else if meta.is_file() && (self.takes)(&path) {
                    self.files.push(path);
                }
            }
        }
    }

    /// The face count a collection's header declares; 1 for any other file.
    fn collection_faces(path: &Path) -> u32 {
        use std::io::Read;
        #[cfg(test)]
        STORE_FILES_OPENED.set(STORE_FILES_OPENED.get() + 1);
        let mut head = [0u8; 12];
        match std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)) {
            Ok(()) if head.starts_with(b"ttcf") => u32::from_be_bytes([head[8], head[9], head[10], head[11]]),
            _ => 1,
        }
    }

    fn with<R>(refresh: bool, f: impl FnOnce(&mut Shared) -> R) -> R {
        let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        let generation = guard.as_ref().map_or(0, |s| s.generation);
        let shared = match &mut *guard {
            Some(shared) if !refresh => shared,
            slot => {
                #[cfg(target_os = "macos")]
                let loaded = loaded_files(&|| true);
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                let fontconfig = craft_font_os_fontconfig::font_files();
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                let system_fonts = fontconfig.as_ref().is_none_or(|files| !files.is_empty()) || craft_font_os_fontconfig::has_fonts() != Some(false);
                #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
                let system_fonts = true;
                let (collection, _store_files) = system_fonts
                    .then(|| build(true))
                    .flatten()
                    .or_else(|| build(false))
                    .unwrap_or_else(|| (Collection::new(CollectionOptions { shared: false, system_fonts: false }), Vec::new()));
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                let mut collection = collection;
                // Recheck an empty list only when using system fonts. Otherwise, keep it empty so the next refresh can find a newly installed font.
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                let fontconfig = if system_fonts {
                    fontconfig.filter(|files| !files.is_empty()).or_else(craft_font_os_fontconfig::font_files)
                } else {
                    fontconfig
                };
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                let files = list_files(fontconfig, _store_files, &mut collection);
                slot.insert(Shared {
                    generation: generation + 1,
                    collection,
                    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                    files,
                    #[cfg(target_os = "macos")]
                    loaded,
                })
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

    pub fn list_fonts(refresh: bool, go_on: &dyn Fn() -> bool) -> super::Listed {
        // Both from one build of the collection, which can be older than this call.
        #[cfg(target_os = "macos")]
        let (mut files, loaded) = with(refresh, |s| (family_files(&mut s.collection, go_on), s.loaded.clone()));
        // Fonts a font service loads with GDI from its own folders, which DirectWrite's collection
        // doesn't always hold. Read before DirectWrite so a change between the two reads is seen next time.
        #[cfg(windows)]
        let loaded = craft_font_os_windows::gdi_font_files_while(refresh, go_on);
        if !go_on() {
            return super::Listed::default();
        }
        #[cfg(not(target_os = "macos"))]
        let mut files = service_files(refresh, go_on);
        #[cfg(not(any(target_os = "macos", windows)))]
        let loaded = Vec::new();
        #[cfg(windows)]
        files.extend(loaded.iter().cloned());
        files.sort();
        files.dedup();
        super::Listed { files, loaded }
    }

    pub fn loaded_files(go_on: &dyn Fn() -> bool) -> Vec<PathBuf> {
        #[cfg(not(windows))]
        let _ = go_on;
        #[cfg(target_os = "macos")]
        let mut files = craft_appkit::fonts::available_font_files();
        #[cfg(windows)]
        let mut files = craft_font_os_windows::gdi_font_files_while(false, go_on);
        #[cfg(not(any(target_os = "macos", windows)))]
        let mut files = Vec::new();
        files.sort();
        files.dedup();
        files
    }

    /// The files of the shared collection's fonts.
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "macos", windows)))]
    fn service_files(refresh: bool, go_on: &dyn Fn() -> bool) -> Vec<PathBuf> {
        with(refresh, |s| family_files(&mut s.collection, go_on))
    }

    /// The files of DirectWrite's system fonts and of the font store's. This builds no collection,
    /// and with `refresh` builds the shared one anew only when there is one. Without DirectWrite's
    /// list, the files of the shared collection's fonts.
    #[cfg(windows)]
    fn service_files(refresh: bool, go_on: &dyn Fn() -> bool) -> Vec<PathBuf> {
        let listed = directwrite_files(refresh, go_on);
        // Before anything builds a collection, which doesn't stop early.
        if !go_on() {
            return Vec::new();
        }
        let Some(mut files) = listed else { return with(refresh, |s| family_files(&mut s.collection, go_on)) };
        if refresh && generation() > 0 {
            with(true, |_| ());
        }
        if let Some(store) = font_store_dir(&FontEnv::from_process()).filter(|d| d.is_dir()) {
            files.extend(store_fonts(&store, go_on));
        }
        files
    }

    #[cfg(windows)]
    fn directwrite_files(refresh: bool, go_on: &dyn Fn() -> bool) -> Option<Vec<PathBuf>> {
        #[cfg(test)]
        if LIST_FAILS.get() {
            return None;
        }
        craft_font_os_windows::directwrite_font_files_while(refresh, go_on)
    }

    /// The files of fontconfig's fonts and of the font store's, listed once for each build of the
    /// shared collection. Without fontconfig, the files of the shared collection's fonts.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn service_files(refresh: bool, _go_on: &dyn Fn() -> bool) -> Vec<PathBuf> {
        with(refresh, |s| s.files.clone())
    }

    /// Lists fontconfig's files and store files that start with a font header. Store files are
    /// checked only for the header, not for a complete font. Without a fontconfig list, lists
    /// the collection's own files.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn list_files(fontconfig: Option<Vec<PathBuf>>, store_files: Vec<PathBuf>, collection: &mut Collection) -> Vec<PathBuf> {
        match fontconfig {
            Some(mut files) => {
                files.extend(store_files.into_iter().filter(|f| has_font_header(f)));
                files
            }
            // The whole list: it is kept with the collection.
            None => family_files(collection, &|| true),
        }
    }

    /// Whether `path` is a regular file that starts as a TrueType or OpenType font or collection
    /// does.
    #[cfg(any(target_os = "linux", target_os = "freebsd", windows, test))]
    fn has_font_header(path: &Path) -> bool {
        use std::io::Read;
        #[cfg(test)]
        STORE_FILES_OPENED.set(STORE_FILES_OPENED.get() + 1);
        let Ok(mut file) = crate::scan::open_nonblocking(path) else { return false };
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return false;
        }
        let mut tag = [0u8; 4];
        file.read_exact(&mut tag).is_ok() && matches!(&tag, [0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf")
    }

    /// The files of the collection's fonts, looked up one family at a time. With fontconfig each
    /// lookup of a system family sorts all the installed fonts, so the time grows with the families
    /// times the fonts. It stops before the next family once `go_on` says no.
    fn family_files(collection: &mut Collection, go_on: &dyn Fn() -> bool) -> Vec<PathBuf> {
        let names: Vec<String> = collection.family_names().map(str::to_owned).collect();
        let mut files = Vec::new();
        for name in &names {
            if !go_on() {
                break;
            }
            #[cfg(test)]
            FAMILY_LOOKUPS.set(FAMILY_LOOKUPS.get() + 1);
            let Some(family) = collection.family_by_name(name) else { continue };
            files.extend(family.fonts().iter().filter_map(|font| match font.source().kind() {
                SourceKind::Path(path) => Some(path.to_path_buf()),
                SourceKind::Memory(_) => None,
            }));
        }
        files
    }

    #[cfg(test)]
    thread_local! {
        /// How many families [`family_files`] looked up on this thread.
        static FAMILY_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Whether [`build`] panics on this thread when it asks for the system's fonts.
        static SYSTEM_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// How many files [`collection_faces`] and [`has_font_header`] opened on this thread.
        static STORE_FILES_OPENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[cfg(all(test, windows))]
    thread_local! {
        /// Whether [`directwrite_files`] gives no list on this thread.
        static LIST_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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
        use super::*;

        #[cfg(any(windows, target_os = "linux", target_os = "freebsd"))]
        fn font_files(refresh: bool) -> Vec<PathBuf> {
            list_fonts(refresh, &|| true).files
        }

        /// A list that is told to stop looks up no further family, and the next one is whole.
        #[cfg(any(windows, target_os = "linux", target_os = "freebsd"))]
        #[test]
        fn a_stopped_list_looks_up_no_further_family() {
            let root = crate::tests::temp("stopped-list");
            let _remove = crate::tests::RemoveOnDrop(root.clone());
            let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
            for name in ["StopAa", "StopBb", "StopCc"] {
                std::fs::write(root.join(format!("{name}.ttf")), test_font(name)).unwrap();
            }
            load_store(&mut collection, &root);
            let asked = std::cell::Cell::new(0);
            let once = || {
                asked.set(asked.get() + 1);
                asked.get() == 1
            };
            assert_eq!(family_files(&mut collection, &once).len(), 1);
            assert_eq!(family_files(&mut collection, &|| true).len(), 3);
        }

        /// DirectWrite lists the installed fonts, by their files' full paths.
        #[cfg(windows)]
        #[test]
        fn directwrite_lists_the_installed_font_files() {
            let files = font_files(true);
            assert!(files.iter().all(|f| f.is_absolute()), "{:?}", files.first());
            let fonts = Path::new(&std::env::var("WINDIR").unwrap()).join("Fonts").to_string_lossy().to_lowercase();
            assert!(files.iter().any(|f| f.to_string_lossy().to_lowercase().starts_with(&fonts)), "{} files, {:?}", files.len(), files.first());
        }

        /// A folder for a test of DirectWrite's list, which needs a process where nothing else scans
        /// fonts. The test called `name` runs again in a process of its own with `store` in the
        /// folder as the font store, `runs` times, each in a new process with the same folder. The
        /// child gets the folder, and the parent returns `None` after every child passes.
        #[cfg(windows)]
        fn own_process(name: &str, runs: usize) -> Option<PathBuf> {
            const ROOT: &str = "CRAFT_FONT_CATALOG_DIRECTWRITE_TEST";
            if let Some(root) = std::env::var_os(ROOT) {
                return Some(PathBuf::from(root));
            }
            let root = std::env::temp_dir().join(format!("craft-font-catalog-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let _remove = crate::tests::RemoveOnDrop(root.clone());
            std::fs::create_dir_all(root.join("store/family")).unwrap();
            for run in 0..runs {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", &format!("system::imp::tests::{name}"), "--nocapture"])
                    .env(ROOT, &root)
                    .env("CRAFT_FONT_STORE", root.join("store"))
                    .output()
                    .unwrap();
                let text = String::from_utf8_lossy(&output.stdout);
                assert!(output.status.success() && text.contains("1 passed"), "run {run}: {text}{}", String::from_utf8_lossy(&output.stderr));
            }
            None
        }

        /// The list has every file that the families' own fonts have, without a family lookup and
        /// without a collection. When DirectWrite gives no list, the families' files are listed. A
        /// refresh builds the shared collection anew once something has asked for it.
        #[cfg(windows)]
        #[test]
        fn directwrites_files_are_listed_without_family_lookups() {
            let Some(root) = own_process("directwrites_files_are_listed_without_family_lookups", 1) else { return };
            let stored = [root.join("store/family/30112"), root.join("store/family/Stored.ttf")];
            for (file, name) in stored.iter().zip(["StoreX", "Stored"]) {
                std::fs::write(file, test_font(name)).unwrap();
            }
            let license = root.join("store/family/LICENSE");
            std::fs::write(&license, "not a font").unwrap();

            for refresh in [false, true] {
                let files = font_files(refresh);
                assert!(stored.iter().all(|f| files.contains(f)), "{} files", files.len());
                assert!(!files.contains(&license));
                assert_eq!((FAMILY_LOOKUPS.get(), generation()), (0, 0), "refresh {refresh}");
            }

            let files: HashSet<PathBuf> = service_files(false, &|| true).into_iter().collect();
            let by_family: HashSet<PathBuf> = family_files(&mut collection(), &|| true).into_iter().collect();
            assert!(by_family.len() > stored.len(), "{by_family:?}");
            let missing: Vec<_> = by_family.difference(&files).collect();
            assert!(missing.is_empty(), "{missing:?}");
            let gone: Vec<_> = files.iter().filter(|f| !f.is_file()).collect();
            assert!(gone.is_empty(), "{gone:?}");

            assert_eq!(generation(), 1);
            font_files(false);
            assert_eq!(generation(), 1);
            font_files(true);
            assert_eq!(generation(), 2);

            LIST_FAILS.set(true);
            let fallback: HashSet<PathBuf> = service_files(false, &|| true).into_iter().collect();
            assert_eq!(fallback, by_family);
        }

        /// A launch, in a process of its own, with a saved font list and the same fonts as the last
        /// one. The saved list has every font that the first launch read whole. The second launch
        /// reads the faces of no font in the list, and the listing opens no store file,
        /// looks up no family and builds no collection. The files that Windows opens, for GDI's list
        /// among others, are not counted.
        #[cfg(windows)]
        #[test]
        fn a_launch_with_a_saved_list_reads_no_listed_font() {
            let Some(root) = own_process("a_launch_with_a_saved_list_reads_no_listed_font", 2) else { return };
            let (stored, last) = (root.join("store/family/Stored.ttf"), root.join("fonts"));
            let first = !last.exists();
            if first {
                std::fs::write(&stored, test_font("Stored")).unwrap();
            }
            // An hour later, when the font just written has settled.
            crate::saved::AHEAD.set(3_600_000_000_000);
            let list = root.join("list");
            let saved_list = || crate::saved::SavedList::parse(&crate::saved::read(&list).unwrap()).unwrap();
            let last_list = (!first).then(saved_list);
            let catalog = crate::Catalog::new(FontEnv::from_process()).with_font_service(true);
            catalog.set_saved_list_dir(Some(list.clone()));
            catalog.rescan();
            let read: HashSet<PathBuf> = std::mem::take(&mut *crate::scan::FILES_READ.lock().unwrap()).into_iter().collect();
            let fonts: std::collections::BTreeSet<PathBuf> = catalog.scanned_faces().into_iter().filter_map(|f| f.path).collect();
            assert_eq!((STORE_FILES_OPENED.get(), FAMILY_LOOKUPS.get(), generation()), (0, 0, 0));
            let listed = format!("{fonts:?}");
            if first {
                assert!(fonts.contains(&stored) && fonts.len() > 1, "{} fonts", fonts.len());
                assert!(fonts.iter().all(|f| read.contains(f)), "the first launch reads every font");
                let mut saved = saved_list();
                let left_out: HashSet<PathBuf> = fonts.iter().filter(|f| saved.take(f).is_none()).cloned().collect();
                let partly_read = catalog.files_not_read_whole();
                assert!(!left_out.contains(&stored) && left_out.is_subset(&partly_read), "{left_out:?}, {partly_read:?}");
                std::fs::write(&last, listed).unwrap();
            } else {
                assert_eq!(listed, std::fs::read_to_string(&last).unwrap());
                let mut saved = last_list.unwrap();
                let again: Vec<_> = fonts.iter().filter(|f| saved.take(f).is_some() && read.contains(*f)).collect();
                assert!(again.is_empty(), "{again:?}");
            }
        }

        /// The Ubuntu test font with `name` (six letters) in place of `Ubuntu` in all its names.
        #[cfg(any(windows, target_os = "linux", target_os = "freebsd"))]
        fn test_font(name: &str) -> Vec<u8> {
            assert_eq!(name.len(), "Ubuntu".len());
            let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../font-subset/tests/data/ubuntu/Ubuntu-Regular.ttf");
            let mut data = std::fs::read(source).unwrap();
            let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<u8>>();
            for (from, to) in [(utf16("Ubuntu"), utf16(name)), (b"Ubuntu".to_vec(), name.as_bytes().to_vec())] {
                let mut i = 0;
                while let Some(at) = data[i..].windows(from.len()).position(|w| w == from) {
                    data[i + at..i + at + to.len()].copy_from_slice(&to);
                    i += at + to.len();
                }
            }
            data
        }

        /// A folder for a test of fontconfig's fonts. A process reads its fontconfig configuration
        /// from its environment, so the test called `name` runs again in a process of its own, with
        /// `fonts` in the folder as the only font folder, `fonts/rejected` rejected and `store` as
        /// the font store. The child gets the folder. The parent returns `None` after the child
        /// passes or when fontconfig's library is missing.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        fn fontconfig_process(name: &str) -> Option<PathBuf> {
            const ROOT: &str = "CRAFT_FONT_CATALOG_FONTCONFIG_TEST";
            if let Some(root) = std::env::var_os(ROOT) {
                return Some(PathBuf::from(root));
            }
            if fontconfig_sys::statics::LIB_RESULT.is_err() {
                eprintln!("Skipping {name}: fontconfig's library is missing.");
                return None;
            }
            let root = std::env::temp_dir().join(format!("craft-font-catalog-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let config = root.join("fonts.conf");
            let dir = root.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
            let text = format!(
                "<?xml version=\"1.0\"?><fontconfig><dir>{dir}/fonts</dir><cachedir>{dir}/cache</cachedir>\
                 <selectfont><rejectfont><glob>{dir}/fonts/rejected/*</glob></rejectfont></selectfont></fontconfig>"
            );
            std::fs::write(&config, text).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &format!("system::imp::tests::{name}"), "--nocapture"])
                .env(ROOT, &root)
                .env("FONTCONFIG_FILE", &config)
                .env_remove("FONTCONFIG_SYSROOT")
                .env("CRAFT_FONT_STORE", root.join("store"))
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&root);
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&output.stderr));
            None
        }

        /// A refresh lists the fonts installed and leaves out the fonts the configuration rejects
        /// since the last list, a new file of a listed family and a path that is not UTF-8
        /// included. Without a refresh the last list stays.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        #[test]
        fn a_refresh_lists_fontconfigs_fonts_anew() {
            use std::os::unix::ffi::OsStrExt;
            let Some(root) = fontconfig_process("a_refresh_lists_fontconfigs_fonts_anew") else { return };
            let fonts = root.join("fonts");
            std::fs::create_dir_all(&fonts).unwrap();
            let (one, two) = (fonts.join("FamOne"), fonts.join("FamTwo"));
            std::fs::write(&one, test_font("FamOne")).unwrap();
            collection();
            std::fs::write(&two, test_font("FamTwo")).unwrap();
            assert_eq!(font_files(false), std::slice::from_ref(&one));
            assert_eq!(font_files(true), [one.clone(), two.clone()]);

            let deep = fonts.join("deep");
            let added = deep.join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
            std::fs::create_dir_all(&deep).unwrap();
            std::fs::write(&added, test_font("FamOne")).unwrap();
            let config = root.join("fonts.conf");
            let text = std::fs::read_to_string(&config).unwrap().replace("/fonts/rejected/*", "/fonts/FamTwo");
            std::fs::write(&config, text).unwrap();
            assert_eq!(font_files(false), [one.clone(), two]);
            assert_eq!(font_files(true), [one, added]);
        }

        /// Listing fontconfig's fonts looks up no family, and gives the files the families' own
        /// fonts have: fonts without an extension, in subfolders and in the font store included,
        /// fonts the configuration rejects left out.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        #[test]
        fn fontconfigs_fonts_are_listed_without_family_lookups() {
            let Some(root) = fontconfig_process("fontconfigs_fonts_are_listed_without_family_lookups") else { return };
            let mut expected = Vec::new();
            for i in 0..12 {
                expected.push((format!("fonts/Family{i:02}.ttf"), format!("Fam{i:03}")));
            }
            expected.push(("fonts/deep/er/29458".into(), "NoExtn".into()));
            expected.push(("store/family/Stored.ttf".into(), "Stored".into()));
            expected.push(("store/family/30112".into(), "StoreX".into()));
            let rejected = ("fonts/rejected/29459".to_string(), "Reject".to_string());
            for (file, name) in expected.iter().chain([&rejected]) {
                let file = root.join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, test_font(name)).unwrap();
            }
            std::fs::write(root.join("fonts/README"), "not a font").unwrap();
            std::fs::write(root.join("store/family/LICENSE"), "not a font").unwrap();
            std::fs::write(root.join("store/family/Broken.ttf"), "not a font").unwrap();
            let mut paths: Vec<PathBuf> = expected.iter().map(|(file, _)| root.join(file)).collect();
            paths.sort();

            assert_eq!(font_files(true), paths);
            assert_eq!(FAMILY_LOOKUPS.get(), 0);
            let mut by_family = list_files(None, Vec::new(), &mut collection());
            by_family.sort();
            by_family.dedup();
            assert_eq!(by_family, paths);

            // A store font in a family fontconfig has too is listed with the family's other file.
            let shared = root.join("store/family/30113");
            std::fs::write(&shared, test_font("Fam000")).unwrap();
            paths.push(shared);
            paths.sort();
            assert_eq!(font_files(true), paths);
        }

        /// Without an installed font, the font store's fonts are listed and in the shared collection,
        /// and nothing panics. A font installed later is there after a refresh.
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        #[test]
        fn a_system_without_fonts_has_the_font_stores() {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static PANICS: AtomicUsize = AtomicUsize::new(0);
            let Some(root) = fontconfig_process("a_system_without_fonts_has_the_font_stores") else { return };
            let hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                PANICS.fetch_add(1, Ordering::Relaxed);
                hook(info);
            }));
            let stored = root.join("store/family/Stored.ttf");
            std::fs::create_dir_all(stored.parent().unwrap()).unwrap();
            std::fs::write(&stored, test_font("Stored")).unwrap();
            assert_eq!(font_files(true), std::slice::from_ref(&stored));
            assert!(collection().family_by_name("Stored").is_some());
            assert_eq!(generic_family_names(crate::Generic::SansSerif), Vec::<String>::new());

            let installed = root.join("fonts/FamOne.ttf");
            std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
            std::fs::write(&installed, test_font("FamOne")).unwrap();
            assert_eq!(font_files(true), [installed.clone(), stored.clone()]);
            for family in ["FamOne", "Stored"] {
                assert!(collection().family_by_name(family).is_some(), "{family}");
            }

            // Fontconfig has a font, but none it calls a TrueType or OpenType font.
            let config = root.join("fonts.conf");
            let text = std::fs::read_to_string(&config).unwrap();
            let relabel = "<match target=\"scan\"><edit name=\"fontformat\" mode=\"assign\"><string>PCF</string></edit></match></fontconfig>";
            std::fs::write(&config, text.replace("</fontconfig>", relabel)).unwrap();
            std::fs::remove_dir_all(root.join("cache")).unwrap();
            assert_eq!(font_files(true), std::slice::from_ref(&stored));
            assert!(collection().family_id("FamOne").is_some());
            assert_eq!(PANICS.load(Ordering::Relaxed), 0);

            // The store's fonts stay when the system's can't be read.
            SYSTEM_FAILS.set(true);
            assert_eq!(font_files(true), [stored]);
            assert_eq!(PANICS.load(Ordering::Relaxed), 1);
            assert!(collection().family_id("FamOne").is_none());
            assert!(collection().family_by_name("Stored").is_some());
        }

        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        #[test]
        fn a_font_header_is_told_from_other_files() {
            let dir = std::env::temp_dir().join(format!("craft-font-catalog-header-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("file");
            for (start, font) in [(b"OTTO rest".as_slice(), true), (b"ttcf rest", true), (b"OFL text", false), (b"OT", false)] {
                std::fs::write(&file, start).unwrap();
                assert_eq!(has_font_header(&file), font, "{start:?}");
            }
            std::fs::remove_file(&file).unwrap();
            assert!(!has_font_header(&file));
            // Opening a pipe the usual way would wait for a writer.
            let pipe = dir.join("pipe");
            assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
            assert!(!has_font_header(&pipe));
            let _ = std::fs::remove_dir_all(&dir);
        }

        /// A font only GDI has loaded, from a file without an extension outside the font folders,
        /// is in the catalog's families after a scan with the font service.
        #[cfg(windows)]
        #[test]
        fn a_font_only_gdi_has_loaded_is_in_the_catalog() {
            let dir = std::env::temp_dir().join(format!("craft-font-catalog-gdi-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("29458");
            std::fs::write(&file, test_font("GdiCat")).unwrap();
            let font = craft_font_os_windows::PrivateFont::load(&file).unwrap();
            let catalog = crate::Catalog::new(crate::FontEnv::from_process()).with_font_service(true).with_registry(false);
            catalog.rescan();
            drop(font);
            let families = catalog.families();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(families.iter().any(|f| f == "GdiCat"), "GdiCat not in {} families", families.len());
        }

        /// The font services name the same files right after a scan as in it, with and without a font that only GDI has
        /// loaded. Loading and unloading that font is a change.
        #[cfg(windows)]
        #[test]
        fn a_scan_leaves_no_change_of_the_font_services() {
            let Some(root) = own_process("a_scan_leaves_no_change_of_the_font_services", 1) else { return };
            let file = root.join("29460");
            std::fs::write(&file, test_font("GdiSca")).unwrap();
            let catalog = crate::Catalog::new(crate::FontEnv::from_process()).with_font_service(true).with_registry(false);
            catalog.rescan();
            assert!(!catalog.font_services_changed(), "after the first scan");
            let font = craft_font_os_windows::PrivateFont::load(&file).unwrap();
            assert!(catalog.font_services_changed(), "the font is loaded");
            catalog.rescan();
            assert!(!catalog.font_services_changed(), "after a scan with the font");
            drop(font);
            assert!(catalog.font_services_changed(), "the font is unloaded");
        }

        /// A font loaded and unloaded by a program that tells the windows, without an entry in the registry, is in the
        /// catalog as long as it is loaded. The watch looks only when it hears something.
        #[cfg(windows)]
        #[test]
        fn a_watch_hears_a_font_loaded_without_a_registry_entry() {
            use std::sync::{Arc, mpsc};
            use std::time::Duration;
            let dir = std::env::temp_dir().join(format!("craft-font-catalog-gdi-watch-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let file = dir.join("29459");
            std::fs::write(&file, test_font("GdiWat")).unwrap();
            let catalog = Arc::new(crate::Catalog::new(crate::FontEnv::from_process()).with_font_service(true));
            catalog.rescan();
            let (tx, changes) = mpsc::channel();
            let _watch = catalog.watch(Duration::from_secs(60 * 60), move |_| {
                let _ = tx.send(());
            });
            let wait_until = |listed: bool| {
                while catalog.family("GdiWat").is_some() != listed {
                    changes.recv_timeout(Duration::from_secs(60)).unwrap();
                }
            };
            let font = craft_font_os_windows::PrivateFont::load(&file).unwrap();
            craft_font_os_windows::broadcast_font_change();
            wait_until(true);
            drop(font);
            craft_font_os_windows::broadcast_font_change();
            wait_until(false);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn store_files_leave_out_large_collections_and_deep_folders_and_follow_links() {
            let dir = std::env::temp_dir().join(format!("craft-font-catalog-store-files-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let family = dir.join("source/family");
            std::fs::create_dir_all(&family).unwrap();
            let deepest = (0..MAX_STORE_DEPTH).fold(dir.clone(), |d, i| d.join(i.to_string()));
            std::fs::create_dir_all(deepest.join("too-deep")).unwrap();
            let ttc = |faces: u32| [b"ttcf".as_slice(), &0x0001_0000u32.to_be_bytes(), &faces.to_be_bytes()].concat();
            std::fs::write(family.join("Face.ttf"), b"\0\x01\0\0 a font").unwrap();
            std::fs::write(family.join("Small.ttc"), ttc(4)).unwrap();
            std::fs::write(family.join("Limit.ttc"), ttc(MAX_COLLECTION_FACES)).unwrap();
            std::fs::write(family.join("Huge.ttc"), ttc(100_000)).unwrap();
            std::fs::write(family.join("tiny"), b"x").unwrap();
            std::fs::write(deepest.join("Deepest.ttf"), b"font").unwrap();
            std::fs::write(deepest.join("too-deep/Deep.ttf"), b"font").unwrap();
            let mut expected =
                vec![family.join("Face.ttf"), family.join("Small.ttc"), family.join("Limit.ttc"), family.join("tiny"), deepest.join("Deepest.ttf")];
            #[cfg(unix)]
            {
                let other = dir.with_extension("elsewhere");
                let _ = std::fs::remove_dir_all(&other);
                std::fs::create_dir_all(&other).unwrap();
                std::fs::write(other.join("Linked.ttf"), b"font").unwrap();
                std::os::unix::fs::symlink(other.join("Linked.ttf"), family.join("Link.ttf")).unwrap();
                std::os::unix::fs::symlink(&other, dir.join("linked-folder")).unwrap();
                std::os::unix::fs::symlink(other.join("Missing.ttf"), family.join("Dangling.ttf")).unwrap();
                std::os::unix::fs::symlink(&dir, family.join("loop")).unwrap();
                expected.extend([family.join("Link.ttf"), dir.join("linked-folder/Linked.ttf")]);
            }
            let mut files = store_files(&dir);
            files.sort();
            expected.sort();
            assert_eq!(files, expected);
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::remove_dir_all(dir.with_extension("elsewhere"));
        }

        /// A store file with a font's extension is listed without being opened, whatever it holds. Of
        /// the other files, those that start with a font header are listed.
        #[test]
        fn store_fonts_opens_only_files_without_a_font_extension() {
            let dir = std::env::temp_dir().join(format!("craft-font-catalog-store-fonts-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let _remove = crate::tests::RemoveOnDrop(dir.clone());
            assert_eq!(store_fonts(&dir, &|| true), Vec::<PathBuf>::new(), "a store that is gone");
            let family = dir.join("source/family");
            std::fs::create_dir_all(family.join("Folder.ttf")).unwrap();
            std::fs::create_dir_all(dir.join(".staging")).unwrap();
            let huge = [b"ttcf".as_slice(), &0x0001_0000u32.to_be_bytes(), &100_000u32.to_be_bytes()].concat();
            let mut expected = Vec::new();
            for (file, bytes, listed) in [
                ("source/family/Face.TTF", b"\0\x01\0\0 a font".as_slice(), true),
                ("source/family/Huge.ttc", &huge, true),
                ("source/family/Empty.otf", b"", true),
                ("source/family/30112", b"OTTO a font", true),
                ("source/family/LICENSE", b"not a font", false),
                ("source/family/short", b"OT", false),
                (".staging/Face.ttf", b"\0\x01\0\0 a font", false),
            ] {
                std::fs::write(dir.join(file), bytes).unwrap();
                expected.extend(listed.then(|| dir.join(file)));
            }
            let before = STORE_FILES_OPENED.get();
            let mut files = store_fonts(&dir, &|| true);
            files.sort();
            expected.sort();
            assert_eq!(files, expected);
            assert_eq!(STORE_FILES_OPENED.get() - before, 3, "30112, LICENSE and short");

            // Told to stop before the second entry of a folder with two fonts.
            let pair = dir.join("pair");
            std::fs::create_dir_all(&pair).unwrap();
            for name in ["One.ttf", "Two.ttf"] {
                std::fs::write(pair.join(name), b"\0\x01\0\0 a font").unwrap();
            }
            let asked = std::cell::Cell::new(0);
            let once = || {
                asked.set(asked.get() + 1);
                asked.get() == 1
            };
            assert_eq!((store_fonts(&pair, &once).len(), asked.get()), (1, 2));
        }

        /// The font service gets no font of a removal backup or an unfinished install.
        #[test]
        fn store_files_leave_out_the_stores_working_folders() {
            let dir = std::env::temp_dir().join(format!("craft-font-catalog-working-folders-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let installed = dir.join("source/family/Face.ttf");
            for file in [&installed, &dir.join(".removing/1-0/Removed.ttf"), &dir.join(".staging/1-1/removal/Removed.ttf")] {
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, b"\0\x01\0\0 a font").unwrap();
            }
            assert_eq!(store_files(&dir), [installed]);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn store_fonts_join_their_family_once() {
            use write_fonts::FontBuilder;
            use write_fonts::tables::cmap::Cmap;
            use write_fonts::tables::name::{Name, NameRecord};
            use write_fonts::tables::os2::Os2;
            use write_fonts::types::{GlyphId, NameId};
            let font = |style: &str, weight: u16| {
                let records = [(1, "Craft Store Sans".to_string()), (2, style.to_string()), (6, format!("CraftStoreSans-{style}"))]
                    .map(|(id, text)| NameRecord::new(3, 1, 0x409, NameId::new(id), text.into()));
                let mut builder = FontBuilder::new();
                builder.add_table(&Name::new(records.into())).unwrap();
                builder.add_table(&Os2 { us_weight_class: weight, us_width_class: 5, ..Default::default() }).unwrap();
                builder.add_table(&Cmap::from_mappings([('a', GlyphId::new(1))]).unwrap()).unwrap();
                builder.build()
            };
            let dir = std::env::temp_dir().join(format!("craft-font-catalog-load-store-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let family = dir.join("source/store-sans");
            std::fs::create_dir_all(&family).unwrap();
            for (style, weight) in [("Regular", 400), ("Bold", 700), ("Light", 300)] {
                std::fs::write(family.join(format!("StoreSans-{style}.ttf")), font(style, weight)).unwrap();
            }
            let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
            load_store(&mut collection, &dir);
            let fonts = collection.family_by_name("Craft Store Sans").unwrap().fonts().len();
            assert_eq!(fonts, 3);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(not(all(feature = "system", not(target_arch = "wasm32"))))]
mod imp {
    use std::path::PathBuf;

    pub fn list_fonts(_refresh: bool, _go_on: &dyn Fn() -> bool) -> super::Listed {
        super::Listed::default()
    }

    pub fn loaded_files(_go_on: &dyn Fn() -> bool) -> Vec<PathBuf> {
        Vec::new()
    }

    pub fn generic_family_names(_generic: crate::Generic) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
/// The process's fontique collection of the system's fonts and the font store's, built on the
/// first call (which waits for the enumeration; later calls are cheap clones that share it).
/// Clones taken before a rescan keep the fonts as they were: compare [`generation`] to know when
/// to take a new one.
pub fn collection() -> fontique::Collection {
    imp::collection()
}

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
/// Counts the builds of [`collection`]: 0 before the first, and from then on one more after each
/// rescan that asked the font service again. On Windows a catalog's scan alone builds none, unless
/// DirectWrite gives no list of its fonts' files.
pub fn generation() -> u64 {
    imp::generation()
}

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
/// Enumerate the system's fonts again (a catalog's [`crate::Catalog::rescan`] does this).
pub fn refresh() {
    imp::refresh();
}

/// What the platform's font service lists ([`list_fonts`]), both lists sorted and without repeats.
#[derive(Default)]
pub(crate) struct Listed {
    /// Every font file it knows.
    pub(crate) files: Vec<std::path::PathBuf>,
    /// What [`loaded_files`] gave when the service was asked for `files`.
    pub(crate) loaded: Vec<std::path::PathBuf>,
}

/// The font files the platform's font service lists, enumerating again first with `refresh`. `go_on` is asked before
/// each font on Windows and each family on macOS. Once it says no the list ends early: don't use it then.
pub(crate) fn list_fonts(refresh: bool, go_on: &dyn Fn() -> bool) -> Listed {
    imp::list_fonts(refresh, go_on)
}

/// The files of the fonts the system has available now, from CoreText on macOS and GDI on Windows, the fonts a program
/// loaded for the session without installing them included. Unlike [`list_fonts`] it builds no collection. Empty on
/// other systems, where fontconfig finds every font in a folder, and without the `system` feature. `go_on` is asked
/// before each font on Windows. Once it says no the list is empty.
pub(crate) fn loaded_files(go_on: &dyn Fn() -> bool) -> Vec<std::path::PathBuf> {
    imp::loaded_files(go_on)
}

/// The families the platform's font service lists for `generic`, most preferred first; none
/// without the `system` feature.
pub(crate) fn generic_family_names(generic: crate::Generic) -> Vec<String> {
    imp::generic_family_names(generic)
}
