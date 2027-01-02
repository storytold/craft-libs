use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use craft_font_catalog::{Catalog, FontEnv, Os};
use write_fonts::FontBuilder;
use write_fonts::tables::cmap::Cmap;
use write_fonts::tables::head::Head;
use write_fonts::tables::hhea::Hhea;
use write_fonts::tables::hmtx::{Hmtx, LongMetric};
use write_fonts::tables::maxp::Maxp;
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::os2::Os2;
use write_fonts::tables::post::Post;
use write_fonts::types::{GlyphId, NameId, Tag};

use super::super::os_fonts::stand_in;
use super::*;
use crate::{Caller, OsFontFolder, OsFontLayout};

mod unfinished;
#[cfg(windows)]
mod windows;

const APP: &str = "drawing-app";
const SOURCE: &str = "own:drawing-app";

/// A font that passes `preflight_font`, whose three blank glyphs are `width` wide: another width
/// is another build of the same face.
fn font(family: &str, style: &str, width: u16) -> Vec<u8> {
    let postscript = format!("{}-{style}", family.replace(' ', ""));
    font_named(&[(1, family), (2, style), (4, &format!("{family} {style}")), (6, &postscript)], width)
}

fn name_table(names: &[(u16, &str)]) -> Name {
    Name::new(names.iter().map(|&(id, text)| NameRecord::new(3, 1, 0x409, NameId::new(id), text.to_string().into())).collect())
}

fn font_named(names: &[(u16, &str)], width: u16) -> Vec<u8> {
    let mut builder = FontBuilder::new();
    builder.add_table(&name_table(names)).unwrap();
    builder.add_table(&Cmap::from_mappings([('A', GlyphId::new(1))]).unwrap()).unwrap();
    builder.add_table(&Head { units_per_em: 1000, ..Head::default() }).unwrap();
    builder.add_table(&Hhea { number_of_h_metrics: 3, ..Hhea::default() }).unwrap();
    builder.add_table(&Hmtx::new(vec![LongMetric::new(width, 0); 3], Vec::new())).unwrap();
    let maxp = Maxp {
        num_glyphs: 3,
        max_points: Some(0),
        max_contours: Some(0),
        max_composite_points: Some(0),
        max_composite_contours: Some(0),
        max_zones: Some(1),
        max_twilight_points: Some(0),
        max_storage: Some(0),
        max_function_defs: Some(0),
        max_instruction_defs: Some(0),
        max_stack_elements: Some(0),
        max_size_of_instructions: Some(0),
        max_component_elements: Some(0),
        max_component_depth: Some(0),
    };
    builder.add_table(&maxp).unwrap();
    builder.add_table(&Os2 { ul_code_page_range_1: Some(1), ul_code_page_range_2: Some(0), ..Os2::default() }).unwrap();
    builder.add_table(&Post::default()).unwrap();
    builder.add_raw(Tag::new(b"glyf"), Vec::new());
    builder.add_raw(Tag::new(b"loca"), vec![0; 8]);
    builder.build()
}

/// `sfnt` in a WOFF 1.0 wrapper with no table compressed.
fn woff(sfnt: &[u8]) -> Vec<u8> {
    let u32_at = |at: usize| u32::from_be_bytes(sfnt[at..at + 4].try_into().unwrap());
    let tables = usize::from(u16::from_be_bytes([sfnt[4], sfnt[5]]));
    // The tables keep their order, after a longer header and directory.
    let data = &sfnt[12 + 16 * tables..];
    let mut directory = Vec::new();
    for record in (0..tables).map(|i| 12 + 16 * i) {
        let (checksum, offset, length) = (u32_at(record + 4), u32_at(record + 8), u32_at(record + 12));
        directory.extend_from_slice(&sfnt[record..record + 4]);
        for field in [offset + 32 + 4 * tables as u32, length, length, checksum] {
            directory.extend_from_slice(&field.to_be_bytes());
        }
    }
    let mut out = b"wOFF".to_vec();
    out.extend_from_slice(&sfnt[..4]);
    out.extend_from_slice(&((44 + directory.len() + data.len()) as u32).to_be_bytes());
    out.extend_from_slice(&(tables as u16).to_be_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&(sfnt.len() as u32).to_be_bytes());
    out.extend_from_slice(&[0; 24]);
    out.extend(directory);
    out.extend(data);
    out
}

/// A store in a folder of its own, deleted when dropped.
struct Fixture {
    root: PathBuf,
    store: FontStore,
    catalog: Arc<Catalog>,
}

impl Fixture {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!("craft-font-store-own-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("store");
        std::fs::create_dir_all(&dir).unwrap();
        let env = FontEnv { os: Os::Unix, root: root.join("system"), font_store: Some(dir.clone()), ..Default::default() };
        let catalog = Arc::new(Catalog::new(env).with_font_service(false));
        catalog.rescan();
        let store = FontStore::new(dir, Caller::User).with_catalog(catalog.clone()).with_os_fonts(Self::os_fonts(&root));
        Self { root, store, catalog }
    }

    fn os_fonts(root: &Path) -> OsFontFolder {
        OsFontFolder::at(root.join("os-fonts"), OsFontLayout::Folders)
    }

    /// A store whose copies are registered and loaded as on Windows, in [`stand_in`].
    fn like_windows() -> Self {
        let mut f = Self::new();
        f.store = FontStore::new(f.store.dir.clone(), Caller::User)
            .with_catalog(f.catalog.clone())
            .with_os_fonts(OsFontFolder::like_windows(f.root.join("os-fonts")));
        f
    }

    /// An agent's store on the same folders.
    fn agent(&self) -> FontStore {
        FontStore::new(self.store.dir.clone(), Caller::Agent).with_os_fonts(Self::os_fonts(&self.root))
    }

    fn install(&self, files: &[&[u8]]) -> InstalledFamily {
        self.store.install_own_family(APP, files).unwrap()
    }

    fn folder(&self, family: &InstalledFamily) -> PathBuf {
        self.store.dir.join(&family.dir)
    }

    /// The manifest lists `family` whole, and its folder holds its files and `others`.
    fn assert_holds(&self, family: &InstalledFamily, others: &[&str]) {
        assert_eq!(self.store.installed_family(&family.source, &family.family).as_ref(), Some(family));
        assert_eq!(self.store.verify(), []);
        let mut want: Vec<String> = names(family).into_iter().chain(others.iter().map(|n| n.to_string())).collect();
        want.sort();
        assert_eq!(entries(&self.folder(family)), want);
        for staged in [super::super::STAGING, super::super::REMOVING] {
            assert!(entries(&self.store.dir.join(staged)).is_empty(), "{staged}");
        }
    }

    /// The file the catalog lists for the face `postscript`, the only version of it.
    fn listed(&self, postscript: &str) -> Option<PathBuf> {
        let face = self.catalog.by_postscript_name(postscript)?;
        assert_eq!(self.catalog.versions(&face).len(), 1, "{postscript} is listed once");
        face.path
    }

    /// Records a family of `source` with one file, as an index install does.
    fn add_indexed(&self, source: &str, family: &str) -> (PathBuf, Vec<u8>) {
        let bytes = font(family, "Regular", 500);
        let folder = self.store.dir.join("indexed");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("Indexed.ttf"), &bytes).unwrap();
        let mut manifest = self.store.read_manifest();
        manifest.families.push(InstalledFamily {
            family: family.into(),
            source: source.into(),
            dir: "indexed".into(),
            files: vec![InstalledFile {
                name: "Indexed.ttf".into(),
                path: "indexed/Indexed.ttf".into(),
                size: bytes.len() as u64,
                sha256: sha256_hex(&bytes),
                commit: String::new(),
                postscript: Vec::new(),
            }],
            ..InstalledFamily::empty()
        });
        self.store.write_manifest(&manifest).unwrap();
        (folder.join("Indexed.ttf"), bytes)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn names(family: &InstalledFamily) -> Vec<String> {
    family.files.iter().map(|f| f.name.clone()).collect()
}

fn entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// Stops the files that go out of a family's folder; a new one goes in.
fn in_use(_: &Path, to: &Path) -> std::io::Result<()> {
    let out = to.iter().any(|name| name == super::super::STAGING || name == super::super::REMOVING);
    if out { Err(std::io::ErrorKind::PermissionDenied.into()) } else { Ok(()) }
}

fn refusal(result: Result<InstalledFamily, OwnInstallError>) -> OwnFontError {
    match result {
        Err(OwnInstallError::Refused(e)) => e,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_family_is_installed_updated_and_removed_with_the_network_off() {
    let f = Fixture::new();
    let (regular, bold) = (font("My Sans", "Regular", 500), font("My Sans", "Bold", 600));
    let first = f.install(&[&regular, &bold]);
    assert_eq!((first.family.as_str(), first.source.as_str(), first.files.len()), ("My Sans", SOURCE, 2));
    assert!(!first.dir.contains('/'), "copies of a family in one folder level stay side by side on macOS");
    f.assert_holds(&first, &[]);
    assert_eq!(f.listed("MySans-Bold").unwrap(), f.folder(&first).join(&first.files[0].name));

    // The user's choice stays, the changed style is replaced and the other keeps its file.
    f.store.set_available_to_all_choice(SOURCE, "My Sans", false).unwrap();
    let second = f.install(&[&font("My Sans", "Bold", 700), &regular]);
    assert_eq!((second.dir.as_str(), second.available_to_all), (first.dir.as_str(), Some(false)));
    assert_ne!(second.files[0], first.files[0]);
    assert_eq!(second.files[1], first.files[1]);
    f.assert_holds(&second, &[]);
    assert_eq!(f.listed("MySans-Bold").unwrap(), f.folder(&second).join(&second.files[0].name));

    // A style the new build leaves out goes.
    let third = f.install(&[&regular]);
    f.assert_holds(&third, &[]);
    assert_eq!(f.listed("MySans-Bold"), None);

    f.store.remove_family(SOURCE, "my sans").unwrap();
    assert!(!f.folder(&third).exists());
    assert_eq!(f.listed("MySans-Regular"), None);
    assert!(matches!(f.store.remove_family(SOURCE, "My Sans"), Err(Error::NotInstalled(_))));
}

#[test]
fn installing_the_same_build_changes_nothing_unless_a_file_is_damaged() {
    let f = Fixture::new();
    let regular = font("My Sans", "Regular", 500);
    let first = f.install(&[&regular]);
    // The same manifest on one line: writing it again would lay it out.
    let manifest = f.store.dir.join(super::super::MANIFEST);
    let compact = serde_json::to_vec(&serde_json::from_slice::<serde_json::Value>(&std::fs::read(&manifest).unwrap()).unwrap()).unwrap();
    std::fs::write(&manifest, &compact).unwrap();
    assert_eq!(f.install(&[&regular]), first);
    assert_eq!(std::fs::read(&manifest).unwrap(), compact);

    std::fs::write(f.folder(&first).join(&first.files[0].name), b"damaged").unwrap();
    assert_eq!(f.install(&[&regular]), first);
    f.assert_holds(&first, &[]);
}

#[test]
fn files_that_are_not_one_family_of_whole_fonts_are_refused() {
    let f = Fixture::new();
    let regular = font("My Sans", "Regular", 500);
    let before = f.install(&[&regular]);
    let try_with = |files: &[&[u8]]| refusal(f.store.install_own_family(APP, files));

    let mut flipped = font("My Sans", "Regular", 600);
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0xff;
    for damaged in [&flipped[..], &regular[..regular.len() / 2], b"not a font", b""] {
        assert!(matches!(try_with(&[&regular, damaged]), OwnFontError::Font { file: 1, .. }), "{} bytes", damaged.len());
    }
    assert_eq!(try_with(&[&woff(&regular)]), OwnFontError::WebFont { file: 0 });
    assert_eq!(try_with(&[]), OwnFontError::NoFiles);
    assert_eq!(try_with(&vec![&regular[..]; MAX_OWN_FILES + 1]), OwnFontError::TooLarge);
    let third = vec![0; MAX_OWN_FAMILY_BYTES as usize / 3 + 1];
    assert_eq!(try_with(&[&third[..]; 3]), OwnFontError::TooLarge);
    let long = vec![0; MAX_FILE_BYTES as usize + 1];
    assert_eq!(try_with(&[&long]), OwnFontError::Font { file: 0, error: FontPreflightError::TooLarge });
    assert_eq!(try_with(&[&font_named(&[(1, "My Sans\n")], 500)]), OwnFontError::FamilyName { file: 0 });
    assert_eq!(try_with(&[&font_named(&[(2, "Regular")], 500)]), OwnFontError::FamilyName { file: 0 });
    assert_eq!(try_with(&[&font_named(&[(1, "My\u{202e}Sans")], 500)]), OwnFontError::FamilyName { file: 0 });
    let families = OwnFontError::Families { first: "My Sans".into(), other: "Other".into() };
    assert_eq!(try_with(&[&regular, &font("Other", "Bold", 500)]), families);
    assert_eq!(try_with(&[&regular, &font("My Sans", "Regular", 600)]), OwnFontError::SameFace { first: 0, second: 1 });
    // Without PostScript names, the style tells two faces apart.
    let unnamed = |style, width| font_named(&[(1, "My Sans"), (2, style)], width);
    assert_eq!(try_with(&[&unnamed("Bold", 500), &unnamed("Bold", 600)]), OwnFontError::SameFace { first: 0, second: 1 });
    f.assert_holds(&before, &[]);

    assert_eq!(f.install(&[&unnamed("Regular", 500), &unnamed("Bold", 500)]).files.len(), 2);
}

#[test]
fn an_app_name_that_is_no_folder_name_is_refused() {
    let f = Fixture::new();
    for app in ["", "Drawing", "a/b", "..", "a b", "own:a", &"a".repeat(33)] {
        assert!(matches!(refusal(f.store.install_own_family(app, &[&font("My Sans", "Regular", 500)])), OwnFontError::App(_)), "{app:?}");
    }
    assert!(f.store.installed().is_empty());
    assert_eq!(own_source(APP).unwrap(), SOURCE);
}

#[test]
fn a_family_name_of_another_source_is_refused_and_left_alone() {
    let f = Fixture::new();
    let (path, bytes) = f.add_indexed("google/fonts", "Taken Sans");
    let in_use = refusal(f.store.install_own_family(APP, &[&font("TAKEN sans", "Regular", 600)]));
    assert_eq!(in_use, OwnFontError::NameInUse { family: "Taken Sans".into(), installed_from: "google/fonts".into() });

    // Another app's family too, both ways, while this app's own keeps working beside them.
    let mine = f.install(&[&font("My Sans", "Regular", 500)]);
    let other = f.store.install_own_family("other-app", &[&font("Other Sans", "Regular", 500)]).unwrap();
    for (app, family) in [("other-app", "My Sans"), (APP, "Other Sans")] {
        assert!(matches!(refusal(f.store.install_own_family(app, &[&font(family, "Regular", 600)])), OwnFontError::NameInUse { .. }));
    }
    let mine = f.install(&[&font(&mine.family, "Regular", 700)]);
    f.assert_holds(&mine, &[]);
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    f.assert_holds(&other, &[]);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert!(f.store.installed_family("google/fonts", "Taken Sans").is_some());
}

#[test]
fn family_names_with_one_slug_have_folders_of_their_own() {
    let f = Fixture::new();
    let spaced = f.install(&[&font("My Sans", "Regular", 500)]);
    let hyphen = f.install(&[&font("My-Sans", "Bold", 500)]);
    assert_ne!(spaced.dir, hyphen.dir);
    f.assert_holds(&spaced, &[]);
    f.assert_holds(&hyphen, &[]);
    // The longest names still make a folder the manifest accepts.
    let long = f.store.install_own_family(&"a".repeat(MAX_APP), &[&font(&"Long ".repeat(12), "Regular", 500)]).unwrap();
    f.assert_holds(&long, &[]);
}

#[test]
fn a_crash_between_the_steps_leaves_a_whole_build_and_the_next_install_cleans_up() {
    let f = Fixture::new();
    let (old_bytes, new_bytes) = (font("My Sans", "Regular", 500), font("My Sans", "Regular", 600));
    let old = f.install(&[&old_bytes]);
    let manifest = std::fs::read(f.store.dir.join(super::super::MANIFEST)).unwrap();
    let new = f.install(&[&new_bytes]);
    let (old_name, new_name) = (old.files[0].name.as_str(), new.files[0].name.as_str());
    let folder = f.folder(&new);

    // Before the old file is out: the manifest lists the new build.
    std::fs::write(folder.join(old_name), &old_bytes).unwrap();
    f.assert_holds(&new, &[old_name]);
    assert_eq!(f.install(&[&new_bytes]), new);
    f.assert_holds(&new, &[]);

    // Before the manifest is written: it lists the old build, with the new file beside it.
    std::fs::write(folder.join(old_name), &old_bytes).unwrap();
    std::fs::write(f.store.dir.join(super::super::MANIFEST), manifest).unwrap();
    f.assert_holds(&old, &[new_name]);
    let third = f.install(&[&font("My Sans", "Regular", 700)]);
    f.assert_holds(&third, &[]);

    // A removal takes such a file with it, whole or style by style.
    std::fs::write(folder.join(old_name), &old_bytes).unwrap();
    f.store.remove_files(SOURCE, "My Sans", &names(&third)).unwrap();
    assert!(!folder.exists());
    f.install(&[&new_bytes]);
    std::fs::write(folder.join(old_name), &old_bytes).unwrap();
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert!(!folder.exists());
}

#[test]
fn files_the_app_did_not_install_stay() {
    let f = Fixture::new();
    let old = f.install(&[&font("My Sans", "Regular", 500)]);
    let folder = f.folder(&old);
    // A font of the user's, and one named like an install whose bytes are others.
    let lookalike = "MySans-Regular-0123456789abcdef.ttf";
    for name in ["Mine.ttf", lookalike] {
        std::fs::write(folder.join(name), font("Mine", "Regular", 500)).unwrap();
    }
    let new = f.install(&[&font("My Sans", "Regular", 600)]);
    f.assert_holds(&new, &["Mine.ttf", lookalike]);
    // An earlier build someone changed there isn't the store's to replace.
    let edited = &old.files[0].name;
    std::fs::write(folder.join(edited), b"edited").unwrap();
    let refused = refusal(f.store.install_own_family(APP, &[&font("My Sans", "Regular", 500)]));
    assert_eq!(refused, OwnFontError::InTheWay(folder.join(edited)));
    f.assert_holds(&new, &["Mine.ttf", lookalike, edited]);
    // A folder with a listed file's name isn't either.
    let listed = folder.join(&new.files[0].name);
    std::fs::remove_file(&listed).unwrap();
    std::fs::create_dir(&listed).unwrap();
    let newer = font("My Sans", "Regular", 600);
    assert_eq!(refusal(f.store.install_own_family(APP, &[&newer])), OwnFontError::InTheWay(listed.clone()));
    let newest = f.install(&[&font("My Sans", "Regular", 700)]);
    assert!(listed.is_dir());
    std::fs::remove_dir(&listed).unwrap();
    let listed = folder.join(&newest.files[0].name);
    std::fs::remove_file(&listed).unwrap();
    std::fs::create_dir(&listed).unwrap();

    f.store.remove_family(SOURCE, "My Sans").unwrap();
    let mut left = ["Mine.ttf", lookalike, edited.as_str(), newest.files[0].name.as_str()];
    left.sort_unstable();
    assert_eq!(entries(&folder), left);
}

#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_the_familys_folder_is_not_followed() {
    let f = Fixture::new();
    let (regular, bold) = (font("My Sans", "Regular", 500), font("My Sans", "Bold", 500));
    let family = f.install(&[&regular, &bold]);
    // The link leads to a folder with files of the names the manifest lists.
    let (folder, elsewhere) = (f.folder(&family), f.root.join("elsewhere"));
    std::fs::rename(&folder, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
    let outside = entries(&elsewhere);

    let newer = font("My Sans", "Regular", 600);
    for build in [vec![&newer[..]], vec![&regular[..], &bold[..]]] {
        assert_eq!(refusal(f.store.install_own_family(APP, &build)), OwnFontError::InTheWay(folder.clone()));
    }
    assert!(matches!(f.store.remove_files(SOURCE, "My Sans", &names(&family)[..1]), Err(Error::Io { .. })));
    assert_eq!(f.store.installed_family(SOURCE, "My Sans").as_ref(), Some(&family));
    assert_eq!(entries(&elsewhere), outside);

    // The removal takes the link, and the family can be installed again.
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert!(!is_link(&folder));
    assert_eq!(entries(&elsewhere), outside);
    let again = f.install(&[&newer]);
    f.assert_holds(&again, &[]);
    assert_eq!(entries(&elsewhere), outside);
}

/// Whatever takes the place of the link just before the removal moves it is someone else's.
#[cfg(unix)]
#[test]
fn what_takes_a_links_place_during_a_removal_is_never_deleted() {
    let f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 500)]);
    let (folder, elsewhere) = (f.folder(&family), f.root.join("elsewhere"));
    std::fs::rename(&folder, &elsewhere).unwrap();
    let aside = f.store.dir.join(super::super::REMOVING);
    let write = |a_folder: bool, text: &str| {
        let file = if a_folder { folder.join("Mine.ttf") } else { folder.clone() };
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    let read = |a_folder: bool, at: &Path| std::fs::read_to_string(if a_folder { at.join("Mine.ttf") } else { at.to_path_buf() }).unwrap();
    for (a_folder, taken_again) in [(true, false), (false, false), (true, true), (false, true)] {
        std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
        let swap = |from: &Path, _: &Path| {
            if from == folder {
                std::fs::remove_file(&folder).unwrap();
                write(a_folder, "first");
            } else if taken_again {
                write(a_folder, "second");
            }
            Ok(())
        };
        let Err(Error::Io { what, .. }) = f.store.remove_files_with(SOURCE, "My Sans", None, &swap) else { panic!("not refused") };
        assert_eq!(f.store.installed_family(SOURCE, "My Sans").as_ref(), Some(&family));
        if taken_again {
            // Neither replaces the other, and the error tells where the first is.
            assert_eq!(read(a_folder, &folder), "second");
            let kept = aside.join(&entries(&aside)[0]);
            assert_eq!(read(a_folder, &kept.join("removed")), "first");
            assert!(what.contains(kept.to_str().unwrap()), "{what}");
            std::fs::remove_dir_all(&aside).unwrap();
        } else {
            assert_eq!(read(a_folder, &folder), "first");
            assert!(!aside.exists());
        }
        let _ = std::fs::remove_file(&folder).or_else(|_| std::fs::remove_dir_all(&folder));
    }
}

/// Just before a removal moves the link, a folder takes its place and the folder of removals is renamed.
#[cfg(unix)]
#[test]
fn what_takes_a_links_place_goes_back_from_a_folder_of_removals_that_moved() {
    let f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 500)]);
    let (folder, elsewhere) = (f.folder(&family), f.root.join("elsewhere"));
    std::fs::rename(&folder, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
    let swap = |from: &Path, _: &Path| {
        if from == folder {
            std::fs::rename(f.store.dir.join(super::super::REMOVING), f.root.join("moved")).unwrap();
            std::fs::remove_file(&folder).unwrap();
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("Mine.ttf"), "mine").unwrap();
        }
        Ok(())
    };
    assert!(matches!(f.store.remove_files_with(SOURCE, "My Sans", None, &swap), Err(Error::Io { .. })));
    assert_eq!(f.store.installed_family(SOURCE, "My Sans").as_ref(), Some(&family));
    assert_eq!(std::fs::read_to_string(folder.join("Mine.ttf")).unwrap(), "mine");
}

/// The folder was checked, and a link to a folder with files of the same names is in its place when the files move.
#[cfg(unix)]
#[test]
fn a_link_that_takes_the_folders_place_meanwhile_is_not_followed() {
    let f = Fixture::new();
    let (regular, bold) = (font("My Sans", "Regular", 500), font("My Sans", "Bold", 500));
    let family = f.install(&[&regular, &bold]);
    let (folder, elsewhere, moved) = (f.folder(&family), f.root.join("elsewhere"), f.root.join("moved"));
    std::fs::create_dir(&elsewhere).unwrap();
    for name in names(&family) {
        std::fs::write(elsewhere.join(name), b"mine").unwrap();
    }
    let assert_untouched = || {
        assert_eq!(entries(&elsewhere), names(&family));
        assert!(names(&family).iter().all(|n| std::fs::read(elsewhere.join(n)).unwrap() == b"mine"));
    };
    let swap = |_: &Path, _: &Path| {
        if !is_link(&folder) {
            std::fs::rename(&folder, &moved).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
        }
        Ok(())
    };

    // An install that repairs a file, and one that adds a build.
    std::fs::write(folder.join(&family.files[0].name), b"damaged").unwrap();
    let newer = font("My Sans", "Regular", 600);
    for build in [vec![&regular[..], &bold[..]], vec![&newer[..]]] {
        assert_eq!(refusal(f.store.install_own_with(APP, &build, &swap)), OwnFontError::InTheWay(folder.clone()));
        assert_untouched();
        assert_eq!(f.store.installed_family(SOURCE, "My Sans").as_ref(), Some(&family));
        std::fs::remove_file(&folder).unwrap();
        std::fs::rename(&moved, &folder).unwrap();
        assert_eq!(entries(&folder), names(&family), "the folder has the files it had");
    }

    // A removal takes the store's own files.
    f.store.remove_files_with(SOURCE, "My Sans", None, &swap).unwrap();
    assert_untouched();
    assert!(is_link(&folder) && entries(&moved).is_empty());
}

/// A link to a folder with the same files takes the folder's place just before the installed files
/// are compared with the new ones.
#[cfg(unix)]
#[test]
fn an_install_compares_the_files_of_the_folder_it_holds() {
    for damaged in [true, false] {
        let mut f = Fixture::new();
        let regular = font("My Sans", "Regular", 500);
        let family = f.install(&[&regular]);
        let name = family.files[0].name.clone();
        let (folder, elsewhere, moved) = (f.folder(&family), f.root.join("elsewhere"), f.root.join("moved"));
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join(&name), &regular).unwrap();
        if damaged {
            std::fs::write(folder.join(&name), b"damaged").unwrap();
        }
        let before = std::fs::read(folder.join(&name)).unwrap();
        // The first check is before the given font is read, the second after the folder is held.
        let checks = AtomicUsize::new(0);
        f.store.own_file = Some(Box::new({
            let (folder, elsewhere, moved) = (folder.clone(), elsewhere.clone(), moved.clone());
            move || {
                if checks.fetch_add(1, Ordering::Relaxed) == 1 {
                    std::fs::rename(&folder, &moved).unwrap();
                    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
                }
            }
        }));
        let moves = AtomicUsize::new(0);
        let count = |_: &Path, _: &Path| {
            moves.fetch_add(1, Ordering::Relaxed);
            Ok(())
        };
        assert_eq!(refusal(f.store.install_own_with(APP, &[&regular], &count)), OwnFontError::InTheWay(folder), "damaged: {damaged}");
        // The damaged file is repaired, which a look at the linked folder's good file would not start.
        assert_eq!(moves.load(Ordering::Relaxed), usize::from(damaged), "damaged: {damaged}");
        assert_eq!(std::fs::read(moved.join(&name)).unwrap(), before);
        assert_eq!(entries(&elsewhere), std::slice::from_ref(&name));
        assert_eq!(std::fs::read(elsewhere.join(&name)).unwrap(), regular);
    }
}

/// Neither an install nor the sweep of old temporary folders follows a link to one.
#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_the_temporary_folders_is_not_followed() {
    let f = Fixture::new();
    let (staging, elsewhere) = (f.store.dir.join(super::super::STAGING), f.root.join("elsewhere"));
    let theirs = elsewhere.join("theirs");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("Mine.ttf"), b"mine").unwrap();
    let old = std::time::SystemTime::now() - 2 * super::super::STALE;
    std::fs::File::open(&theirs).unwrap().set_times(std::fs::FileTimes::new().set_modified(old)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &staging).unwrap();

    f.store.sweep_staging();
    assert_eq!(entries(&theirs), ["Mine.ttf"]);
    let regular = font("My Sans", "Regular", 500);
    assert!(matches!(f.store.install_own_family(APP, &[&regular]), Err(OwnInstallError::Store(Error::Io { .. }))));
    assert_eq!(entries(&elsewhere), ["theirs"]);
    assert!(f.store.installed().is_empty());

    std::fs::remove_file(&staging).unwrap();
    f.assert_holds(&f.install(&[&regular]), &[]);
}

/// A link takes the place of the temporary folders once one was made there.
#[cfg(unix)]
#[test]
fn a_temporary_folder_is_not_reached_through_a_link() {
    let f = Fixture::new();
    let stage = Stage::new(&f.store.dir).unwrap();
    let staged = stage.write("A.ttf", b"font").unwrap();
    let (staging, elsewhere, moved) = (f.store.dir.join(super::super::STAGING), f.root.join("elsewhere"), f.root.join("moved"));
    let same_name = elsewhere.join(stage.dir.file_name().unwrap());
    std::fs::create_dir_all(&same_name).unwrap();
    std::fs::write(same_name.join("A.ttf.part"), b"mine").unwrap();
    std::fs::rename(&staging, &moved).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &staging).unwrap();

    let family = f.store.dir.join("family");
    assert!(Commit::apply(Folder::hold(&family).unwrap(), &stage, &[staged], &go_on).is_err());
    assert!(stage.write("B.ttf", b"font").is_err());
    drop(stage);
    assert_eq!(entries(&same_name), ["A.ttf.part"]);
    assert!(!family.exists());
}

/// The temporary folder is renamed once an install has moved a file out to it, and the next file
/// can't be moved in.
#[cfg(unix)]
#[test]
fn an_install_that_fails_puts_files_back_from_a_temporary_folder_that_moved() {
    let f = Fixture::new();
    let (regular, bold) = (font("My Sans", "Regular", 500), font("My Sans", "Bold", 500));
    let family = f.install(&[&regular, &bold]);
    let (folder, staging) = (f.folder(&family), f.store.dir.join(super::super::STAGING));
    for name in names(&family) {
        std::fs::write(folder.join(name), b"damaged").unwrap();
    }
    let moves = AtomicUsize::new(0);
    let fail = |_: &Path, _: &Path| {
        if moves.fetch_add(1, Ordering::Relaxed) == 0 {
            return Ok(());
        }
        std::fs::rename(&staging, f.root.join("moved"))?;
        Err(std::io::ErrorKind::PermissionDenied.into())
    };
    let failed = f.store.install_own_with(APP, &[&regular, &bold], &fail);
    assert!(matches!(failed, Err(OwnInstallError::Store(Error::Io { .. }))));
    assert_eq!(entries(&folder), names(&family));
    assert!(names(&family).iter().all(|n| std::fs::read(folder.join(n)).unwrap() == b"damaged"));
}

/// A folder has the name of a font file, in the folder of an index's family.
#[test]
fn an_install_that_is_undone_puts_back_a_folder_it_replaced() {
    let f = Fixture::new();
    let family = f.store.dir.join("family");
    let replaced = family.join("A.ttf");
    std::fs::create_dir_all(&replaced).unwrap();
    std::fs::write(replaced.join("mine.txt"), b"mine").unwrap();
    std::fs::write(family.join("B.ttf"), b"old").unwrap();

    let stage = Stage::new(&f.store.dir).unwrap();
    let staged = ["A.ttf", "B.ttf"].map(|name| stage.write(name, b"new").unwrap());
    let commit = Commit::apply(Folder::ByPath(family.clone()), &stage, &staged, &go_on).unwrap();
    assert!(staged.iter().all(|file| std::fs::read(family.join(&file.name)).unwrap() == b"new"));
    assert!(matches!(commit.undo(Error::Cancelled), Error::Cancelled));
    drop(stage);
    assert_eq!(entries(&family), ["A.ttf", "B.ttf"]);
    assert_eq!(std::fs::read(replaced.join("mine.txt")).unwrap(), b"mine");
    assert_eq!(std::fs::read(family.join("B.ttf")).unwrap(), b"old");
}

/// Another program puts its own files where an install put new ones, and then the install fails. The
/// new files replaced a file, a folder and nothing.
#[test]
fn an_install_that_is_undone_leaves_the_files_of_another_program() {
    for held in [false, true] {
        let f = Fixture::new();
        let family = f.store.dir.join("family");
        std::fs::create_dir_all(family.join("B.ttf")).unwrap();
        std::fs::write(family.join("A.ttf"), b"old").unwrap();
        std::fs::write(family.join("B.ttf/theirs.txt"), b"old").unwrap();
        let stage = Stage::new(&f.store.dir).unwrap();
        let staged = ["A.ttf", "B.ttf", "C.ttf", "D.ttf"].map(|name| stage.write(name, b"new").unwrap());
        let folder = if held { Folder::hold(&family).unwrap() } else { Folder::ByPath(family.clone()) };
        let fail = |from: &Path, _: &Path| {
            if *from != staged[3].path {
                return Ok(());
            }
            for name in ["A.ttf", "B.ttf", "C.ttf"] {
                std::fs::remove_file(family.join(name)).unwrap();
                std::fs::write(family.join(name), b"mine").unwrap();
            }
            Err(std::io::ErrorKind::PermissionDenied.into())
        };
        let error = Commit::apply(folder, &stage, &staged, &fail).err().unwrap().to_string();
        drop(stage);

        assert_eq!(entries(&family), ["A.ttf", "B.ttf", "C.ttf"], "held: {held}");
        for name in ["A.ttf", "B.ttf", "C.ttf"] {
            assert_eq!(std::fs::read(family.join(name)).unwrap(), b"mine", "held: {held}, {name}");
        }
        // What the install replaced has no place to go back to.
        let removing = f.store.dir.join(super::super::REMOVING);
        let kept = removing.join(&entries(&removing)[0]);
        assert!(error.contains(kept.to_str().unwrap()), "{error}");
        assert_eq!(entries(&kept), ["A.ttf.old", "B.ttf.old"]);
        assert_eq!(std::fs::read(kept.join("A.ttf.old")).unwrap(), b"old");
        assert_eq!(std::fs::read(kept.join("B.ttf.old/theirs.txt")).unwrap(), b"old");
    }
}

/// Another program's copy of the new font takes its place, and a file is in the place of the folder of
/// removals. The replaced font stays in the temporary folder, also when a sweep finds that folder old, and when
/// there is no record to say that it is kept.
#[test]
fn an_install_that_is_undone_keeps_a_replaced_font_without_the_folder_of_removals() {
    for (has_record, name) in [(true, "A.ttf.old"), (false, "A.ttf.old.kept")] {
        let f = Fixture::new();
        let family = f.store.dir.join("family");
        std::fs::create_dir(&family).unwrap();
        std::fs::write(family.join("A.ttf"), b"old").unwrap();
        let removing = f.store.dir.join(super::super::REMOVING);
        std::fs::write(&removing, b"").unwrap();
        let stage = Stage::new(&f.store.dir).unwrap();
        let staged = [stage.write("A.ttf", b"new").unwrap()];
        let commit = Commit::apply(Folder::ByPath(family.clone()), &stage, &staged, &go_on).unwrap();
        let copy = f.root.join("copy");
        std::fs::write(&copy, b"new").unwrap();
        std::fs::rename(&copy, family.join("A.ttf")).unwrap();
        if !has_record {
            std::fs::remove_file(stage.dir.join(".install.json")).unwrap();
        }

        let error = commit.undo(Error::Cancelled).to_string();
        let kept = stage.dir.clone();
        drop(stage);
        assert_eq!(std::fs::read(family.join("A.ttf")).unwrap(), b"new");
        assert!(error.contains(&format!("kept for recovery in {}. Failed", kept.display())), "{error}");
        assert_eq!(std::fs::read(kept.join(name)).unwrap(), b"old");

        std::fs::remove_file(&removing).unwrap();
        std::fs::remove_file(family.join("A.ttf")).unwrap();
        drop(f.store.lock().unwrap());
        #[cfg(unix)]
        {
            let old = std::time::SystemTime::now() - 2 * super::super::STALE;
            std::fs::File::open(&kept).unwrap().set_times(std::fs::FileTimes::new().set_modified(old)).unwrap();
            f.store.sweep_staging();
        }
        assert_eq!(std::fs::read(kept.join(name)).unwrap(), b"old", "has_record: {has_record}");
        assert_eq!(entries(&family), [""; 0], "has_record: {has_record}");
    }
}

/// The same when nothing in the temporary folder can be changed: the error says that the font isn't safe there, and
/// the next call puts it back once its place is free.
#[cfg(unix)]
#[test]
fn an_install_that_is_undone_tells_when_a_replaced_font_cannot_be_kept() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let family = f.store.dir.join("family");
    std::fs::create_dir(&family).unwrap();
    std::fs::write(family.join("A.ttf"), b"old").unwrap();
    let stage = Stage::new(&f.store.dir).unwrap();
    let staged = [stage.write("A.ttf", b"new").unwrap()];
    let commit = Commit::apply(Folder::ByPath(family.clone()), &stage, &staged, &go_on).unwrap();
    std::fs::write(family.join("A.ttf"), b"mine").unwrap();
    let set_mode = |path: &Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(&stage.dir.join(".install.json"), 0o400);
    set_mode(&stage.dir, 0o500);
    if std::fs::write(stage.dir.join("probe"), b"").is_ok() {
        skip_as_root();
        return;
    }

    let error = commit.undo(Error::Cancelled).to_string();
    let kept = stage.dir.clone();
    drop(stage);
    set_mode(&kept, 0o700);
    assert!(error.contains(&format!("{} (move them soon", kept.display())), "{error}");
    assert_eq!(std::fs::read(kept.join("A.ttf.old")).unwrap(), b"old");
    std::fs::remove_file(family.join("A.ttf")).unwrap();
    drop(f.store.lock().unwrap());
    assert_eq!(std::fs::read(family.join("A.ttf")).unwrap(), b"old");
}

#[test]
fn an_old_file_in_use_is_cleaned_up_by_the_next_call() {
    let f = Fixture::new();
    let old = f.install(&[&font("My Sans", "Regular", 500)]);
    let new_bytes = font("My Sans", "Regular", 600);
    let new = f.store.install_own_with(APP, &[&new_bytes], &in_use).unwrap();
    f.assert_holds(&new, &[&old.files[0].name]);
    assert_eq!(f.install(&[&new_bytes]), new);
    f.assert_holds(&new, &[]);
    assert_eq!(f.listed("MySans-Regular").unwrap(), f.folder(&new).join(&new.files[0].name));
}

#[test]
fn a_removal_that_cant_move_every_file_keeps_the_family_whole() {
    let f = Fixture::new();
    let old_bytes = font("My Sans", "Regular", 500);
    let old = f.install(&[&old_bytes]);
    let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    let old_name = old.files[0].name.as_str();
    std::fs::write(f.folder(&family).join(old_name), old_bytes).unwrap();
    // The last listed file, or one an earlier build left.
    for name in [family.files[1].name.as_str(), old_name] {
        let held = f.folder(&family).join(name);
        let before = |from: &Path, to: &Path| if from == held { in_use(from, to) } else { Ok(()) };
        assert!(matches!(f.store.remove_files_with(SOURCE, "My Sans", None, &before), Err(Error::Io { .. })), "{name}");
        f.assert_holds(&family, &[old_name]);
        assert!(copies.iter().all(|p| p.is_file()));
    }
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert!(!f.folder(&family).exists() && !copies.iter().any(|p| p.exists()));
}

#[cfg(unix)]
#[test]
fn a_family_folder_that_cant_be_read_isnt_removed() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 500)]);
    let set_mode = |mode| std::fs::set_permissions(f.folder(&family), std::fs::Permissions::from_mode(mode)).unwrap();
    // A folder whose files can't be reached, then one whose files can't be listed.
    let file = f.folder(&family).join(&family.files[0].name);
    for mode in [0o444, 0o333] {
        set_mode(mode);
        if std::fs::read_dir(f.folder(&family)).is_ok() && std::fs::metadata(&file).is_ok() {
            set_mode(0o755);
            skip_as_root();
            return;
        }
        let removed = f.store.remove_family(SOURCE, "My Sans");
        set_mode(0o755);
        assert!(matches!(removed, Err(Error::Io { .. })), "{mode:o}");
        f.assert_holds(&family, &[]);
    }
}

#[test]
fn a_removal_that_cant_withdraw_a_copy_keeps_the_family() {
    let f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 500)]);
    f.add_indexed("google/fonts", "Taken Sans");
    let indexed = f.store.installed_family("google/fonts", "Taken Sans").unwrap();
    for of in [&family, &indexed] {
        let copy = f.store.make_available(&of.source, &of.family).unwrap().remove(0);
        // A folder where the copy goes while it is deleted.
        let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
        std::fs::create_dir_all(aside.join("in the way")).unwrap();
        assert!(matches!(f.store.remove_family(&of.source, &of.family), Err(Error::Io { .. })));
        assert_eq!(f.store.installed_family(&of.source, &of.family).as_ref(), Some(of));
        assert_eq!(f.store.verify(), []);
        assert!(copy.is_file());
        std::fs::remove_dir_all(aside).unwrap();
        f.store.remove_family(&of.source, &of.family).unwrap();
        assert!(!copy.exists());
    }
}

#[test]
fn a_removal_that_cant_withdraw_one_copy_keeps_the_others() {
    let f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 500), &font("My Sans", "Bold", 600)]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    assert_eq!(copies.len(), 2);
    for copy in &copies {
        // A folder where the copy goes while it is deleted.
        let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
        std::fs::create_dir_all(aside.join("in the way")).unwrap();
        assert!(matches!(f.store.remove_family(SOURCE, "My Sans"), Err(Error::Io { .. })));
        assert_eq!(f.store.installed_family(SOURCE, "My Sans").as_ref(), Some(&family));
        assert!(copies.iter().all(|c| c.is_file()));
        assert_eq!(f.store.available_files(SOURCE, "My Sans").len(), 2);
        std::fs::remove_dir_all(aside).unwrap();
    }
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert!(!copies.iter().any(|c| c.exists()));
}

#[cfg(unix)]
#[test]
fn a_removal_the_manifest_cant_record_puts_the_copies_back() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 500)]);
    f.add_indexed("google/fonts", "Taken Sans");
    let indexed = f.store.installed_family("google/fonts", "Taken Sans").unwrap();
    // The manifest is a link into a folder that can be made read-only: it reads, but a write fails.
    let (manifest, elsewhere) = (f.store.dir.join(super::super::MANIFEST), f.root.join("elsewhere"));
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::rename(&manifest, elsewhere.join("manifest.json")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("manifest.json"), &manifest).unwrap();
    let set_mode = |mode| std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(mode)).unwrap();
    for of in [&family, &indexed] {
        let copies = f.store.make_available(&of.source, &of.family).unwrap();
        set_mode(0o555);
        if std::fs::write(elsewhere.join("probe"), b"").is_ok() {
            set_mode(0o755);
            skip_as_root();
            return;
        }
        let removed = f.store.remove_family(&of.source, &of.family);
        set_mode(0o755);
        assert!(matches!(removed, Err(Error::Io { .. })));
        assert_eq!(f.store.installed_family(&of.source, &of.family).as_ref(), Some(of));
        assert_eq!(f.store.verify(), []);
        assert!(copies.iter().all(|p| p.is_file()));
        f.store.remove_family(&of.source, &of.family).unwrap();
        assert!(!copies.iter().any(|p| p.exists()));
    }
}

#[test]
fn a_manifest_that_cant_be_written_leaves_no_file_behind() {
    let f = Fixture::new();
    std::fs::create_dir(f.store.dir.join(super::super::MANIFEST)).unwrap();
    assert!(matches!(f.store.install_own_family(APP, &[&font("My Sans", "Regular", 500)]), Err(OwnInstallError::Store(Error::Io { .. }))));
    assert!(!entries(&f.store.dir).iter().any(|n| n.starts_with("own-")));
    assert!(entries(&f.store.dir.join(super::super::STAGING)).is_empty());
}

#[test]
fn a_replacement_goes_only_over_the_build_that_was_read() {
    let f = Fixture::new();
    let [old, newer, newest] = [500, 600, 700].map(|width| font("My Sans", "Regular", width));
    let first = f.install(&[&old]);
    f.store.set_available_to_all_choice(SOURCE, "My Sans", false).unwrap();
    let second = f.store.replace_own_family(&first, &[&newer], &Cancel::new()).unwrap();
    assert_eq!((names(&second) == names(&first), second.available_to_all), (false, Some(false)));
    f.assert_holds(&second, &[]);
    // The same call again finds its own build.
    assert_eq!(f.store.replace_own_family(&first, &[&newer], &Cancel::new()).unwrap(), second);

    // The build read first isn't the installed one anymore.
    let changed = refusal(f.store.replace_own_family(&first, &[&newest], &Cancel::new()));
    assert_eq!(changed, OwnFontError::Changed("My Sans".into()));
    f.assert_holds(&second, &[]);

    // Another family than the one read, and a family no app made.
    let other = refusal(f.store.replace_own_family(&second, &[&font("Other", "Regular", 500)], &Cancel::new()));
    assert_eq!(other, OwnFontError::Families { first: "My Sans".into(), other: "Other".into() });
    let indexed = InstalledFamily { source: "notofonts".into(), ..second.clone() };
    assert_eq!(refusal(f.store.replace_own_family(&indexed, &[&newest], &Cancel::new())), OwnFontError::App("notofonts".into()));
    f.assert_holds(&second, &[]);

    // Removed, and also when a family of another source has the name since.
    let gone = || refusal(f.store.replace_own_family(&second, &[&newest], &Cancel::new()));
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert_eq!(gone(), OwnFontError::Gone("My Sans".into()));
    assert!(f.store.installed().is_empty() && !f.folder(&second).exists());
    f.add_indexed("google/fonts", "My Sans");
    assert_eq!(gone(), OwnFontError::Gone("My Sans".into()));

    // With the whole store.
    std::fs::remove_dir_all(&f.store.dir).unwrap();
    assert_eq!(gone(), OwnFontError::Gone("My Sans".into()));
    assert!(!f.store.dir.exists(), "no store is made");
    assert!(matches!(f.store.make_available(SOURCE, "My Sans"), Err(Error::NotInstalled(_))));
    assert!(!f.store.dir.exists(), "sharing makes no store");
}

/// Another program removes the new build once the store is unlocked, before the call ends.
#[test]
fn a_build_removed_right_after_it_is_in_is_gone() {
    let [old, new] = [500, 600].map(|width| font("My Sans", "Regular", width));
    for (caller, shared) in [(Caller::User, false), (Caller::User, true), (Caller::Agent, false)] {
        let f = Fixture::new();
        let read = f.install(&[&old]);
        if shared {
            f.store.make_available(SOURCE, "My Sans").unwrap();
        }
        let [mut store, other] = [caller, Caller::User].map(|c| FontStore::new(f.store.dir.clone(), c).with_os_fonts(Fixture::os_fonts(&f.root)));
        store.own_unlocked = Some(Box::new(move || other.remove_family(SOURCE, "My Sans").unwrap()));
        let replaced = store.replace_own_family(&read, &[&new], &Cancel::new());
        assert_eq!(refusal(replaced), OwnFontError::Gone("My Sans".into()), "{caller:?}, shared: {shared}");
        assert!(f.store.installed().is_empty() && !f.folder(&read).exists());
        assert!(f.store.available_files(SOURCE, "My Sans").is_empty());
    }
}

/// The manifest is damaged once the store is unlocked, before the call ends.
#[test]
fn a_manifest_damaged_right_after_the_new_build_is_in_doesnt_make_it_gone() {
    let [old, new] = [500, 600].map(|width| font("My Sans", "Regular", width));
    for shared in [false, true] {
        let mut f = Fixture::new();
        let read = f.install(&[&old]);
        if shared {
            f.store.make_available(SOURCE, "My Sans").unwrap();
        }
        let manifest = f.store.dir.join(super::super::MANIFEST);
        let saved = manifest.with_extension("saved");
        f.store.own_unlocked = Some(Box::new({
            let (manifest, saved) = (manifest.clone(), saved.clone());
            move || {
                std::fs::rename(&manifest, &saved).unwrap();
                std::fs::write(&manifest, b"{").unwrap();
            }
        }));
        let replaced = f.store.replace_own_family(&read, &[&new], &Cancel::new());
        f.store.own_unlocked = None;
        if shared {
            // The new build is in, and its copies wait.
            assert!(matches!(replaced, Err(OwnInstallError::Copies(Error::Io { .. }))), "{replaced:?}");
            assert!(matches!(f.store.make_available(SOURCE, "My Sans"), Err(Error::Io { .. })));
        } else {
            assert_ne!(names(&replaced.unwrap()), names(&read));
        }
        assert_eq!(std::fs::read(&manifest).unwrap(), b"{", "shared: {shared}");

        // The same call finishes the update.
        std::fs::rename(&saved, &manifest).unwrap();
        let second = f.store.replace_own_family(&read, &[&new], &Cancel::new()).unwrap();
        f.assert_holds(&second, &[]);
        let copies: Vec<_> = f.store.available_files(SOURCE, "My Sans").iter().map(|p| std::fs::read(p).unwrap()).collect();
        assert_eq!(copies, vec![new.clone(); usize::from(shared)]);
    }
}

/// Another program withdraws the family's copies and holds the store's lock while the new build's
/// copies, which saw the family available to all apps, wait for it.
#[test]
fn copies_withdrawn_while_a_new_build_goes_in_stay_withdrawn() {
    use std::sync::Mutex;
    use std::sync::mpsc::channel;

    let [old, new] = [500, 600].map(|width| font("My Sans", "Regular", width));
    for replace in [false, true] {
        let f = Fixture::new();
        let read = f.install(&[&old]);
        let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);

        let [mut store, mut other] = [(); 2].map(|()| FontStore::new(f.store.dir.clone(), Caller::User).with_os_fonts(Fixture::os_fonts(&f.root)));
        let (begin, begun) = channel();
        let (locked, is_locked) = channel();
        let (contended, waiting) = channel();
        let (is_locked, waiting) = (Mutex::new(is_locked), Mutex::new(waiting));
        let fonts = f.root.join("system/usr/share/fonts");
        std::fs::create_dir_all(&fonts).unwrap();
        store = store.with_catalog(f.catalog.clone());
        store.lock_contended = Some(contended);
        store.own_unlocked = Some(Box::new(move || {
            begin.send(()).unwrap();
            is_locked.lock().unwrap().recv().unwrap();
        }));
        let saves = AtomicUsize::new(0);
        other.before_write = Some(Box::new(move |path| {
            // The ledger lists the family until its first save.
            if path.ends_with(super::super::os_fonts::LEDGER) && saves.fetch_add(1, Ordering::Relaxed) == 0 {
                locked.send(()).unwrap();
                // Ends with an error when the install returned without waiting for the lock.
                let _ = waiting.lock().unwrap().recv();
                // Only a scan after the wait lists it.
                std::fs::write(fonts.join("Late.ttf"), font("Late", "Regular", 500)).unwrap();
            }
        }));
        let (updated, withdrawn) = std::thread::scope(|scope| {
            let withdrawing = scope.spawn(move || {
                begun.recv().unwrap();
                other.withdraw(SOURCE, "My Sans")
            });
            let updated = if replace { store.replace_own_family(&read, &[&new], &Cancel::new()) } else { store.install_own_family(APP, &[&new]) };
            drop(store);
            (updated, withdrawing.join().unwrap())
        });
        assert!(withdrawn.unwrap().is_empty());
        f.assert_holds(&updated.unwrap(), &[]);
        assert!(f.store.available_files(SOURCE, "My Sans").is_empty() && !copy.exists(), "replace: {replace}");
        assert!(f.listed("Late-Regular").is_some(), "the fonts are scanned again after the withdrawal, replace: {replace}");
    }
}

/// The withdrawal deletes the copies, but can't save the ledger without them.
#[test]
fn a_withdrawal_whose_last_save_fails_stays_withdrawn() {
    let [old, new] = [500, 600].map(|width| font("My Sans", "Regular", width));
    let ledger_name = super::super::os_fonts::LEDGER;
    for (replace, copy_left) in [(false, false), (true, false), (false, true)] {
        let mut f = Fixture::new();
        let read = f.install(&[&old]);
        let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
        // A file the system has too: the ledger lists it, and there is no copy to delete.
        let system = f.root.join("System.ttf");
        std::fs::write(&system, &old).unwrap();
        let ledger = f.store.dir.join(ledger_name);
        let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
        let files = json["families"][0]["files"].as_array_mut().unwrap();
        let mut present = files[0].clone();
        present["mechanism"] = "present".into();
        present["store_file"] = "Present.ttf".into();
        present["path"] = system.to_str().unwrap().into();
        files.push(present);
        std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();

        // A folder takes the ledger's place right before its second save.
        let saves = AtomicUsize::new(0);
        f.store.before_write = Some(Box::new(move |path| {
            if path.ends_with(ledger_name) && saves.fetch_add(1, Ordering::Relaxed) == 1 {
                std::fs::rename(path, path.with_extension("saved")).unwrap();
                std::fs::create_dir(path).unwrap();
            }
        }));
        assert!(f.store.withdraw(SOURCE, "My Sans").unwrap().is_empty());
        f.store.before_write = None;
        std::fs::remove_dir(&ledger).unwrap();
        std::fs::rename(ledger.with_extension("saved"), &ledger).unwrap();
        assert!(!copy.exists() && f.store.is_available(SOURCE, "My Sans"), "the ledger still lists the copy");
        if copy_left {
            // A crash before the copy was deleted leaves the same ledger.
            std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
            let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
            std::fs::write(aside, &old).unwrap();
        }

        let updated = if replace {
            f.store.replace_own_family(&read, &[&new], &Cancel::new()).unwrap()
        } else {
            f.store.install_own_family(APP, &[&new]).unwrap()
        };
        f.assert_holds(&updated, &[]);
        let copies = f.store.available_files(SOURCE, "My Sans");
        assert_eq!(contents(&copies), vec![new.clone(); usize::from(copy_left)], "replace: {replace}, copy left: {copy_left}");
        assert_eq!(f.store.is_available(SOURCE, "My Sans"), copy_left, "replace: {replace}");

        // The user can still make them.
        let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
        assert_eq!(contents(&copies), std::slice::from_ref(&new));
        assert!(!std::fs::read_to_string(&ledger).unwrap().contains("withdrawing"));
    }
}

/// Makes "My Sans" available, then lists its only copy as a crash in a withdrawal does. Returns it.
fn withdrawal_stopped(f: &Fixture) -> PathBuf {
    f.install(&[&font("My Sans", "Regular", 500)]);
    let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
    let ledger = f.store.dir.join(super::super::os_fonts::LEDGER);
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    let file = &mut json["families"][0]["files"][0];
    file["state"] = "adding".into();
    file["withdrawing"] = true.into();
    std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();
    copy
}

/// A crash left the copy aside, and a folder or another program's file is where it would go back.
#[test]
fn a_withdrawal_goes_through_when_its_copy_has_no_place_to_go_back_to() {
    for folder in [true, false] {
        let f = Fixture::new();
        let copy = withdrawal_stopped(&f);
        let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
        std::fs::rename(&copy, &aside).unwrap();
        if folder {
            std::fs::create_dir(&copy).unwrap();
        } else {
            std::fs::write(&copy, b"another program's").unwrap();
        }

        f.install(&[&font("My Sans", "Regular", 600)]);
        assert!(!f.store.is_available(SOURCE, "My Sans"), "folder: {folder}");
        assert!(!aside.exists(), "folder: {folder}");
        if folder {
            assert!(copy.is_dir());
        } else {
            assert_eq!(std::fs::read(&copy).unwrap(), b"another program's");
        }
    }
}

/// A folder is where the copy would go back, and the copy can't be read, or can't be deleted.
#[cfg(unix)]
#[test]
fn a_copy_a_withdrawal_left_aside_stays_listed_until_it_is_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let set_mode = |path: &Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    for unreadable in [true, false] {
        let f = Fixture::new();
        let copy = withdrawal_stopped(&f);
        let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
        std::fs::rename(&copy, &aside).unwrap();
        std::fs::create_dir(&copy).unwrap();
        let (held, mode, usual) = if unreadable { (aside.as_path(), 0o000, 0o644) } else { (aside.parent().unwrap(), 0o555, 0o755) };
        set_mode(held, mode);
        if unreadable && std::fs::read(&aside).is_ok() {
            skip_as_root();
            return;
        }
        f.install(&[&font("My Sans", "Regular", 600)]);
        let listed = f.store.available_files(SOURCE, "My Sans");
        set_mode(held, usual);
        assert_eq!(listed, std::slice::from_ref(&copy), "unreadable: {unreadable}");
        assert!(aside.exists(), "unreadable: {unreadable}");

        f.install(&[&font("My Sans", "Regular", 700)]);
        assert!(!f.store.is_available(SOURCE, "My Sans"), "unreadable: {unreadable}");
        assert!(!aside.exists() && copy.is_dir(), "unreadable: {unreadable}");
    }
}

/// The user withdraws the family again while the copy a crash left aside can't be read, and a folder
/// is in its place. Another program may have changed it, so it goes only once it can be checked.
#[cfg(unix)]
#[test]
fn withdrawing_again_deletes_only_an_unchanged_copy_left_aside() {
    use std::os::unix::fs::PermissionsExt;
    for changed in [false, true] {
        let f = Fixture::new();
        let copy = withdrawal_stopped(&f);
        let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
        std::fs::rename(&copy, &aside).unwrap();
        std::fs::create_dir(&copy).unwrap();
        if changed {
            std::fs::write(&aside, b"another program's").unwrap();
        }
        let set_mode = |mode| std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(mode)).unwrap();
        set_mode(0o000);
        if std::fs::read(&aside).is_ok() {
            skip_as_root();
            return;
        }
        assert!(matches!(f.store.withdraw(SOURCE, "My Sans"), Err(Error::Io { .. })), "changed: {changed}");
        assert!(aside.exists() && f.store.is_available(SOURCE, "My Sans"), "changed: {changed}");

        set_mode(0o644);
        assert!(f.store.withdraw(SOURCE, "My Sans").unwrap().is_empty(), "changed: {changed}");
        assert!(!f.store.is_available(SOURCE, "My Sans"), "changed: {changed}");
        assert_eq!(std::fs::read(&aside).ok(), changed.then(|| b"another program's".to_vec()));
        assert!(copy.is_dir(), "changed: {changed}");
    }
}

/// A link to a file with the copy's bytes is where the copy would go back. The link and its file
/// stay, and the copy a crash left aside goes once it can be read.
#[cfg(unix)]
#[test]
fn a_copy_left_aside_goes_when_a_link_takes_its_place() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let copy = withdrawal_stopped(&f);
    let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
    std::fs::rename(&copy, &aside).unwrap();
    let elsewhere = f.root.join("Elsewhere.ttf");
    let bytes = std::fs::read(&aside).unwrap();
    std::fs::write(&elsewhere, &bytes).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &copy).unwrap();
    let set_mode = |mode| std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o000);
    if std::fs::read(&aside).is_ok() {
        skip_as_root();
        return;
    }
    f.install(&[&font("My Sans", "Regular", 600)]);
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(&copy));
    assert!(matches!(f.store.withdraw(SOURCE, "My Sans"), Err(Error::Io { .. })));
    assert!(aside.exists());
    // No copy is in place that another family with the same PostScript name would conflict with.
    f.install(&[&font("MySans", "Regular", 500)]);
    assert_eq!(f.store.make_available(SOURCE, "MySans").unwrap().len(), 1);
    f.store.withdraw(SOURCE, "MySans").unwrap();
    // The link leads to a system font now, which does conflict.
    let fonts = f.root.join("system/usr/share/fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    let elsewhere = fonts.join("System.ttf");
    std::fs::write(&elsewhere, &bytes).unwrap();
    std::fs::remove_file(&copy).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &copy).unwrap();
    let refused = f.store.make_available(SOURCE, "MySans");
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");

    set_mode(0o644);
    f.install(&[&font("My Sans", "Regular", 700)]);
    assert!(!f.store.is_available(SOURCE, "My Sans") && !aside.exists());
    assert!(copy.is_symlink());
    assert_eq!(std::fs::read(&elsewhere).unwrap(), bytes);
}

/// A crash left the copy aside, and another program put the same file in its place.
#[test]
fn a_copy_left_aside_goes_when_the_same_file_takes_its_place() {
    let f = Fixture::new();
    let copy = withdrawal_stopped(&f);
    let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
    std::fs::copy(&copy, &aside).unwrap();

    // A change to another family settles this one too.
    f.install(&[&font("Other Sans", "Regular", 500)]);
    f.store.make_available(SOURCE, "Other Sans").unwrap();
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(&copy));
    assert!(copy.is_file() && !aside.exists());
}

/// The same, while the copy left aside can't be read, or can't be deleted.
#[cfg(unix)]
#[test]
fn a_copy_left_aside_stays_listed_when_the_same_file_takes_its_place() {
    use std::os::unix::fs::PermissionsExt;
    let set_mode = |path: &Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    for unreadable in [true, false] {
        let f = Fixture::new();
        let copy = withdrawal_stopped(&f);
        let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
        std::fs::copy(&copy, &aside).unwrap();
        let (held, mode, usual) = if unreadable { (aside.as_path(), 0o000, 0o644) } else { (aside.parent().unwrap(), 0o555, 0o755) };
        set_mode(held, mode);
        if unreadable && std::fs::read(&aside).is_ok() {
            skip_as_root();
            return;
        }
        // Changes to another family settle this one too.
        f.install(&[&font("Other Sans", "Regular", 500)]);
        f.store.make_available(SOURCE, "Other Sans").unwrap();
        let withdrawn = f.store.withdraw(SOURCE, "My Sans");
        let left = aside.exists() && copy.is_file();
        set_mode(held, usual);
        assert!(matches!(withdrawn, Err(Error::Io { .. })), "unreadable: {unreadable}, {withdrawn:?}");
        assert!(left, "unreadable: {unreadable}");
        assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(&copy), "unreadable: {unreadable}");

        f.store.withdraw(SOURCE, "Other Sans").unwrap();
        assert!(!aside.exists() && copy.is_file(), "unreadable: {unreadable}");
        assert!(f.store.withdraw(SOURCE, "My Sans").unwrap().is_empty(), "unreadable: {unreadable}");
        assert!(!copy.exists(), "unreadable: {unreadable}");
    }
}

/// The same where the system lists fonts, which it doesn't do for this one: the file another program
/// put in the copy's place is still that program's after the copy left aside is deleted.
#[cfg(unix)]
#[test]
fn a_copy_left_aside_never_replaces_the_same_file_in_its_place() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let f = Fixture::like_windows();
    let copy = withdrawal_stopped(&f);
    let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
    std::fs::copy(&copy, &aside).unwrap();
    let inode = || std::fs::metadata(&copy).unwrap().ino();
    let before = inode();
    let folder = copy.parent().unwrap();
    let set_mode = |mode| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o555);
    if std::fs::write(folder.join("probe"), b"").is_ok() {
        set_mode(0o755);
        skip_as_root();
        return;
    }
    f.install(&[&font("Other Sans", "Regular", 500)]);
    // Another thread has no font values: the withdrawal unregistered the copy.
    std::thread::scope(|s| {
        let run = s.spawn(|| {
            // Changes to another family settle this one too.
            f.store.make_available(SOURCE, "Other Sans").unwrap();
            assert!(aside.exists());
            set_mode(0o755);
            f.store.withdraw(SOURCE, "Other Sans").unwrap();
        });
        run.join().unwrap();
    });
    assert!(!aside.exists());
    assert_eq!(inode(), before);
}

/// The same, but the other program's file goes before the copy left aside can be read: the copy goes
/// back and stays listed.
#[cfg(unix)]
#[test]
fn a_copy_left_aside_stays_listed_when_the_same_file_goes_again() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::like_windows();
    let copy = withdrawal_stopped(&f);
    let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
    std::fs::copy(&copy, &aside).unwrap();
    std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&aside).is_ok() {
        skip_as_root();
        return;
    }
    f.install(&[&font("Other Sans", "Regular", 500)]);
    // Another thread has no font values: the withdrawal unregistered the copy.
    std::thread::scope(|s| {
        let run = s.spawn(|| {
            // Changes to another family settle this one too.
            f.store.make_available(SOURCE, "Other Sans").unwrap();
            assert!(aside.exists());
            std::fs::remove_file(&copy).unwrap();
            f.store.withdraw(SOURCE, "Other Sans").unwrap();
        });
        run.join().unwrap();
    });
    assert!(copy.is_file() && !aside.exists());
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), [copy]);
}

/// The same where the system needs no registration, so the copy is already listed as active.
#[cfg(unix)]
#[test]
fn an_active_copy_left_aside_goes_back_when_the_same_file_goes_again() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let copy = withdrawal_stopped(&f);
    let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
    std::fs::copy(&copy, &aside).unwrap();
    let set_mode = |path: &Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(&aside, 0o000);
    if std::fs::read(&aside).is_ok() {
        skip_as_root();
        return;
    }
    f.install(&[&font("Other Sans", "Regular", 500)]);
    // Changes to another family settle this one too.
    f.store.make_available(SOURCE, "Other Sans").unwrap();
    assert!(aside.exists());
    assert_eq!(f.store.pending_files(SOURCE, "My Sans"), [""; 0], "the copy is active");
    std::fs::remove_file(&copy).unwrap();
    f.store.withdraw(SOURCE, "Other Sans").unwrap();
    assert!(copy.is_file() && !aside.exists());
    // It still can't be read, so it isn't known to be unchanged: it stays, listed.
    let withdrawn = f.store.withdraw(SOURCE, "My Sans");
    assert!(matches!(withdrawn, Err(Error::Io { .. })), "{withdrawn:?}");
    assert!(copy.is_file() && !aside.exists());
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(&copy));

    set_mode(&copy, 0o644);
    assert!(f.store.withdraw(SOURCE, "My Sans").unwrap().is_empty());
    assert!(!copy.exists() && !f.store.is_available(SOURCE, "My Sans"));
}

/// The ledger is about as large as one that is read may be. A withdrawal lists more in it before it
/// deletes the copies.
#[test]
fn a_ledger_never_grows_too_large_to_be_read() {
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 500)]);
    f.install(&[&font("Other Sans", "Regular", 500)]);
    let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
    f.store.make_available(SOURCE, "Other Sans").unwrap();
    let ledger = f.store.dir.join(super::super::os_fonts::LEDGER);
    let max = usize::try_from(super::super::os_fonts::MAX_LEDGER_BYTES).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    // Writes the ledger, `len` bytes long.
    let fill = |len: usize, to_vec: fn(&serde_json::Value) -> serde_json::Result<Vec<u8>>| {
        let mut json = json.clone();
        let size = to_vec(&json).unwrap().len();
        let name = &mut json["families"][1]["files"][0]["postscript"][0];
        *name = format!("{}{}", name.as_str().unwrap(), "x".repeat(len - size)).into();
        let full = to_vec(&json).unwrap();
        assert_eq!(full.len(), len);
        std::fs::write(&ledger, &full).unwrap();
        full
    };

    let full = fill(max, serde_json::to_vec);
    assert!(matches!(f.store.withdraw(SOURCE, "My Sans"), Err(Error::Ledger(_))));
    assert!(copy.is_file());
    assert!(std::fs::read(&ledger).unwrap() == full, "the ledger changed");

    // The store itself leaves room for a withdrawal.
    let full = fill(max - 64, serde_json::to_vec);
    assert!(matches!(f.store.make_available(SOURCE, "My Sans"), Err(Error::Ledger(_))));
    assert!(std::fs::read(&ledger).unwrap() == full, "the ledger changed");

    // So does the indent of one an earlier build filled.
    fill(max, serde_json::to_vec_pretty);
    assert!(f.store.withdraw(SOURCE, "My Sans").unwrap().is_empty());
    assert!(!copy.exists() && !f.store.is_available(SOURCE, "My Sans"));
}

/// A withdrawal unregistered the copy, then left it aside or deleted it, and another program
/// registered its own font at the copy's path.
#[test]
fn a_withdrawal_that_goes_through_keeps_another_programs_registration() {
    for copy_left in [true, false] {
        // Another thread has no font values from the case before.
        std::thread::scope(|s| {
            let run = s.spawn(|| {
                let f = Fixture::like_windows();
                let copy = withdrawal_stopped(&f);
                let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
                if copy_left {
                    std::fs::rename(&copy, &aside).unwrap();
                }
                std::fs::write(&copy, b"another program's").unwrap();
                // The copy's registration stands in for the other program's, with the same name and path.
                let others = registered(std::slice::from_ref(&copy));
                assert_eq!(stand_in::fonts(), others);

                f.install(&[&font("My Sans", "Regular", 600)]);
                assert!(!f.store.is_available(SOURCE, "My Sans") && !aside.exists(), "copy left: {copy_left}");
                assert_eq!(stand_in::fonts(), others, "copy left: {copy_left}");
            });
            run.join().unwrap();
        });
    }
}

/// The copy can't be read at one change and goes back at the next: the family's reference to a
/// system file is still listed.
#[cfg(unix)]
#[test]
fn a_withdrawal_that_waits_for_a_copy_keeps_the_references() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 500), &font("My Sans", "Bold", 500)]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    let [copy, second] = copies.as_slice() else { panic!("two copies: {copies:?}") };
    let system = f.root.join("System.ttf");
    std::fs::rename(second, &system).unwrap();
    let ledger = f.store.dir.join(super::super::os_fonts::LEDGER);
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    let files = json["families"][0]["files"].as_array_mut().unwrap();
    files[0]["state"] = "adding".into();
    files[1]["mechanism"] = "present".into();
    files[1]["path"] = system.to_str().unwrap().into();
    for file in files {
        file["withdrawing"] = true.into();
    }
    std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();

    let set_mode = |mode| std::fs::set_permissions(copy, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o000);
    if std::fs::read(copy).is_ok() {
        skip_as_root();
        return;
    }
    // Changes to another family settle this one too.
    f.install(&[&font("Other Sans", "Regular", 500)]);
    f.store.make_available(SOURCE, "Other Sans").unwrap();
    set_mode(0o644);
    f.store.withdraw(SOURCE, "Other Sans").unwrap();

    assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(copy));
    assert_eq!(f.store.pending_files(SOURCE, "My Sans"), [""; 0]);
    assert!(!std::fs::read_to_string(&ledger).unwrap().contains("withdrawing"));
}

#[cfg(unix)]
#[test]
fn a_copy_a_withdrawal_left_stays_listed_until_it_can_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let copy = withdrawal_stopped(&f);
    let set_mode = |mode| std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o000);
    if std::fs::read(&copy).is_ok() {
        skip_as_root();
        return;
    }
    f.install(&[&font("My Sans", "Regular", 600)]);
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(&copy));

    set_mode(0o644);
    let new = font("My Sans", "Regular", 700);
    f.install(&[&new]);
    assert_eq!(contents(&f.store.available_files(SOURCE, "My Sans")), [new]);
    assert!(!copy.exists());
}

/// A share that stopped after its copy was made: no withdrawal marked the copy.
#[cfg(unix)]
#[test]
fn a_copy_a_share_left_stays_listed_until_it_can_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 500)]);
    let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
    let ledger = f.store.dir.join(super::super::os_fonts::LEDGER);
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    json["families"][0]["files"][0]["state"] = "adding".into();
    std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();
    let set_mode = |mode| std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o000);
    if std::fs::read(&copy).is_ok() {
        skip_as_root();
        return;
    }

    // Changes to another family settle this one too.
    f.install(&[&font("Other Sans", "Regular", 500)]);
    f.store.make_available(SOURCE, "Other Sans").unwrap();
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(&copy));
    let withdrawn = f.store.withdraw(SOURCE, "My Sans");
    assert!(matches!(withdrawn, Err(Error::Io { .. })), "{withdrawn:?}");
    assert!(copy.is_file());
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(&copy));

    set_mode(0o644);
    assert!(f.store.withdraw(SOURCE, "My Sans").unwrap().is_empty());
    assert!(!copy.exists() && !f.store.is_available(SOURCE, "My Sans"));
}

/// Says that a test needs a user whom file modes limit.
#[cfg(unix)]
fn skip_as_root() {
    eprintln!("SKIPPED: file modes do not limit root");
}

/// Closes `folder`, so that nothing can tell whether a file is in it. `false`, and a line about it, for root,
/// whom modes don't limit.
#[cfg(unix)]
fn close_folder(folder: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o000)).unwrap();
    let closed = std::fs::read_dir(folder).is_err();
    if !closed {
        open_folder(folder);
        skip_as_root();
    }
    closed
}

#[cfg(unix)]
fn open_folder(folder: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// The folder of the copy can't be opened while the family is withdrawn: the copy is in its place,
/// or a withdrawal that stopped left it there or aside.
#[cfg(unix)]
#[test]
fn a_copy_in_a_folder_that_cant_be_opened_stays_listed() {
    for (stopped, moved) in [(false, false), (true, false), (true, true)] {
        let f = Fixture::new();
        let copy = if stopped {
            withdrawal_stopped(&f)
        } else {
            f.install(&[&font("My Sans", "Regular", 500)]);
            f.store.make_available(SOURCE, "My Sans").unwrap().remove(0)
        };
        let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
        if moved {
            std::fs::rename(&copy, &aside).unwrap();
        }
        f.install(&[&font("Other Sans", "Regular", 500)]);
        let folder = copy.parent().unwrap();
        if !close_folder(folder) {
            return;
        }
        // Changes to another family settle this one too.
        let other = f.store.make_available(SOURCE, "Other Sans");
        let withdrawn = f.store.withdraw(SOURCE, "My Sans");
        open_folder(folder);
        other.unwrap();
        assert!(matches!(withdrawn, Err(Error::Io { .. })), "stopped: {stopped}, moved: {moved}, {withdrawn:?}");
        assert_eq!(f.store.available_files(SOURCE, "My Sans"), std::slice::from_ref(&copy), "stopped: {stopped}, moved: {moved}");

        assert!(f.store.withdraw(SOURCE, "My Sans").unwrap().is_empty(), "stopped: {stopped}, moved: {moved}");
        assert!(!copy.exists() && !aside.exists(), "stopped: {stopped}, moved: {moved}");
        assert!(!f.store.is_available(SOURCE, "My Sans"), "stopped: {stopped}, moved: {moved}");
    }
}

/// The system file that stands in for a copy is in a folder that can't be opened for now.
#[cfg(unix)]
#[test]
fn a_reference_in_a_folder_that_cant_be_opened_stays_listed() {
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 500)]);
    let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
    let folder = f.root.join("elsewhere");
    std::fs::create_dir(&folder).unwrap();
    let system = folder.join("System.ttf");
    std::fs::rename(&copy, &system).unwrap();
    let ledger = f.store.dir.join(super::super::os_fonts::LEDGER);
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    let file = &mut json["families"][0]["files"][0];
    file["mechanism"] = "present".into();
    file["path"] = system.to_str().unwrap().into();
    std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();
    f.install(&[&font("Other Sans", "Regular", 500)]);
    if !close_folder(&folder) {
        return;
    }

    // Changes to another family settle this one too.
    let other = f.store.make_available(SOURCE, "Other Sans");
    open_folder(&folder);
    other.unwrap();
    assert!(f.store.is_available(SOURCE, "My Sans"));

    std::fs::remove_file(&system).unwrap();
    f.store.withdraw(SOURCE, "Other Sans").unwrap();
    assert!(!f.store.is_available(SOURCE, "My Sans"), "a file that is gone leaves the ledger");
}

/// A share that stopped before its copy was made isn't a withdrawal: the next update makes it.
#[test]
fn an_update_makes_the_copies_of_a_share_that_stopped() {
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 500)]);
    let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
    std::fs::remove_file(&copy).unwrap();
    let ledger = f.store.dir.join(super::super::os_fonts::LEDGER);
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    json["families"][0]["files"][0]["state"] = "adding".into();
    std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();

    let new = font("My Sans", "Regular", 600);
    f.install(&[&new]);
    assert_eq!(contents(&f.store.available_files(SOURCE, "My Sans")), [new]);
}

/// Another program's removal takes the family out of the manifest, can't withdraw its copy, and is
/// about to put the family back when the replacement looks at the manifest for the last time.
#[test]
fn a_removal_that_goes_back_doesnt_make_the_new_build_gone() {
    use std::sync::Mutex;
    use std::sync::mpsc::channel;

    let f = Fixture::new();
    let read = f.install(&[&font("My Sans", "Regular", 500)]);
    let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
    // A folder where the copy goes while it is deleted.
    let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
    std::fs::create_dir_all(aside.join("in the way")).unwrap();

    let mut store = f.agent();
    let mut other = FontStore::new(f.store.dir.clone(), Caller::User).with_os_fonts(Fixture::os_fonts(&f.root));
    let (begin, begun) = channel();
    let (unlisted, is_unlisted) = channel();
    let (contended, waiting) = channel();
    let (is_unlisted, waiting) = (Mutex::new(is_unlisted), Mutex::new(waiting));
    store.lock_contended = Some(contended);
    store.own_unlocked = Some(Box::new(move || {
        begin.send(()).unwrap();
        is_unlisted.lock().unwrap().recv().unwrap();
    }));
    let saves = AtomicUsize::new(0);
    other.before_write = Some(Box::new(move |path| {
        // The second time puts the family back.
        if path.ends_with(super::super::MANIFEST) && saves.fetch_add(1, Ordering::Relaxed) == 1 {
            unlisted.send(()).unwrap();
            // Ends with an error when the replacement returned without waiting for the lock.
            let _ = waiting.lock().unwrap().recv();
        }
    }));
    let (replaced, removed) = std::thread::scope(|scope| {
        let removing = scope.spawn(move || {
            begun.recv().unwrap();
            other.remove_family(SOURCE, "My Sans")
        });
        let replaced = store.replace_own_family(&read, &[&font("My Sans", "Regular", 600)], &Cancel::new());
        drop(store);
        (replaced, removing.join().unwrap())
    });
    assert!(matches!(removed, Err(Error::Io { .. })), "{removed:?}");
    f.assert_holds(&replaced.unwrap(), &[]);
}

/// Another process removes the family and holds the store's lock while the replacement, which saw
/// the family installed, waits for it.
#[test]
fn a_family_another_process_removes_meanwhile_stays_removed() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    const CHILD: &str = "CRAFT_FONT_STORE_REMOVE_IN";
    const REMOVING: &str = "the removal holds the lock";
    if let Some(dir) = std::env::var_os(CHILD) {
        let store = FontStore::new(dir.into(), Caller::User);
        let wait = |_: &Path, _: &Path| {
            println!("\n{REMOVING}");
            std::io::stdin().read_line(&mut String::new()).map(drop)
        };
        store.remove_files_with(SOURCE, "My Sans", None, &wait).unwrap();
        return;
    }

    let mut f = Fixture::new();
    let read = f.install(&[&font("My Sans", "Regular", 500)]);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "store::own::tests::a_family_another_process_removes_meanwhile_stays_removed", "--nocapture"])
        .env(CHILD, &f.store.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(child.stdout.take().unwrap()).lines().map(Result::unwrap);
    assert!(said.any(|line| line == REMOVING), "the other process began the removal");
    assert_eq!(f.store.installed_family(SOURCE, "My Sans").as_ref(), Some(&read));

    let (contended, waiting) = std::sync::mpsc::channel();
    f.store.lock_contended = Some(contended);
    let mut go = child.stdin.take().unwrap();
    let replaced = std::thread::scope(|scope| {
        let replacing = scope.spawn(|| f.store.replace_own_family(&read, &[&font("My Sans", "Regular", 600)], &Cancel::new()));
        waiting.recv().unwrap();
        go.write_all(b"\n").unwrap();
        replacing.join().unwrap()
    });
    // Reads to the end, so that the process can always write.
    let rest: Vec<String> = said.collect();
    assert!(child.wait().unwrap().success(), "{rest:?}");
    assert_eq!(refusal(replaced), OwnFontError::Gone("My Sans".into()));
    assert!(f.store.installed().is_empty());
    assert!(!f.folder(&read).exists());
}

#[test]
fn a_replacement_can_be_canceled_until_it_writes() {
    let mut f = Fixture::new();
    let read = f.install(&[&font("My Sans", "Regular", 500)]);
    let newer = font("My Sans", "Regular", 600);
    let (contended, waiting) = std::sync::mpsc::channel();
    f.store.lock_contended = Some(contended);

    // While another program has the store locked.
    let lock = f.store.lock().unwrap();
    let cancel = Cancel::new();
    let canceled = std::thread::scope(|scope| {
        let replacing = scope.spawn(|| f.store.replace_own_family(&read, &[&newer], &cancel));
        waiting.recv().unwrap();
        cancel.cancel();
        replacing.join().unwrap()
    });
    drop(lock);
    assert!(matches!(canceled, Err(OwnInstallError::Store(Error::Cancelled))), "{canceled:?}");
    f.assert_holds(&read, &[]);

    // When the time to cancel ends, the folder still has only the build that was read. A refused
    // replacement doesn't end it.
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let cancel = Cancel::with_commit_notification({
        let (seen, folder) = (seen.clone(), f.folder(&read));
        move || seen.lock().unwrap().push(entries(&folder))
    });
    let stale = InstalledFamily { files: Vec::new(), ..read.clone() };
    assert_eq!(refusal(f.store.replace_own_family(&stale, &[&newer], &cancel)), OwnFontError::Changed("My Sans".into()));
    assert!(cancel.can_cancel());
    let new = f.store.replace_own_family(&read, &[&newer], &cancel).unwrap();
    assert!(!cancel.can_cancel());
    assert_eq!(*seen.lock().unwrap(), [names(&read)]);
    f.assert_holds(&new, &[]);
}

#[test]
fn an_install_canceled_while_the_store_is_locked_ends_with_the_store_still_locked() {
    let mut f = Fixture::new();
    let first = f.install(&[&font("My Sans", "Regular", 500)]);
    let (contended, waiting) = std::sync::mpsc::channel();
    f.store.lock_contended = Some(contended);
    let lock = f.store.lock().unwrap();
    let cancel = Cancel::new();
    let canceled = std::thread::scope(|scope| {
        let installing = scope.spawn(|| f.store.install_own_family_with_cancel(APP, &[&font("My Sans", "Regular", 600)], &cancel));
        waiting.recv().unwrap();
        cancel.cancel();
        installing.join().unwrap()
    });
    drop(lock);
    assert!(matches!(canceled, Err(OwnInstallError::Store(Error::Cancelled))), "{canceled:?}");
    f.assert_holds(&first, &[]);
}

/// A call checks for the cancel nine times for three files: before each is read, compared with the
/// installed one and put in the temporary folder.
#[test]
fn a_cancel_stops_an_install_before_the_next_file_and_leaves_nothing_of_it() {
    const STYLES: [&str; 3] = ["Bold", "Italic", "Regular"];
    const CHECKS: usize = 9;
    let build = |width| STYLES.map(|style| font("My Sans", style, width));
    let (old, new) = (build(500), build(600));
    let (old, new) = (old.each_ref().map(|b| &b[..]), new.each_ref().map(|b| &b[..]));
    for update in [false, true] {
        let mut f = Fixture::new();
        let installed = update.then(|| f.install(&old));
        // Cancels at the check `at`, and gives how many there were.
        let mut install = |at: usize, replace: bool| {
            let (checks, cancel) = (Arc::new(AtomicUsize::new(0)), Cancel::new());
            f.store.own_file = Some(Box::new({
                let (checks, cancel) = (checks.clone(), cancel.clone());
                move || {
                    if checks.fetch_add(1, Ordering::Relaxed) == at {
                        cancel.cancel();
                    }
                }
            }));
            let result = match &installed {
                Some(installed) if replace => f.store.replace_own_family(installed, &new, &cancel),
                _ => f.store.install_own_family_with_cancel(APP, &new, &cancel),
            };
            f.store.own_file = None;
            match &installed {
                _ if result.is_ok() => {}
                Some(installed) => f.assert_holds(installed, &[]),
                None => {
                    assert!(f.store.installed().is_empty());
                    assert!(!entries(&f.store.dir).iter().any(|name| name.starts_with("own-")), "no folder is made");
                    assert!(entries(&f.store.dir.join(super::super::STAGING)).is_empty());
                }
            }
            (result, checks.load(Ordering::Relaxed))
        };
        for at in 0..CHECKS {
            for replace in [false, true] {
                let (canceled, checks) = install(at, replace);
                assert!(matches!(canceled, Err(OwnInstallError::Store(Error::Cancelled))), "check {at}: {canceled:?}");
                assert_eq!(checks, at + 1, "nothing is done with a file after the cancel");
            }
        }
        let (whole, checks) = install(CHECKS, false);
        assert_eq!(checks, CHECKS);
        f.assert_holds(&whole.unwrap(), &[]);
    }
}

#[test]
fn an_install_cant_be_canceled_once_it_writes() {
    let f = Fixture::new();
    let first = f.install(&[&font("My Sans", "Regular", 500)]);
    let newer = font("My Sans", "Regular", 600);
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let cancel = Cancel::with_commit_notification({
        let (seen, folder) = (seen.clone(), f.folder(&first));
        move || seen.lock().unwrap().push(entries(&folder))
    });
    let new = f.store.install_own_family_with_cancel(APP, &[&newer], &cancel).unwrap();
    assert!(!cancel.can_cancel());
    assert_eq!(*seen.lock().unwrap(), [names(&first)], "no new file is in the folder yet");
    f.assert_holds(&new, &[]);

    // A family that is already there has nothing to stop.
    let cancel = Cancel::with_commit_notification(|| {});
    assert_eq!(f.store.install_own_family_with_cancel(APP, &[&newer], &cancel).unwrap(), new);
    assert!(!cancel.can_cancel());
}

#[test]
fn a_replacement_that_cant_be_written_keeps_the_build_that_was_read() {
    let mut f = Fixture::new();
    let read = f.install(&[&font("My Sans", "Regular", 500)]);
    let newer = font("My Sans", "Regular", 600);
    // A folder takes the manifest's place right before it is saved.
    let manifest = f.store.dir.join(super::super::MANIFEST);
    let saved = manifest.with_extension("saved");
    f.store.before_write = Some(Box::new(|path| {
        std::fs::rename(path, path.with_extension("saved")).unwrap();
        std::fs::create_dir(path).unwrap();
    }));
    let failed = f.store.replace_own_family(&read, &[&newer], &Cancel::new());
    assert!(matches!(failed, Err(OwnInstallError::Store(Error::Io { .. }))), "{failed:?}");
    f.store.before_write = None;
    std::fs::remove_dir(&manifest).unwrap();
    // A manifest that can't be read doesn't make the family gone, and stays.
    std::fs::write(&manifest, b"{").unwrap();
    let unread = f.store.replace_own_family(&read, &[&newer], &Cancel::new());
    assert!(matches!(unread, Err(OwnInstallError::Store(Error::Io { .. }))), "{unread:?}");
    assert_eq!(std::fs::read(&manifest).unwrap(), b"{");
    std::fs::rename(&saved, &manifest).unwrap();
    f.assert_holds(&read, &[]);

    // The build that was read is still there to replace.
    let new = f.store.replace_own_family(&read, &[&newer], &Cancel::new()).unwrap();
    f.assert_holds(&new, &[]);
}

#[test]
fn copies_for_every_program_follow_the_users_update_and_wait_for_an_agents() {
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 500)]);
    let first = f.store.make_available(SOURCE, "My Sans").unwrap();
    let newer = font("My Sans", "Regular", 600);
    f.install(&[&newer]);
    let second = f.store.available_files(SOURCE, "My Sans");
    assert_eq!(second.iter().map(|p| std::fs::read(p).unwrap()).collect::<Vec<_>>(), std::slice::from_ref(&newer));
    assert!(!first[0].exists());
    assert_eq!(f.store.pending_files(SOURCE, "My Sans"), [""; 0]);

    // An agent installs without the network, but what the other programs have is the user's.
    let agent = f.agent();
    let third = agent.install_own_family(APP, &[&font("My Sans", "Regular", 700)]).unwrap();
    f.assert_holds(&third, &[]);
    assert_eq!(std::fs::read(&second[0]).unwrap(), newer);
    assert_eq!(agent.pending_files(SOURCE, "My Sans"), names(&third));
    // The copy has the earlier build's name, and goes with the style.
    assert!(agent.has_copies_for_removal(SOURCE, "My Sans", Some(&names(&third))).unwrap());
    assert!(!agent.has_copies_for_removal(SOURCE, "My Sans", Some(&["Other.ttf".into()])).unwrap());
    assert!(matches!(agent.remove_family(SOURCE, "My Sans"), Err(Error::NotAllowed)));
    f.assert_holds(&third, &[]);

    // The copy also goes with the last style, whichever it is.
    let bold = agent.install_own_family(APP, &[&font("My Sans", "Bold", 700)]).unwrap();
    assert!(agent.has_copies_for_removal(SOURCE, "My Sans", Some(&names(&bold))).unwrap());
    assert!(matches!(agent.remove_files(SOURCE, "My Sans", &names(&bold)), Err(Error::NotAllowed)));
    f.assert_holds(&bold, &[]);

    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert!(!second[0].exists() && f.store.available_files(SOURCE, "My Sans").is_empty());
}

#[test]
fn a_removal_that_cant_go_back_keeps_the_files_and_names_their_folder() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 500)]);
    let bytes = std::fs::read(f.folder(&family).join(&family.files[0].name)).unwrap();
    let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
    // A folder where the copy goes while it is deleted.
    let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
    std::fs::create_dir_all(aside.join("in the way")).unwrap();
    // The manifest is saved without the family, then can't be saved again.
    let (manifest, saves) = (f.store.dir.join(super::super::MANIFEST), AtomicUsize::new(0));
    f.store.before_write = Some(Box::new(move |path| {
        if path == manifest && saves.fetch_add(1, Ordering::Relaxed) == 1 {
            std::fs::rename(path, path.with_extension("saved")).unwrap();
            std::fs::create_dir(path).unwrap();
        }
    }));
    let Err(Error::Io { what, .. }) = f.store.remove_family(SOURCE, "My Sans") else { panic!("not refused") };
    let removing = f.store.dir.join(super::super::REMOVING);
    let stages = entries(&removing);
    assert_eq!(stages.len(), 1);
    let kept = removing.join(&stages[0]);
    assert!(what.contains(kept.to_str().unwrap()), "{what}");
    assert_eq!(std::fs::read(kept.join(&family.files[0].name)).unwrap(), bytes);
    assert!(copy.is_file());
}

#[test]
fn a_family_an_agent_adds_stays_in_craft_apps_until_the_user_chooses() {
    let f = Fixture::new();
    let choice = || f.store.installed_family(SOURCE, "My Sans").unwrap().available_to_all;
    f.agent().install_own_family(APP, &[&font("My Sans", "Regular", 500)]).unwrap();
    assert_eq!(choice(), Some(false));
    f.store.set_available_to_all_choice(SOURCE, "My Sans", true).unwrap();
    f.agent().install_own_family(APP, &[&font("My Sans", "Regular", 600)]).unwrap();
    assert_eq!(choice(), Some(true));
}

/// While a removal goes back, a folder is in the place of one of the family's files.
#[test]
fn a_file_that_cant_go_back_is_kept_and_named() {
    let f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Bold", 500), &font("My Sans", "Regular", 500)]);
    let [first, second] = [0, 1].map(|i| f.folder(&family).join(&family.files[i].name));
    let bytes = std::fs::read(&first).unwrap();
    let before = |from: &Path, to: &Path| {
        if from == second {
            std::fs::create_dir(&first).unwrap();
            return in_use(from, to);
        }
        Ok(())
    };
    let Err(Error::Io { what, .. }) = f.store.remove_files_with(SOURCE, "My Sans", None, &before) else { panic!("not refused") };
    let removing = f.store.dir.join(super::super::REMOVING);
    let stages = entries(&removing);
    assert_eq!(stages.len(), 1);
    let kept = removing.join(&stages[0]);
    assert!(what.contains(kept.to_str().unwrap()), "{what}");
    assert_eq!(std::fs::read(kept.join(&family.files[0].name)).unwrap(), bytes);
    assert_eq!(f.store.installed_family(SOURCE, "My Sans"), Some(family));
    assert!(second.is_file());
}

#[test]
fn a_blocked_copy_leaves_the_new_build_pending() {
    let f = Fixture::new();
    let old = font("My Sans", "Regular", 500);
    f.install(&[&old]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    let newer = font("My Sans", "Regular", 600);
    let (_, files) = read_family(&[&newer], &|| Ok(())).unwrap();
    let blocked = copies[0].with_file_name(&files[0].entry.name);
    std::fs::write(&blocked, b"occupied").unwrap();

    let updated = f.store.install_own_family(APP, &[&newer]);
    assert!(matches!(updated, Err(OwnInstallError::Copies(Error::Conflict(_)))), "{updated:?}");
    let new = f.store.installed_family(SOURCE, "My Sans").unwrap();
    assert_eq!(new.files[0].name, files[0].entry.name);
    f.assert_holds(&new, &[]);
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), copies);
    assert_eq!(std::fs::read(&copies[0]).unwrap(), old);
    assert_eq!(std::fs::read(blocked).unwrap(), b"occupied");
    assert_eq!(f.store.pending_files(SOURCE, "My Sans"), names(&new));
}

/// The bytes of the files at `paths`.
fn contents(paths: &[PathBuf]) -> Vec<Vec<u8>> {
    paths.iter().map(|p| std::fs::read(p).unwrap()).collect()
}

/// `paths` as [`stand_in::fonts`] gives them, all registered and all loaded.
fn registered(paths: &[PathBuf]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut paths = paths.to_vec();
    paths.sort();
    (paths.clone(), paths)
}

#[test]
fn a_refused_registration_keeps_the_earlier_copies_registered() {
    // The first new copy is refused, then the second with the first in place.
    for loads in [0, 1] {
        let f = Fixture::like_windows();
        let build = |width| [font("My Sans", "Bold", width), font("My Sans", "Regular", width)];
        let (old, new) = (build(500), build(600));
        f.install(&old.each_ref().map(|b| &b[..]));
        let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
        assert_eq!(stand_in::fonts(), registered(&copies));
        let old = contents(&copies);
        let folder = copies[0].parent().unwrap();
        let before = entries(folder);

        stand_in::refuse_after(loads);
        let updated = f.store.install_own_family(APP, &new.each_ref().map(|b| &b[..]));
        assert!(matches!(updated, Err(OwnInstallError::Copies(Error::Io { .. }))), "{updated:?}");
        assert!(!stand_in::still_refusing());
        assert_eq!(contents(&copies), old);
        assert_eq!(stand_in::fonts(), registered(&copies));
        assert_eq!(f.store.available_files(SOURCE, "My Sans"), copies);
        assert_eq!(entries(folder), before);
        let family = f.store.installed_family(SOURCE, "My Sans").unwrap();
        f.assert_holds(&family, &[]);
        assert_eq!(f.store.pending_files(SOURCE, "My Sans"), names(&family));

        // The same build again brings the copies up to date.
        f.install(&new.each_ref().map(|b| &b[..]));
        let updated = f.store.available_files(SOURCE, "My Sans");
        assert_eq!(contents(&updated), new);
        assert!(!copies.iter().any(|c| updated.contains(c) || c.exists()));
        assert_eq!(stand_in::fonts(), registered(&updated));
        assert_eq!(f.store.pending_files(SOURCE, "My Sans"), [""; 0]);
        f.store.remove_family(SOURCE, "My Sans").unwrap();
        assert_eq!(stand_in::fonts(), registered(&[]));
    }
}

#[test]
fn a_refused_first_registration_leaves_no_copy() {
    let f = Fixture::like_windows();
    f.install(&[&font("My Sans", "Regular", 500)]);
    stand_in::refuse_after(0);
    assert!(matches!(f.store.make_available(SOURCE, "My Sans"), Err(Error::Io { .. })));
    assert_eq!(stand_in::fonts(), registered(&[]));
    assert!(!f.store.is_available(SOURCE, "My Sans"));
    assert_eq!(entries(&f.root.join("os-fonts")), [""; 0]);
}

#[test]
fn a_refused_registration_puts_back_a_copy_replaced_in_place() {
    let f = Fixture::like_windows();
    // An index family keeps its file names from build to build.
    let (path, old) = f.add_indexed("google/fonts", "Taken Sans");
    let copies = f.store.make_available("google/fonts", "Taken Sans").unwrap();
    // The new build's full name, and so its registry value, is another.
    let newer = font_named(&[(1, "Taken Sans"), (2, "Regular"), (4, "Taken Sans Two"), (6, "TakenSans-Regular")], 600);
    std::fs::write(path, &newer).unwrap();
    let mut manifest = f.store.read_manifest();
    manifest.families[0].files[0].sha256 = sha256_hex(&newer);
    f.store.write_manifest(&manifest).unwrap();

    stand_in::refuse_after(0);
    assert!(matches!(f.store.make_available("google/fonts", "Taken Sans"), Err(Error::Io { .. })));
    assert_eq!(contents(&copies), [old]);
    assert_eq!(stand_in::fonts(), registered(&copies));
    assert_eq!(stand_in::names(), ["Taken Sans Regular (TrueType)"]);
    assert_eq!(entries(copies[0].parent().unwrap()), ["Indexed.ttf"]);
    assert_eq!(f.store.pending_files("google/fonts", "Taken Sans"), ["Indexed.ttf"]);

    assert_eq!(f.store.make_available("google/fonts", "Taken Sans").unwrap(), copies);
    assert_eq!(contents(&copies), [newer]);
    assert_eq!(stand_in::fonts(), registered(&copies));
    assert_eq!(stand_in::names(), ["Taken Sans Two (TrueType)"]);
    assert_eq!(entries(copies[0].parent().unwrap()), ["Indexed.ttf"]);
    assert_eq!(f.store.pending_files("google/fonts", "Taken Sans"), [""; 0]);
}

/// Makes "Taken Sans" available, then leaves its only copy as a crash in an update does: `newer`
/// in its place, listed as `state`, and the earlier copy beside it. Returns both paths.
fn update_stopped(f: &Fixture, newer: &[u8], state: &str) -> (PathBuf, PathBuf) {
    f.add_indexed("google/fonts", "Taken Sans");
    let copy = f.store.make_available("google/fonts", "Taken Sans").unwrap().remove(0);
    let aside = copy.with_file_name(".craft-Indexed.ttf.removing");
    std::fs::rename(&copy, &aside).unwrap();
    std::fs::write(&copy, newer).unwrap();
    let ledger = f.store.dir.join("os-fonts.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    let file = &mut json["families"][0]["files"][0];
    file["replacing"] = file["sha256"].take();
    file["sha256"] = sha256_hex(newer).into();
    file["state"] = state.into();
    std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();
    (copy, aside)
}

#[test]
fn an_update_that_stopped_puts_the_replaced_copy_back() {
    let f = Fixture::new();
    let (copy, aside) = update_stopped(&f, &font("Taken Sans", "Regular", 600), "adding");
    let (copies, old) = ([copy], [std::fs::read(&aside).unwrap()]);
    assert_eq!(f.store.pending_files("google/fonts", "Taken Sans"), ["Indexed.ttf"]);

    // Any change settles the ledger.
    f.install(&[&font("My Sans", "Regular", 500)]);
    f.store.make_available(SOURCE, "My Sans").unwrap();
    assert_eq!(contents(&copies), old);
    assert!(!aside.exists());
    assert_eq!(f.store.pending_files("google/fonts", "Taken Sans"), [""; 0]);

    // Another program's file with that name stays.
    std::fs::write(&aside, b"other").unwrap();
    f.store.withdraw(SOURCE, "My Sans").unwrap();
    assert_eq!(std::fs::read(&aside).unwrap(), b"other");
}

#[test]
fn an_update_that_stopped_keeps_a_copy_edited_since() {
    for earlier_aside in [true, false] {
        let f = Fixture::like_windows();
        let (copy, aside) = update_stopped(&f, &font("Taken Sans", "Regular", 600), "adding");
        std::fs::write(&copy, b"edited").unwrap();
        if !earlier_aside {
            std::fs::remove_file(&aside).unwrap();
        }

        f.install(&[&font("My Sans", "Regular", 500)]);
        let others = f.store.make_available(SOURCE, "My Sans").unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), b"edited");
        assert!(!aside.exists());
        // The edited file isn't the store's anymore, and neither is a font value for it.
        assert!(!f.store.is_available("google/fonts", "Taken Sans"));
        assert_eq!(stand_in::fonts(), registered(&others));
        f.store.withdraw(SOURCE, "My Sans").unwrap();
    }
}

#[cfg(unix)]
#[test]
fn an_earlier_copy_that_cant_be_read_doesnt_replace_a_deleted_copy() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let (copy, aside) = update_stopped(&f, &font("Taken Sans", "Regular", 600), "active");
    std::fs::remove_file(&copy).unwrap();
    std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&aside).is_ok() {
        skip_as_root();
        return;
    }

    f.install(&[&font("My Sans", "Regular", 500)]);
    f.store.make_available(SOURCE, "My Sans").unwrap();
    assert!(!copy.exists() && aside.exists());
    assert!(f.store.withdraw("google/fonts", "Taken Sans").unwrap().is_empty());
    assert!(!copy.exists() && !aside.exists());
}

#[test]
fn an_earlier_copy_kept_aside_doesnt_replace_a_deleted_copy() {
    let f = Fixture::new();
    let (copy, aside) = update_stopped(&f, &font("Taken Sans", "Regular", 600), "active");
    std::fs::remove_file(&copy).unwrap();

    f.install(&[&font("My Sans", "Regular", 500)]);
    f.store.make_available(SOURCE, "My Sans").unwrap();
    assert!(!copy.exists() && !aside.exists());
    assert_eq!(f.store.pending_files("google/fonts", "Taken Sans"), ["Indexed.ttf"]);
}

#[cfg(unix)]
#[test]
fn an_earlier_copy_that_cant_be_deleted_goes_at_a_later_change() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let newer = font("Taken Sans", "Regular", 600);
    let (copy, aside) = update_stopped(&f, &newer, "active");
    // The store has the new build too, so making it available again copies nothing.
    std::fs::write(f.store.dir.join("indexed").join("Indexed.ttf"), &newer).unwrap();
    let mut manifest = f.store.read_manifest();
    manifest.families[0].files[0].sha256 = sha256_hex(&newer);
    f.store.write_manifest(&manifest).unwrap();

    let folder = copy.parent().unwrap();
    let set_mode = |mode| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o555);
    if std::fs::write(folder.join("probe"), b"").is_ok() {
        set_mode(0o755);
        skip_as_root();
        return;
    }
    // A change of another family saves the ledger, then one of this family lists its files anew.
    f.install(&[&font("My Sans", "Regular", 500)]);
    let other = f.store.make_available(SOURCE, "My Sans");
    let same = f.store.make_available("google/fonts", "Taken Sans");
    let left = aside.is_file();
    set_mode(0o755);
    other.unwrap();
    assert_eq!(same.unwrap(), std::slice::from_ref(&copy));
    assert!(left);

    f.store.make_available("google/fonts", "Taken Sans").unwrap();
    assert!(!aside.exists());
    assert_eq!(std::fs::read(copy).unwrap(), newer);
}

#[cfg(unix)]
#[test]
fn an_earlier_copy_in_a_folder_that_cant_be_opened_goes_at_a_later_change() {
    let f = Fixture::new();
    let newer = font("Taken Sans", "Regular", 600);
    let (copy, aside) = update_stopped(&f, &newer, "active");
    f.install(&[&font("My Sans", "Regular", 500)]);
    let folder = copy.parent().unwrap();
    if !close_folder(folder) {
        return;
    }
    // Any change settles the ledger.
    let other = f.store.make_available(SOURCE, "My Sans");
    open_folder(folder);
    other.unwrap();
    assert!(aside.is_file());

    f.store.withdraw(SOURCE, "My Sans").unwrap();
    assert!(!aside.exists());
    assert_eq!(std::fs::read(copy).unwrap(), newer);
}

#[test]
fn a_copy_that_was_never_registered_stays_pending() {
    let f = Fixture::like_windows();
    let family = f.install(&[&font("My Sans", "Regular", 500)]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    let (indexed, _) = f.add_indexed("google/fonts", "Taken Sans");
    let ledger = f.store.dir.join("os-fonts.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&ledger).unwrap()).unwrap();
    json["families"][0]["files"][0]["state"] = "adding".into();
    std::fs::write(&ledger, serde_json::to_vec(&json).unwrap()).unwrap();
    // Another thread has no font values: a crash came between the copy and its registration.
    std::thread::scope(|s| {
        let run = s.spawn(|| {
            f.store.make_available("google/fonts", "Taken Sans").unwrap();
            assert!(indexed.is_file() && copies[0].is_file());
            assert_eq!(f.store.pending_files(SOURCE, "My Sans"), names(&family));
            assert_eq!(f.store.make_available(SOURCE, "My Sans").unwrap(), copies);
            assert_eq!(f.store.pending_files(SOURCE, "My Sans"), [""; 0]);
            assert!(stand_in::fonts().1.contains(&copies[0]));
        });
        run.join().unwrap();
    });
}

#[cfg(unix)]
#[test]
fn a_withdrawal_the_ledger_cant_record_keeps_the_copies() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::like_windows();
    let family = f.install(&[&font("My Sans", "Regular", 500), &font("My Sans", "Bold", 600)]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    // The ledger is a link into a folder that can be made read-only: it reads, but a write fails.
    let (ledger, elsewhere) = (f.store.dir.join("os-fonts.json"), f.root.join("elsewhere"));
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::rename(&ledger, elsewhere.join("os-fonts.json")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("os-fonts.json"), &ledger).unwrap();
    let set_mode = |mode| std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o555);
    if std::fs::write(elsewhere.join("probe"), b"").is_ok() {
        set_mode(0o755);
        skip_as_root();
        return;
    }
    let withdrawn = f.store.withdraw(SOURCE, "My Sans");
    let removed = f.store.remove_family(SOURCE, "My Sans");
    set_mode(0o755);
    assert!(matches!(withdrawn, Err(Error::Io { .. })) && matches!(removed, Err(Error::Io { .. })));
    f.assert_holds(&family, &[]);
    assert!(copies.iter().all(|c| c.is_file()));
    assert_eq!(stand_in::fonts(), registered(&copies));
    assert_eq!(f.store.available_files(SOURCE, "My Sans"), copies);
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert!(!copies.iter().any(|c| c.exists()));
    assert_eq!(stand_in::fonts(), registered(&[]));
}

#[cfg(unix)]
#[test]
fn an_earlier_build_that_cant_be_read_stops_a_removal() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let old_bytes = font("My Sans", "Regular", 500);
    let old = f.install(&[&old_bytes]);
    let newer = font("My Sans", "Regular", 600);
    let new = f.install(&[&newer]);
    let left = f.folder(&new).join(&old.files[0].name);
    std::fs::write(&left, old_bytes).unwrap();
    std::fs::set_permissions(&left, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&left).is_ok() {
        skip_as_root();
        return;
    }
    assert!(matches!(f.store.remove_family(SOURCE, "My Sans"), Err(Error::Io { .. })));
    // An update leaves it for later.
    assert_eq!(f.install(&[&newer]), new);
    f.assert_holds(&new, &[&old.files[0].name]);
    std::fs::set_permissions(&left, std::fs::Permissions::from_mode(0o644)).unwrap();
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert!(!f.folder(&new).exists());
}

#[test]
fn an_earlier_build_in_use_gives_way_to_the_installed_one() {
    let f = Fixture::new();
    // Each build is the installed one once, so one of the two sorts after the other.
    for (first, second) in [(500, 600), (600, 500)] {
        let old = f.install(&[&font("My Sans", "Regular", first)]);
        let new = f.store.install_own_with(APP, &[&font("My Sans", "Regular", second)], &in_use).unwrap();
        f.assert_holds(&new, &[&old.files[0].name]);
        let face = f.catalog.by_postscript_name("MySans-Regular").unwrap();
        assert_eq!(face.path, Some(f.folder(&new).join(&new.files[0].name)));
        f.store.remove_family(SOURCE, "My Sans").unwrap();
    }
}

#[test]
fn removing_a_style_takes_its_earlier_builds_and_no_other_styles() {
    for with_postscript in [true, false] {
        let f = Fixture::new();
        // Two styles whose names look alike in a file name.
        let build = |width| {
            ["Semi Bold", "SemiBold"].map(|style| match with_postscript {
                true => font_named(&[(1, "My Sans"), (2, style), (6, &format!("MySans-{}", style.replace(' ', "+")))], width),
                false => font_named(&[(1, "My Sans"), (2, style)], width),
            })
        };
        let olds = build(500);
        let old = f.install(&olds.each_ref().map(|b| &b[..]));
        assert_eq!(old.files.iter().all(|file| file.postscript.is_empty()), !with_postscript);
        let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
        assert_eq!(copies.len(), 2);
        let new = f.agent().install_own_family(APP, &build(600).each_ref().map(|b| &b[..])).unwrap();
        for file in &old.files {
            let bytes = olds.iter().find(|b| sha256_hex(b) == file.sha256).unwrap();
            std::fs::write(f.folder(&new).join(&file.name), bytes).unwrap();
        }
        f.store.remove_files(SOURCE, "My Sans", &["Other.ttf".into()]).unwrap();
        assert!(copies.iter().all(|p| p.is_file()));

        f.store.remove_files(SOURCE, "My Sans", &[new.files[0].name.clone()]).unwrap();
        let left = f.store.installed_family(SOURCE, "My Sans").unwrap();
        assert_eq!(left.files, new.files[1..]);
        f.assert_holds(&left, &[&old.files[1].name]);
        assert_eq!(copies.iter().map(|p| p.is_file()).collect::<Vec<_>>(), [false, true]);
    }
}

#[test]
fn removing_again_withdraws_the_copies_an_interrupted_removal_left() {
    for (whole_family, updated) in [(false, false), (true, false), (false, true), (true, true)] {
        let f = Fixture::new();
        let mut family = f.install(&[&font("My Sans", "Bold", 500), &font("My Sans", "Regular", 500)]);
        let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
        if updated {
            // The copies keep the earlier build's names.
            let files = [font("My Sans", "Bold", 600), font("My Sans", "Regular", 600)];
            family = f.agent().install_own_family(APP, &[&files[0], &files[1]]).unwrap();
        }
        let bold = &family.files[0].name;
        let mut manifest = f.store.read_manifest();
        if whole_family {
            std::fs::remove_dir_all(f.folder(&family)).unwrap();
            manifest.families.clear();
        } else {
            std::fs::remove_file(f.folder(&family).join(bold)).unwrap();
            manifest.families[0].files.remove(0);
        }
        f.store.write_manifest(&manifest).unwrap();

        let requested = std::slice::from_ref(bold);
        assert!(matches!(f.agent().remove_files(SOURCE, "My Sans", requested), Err(Error::NotAllowed)));
        assert!(copies.iter().all(|p| p.is_file()));
        f.store.remove_files(SOURCE, "My Sans", requested).unwrap();
        assert!(!copies[0].exists() && copies[1].is_file());
        assert_eq!(f.store.available_files(SOURCE, "My Sans"), copies[1..]);
        if whole_family {
            assert!(matches!(f.store.remove_files(SOURCE, "My Sans", requested), Err(Error::NotInstalled(_))));
            assert!(matches!(f.agent().remove_family(SOURCE, "My Sans"), Err(Error::NotAllowed)));
        } else {
            f.agent().remove_files(SOURCE, "My Sans", requested).unwrap();
            f.assert_holds(&manifest.families[0], &[]);
        }
        f.store.remove_family(SOURCE, "My Sans").unwrap();
        assert!(!copies[1].exists());
        assert!(matches!(f.store.remove_family(SOURCE, "My Sans"), Err(Error::NotInstalled(_))));
    }
}

#[test]
fn a_removal_withdraws_a_left_copy_along_with_a_listed_style() {
    let f = Fixture::new();
    let family = f.install(&["Bold", "Italic", "Regular"].map(|s| font("My Sans", s, 500)).each_ref().map(|b| &b[..]));
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    std::fs::remove_file(f.folder(&family).join(&family.files[0].name)).unwrap();
    let mut manifest = f.store.read_manifest();
    manifest.families[0].files.remove(0);
    f.store.write_manifest(&manifest).unwrap();
    f.store.remove_files(SOURCE, "My Sans", &names(&family)[..2]).unwrap();
    assert_eq!(copies.iter().map(|p| p.is_file()).collect::<Vec<_>>(), [false, false, true]);
}

#[test]
fn a_file_renamed_to_another_case_leaves_no_second_font() {
    let f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 500)]);
    let (folder, name) = (f.folder(&family), &family.files[0].name);
    std::fs::rename(folder.join(name), folder.join(name.replace("MySans", "mysans"))).unwrap();
    // One file whether or not the disk tells the two names apart.
    assert_eq!(f.install(&[&font("My Sans", "Regular", 500)]), family);
    assert_eq!(f.store.verify(), []);
    assert_eq!(entries(&folder).len(), 1);
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    assert!(!folder.exists());
}
