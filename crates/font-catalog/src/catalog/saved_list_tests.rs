//! Launches with a saved font list ([`Catalog::set_saved_list_dir`]). Each new catalog on the same folder is a launch.

use super::*;
use crate::tests::{RemoveOnDrop, collection, font, linux_env, rewrite_in_place, spec, system, system_catalog, temp, write};

/// Longer than a file must be left alone to be saved, in nanoseconds.
const HOUR: i128 = 3_600_000_000_000;

fn list_dir(root: &Path) -> PathBuf {
    root.join("home/app data/fonts")
}

fn list_file(root: &Path) -> PathBuf {
    list_dir(root).join(saved::LIST_FILE)
}

/// Has `catalog` keep its list, an hour after the test wrote its fonts, and scan.
fn launch<C: std::ops::Deref<Target = Catalog>>(catalog: C, root: &Path) -> C {
    saved::AHEAD.set(HOUR);
    catalog.set_saved_list_dir(Some(list_dir(root)));
    catalog.rescan();
    catalog
}

fn plain(root: &Path) -> Arc<Catalog> {
    Arc::new(Catalog::new(linux_env(root)).with_font_service(false))
}

/// The names of the font files under `root` read since the last call, sorted.
fn files_read(root: &Path) -> Vec<String> {
    let mut read = Vec::new();
    scan::FILES_READ.lock().unwrap().retain(|path| {
        let here = path.starts_with(root);
        if here {
            read.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
        !here
    });
    read.sort();
    read
}

#[test]
fn a_second_launch_has_the_same_fonts_without_reading_their_files() {
    let root = temp("list-second");
    let _remove = RemoveOnDrop(root.clone());
    let first = launch(system(&root), &root);
    assert!(files_read(&root).contains(&"HostSerif.ttc".to_owned()));
    let second = launch(system_catalog(&root), &root);
    assert_eq!(files_read(&root), ["Bitmap.ttf", "damaged.otf"], "only files that gave no faces are read again");

    // Everything of each face, its stamp and place included, and the names it answers to.
    assert_eq!(format!("{:?}", second.scanned()), format!("{:?}", first.scanned()));
    assert_eq!(second.families(), first.families());
    let face = second.resolve("テストゴシック", "W3").unwrap().0;
    assert_eq!(second.load(&face).unwrap().bytes, first.load(&face).unwrap().bytes);
}

#[test]
fn a_launch_reads_only_new_and_changed_files_and_drops_removed_ones() {
    let root = temp("list-changes");
    let _remove = RemoveOnDrop(root.clone());
    let fonts = root.join("home/.local/share/fonts");
    for (file, family) in [("Same.ttf", "Same"), ("Draft.ttf", "Draft"), ("Gone.ttf", "Gone")] {
        write(&fonts.join(file), font(&spec(family, "Regular", 400)));
    }
    launch(plain(&root), &root);
    files_read(&root);

    std::fs::remove_file(fonts.join("Gone.ttf")).unwrap();
    write(&fonts.join("New.ttf"), font(&spec("New", "Regular", 400)));
    // The same names and size.
    rewrite_in_place(&fonts.join("Draft.ttf"), &font(&spec("Draft", "Regular", 350)), Duration::from_secs(2));
    let catalog = launch(plain(&root), &root);
    assert_eq!(files_read(&root), ["Draft.ttf", "New.ttf"]);
    assert_eq!(&*catalog.families(), ["Draft", "New", "Same"]);
    assert_eq!(catalog.styles("Draft")[0].weight_class, Some(350));

    let catalog = launch(plain(&root), &root);
    assert!(files_read(&root).is_empty(), "the list was written again");
    assert_eq!(&*catalog.families(), ["Draft", "New", "Same"]);
}

/// An app can learn of its folders after its first scan started, which then saves a list without their fonts.
#[test]
fn a_folder_added_after_the_first_scan_is_not_read_again() {
    let root = temp("list-later-folder");
    let _remove = RemoveOnDrop(root.clone());
    write(&root.join("home/.local/share/fonts/Own.ttf"), font(&spec("Own", "Regular", 400)));
    write(&root.join("picked/Picked.ttf"), font(&spec("Picked", "Regular", 400)));
    let start = || {
        let catalog = launch(plain(&root), &root);
        catalog.set_app_dirs(vec![root.join("picked")]);
        catalog.rescan();
        catalog.families()
    };
    assert_eq!(&*start(), ["Own", "Picked"]);
    files_read(&root);
    assert_eq!(&*start(), ["Own", "Picked"]);
    assert!(files_read(&root).is_empty());
}

/// An app can name the folder after another thread started the first scan. That scan didn't note which files it read,
/// so the next one takes them from the list or reads them, and doesn't empty the list.
#[test]
fn a_folder_named_after_the_first_scan_keeps_and_makes_a_list() {
    let root = temp("list-late");
    let _remove = RemoveOnDrop(root.clone());
    write(&root.join("home/.local/share/fonts/Own.ttf"), font(&spec("Own", "Regular", 400)));
    let late = || {
        let catalog = plain(&root);
        assert_eq!(&*catalog.families(), ["Own"]);
        files_read(&root);
        assert_eq!(&*launch(catalog, &root).families(), ["Own"]);
        files_read(&root)
    };
    assert_eq!(late(), ["Own.ttf"]);
    let list = std::fs::read(list_file(&root)).unwrap();
    assert!(late().is_empty());
    assert_eq!(std::fs::read(list_file(&root)).unwrap(), list);
    launch(plain(&root), &root);
    assert!(files_read(&root).is_empty());
}

/// A program can put back the modification time of a file it rewrites; the file's change time still tells.
#[cfg(unix)]
#[test]
fn a_font_rewritten_with_its_old_size_and_time_is_read_at_the_next_launch() {
    let root = temp("list-same-time");
    let _remove = RemoveOnDrop(root.clone());
    let fonts = root.join("home/.local/share/fonts");
    let rewrite = |weight| rewrite_in_place(&fonts.join("Draft.ttf"), &font(&spec("Draft", "Regular", weight)), Duration::ZERO);
    write(&fonts.join("Draft.ttf"), font(&spec("Draft", "Regular", 400)));
    launch(plain(&root), &root);
    rewrite(350);
    let catalog = launch(plain(&root), &root);
    assert_eq!(catalog.styles("Draft")[0].weight_class, Some(350));

    // Also when it is rewritten while the app runs: a rescan keeps the faces it read, and they are not saved as the
    // faces of the file that is there now.
    rewrite(300);
    write(&fonts.join("New.ttf"), font(&spec("New", "Regular", 400)));
    catalog.rescan();
    files_read(&root);
    assert_eq!(launch(plain(&root), &root).styles("Draft")[0].weight_class, Some(300));
    assert_eq!(files_read(&root), ["Draft.ttf"]);
}

/// A file changed twice within a step of the file system's clock keeps its times, so one that has only just changed is
/// not saved.
#[test]
fn a_file_that_changed_just_before_the_scan_is_read_at_the_next_launch() {
    let root = temp("list-unsettled");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/Draft.ttf");
    write(&file, font(&spec("Draft", "Regular", 400)));
    saved::AHEAD.set(0);
    let catalog = plain(&root);
    catalog.set_saved_list_dir(Some(list_dir(&root)));
    catalog.rescan();
    files_read(&root);
    launch(plain(&root), &root);
    assert_eq!(files_read(&root), ["Draft.ttf"]);
    launch(plain(&root), &root);
    assert!(files_read(&root).is_empty());
}

#[test]
fn a_damaged_or_oversized_list_is_replaced_after_a_full_scan() {
    let root = temp("list-damaged");
    let _remove = RemoveOnDrop(root.clone());
    write(&root.join("home/.local/share/fonts/Own.ttf"), font(&spec("Own", "Regular", 400)));
    launch(plain(&root), &root);
    let list = std::fs::read(list_file(&root)).unwrap();
    let flipped = |at: usize| {
        let mut list = list.clone();
        list[at] ^= 1;
        list
    };
    let family = list.windows(3).position(|w| w == b"Own").unwrap();
    let damaged = [
        vec![],
        list[..7].to_vec(),
        list[..family].to_vec(),
        list[..list.len() - 1].to_vec(),
        [&list[..], b"more"].concat(),
        flipped(0),
        flipped(family),
        flipped(list.len() - 1),
    ];
    for damaged in damaged {
        std::fs::write(list_file(&root), &damaged).unwrap();
        files_read(&root);
        assert_eq!(&*launch(plain(&root), &root).families(), ["Own"]);
        assert_eq!(files_read(&root), ["Own.ttf"], "a list of {} bytes", damaged.len());
        assert_eq!(std::fs::read(list_file(&root)).unwrap(), list);
    }

    // Too large, by its size alone.
    std::fs::File::options().write(true).open(list_file(&root)).unwrap().set_len(1 << 30).unwrap();
    assert!(saved::read(&list_dir(&root)).is_none());
    assert_eq!(&*launch(plain(&root), &root).families(), ["Own"]);
    assert_eq!(std::fs::read(list_file(&root)).unwrap(), list);
}

/// An app that ends during a write leaves the unfinished file, which a later write removes, but not one still written,
/// nor one of another file the app keeps in the folder.
#[test]
fn an_abandoned_unfinished_list_is_removed() {
    let root = temp("list-abandoned");
    let _remove = RemoveOnDrop(root.clone());
    write(&root.join("home/.local/share/fonts/Own.ttf"), font(&spec("Own", "Regular", 400)));
    let copy = format!("{}.backup", saved::LIST_FILE);
    let names = [saved::LIST_FILE, saved::LIST_FILE, "settings.json", &copy];
    let [old, new, other, copy] = names.map(|file| list_dir(&root).join(craft_atomic::temp_name(file)));
    let days_ago = SystemTime::now() - Duration::from_secs(3 * 24 * 60 * 60);
    for (file, time) in [(&old, days_ago), (&new, SystemTime::now()), (&other, days_ago), (&copy, days_ago)] {
        write(file, b"half");
        std::fs::File::options().write(true).open(file).unwrap().set_modified(time).unwrap();
    }
    launch(plain(&root), &root);
    assert!(list_file(&root).is_file());
    assert_eq!((old.exists(), new.exists()), (false, true));
    assert_eq!((other.exists(), copy.exists()), (true, true));
}

/// The metadata of the opened resource fork has another size than the file's.
#[cfg(target_os = "macos")]
#[test]
fn a_suitcase_is_not_read_again_at_the_next_launch() {
    let root = temp("list-suitcase");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/Suitcase");
    write(&file, b"");
    std::fs::write(file.join("..namedfork/rsrc"), crate::suitcase::tests::fork_of(&[font(&spec("Case", "Regular", 400))])).unwrap();
    assert_eq!(&*launch(plain(&root), &root).families(), ["Case"]);
    assert_eq!(files_read(&root), ["Suitcase"]);
    assert_eq!(&*launch(plain(&root), &root).families(), ["Case"]);
    assert!(files_read(&root).is_empty());
}

/// A path can lead to another file for a moment, so the faces a scan reads may not be those of the file it found.
#[cfg(unix)]
#[test]
fn a_font_read_from_another_file_than_the_scan_found_is_not_saved() {
    let root = temp("list-swapped");
    let _remove = RemoveOnDrop(root.clone());
    let link = root.join("home/.local/share/fonts/Font.ttf");
    let (one, two) = (root.join("one"), root.join("two"));
    write(&one, font(&spec("One", "Regular", 400)));
    write(&two, font(&spec("Two", "Regular", 400)));
    // Of one size and modification time.
    let modified = std::fs::metadata(&one).unwrap().modified().unwrap();
    std::fs::File::options().write(true).open(&two).unwrap().set_modified(modified).unwrap();
    assert_eq!(FileStamp::now(&one), FileStamp::now(&two));
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&one, &link).unwrap();
    let lead_to = |file: PathBuf| {
        let link = link.clone();
        move || {
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&file, &link).unwrap();
        }
    };

    let swapped_launch = || {
        saved::AFTER_RECALL.set(Some(Box::new(lead_to(two.clone()))));
        let families = launch(plain(&root), &root).families();
        assert!(saved::AFTER_RECALL.take().is_none(), "the scan ran the swap");
        lead_to(one.clone())();
        families
    };
    assert_eq!(&*swapped_launch(), ["Two"]);
    files_read(&root);
    assert_eq!(&*launch(plain(&root), &root).families(), ["One"]);
    assert_eq!(files_read(&root), ["Font.ttf"]);
    launch(plain(&root), &root);
    assert!(files_read(&root).is_empty());

    // Also when the list has the file the scan found.
    assert_eq!(&*swapped_launch(), ["Two"]);
    let catalog = launch(plain(&root), &root);
    assert_eq!(&*catalog.families(), ["One"]);

    // Also when a scan read the other file while the app kept no list.
    catalog.set_saved_list_dir(None);
    std::fs::remove_file(&link).unwrap();
    catalog.rescan();
    std::os::unix::fs::symlink(&two, &link).unwrap();
    catalog.rescan();
    assert_eq!(&*catalog.families(), ["Two"]);
    write(&link.with_file_name("New.ttf"), font(&spec("New", "Regular", 400)));
    assert_eq!(&*launch(catalog, &root).families(), ["New", "Two"]);
    lead_to(one)();
    assert_eq!(&*launch(plain(&root), &root).families(), ["New", "One"]);
}

/// The folder can be one no list can be written to: the fonts are there all the same.
#[test]
fn a_list_that_cannot_be_written_leaves_the_catalog_as_without_one() {
    let root = temp("list-unwritable");
    let _remove = RemoveOnDrop(root.clone());
    write(&root.join("home/.local/share/fonts/Own.ttf"), font(&spec("Own", "Regular", 400)));
    write(&root.join("home/app data"), b"a file in the place of the folder");
    let catalog = launch(plain(&root), &root);
    assert_eq!(&*catalog.families(), ["Own"]);
    // Once it can be, the next scan writes it.
    std::fs::remove_file(root.join("home/app data")).unwrap();
    catalog.rescan();
    assert!(list_file(&root).is_file());
}

/// A file that was only partly readable can hold more faces than it gave.
#[test]
fn a_file_the_system_failed_to_read_whole_is_not_saved() {
    use std::io::SeekFrom;
    /// Where the system fails.
    #[derive(Clone, Copy)]
    enum Fails {
        Never,
        /// Reading from this place on.
        Read(u64),
        /// Going to this place or past it.
        Seek(u64),
        /// Telling the file's size.
        Size,
        /// Nowhere, but the file is cut to this size once it was measured.
        Cut(u64),
    }
    struct Failing(std::io::Cursor<Vec<u8>>, Fails);
    impl std::io::Read for Failing {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.1 {
                Fails::Read(from) if self.0.position() >= from => Err(std::io::Error::other("bad sector")),
                _ => self.0.read(buf),
            }
        }
    }
    impl std::io::Seek for Failing {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            match (self.1, to) {
                (Fails::Seek(from), SeekFrom::Start(at)) if at >= from => Err(std::io::Error::other("drive gone")),
                (Fails::Size, SeekFrom::End(_)) => Err(std::io::Error::other("drive gone")),
                (Fails::Cut(size), SeekFrom::End(_)) => {
                    let measured = self.0.seek(to);
                    self.0.get_mut().truncate(size as usize);
                    measured
                }
                _ => self.0.seek(to),
            }
        }
    }
    let root = temp("list-partly");
    let _remove = RemoveOnDrop(root.clone());
    let (one, two) = (font(&spec("One", "Regular", 400)), font(&spec("Two", "Regular", 400)));
    let half = (20 + one.len()) as u64;
    let both = collection(&[one.clone(), two]);
    // The faces read, each with whether its own font was only partly read, and whether the file was.
    let partly = |bytes: &[u8], fails| {
        let file = Failing(std::io::Cursor::new(bytes.to_vec()), fails);
        let (faces, failed) = scan::reader_faces(file, scan::MAX_FACES, MAX_SCAN_READ, Path::new("/Both.ttc"), Source::System);
        (faces.iter().map(|f| (f.info.family.clone(), f.partly_read.is_some())).collect::<Vec<_>>(), failed.is_some())
    };
    let one_face = |partly_read, failed| (vec![("One".to_owned(), partly_read)], failed);
    assert_eq!(partly(&both, Fails::Read(half)), one_face(false, true));
    assert_eq!(partly(&both, Fails::Seek(half)), one_face(false, true));
    assert_eq!(partly(&one, Fails::Size), one_face(true, true), "its size is not known");
    assert_eq!(partly(&both[..half as usize], Fails::Never), one_face(false, false), "a file cut short stays so");
    // A font whose list of tables gives its names more bytes than the file has.
    let mut past_end = one.clone();
    let name = 12 + one[12..].as_chunks::<16>().0.iter().position(|record| record.starts_with(b"name")).unwrap() * 16;
    let names_at = u32::from_be_bytes(one[name + 8..name + 12].try_into().unwrap());
    past_end[name + 12..name + 16].copy_from_slice(&(one.len() as u32).to_be_bytes());
    assert_eq!(partly(&past_end, Fails::Never), (vec![], false), "damaged, but read whole");
    assert_eq!(partly(&past_end, Fails::Cut(u64::from(names_at) + 1)), (vec![], true), "cut short while it was read");

    let file = root.join("home/.local/share/fonts/Both.ttc");
    write(&file, &both);
    let catalog = launch(plain(&root), &root);
    let mut state = lock(&catalog.scan);
    // As the scan spells it: the list goes by the text of a path, and Windows has two separators.
    let scanned = state.files.get_key_value(&file).unwrap().0.clone();
    let saved = |state: &mut ScanState| {
        state.list.unsaved = true;
        state.list.digest = None;
        let (_, list) = state.list_to_save().unwrap();
        SavedList::parse(&list).unwrap().take(&scanned).is_some()
    };
    assert!(saved(&mut state));
    state.files.values_mut().for_each(|cached| cached.unread = true);
    assert!(!saved(&mut state));
    drop(state);

    // Read whole, it is saved, also when that gives the faces it had.
    std::fs::remove_file(list_file(&root)).unwrap();
    let generation = catalog.generation();
    catalog.rescan();
    assert_eq!(catalog.generation(), generation);
    let list = saved::read(&list_dir(&root)).unwrap();
    assert!(SavedList::parse(&list).unwrap().take(&scanned).is_some());
}

/// The list says nothing about where a file is: a file saved while a link could be followed is refused in a confined
/// folder, and so is one whose folder a link replaces, before the launch or during its scan.
#[cfg(unix)]
#[test]
fn a_saved_font_outside_the_confined_folders_is_left_out() {
    let root = temp("list-confined");
    let _remove = RemoveOnDrop(root.clone());
    let (picked, elsewhere) = (root.join("picked"), root.join("elsewhere"));
    write(&picked.join("sub/Inside.ttf"), font(&spec("Inside Face", "Regular", 400)));
    let start = |confined: bool| {
        let catalog = plain(&root);
        catalog.set_app_dirs(vec![picked.clone()]);
        if confined {
            catalog.set_confined_dirs(vec![picked.clone()]);
        }
        launch(catalog, &root).families()
    };
    // The same file by the same path, now through a link.
    let swap = {
        let (picked, elsewhere) = (picked.clone(), elsewhere.clone());
        move || {
            std::fs::rename(picked.join("sub"), &elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, picked.join("sub")).unwrap();
        }
    };
    assert_eq!(&*start(true), ["Inside Face"]);
    files_read(&root);
    assert_eq!(&*start(true), ["Inside Face"]);
    assert!(files_read(&root).is_empty(), "a file in the confined folder comes from the list");

    crate::confined::AFTER_WALK.set(Some(Box::new(swap)));
    assert!(start(true).is_empty());
    assert!(crate::confined::AFTER_WALK.take().is_none(), "the scan ran the swap");

    assert_eq!(&*start(false), ["Inside Face"]);
    files_read(&root);
    assert_eq!(&*start(false), ["Inside Face"]);
    assert!(files_read(&root).is_empty(), "the list has the file the link leads to");
    assert!(start(true).is_empty());
}

/// The path of a file in a confined folder can lead to another file of that folder between the scan's look at it and the
/// open that checks where it is: the faces remembered of the first one are not those of the second.
#[cfg(unix)]
#[test]
fn a_confined_font_replaced_before_it_is_opened_is_read() {
    let root = temp("list-confined-replaced");
    let _remove = RemoveOnDrop(root.clone());
    let picked = root.join("picked");
    let (file, other) = (picked.join("Font.ttf"), root.join("other"));
    let start = || {
        let catalog = plain(&root);
        catalog.set_app_dirs(vec![picked.clone()]);
        catalog.set_confined_dirs(vec![picked.clone()]);
        launch(catalog, &root)
    };
    // Puts a font with this name in the place of the file, once the next scan has looked at the file.
    let replace_with = |family: &'static str, later: Duration| {
        write(&other, font(&spec(family, "Regular", 400)));
        let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::fs::File::options().write(true).open(&other).unwrap().set_modified(modified + later).unwrap();
        assert_eq!(std::fs::metadata(&other).unwrap().len(), std::fs::metadata(&file).unwrap().len());
        let (file, other) = (file.clone(), other.clone());
        saved::AFTER_LOOK.set(Some(Box::new(move || std::fs::rename(&other, &file).unwrap())));
    };
    write(&file, font(&spec("One", "Regular", 400)));
    assert_eq!(&*start().families(), ["One"]);

    // Of one size and modification time: its number and change time tell.
    replace_with("Two", Duration::ZERO);
    let catalog = start();
    assert!(saved::AFTER_LOOK.take().is_none(), "the scan ran the swap");
    assert_eq!(&*catalog.families(), ["Two"], "the faces of the list are not used");

    // Also for the faces that an earlier scan of the same launch read.
    replace_with("Six", Duration::from_secs(2));
    catalog.rescan();
    assert!(saved::AFTER_LOOK.take().is_none(), "the rescan ran the swap");
    assert_eq!(&*catalog.families(), ["Six"]);
    files_read(&root);
    catalog.rescan();
    assert!(files_read(&root).is_empty(), "the file is remembered as the one that was read");
}

/// A file in a font folder without a font's name is read only while a lister names it, also when the list has it.
#[test]
fn a_saved_file_that_is_no_longer_named_as_a_font_is_left_out() {
    let root = temp("list-unnamed");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/no-extension");
    write(&file, font(&spec("Listed", "Regular", 400)));
    let named = Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(move || vec![file.clone()]));
    assert_eq!(&*launch(Arc::new(named), &root).families(), ["Listed"]);
    assert!(launch(plain(&root), &root).families().is_empty());
}

#[cfg(unix)]
#[test]
fn only_the_user_can_read_the_list() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = temp("list-private");
    let _remove = RemoveOnDrop(root.clone());
    let fonts = root.join("home/.local/share/fonts");
    let others = |path: &Path| std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o077;
    write(&fonts.join("One.ttf"), font(&spec("One", "Regular", 400)));
    launch(plain(&root), &root);
    assert_eq!((others(&list_dir(&root)), others(&list_file(&root))), (0, 0));

    // A list others could read is made private, also when the fonts are the same, and still used.
    files_read(&root);
    std::fs::set_permissions(list_file(&root), std::fs::Permissions::from_mode(0o644)).unwrap();
    let catalog = launch(plain(&root), &root);
    assert_eq!(others(&list_file(&root)), 0);
    assert!(files_read(&root).is_empty());
    // One whose permissions change while the app runs is replaced by the next write.
    std::fs::set_permissions(list_file(&root), std::fs::Permissions::from_mode(0o644)).unwrap();
    write(&fonts.join("Two.ttf"), font(&spec("Two", "Regular", 400)));
    catalog.rescan();
    assert_eq!(others(&list_file(&root)), 0);

    // A link in its place is replaced and not read or written through, and what it leads to keeps its permissions, also
    // when that is a list.
    let shared = root.join("shared.bin");
    std::fs::rename(list_file(&root), &shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::os::unix::fs::symlink(&shared, list_file(&root)).unwrap();
    assert!(saved::read(&list_dir(&root)).is_none());
    assert_eq!(others(&shared), 0o044);
    std::fs::write(&shared, b"theirs").unwrap();
    launch(plain(&root), &root);
    assert_eq!(others(&shared), 0o044);
    assert!(std::fs::symlink_metadata(list_file(&root)).unwrap().is_file());
    assert_eq!(std::fs::read(&shared).unwrap(), b"theirs");
}

/// The folder and the list are the user's alone, and a list that has its folder's access list gets its own when it is
/// written again.
#[cfg(windows)]
#[test]
fn only_the_user_can_read_the_list_on_windows() {
    use craft_owner_only::{current_user_sid, foreign_access, sddl_of};
    let root = temp("list-private");
    let _remove = RemoveOnDrop(root.clone());
    let me = current_user_sid().unwrap();
    let dir = root.join("app").join("fonts");
    saved::write(&dir, b"first").unwrap();
    for path in [root.join("app"), dir.clone(), dir.join(saved::LIST_FILE)] {
        let sddl = sddl_of(&path).unwrap();
        assert_eq!(foreign_access(&sddl, &me), None, "{}: {sddl}", path.display());
    }

    let earlier = root.join("earlier");
    std::fs::create_dir(&earlier).unwrap();
    let list = earlier.join(saved::LIST_FILE);
    // Everyone may read what is created here.
    let icacls = std::process::Command::new("icacls").arg(&earlier).args(["/grant", "*S-1-1-0:(OI)(CI)R"]).output().unwrap();
    assert!(icacls.status.success(), "{}", String::from_utf8_lossy(&icacls.stderr));
    std::fs::write(&list, b"first").unwrap();
    assert!(foreign_access(&sddl_of(&list).unwrap(), &me).is_some());
    saved::write(&earlier, b"second").unwrap();
    assert_eq!(foreign_access(&sddl_of(&list).unwrap(), &me), None);
    assert_eq!(std::fs::read(&list).unwrap(), b"second");
}

/// In a folder whose access control list gives every new file and folder an entry, the folder of the list and the list get
/// none, and a list that has one loses it when it is read or written again.
#[cfg(target_os = "macos")]
#[test]
fn the_list_and_its_folder_get_no_access_control_list() {
    use craft_owner_only::has_access_list;
    let root = temp("list-access-list");
    let _remove = RemoveOnDrop(root.clone());
    std::fs::create_dir_all(&root).unwrap();
    let entry = "everyone allow read,file_inherit,directory_inherit";
    let chmod = std::process::Command::new("/bin/chmod").args(["+a", entry]).arg(&root).output().unwrap();
    assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
    let dir = root.join("app").join("fonts");
    saved::write(&dir, b"first").unwrap();
    for path in [root.join("app"), dir.clone(), dir.join(saved::LIST_FILE)] {
        assert!(!has_access_list(&path).unwrap(), "{}", path.display());
    }

    let list = root.join(saved::LIST_FILE);
    std::fs::write(&list, b"first").unwrap();
    assert!(has_access_list(&list).unwrap());
    assert_eq!(saved::read(&root).unwrap(), b"first");
    assert!(!has_access_list(&list).unwrap());
    std::fs::remove_file(&list).unwrap();
    std::fs::write(&list, b"first").unwrap();
    assert!(has_access_list(&list).unwrap());
    saved::write(&root, b"second").unwrap();
    assert!(!has_access_list(&list).unwrap());
    assert_eq!(std::fs::read(&list).unwrap(), b"second");
}

/// A file that others can read by its mode keeps its access control list, and so does one that took the place of the file
/// that was opened.
#[cfg(target_os = "macos")]
#[test]
fn only_the_private_file_that_was_opened_loses_its_access_control_list() {
    use craft_owner_only::has_access_list;
    use std::os::unix::fs::PermissionsExt as _;
    let root = temp("list-access-list-replaced");
    let _remove = RemoveOnDrop(root.clone());
    std::fs::create_dir_all(&root).unwrap();
    let chmod = std::process::Command::new("/bin/chmod").args(["+a", "everyone deny read,file_inherit"]).arg(&root).output().unwrap();
    assert!(chmod.status.success(), "{}", String::from_utf8_lossy(&chmod.stderr));
    let list = root.join(saved::LIST_FILE);
    let file = std::fs::File::create(&list).unwrap();
    for (mode, kept) in [(0o644, true), (0o600, false)] {
        file.set_permissions(std::fs::Permissions::from_mode(mode)).unwrap();
        saved::remove_access_list(&list, &file);
        assert_eq!(has_access_list(&list).unwrap(), kept, "{mode:o}");
    }
    std::fs::remove_file(&list).unwrap();
    std::fs::write(&list, b"theirs").unwrap();
    saved::remove_access_list(&list, &file);
    assert!(has_access_list(&list).unwrap());
}

/// Another user of the folder can change what is in the list's place once the write has looked at it.
#[cfg(unix)]
#[test]
fn a_write_gives_up_when_the_place_of_the_list_changes() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = temp("list-late-change");
    let _remove = RemoveOnDrop(root.clone());
    let fonts = root.join("home/.local/share/fonts");
    write(&fonts.join("One.ttf"), font(&spec("One", "Regular", 400)));
    let catalog = launch(plain(&root), &root);
    let (theirs, list) = (root.join("theirs"), list_file(&root));
    write(&theirs, b"theirs");
    let link = {
        let (theirs, list) = (theirs.clone(), list.clone());
        move || {
            std::fs::remove_file(&list).unwrap();
            std::os::unix::fs::symlink(&theirs, &list).unwrap();
        }
    };
    saved::BEFORE_WRITE.set(Some(Box::new(link)));
    write(&fonts.join("Two.ttf"), font(&spec("Two", "Regular", 400)));
    catalog.rescan();
    assert!(saved::BEFORE_WRITE.take().is_none(), "the write ran the swap");
    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");

    // The next scan removes the link and writes the list.
    catalog.rescan();
    assert!(std::fs::symlink_metadata(&list).unwrap().is_file());
    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");

    // A file that others can read would give the list its permissions.
    let before = std::fs::read(&list).unwrap();
    let open_up = {
        let list = list.clone();
        move || std::fs::set_permissions(&list, std::fs::Permissions::from_mode(0o644)).unwrap()
    };
    saved::BEFORE_WRITE.set(Some(Box::new(open_up)));
    write(&fonts.join("Three.ttf"), font(&spec("Three", "Regular", 400)));
    catalog.rescan();
    assert!(saved::BEFORE_WRITE.take().is_none(), "the write ran the change");
    assert_eq!(std::fs::read(&list).unwrap(), before);
    catalog.rescan();
    assert_eq!(std::fs::metadata(&list).unwrap().permissions().mode() & 0o077, 0);
    files_read(&root);
    assert_eq!(&*launch(plain(&root), &root).families(), ["One", "Three", "Two"]);
    assert!(files_read(&root).is_empty());
}

/// Where letter case makes no difference, a list restored under another spelling of its name is the list.
#[test]
fn a_list_stored_with_other_letter_case_is_replaced() {
    let root = temp("list-case");
    let _remove = RemoveOnDrop(root.clone());
    let fonts = root.join("home/.local/share/fonts");
    write(&fonts.join("One.ttf"), font(&spec("One", "Regular", 400)));
    launch(plain(&root), &root);
    let list = list_file(&root);
    std::fs::rename(&list, list.with_file_name("Craft-Font-List.bin")).unwrap();
    write(&fonts.join("Two.ttf"), font(&spec("Two", "Regular", 400)));
    launch(plain(&root), &root);
    files_read(&root);
    assert_eq!(&*launch(plain(&root), &root).families(), ["One", "Two"]);
    assert!(files_read(&root).is_empty(), "the list has the new font");
}

/// Two copies of an app that start together write one list each in turn, whole.
#[test]
fn launches_at_the_same_time_leave_a_whole_list() {
    let root = temp("list-together");
    let _remove = RemoveOnDrop(root.clone());
    for i in 0..20 {
        write(&root.join(format!("home/.local/share/fonts/Own{i}.ttf")), font(&spec("Own", "Regular", 400)));
    }
    let start = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                start.wait();
                launch(plain(&root), &root);
            });
        }
    });
    files_read(&root);
    launch(plain(&root), &root);
    assert!(files_read(&root).is_empty());
}
