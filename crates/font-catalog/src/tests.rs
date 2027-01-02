use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use write_fonts::FontBuilder;
use write_fonts::tables::fvar::{AxisInstanceArrays, Fvar, InstanceRecord, VariationAxisRecord};
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::os2::{Os2, SelectionFlags};
use write_fonts::types::{Fixed, NameId, Tag};

use crate::plan_cache::ShapePlanCache;
use crate::*;

/// A test font: only the tables the catalog reads, and an empty `glyf` so it counts as drawable.
#[derive(Clone)]
pub(crate) struct Spec {
    family: &'static str,
    style: &'static str,
    /// Legacy family and style (name IDs 1 and 2); the names above are then typographic.
    legacy: Option<(&'static str, &'static str)>,
    /// Japanese family name.
    ja: Option<&'static str>,
    /// Japanese legacy family name (name ID 1), beside a typographic family.
    legacy_ja: Option<&'static str>,
    weight: u16,
    width: u16,
    italic: bool,
    fs_type: u16,
    /// Named instances: style and `wght`; the font gets a `wght` axis from 100 to 900, default 400.
    instances: Vec<(&'static str, f64)>,
    outlines: bool,
}

pub(crate) fn spec(family: &'static str, style: &'static str, weight: u16) -> Spec {
    Spec { family, style, legacy: None, ja: None, legacy_ja: None, weight, width: 5, italic: false, fs_type: 0, instances: vec![], outlines: true }
}

pub(crate) fn font(s: &Spec) -> Vec<u8> {
    let mut records = Vec::new();
    let mut add = |lang: u16, id: u16, text: String| records.push(NameRecord::new(3, 1, lang, NameId::new(id), text.into()));
    let ps = format!("{}-{}", s.family.replace(' ', ""), s.style.replace(' ', ""));
    match s.legacy {
        Some((family, style)) => {
            add(0x409, 1, family.into());
            add(0x409, 2, style.into());
            add(0x409, 16, s.family.into());
            add(0x409, 17, s.style.into());
        }
        None => {
            add(0x409, 1, s.family.into());
            add(0x409, 2, s.style.into());
        }
    }
    add(0x409, 4, format!("{} {}", s.family, s.style));
    add(0x409, 6, ps);
    if let Some(ja) = s.ja {
        add(0x411, if s.legacy.is_some() { 16 } else { 1 }, ja.into());
    }
    if let Some(ja) = s.legacy_ja {
        add(0x411, 1, ja.into());
    }
    let mut instances = Vec::new();
    for (next_id, (style, wght)) in (256..).zip(&s.instances) {
        add(0x409, next_id, (*style).into());
        instances.push(InstanceRecord {
            subfamily_name_id: NameId::new(next_id),
            flags: 0,
            coordinates: vec![Fixed::from_f64(*wght)],
            post_script_name_id: None,
        });
    }
    records.sort_by_key(|r| (r.platform_id, r.encoding_id, r.language_id, r.name_id));
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).unwrap();
    let os2 = Os2 {
        us_weight_class: s.weight,
        us_width_class: s.width,
        fs_type: s.fs_type,
        fs_selection: if s.italic { SelectionFlags::ITALIC } else { SelectionFlags::REGULAR },
        ul_code_page_range_1: Some(1),
        ul_code_page_range_2: Some(0),
        ..Default::default()
    };
    builder.add_table(&os2).unwrap();
    if !instances.is_empty() {
        let axis = VariationAxisRecord {
            axis_tag: Tag::new(b"wght"),
            min_value: Fixed::from_f64(100.0),
            default_value: Fixed::from_f64(400.0),
            max_value: Fixed::from_f64(900.0),
            flags: 0,
            axis_name_id: NameId::new(255),
        };
        builder.add_table(&Fvar::new(AxisInstanceArrays::new(vec![axis], instances))).unwrap();
    }
    if s.outlines {
        builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    }
    builder.build()
}

/// A font collection of `fonts`: their table directories, with offsets moved to the new file.
pub(crate) fn collection(fonts: &[Vec<u8>]) -> Vec<u8> {
    let header = 12 + 4 * fonts.len();
    let mut out = Vec::new();
    out.extend_from_slice(b"ttcf");
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&(fonts.len() as u32).to_be_bytes());
    let mut base = header;
    let mut bodies = Vec::new();
    for f in fonts {
        out.extend_from_slice(&(base as u32).to_be_bytes());
        let mut f = f.clone();
        let tables = u16::from_be_bytes([f[4], f[5]]) as usize;
        for t in 0..tables {
            let at = 12 + 16 * t + 8;
            let offset = u32::from_be_bytes(f[at..at + 4].try_into().unwrap()) + base as u32;
            f[at..at + 4].copy_from_slice(&offset.to_be_bytes());
        }
        base += f.len();
        bodies.push(f);
    }
    for b in bodies {
        out.extend(b);
    }
    out
}

pub(crate) fn temp(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("craft-font-catalog-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub(crate) fn write(path: &Path, data: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

/// A Linux system under `root` with no fontconfig configuration and no other XDG folders.
pub(crate) fn linux_env(root: &Path) -> FontEnv {
    FontEnv {
        os: Os::Unix,
        root: root.to_path_buf(),
        home: Some(root.join("home")),
        xdg_data_dirs: Some(root.join("share").into_os_string()),
        ..Default::default()
    }
}

// Uses Unix paths, which Windows doesn't treat as absolute (#619).
#[cfg(unix)]
#[test]
fn fontconfig_dirs_follow_includes_prefixes_and_skip_the_rest() {
    let root = temp("conf");
    let etc = root.join("etc/fonts");
    write(
        &etc.join("fonts.conf"),
        r#"<?xml version="1.0"?>
<fontconfig>
  <!-- <dir>/commented/out</dir> -->
  <dir>/sys/fonts</dir>
  <dir prefix="xdg">fonts</dir>
  <dir>~/.fonts</dir>
  <cachedir>/var/cache/fontconfig</cachedir>
  <dir prefix="relative">local-fonts</dir>
  <dir salt="x">/a&amp;b/fonts</dir>
  <include ignore_missing="yes">conf.d</include>
  <include ignore_missing="yes">missing.conf</include>
  <include>fonts.conf</include>
</fontconfig>"#,
    );
    write(&etc.join("conf.d/60-remap.conf"), "<fontconfig><remap-dir as-path=\"/usr/share/fonts\">/remapped/fonts</remap-dir></fontconfig>");
    write(&etc.join("conf.d/README"), "<dir>/not/a/conf/file</dir>");
    write(&etc.join("conf.d/nodigit.conf"), "<fontconfig><dir>/no/digit</dir></fontconfig>");
    write(&etc.join("b.conf"), "<fontconfig><include>fonts.conf</include><dir>/unclosed");
    write(
        &root.join("home/.config/fontconfig/fonts.conf"),
        "<fontconfig><dir>/user/conf/fonts</dir><include>../../../etc/fonts/b.conf</include></fontconfig>",
    );
    let home = root.join("home");
    assert_eq!(
        fontconfig_dirs(&linux_env(&root)),
        vec![
            root.join("sys/fonts"),
            home.join(".local/share/fonts"),
            home.join(".fonts"),
            etc.join("local-fonts"),
            root.join("a&b/fonts"),
            root.join("remapped/fonts"),
            root.join("user/conf/fonts"),
        ]
    );
}

// Uses Unix paths, which Windows doesn't treat as absolute (#619).
#[cfg(unix)]
#[test]
fn a_parent_step_in_an_absolute_fontconfig_path_leaves_the_folder_before_it() {
    let root = temp("conf-parent");
    let _remove = RemoveOnDrop(root.clone());
    let etc = root.join("etc/fonts");
    write(
        &etc.join("fonts.conf"),
        "<fontconfig><dir>/opt/vendor/cache/../fonts</dir><include>/opt/conf/cache/../more.conf</include><dir>/../../above/fonts</dir></fontconfig>",
    );
    // The folder a dropped `..` would name exists, with a configuration of its own.
    write(&root.join("opt/conf/cache/more.conf"), "<fontconfig><dir>/wrong/fonts</dir></fontconfig>");
    write(&root.join("opt/conf/more.conf"), "<fontconfig><dir>/more/fonts</dir></fontconfig>");
    let mut env = linux_env(&root);
    assert_eq!(fontconfig_dirs(&env), [root.join("opt/vendor/fonts"), root.join("more/fonts"), root.join("above/fonts")]);
    // `XDG_DATA_DIRS` entries are under the root the same way.
    env.xdg_data_dirs = Some("/opt/data/lib/../share".into());
    assert!(font_dirs(&env).contains(&root.join("opt/data/share/fonts")), "{:?}", font_dirs(&env));
}

// The fontconfig search tests use Unix paths, which Windows doesn't treat as absolute (#619).
#[cfg(unix)]
#[test]
fn fontconfig_path_selects_the_first_existing_config_in_search_order() {
    let root = temp("config-search");
    let _remove = RemoveOnDrop(root.clone());
    let first = root.join("first");
    let second = root.join("second");
    write(&first.join("fonts.conf"), "<fontconfig><dir>/first/fonts</dir></fontconfig>");
    write(&second.join("fonts.conf"), "<fontconfig><dir>/second/fonts</dir></fontconfig>");
    let mut env = linux_env(&root);
    env.fontconfig_path = Some(std::env::join_paths([root.join("missing"), first.clone(), second.clone()]).unwrap());
    assert_eq!(fontconfig_dirs(&env), [root.join("first/fonts")]);
    env.fontconfig_path = Some(std::env::join_paths([second, first]).unwrap());
    assert_eq!(fontconfig_dirs(&env), [root.join("second/fonts")]);
    // An empty last item is ignored; an empty first or middle item names `/`, which a relative
    // file name reaches through its full path.
    write(&root.join("from-root.conf"), "<fontconfig><dir>/from-root/fonts</dir></fontconfig>");
    env.fontconfig_file = Some(root.strip_prefix("/").unwrap().join("from-root.conf"));
    let (missing, empty) = (root.join("missing"), Path::new(""));
    for (items, expected) in [
        ([missing.as_path(), empty].as_slice(), None),
        ([empty, missing.as_path()].as_slice(), Some("from-root/fonts")),
        ([missing.as_path(), empty, missing.as_path()].as_slice(), Some("from-root/fonts")),
    ] {
        env.fontconfig_path = Some(std::env::join_paths(items).unwrap());
        assert_eq!(fontconfig_dirs(&env), expected.map(|dir| root.join(dir)).into_iter().collect::<Vec<_>>(), "{items:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_relative_selected_config_uses_the_search_path_and_keeps_relative_includes() {
    let root = temp("selected-config");
    let _remove = RemoveOnDrop(root.clone());
    let config = root.join("config");
    write(&config.join("chosen.conf"), "<fontconfig><include>conf.d</include></fontconfig>");
    write(&config.join("conf.d/10-fonts.conf"), "<fontconfig><dir prefix=\"relative\">../../fonts</dir></fontconfig>");
    let mut env = linux_env(&root);
    env.fontconfig_path = Some(config.clone().into_os_string());
    env.fontconfig_file = Some(PathBuf::from("chosen.conf"));
    assert_eq!(fontconfig_dirs(&env), [config.join("conf.d/../../fonts")]);
}

#[cfg(unix)]
#[test]
fn an_absolute_selected_config_bypasses_the_search_path() {
    let root = temp("absolute-config");
    let _remove = RemoveOnDrop(root.clone());
    write(&root.join("search/fonts.conf"), "<fontconfig><dir>/wrong/fonts</dir></fontconfig>");
    write(&root.join("selected.conf"), "<fontconfig><dir>/selected/fonts</dir></fontconfig>");
    let mut env = linux_env(&root);
    env.fontconfig_path = Some(root.join("search").into_os_string());
    env.fontconfig_file = Some(root.join("selected.conf"));
    assert_eq!(fontconfig_dirs(&env), [root.join("selected/fonts")]);
    env.fontconfig_file = Some(root.join("missing.conf"));
    assert!(fontconfig_dirs(&env).is_empty(), "an explicit missing file does not pick another config");
}

#[cfg(unix)]
#[test]
fn configuration_search_falls_back_to_standard_folders() {
    let root = temp("default-config");
    let _remove = RemoveOnDrop(root.clone());
    let config = root.join("etc/fonts");
    write(&config.join("fonts.conf"), "<fontconfig><dir>/default/fonts</dir></fontconfig>");
    write(&config.join("selected.conf"), "<fontconfig><dir>/selected/fonts</dir></fontconfig>");
    let mut env = linux_env(&root);
    env.fontconfig_path = Some(root.join("missing").into_os_string());
    assert_eq!(fontconfig_dirs(&env), [root.join("default/fonts")]);
    env.fontconfig_file = Some(PathBuf::from("selected.conf"));
    assert_eq!(fontconfig_dirs(&env), [root.join("selected/fonts")]);
    env.fontconfig_path = None;
    assert_eq!(fontconfig_dirs(&env), [root.join("selected/fonts")]);
}

#[cfg(unix)]
#[test]
fn configuration_search_preserves_non_unicode_folder_names() {
    use std::os::unix::ffi::OsStrExt;
    let root = temp("non-unicode-config");
    let _remove = RemoveOnDrop(root.clone());
    // The folder a lossy conversion of the name would read instead.
    write(&root.join("config-\u{FFFD}/fonts.conf"), "<fontconfig><dir>/lossy/fonts</dir></fontconfig>");
    let config = root.join(std::ffi::OsStr::from_bytes(b"config-\xff"));
    let mut env = linux_env(&root);
    env.fontconfig_path = Some(config.clone().into_os_string());
    // Apple may reject this name with EILSEQ; the search must not read the lossy folder.
    match std::fs::create_dir(&config) {
        Ok(()) => {
            write(&config.join("fonts.conf"), "<fontconfig><dir>/configured/fonts</dir></fontconfig>");
            assert_eq!(fontconfig_dirs(&env), [root.join("configured/fonts")]);
        }
        Err(refused) if cfg!(target_vendor = "apple") && refused.raw_os_error() == Some(92) => {
            assert_eq!(fontconfig_dirs(&env), Vec::<PathBuf>::new());
        }
        Err(refused) => panic!("creating {config:?}: {refused}"),
    }
}

#[cfg(unix)]
#[test]
fn configuration_search_skips_unreadable_files() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp("unreadable-config");
    let _remove = RemoveOnDrop(root.clone());
    let first = root.join("first/fonts.conf");
    let second = root.join("second/fonts.conf");
    write(&first, "<fontconfig><dir>/unreadable/fonts</dir></fontconfig>");
    write(&second, "<fontconfig><dir>/readable/fonts</dir></fontconfig>");
    std::fs::set_permissions(&first, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::File::open(&first).is_ok() {
        eprintln!("skipped: this process can read mode-000 files");
        return;
    }
    let mut env = linux_env(&root);
    env.fontconfig_path = Some(std::env::join_paths([first.parent().unwrap(), second.parent().unwrap()]).unwrap());
    assert_eq!(fontconfig_dirs(&env), [root.join("readable/fonts")]);
    // Without FONTCONFIG_PATH: the standard folders, the unreadable system file is passed over.
    let system = root.join("etc/fonts/fonts.conf");
    let local = root.join("usr/local/etc/fonts/fonts.conf");
    write(&system, "<fontconfig><dir>/system/fonts</dir></fontconfig>");
    write(&local, "<fontconfig><dir>/local/fonts</dir></fontconfig>");
    std::fs::set_permissions(&system, std::fs::Permissions::from_mode(0o000)).unwrap();
    env.fontconfig_path = None;
    assert_eq!(fontconfig_dirs(&env), [root.join("local/fonts")]);
}

/// A Linux system with fonts in a system folder, the Flatpak host folder, the user's folder and
/// the font store, plus a collection, a lister's file without an extension, and files that aren't
/// fonts.
pub(crate) fn system(root: &Path) -> Arc<Catalog> {
    let sys = root.join("usr/share/fonts/test");
    write(&sys.join("TestSans-Regular.ttf"), font(&spec("Test Sans", "Regular", 400)));
    write(&sys.join("TestSans-Bold.ttf"), font(&spec("Test Sans", "Bold", 700)));
    write(&sys.join("TestSans-Italic.TTF"), font(&Spec { italic: true, ..spec("Test Sans", "Italic", 400) }));
    write(&sys.join("TestSans-Light.ttf"), font(&Spec { legacy: Some(("Test Sans Light", "Regular")), ..spec("Test Sans", "Light", 300) }));
    write(&sys.join("TestSans-Condensed.ttf"), font(&Spec { width: 3, ..spec("Test Sans", "Condensed", 400) }));
    write(&sys.join("Bitmap.ttf"), font(&Spec { outlines: false, ..spec("Bitmap Only", "Regular", 400) }));
    write(&sys.join("damaged.otf"), b"OTTO\0\x10garbage");
    write(&sys.join("notes.txt"), font(&spec("Not Scanned", "Regular", 400)));
    write(
        &root.join("run/host/fonts/HostSerif.ttc"),
        collection(&[font(&spec("Host Serif", "Regular", 400)), font(&spec("Host Serif", "Bold", 700))]),
    );
    write(
        &root.join("home/.local/share/fonts/Gothic.otf"),
        font(&Spec { legacy: Some(("Test Gothic W3", "Regular")), ja: Some("テストゴシック"), ..spec("Test Gothic", "W3", 300) }),
    );
    write(
        &root.join("home/.local/share/fonts/Variable.ttf"),
        font(&Spec { instances: vec![("Regular", 400.0), ("Thin", 100.0), ("Black", 900.0)], ..spec("Test Variable", "Regular", 400) }),
    );
    write(&root.join("home/.local/share/craft-fonts/Store/StoreFace.ttf"), font(&spec("Store Face", "Regular", 400)));
    write(&root.join("service/.hidden/f1"), font(&Spec { fs_type: 2, ..spec("Service Font", "Regular", 400) }));
    system_catalog(root)
}

/// Another catalog of the fonts [`system`] wrote.
pub(crate) fn system_catalog(root: &Path) -> Arc<Catalog> {
    let service = root.join("service/.hidden/f1");
    Arc::new(Catalog::new(linux_env(root)).with_font_service(false).with_lister(Arc::new(move || vec![service.clone()])))
}

#[test]
fn explicitly_listed_extensionless_font_survives_the_folder_walk() {
    let root = temp("listed-extensionless");
    let path = root.join("usr/share/fonts/test/no-extension");
    write(&path, font(&spec("Listed Extensionless", "Regular", 400)));
    let catalog = Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(move || vec![path.clone()]));
    assert_eq!(catalog.family("Listed Extensionless").as_deref(), Some("Listed Extensionless"));
}

#[test]
fn lookup_by_every_name_kind() {
    let root = temp("lookup");
    let cat = system(&root);
    let found = |name: &str, style: &str| cat.resolve(name, style).map(|(f, m)| (f.family, f.style, m));
    let exact = |family: &str, style: &str| Some((family.to_string(), style.to_string(), Match::Exact));
    let nearest = |family: &str, style: &str| Some((family.to_string(), style.to_string(), Match::NearestStyle));
    assert_eq!(found("TEST SANS", "bold"), exact("Test Sans", "Bold"));
    assert_eq!(found("Test Sans", ""), exact("Test Sans", "Regular"));
    // Nearest weight, italic differing costing more than any weight.
    assert_eq!(found("Test Sans", "Semibold"), nearest("Test Sans", "Bold"));
    assert_eq!(found("Test Sans", "Bold Italic"), nearest("Test Sans", "Italic"));
    assert_eq!(found("Test Sans", "Thin"), nearest("Test Sans", "Light"));
    // Equal weights: the nearest width.
    assert_eq!(found("Test Sans", "Book Condensed"), nearest("Test Sans", "Condensed"));
    // A legacy family with its legacy style, a localized family, full and PostScript names.
    assert_eq!(found("Test Sans Light", "Regular"), exact("Test Sans", "Light"));
    assert_eq!(found("Test Gothic W3", "Regular"), exact("Test Gothic", "W3"));
    assert_eq!(found("テストゴシック", "W3"), exact("Test Gothic", "W3"));
    assert_eq!(cat.family("testgothic"), Some("Test Gothic".into()));
    assert_eq!(found("Test Sans Bold", ""), exact("Test Sans", "Bold"));
    assert_eq!(found("TestSans-Bold", "Regular"), exact("Test Sans", "Bold"));
    assert_eq!(cat.by_postscript_name("TestSans-Italic").map(|f| f.style), Some("Italic".into()));
    // Named instances: by style, by their PostScript names, and the default instance names the face.
    let thin = cat.resolve("Test Variable", "Thin").unwrap().0;
    assert_eq!((thin.weight, thin.variations.clone()), (100.0, vec![(*b"wght", 100.0)]));
    assert_eq!(cat.by_postscript_name("TestVariable-Black").map(|f| f.weight), Some(900.0));
    assert_eq!(cat.styles("Test Variable").len(), 3);
    assert_eq!(found("Missing Family", "Regular"), None);
    assert_eq!(cat.by_postscript_name("Missing-Regular"), None);
}

#[test]
fn the_stores_face_wins_over_its_copy_in_the_os_folder() {
    // A Flatpak's store sits under ~/.var/app, which sorts after the host's ~/.local/share/fonts
    // the store copies its fonts into.
    let root = temp("store-copy");
    let bytes = font(&spec("Copied Sans", "Regular", 400));
    write(&root.join("home/.local/share/fonts/Craft/Copied Sans/CopiedSans-Regular.ttf"), &bytes);
    let store = root.join("home/.var/app/org.example.Fonts/data/craft-fonts");
    write(&store.join("Copied Sans/CopiedSans-Regular.ttf"), &bytes);
    let cat = Catalog::new(FontEnv { font_store: Some(store), ..linux_env(&root) }).with_font_service(false);
    cat.rescan();
    let styles = cat.styles("Copied Sans");
    assert_eq!(styles.len(), 1);
    assert_eq!(styles[0].source, Source::Store);
    assert_eq!(cat.scanned_faces().iter().filter(|f| f.family == "Copied Sans").count(), 2);
}

/// A font the font service names in a folder of the store too deep for the walk is the store's, whether the service names
/// the file or its folder. One beside the store is the system's.
#[test]
fn a_named_font_deep_in_the_store_is_the_stores() {
    let root = temp("store-deep");
    let _remove = RemoveOnDrop(root.clone());
    let store = root.join("home/.local/share/craft-fonts");
    let deep = (0..14).fold(store.clone(), |dir, _| dir.join("d"));
    let (file, folder, beside) = (deep.join("file/File.ttf"), deep.join("folder"), root.join("craft-fonts-beside/Beside.ttf"));
    write(&file, font(&spec("Deep File", "Regular", 400)));
    write(&folder.join("Folder.ttf"), font(&spec("Deep Folder", "Regular", 400)));
    write(&beside, font(&spec("Beside", "Regular", 400)));
    let in_store = [deep.join("file"), folder.clone()];
    let outside = root.join("craft-fonts-beside");
    let named = vec![file, folder, beside];
    let cat = Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(move || named.clone()));
    cat.rescan();
    // The folders that a check of the store alone compares.
    let compared = cat.store_folders().all;
    assert!(in_store.iter().all(|dir| compared.contains(dir)) && !compared.contains(&outside), "{compared:?}");
    for (family, source) in [("Deep File", Source::Store), ("Deep Folder", Source::Store), ("Beside", Source::System)] {
        assert_eq!(cat.styles(family).iter().map(|f| f.source).collect::<Vec<_>>(), [source], "{family}");
    }
}

/// A lister can name a font deep in the store by a link outside it. The font is the store's, and a check of the store
/// alone compares the folder that holds the font.
#[cfg(unix)]
#[test]
fn a_deep_store_font_named_by_a_link_is_the_stores() {
    let root = temp("store-deep-link");
    let _remove = RemoveOnDrop(root.clone());
    let deep = (0..14).fold(root.join("home/.local/share/craft-fonts"), |dir, _| dir.join("d"));
    write(&deep.join("Linked.ttf"), font(&spec("Linked Sans", "Regular", 400)));
    let link = root.join("links/Link.ttf");
    std::fs::create_dir_all(root.join("links")).unwrap();
    std::os::unix::fs::symlink(deep.join("Linked.ttf"), &link).unwrap();
    let cat = Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(move || vec![link.clone()]));
    cat.rescan();
    assert_eq!(cat.styles("Linked Sans")[0].source, Source::Store);
    let real = std::fs::canonicalize(&deep).unwrap();
    for compared in [cat.store_folders().all, cat.watched_folders().all] {
        assert!(compared.contains(&real), "{compared:?}");
    }
}

/// A font of the store that the walk of a system or app folder finds first is the store's when a lister names the file or
/// its folder. One that no lister names keeps the source of the folder.
#[test]
fn a_named_store_font_that_another_folders_walk_found_is_the_stores() {
    let root = temp("store-walked");
    let _remove = RemoveOnDrop(root.clone());
    let in_system = root.join("home/.local/share/fonts/craft-fonts");
    let beside_system = root.join("home/.local/share/craft-fonts");
    let deep = (0..14).fold(beside_system.clone(), |dir, _| dir.join("d"));
    for (store, folder, found_as) in [(&in_system, &in_system.join("made"), Source::System), (&beside_system, &deep, Source::App)] {
        write(&folder.join("File.ttf"), font(&spec("Named File", "Regular", 400)));
        write(&folder.join("folder/Folder.ttf"), font(&spec("Named Folder", "Regular", 400)));
        write(&folder.join("Other.ttf"), font(&spec("Not Named", "Regular", 400)));
        let env = || FontEnv { font_store: Some(store.clone()), ..linux_env(&root) };
        let sources = |named: Vec<PathBuf>| {
            let cat = Catalog::new(env()).with_font_service(false).with_lister(Arc::new(move || named.clone()));
            cat.set_app_dirs(if found_as == Source::App { vec![folder.clone()] } else { vec![] });
            cat.rescan();
            ["Named File", "Named Folder", "Not Named"].map(|family| cat.styles(family).iter().map(|f| f.source).collect::<Vec<_>>())
        };
        assert_eq!(sources(vec![]), [[found_as], [found_as], [found_as]]);
        let named = vec![folder.join("File.ttf"), folder.join("folder")];
        assert_eq!(sources(named), [[Source::Store], [Source::Store], [found_as]]);
        std::fs::remove_dir_all(store).unwrap();
    }
}

/// The store's manifest also tells which build is listed when the fonts were found through a link to the store, or when
/// the manifest names their folder by a link in the store. This holds on a system whose paths ignore case too.
#[cfg(unix)]
#[test]
fn the_stores_manifest_lists_named_fonts_found_through_a_link() {
    let root = temp("store-builds-link");
    let _remove = RemoveOnDrop(root.clone());
    let store = root.join("store");
    let bytes = font(&spec("Made Sans", "Regular", 400));
    let files = ["Made-1.ttf", "Made-2.ttf"].map(|name| store.join("Own-App").join(name));
    for file in &files {
        write(file, &bytes);
    }
    std::os::unix::fs::symlink(store.join("Own-App"), store.join("alias")).unwrap();
    for os in [Os::Unix, Os::Windows] {
        let env = FontEnv { os, font_store: Some(store.clone()), local_app_data: Some(root.join("local")), ..linux_env(&root) };
        let fonts = if os == Os::Windows { root.join("local").join("Microsoft\\Windows\\Fonts") } else { root.join("home/.local/share/fonts") };
        std::fs::create_dir_all(&fonts).unwrap();
        std::os::unix::fs::symlink(&store, fonts.join("link")).unwrap();
        let named = files.to_vec();
        let cat = Catalog::new(env).with_font_service(false).with_lister(Arc::new(move || named.clone()));
        for (dir, listed) in [("Own-App", "Made-2.ttf"), ("Own-App", "Made-1.ttf"), ("alias", "Made-2.ttf"), ("alias", "Made-1.ttf")] {
            let manifest = format!(r#"{{"version":1,"families":[{{"dir":"{dir}","files":[{{"name":"{listed}"}}]}}]}}"#);
            write(&store.join("manifest.json"), manifest);
            cat.rescan();
            let styles: Vec<_> = cat.styles("Made Sans").iter().map(|f| (f.path.clone(), f.source)).collect();
            assert_eq!(styles, [(Some(fonts.join("link/Own-App").join(listed)), Source::Store)], "{os:?} {dir}");
        }
    }
}

/// An unchanged file that a rescan finds as another source's has the new source in the catalog.
#[test]
fn a_rescan_shows_the_new_source_of_an_unchanged_font() {
    let root = temp("source-change");
    let _remove = RemoveOnDrop(root.clone());
    let deep = (0..14).fold(root.join("home/.local/share/craft-fonts"), |dir, _| dir.join("d"));
    let file = deep.join("Moved.ttf");
    write(&file, font(&spec("Moved Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![deep]);
    cat.rescan();
    assert_eq!(cat.styles("Moved Sans")[0].source, Source::App);
    cat.set_app_dirs(Vec::new());
    let cat = cat.with_lister(Arc::new(move || vec![file.clone()]));
    cat.rescan();
    assert_eq!(cat.styles("Moved Sans")[0].source, Source::Store);
}

#[test]
fn the_build_the_stores_manifest_lists_wins_over_one_left_beside_it() {
    let root = temp("store-builds");
    let store = root.join("home/.local/share/craft-fonts");
    let bytes = font(&spec("Made Sans", "Regular", 400));
    for name in ["Made-1.ttf", "Made-2.ttf"] {
        write(&store.join("own-app-made").join(name), &bytes);
    }
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    // Whichever sorts first, and also when only the manifest changed since the last scan.
    for listed in ["Made-2.ttf", "Made-1.ttf", "Made-2.ttf"] {
        let manifest = format!(r#"{{"version":1,"families":[{{"dir":"own-app-made","files":[{{"name":"{listed}"}}]}}]}}"#);
        write(&store.join("manifest.json"), manifest);
        cat.rescan();
        let styles = cat.styles("Made Sans");
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].path, Some(store.join("own-app-made").join(listed)));
        assert_eq!(cat.versions(&styles[0]).len(), 2);
    }
}

#[test]
fn installed_and_removed_fonts_are_seen_without_a_restart() {
    let root = temp("rescan");
    let cat = system(&root);
    assert!(!cat.installed_fonts_changed());
    assert!(cat.family("Test Sans").is_some());
    let generation = cat.generation();
    assert!(!cat.installed_fonts_changed());
    let (tx, rx) = mpsc::channel();
    let _watch = cat.watch(Duration::from_millis(20), move |c| {
        let _ = tx.send((c.family("New Face"), c.family("Later")));
    });
    write(&root.join("usr/share/fonts/test/new/NewFace.otf"), font(&spec("New Face", "Regular", 400)));
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), (Some("New Face".into()), None));
    assert!(cat.generation() > generation);
    // A font store install, then a removal.
    write(&root.join("home/.local/share/craft-fonts/Later.ttf"), font(&spec("Later", "Regular", 400)));
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), (Some("New Face".into()), Some("Later".into())));
    assert_eq!(cat.styles("Later")[0].source, Source::Store);
    std::fs::remove_file(root.join("usr/share/fonts/test/new/NewFace.otf")).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), (None, Some("Later".into())));
}

/// On Windows a font registered from a folder no scan has read is a change, also for an app that lists the font
/// service's files itself and turns the service off; with the registry off it is not read.
#[test]
fn a_font_registered_outside_the_scanned_folders_is_a_change_with_the_font_service_off() {
    let root = temp("registered");
    let file = root.join("elsewhere/Registered.ttf");
    write(&file, font(&spec("Registered Sans", "Regular", 400)));
    let catalog = |registry: bool| Catalog::new(FontEnv { os: Os::Windows, ..linux_env(&root) }).with_font_service(false).with_registry(registry);
    crate::registry::REGISTERED.set(Some(Vec::new()));
    let (on, off) = (catalog(true), catalog(false));
    on.rescan();
    off.rescan();
    assert!(!on.installed_fonts_changed());
    crate::registry::REGISTERED.set(Some(vec![file.clone()]));
    assert!(on.installed_fonts_changed(), "a font registered since the scan");
    assert!(!off.installed_fonts_changed(), "with the registry off its list is not compared");
    on.rescan();
    off.rescan();
    assert_eq!(on.family("registered sans").as_deref(), Some("Registered Sans"));
    assert!(!on.installed_fonts_changed());
    assert_eq!(off.family("registered sans"), None, "with the registry off its fonts are not read");
    crate::registry::REGISTERED.set(None);
}

#[test]
fn metric_candidates_leave_catalog_matching_explicit() {
    let root = temp("metric-opt-in");
    let fonts = root.join("usr/share/fonts/test");
    write(&fonts.join("Substitute-Regular.ttf"), font(&spec("Liberation Sans", "Regular", 400)));
    write(&fonts.join("Substitute-Bold.ttf"), font(&spec("Liberation Sans", "Bold", 700)));
    let catalog = Catalog::new(linux_env(&root)).with_font_service(false);
    catalog.rescan();

    assert!(catalog.resolve("Arial", "Bold").is_none());
    let replacement = metric_family_candidates("  aRiAl  ").iter().find_map(|name| catalog.resolve(name, "Bold"));
    let (face, matched) = replacement.expect("explicit lookup finds the installed replacement");
    assert_eq!(face.weight, 700.0);
    assert_eq!(matched, Match::Exact);
    assert!(catalog.resolve("Arial", "Bold").is_none());
}

#[test]
fn a_rescan_with_no_changes_keeps_the_generation() {
    let root = temp("rescan-same");
    write(&root.join("home/.local/share/fonts/Same-Regular.ttf"), font(&spec("Same", "Regular", 400)));
    write(&root.join("home/.local/share/fonts/README"), "a file that is not a font");
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    let generation = cat.generation();
    assert_eq!(cat.families().as_ref(), ["Same"]);
    cat.rescan();
    assert_eq!(cat.generation(), generation, "nothing changed, so the catalog keeps its generation");
    write(&root.join("home/.local/share/fonts/Other-Regular.ttf"), font(&spec("Other", "Regular", 400)));
    cat.rescan();
    assert!(cat.generation() > generation, "a new font file publishes a new generation");
}

/// A scan of many files reads them on several threads: each face still belongs to the file it was read from, with files
/// that aren't fonts between them, and a rescan reads only what changed.
#[test]
fn a_scan_of_many_files_gives_each_file_its_own_faces() {
    let root = temp("many");
    let dir = root.join("home/.local/share/fonts");
    let file = |i: usize| dir.join(format!("F{i:03}.ttf"));
    for i in 0..300 {
        match i % 10 {
            3 => write(&file(i), b"not a font"),
            7 => write(&dir.join(format!("F{i:03}.txt")), font(&spec("Text", "Regular", 400))),
            _ => write(&file(i), font(&spec(format!("Family {i:03}").leak(), "Regular", 400))),
        }
    }
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    let faces = cat.scanned_faces();
    assert_eq!(faces.len(), 240);
    for face in &faces {
        let number = face.family.strip_prefix("Family ").unwrap();
        assert_eq!(face.path.as_deref(), Some(dir.join(format!("F{number}.ttf")).as_path()));
    }

    write(&file(5), font(&spec("Changed", "Regular", 400)));
    std::fs::remove_file(file(6)).unwrap();
    cat.rescan();
    let families: HashSet<String> = cat.scanned_faces().into_iter().map(|f| f.family).collect();
    assert_eq!(families.len(), 239);
    assert!(families.contains("Changed") && !families.contains("Family 005") && !families.contains("Family 006"));
}

/// A scan with fewer file handles left than it has threads still reads every font. It runs in a process of its own,
/// whose handles it can use up.
#[cfg(target_os = "linux")]
#[test]
fn a_scan_that_runs_out_of_file_handles_still_reads_every_font() {
    const CHILD: &str = "CRAFT_FONT_CATALOG_FEW_HANDLES";
    if std::env::var_os(CHILD).is_none() {
        let name = "tests::a_scan_that_runs_out_of_file_handles_still_reads_every_font";
        let child = std::process::Command::new("sh")
            .args(["-c", "ulimit -n 128 && exec \"$0\" --exact \"$1\" --nocapture"])
            .arg(std::env::current_exe().unwrap())
            .arg(name)
            .env(CHILD, "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&child.stderr));
        return;
    }
    let root = temp("few-handles");
    let _remove = RemoveOnDrop(root.clone());
    for i in 0..600 {
        write(&root.join(format!("home/.local/share/fonts/F{i:03}.ttf")), font(&spec(format!("Family {i:03}").leak(), "Regular", 400)));
    }
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let mut held: Vec<_> = std::iter::from_fn(|| std::fs::File::open("/dev/null").ok()).collect();
    held.truncate(held.len() - 3);
    cat.rescan();
    drop(held);
    assert_eq!(cat.scanned_faces().len(), 600);
}

/// A font that can't be opened is tried again by every rescan, though its size and modification time stay the same, and
/// changes nothing until it opens.
#[cfg(unix)]
#[test]
fn a_font_that_could_not_be_opened_is_read_once_it_can_be() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp("unopened");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/F.ttf");
    write(&file, font(&spec("Family", "Regular", 400)));
    let mode = |mode| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o000);
    if std::fs::File::open(&file).is_ok() {
        eprintln!("skipped: this process can read mode-000 files");
        return;
    }
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    assert!(cat.scanned_faces().is_empty());
    let generation = cat.generation();
    cat.rescan();
    assert_eq!(cat.generation(), generation, "a second failure changes nothing");

    mode(0o644);
    cat.rescan();
    assert_eq!(cat.scanned_faces().len(), 1);
    let generation = cat.generation();
    cat.rescan();
    assert_eq!(cat.generation(), generation, "read once");
}

/// Has the system fail to read the file at `path` at `places`; an empty range lets it be read again.
fn fail_reads(path: &Path, places: Range<u64>) {
    let mut failing = crate::scan::FAILING_FILES.lock().unwrap();
    failing.retain(|(file, _)| file != path);
    failing.push((path.to_path_buf(), places));
}

/// A font file that opens but that the system fails to read is read again by every rescan, though its size and
/// modification time stay the same. It keeps the faces its reads gave meanwhile, and a read that gives no more changes
/// nothing.
#[test]
fn a_font_whose_read_failed_is_read_again_until_it_is_whole() {
    let root = temp("read-failed");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/Both.ttc");
    let (one, two) = (font(&spec("One", "Regular", 400)), font(&spec("Two", "Regular", 400)));
    // The collection's header takes 20 bytes.
    let second = (20 + one.len()) as u64;
    write(&file, collection(&[one, two]));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let reads = || crate::scan::FILES_READ.lock().unwrap().iter().filter(|path| **path == file).count();
    // Rescans with the file failing at `places`: its families then, whether that changed the catalog, and how many times
    // the file was read.
    let rescan = |places: Range<u64>| {
        fail_reads(&file, places);
        let (generation, before) = (cat.generation(), reads());
        cat.rescan();
        let families: Vec<String> = cat.scanned_faces().into_iter().map(|face| face.family).collect();
        (families.join(" "), cat.generation() != generation, reads() - before)
    };
    assert_eq!(rescan(0..u64::MAX), (String::new(), true, 1));
    assert_eq!(rescan(0..u64::MAX), (String::new(), false, 1), "a second failure changes nothing");
    assert_eq!(rescan(second..u64::MAX), ("One".into(), true, 1), "the part that can be read");
    assert_eq!(rescan(second..u64::MAX), ("One".into(), false, 1), "nothing more of it");
    assert_eq!(rescan(0..u64::MAX), ("One".into(), false, 1), "a worse read of the same file takes no face away");
    assert_eq!(rescan(20..second), ("One Two".into(), true, 1), "the other part joins it");
    assert_eq!(rescan(0..0), ("One Two".into(), false, 1), "a whole read that gives the same faces changes nothing");
    assert_eq!(rescan(0..0), ("One Two".into(), false, 0), "read whole, it is not read again");
}

/// A family that was loaded while its file couldn't be opened loads again after a scan that leaves the catalog's
/// generation as it is, whether that scan reads the file whole or fails at the same part as before.
#[test]
fn a_family_loaded_without_its_file_loads_again_after_a_rescan() {
    let root = temp("read-failed-load");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/Both.ttc");
    let (one, two) = (font(&spec("One", "Regular", 400)), font(&spec("Two", "Regular", 400)));
    let second = (20 + one.len()) as u64;
    write(&file, collection(&[one, two]));
    for later in [0..0, 20..second] {
        let cat = Catalog::new(linux_env(&root)).with_font_service(false);
        // Each scan reads another of the two fonts.
        for places in [second..u64::MAX, 20..second] {
            fail_reads(&file, places);
            cat.rescan();
        }
        assert_eq!(&*cat.families(), ["One", "Two"]);
        let generation = cat.generation();

        let away = root.join("away.ttc");
        std::fs::rename(&file, &away).unwrap();
        assert!(cat.load_family("Two").is_empty());
        std::fs::rename(&away, &file).unwrap();
        fail_reads(&file, later.clone());
        cat.rescan();
        assert_eq!(cat.generation(), generation);
        let two = cat.load_family("Two");
        assert_eq!(two.len(), 1, "{later:?}");
        cat.rescan();
        assert!(Arc::ptr_eq(&two, &cat.load_family("Two")), "a family loaded whole stays: {later:?}");
    }
}

/// A font read without one of its tables takes what that table says from a later read, also from one that fails at
/// another font of the file.
#[test]
fn a_font_read_without_a_table_gets_it_from_a_later_read() {
    let root = temp("table-read-failed");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/Both.ttc");
    // Without its `OS/2` table the style names the weight: 400.
    let (one, two) = (font(&spec("One", "Regular", 700)), font(&spec("Two", "Regular", 500)));
    let record = one[12..].as_chunks::<16>().0.iter().find(|record| record.starts_with(b"OS/2")).unwrap();
    let os2 = 20 + u64::from(u32::from_be_bytes(record[8..12].try_into().unwrap()));
    let second = (20 + one.len()) as u64;
    write(&file, collection(&[one, two]));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let weights = |places: Range<u64>| {
        fail_reads(&file, places);
        cat.rescan();
        cat.scanned_faces().into_iter().map(|face| (face.family, face.weight)).collect::<Vec<_>>()
    };
    assert_eq!(weights(os2..os2 + 1), [("One".into(), 400.0), ("Two".into(), 500.0)]);
    assert_eq!(weights(second..u64::MAX), [("One".into(), 700.0), ("Two".into(), 500.0)]);
    assert_eq!(weights(os2..os2 + 1), [("One".into(), 700.0), ("Two".into(), 500.0)], "a worse read takes nothing away");
}

/// Two reads that each fail at another table of a font give together what a whole read gives.
#[test]
fn reads_without_different_tables_of_a_font_join() {
    let root = temp("table-reads-join");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/One.ttf");
    let one = font(&Spec { instances: vec![("Heavy", 900.0)], fs_type: 8, ..spec("One", "Regular", 700) });
    write(&file, &one);
    let table = |tag: &[u8]| {
        let record = one[12..].as_chunks::<16>().0.iter().find(|record| record.starts_with(tag)).unwrap();
        let start = u64::from(u32::from_be_bytes(record[8..12].try_into().unwrap()));
        start..start + 1
    };
    let (os2, fvar) = (table(b"OS/2"), table(b"fvar"));
    for (first, second) in [(os2.clone(), fvar.clone()), (fvar, os2)] {
        let cat = Catalog::new(linux_env(&root)).with_font_service(false);
        let faces = |places: Range<u64>| {
            fail_reads(&file, places);
            cat.rescan();
            cat.scanned_faces().into_iter().map(|face| (face.style, face.fs_type)).collect::<Vec<_>>()
        };
        let whole = [("Regular".to_owned(), 8), ("Heavy".to_owned(), 8)];
        assert_ne!(faces(first.clone()), whole, "{first:?}");
        let generation = cat.generation();
        assert_eq!(faces(second.clone()), whole, "{first:?}, then {second:?}");
        assert_eq!(cat.changes_since(generation).changed, ["One"]);
        let generation = cat.generation();
        assert_eq!(faces(first), whole, "a worse read takes nothing away");
        assert_eq!(faces(0..0), whole);
        assert_eq!(cat.generation(), generation, "a whole read adds nothing");
    }
}

/// What a font read without a table says after a later read is a change of its family, also when its names, weight and
/// width stay as they were.
#[test]
fn a_family_is_changed_when_a_later_read_gives_a_missing_table() {
    let root = temp("table-read-changes");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/Both.ttc");
    let one = font(&Spec { fs_type: 8, ..spec("One", "Regular", 400) });
    let record = one[12..].as_chunks::<16>().0.iter().find(|record| record.starts_with(b"OS/2")).unwrap();
    let os2 = 20 + u64::from(u32::from_be_bytes(record[8..12].try_into().unwrap()));
    let second = (20 + one.len()) as u64;
    write(&file, collection(&[one, font(&spec("Two", "Regular", 400))]));
    // The later read is whole, or fails at the other font.
    for places in [0..0, second..u64::MAX] {
        let cat = Catalog::new(linux_env(&root)).with_font_service(false);
        let fs_type = || cat.styles("One")[0].fs_type;
        fail_reads(&file, os2..os2 + 1);
        cat.rescan();
        assert_eq!(fs_type(), 0);
        let generation = cat.generation();
        fail_reads(&file, places.clone());
        cat.rescan();
        assert_eq!(fs_type(), 8);
        assert_eq!(cat.changes_since(generation).changed, ["One"], "{places:?}");
    }
}

/// A partial read of a file that changes meanwhile doesn't join the faces an earlier one gave of the old file.
#[test]
fn a_partial_read_of_a_changed_file_does_not_join_the_old_faces() {
    let root = temp("read-failed-changed");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/Both.ttc");
    let both = |one, two| collection(&[font(&spec(one, "Regular", 400)), font(&spec(two, "Regular", 400))]);
    let second = (20 + font(&spec("One", "Regular", 400)).len()) as u64;
    write(&file, both("One", "Two"));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    fail_reads(&file, second..u64::MAX);
    cat.rescan();
    assert_eq!(&*cat.families(), ["One"]);

    // The next scan has looked at the file when it changes, and can't read its first font.
    fail_reads(&file, 20..second);
    let (changing, bytes) = (file.clone(), both("Six", "Ten"));
    crate::saved::AFTER_LOOK.set(Some(Box::new(move || rewrite_in_place(&changing, &bytes, Duration::from_secs(2)))));
    cat.rescan();
    assert!(crate::saved::AFTER_LOOK.take().is_none(), "the scan ran the change");
    assert_eq!(&*cat.families(), ["Ten"]);
    fail_reads(&file, 0..0);
    cat.rescan();
    assert_eq!(&*cat.families(), ["Six", "Ten"]);
}

/// A read that gives no face of a file that changes meanwhile doesn't keep the faces an earlier one gave of the old file.
#[test]
fn a_read_without_faces_of_a_changed_file_does_not_keep_the_old_ones() {
    let root = temp("read-nothing-changed");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/Both.ttc");
    let both = |one, two| collection(&[font(&spec(one, "Regular", 400)), font(&spec(two, "Regular", 400))]);
    let second = (20 + font(&spec("One", "Regular", 400)).len()) as u64;
    write(&file, both("One", "Two"));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    fail_reads(&file, second..u64::MAX);
    cat.rescan();
    assert_eq!(&*cat.families(), ["One"]);

    // The next scan has looked at the file when it changes, and can read nothing of it.
    fail_reads(&file, 0..u64::MAX);
    let (changing, bytes) = (file.clone(), both("Six", "Ten"));
    crate::saved::AFTER_LOOK.set(Some(Box::new(move || rewrite_in_place(&changing, &bytes, Duration::from_secs(2)))));
    cat.rescan();
    assert!(crate::saved::AFTER_LOOK.take().is_none(), "the scan ran the change");
    assert!(cat.scanned_faces().is_empty());
    fail_reads(&file, 0..0);
    cat.rescan();
    assert_eq!(&*cat.families(), ["Six", "Ten"]);
}

/// A scan that reads another file than the one it looked at, without a face, doesn't take the first one for a file
/// without fonts when that one is back.
#[test]
fn a_font_that_comes_back_after_a_read_without_faces_is_read_again() {
    let root = temp("read-another-file");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("home/.local/share/fonts/One.ttf");
    let away = root.join("away.ttf");
    write(&file, font(&spec("One", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let (from, to) = (file.clone(), away.clone());
    crate::saved::AFTER_LOOK.set(Some(Box::new(move || {
        std::fs::rename(&from, to).unwrap();
        write(&from, [0; 64]);
    })));
    cat.rescan();
    assert!(crate::saved::AFTER_LOOK.take().is_none(), "the scan ran the change");
    assert!(cat.scanned_faces().is_empty());

    std::fs::remove_file(&file).unwrap();
    std::fs::rename(&away, &file).unwrap();
    cat.rescan();
    assert_eq!(&*cat.families(), ["One"]);
}

/// A file with no data whose resource fork can't be looked at isn't taken for a file without fonts.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_suitcase_whose_fork_could_not_be_looked_at_is_read_once_it_can_be() {
    let root = temp("suitcase-fork-failed");
    let _remove = RemoveOnDrop(root.clone());
    let dir = root.join("home/.local/share/fonts");
    // With a font's name it is opened whatever its fork is; without one the fork tells whether it is a font.
    let files = [("Case.ttf", "Named"), ("Case", "Plain")];
    let fork = |name: &str| dir.join(format!("{name}.fork"));
    for (name, _) in files {
        write(&dir.join(name), b"");
        // A link that leads to itself: looking at it is an error other than there being no file.
        std::os::unix::fs::symlink(fork(name), fork(name)).unwrap();
    }
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    assert!(cat.scanned_faces().is_empty());
    let generation = cat.generation();
    cat.rescan();
    assert_eq!(cat.generation(), generation, "a second failure changes nothing");

    for (name, family) in files {
        std::fs::remove_file(fork(name)).unwrap();
        write(&fork(name), crate::suitcase::tests::fork_of(&[font(&spec(family, "Regular", 400))]));
    }
    cat.rescan();
    assert_eq!(&*cat.families(), ["Named", "Plain"]);
}

/// A file the system fails to read is an error of its own when it is added, and keeps the faces it has when it was saved
/// again since.
#[test]
fn an_added_font_whose_read_fails_is_not_taken_for_a_damaged_one() {
    let root = temp("added-read-failed");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("elsewhere/Both.ttc");
    let both = |one, two| collection(&[font(&spec(one, "Regular", 400)), font(&spec(two, "Regular", 400))]);
    write(&file, both("One", "Two"));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    // From the second font on.
    let second = |one| (20 + font(&spec(one, "Regular", 400)).len()) as u64..u64::MAX;
    for places in [0..u64::MAX, second("One")] {
        fail_reads(&file, places.clone());
        let added = cat.add_file(&file, Source::Document, &Limits::default());
        assert!(matches!(added, Err(FontFileError::Io(_))), "{places:?}");
    }
    assert!(cat.families().is_empty());
    fail_reads(&file, 0..0);
    assert_eq!(cat.add_file(&file, Source::Document, &Limits::default()).unwrap().len(), 2);

    rewrite_in_place(&file, &both("Three", "Four"), Duration::from_secs(2));
    fail_reads(&file, second("Three"));
    cat.rescan();
    assert_eq!(&*cat.families(), ["One", "Two"], "a part of the new file can't be read");
    fail_reads(&file, 0..0);
    cat.rescan();
    assert_eq!(&*cat.families(), ["Four", "Three"]);
}

/// Overwrites the file at `path` in place (same file, no rename), as a font editor exporting over the same name does,
/// and moves its modification time `later` past the old one.
pub(crate) fn rewrite_in_place(path: &Path, data: &[u8], later: Duration) {
    use std::io::Write as _;
    let before = std::fs::metadata(path).unwrap().modified().unwrap();
    let mut file = std::fs::OpenOptions::new().write(true).truncate(true).open(path).unwrap();
    file.write_all(data).unwrap();
    file.set_modified(before + later).unwrap();
}

#[test]
fn a_font_saved_again_in_place_is_a_change_and_loads_its_new_bytes() {
    let root = temp("in-place");
    let picked = root.join("picked");
    let file = picked.join("Draft-Regular.ttf");
    write(&file, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked.clone()]);
    cat.rescan();
    let generation = cat.generation();
    let old = cat.load_family("Draft Sans");
    assert_eq!(old.len(), 1);
    assert!(!cat.installed_fonts_changed());

    // The same names and the same size: only the bytes and the modification time differ.
    let new = font(&Spec { fs_type: 8, ..spec("Draft Sans", "Regular", 400) });
    assert_eq!(new.len(), old[0].data.bytes.len());
    assert_ne!(&new[..], &old[0].data.bytes[..]);
    let folder = std::fs::metadata(&picked).unwrap().modified().unwrap();
    rewrite_in_place(&file, &new, Duration::from_secs(2));
    assert_eq!(std::fs::metadata(&picked).unwrap().modified().unwrap(), folder, "the folder's time stays as it was");

    assert!(cat.installed_fonts_changed(), "a font file saved again in place is a change");
    assert!(cat.rescan_if_changed());
    assert_eq!(cat.changes_since(generation).changed, ["Draft Sans"]);
    assert!(!cat.installed_fonts_changed());
    // The old faces are still held, as a document's text keeps them; the new load reads the file again.
    let again = cat.load_family("Draft Sans");
    assert_eq!(&again[0].data.bytes[..], &new[..]);
    assert_eq!(old[0].info.fs_type, 0);
    assert_eq!(again[0].info.fs_type, 8);
}

#[test]
fn a_font_file_read_while_it_was_being_written_is_read_again_once_finished() {
    let root = temp("half-written");
    let picked = root.join("picked");
    let file = picked.join("Draft-Bold.otf");
    write(&file, b"OTTO\0\x10");
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked]);
    cat.rescan();
    assert_eq!(cat.family("Draft Bold Sans"), None);
    rewrite_in_place(&file, &font(&spec("Draft Bold Sans", "Bold", 700)), Duration::from_secs(2));
    assert!(cat.rescan_if_changed(), "the finished file is a change");
    assert_eq!(cat.family("Draft Bold Sans").as_deref(), Some("Draft Bold Sans"));
}

/// A face added from a file wins over the scanned face of the same file, so the family's signature follows the added
/// face: saving the file again in place still lists the family as changed.
#[test]
fn a_font_file_added_over_its_scanned_copy_and_saved_again_is_a_change() {
    let root = temp("in-place-added");
    let picked = root.join("picked");
    let file = picked.join("Draft-Regular.ttf");
    write(&file, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked]);
    cat.rescan();
    cat.add_file(&file, Source::Document, &Limits::default()).unwrap();
    assert_eq!(cat.styles("Draft Sans")[0].source, Source::Document);
    let generation = cat.generation();

    let new = font(&Spec { fs_type: 8, ..spec("Draft Sans", "Regular", 400) });
    rewrite_in_place(&file, &new, Duration::from_secs(2));
    assert!(cat.rescan_if_changed());
    assert_eq!(cat.changes_since(generation).changed, ["Draft Sans"], "the added face's file was saved again");
    let again = cat.load_family("Draft Sans");
    assert_eq!(again[0].info.source, Source::Document);
    assert_eq!(again[0].info.fs_type, 8, "the added face was read again");
    assert_eq!(&again[0].data.bytes[..], &new[..]);
}

/// A scan reads again a font file added from outside the scanned folders once it was saved again, so its faces match
/// the new bytes; until then the faces loaded from the old bytes stay as they were.
#[test]
fn a_rescan_reads_again_an_added_font_file_saved_since() {
    let root = temp("in-place-added-outside");
    let file = root.join("elsewhere/Draft-Regular.ttf");
    write(&file, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    cat.add_file(&file, Source::Document, &Limits::default()).unwrap();
    let old = cat.load_family("Draft Sans");
    let generation = cat.generation();
    cat.rescan();
    assert_eq!(cat.generation(), generation, "nothing changed");

    let new = font(&Spec { fs_type: 8, ..spec("Draft Sans", "Regular", 400) });
    rewrite_in_place(&file, &new, Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.changes_since(generation).changed, ["Draft Sans"]);
    let again = cat.load_family("Draft Sans");
    assert_eq!((old[0].info.fs_type, again[0].info.fs_type), (0, 8));
    assert_eq!(&again[0].data.bytes[..], &new[..]);
    assert_eq!(cat.styles("Draft Sans").len(), 1, "the old face was replaced, not kept beside the new one");

    // A file that holds no font now (one being written) keeps its faces until it does.
    let generation = cat.generation();
    rewrite_in_place(&file, b"OTTO\0\x10", Duration::from_secs(4));
    cat.rescan();
    assert_eq!(cat.generation(), generation);
    assert_eq!(cat.styles("Draft Sans")[0].fs_type, 8);
}

/// An added collection read again while one of its fonts couldn't be read gets that font back once the file is
/// complete: a scan keeps as many fonts as the file was added with, not as many as it holds now.
#[test]
fn an_added_collection_gets_back_a_font_a_partial_save_left_out() {
    let root = temp("in-place-added-collection");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("elsewhere/Draft.ttc");
    let sans = font(&spec("Draft Sans", "Regular", 400));
    let serif = font(&spec("Draft Serif", "Regular", 400));
    write(&file, collection(&[sans.clone(), serif.clone()]));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    cat.add_file(&file, Source::Document, &Limits::default()).unwrap();
    assert!(cat.family("Draft Serif").is_some());

    let unreadable = font(&Spec { outlines: false, ..spec("Draft Serif", "Regular", 400) });
    rewrite_in_place(&file, &collection(&[sans.clone(), unreadable]), Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.family("Draft Serif"), None, "the font the partial save left out is gone");

    rewrite_in_place(&file, &collection(&[sans, serif]), Duration::from_secs(4));
    cat.rescan();
    assert_eq!(cat.family("Draft Serif").as_deref(), Some("Draft Serif"), "the completed file's second font is back");
}

/// A scan that reads an added file again keeps it within the limits it was added with: a file saved again with named
/// instances does not take the added faces past [`Limits::max_added_faces`], and a file now larger than
/// [`Limits::max_file_bytes`] keeps its faces.
#[test]
fn an_added_font_file_read_again_keeps_the_limits_it_was_added_with() {
    let root = temp("in-place-added-limits");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("elsewhere/Draft-Regular.ttf");
    let plain = font(&spec("Draft Sans", "Regular", 400));
    write(&file, &plain);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    let limits = Limits { max_added_faces: 1, max_file_bytes: plain.len() as u64 + 4096, ..Limits::default() };
    cat.add_file(&file, Source::Document, &limits).unwrap();

    let variable = font(&Spec { fs_type: 8, instances: vec![("Thin", 100.0), ("Black", 900.0)], ..spec("Draft Sans", "Regular", 400) });
    rewrite_in_place(&file, &variable, Duration::from_secs(2));
    assert!(read_faces(&file, Source::Document).len() > 1, "the new file holds named instances");
    cat.rescan();
    let styles = cat.styles("Draft Sans");
    assert_eq!(styles.len(), 1, "the added faces stay within max_added_faces");
    assert_eq!(styles[0].fs_type, 8, "the file was read again");

    let mut large = font(&spec("Draft Sans", "Bold", 700));
    large.resize(plain.len() + 8192, 0);
    rewrite_in_place(&file, &large, Duration::from_secs(4));
    cat.rescan();
    assert_eq!(cat.styles("Draft Sans")[0].fs_type, 8, "a file past max_file_bytes keeps its faces");
}

/// Under [`Limits::max_added_faces`], a file read again keeps as many faces as it had, gets the faces another file
/// gave up in the same scan, and gets the faces it left out once a later scan has room for them.
#[test]
fn added_font_files_read_again_share_the_added_face_limit() {
    let root = temp("in-place-added-budget");
    let _remove = RemoveOnDrop(root.clone());
    let one = |family, fs_type| font(&Spec { fs_type, ..spec(family, "Regular", 400) });
    let two = |family, fs_type| font(&Spec { fs_type, instances: vec![("Bold", 700.0)], ..spec(family, "Regular", 400) });
    let (a, b, c) = (root.join("elsewhere/A.ttf"), root.join("elsewhere/B.ttf"), root.join("elsewhere/C.ttf"));
    write(&a, two("Alpha Sans", 0));
    write(&b, one("Beta Sans", 0));
    assert_eq!(read_faces(&a, Source::Document).len(), 2);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    cat.add_file(&a, Source::Document, &Limits { max_added_faces: 2, ..Limits::default() }).unwrap();
    cat.add_file(&b, Source::Document, &Limits { max_added_faces: 3, ..Limits::default() }).unwrap();

    // Saved again with the same faces, the file keeps both, though the faces of other files now fill its limit.
    rewrite_in_place(&a, &two("Alpha Sans", 8), Duration::from_secs(2));
    cat.rescan();
    let styles = cat.styles("Alpha Sans");
    assert_eq!((styles.len(), styles[0].fs_type), (2, 8), "the file keeps the faces it had");
    assert_eq!(cat.remove_added(Source::Document), 3);

    // One file gains a face as the other loses one, in the same scan.
    write(&a, one("Alpha Sans", 0));
    write(&b, two("Beta Sans", 0));
    let limits = Limits { max_added_faces: 3, ..Limits::default() };
    cat.add_file(&a, Source::Document, &limits).unwrap();
    cat.add_file(&b, Source::Document, &limits).unwrap();
    rewrite_in_place(&a, &two("Alpha Sans", 8), Duration::from_secs(2));
    rewrite_in_place(&b, &one("Beta Sans", 8), Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.styles("Alpha Sans").len(), 2, "the face the other file gave up goes to this one");
    assert_eq!(cat.styles("Beta Sans").len(), 1);
    assert_eq!(cat.remove_added(Source::Document), 3);

    // A file that left out a face for the limit gets it once there is room, without being saved again.
    write(&a, one("Alpha Sans", 0));
    write(&c, one("Gamma Sans", 0));
    let limits = Limits { max_added_faces: 2, ..Limits::default() };
    cat.add_file(&a, Source::Document, &limits).unwrap();
    cat.add_file(&c, Source::User, &limits).unwrap();
    rewrite_in_place(&a, &two("Alpha Sans", 8), Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.styles("Alpha Sans").len(), 1, "no room for the new face");
    assert_eq!(cat.remove_added(Source::User), 1);
    cat.rescan();
    assert_eq!(cat.styles("Alpha Sans").len(), 2, "the left-out face is added once there is room");
    let generation = cat.generation();
    cat.rescan();
    assert_eq!(cat.generation(), generation, "a file with every face is not read again");
}

/// A file read again only for room it was waiting for keeps its faces when the read finds fewer, and the faces it keeps
/// still count toward [`Limits::max_added_faces`] for the other files read again in the same scan.
#[test]
fn a_file_read_again_for_room_that_keeps_its_faces_still_counts_them() {
    let root = temp("in-place-added-retry");
    let _remove = RemoveOnDrop(root.clone());
    let faces = |family, fs_type, instances: Vec<(&'static str, f64)>| font(&Spec { fs_type, instances, ..spec(family, "Regular", 400) });
    let (a, b, c) = (root.join("elsewhere/A.ttf"), root.join("elsewhere/B.ttf"), root.join("elsewhere/C.ttf"));
    write(&a, faces("Alpha Sans", 0, vec![("Bold", 700.0)]));
    write(&b, faces("Beta Sans", 0, vec![]));
    write(&c, faces("Gamma Sans", 0, vec![]));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    let limits = Limits { max_added_faces: 4, ..Limits::default() };
    cat.add_file(&a, Source::Document, &limits).unwrap();
    cat.add_file(&b, Source::Document, &limits).unwrap();
    cat.add_file(&c, Source::User, &limits).unwrap();

    // A gains a face it has no room for; then room opens.
    let three = faces("Alpha Sans", 8, vec![("Bold", 700.0), ("Black", 900.0)]);
    let probe = root.join("elsewhere/Probe.ttf");
    write(&probe, &three);
    assert_eq!(read_faces(&probe, Source::Document).len(), 3);
    rewrite_in_place(&a, &three, Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.styles("Alpha Sans").len(), 2, "no room for the third face");
    assert_eq!(cat.remove_added(Source::User), 1);

    // A, with the same size and modification time, now reads one face; B gains two.
    let mut one = faces("Alpha Sans", 8, vec![]);
    assert!(one.len() <= three.len());
    one.resize(three.len(), 0);
    rewrite_in_place(&a, &one, Duration::ZERO);
    rewrite_in_place(&b, &faces("Beta Sans", 8, vec![("Bold", 700.0), ("Black", 900.0)]), Duration::from_secs(2));
    cat.rescan();
    let (alpha, beta) = (cat.styles("Alpha Sans").len(), cat.styles("Beta Sans").len());
    assert_eq!(alpha, 2, "the file read again for room keeps its faces");
    assert!(alpha + beta <= 4, "the added faces stay within max_added_faces: {alpha} + {beta}");
}

/// An added collection that fills its share of [`Limits::max_added_faces`] gets back a font a partial save left out
/// before it keeps a named instance the save added to another of its fonts.
#[test]
fn an_added_collection_gets_back_its_fonts_before_new_named_instances() {
    let root = temp("in-place-added-collection-instances");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("elsewhere/Draft.ttc");
    let sans = font(&spec("Draft Sans", "Regular", 400));
    let serif = font(&spec("Draft Serif", "Regular", 400));
    write(&file, collection(&[sans, serif.clone()]));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    cat.add_file(&file, Source::Document, &Limits { max_added_faces: 2, ..Limits::default() }).unwrap();

    let variable = font(&Spec { instances: vec![("Bold", 700.0)], ..spec("Draft Sans", "Regular", 400) });
    let unreadable = font(&Spec { outlines: false, ..spec("Draft Serif", "Regular", 400) });
    rewrite_in_place(&file, &collection(&[variable.clone(), unreadable]), Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.family("Draft Serif"), None, "the font the partial save left out is gone");

    rewrite_in_place(&file, &collection(&[variable, serif]), Duration::from_secs(4));
    cat.rescan();
    assert_eq!(cat.family("Draft Serif").as_deref(), Some("Draft Serif"), "the completed file's second font is back");
    assert_eq!(cat.styles("Draft Sans").len() + cat.styles("Draft Serif").len(), 2, "the added faces stay within max_added_faces");
}

/// A file added twice for the same source is read again for each time it was added, so removing the source removes as
/// many faces as before the file was saved again.
#[test]
fn a_file_added_twice_is_read_again_for_each_time() {
    let root = temp("in-place-added-twice");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("elsewhere/Draft-Regular.ttf");
    write(&file, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    cat.add_file(&file, Source::Document, &Limits::default()).unwrap();
    cat.add_file(&file, Source::Document, &Limits::default()).unwrap();

    rewrite_in_place(&file, &font(&Spec { fs_type: 8, ..spec("Draft Sans", "Regular", 400) }), Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.styles("Draft Sans")[0].fs_type, 8, "the file was read again");
    assert_eq!(cat.remove_added(Source::Document), 2, "each time the file was added still has its face");

    // Added once with one of a collection's fonts and once with both, each time keeps as many faces as it had.
    let collected = root.join("elsewhere/Draft.ttc");
    let sans = font(&spec("Draft Sans", "Regular", 400));
    write(&collected, collection(&[sans.clone(), font(&spec("Draft Serif", "Regular", 400))]));
    cat.add_file(&collected, Source::Document, &Limits { max_faces_per_file: 1, max_added_faces: 3, ..Limits::default() }).unwrap();
    cat.add_file(&collected, Source::Document, &Limits { max_faces_per_file: 2, max_added_faces: 3, ..Limits::default() }).unwrap();
    let serif = font(&Spec { fs_type: 8, ..spec("Draft Serif", "Regular", 400) });
    rewrite_in_place(&collected, &collection(&[sans, serif]), Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.styles("Draft Serif").first().map(|s| s.fs_type), Some(8), "the second font was read again and kept");
    assert_eq!(cat.remove_added(Source::Document), 3);
}

/// A scan does not open an added font's path once it names a FIFO, which would block the scan until something writes
/// to it, and the file keeps its faces. [`Catalog::add_file`] refuses the FIFO without opening it.
#[cfg(unix)]
#[test]
fn a_rescan_does_not_open_an_added_font_path_that_is_now_a_fifo() {
    let root = temp("in-place-added-fifo");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("elsewhere/Draft-Regular.ttf");
    write(&file, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    cat.add_file(&file, Source::Document, &Limits::default()).unwrap();
    std::fs::remove_file(&file).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&file).status().is_ok_and(|s| s.success());
    assert!(made, "mkfifo made the FIFO");
    // Opening the FIFO would block here; the gate's timeout ends a hang.
    cat.rescan();
    assert_eq!(cat.styles("Draft Sans").len(), 1, "the added face stays");
    let added = cat.add_file(&file, Source::Document, &Limits::default());
    assert!(matches!(added, Err(FontFileError::NotAFont)), "add_file refuses a FIFO as not a font");
    // A FIFO swapped in after a caller's check is read as no font without waiting for a writer.
    assert!(read_faces(&file, Source::Document).is_empty());
}

/// Loading a face whose file is now a FIFO does not wait for a writer: bytes still held are used, as for a removed
/// file, and with none held the load fails.
#[cfg(unix)]
#[test]
fn loading_a_face_whose_file_is_now_a_fifo_does_not_wait() {
    use std::sync::atomic::AtomicBool;
    let root = temp("load-fifo");
    let _remove = RemoveOnDrop(root.clone());
    let picked = root.join("picked");
    let file = picked.join("Draft-Regular.ttf");
    let data = font(&spec("Draft Sans", "Regular", 400));
    write(&file, &data);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked]);
    cat.rescan();
    let face = cat.styles("Draft Sans")[0].clone();
    let held = cat.load(&face).unwrap();
    std::fs::remove_file(&file).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&file).status().is_ok_and(|s| s.success());
    assert!(made, "mkfifo made the FIFO");
    // A writer that only gets in once something opens the FIFO for reading. A blocking open by the load lets it in, and
    // the load's read ends only after it closes, so its mark is there by the time the load returns.
    let opened = Arc::new(AtomicBool::new(false));
    {
        let (file, opened) = (file.clone(), Arc::clone(&opened));
        std::thread::spawn(move || {
            if let Ok(writer) = std::fs::OpenOptions::new().write(true).open(&file) {
                opened.store(true, Ordering::Release);
                drop(writer);
            }
        });
    }
    let again = cat.load(&face);
    assert!(!opened.load(Ordering::Acquire), "the load did not open the FIFO");
    assert_eq!(&again.unwrap().bytes[..], &data[..], "the held bytes are used");
    drop(held);
    assert!(cat.load(&face).is_err(), "with no bytes held the load fails");
}

/// Every Unix system opens a font file with its own `O_NONBLOCK`: without it, opening a FIFO waits for a writer.
#[cfg(unix)]
#[test]
fn a_font_file_is_opened_without_blocking() {
    let root = temp("open-nonblocking");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("Draft-Regular.ttf");
    write(&file, b"font");
    let flags = rustix::fs::fcntl_getfl(open_font_file(&file).unwrap()).unwrap();
    assert!(flags.contains(rustix::fs::OFlags::NONBLOCK), "{flags:?}");
}

/// A FIFO without a writer holds up a plain open for as long as the test runs.
#[cfg(unix)]
#[test]
fn opening_a_font_file_refuses_a_fifo_and_a_folder_without_waiting() {
    let root = temp("open-font-file");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("Draft-Regular.ttf");
    write(&file, b"font");
    assert!(open_font_file(&file).is_ok());
    assert!(open_font_file(&root).is_err());
    std::fs::remove_file(&file).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&file).status().is_ok_and(|s| s.success());
    assert!(made, "mkfifo made the FIFO");
    assert!(open_font_file(&file).is_err());
}

#[test]
fn a_suitcase_read_tells_a_file_that_cannot_be_read_from_one_without_fonts() {
    let root = temp("suitcase-read");
    let _remove = RemoveOnDrop(root.clone());
    let (empty, plain) = (root.join("Empty"), root.join("Draft.ttf"));
    write(&empty, Vec::new());
    write(&plain, font(&spec("Draft Sans", "Regular", 400)));
    assert!(read_suitcase_fonts(&empty).unwrap().is_empty());
    assert!(read_suitcase_fonts(&plain).unwrap().is_empty(), "a font file with data is not a suitcase");
    assert_eq!(read_suitcase_fonts(&root.join("Gone")).unwrap_err().kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn a_face_knows_when_its_file_was_saved_again() {
    let file = temp("file-current").join("Draft-Regular.ttf");
    write(&file, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Catalog::of_files(vec![file.clone()]);
    let face = cat.styles("Draft Sans")[0].clone();
    assert!(face.is_file_current());
    write(&file, font(&spec("Draft Sans", "Extra Bold", 800)));
    assert!(!face.is_file_current());
    cat.rescan();
    assert!(cat.styles("Draft Sans")[0].is_file_current());
    std::fs::remove_file(&file).unwrap();
    assert!(!face.is_file_current(), "a file that is gone is not current");

    let added = cat.add_bytes(font(&spec("Bytes Sans", "Regular", 400)), Source::Document, &Limits::default()).unwrap();
    assert!(added[0].is_file_current(), "a face with no file can't fall behind one");
}

/// Loading a face whose file was saved again but can't be read now uses the bytes still held, as for a removed file.
#[cfg(unix)]
#[test]
fn loading_a_changed_unreadable_file_uses_held_bytes() {
    use std::os::unix::fs::PermissionsExt;
    let root = temp("load-unreadable");
    let _remove = RemoveOnDrop(root.clone());
    let picked = root.join("picked");
    let file = picked.join("Draft-Regular.ttf");
    let data = font(&spec("Draft Sans", "Regular", 400));
    write(&file, &data);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked]);
    cat.rescan();
    let face = cat.styles("Draft Sans")[0].clone();
    let held = cat.load(&face).unwrap();

    std::fs::OpenOptions::new().write(true).open(&file).unwrap().set_len(data.len() as u64 + 1).unwrap();
    let permissions = std::fs::metadata(&file).unwrap().permissions();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    // A privileged process can still open the file, so this test skips the assertion in that case.
    let again = std::fs::File::open(&file).err().map(|_| cat.load(&face));
    std::fs::set_permissions(&file, permissions).unwrap();
    if let Some(again) = again {
        assert!(Arc::ptr_eq(&held.bytes, &again.unwrap().bytes));
    }
}

/// A load returns the file error when the held bytes predate the indexed collection.
#[test]
fn loading_a_rescanned_face_rejects_held_bytes_from_the_old_file() {
    let root = temp("load-rescanned");
    let _remove = RemoveOnDrop(root.clone());
    let picked = root.join("picked");
    let file = picked.join("Draft.ttc");
    let draft = font(&spec("Draft Sans", "Regular", 400));
    write(&file, collection(std::slice::from_ref(&draft)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked]);
    cat.rescan();
    let old_face = cat.styles("Draft Sans")[0].clone();
    let held = cat.load(&old_face).unwrap();

    write(&file, collection(&[font(&spec("Other Sans", "Regular", 400)), draft]));
    cat.rescan();
    let face = cat.styles("Draft Sans")[0].clone();
    assert_ne!(face.index, old_face.index, "the rescan finds the moved face");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = std::fs::metadata(&file).unwrap().permissions();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
        let again = std::fs::File::open(&file).err().map(|_| cat.load(&face));
        std::fs::set_permissions(&file, permissions).unwrap();
        if let Some(again) = again {
            assert!(matches!(again, Err(FontFileError::Io(error)) if error.kind() == std::io::ErrorKind::PermissionDenied));
        }
    }

    std::fs::remove_file(&file).unwrap();
    let again = cat.load(&face);
    assert!(matches!(again, Err(FontFileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound));
    drop(held);
}

#[test]
fn loading_the_new_face_at_a_reused_index_finds_its_held_bytes() {
    let root = temp("load-reused-index");
    let _remove = RemoveOnDrop(root.clone());
    let file = root.join("Draft.ttc");
    let draft = font(&spec("Draft Sans", "Regular", 400));
    write(&file, collection(std::slice::from_ref(&draft)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let limits = Limits::default();
    let first = cat.add_file(&file, Source::App, &limits).unwrap();

    write(&file, collection(&[font(&spec("Other Sans", "Regular", 400)), draft]));
    let second = cat.add_file(&file, Source::App, &limits).unwrap();
    assert_eq!(first[0].index, second[0].index);
    let held = cat.load(&second[0]).unwrap();
    std::fs::remove_file(&file).unwrap();

    assert!(Arc::ptr_eq(&held.bytes, &cat.load(&second[0]).unwrap().bytes));
    assert!(matches!(cat.load(&first[0]), Err(FontFileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound));
}

#[test]
fn loading_a_readded_face_keeps_fallback_for_its_indexed_version() {
    let root = temp("load-readded-version");
    let _remove = RemoveOnDrop(root.clone());
    let path = root.join("Draft.ttf");
    write(&path, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let limits = Limits::default();
    let independently_read = read_faces(&path, Source::App);
    let first = cat.add_file(&path, Source::App, &limits).unwrap();
    let held = cat.load(&first[0]).unwrap();
    let times = std::fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH);
    std::fs::File::options().write(true).open(&path).unwrap().set_times(times).unwrap();
    let second = cat.add_file(&path, Source::App, &limits).unwrap();
    assert_eq!(first[0], second[0]);
    std::fs::remove_file(&path).unwrap();

    assert!(Arc::ptr_eq(&held.bytes, &cat.load(&first[0]).unwrap().bytes));
    assert!(Arc::ptr_eq(&held.bytes, &cat.load(&independently_read[0]).unwrap().bytes));
    assert!(matches!(cat.load(&second[0]), Err(FontFileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound));
}

/// Each time a file was added, the faces a scan read again take that time's place among the added faces, so a face
/// added from another file in between still wins the same match.
#[test]
fn a_file_added_twice_keeps_each_place_among_the_added_faces() {
    let root = temp("in-place-added-order");
    let _remove = RemoveOnDrop(root.clone());
    let (a, b) = (root.join("elsewhere/A.ttc"), root.join("elsewhere/B.ttf"));
    let shared = font(&spec("Shared Sans", "Regular", 400));
    write(&a, collection(&[font(&spec("Alpha Sans", "Regular", 400)), shared.clone()]));
    write(&b, &shared);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.rescan();
    cat.add_file(&a, Source::Document, &Limits { max_faces_per_file: 1, max_added_faces: 4, ..Limits::default() }).unwrap();
    cat.add_file(&b, Source::Document, &Limits { max_added_faces: 4, ..Limits::default() }).unwrap();
    cat.add_file(&a, Source::Document, &Limits { max_added_faces: 4, ..Limits::default() }).unwrap();
    let winner = cat.styles("Shared Sans")[0].path.clone();

    let alpha = font(&Spec { fs_type: 8, ..spec("Alpha Sans", "Regular", 400) });
    rewrite_in_place(&a, &collection(&[alpha, shared]), Duration::from_secs(2));
    cat.rescan();
    assert_eq!(cat.styles("Alpha Sans")[0].fs_type, 8, "the file was read again");
    assert_eq!(cat.styles("Shared Sans")[0].path, winner, "the same file still wins the match");
}

/// Removes a test's folder when dropped, also when the test fails.
pub(crate) struct RemoveOnDrop(pub(crate) PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The app's folders come first among the files a change check compares, also an app folder inside a system font
/// folder that the scan walked first, where its files are found as system files.
#[test]
fn an_app_folder_inside_a_system_folder_comes_first_among_the_compared_files() {
    let root = temp("in-place-nested");
    let _remove = RemoveOnDrop(root.clone());
    let system = root.join("home/.local/share/fonts");
    // More files than a change check compares, all sorting before the app's folder.
    for n in 0..8200 {
        write(&system.join(format!("a{n:05}.ttf")), b"not a font");
    }
    let picked = system.join("zz-picked");
    let file = picked.join("Draft-Regular.ttf");
    write(&file, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked]);
    cat.rescan();
    assert_eq!(cat.styles("Draft Sans")[0].source, Source::System, "the system folder was walked first");
    assert!(!cat.installed_fonts_changed());

    rewrite_in_place(&file, &font(&Spec { fs_type: 8, ..spec("Draft Sans", "Regular", 400) }), Duration::from_secs(2));
    assert!(cat.installed_fonts_changed(), "a font in the app's folder saved again in place is a change");
}

/// A font store inside a system folder is walked as part of that folder, and its working folders are left out then too.
/// Another folder of the same name is not one of them.
#[test]
fn a_font_store_inside_a_system_folder_hides_its_working_folders() {
    let root = temp("store-in-system-folder");
    let _remove = RemoveOnDrop(root.clone());
    let system = root.join("home/.local/share/fonts");
    let store = system.join("store");
    write(&store.join("ofl/kept/Kept-Regular.ttf"), font(&spec("Kept Sans", "Regular", 400)));
    write(&store.join(".removing/1-0/Removed-Regular.ttf"), font(&spec("Removed Sans", "Regular", 400)));
    write(&store.join(".staging/1-1/removal/Staged-Regular.ttf"), font(&spec("Staged Sans", "Regular", 400)));
    write(&system.join("mine/.removing/Mine-Regular.ttf"), font(&spec("Mine Sans", "Regular", 400)));
    let cat = Catalog::new(FontEnv { font_store: Some(store), ..linux_env(&root) }).with_font_service(false);
    cat.rescan();
    assert_eq!(cat.families()[..], ["Kept Sans", "Mine Sans"]);
}

/// A family installed in a font store inside a system folder is a store change, also in a store folder that a system
/// folder's link reaches before the store does. A system folder that a link in the store leads to is not the store's.
#[cfg(unix)]
#[test]
fn a_font_store_inside_a_system_folder_reports_its_changes() {
    let root = temp("nested-store-change");
    let _remove = RemoveOnDrop(root.clone());
    let system = root.join("home/.local/share/fonts");
    let store = system.join("store");
    write(&store.join("ofl/kept/Kept-Regular.ttf"), font(&spec("Kept Sans", "Regular", 400)));
    write(&system.join("aside/Aside-Regular.ttf"), font(&spec("Aside Sans", "Regular", 400)));
    std::os::unix::fs::symlink(store.join("ofl"), system.join("alias")).unwrap();
    std::os::unix::fs::symlink(system.join("aside"), store.join("link")).unwrap();
    let cat = Catalog::new(FontEnv { font_store: Some(store.clone()), ..linux_env(&root) }).with_font_service(false);
    cat.rescan();
    assert!(!cat.store_changed());

    let mark = |folder: &Path| {
        let was = std::fs::metadata(folder).unwrap().modified().unwrap();
        write(&folder.join("new/New-Regular.ttf"), font(&spec("New Sans", "Regular", 400)));
        std::fs::File::open(folder).unwrap().set_modified(was + Duration::from_secs(2)).unwrap();
    };
    mark(&system);
    mark(&system.join("aside"));
    assert!(!cat.store_changed(), "a change beside the store is not the store's");
    mark(&store.join("ofl"));
    assert!(cat.store_changed());
}

/// The font store's working folders stay out of the scan when a link in a system folder leads into them, and when a
/// lister names a file in them.
#[cfg(unix)]
#[test]
fn links_into_the_font_stores_working_folders_are_not_followed() {
    use std::os::unix::fs::symlink;

    let root = temp("links-into-working-folders");
    let _remove = RemoveOnDrop(root.clone());
    let system = root.join("home/.local/share/fonts");
    let store = root.join("store");
    write(&store.join("ofl/kept/Kept-Regular.ttf"), font(&spec("Kept Sans", "Regular", 400)));
    write(&store.join(".removing/1-0/Folder-Regular.ttf"), font(&spec("Folder Sans", "Regular", 400)));
    write(&store.join(".removing/2-0/deep/Deep-Regular.ttf"), font(&spec("Deep Sans", "Regular", 400)));
    write(&store.join(".staging/1-1/File-Regular.ttf"), font(&spec("File Sans", "Regular", 400)));
    std::fs::create_dir_all(&system).unwrap();
    symlink(store.join(".removing"), system.join("folder")).unwrap();
    symlink(store.join(".removing/2-0/deep"), system.join("deep")).unwrap();
    symlink(store.join(".staging/1-1/File-Regular.ttf"), system.join("File-Regular.ttf")).unwrap();
    let named = system.join("folder/1-0/Folder-Regular.ttf");
    let env = FontEnv { font_store: Some(store), ..linux_env(&root) };
    let cat = Catalog::new(env).with_font_service(false).with_lister(Arc::new(move || vec![named.clone()]));
    cat.rescan();
    assert_eq!(cat.families()[..], ["Kept Sans"]);
}

/// A font store created after the scan started is recognized when its path leads through a link.
#[cfg(unix)]
#[test]
fn a_font_store_created_during_the_scan_is_recognized_through_a_link() {
    use crate::catalog::{Found, Walk};

    let root = temp("store-created-during-scan");
    let _remove = RemoveOnDrop(root.clone());
    let system = root.join("fonts");
    write(&system.join("a/First-Regular.ttf"), b"not read by the walk");
    std::os::unix::fs::symlink(&system, root.join("linked")).unwrap();
    let mut walk = Walk::new(false, Some(root.join("linked/store")));
    walk.dir(&system.join("a"), Source::System, 0, Found::default());

    write(&system.join("store/ofl/Kept-Regular.ttf"), b"not read by the walk");
    write(&system.join("store/.removing/1-0/Removed-Regular.ttf"), b"not read by the walk");
    walk.dir(&system, Source::System, 0, Found::default());
    let names: Vec<_> = walk.files.iter().filter_map(|file| file.path.file_name()?.to_str()).collect();
    assert_eq!(names, ["First-Regular.ttf", "Kept-Regular.ttf"]);
}

#[test]
fn a_font_store_install_shows_in_the_change_list() {
    let root = temp("store-watch");
    let store = root.join("home/.local/share/craft-fonts");
    // As the font store installs: a staged `.part` file moved into the family's folder.
    let staging = store.join(".staging/1");
    let install = |dest: &str, family: &'static str, style: &'static str| {
        let part = staging.join("face.part");
        write(&part, font(&spec(family, style, 400)));
        let dest = store.join(dest);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::rename(&part, dest).unwrap();
    };
    install("ofl/storeone/StoreOne-Regular.ttf", "Store One", "Regular");
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false));
    let start = cat.generation();
    cat.rescan();
    assert_eq!(cat.changes_since(start).added, ["Store One"]);
    assert!(!cat.store_changed());

    let (tx, rx) = mpsc::channel();
    let on_change: app::OnChange = Arc::new(move |_| {
        let _ = tx.send(());
    });
    let refresh = Arc::new(app::Refresh::new(Arc::clone(&cat), Duration::MAX, Some(on_change)));
    refresh.watch_store(Duration::from_millis(20));
    let wait_for = |since: u64, added: &[&str], removed: &[&str], changed: &[&str]| loop {
        rx.recv_timeout(Duration::from_secs(10)).expect("a store change wakes the app");
        let c = cat.changes_since(since);
        if c.added == added && c.removed == removed && c.changed == changed {
            return c.generation;
        }
    };

    let before = cat.generation();
    install("ofl/storetwo/StoreTwo-Regular.ttf", "Store Two", "Regular");
    let two = wait_for(before, &["Store Two"], &[], &[]);
    assert_eq!(cat.styles("Store Two")[0].source, Source::Store);
    install("ofl/storeone/StoreOne-Bold.ttf", "Store One", "Bold");
    std::fs::remove_dir_all(store.join("ofl/storetwo")).unwrap();
    wait_for(two, &[], &["Store Two"], &["Store One"]);
    assert!(cat.changes_since(cat.generation()).is_empty());

    // The history keeps the last 64 changes of the family set; older generations get `full`.
    let bytes = font(&spec("Churn", "Regular", 400));
    for _ in 0..40 {
        cat.add_bytes(bytes.clone(), Source::User, &Limits::default()).unwrap();
        cat.remove_added(Source::User);
    }
    let changes = cat.changes_since(before);
    assert!(changes.full && changes.added.is_empty() && !changes.is_empty());
    assert!(!cat.changes_since(cat.generation() - 10).full);
}

#[test]
fn a_family_loads_once_for_every_thread() {
    let root = temp("load");
    let cat = system(&root);
    let loads: Vec<Arc<[LoadedFace]>> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..8).map(|_| s.spawn(|| cat.load_family("host serif"))).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(loads.iter().all(|l| Arc::ptr_eq(l, &loads[0])));
    let host = &loads[0];
    assert_eq!(host.len(), 2);
    // Both faces of the collection share its bytes.
    assert!(Arc::ptr_eq(&host[0].data.bytes, &host[1].data.bytes));
    assert_eq!(host[1].data.index, 1);
    assert!(skrifa::FontRef::from_index(&host[1].data.bytes, 1).is_ok());
    // Another family loads separately, and a rescan that finds a change makes the next load read again.
    assert_eq!(cat.load_family("Test Sans").len(), 5);
    cat.rescan();
    assert!(Arc::ptr_eq(&cat.load_family("Host Serif"), &loads[0]), "nothing changed");
    write(&root.join("usr/share/fonts/test/Another.ttf"), font(&spec("Another", "Regular", 400)));
    cat.rescan();
    assert!(!Arc::ptr_eq(&cat.load_family("Host Serif"), &loads[0]));
    assert!(cat.load_family("Missing").is_empty());
}

#[test]
fn generic_families_follow_the_platforms_list_then_the_others() {
    let root = temp("generic");
    let dir = root.join("listed");
    write(&dir.join("Arial.ttf"), font(&spec("Arial", "Regular", 400)));
    write(&dir.join("NotoSans.ttf"), font(&spec("Noto Sans", "Regular", 400)));
    write(&dir.join("Mono.ttf"), font(&spec("DEJAVU SANS MONO", "Regular", 400)));
    write(&dir.join("Times.ttf"), font(&Spec { legacy: Some(("Times New Roman", "Regular")), ..spec("Times New Roman Pro", "Regular", 400) }));
    write(&dir.join("DejaVuSans.ttf"), font(&Spec { outlines: false, ..spec("DejaVu Sans", "Regular", 400) }));
    let catalog = |os: Os| {
        let listed = dir.clone();
        Catalog::new(FontEnv { os, ..linux_env(&root) }).with_font_service(false).with_lister(Arc::new(move || vec![listed.clone()]))
    };
    // Linux: DejaVu Sans has no outlines, so Noto Sans; the family's own spelling comes back.
    let linux = catalog(Os::Unix);
    assert_eq!(linux.generic_family(Generic::SansSerif).as_deref(), Some("Noto Sans"));
    assert_eq!(linux.generic_family(Generic::Monospace).as_deref(), Some("DEJAVU SANS MONO"));
    // A legacy family name finds its family.
    assert_eq!(linux.generic_family(Generic::Serif).as_deref(), Some("Times New Roman Pro"));
    assert_eq!(linux.generic_family(Generic::SystemUi).as_deref(), Some("Noto Sans"));
    // Windows tries Arial before the Linux names.
    let windows = catalog(Os::Windows);
    assert_eq!(windows.generic_family(Generic::SansSerif).as_deref(), Some("Arial"));
    // Nothing of macOS's system-ui list: sans-serif's answer.
    assert_eq!(catalog(Os::MacOs).generic_family(Generic::SystemUi).as_deref(), Some("Arial"));
    // An added face counts; with nothing installed there is no answer.
    let empty = Catalog::new(linux_env(&root.join("empty"))).with_font_service(false);
    assert_eq!(empty.generic_family(Generic::Monospace), None);
    empty.add_bytes(font(&spec("Liberation Mono", "Regular", 400)), Source::Document, &Limits::default()).unwrap();
    assert_eq!(empty.generic_family(Generic::Monospace).as_deref(), Some("Liberation Mono"));
    assert_eq!(empty.generic_family(Generic::Serif), None);
}

#[test]
fn repeated_name_records_are_bounded_before_pairing() {
    // Thousands of legacy family and style records in one language: pairing them all would
    // allocate millions of strings. write-fonts refuses unsorted or repeated records, so the
    // `name` table is written by hand.
    let mut names: Vec<(u16, String)> = Vec::new();
    for i in 0..2000 {
        names.push((1, format!("Family {}", i % 1000)));
        names.push((2, format!("Style {}", i % 1000)));
    }
    names.push((16, "Typo Family".into()));
    names.push((17, "Regular".into()));
    let mut records = Vec::new();
    let mut strings = Vec::new();
    let mut stored: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (id, text) in &names {
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let offset = *stored.entry(text.as_str()).or_insert_with(|| {
            strings.extend_from_slice(&utf16);
            strings.len() - utf16.len()
        });
        for v in [3u16, 1, 0x409, *id, utf16.len() as u16, offset as u16] {
            records.extend_from_slice(&v.to_be_bytes());
        }
    }
    let mut name = Vec::new();
    for v in [0u16, names.len() as u16, (6 + records.len()) as u16] {
        name.extend_from_slice(&v.to_be_bytes());
    }
    name.extend(records);
    name.extend(strings);
    let mut builder = FontBuilder::new();
    builder.add_raw(Tag::new(b"name"), name);
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    let faces = crate::scan::data_faces(&builder.build(), 1, None, Source::User);
    let face = faces.first().expect("a face");
    assert_eq!(face.info.family, "Typo Family");
    assert!(!face.keys.legacy.is_empty());
    assert_eq!(face.keys.legacy.len(), 256, "the pair budget counts distinct pairs");
}

/// A read stops at its cap, whatever the file has grown to since its size was checked.
#[test]
fn a_read_is_capped_where_the_file_has_grown() {
    use crate::catalog::{FileStamp, read_capped};
    let path = std::env::temp_dir().join(format!("craft-font-catalog-cap-{}", std::process::id()));
    std::fs::write(&path, b"0123456789").unwrap();
    let stamp = FileStamp::now(&path).unwrap();
    assert_eq!(read_capped(&path, 10, stamp).unwrap(), b"0123456789");
    assert!(matches!(read_capped(&path, 9, stamp), Err(FontFileError::TooLarge { size: 10, max: 9 })));
    assert!(matches!(read_capped(&path.with_extension("missing"), 9, stamp), Err(FontFileError::Io(_))));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_read_rejects_a_file_replaced_after_its_stamp_was_checked() {
    use crate::catalog::{FileStamp, read_capped};
    let root = temp("load-replaced-before-open");
    let _remove = RemoveOnDrop(root.clone());
    let path = root.join("Draft.ttf");
    write(&path, b"old");
    let stamp = FileStamp::now(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    write(&path, b"replacement");

    assert!(matches!(read_capped(&path, 32, stamp), Err(FontFileError::Io(_))));
}

#[test]
fn parsing_a_replacement_file_does_not_assign_the_earlier_version_for_fallback() {
    use crate::catalog::FileStamp;
    let root = temp("parse-replaced-before-open");
    let _remove = RemoveOnDrop(root.clone());
    let path = root.join("Draft.ttc");
    let draft = font(&spec("Draft Sans", "Regular", 400));
    write(&path, collection(std::slice::from_ref(&draft)));
    let earlier = FileStamp::now(&path).unwrap();
    write(&path, collection(&[font(&spec("Other Sans", "Regular", 400)), draft]));
    let mut faces = crate::scan::file_faces(&path, Limits::default().max_file_bytes, Source::App).unwrap();
    earlier.record_parse(&path, &mut faces);

    assert_eq!(faces[0].info.family, "Other Sans");
    assert!(faces[0].info.indexed_stamp.for_fallback().is_none());
}

#[test]
fn shape_plan_cache_reuses_and_evicts_plans() {
    let data = font(&spec("Test", "Regular", 400));
    let face = harfrust::Font::new(data, 0).unwrap();
    let cache = ShapePlanCache::default();
    let make = |language: &harfrust::Language| cache.get_or_create(&face, harfrust::Direction::LeftToRight, None, Some(language), &[]);
    let languages: Vec<harfrust::Language> = ('a'..='z').flat_map(|a| ['a', 'b'].map(move |b| format!("{a}{b}").parse().unwrap())).collect();
    let first = make(&languages[0]);
    assert!(Arc::ptr_eq(&first, &make(&languages[0])));
    for language in languages.iter().skip(1) {
        make(language);
    }
    assert_eq!(cache.len(), ShapePlanCache::CAPACITY);
    assert!(!Arc::ptr_eq(&first, &make(&languages[0])));
    assert_eq!(cache.len(), ShapePlanCache::CAPACITY);
}

#[test]
fn bounded_sfnt_reader_preserves_face_names_and_collection_indices() {
    let mut bold = spec("Example", "Bold Italic", 700);
    bold.italic = true;
    let data = font(&bold);
    let faces = crate::sfnt::read_faces_bytes(&data);
    assert_eq!(faces.len(), 1);
    assert_eq!((&*faces[0].family, &*faces[0].style, faces[0].weight, faces[0].italic), ("Example", "Bold Italic", 700, true));
    let mut hidden = spec("Hidden", "Regular", 400);
    hidden.outlines = false;
    let combined = collection(&[font(&hidden), data]);
    let faces = crate::sfnt::read_faces_bytes(&combined);
    assert_eq!(faces.len(), 1);
    assert_eq!((faces[0].index, faces[0].family.as_str()), (1, "Example"));
    assert!(crate::sfnt::read_faces_bytes(b"invalid").is_empty());
}

/// In a confined folder a link is followed only when it leads inside a confined folder; elsewhere links are followed.
#[cfg(unix)]
#[test]
fn a_confined_folder_follows_only_links_that_stay_inside_it() {
    let root = temp("confined");
    let picked = root.join("picked");
    write(&picked.join("own/Inside.ttf"), font(&spec("Inside Face", "Regular", 400)));
    write(&root.join("elsewhere/Outside.ttf"), font(&spec("Outside Face", "Regular", 400)));
    std::os::unix::fs::symlink(picked.join("own/Inside.ttf"), picked.join("inner.ttf")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere/Outside.ttf"), picked.join("outer.ttf")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), picked.join("outer-folder")).unwrap();
    let families = |confined: bool| {
        let cat = Catalog::new(linux_env(&root)).with_font_service(false);
        cat.set_app_dirs(vec![picked.clone()]);
        if confined {
            cat.set_confined_dirs(vec![picked.clone()]);
        }
        let families = cat.families();
        (families.iter().any(|f| f == "Inside Face"), families.iter().any(|f| f == "Outside Face"))
    };
    assert_eq!(families(false), (true, true), "links are followed out of a folder that isn't confined");
    assert_eq!(families(true), (true, false), "a confined folder follows no link out of it");
    let _ = std::fs::remove_dir_all(&root);
}

/// Every way to read a face of a confined folder gives the file that is in it.
#[test]
fn a_font_in_a_confined_folder_loads() {
    use std::io::Read as _;
    let root = temp("confined-load");
    let _remove = RemoveOnDrop(root.clone());
    let picked = root.join("picked");
    let inside = font(&spec("Inside Face", "Regular", 400));
    write(&picked.join("own/Inside.ttf"), &inside);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked.clone()]);
    cat.set_confined_dirs(vec![picked]);
    let (face, _) = cat.resolve("Inside Face", "Regular").unwrap();

    assert_eq!(&*cat.load(&face).unwrap().bytes, inside);
    assert!(!cat.load_single(&face).unwrap().bytes.is_empty());
    let mut read = Vec::new();
    face.open_file().unwrap().read_to_end(&mut read).unwrap();
    assert_eq!(read, inside);
}

/// The manifest of a font store in a confined folder is read like its fonts: not through a link out of the folder.
#[cfg(unix)]
#[test]
fn a_confined_stores_manifest_is_not_read_from_outside() {
    let root = temp("confined-manifest");
    let _remove = RemoveOnDrop(root.clone());
    let store = root.join("home/.local/share/craft-fonts");
    let bytes = font(&spec("Made Sans", "Regular", 400));
    for name in ["Made-1.ttf", "Made-2.ttf"] {
        write(&store.join("own-app-made").join(name), &bytes);
    }
    let manifest = r#"{"version":1,"families":[{"dir":"own-app-made","files":[{"name":"Made-2.ttf"}]}]}"#;
    let (inside, outside) = (store.join("manifest.json"), root.join("elsewhere/manifest.json"));
    write(&inside, manifest);
    write(&outside, manifest);
    let picked = |confined: bool| {
        let cat = Catalog::new(linux_env(&root)).with_font_service(false);
        if confined {
            cat.set_confined_dirs(vec![store.clone()]);
        }
        cat.styles("Made Sans")[0].path.clone().unwrap().file_name().unwrap().to_owned()
    };
    assert_eq!(picked(true), "Made-2.ttf", "the manifest in the folder decides");
    std::fs::remove_file(&inside).unwrap();
    std::os::unix::fs::symlink(&outside, &inside).unwrap();
    assert_eq!(picked(false), "Made-2.ttf", "a store that isn't confined can keep its manifest elsewhere");
    assert_eq!(picked(true), "Made-1.ttf", "without a manifest the first file by path is listed");
}

/// A store reached through a link into a confined folder keeps that check when the link leads elsewhere after the walk.
#[cfg(unix)]
#[test]
fn a_store_link_moved_during_the_scan_gives_no_manifest_from_outside() {
    use std::os::unix::fs::symlink;
    let root = temp("confined-manifest-swap");
    let _remove = RemoveOnDrop(root.clone());
    let (picked, elsewhere) = (root.join("picked"), root.join("elsewhere"));
    let store = root.join("home/.local/share/craft-fonts");
    let bytes = font(&spec("Made Sans", "Regular", 400));
    for name in ["Made-1.ttf", "Made-2.ttf"] {
        write(&picked.join("own-app-made").join(name), &bytes);
    }
    write(&elsewhere.join("manifest.json"), r#"{"version":1,"families":[{"dir":"own-app-made","files":[{"name":"Made-2.ttf"}]}]}"#);
    // The fonts stay the confined folder's, so that only the manifest comes from outside.
    symlink(picked.join("own-app-made"), elsewhere.join("own-app-made")).unwrap();
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    symlink(&picked, &store).unwrap();
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_confined_dirs(vec![picked]);
    crate::confined::AFTER_WALK.set(Some(Box::new(move || {
        std::fs::remove_file(&store).unwrap();
        symlink(elsewhere, store).unwrap();
    })));
    let styles = cat.styles("Made Sans");
    assert!(crate::confined::AFTER_WALK.take().is_none(), "the scan ran the swap");
    let listed = styles[0].path.as_deref().and_then(Path::file_name).unwrap();
    assert_eq!(listed, "Made-1.ttf", "without a manifest the first file by path is listed");
}

/// A font store in a confined folder gives no font once a link out of the folder takes its place, and its return is a
/// store change. A link in the store that leads into a working folder stays out of the scan there too.
#[cfg(unix)]
#[test]
fn a_font_store_in_a_confined_folder_is_not_followed_out_of_it() {
    use std::os::unix::fs::symlink;

    let root = temp("confined-store");
    let _remove = RemoveOnDrop(root.clone());
    let (picked, elsewhere) = (root.join("picked"), root.join("elsewhere"));
    let store = picked.join("store");
    write(&store.join("ofl/kept/Kept-Regular.ttf"), font(&spec("Kept Sans", "Regular", 400)));
    write(&store.join(".removing/1-0/Removed-Regular.ttf"), font(&spec("Removed Sans", "Regular", 400)));
    symlink(store.join(".removing/1-0"), store.join("ofl/link")).unwrap();
    write(&elsewhere.join("ofl/Outside.ttf"), font(&spec("Outside Face", "Regular", 400)));
    let was = std::fs::metadata(&store).unwrap().modified().unwrap();
    std::fs::File::open(&elsewhere).unwrap().set_modified(was + Duration::from_secs(2)).unwrap();
    let cat = Catalog::new(FontEnv { font_store: Some(store.clone()), ..linux_env(&root) }).with_font_service(false);
    cat.set_confined_dirs(vec![picked.clone()]);
    assert_eq!(&*cat.families(), ["Kept Sans"]);

    std::fs::rename(&store, picked.join("aside")).unwrap();
    symlink(&elsewhere, &store).unwrap();
    cat.rescan();
    assert!(cat.families().is_empty(), "{:?}", cat.families());
    assert!(!cat.store_changed());

    std::fs::remove_file(&store).unwrap();
    std::fs::rename(picked.join("aside"), &store).unwrap();
    assert!(cat.store_changed());
    cat.rescan();
    assert_eq!(&*cat.families(), ["Kept Sans"]);
}

/// A confined folder that didn't exist when it was set gives its fonts once it does.
#[test]
fn a_confined_folder_made_later_is_read() {
    let root = temp("confined-later");
    let _remove = RemoveOnDrop(root.clone());
    let picked = root.join("later/picked");
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked.clone()]);
    cat.set_confined_dirs(vec![picked.clone()]);
    assert!(cat.families().is_empty());
    write(&picked.join("Inside.ttf"), font(&spec("Inside Face", "Regular", 400)));
    cat.rescan();
    assert_eq!(&*cat.families(), ["Inside Face"]);
}

/// A catalog confined to `picked`, which holds `sub/Inside.ttf`, beside `elsewhere/Outside.ttf`; and a step that puts a
/// link to `elsewhere` in the place of `picked/sub`, where the same file name leads to the outside font.
#[cfg(unix)]
fn confined_with_swap(root: &Path) -> (Catalog, impl FnOnce() + 'static) {
    let (picked, elsewhere) = (root.join("picked"), root.join("elsewhere"));
    write(&picked.join("sub/Inside.ttf"), font(&spec("Inside Face", "Regular", 400)));
    write(&elsewhere.join("Inside.ttf"), font(&spec("Outside Face", "Regular", 400)));
    let cat = Catalog::new(linux_env(root)).with_font_service(false);
    cat.set_app_dirs(vec![picked.clone()]);
    cat.set_confined_dirs(vec![picked.clone()]);
    let swap = move || {
        std::fs::remove_dir_all(picked.join("sub")).unwrap();
        std::os::unix::fs::symlink(elsewhere, picked.join("sub")).unwrap();
    };
    (cat, swap)
}

#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_during_the_scan_gives_no_font_from_outside() {
    let root = temp("confined-scan-swap");
    let _remove = RemoveOnDrop(root.clone());
    let (cat, swap) = confined_with_swap(&root);
    crate::confined::AFTER_WALK.set(Some(Box::new(swap)));
    assert!(cat.families().is_empty(), "the file opened through the link is outside the confined folder: {:?}", cat.families());
    assert!(crate::confined::AFTER_WALK.take().is_none(), "the scan ran the swap");

    // The refusal isn't remembered as what the file holds: a file of the same size and time there later is read.
    let (file, outside) = (root.join("picked/sub/Inside.ttf"), root.join("elsewhere/Inside.ttf"));
    let time = std::fs::metadata(&outside).unwrap().modified().unwrap();
    std::fs::remove_file(root.join("picked/sub")).unwrap();
    write(&file, std::fs::read(&outside).unwrap());
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(time).unwrap();
    cat.rescan();
    assert_eq!(&*cat.families(), ["Outside Face"]);
}

/// Also a file an earlier scan read, when the one the link leads to has the same size and time.
#[cfg(unix)]
#[test]
fn a_remembered_file_swapped_during_the_scan_is_left_out() {
    let root = temp("confined-rescan-swap");
    let _remove = RemoveOnDrop(root.clone());
    let (cat, swap) = confined_with_swap(&root);
    assert_eq!(&*cat.families(), ["Inside Face"]);
    let (inside, outside) = (root.join("picked/sub/Inside.ttf"), root.join("elsewhere/Inside.ttf"));
    let time = std::fs::metadata(&inside).unwrap().modified().unwrap();
    std::fs::copy(&inside, &outside).unwrap();
    std::fs::File::options().write(true).open(&outside).unwrap().set_modified(time).unwrap();
    crate::confined::AFTER_WALK.set(Some(Box::new(swap)));
    cat.rescan();
    assert!(cat.families().is_empty(), "{:?}", cat.families());
}

/// A confined folder that was a link when it was given keeps its first target, in a scan of the folder holding the link.
#[cfg(unix)]
#[test]
fn a_confined_link_moved_to_another_folder_does_not_take_it_in() {
    let root = temp("confined-link-moved");
    let _remove = RemoveOnDrop(root.clone());
    let link = root.join("around/picked");
    write(&root.join("first/Inside.ttf"), font(&spec("Inside Face", "Regular", 400)));
    write(&root.join("elsewhere/Outside.ttf"), font(&spec("Outside Face", "Regular", 400)));
    std::fs::create_dir(root.join("around")).unwrap();
    std::os::unix::fs::symlink(root.join("first"), &link).unwrap();
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![root.join("around")]);
    cat.set_confined_dirs(vec![link.clone()]);
    assert_eq!(&*cat.families(), ["Inside Face"]);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), &link).unwrap();
    cat.rescan();
    assert!(cat.families().is_empty(), "{:?}", cat.families());
}

/// Also when a lister names the folder, or a file in it, in whatever spelling.
#[cfg(unix)]
#[test]
fn a_confined_folder_a_lister_names_does_not_take_a_links_target_in() {
    for named in ["picked/sub", "picked/sub/Inside.ttf", "alias/picked/sub", "elsewhere/../picked/sub/Inside.ttf"] {
        let root = temp("confined-listed");
        let _remove = RemoveOnDrop(root.clone());
        write(&root.join("picked/sub/Inside.ttf"), font(&spec("Inside Face", "Regular", 400)));
        write(&root.join("elsewhere/sub/Inside.ttf"), font(&spec("Outside Face", "Regular", 400)));
        std::os::unix::fs::symlink(&root, root.join("alias")).unwrap();
        let listed = root.join(named);
        let cat = Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(move || vec![listed.clone()]));
        cat.set_confined_dirs(vec![root.join("picked")]);
        assert_eq!(&*cat.families(), ["Inside Face"]);
        std::fs::rename(root.join("picked"), root.join("moved")).unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere"), root.join("picked")).unwrap();
        cat.rescan();
        assert!(cat.families().is_empty(), "{named}: {:?}", cat.families());
    }
}

/// A path that goes through a confined folder to one beside it names the folder beside it.
#[test]
fn a_folder_reached_through_the_parent_of_a_confined_one_is_not_confined() {
    let root = temp("confined-beside");
    let _remove = RemoveOnDrop(root.clone());
    std::fs::create_dir(root.join("picked")).unwrap();
    write(&root.join("shared/Shared.ttf"), font(&spec("Shared Face", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![root.join("picked/../shared")]);
    cat.set_confined_dirs(vec![root.join("picked")]);
    assert_eq!(&*cat.families(), ["Shared Face"]);
}

/// Where letter case tells folders apart, a folder beside the confined one isn't confined for its name.
#[cfg(target_os = "linux")]
#[test]
fn a_folder_named_like_the_confined_one_in_other_case_is_not_confined() {
    let root = temp("confined-case");
    let _remove = RemoveOnDrop(root.clone());
    std::fs::create_dir(root.join("picked")).unwrap();
    write(&root.join("Picked/Other.ttf"), font(&spec("Other Face", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![root.join("Picked")]);
    cat.set_confined_dirs(vec![root.join("picked")]);
    assert_eq!(&*cat.families(), ["Other Face"]);
}

/// The folder a confined link led to stays confined too, for a lister that names it itself.
#[cfg(unix)]
#[test]
fn the_folder_a_confined_link_led_to_does_not_take_a_links_target_in() {
    let root = temp("confined-target-moved");
    let _remove = RemoveOnDrop(root.clone());
    write(&root.join("first/Inside.ttf"), font(&spec("Inside Face", "Regular", 400)));
    write(&root.join("elsewhere/Inside.ttf"), font(&spec("Outside Face", "Regular", 400)));
    std::os::unix::fs::symlink(root.join("first"), root.join("picked")).unwrap();
    let listed = root.join("first");
    let cat = Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(move || vec![listed.clone()]));
    cat.set_confined_dirs(vec![root.join("picked")]);
    assert_eq!(&*cat.families(), ["Inside Face"]);
    std::fs::rename(root.join("first"), root.join("moved")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), root.join("first")).unwrap();
    cat.rescan();
    assert!(cat.families().is_empty(), "{:?}", cat.families());
}

/// Bytes read before the folder was confined aren't given to a face found in it since.
#[cfg(unix)]
#[test]
fn a_confined_face_does_not_get_bytes_read_without_the_check() {
    let root = temp("confined-held-bytes");
    let _remove = RemoveOnDrop(root.clone());
    let (cat, swap) = confined_with_swap(&root);
    cat.set_confined_dirs(Vec::new());
    let (face, _) = cat.resolve("Inside Face", "Regular").unwrap();
    let held = cat.load(&face).unwrap();
    let generation = cat.generation();
    cat.set_confined_dirs(vec![root.join("picked")]);
    cat.rescan();
    assert_eq!(cat.changes_since(generation).changed, ["Inside Face"], "a caller holding the face takes the confined one");
    let (face, _) = cat.resolve("Inside Face", "Regular").unwrap();
    assert!(!Arc::ptr_eq(&cat.load(&face).unwrap().bytes, &held.bytes));
    swap();
    assert!(cat.load(&face).is_err(), "the bytes still held were read without the check");
}

/// Confining the folder of a face's other version changes the family, though the face it lists stays the same.
#[test]
fn a_version_that_becomes_confined_changes_its_family() {
    let root = temp("confined-version");
    let _remove = RemoveOnDrop(root.clone());
    let (first, second) = (root.join("a"), root.join("z"));
    let data = font(&spec("Twice Face", "Regular", 400));
    write(&first.join("Face.ttf"), &data);
    write(&second.join("Face.ttf"), &data);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![first.clone(), second.clone()]);
    let (listed, _) = cat.resolve("Twice Face", "Regular").unwrap();
    assert_eq!(listed.path, Some(first.join("Face.ttf")));
    let generation = cat.generation();
    cat.set_confined_dirs(vec![second]);
    cat.rescan();
    assert_eq!(cat.resolve("Twice Face", "Regular").unwrap().0.path, listed.path);
    assert_eq!(cat.changes_since(generation).changed, ["Twice Face"], "a caller holding the other version takes the confined one");
}

/// An app folder below a confined folder stays confined when the app gives its folders again after a swap.
#[cfg(unix)]
#[test]
fn an_app_folder_below_a_confined_one_given_again_stays_confined() {
    let root = temp("confined-given-again");
    let _remove = RemoveOnDrop(root.clone());
    let (cat, swap) = confined_with_swap(&root);
    swap();
    cat.set_app_dirs(vec![root.join("picked/sub")]);
    assert!(cat.families().is_empty(), "{:?}", cat.families());
}

#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_after_the_scan_gives_no_font_from_outside() {
    let root = temp("confined-load-swap");
    let _remove = RemoveOnDrop(root.clone());
    let (cat, swap) = confined_with_swap(&root);
    let (face, _) = cat.resolve("Inside Face", "Regular").unwrap();
    swap();
    fn refused<T>(read: Result<T, FontFileError>) -> bool {
        matches!(read, Err(FontFileError::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied)
    }
    assert!(refused(cat.load(&face)), "load");
    assert!(refused(cat.load_single(&face)), "load_single");
    assert!(refused(face.open_file()), "open_file");
    assert!(cat.load_family("Inside Face").is_empty(), "load_family");
}

/// How many times `load` opens a resource fork.
fn fork_opens<T>(load: impl FnOnce() -> T) -> (T, usize) {
    use crate::suitcase::tests::FORK_OPENS;
    let before = FORK_OPENS.get();
    let loaded = load();
    (loaded, FORK_OPENS.get() - before)
}

#[test]
fn the_faces_of_a_suitcase_load_from_one_read_of_its_fork() {
    let root = temp("suitcase-one-read");
    let _remove = RemoveOnDrop(root.clone());
    let dir = root.join("fonts");
    let fonts = [("Regular", 400), ("Medium", 500), ("Bold", 700)].map(|(style, weight)| font(&spec("Case", style, weight)));
    let plain = font(&spec("Plain", "Regular", 400));
    write(&dir.join("Plain.ttf"), &plain);
    let size = crate::suitcase::tests::write_suitcase(&dir.join("Case"), &fonts);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);

    // The first lookup scans, which reads the fork too.
    assert_eq!(cat.styles("Case").len(), 3);
    let (family, opens) = fork_opens(|| cat.load_family("Case"));
    assert_eq!(opens, 1, "load_family");
    assert_eq!(family.len(), 3);
    for face in family.iter() {
        assert_eq!(&*face.data.bytes, fonts[face.info.index as usize], "{}", face.info.style);
        assert_eq!(face.data.index, 0);
    }

    // The faces keep their order, with a file that isn't a suitcase, a repeated face and one the suitcase doesn't hold.
    let face = |family: &str, style: &str| cat.resolve(family, style).unwrap().0;
    let bold = face("Case", "Bold");
    let missing = FaceInfo { index: 3, ..bold.clone() };
    let asked = [bold.clone(), face("Plain", "Regular"), missing, face("Case", "Regular"), bold];
    let (loaded, opens) = fork_opens(|| cat.load_faces_within(&asked, size));
    assert_eq!(opens, 1, "load_faces_within");
    let [first, other, none, regular, again] = <[_; 5]>::try_from(loaded).unwrap();
    let first = first.unwrap();
    assert_eq!(&*first.bytes, fonts[2]);
    assert_eq!(&*other.unwrap().bytes, plain);
    assert!(matches!(none, Err(FontFileError::NotAFont)));
    assert_eq!(&*regular.unwrap().bytes, fonts[0]);
    assert!(Arc::ptr_eq(&first.bytes, &again.unwrap().bytes), "a face asked for twice has its bytes once");

    // A fork one byte over the limit is refused for each of its faces, after one read.
    let case = cat.styles("Case");
    let (refused, opens) = fork_opens(|| cat.load_faces_within(&case, size - 1));
    assert_eq!((refused.len(), opens), (3, 1));
    for refused in refused {
        assert!(matches!(refused, Err(FontFileError::TooLarge { size: s, max }) if s == size && max == size - 1));
    }
}

/// Faces of one suitcase loaded one by one, as a font list's previews are, don't each read the whole fork.
#[test]
fn a_face_of_a_suitcase_loads_without_reading_the_forks_other_fonts() {
    use crate::suitcase::tests::FORK_BYTES;
    fn read<T>(load: impl FnOnce() -> T) -> (T, u64) {
        let before = FORK_BYTES.get();
        let loaded = load();
        (loaded, FORK_BYTES.get() - before)
    }
    let root = temp("suitcase-own-font");
    let _remove = RemoveOnDrop(root.clone());
    let dir = root.join("fonts");
    let fonts = [("Regular", 400), ("Medium", 500), ("Bold", 700)].map(|(style, weight)| font(&spec("Case", style, weight)));
    std::fs::create_dir_all(&dir).unwrap();
    let size = crate::suitcase::tests::write_suitcase(&dir.join("Case"), &fonts);
    // What the fork holds beside its fonts: its header, the lengths of its fonts and its map.
    let rest = size - fonts.iter().map(|font| font.len() as u64).sum::<u64>();
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);
    let faces = cat.styles("Case");
    assert_eq!(faces.len(), 3);
    for face in &faces {
        let own = &fonts[face.index as usize];
        for (call, (loaded, bytes)) in [
            ("load", read(|| cat.load(face))),
            ("load_within", read(|| cat.load_within(face, size))),
            ("load_single", read(|| cat.load_single(face))),
        ] {
            assert_eq!(&*loaded.unwrap().bytes, own, "{call} {}", face.style);
            assert!(bytes <= own.len() as u64 + rest, "{call} {} read {bytes} bytes of {size}", face.style);
        }
    }
    let (refused, bytes) = read(|| cat.load_within(&faces[0], size - 1));
    assert!(matches!(refused, Err(FontFileError::TooLarge { .. })));
    assert_eq!(bytes, 0, "a fork over the limit is refused before it is read");
}

/// The one read of a suitcase is checked against the confined folder, for each face it is for.
#[cfg(unix)]
#[test]
fn the_faces_of_a_confined_suitcase_are_refused_together_once_a_link_takes_the_folders_place() {
    let root = temp("confined-suitcase-faces");
    let _remove = RemoveOnDrop(root.clone());
    let (picked, elsewhere) = (root.join("picked"), root.join("elsewhere"));
    let fonts = [("Regular", 400), ("Bold", 700)].map(|(style, weight)| font(&spec("Case", style, weight)));
    for dir in [picked.join("sub"), elsewhere.clone()] {
        std::fs::create_dir_all(&dir).unwrap();
        crate::suitcase::tests::write_suitcase(&dir.join("Case"), &fonts);
    }
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked.clone()]);
    cat.set_confined_dirs(vec![picked.clone()]);
    let faces = cat.styles("Case");
    let (loaded, opens) = fork_opens(|| cat.load_faces_within(&faces, u64::MAX));
    assert_eq!((loaded.iter().filter(|face| face.is_ok()).count(), opens), (2, 1));

    std::fs::remove_dir_all(picked.join("sub")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, picked.join("sub")).unwrap();
    let (refused, opens) = fork_opens(|| cat.load_faces_within(&faces, u64::MAX));
    assert_eq!((refused.len(), opens), (2, 1));
    for refused in refused {
        assert!(matches!(refused, Err(FontFileError::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied));
    }
}

/// Reading every font of a face's suitcase checks the file and its resource fork against the confined folder.
#[cfg(unix)]
#[test]
fn the_fonts_of_a_confined_suitcase_are_not_read_through_a_link_out_of_its_folder() {
    let root = temp("confined-suitcase-fonts");
    let _remove = RemoveOnDrop(root.clone());
    let (picked, elsewhere) = (root.join("picked"), root.join("elsewhere"));
    let fonts = [("Regular", 400), ("Bold", 700)].map(|(style, weight)| font(&spec("Case", style, weight)));
    for dir in [picked.join("sub"), elsewhere.clone()] {
        std::fs::create_dir_all(&dir).unwrap();
        crate::suitcase::tests::write_suitcase(&dir.join("Case"), &fonts);
    }
    write(&picked.join("sub/Plain.ttf"), font(&spec("Plain", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked.clone()]);
    cat.set_confined_dirs(vec![picked.clone()]);
    let face = |family: &str| cat.resolve(family, "Regular").unwrap().0;
    let (case, plain) = (face("Case"), face("Plain"));
    let (read, opens) = fork_opens(|| case.read_suitcase_fonts());
    assert_eq!((read.unwrap().as_slice(), opens), (fonts.as_slice(), 1));
    assert!(plain.read_suitcase_fonts().unwrap().is_empty(), "a font file with data is not a suitcase");

    fn refused<T>(read: Result<T, FontFileError>) -> bool {
        matches!(read, Err(FontFileError::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied)
    }
    // The fork alone, which the tests keep in a file beside the font off macOS.
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::remove_file(picked.join("sub/Case.fork")).unwrap();
        std::os::unix::fs::symlink(elsewhere.join("Case.fork"), picked.join("sub/Case.fork")).unwrap();
        assert!(case.open_file().is_ok(), "the font file is still in the folder");
        assert!(refused(case.read_suitcase_fonts()), "the resource fork");
    }
    std::fs::remove_dir_all(picked.join("sub")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, picked.join("sub")).unwrap();
    assert!(refused(case.read_suitcase_fonts()), "the folder");
}

/// A suitcase font keeps its bytes in the file's resource fork, which is read apart from the file's data.
#[cfg(target_os = "macos")]
#[test]
fn a_suitcase_in_a_confined_folder_loads_until_a_link_takes_the_folders_place() {
    let root = temp("confined-suitcase");
    let _remove = RemoveOnDrop(root.clone());
    let (picked, elsewhere) = (root.join("picked"), root.join("elsewhere"));
    let suitcase = |file: &Path, family: &'static str| {
        let bytes = font(&spec(family, "Regular", 400));
        write(file, Vec::new());
        std::fs::write(file.join("..namedfork/rsrc"), crate::suitcase::tests::fork_of(std::slice::from_ref(&bytes))).unwrap();
        bytes
    };
    let inside = suitcase(&picked.join("sub/Suitcase"), "Inside Face");
    suitcase(&elsewhere.join("Suitcase"), "Outside Face");
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![picked.clone()]);
    cat.set_confined_dirs(vec![picked.clone()]);
    let (face, _) = cat.resolve("Inside Face", "Regular").unwrap();
    assert_eq!(&*cat.load(&face).unwrap().bytes, inside);
    assert_eq!(&*cat.load_single(&face).unwrap().bytes, inside);

    std::fs::remove_dir_all(picked.join("sub")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, picked.join("sub")).unwrap();
    fn refused<T>(read: Result<T, FontFileError>) -> bool {
        matches!(read, Err(FontFileError::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied)
    }
    assert!(refused(cat.load(&face)), "load");
    assert!(refused(cat.load_single(&face)), "load_single");
    cat.rescan();
    assert!(cat.families().is_empty(), "{:?}", cat.families());
}

/// The confined folder is the one its path led to when it was set, for the scans after it too.
#[cfg(unix)]
#[test]
fn a_confined_folder_swapped_for_a_link_does_not_take_the_target_in() {
    let root = temp("confined-root-swap");
    let _remove = RemoveOnDrop(root.clone());
    let (cat, _) = confined_with_swap(&root);
    assert_eq!(&*cat.families(), ["Inside Face"]);
    std::fs::rename(root.join("picked"), root.join("moved")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), root.join("picked")).unwrap();
    cat.rescan();
    assert!(cat.families().is_empty(), "{:?}", cat.families());
}

/// Also when the scan comes to it from a folder that isn't confined, which other links may lead out of.
#[cfg(unix)]
#[test]
fn a_confined_folder_inside_another_does_not_take_a_links_target_in() {
    let root = temp("confined-nested-swap");
    let _remove = RemoveOnDrop(root.clone());
    let (around, picked) = (root.join("around"), root.join("around/picked"));
    write(&picked.join("Inside.ttf"), font(&spec("Inside Face", "Regular", 400)));
    write(&root.join("elsewhere/Outside.ttf"), font(&spec("Outside Face", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![around]);
    cat.set_confined_dirs(vec![picked.clone()]);
    assert_eq!(&*cat.families(), ["Inside Face"]);
    std::fs::rename(&picked, root.join("moved")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), &picked).unwrap();
    cat.rescan();
    assert!(cat.families().is_empty(), "{:?}", cat.families());
}

/// Opening a face whose file is now a FIFO doesn't wait for a writer.
#[cfg(unix)]
#[test]
fn a_face_whose_file_became_a_fifo_is_not_opened() {
    let root = temp("open-fifo");
    let _remove = RemoveOnDrop(root.clone());
    let (cat, _) = confined_with_swap(&root);
    let (face, _) = cat.resolve("Inside Face", "Regular").unwrap();
    let path = face.path.clone().unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(&path).status().is_ok_and(|s| s.success()), "mkfifo made the FIFO");
    assert!(matches!(face.open_file(), Err(FontFileError::NotAFont)));
}

/// A FIFO named like a font, in a scanned folder or named by a lister, is skipped: opening it
/// would block the scan until something writes to it. A link loop beside it ends too.
#[cfg(unix)]
#[test]
fn the_scan_skips_fifos_and_link_loops() {
    let root = temp("fifo");
    let dir = root.join("fonts");
    write(&dir.join("sub/Real.ttf"), font(&spec("Real Face", "Regular", 400)));
    let fifo = dir.join("trap.ttf");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success());
    assert!(made, "mkfifo made the FIFO");
    std::os::unix::fs::symlink(&dir, dir.join("sub/loop")).unwrap();
    let (tx, rx) = mpsc::channel();
    let scan_dir = dir.clone();
    std::thread::spawn(move || {
        let cat = Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(move || vec![fifo.clone()]));
        cat.set_app_dirs(vec![scan_dir]);
        let _ = tx.send(cat.families().iter().any(|f| f == "Real Face"));
    });
    let found = rx.recv_timeout(Duration::from_secs(30)).expect("the scan hung");
    assert!(found, "the real font beside them was found");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A language the typographic family records leave out names the family by its legacy record, so an English-only
/// typographic family keeps its Japanese legacy name; a language they cover keeps the typographic name.
#[test]
fn a_language_without_a_typographic_family_name_keeps_its_legacy_name() {
    let localized = |s: &Spec| {
        let faces = crate::scan::data_faces(&font(s), 1, None, Source::System);
        faces[0].info.localized_families.iter().map(|l| l.name.clone()).collect::<Vec<_>>()
    };
    let typographic_english = Spec { legacy: Some(("Test Mincho", "Regular")), ..spec("Test Mincho", "Regular", 400) };
    assert_eq!(localized(&Spec { legacy_ja: Some("テスト明朝"), ..typographic_english.clone() }), ["テスト明朝"]);
    let both = Spec { ja: Some("テスト明朝 Pro"), legacy_ja: Some("テスト明朝"), ..typographic_english.clone() };
    assert_eq!(localized(&both), ["テスト明朝 Pro"], "the typographic record of a language wins over its legacy one");
    assert!(localized(&typographic_english).is_empty());
}

/// A font whose `name` table holds `records` as given: platform, encoding and language IDs, name ID and the stored
/// bytes. write-fonts writes only Unicode strings, so the table is written by hand.
fn raw_name_font(records: &[(u16, u16, u16, u16, Vec<u8>)]) -> Vec<u8> {
    let mut directory = Vec::new();
    let mut strings = Vec::new();
    for (platform, encoding, language, id, bytes) in records {
        for v in [*platform, *encoding, *language, *id, bytes.len() as u16, strings.len() as u16] {
            directory.extend_from_slice(&v.to_be_bytes());
        }
        strings.extend_from_slice(bytes);
    }
    let mut name = Vec::new();
    for v in [0u16, records.len() as u16, (6 + directory.len()) as u16] {
        name.extend_from_slice(&v.to_be_bytes());
    }
    name.extend(directory);
    name.extend(strings);
    let mut builder = FontBuilder::new();
    builder.add_raw(Tag::new(b"name"), name);
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    builder.build()
}

/// A Windows name record's bytes for its 16-bit character codes: a double-byte character is one code, a single-byte
/// one has a zero high byte.
fn windows_codes(codes: &[u16]) -> Vec<u8> {
    codes.iter().flat_map(|c| c.to_be_bytes()).collect()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// A family with the same name in two languages (`明朝` in Japanese and in Traditional Chinese) lists it for each, so an
/// app finds the name in either language, before the legacy name of a third one. A language that repeats the English
/// legacy name of one weight has the family's own name.
#[test]
fn a_family_name_two_languages_share_is_listed_for_each() {
    const JA: u16 = 0x0411;
    const KO: u16 = 0x0412;
    const ZH_CN: u16 = 0x0804;
    const ZH_HK: u16 = 0x0C04;
    const ZH_MO: u16 = 0x1404;
    const DE: u16 = 0x0407;
    const FR: u16 = 0x040C;
    let record = |language, id, text| (3, 1, language, id, utf16(text));
    let font = raw_name_font(&[
        // The Macintosh English record names the family.
        (1, 0, 0, 1, b"Test Mincho".to_vec()),
        record(0x0409, 1, "Test Mincho Light"),
        record(JA, 1, "明朝 Light"),
        record(KO, 1, "명조 Light"),
        // Traditional Chinese like the typographic name of Hong Kong.
        record(ZH_MO, 1, "明朝 Light"),
        // The English name of the weight, repeated for two more languages.
        record(DE, 1, "Test Mincho Light"),
        record(FR, 1, "Test Mincho Light"),
        record(0x0409, 16, "Test Mincho"),
        record(JA, 16, "明朝"),
        record(ZH_CN, 16, "明体"),
        record(ZH_HK, 16, "明朝"),
        record(ZH_HK, 16, "明朝"),
    ]);
    let names =
        [("ja-JP", "明朝"), ("zh-Hans", "明体"), ("zh-Hant", "明朝"), ("ko-KR", "명조 Light"), ("de-DE", "Test Mincho"), ("fr-FR", "Test Mincho")];
    assert_eq!(tagged_names(&font), names.map(|(language, name)| (language.to_owned(), name.to_owned())));
}

/// The names of the one face of `font` in other languages, each after its language tag.
fn tagged_names(font: &[u8]) -> Vec<(String, String)> {
    let faces = crate::scan::data_faces(font, 1, None, Source::System);
    faces[0].info.localized_families.iter().map(|l| (l.language.clone().unwrap_or_default(), l.name.clone())).collect()
}

/// A language in which the family has its English name lists that name, so an app can tell it from a language the font
/// has no name in. The English name itself is not repeated.
#[test]
fn a_language_that_names_the_family_as_english_does_is_listed() {
    let font = raw_name_font(&[
        (3, 1, 0x0409, 1, utf16("Test Gothic")),
        // British English, German and Simplified Chinese.
        (3, 1, 0x0809, 1, utf16("Test Gothic")),
        (3, 1, 0x0407, 1, utf16("Test Gothic")),
        (3, 1, 0x0804, 1, utf16("测试黑体")),
    ]);
    let names = [("de-DE", "Test Gothic"), ("zh-Hans", "测试黑体")];
    assert_eq!(tagged_names(&font), names.map(|(language, name)| (language.to_owned(), name.to_owned())));
}

/// A name under a Windows language ID that skrifa has no tag for has the language published for the ID. The language ID
/// of a Macintosh record is not a Windows one, and 0x0FFF is not published.
#[test]
fn published_windows_language_ids_supply_missing_tags() {
    let font = raw_name_font(&[
        (3, 1, 0x0409, 1, utf16("Test Family")),
        (3, 1, 0x043D, 1, utf16("טעסט")),
        (3, 1, 0x0455, 1, utf16("စမ်းသပ်")),
        (3, 1, 0x0460, 1, utf16("آزمایش")),
        (1, 0, 0x0455, 1, b"Macintosh Name".to_vec()),
        (3, 1, 0x0FFF, 1, utf16("Unknown Language")),
    ]);
    let names = [("yi-001", "טעסט"), ("my-MM", "စမ်းသပ်"), ("ks-Arab", "آزمایش"), ("", "Macintosh Name"), ("", "Unknown Language")];
    assert_eq!(tagged_names(&font), names.map(|(language, name)| (language.to_owned(), name.to_owned())));
}

/// The legacy name of one weight stays out where the typographic records name the family in the same language under
/// another region (`de-AT` beside `de-DE`). Chinese in the other characters is another language: `zh-TW` keeps its
/// legacy name beside a Simplified typographic one.
#[test]
fn a_typographic_family_name_covers_every_region_of_its_language() {
    let font = raw_name_font(&[
        (3, 1, 0x0409, 1, utf16("Test Gothic Light")),
        (3, 1, 0x0C07, 1, utf16("Test Grotesk Leicht")),
        (3, 1, 0x1004, 1, utf16("测试黑体 Light")),
        (3, 1, 0x0404, 1, utf16("測試黑體")),
        (3, 1, 0x0409, 16, utf16("Test Gothic")),
        (3, 1, 0x0407, 16, utf16("Test Grotesk")),
        (3, 1, 0x0804, 16, utf16("测试黑体")),
    ]);
    let names = [("de-DE", "Test Grotesk"), ("zh-Hans", "测试黑体"), ("zh-TW", "測試黑體")];
    assert_eq!(tagged_names(&font), names.map(|(language, name)| (language.to_owned(), name.to_owned())));
}

/// A legacy name in another script than the typographic one of its language stays, whichever tags the font writes in its
/// name table: a private-use subtag is no script, and a region can name one. `no` and `nb` are one language, and `nn` is
/// another. `ckb` is `ku` in Arabic script.
#[test]
fn a_legacy_family_name_in_another_script_is_listed() {
    let listed = |typographic: (&str, &str), legacy: (&str, &str)| {
        let records =
            |own: &str, (language, name): (&str, &str)| [(Some("en".to_owned()), own.to_owned()), (Some(language.to_owned()), name.to_owned())];
        let (typographic, legacy) = (records("Test Gothic", typographic), records("Test Gothic Light", legacy));
        let names = crate::scan::localized_families("Test Gothic", Some(&typographic), &legacy);
        names.into_iter().map(|n| n.name).collect::<Vec<_>>()
    };
    assert_eq!(listed(("zh-x-hant", "测试黑体"), ("zh-TW", "測試黑體")), ["测试黑体", "測試黑體"], "a private-use subtag");
    assert_eq!(listed(("zh-u-co-stroke-tw", "测试黑体"), ("zh-TW", "測試黑體")), ["测试黑体", "測試黑體"], "an extension");
    assert_eq!(listed(("zh-US", "測試黑體"), ("zh-SG", "测试黑体")), ["測試黑體", "测试黑体"], "Traditional Chinese in the United States");
    assert_eq!(listed(("sr", "Тест"), ("sr-ME", "Test")), ["Тест", "Test"], "Latin Serbian in Montenegro");
    assert_eq!(listed(("zh-US", "測試黑體"), ("zh-TW", "測試黑體 Light")), ["測試黑體"], "Traditional Chinese in two regions");
    assert_eq!(listed(("ms-MY", "Ujian"), ("ms-BN", "Ujian Light")), ["Ujian"], "Latin Malay in two regions");
    assert_eq!(listed(("kk-KZ", "Сынақ"), ("kk", "Сынақ Light")), ["Сынақ"], "a region with the usual script");
    assert_eq!(listed(("sr-Cyrl-RS", "Тест"), ("sr-RS", "Тест Light")), ["Тест"], "the usual script, named by the typographic tag");
    assert_eq!(listed(("sr", "Тест"), ("sr-Cyrl-CS", "Тест Light")), ["Тест"], "the usual script, named by the legacy tag");
    assert_eq!(listed(("zh-Hani-CN", "测试黑体"), ("zh-Hani-TW", "測試黑體")), ["测试黑体", "測試黑體"], "Han without its forms");
    assert_eq!(listed(("zh-Hani-TW", "測試黑體"), ("zh-Hant", "測試黑體 Light")), ["測試黑體"], "Han in a Traditional region");
    assert_eq!(listed(("iu", "ᐆᒃᑑᑎ"), ("iu-Latn-CA", "Uuktuuti")), ["ᐆᒃᑑᑎ", "Uuktuuti"], "Inuktitut in syllabics and in Latin letters");
    assert_eq!(listed(("nb-NO", "Testfamilie"), ("no", "Testfamilie Light")), ["Testfamilie"], "a legacy name tagged no");
    assert_eq!(listed(("no", "Testfamilie"), ("nb-NO", "Testfamilie Light")), ["Testfamilie"], "a typographic name tagged no");
    assert_eq!(listed(("nb-NO", "Testfamilie"), ("nn", "Testfamilien")), ["Testfamilie", "Testfamilien"], "Nynorsk beside Bokmål");
    assert_eq!(listed(("ku-Arab-IQ", "تاقیکردنەوە"), ("ckb", "تاقیکردنەوە Light")), ["تاقیکردنەوە"], "a legacy name tagged ckb");
    assert_eq!(listed(("ku-Arab-IQ", "تاقیکردنەوە"), ("ku", "Ceribandin")), ["تاقیکردنەوە", "Ceribandin"], "Kurdish in Latin letters");
}

/// The script the catalog reads from a language tag without one is the one craft-i18n gives the tag, which the font
/// picker reads the interface language with: from the region, or the language's usual script.
#[test]
fn languages_and_regions_have_the_script_craft_i18n_gives_them() {
    use craft_i18n::{Han, han, scripts};
    let pairs = || ('a'..='z').flat_map(|a| ('a'..='z').map(move |b| format!("{a}{b}")));
    let by_region = ["az", "de", "ha", "kk", "ku", "ky", "ms", "pa", "sd", "sr", "tg", "ug", "uz", "wuu", "yue", "zh"];
    let regions = by_region.iter().flat_map(|language| pairs().map(move |region| format!("{language}-{region}")));
    let three_letters = ["bho", "ckb", "kok", "mai", "mni", "sah", "syr", "wuu", "yue"].map(str::to_owned);
    let read = |tag: &str| (scripts(tag), han(tag) == Some(Han::Simplified));
    for tag in pairs().chain(three_letters).chain(regions) {
        let (language, script) = crate::scan::written_language(&tag);
        let written = format!("{language}-{script}");
        assert_eq!(read(&tag), read(&written), "{tag} is read as {written}");
    }
}

/// A family named in a legacy Chinese, Japanese or Korean encoding (a Windows record of 16-bit codes, or a Macintosh
/// record's plain bytes) is one of the face's localized families and finds its family, like a Unicode record would.
/// storytold/photocraft#13425: a Chinese font named its Chinese family only in a GBK record and could not be found by it.
#[test]
fn a_family_name_in_a_legacy_cjk_encoding_names_the_family() {
    // The expected text, and its record: platform, encoding and language IDs, and the bytes as the font stores them.
    let cases: [(&str, u16, u16, u16, Vec<u8>); 6] = [
        ("测试宋体_GBK", 3, 3, 0x0804, windows_codes(&[0xB2E2, 0xCAD4, 0xCBCE, 0xCCE5, 0x5F, 0x47, 0x42, 0x4B])),
        ("测试宋体_GBK", 1, 25, 33, vec![0xB2, 0xE2, 0xCA, 0xD4, 0xCB, 0xCE, 0xCC, 0xE5, 0x5F, 0x47, 0x42, 0x4B]),
        ("測試宋體", 3, 4, 0x0404, windows_codes(&[0xB4FA, 0xB8D5, 0xA7BA, 0xC5E9])),
        ("テスト明朝", 3, 2, 0x0411, windows_codes(&[0x8365, 0x8358, 0x8367, 0x96BE, 0x92A9])),
        ("テスト明朝", 1, 1, 11, vec![0x83, 0x65, 0x83, 0x58, 0x83, 0x67, 0x96, 0xBE, 0x92, 0xA9]),
        ("테스트바탕", 3, 5, 0x0412, windows_codes(&[0xC5D7, 0xBDBA, 0xC6AE, 0xB9D9, 0xC5C1])),
    ];
    let root = temp("legacy-cjk-names");
    for (i, (expected, platform, encoding, language, bytes)) in cases.into_iter().enumerate() {
        let family = format!("Test Song {i}");
        let font = raw_name_font(&[
            (platform, encoding, language, 1, bytes),
            (3, 1, 0x409, 1, utf16(&family)),
            (3, 1, 0x409, 2, utf16("Regular")),
            (3, 1, 0x409, 6, utf16(&format!("TestSong{i}-Regular"))),
        ]);
        let catalog = Catalog::new(linux_env(&root.join(i.to_string()))).with_font_service(false);
        let faces = catalog.add_bytes(font, Source::User, &Limits::default()).unwrap();
        let localized: Vec<&str> = faces.iter().flat_map(|f| f.localized_families.iter().map(|l| l.name.as_str())).collect();
        assert_eq!(localized, [expected], "platform {platform}, encoding {encoding}");
        assert_eq!(faces[0].family, family, "the English name stays the family");
        assert_eq!(catalog.family(expected), Some(family.clone()), "platform {platform}, encoding {encoding}");
        assert_eq!(catalog.resolve(expected, "Regular").map(|(f, _)| f.family), Some(family));
    }
}

/// A font whose every Windows record is in the Chinese PRC encoding, English ones included (16-bit codes with a zero
/// high byte), keeps its names instead of being dropped for having no family name. A record whose bytes are not valid
/// in its encoding adds no name rather than a garbled one.
#[test]
fn a_font_named_only_in_a_legacy_encoding_keeps_its_names() {
    let ascii = |text: &str| windows_codes(&text.bytes().map(u16::from).collect::<Vec<_>>());
    let font = raw_name_font(&[
        (3, 3, 0x0409, 1, ascii("Test Song")),
        (3, 3, 0x0409, 2, ascii("Regular")),
        (3, 3, 0x0409, 6, ascii("TestSong-Regular")),
        (3, 3, 0x0804, 1, windows_codes(&[0xB2E2, 0xCAD4, 0xCBCE, 0xCCE5])),
        // A lone lead byte: no GBK character.
        (3, 3, 0x0C04, 1, vec![0x00, 0x81]),
    ]);
    let catalog = Catalog::new(linux_env(&temp("legacy-only-names"))).with_font_service(false);
    let faces = catalog.add_bytes(font, Source::User, &Limits::default()).expect("a face named in the PRC encoding");
    assert_eq!(faces[0].family, "Test Song");
    assert_eq!(faces[0].postscript_name.as_deref(), Some("TestSong-Regular"));
    let localized: Vec<&str> = faces[0].localized_families.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(localized, ["测试宋体"]);
    assert_eq!(catalog.by_postscript_name("TestSong-Regular").map(|f| f.family), Some("Test Song".into()));
    assert_eq!(catalog.family("测试宋体"), Some("Test Song".into()));
}

/// Family records with no bytes, each at its own offset, read as empty without being decoded, so however many come
/// first they do not use up the lookup's record budget and the English record after them still names the face.
#[test]
fn empty_name_records_do_not_hide_a_later_family_name() {
    let mut records: Vec<(u16, u16, u16, u16, Vec<u8>)> = Vec::new();
    for _ in 0..600 {
        records.push((3, 1, 0x0409, 1, vec![]));
        // A record of another name ID between them moves each empty record to an offset of its own.
        records.push((3, 1, 0x0409, 256, utf16("x")));
    }
    records.push((3, 1, 0x0409, 1, utf16("Test Song")));
    records.push((3, 1, 0x0409, 2, utf16("Regular")));
    let catalog = Catalog::new(linux_env(&temp("empty-name-records"))).with_font_service(false);
    let faces = catalog.add_bytes(raw_name_font(&records), Source::User, &Limits::default()).expect("a face named after its empty records");
    assert_eq!(faces[0].family, "Test Song");
}

/// Records that read as empty use up the lookup's record budget when each has bytes of its own, but the English record
/// after them still names the face.
#[test]
fn undecodable_name_records_do_not_hide_a_later_english_family_name() {
    // A lone lead byte: no GBK character.
    let mut records: Vec<(u16, u16, u16, u16, Vec<u8>)> = vec![(3, 3, 0x0804, 1, vec![0x81]); 600];
    records.push((3, 1, 0x0409, 1, utf16("Test Song")));
    records.push((3, 1, 0x0409, 2, utf16("Regular")));
    let catalog = Catalog::new(linux_env(&temp("undecodable-name-records"))).with_font_service(false);
    let faces = catalog.add_bytes(raw_name_font(&records), Source::User, &Limits::default()).expect("a face named after its undecodable records");
    assert_eq!(faces[0].family, "Test Song");
}

/// A Windows record holding zero bytes is read as 16-bit codes: a code with a zero low byte is no character, so the
/// record adds no name instead of joining the bytes around the zeros into one. Zero codes after the text still read.
#[test]
fn a_malformed_code_in_a_windows_legacy_record_gives_no_name() {
    let names = |bytes: Vec<u8>, dir: &str| {
        let font = raw_name_font(&[(3, 3, 0x0804, 1, bytes), (3, 1, 0x0409, 1, utf16("Test Song")), (3, 1, 0x0409, 2, utf16("Regular"))]);
        let catalog = Catalog::new(linux_env(&temp(dir))).with_font_service(false);
        let faces = catalog.add_bytes(font, Source::User, &Limits::default()).expect("a face named in English");
        faces[0].localized_families.iter().map(|l| l.name.clone()).collect::<Vec<_>>()
    };
    // 81 41 is a GBK character; the codes 8100 and 0041 are not that character.
    assert_eq!(names(windows_codes(&[0x8100, 0x0041]), "windows-split-code"), Vec::<String>::new());
    // 0081 is a lead byte stored as a one-byte code: it is half a character, not joined with the next code.
    assert_eq!(names(windows_codes(&[0x0081, 0x0041]), "windows-lone-lead-byte"), Vec::<String>::new());
    assert_eq!(names(windows_codes(&[0x8141, 0x0041]), "windows-mixed-codes"), ["\u{4e04}A"]);
    assert_eq!(names(windows_codes(&[0x8141, 0]), "windows-trailing-zero"), ["\u{4e04}"]);
    assert_eq!(names(vec![0x81, 0x41], "windows-plain-bytes"), ["\u{4e04}"]);
}

/// A Macintosh record stores its legacy-encoded bytes as they are: a zero byte inside them is no character, so the
/// record adds no name instead of joining the bytes around it into one. Zero padding after the text still reads.
#[test]
fn a_zero_byte_inside_a_macintosh_legacy_record_gives_no_name() {
    let names = |bytes: Vec<u8>, dir: &str| {
        let font = raw_name_font(&[(1, 1, 11, 1, bytes), (3, 1, 0x0409, 1, utf16("Test Mincho")), (3, 1, 0x0409, 2, utf16("Regular"))]);
        let catalog = Catalog::new(linux_env(&temp(dir))).with_font_service(false);
        let faces = catalog.add_bytes(font, Source::User, &Limits::default()).expect("a face named in English");
        faces[0].localized_families.iter().map(|l| l.name.clone()).collect::<Vec<_>>()
    };
    // 82 A0 is a Shift JIS character; 82 00 is a lead byte followed by no trail byte.
    assert_eq!(names(vec![0x82, 0x00, 0xA0], "mac-inner-zero"), Vec::<String>::new());
    assert_eq!(names(vec![0x82, 0xA0, 0x00, 0x00], "mac-trailing-zero"), ["\u{3042}"]);
}

/// A face installed from two files is listed once, and each file's version is found from either, as rescans add and
/// remove the second file.
#[test]
fn every_file_of_a_face_is_one_of_its_versions() {
    let root = temp("versions");
    let cat = system(&root);
    let bold = cat.resolve("Test Sans", "Bold").unwrap().0;
    assert_eq!(cat.versions(&bold), std::slice::from_ref(&bold));
    let second = root.join("home/.local/share/fonts/TestSans-Bold.ttf");
    write(&second, font(&spec("Test Sans", "Bold", 700)));
    cat.rescan();
    assert_eq!(cat.styles("Test Sans").iter().filter(|f| f.style == "Bold").count(), 1, "the lists show a face once");
    let versions = cat.versions(&bold);
    let paths: HashSet<_> = versions.iter().filter_map(|f| f.path.clone()).collect();
    assert_eq!(paths, HashSet::from([bold.path.clone().unwrap(), second.clone()]));
    let other = versions.iter().find(|f| f.path.as_ref() == Some(&second)).unwrap();
    assert_eq!(cat.versions(other), versions);
    std::fs::remove_file(&second).unwrap();
    cat.rescan();
    assert_eq!(cat.versions(&bold).len(), 1);
    assert!(cat.versions(other).is_empty());
}

#[test]
fn faces_with_versions_lists_each_face_once_with_listed_faces_first() {
    let root = temp("faces-with-versions");
    let paths = ["a.ttf", "b.ttf", "c.ttf"].map(|name| root.join(name));
    let regular = font(&spec("Test Sans", "Regular", 400));
    write(&paths[0], regular.clone());
    write(&paths[1], regular);
    write(&paths[2], font(&spec("Test Sans", "Bold", 700)));
    let cat = Catalog::of_files(paths.to_vec());

    let listed = cat.faces();
    assert_eq!(listed.len(), 2);
    let all = cat.faces_with_versions();
    assert!(all.starts_with(&listed));
    assert_eq!(all.len(), paths.len());
    assert_eq!(all.iter().map(|face| face.path.as_ref().unwrap()).collect::<HashSet<_>>(), paths.iter().collect());
}

#[test]
fn a_background_scan_that_panics_lets_the_next_call_scan_again() {
    let root = temp("panic");
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let lister: Lister = Arc::new(move || {
        assert!(counted.fetch_add(1, Ordering::Relaxed) > 0, "the first scan fails");
        Vec::new()
    });
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(lister));
    // Each call starts a scan only when none is running; the second starts once the failed one has ended.
    let failed = cat.start_background_scan().expect("the first call starts a scan");
    assert!(failed.join().is_err(), "the first scan fails");
    assert!(!cat.is_ready());
    let again = cat.start_background_scan().expect("a failed scan must not leave the catalog waiting on it");
    again.join().unwrap();
    assert!(cat.is_ready(), "a failed scan must not leave the catalog waiting on it");
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert!(cat.stop(Duration::ZERO), "a stop doesn't wait for a scan that failed");
}

/// Longer than anything a test waits for takes.
const PATIENCE: Duration = Duration::from_secs(60);

/// A lister that tells the receiver when a scan or a check asks it, and then waits for the sender: for one message each
/// time, or for none once the sender is dropped. It names no file.
pub(crate) fn held_lister() -> (Lister, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered, asked) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = std::sync::Mutex::new(released);
    let lister: Lister = Arc::new(move || {
        let _ = entered.send(());
        let _ = released.lock().unwrap().recv();
        Vec::new()
    });
    (lister, asked, release)
}

/// An app that quits during the first scan: the wait has a limit while the font service holds the scan, and the scan
/// ends without its fonts once the service answers.
#[test]
fn a_stopped_first_scan_ends_and_keeps_nothing() {
    let root = temp("stop-first");
    let _remove = RemoveOnDrop(root.clone());
    drop(system(&root));
    let (lister, asked, release) = held_lister();
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(lister));
    let list = root.join("list");
    cat.set_saved_list_dir(Some(list.clone()));
    cat.add_bytes(font(&spec("App Face", "Regular", 400)), Source::Bundled, &Limits::default()).unwrap();
    cat.scan_in_background();
    asked.recv_timeout(PATIENCE).unwrap();
    assert!(!cat.stop(Duration::ZERO), "the lister still holds the scan");

    drop(release);
    assert!(cat.stop(PATIENCE), "the scan ends");
    assert!(cat.is_ready(), "a lookup doesn't wait for a scan that was stopped");
    assert_eq!(&*cat.families(), ["App Face"]);
    assert_eq!(cat.rescan(), 1);
    assert_eq!(cat.completed_scans(), 0);
    assert_eq!(asked.try_recv(), Err(mpsc::TryRecvError::Empty), "no scan asks the lister again");
    assert!(!list.exists(), "the list of a stopped scan is not saved");
}

/// A rescan that is stopped after it looked at its first file reads none of the others, and the fonts of the scan
/// before it stay.
#[test]
fn a_scan_told_to_stop_reads_no_further_font() {
    let root = temp("stop-between");
    let _remove = RemoveOnDrop(root.clone());
    drop(system(&root));
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false));
    let faces = cat.rescan();
    // After the folder `test` by path, so the first file looked at is one that was there before.
    let later = ["One", "Two"].map(|name| root.join(format!("usr/share/fonts/zlater/{name}.ttf")));
    for file in &later {
        write(file, font(&spec("Later", "Regular", 400)));
    }
    assert!(cat.installed_fonts_changed());
    let (scans, generation) = (cat.completed_scans(), cat.generation());

    let stopped = Arc::clone(&cat);
    crate::saved::AFTER_LOOK.set(Some(Box::new(move || {
        assert!(!stopped.stop(Duration::ZERO), "the rescan runs");
    })));
    assert_eq!(cat.rescan(), faces);
    assert!(crate::saved::AFTER_LOOK.take().is_none(), "the rescan looked at a file");
    let read = crate::scan::FILES_READ.lock().unwrap().iter().filter(|path| later.contains(path)).count();
    assert_eq!((read, cat.completed_scans(), cat.generation()), (0, scans, generation));
    assert!(cat.family("Test Sans").is_some() && cat.family("Later").is_none());
    assert!(cat.stop(Duration::ZERO), "nothing runs any more");
}

/// Fonts that could not be opened are looked at again one by one. A rescan that is stopped meanwhile looks at no further
/// one, and the fonts of the scan before it stay.
#[test]
fn a_rescan_stopped_while_it_looks_at_files_again_loses_no_font() {
    use crate::saved::AFTER_LOOK;
    let root = temp("stop-again");
    let _remove = RemoveOnDrop(root.clone());
    let [one, two] = ["One", "Two"].map(|name| root.join(format!("usr/share/fonts/{name}.ttf")));
    write(&one, font(&spec("First", "Regular", 400)));
    write(&two, font(&spec("Second", "Regular", 400)));
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false));
    assert_eq!(cat.rescan(), 2);
    // Both are read anew. Each is away when the pass opens it and back when the scan looks at it again.
    write(&one, font(&spec("First New", "Regular", 400)));
    write(&two, font(&spec("Second New", "Regular", 400)));
    let away = |path: &Path| path.with_extension("away");
    let (stopped, before) = (Arc::clone(&cat), (cat.completed_scans(), cat.generation()));
    AFTER_LOOK.set(Some(Box::new(move || {
        std::fs::rename(&one, away(&one)).unwrap();
        AFTER_LOOK.set(Some(Box::new(move || {
            std::fs::rename(away(&one), &one).unwrap();
            std::fs::rename(&two, away(&two)).unwrap();
            AFTER_LOOK.set(Some(Box::new(move || {
                std::fs::rename(away(&two), &two).unwrap();
                assert!(!stopped.stop(Duration::ZERO), "the rescan runs");
                // Stays when no further file is looked at.
                AFTER_LOOK.set(Some(Box::new(|| ())));
            })));
        })));
    })));
    assert_eq!(cat.rescan(), 2);
    assert!(AFTER_LOOK.take().is_some() && cat.is_stopped(), "the rescan looked at another file");
    assert_eq!((cat.completed_scans(), cat.generation()), before);
    assert_eq!(&*cat.families(), ["First", "Second"]);
}

/// A scan with a saved font list that is stopped while it notes which files are there looks at no further one.
#[test]
fn a_scan_stopped_while_it_checks_the_saved_list_looks_at_no_further_file() {
    use crate::saved::DURING_RECALL;
    let root = temp("stop-recall");
    let _remove = RemoveOnDrop(root.clone());
    drop(system(&root));
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false));
    cat.set_saved_list_dir(Some(root.join("list")));
    let stopped = Arc::clone(&cat);
    DURING_RECALL.set(Some(Box::new(move || {
        assert!(!stopped.stop(Duration::ZERO), "the scan runs");
        // Stays when no further file is looked at.
        DURING_RECALL.set(Some(Box::new(|| ())));
    })));
    assert_eq!((cat.rescan(), cat.completed_scans()), (0, 0));
    assert!(DURING_RECALL.take().is_some(), "the scan looked at another file");
}

/// A scan or a check that is stopped while a lister answers asks no further lister, complete ones included.
#[test]
fn a_stopped_scan_or_check_asks_no_further_lister() {
    let root = temp("stop-listers");
    let _remove = RemoveOnDrop(root.clone());
    for scanned in [false, true] {
        let (held, asked, release) = held_lister();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = || -> Lister {
            let calls = Arc::clone(&calls);
            Arc::new(move || {
                calls.fetch_add(1, Ordering::Relaxed);
                Vec::new()
            })
        };
        let cat = Catalog::new(linux_env(&root)).with_font_service(false).with_lister(held).with_lister(count()).with_complete_lister(count());
        let cat = Arc::new(cat);
        if scanned {
            release.send(()).unwrap();
            cat.rescan();
            asked.recv_timeout(PATIENCE).unwrap();
        }
        let before = calls.load(Ordering::Relaxed);
        assert_eq!(before, if scanned { 2 } else { 0 });
        let work = Arc::clone(&cat);
        let thread = std::thread::spawn(move || if scanned { work.font_services_changed() } else { work.rescan() > 0 });
        asked.recv_timeout(PATIENCE).unwrap();
        assert!(!cat.stop(Duration::ZERO), "the lister still holds it");
        drop(release);
        assert!(!thread.join().unwrap(), "scanned {scanned}");
        assert_eq!(calls.load(Ordering::Relaxed), before, "scanned {scanned}");
    }
}

/// A catalog that was stopped asks the system for nothing: no scan starts, and no check finds a change.
#[test]
fn a_stopped_catalog_starts_no_scan_and_finds_no_change() {
    let root = temp("stop-idle");
    let _remove = RemoveOnDrop(root.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let named = Arc::new(std::sync::Mutex::new(Vec::new()));
    let lister = |calls: &Arc<AtomicUsize>| -> Lister {
        let (calls, named) = (Arc::clone(calls), Arc::clone(&named));
        Arc::new(move || {
            calls.fetch_add(1, Ordering::Relaxed);
            named.lock().unwrap().clone()
        })
    };
    let new = |calls| Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(lister(calls)));

    let idle = new(&calls);
    assert!(idle.start_scan_with(|_| Err(std::io::ErrorKind::WouldBlock.into())).is_none());
    assert!(idle.stop(Duration::ZERO), "no scan started, so there is none to wait for");
    assert!(idle.start_background_scan().is_none());
    assert!(idle.families().is_empty());
    assert_eq!((calls.load(Ordering::Relaxed), idle.completed_scans()), (0, 0));

    let cat = new(&calls);
    cat.rescan();
    let on = root.join("manager/On.ttf");
    write(&on, font(&spec("Turned On", "Regular", 400)));
    named.lock().unwrap().push(on);
    write(&root.join("home/.local/share/craft-fonts/new/New.ttf"), font(&spec("New", "Regular", 400)));
    let changes = || [cat.installed_fonts_changed(), cat.font_services_changed(), cat.store_changed()];
    assert_eq!(changes(), [true; 3]);
    assert!(cat.stop(Duration::ZERO));
    let asked = calls.load(Ordering::Relaxed);
    assert_eq!(changes(), [false; 3]);
    assert_eq!((cat.rescan(), cat.completed_scans()), (0, 1));
    assert_eq!(calls.load(Ordering::Relaxed), asked);
}

/// An app adds its own fonts when it makes its font database: that must not wait for a scan of every installed font,
/// neither one it starts nor one running in the background. The installed faces join the added ones when a lookup
/// scans, and a rescan counts each listed face once.
#[test]
fn adding_fonts_does_not_wait_for_the_installed_fonts() {
    let root = temp("added");
    drop(system(&root));
    let (entered, scan_entered) = mpsc::channel();
    let (release, scan_released) = mpsc::channel::<()>();
    let scan_released = std::sync::Mutex::new(scan_released);
    let lister: Lister = Arc::new(move || {
        let _ = entered.send(());
        // The first scan stays here until the test sends on `release`; once it is dropped, scans go straight through.
        let _ = scan_released.lock().unwrap().recv();
        Vec::new()
    });
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(lister));
    let bold = cat.add_bytes(font(&spec("Test Sans", "Bold", 700)), Source::Bundled, &Limits::default()).unwrap();
    assert!(!cat.is_ready(), "adding started no scan");
    cat.scan_in_background();
    scan_entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let adding = Arc::clone(&cat);
    let (added, add_returned) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = added.send(adding.add_bytes(font(&spec("App Face", "Regular", 400)), Source::Bundled, &Limits::default()));
    });
    // The scan cannot end before `release` sends, so an add that returns now did not wait for it. The limit only stops a
    // test whose add waits.
    let returned = add_returned.recv_timeout(Duration::from_secs(10));
    release.send(()).unwrap();
    // Later scans (the rescans below) go straight through.
    drop(release);
    returned.expect("the add during the scan returned before the scan did").unwrap();
    assert_eq!(cat.styles("App Face").len(), 1);
    // The added Bold comes first; the installed file's Bold is another version of it, not another face.
    assert_eq!(cat.resolve("Test Sans", "Bold").map(|(f, _)| f), bold.first().cloned());
    assert_eq!(cat.versions(&bold[0]).len(), 2);
    let with_added = cat.rescan();
    assert_eq!(cat.remove_added(Source::Bundled), 2);
    assert_eq!(cat.rescan(), with_added - 1, "only the added face no installed file has was counted");
    assert!(cat.versions(&bold[0]).is_empty());
}

#[test]
fn notify_when_ready_fires_once_scan_completes_and_immediately_afterward() {
    let root = temp("notify_ready");
    drop(system(&root));
    let (entered, scan_entered) = mpsc::channel();
    let (release, scan_released) = mpsc::channel::<()>();
    let scan_released = std::sync::Mutex::new(scan_released);
    let lister: Lister = Arc::new(move || {
        let _ = entered.send(());
        let _ = scan_released.lock().unwrap().recv();
        Vec::new()
    });
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(lister));
    let (woke_tx, woke_rx) = mpsc::channel();
    cat.notify_when_ready(move || {
        let _ = woke_tx.send(1u32);
    });
    let handle = cat.start_background_scan().expect("starts scan");
    scan_entered.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(woke_rx.try_recv().is_err(), "callback waits until scan completes");

    release.send(()).unwrap();
    drop(release);
    handle.join().unwrap();
    assert_eq!(woke_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 1);

    let immediate = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&immediate);
    cat.notify_when_ready(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    assert_eq!(immediate.load(Ordering::Relaxed), 1, "ready catalog invokes callback immediately");
}

#[test]
fn notify_when_ready_drains_on_sync_ensure_and_survives_panic_until_retry_succeeds() {
    let root = temp("notify_ready_sync_and_panic");
    drop(system(&root));
    let sync_cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(Vec::new)));
    let sync_ran = Arc::new(AtomicUsize::new(0));
    let sync_flag = Arc::clone(&sync_ran);
    sync_cat.notify_when_ready(move || {
        sync_flag.fetch_add(1, Ordering::Relaxed);
    });
    assert_eq!(sync_ran.load(Ordering::Relaxed), 0);
    sync_cat.rescan();
    assert!(sync_cat.is_ready());
    assert_eq!(sync_ran.load(Ordering::Relaxed), 1, "rescan completing initial scan drains queued waiter");

    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let panic_lister: Lister = Arc::new(move || {
        assert!(counted.fetch_add(1, Ordering::Relaxed) > 0, "first attempt panics");
        Vec::new()
    });
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(panic_lister));
    let ready_calls = Arc::new(AtomicUsize::new(0));
    let ready_seen_during_call = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let failed_calls = Arc::new(AtomicUsize::new(0));
    let cat_for_cb = Arc::clone(&cat);
    let r_calls = Arc::clone(&ready_calls);
    let r_flag = Arc::clone(&ready_seen_during_call);
    let f_calls = Arc::clone(&failed_calls);
    cat.notify_when_ready(move || {
        r_calls.fetch_add(1, Ordering::Relaxed);
        r_flag.store(cat_for_cb.is_ready(), Ordering::Relaxed);
    });
    cat.notify_scan_failure(move || {
        f_calls.fetch_add(1, Ordering::Relaxed);
    });
    let first = cat.start_background_scan().expect("starts panicking scan");
    assert!(first.join().is_err());
    assert!(!cat.is_ready());
    assert_eq!(failed_calls.load(Ordering::Relaxed), 1, "failure wakeup notifies on panic");
    assert_eq!(ready_calls.load(Ordering::Relaxed), 0, "readiness callback stays pending after panic");

    let retry = cat.start_background_scan().expect("starts retry scan");
    retry.join().unwrap();
    assert!(cat.is_ready());
    assert_eq!(ready_calls.load(Ordering::Relaxed), 1, "pending readiness callback fires after successful retry");
    assert!(ready_seen_during_call.load(Ordering::Relaxed), "catalog is ready when readiness callback runs");
}

/// A target without threads (wasm32) can't start the scan's thread: the scan runs on the calling thread, so the catalog
/// becomes ready, lists the faces the app added and wakes its waiters, instead of a font picker waiting for good
/// (storytold/wordcraft#10441).
#[test]
fn without_threads_the_scan_runs_on_the_calling_thread() {
    let root = temp("no_threads");
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let lister: Lister = Arc::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
        Vec::new()
    });
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(lister));
    let bundled: &'static [u8] = Box::leak(font(&spec("Bundled Sans", "Regular", 400)).into_boxed_slice());
    cat.add_static(bundled, Source::Bundled).unwrap();
    cat.add_bytes(font(&spec("User Serif", "Regular", 400)), Source::User, &Limits::default()).unwrap();
    let woke = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&woke);
    cat.notify_when_ready(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    let no_threads = |_| Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
    assert!(cat.start_scan_with(no_threads).is_none(), "no thread was started");
    assert!(cat.is_ready(), "the scan ran without a thread");
    assert_eq!(woke.load(Ordering::Relaxed), 1, "the waiters were woken");
    let families = cat.families();
    assert!(["Bundled Sans", "User Serif"].iter().all(|f| families.iter().any(|g| g == f)), "the added faces are listed: {families:?}");
    // Asked again (a picker asks every frame until it is ready), nothing scans again.
    assert!(cat.start_scan_with(no_threads).is_none());
    assert_eq!(calls.load(Ordering::Relaxed), 1, "the catalog was scanned once");
}

/// An app's own fonts are in its binary: the catalog lists them from those bytes without a copy, and reads their faces
/// only when a lookup needs them.
#[test]
fn static_fonts_are_used_in_place_and_read_on_the_first_lookup() {
    let root = temp("static");
    let regular: &'static [u8] = Box::leak(font(&spec("Static Sans", "Regular", 400)).into_boxed_slice());
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let generation = cat.generation();
    cat.add_static(regular, Source::Bundled).unwrap();
    assert_eq!(cat.generation(), generation, "adding read no face and built no index");
    assert!(!cat.is_ready(), "adding started no scan");
    // The same font added as bytes afterwards is a later version: the static face stays the one listed.
    cat.add_bytes(regular.to_vec(), Source::Document, &Limits::default()).unwrap();
    let (face, matched) = cat.resolve("Static Sans", "Regular").unwrap();
    assert_eq!((face.source, matched), (Source::Bundled, Match::Exact));
    assert_eq!(cat.versions(&face).len(), 2);
    let data = cat.face_data(&face).unwrap();
    assert_eq!(data.bytes().as_ptr(), regular.as_ptr(), "the face uses the static bytes themselves");
    assert!(data.skrifa().is_some());
    // `load` gives an owned copy, shared while it is held.
    let (first, second) = (cat.load(&face).unwrap(), cat.load(&face).unwrap());
    assert!(Arc::ptr_eq(&first.bytes, &second.bytes));
    assert_eq!(&*first.bytes, regular);

    // Added after the first scan, a static font is read by the next change check, so caches keyed on the generation
    // see it.
    let bold: &'static [u8] = Box::leak(font(&spec("Static Sans", "Bold", 700)).into_boxed_slice());
    let before = cat.generation();
    cat.add_static(bold, Source::Bundled).unwrap();
    assert!(cat.generation() > before);
    assert_eq!(cat.changes_since(before).changed, ["Static Sans"]);
    assert_eq!(cat.styles("Static Sans").len(), 2);
    // No face limit applies: every face of a large collection is listed.
    let fonts: Vec<Vec<u8>> = (0..300).map(|i| font(&spec(Box::leak(format!("Many {i}").into_boxed_str()), "Regular", 400))).collect();
    cat.add_static(Box::leak(collection(&fonts).into_boxed_slice()), Source::Bundled).unwrap();
    assert_eq!(cat.family("many 299").as_deref(), Some("Many 299"));

    // A background scan reads them on its own thread: the lookup after it has nothing left to read.
    let other = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false));
    other.add_static(regular, Source::Bundled).unwrap();
    other.start_background_scan().expect("a scan thread").join().unwrap();
    let scanned = other.generation();
    assert_eq!(other.styles("Static Sans").len(), 1);
    assert_eq!(other.generation(), scanned, "the lookup built no index");

    assert!(matches!(cat.add_static(b"not a font", Source::Bundled), Err(FontFileError::NotAFont)));
    // A source removed before its static fonts were read takes them along.
    let late: &'static [u8] = Box::leak(font(&spec("Late Sans", "Regular", 400)).into_boxed_slice());
    cat.add_static(late, Source::User).unwrap();
    assert_eq!(cat.remove_added(Source::User), 0);
    assert_eq!(cat.family("Late Sans"), None);
}

/// A font the app stores compressed is listed from its metadata; its file is asked for only when a face is loaded.
#[test]
fn a_font_unpacked_later_is_listed_without_its_file() {
    let root = temp("unpacked_later");
    let metadata: &'static [u8] = Box::leak(font(&spec("Later Sans", "Regular", 400)).into_boxed_slice());
    let mut whole = metadata.to_vec();
    whole.extend_from_slice(b"rest");
    let whole: &'static [u8] = whole.leak();
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false));
    let asked = Arc::new(AtomicUsize::new(0));
    let (counter, reader) = (Arc::clone(&asked), Arc::downgrade(&cat));
    let file = move || {
        counter.fetch_add(1, Ordering::Relaxed);
        // The catalog's locks are free meanwhile: other threads can look fonts up while one is unpacked.
        assert!(reader.upgrade()?.family("Later Sans").is_some());
        Some(whole)
    };
    cat.add_unpacked_later(metadata, file, Source::Bundled).unwrap();
    let (face, matched) = cat.resolve("Later Sans", "Regular").unwrap();
    assert_eq!((face.source, matched), (Source::Bundled, Match::Exact));
    assert_eq!(asked.load(Ordering::Relaxed), 0, "listing the face asked for no file");
    assert_eq!(cat.face_data(&face).unwrap().bytes().as_ptr(), whole.as_ptr(), "the face uses the file's bytes themselves");
    let (first, second) = (cat.load(&face).unwrap(), cat.load(&face).unwrap());
    assert!(Arc::ptr_eq(&first.bytes, &second.bytes), "the copy is shared while it is held");
    assert_eq!(&*first.bytes, whole);
    let max = metadata.len() as u64;
    assert!(matches!(cat.load_within(&face, max), Err(FontFileError::TooLarge { .. })), "the limit is for the whole file");

    let damaged: &'static [u8] = Box::leak(font(&spec("Damaged Sans", "Regular", 400)).into_boxed_slice());
    cat.add_unpacked_later(damaged, || None, Source::Bundled).unwrap();
    let (face, _) = cat.resolve("Damaged Sans", "Regular").unwrap();
    assert!(matches!(cat.face_data(&face), Err(FontFileError::NotAFont)));
    assert!(matches!(cat.load(&face), Err(FontFileError::NotAFont)));
    assert!(matches!(cat.add_unpacked_later(b"not a font", || None, Source::Bundled), Err(FontFileError::NotAFont)));
}

/// With a complete lister, a system face found in a font folder that the lister does not name (a font the system keeps
/// for documents, or one the user turned off) is hidden: font lists leave its family out while lookups find it. The
/// font store's fonts, a family with one named face, and a scan where the lister names nothing keep every family listed.
#[test]
fn a_complete_lister_hides_the_unnamed_system_fonts_which_still_resolve() {
    let root = temp("complete");
    let env = FontEnv { os: Os::MacOs, root: root.clone(), home: Some(root.join("home")), ..Default::default() };
    let fonts = root.join("System/Library/Fonts");
    let listed = fonts.join("Listed.ttf");
    let mixed = fonts.join("MixedSans-Regular.ttf");
    let user = root.join("home/Library/Fonts/TurnedOff.ttf");
    write(&listed, font(&spec("Listed Sans", "Regular", 400)));
    write(&mixed, font(&spec("Mixed Sans", "Regular", 400)));
    write(&fonts.join("MixedSans-Bold.ttf"), font(&spec("Mixed Sans", "Bold", 700)));
    write(&fonts.join("Supplemental/DocOnly.ttf"), font(&spec("Doc Only Serif", "Regular", 400)));
    write(&fonts.join("Private.ttf"), font(&spec(".Private UI", "Regular", 400)));
    write(&user, font(&spec("Turned Off", "Regular", 400)));
    write(&font_store_dir(&env).unwrap().join("Store.ttf"), font(&spec("Store Sans", "Regular", 400)));
    // Two copies of one face; the platform lists the one that sorts last.
    write(&fonts.join("A/Dup.ttf"), font(&spec("Dup Sans", "Regular", 400)));
    write(&fonts.join("B/Dup.ttf"), font(&spec("Dup Sans", "Regular", 400)));
    let named = Arc::new(std::sync::Mutex::new(vec![listed, mixed, fonts.join("Private.ttf"), fonts.join("B/Dup.ttf")]));
    let lister = Arc::clone(&named);
    let cat = Catalog::new(env).with_font_service(false).with_complete_lister(Arc::new(move || lister.lock().unwrap().clone()));

    assert_eq!(&*cat.listed_families(), ["Dup Sans", "Listed Sans", "Mixed Sans", "Store Sans"]);
    assert!(cat.families().len() == 7 && cat.families().iter().any(|f| f == "Doc Only Serif"), "{:?}", cat.families());
    let dup = cat.faces().iter().find(|f| f.family == "Dup Sans").cloned().unwrap();
    assert!(!dup.is_hidden() && dup.path.as_deref() == Some(fonts.join("B/Dup.ttf").as_path()), "the listed copy is the one cataloged");
    assert_eq!(cat.versions(&dup).len(), 2);
    let (doc, matched) = cat.resolve("Doc Only Serif", "Regular").expect("a hidden family still resolves");
    assert!(doc.is_hidden() && matched == Match::Exact);
    assert!(cat.by_postscript_name("TurnedOff-Regular").is_some_and(|f| f.is_hidden()));
    assert!(!cat.resolve("Listed Sans", "Regular").unwrap().0.is_hidden());
    let styles = cat.styles("Mixed Sans");
    assert_eq!(styles.iter().map(|f| (f.style.as_str(), f.is_hidden())).collect::<Vec<_>>(), [("Regular", false), ("Bold", true)]);

    // Turning a font back on changes no file: the rescan still lists it, with a new generation.
    let before = cat.generation();
    named.lock().unwrap().push(user);
    cat.rescan();
    assert!(cat.listed_families().iter().any(|f| f == "Turned Off") && cat.generation() > before);

    // A platform that lists nothing hides nothing.
    named.lock().unwrap().clear();
    cat.rescan();
    assert_eq!(cat.listed_families().len(), 6, "{:?}", cat.listed_families());
}

/// A link inside a folder a complete lister names lists the font it leads to, also when that font lies outside the
/// folder and the walk of the font folders found the folder or the font first.
#[cfg(unix)]
#[test]
fn a_complete_lister_lists_the_fonts_linked_from_a_named_folder() {
    let root = temp("complete-links");
    let env = FontEnv { os: Os::MacOs, root: root.clone(), home: Some(root.join("home")), ..Default::default() };
    let fonts = root.join("System/Library/Fonts");
    let outside = root.join("available");
    let inside = fonts.join("Named");
    write(&fonts.join("Targets/Outer.ttf"), font(&spec("Outer Sans", "Regular", 400)));
    write(&fonts.join("Targets/Inner.ttf"), font(&spec("Inner Sans", "Regular", 400)));
    write(&fonts.join("Hidden.ttf"), font(&spec("Hidden Sans", "Regular", 400)));
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&inside).unwrap();
    std::os::unix::fs::symlink(fonts.join("Targets/Outer.ttf"), outside.join("Outer.ttf")).unwrap();
    std::os::unix::fs::symlink(fonts.join("Targets/Inner.ttf"), inside.join("Inner.ttf")).unwrap();
    let named = vec![outside, inside];
    let cat = Catalog::new(env).with_font_service(false).with_complete_lister(Arc::new(move || named.clone()));

    assert_eq!(&*cat.listed_families(), ["Inner Sans", "Outer Sans"]);
    assert!(cat.resolve("Hidden Sans", "Regular").is_some_and(|(f, _)| f.is_hidden()));
}

#[test]
fn static_faces_do_not_count_toward_the_added_face_limit() {
    let root = temp("static-limit");
    let regular: &'static [u8] = Box::leak(font(&spec("Static Sans", "Regular", 400)).into_boxed_slice());
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.add_static(regular, Source::Bundled).unwrap();
    assert!(cat.resolve("Static Sans", "Regular").is_some());

    let limits = Limits { max_added_faces: 1, ..Limits::default() };
    cat.add_bytes(regular.to_vec(), Source::Document, &limits).unwrap();
    assert!(matches!(cat.add_bytes(regular.to_vec(), Source::Document, &limits), Err(FontFileError::TooManyFaces { .. })));

    assert_eq!(cat.remove_added(Source::Bundled), 1);
    assert!(matches!(cat.add_bytes(regular.to_vec(), Source::Document, &limits), Err(FontFileError::TooManyFaces { .. })));
    assert_eq!(cat.remove_added(Source::Document), 1);
    cat.add_bytes(regular.to_vec(), Source::Document, &limits).unwrap();
}

/// Ubuntu Regular: a real font, with every table a drawing face has.
const UBUNTU: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../font-subset/tests/data/ubuntu/Ubuntu-Regular.ttf");

#[test]
fn color_bitmap_registration_preserves_outline_fonts_and_session_limits() {
    let root = temp("bitmap-session-limits");
    let bytes = std::fs::read(UBUNTU).unwrap();
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let limits = Limits { max_added_faces: 1, ..Limits::default() };
    let faces = cat.add_bytes_with_color_bitmaps(bytes.clone(), Source::User, &limits).unwrap();
    assert_eq!(faces.len(), 1);
    assert_eq!(faces[0].outlines, Outlines::TrueType);
    assert!(matches!(cat.add_bytes_with_color_bitmaps(bytes, Source::User, &limits), Err(FontFileError::TooManyFaces { .. })));
}

#[test]
fn a_face_of_a_collection_loads_alone_from_its_own_tables() {
    use skrifa::MetadataProvider as _;
    use skrifa::raw::TableProvider as _;
    let ubuntu = std::fs::read(UBUNTU).unwrap();
    let ttc = collection(&[font(&spec("Before Sans", "Regular", 400)), ubuntu.clone()]);
    let file = temp("single-face").join("two.ttc");
    write(&file, &ttc);
    let cat = Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false);
    let faces = cat.add_file(&file, Source::Document, &Limits::default()).unwrap();
    let face = faces.iter().find(|f| f.index == 1).unwrap();
    let alone = cat.load_single(face).unwrap();
    assert!(alone.bytes.len() < ttc.len(), "only the face's tables are read");
    let sum = alone.bytes.as_chunks::<4>().0.iter().fold(0u32, |sum, word| sum.wrapping_add(u32::from_be_bytes(*word)));
    assert_eq!(sum, 0xB1B0_AFBA, "the rebuilt font's checksum adjustment matches its layout");
    let (alone, whole) = (skrifa::FontRef::from_index(&alone.bytes, alone.index).unwrap(), skrifa::FontRef::new(&ubuntu).unwrap());
    assert_eq!(alone.maxp().unwrap().num_glyphs(), whole.maxp().unwrap().num_glyphs());
    assert!(alone.charmap().mappings().eq(whole.charmap().mappings()), "the face maps the same characters to the same glyphs");
}

#[test]
fn a_damaged_collection_gives_a_whole_face_or_an_error() {
    let ttc = collection(&[font(&spec("First Sans", "Regular", 400)), font(&spec("Second Sans", "Bold", 700))]);
    let read = |bytes: &[u8], len: usize, index: u32| crate::single_face::read(&mut std::io::Cursor::new(bytes), len as u64, index, 1 << 20);
    let parses = |result: Result<Vec<u8>, FontFileError>| match result {
        Ok(font) => skrifa::FontRef::new(&font).is_ok(),
        Err(_) => true,
    };
    for index in 0..3 {
        for end in 0..ttc.len() {
            assert!(parses(read(&ttc[..end], end, index)), "cut at {end}");
            // A file that shrank after its length was read.
            assert!(parses(read(&ttc[..end], ttc.len(), index)), "shrank to {end}");
        }
        for at in 0..ttc.len() {
            let mut damaged = ttc.clone();
            damaged[at] = 0xff;
            assert!(parses(read(&damaged, damaged.len(), index)), "byte {at}");
        }
    }
    let limited = crate::single_face::read(&mut std::io::Cursor::new(&ttc), ttc.len() as u64, 1, 64);
    assert!(matches!(limited, Err(FontFileError::TooLarge { .. })), "the font is held to the limit");
}

#[test]
fn readers_never_hold_more_than_the_budget_together() {
    use crate::catalog::ReadBudget;
    use std::sync::atomic::AtomicU64;
    let budget = ReadBudget::with_limit(100);
    let (now, most) = (AtomicU64::new(0), AtomicU64::new(0));
    std::thread::scope(|scope| {
        for bytes in [60, 60, 40, 30, 100, 500, 0, 10] {
            let (budget, now, most) = (&budget, &now, &most);
            scope.spawn(move || {
                let grant = budget.take(bytes);
                let held = now.fetch_add(grant.bytes, Ordering::SeqCst) + grant.bytes;
                most.fetch_max(held, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(5));
                now.fetch_sub(grant.bytes, Ordering::SeqCst);
            });
        }
    });
    assert!(most.load(Ordering::SeqCst) <= 100);
    assert_eq!(*budget.held.lock().unwrap(), 0);
}

#[test]
fn a_read_larger_than_the_budget_goes_ahead_alone() {
    use crate::catalog::ReadBudget;
    let budget = ReadBudget::with_limit(100);
    let big = budget.take(1000);
    assert_eq!(big.bytes, 100);
    drop(big);
    let small = budget.take(10);
    assert_eq!(*budget.held.lock().unwrap(), 10);
    drop(small);
    assert_eq!(*budget.held.lock().unwrap(), 0);
}
