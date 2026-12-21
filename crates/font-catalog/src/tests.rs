use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use write_fonts::FontBuilder;
use write_fonts::tables::fvar::{AxisInstanceArrays, Fvar, InstanceRecord, VariationAxisRecord};
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::tables::os2::{Os2, SelectionFlags};
use write_fonts::types::{Fixed, NameId, Tag};

use crate::*;

/// A test font: only the tables the catalog reads, and an empty `glyf` so it counts as drawable.
#[derive(Clone)]
struct Spec {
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
    /// Further tables, each four zero bytes: `CFF ` for CFF outlines (with `outlines` off), colour tables.
    tables: Vec<[u8; 4]>,
    /// The PostScript name, else `<family>-<style>` without spaces.
    postscript: Option<&'static str>,
    /// WWS family and style (name IDs 21 and 22).
    wws: Option<(&'static str, &'static str)>,
}

fn spec(family: &'static str, style: &'static str, weight: u16) -> Spec {
    Spec {
        family,
        style,
        legacy: None,
        ja: None,
        legacy_ja: None,
        weight,
        width: 5,
        italic: false,
        fs_type: 0,
        instances: vec![],
        outlines: true,
        tables: vec![],
        postscript: None,
        wws: None,
    }
}

fn font(s: &Spec) -> Vec<u8> {
    let mut records = Vec::new();
    let mut add = |lang: u16, id: u16, text: String| records.push(NameRecord::new(3, 1, lang, NameId::new(id), text.into()));
    let ps = s.postscript.map_or_else(|| format!("{}-{}", s.family.replace(' ', ""), s.style.replace(' ', "")), str::to_owned);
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
    if let Some((family, style)) = s.wws {
        add(0x409, 21, family.into());
        add(0x409, 22, style.into());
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
    for tag in &s.tables {
        builder.add_raw(Tag::new(tag), vec![0u8; 4]);
    }
    builder.build()
}

/// A font collection of `fonts`: their table directories, with offsets moved to the new file.
fn collection(fonts: &[Vec<u8>]) -> Vec<u8> {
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

fn temp(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("craft-font-catalog-{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(path: &Path, data: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

/// A Linux system under `root` with no fontconfig configuration and no other XDG folders.
fn linux_env(root: &Path) -> FontEnv {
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
fn system(root: &Path) -> Arc<Catalog> {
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
    let service = root.join("service/.hidden/f1");
    write(&service, font(&Spec { fs_type: 2, ..spec("Service Font", "Regular", 400) }));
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

/// Overwrites the file at `path` in place (same file, no rename), as a font editor exporting over the same name does,
/// and moves its modification time `later` past the old one.
fn rewrite_in_place(path: &Path, data: &[u8], later: Duration) {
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
    // A FIFO swapped in after a caller's check is read as no font without waiting for a writer, on the targets whose
    // `O_NONBLOCK` the open sets.
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly",
        target_os = "haiku"
    ))]
    assert!(read_faces(&file, Source::Document).is_empty());
}

/// Loading a face whose file is now a FIFO does not wait for a writer: bytes still held are used, as for a removed
/// file, and with none held the load fails.
#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly",
    target_os = "haiku"
))]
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

/// A scoped file's face loads from the bytes still held once its file is gone, as an added file's does, until its
/// scope is removed.
#[test]
fn loading_a_scoped_face_whose_file_is_gone_uses_held_bytes() {
    let root = temp("load-scoped-gone");
    let _remove = RemoveOnDrop(root.clone());
    let path = root.join("Draft.ttf");
    write(&path, font(&spec("Draft Sans", "Regular", 400)));
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false));
    let scope = cat.new_scope();
    let faces = cat.add_scoped_file(scope, &path, Source::Document, &Limits::default()).unwrap();
    let view = cat.view(scope);
    let held = view.load(&faces[0]).unwrap();
    std::fs::remove_file(&path).unwrap();

    assert!(Arc::ptr_eq(&held.bytes, &view.load(&faces[0]).unwrap().bytes));
    cat.remove_scope(scope);
    assert!(view.load(&faces[0]).is_err(), "a removed scope's face doesn't load from held bytes");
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
struct RemoveOnDrop(PathBuf);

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
    // Another family loads separately, and a rescan makes the next load read again.
    assert_eq!(cat.load_family("Test Sans").len(), 5);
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
    let mut faces = crate::scan::file_faces(&path, Limits::default().max_file_bytes, Source::App);
    earlier.record_parse(&path, &mut faces);

    assert_eq!(faces[0].info.family, "Other Sans");
    assert!(faces[0].info.indexed_stamp.for_fallback().is_none());
}

#[test]
fn shape_plan_cache_reuses_and_evicts_plans() {
    let data = font(&spec("Test", "Regular", 400));
    let face = harfrust::FontRef::from_index(&data, 0).unwrap();
    let shaper_data = harfrust::ShaperData::new(&face);
    let shaper = shaper_data.shaper(&face).build();
    let cache = ShapePlanCache::default();
    let make = |language: &harfrust::Language| cache.get_or_create(&shaper, None, harfrust::Direction::LeftToRight, None, Some(language), &[]);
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

/// A face is a colour face when it has a `COLR`, `SVG `, `CBDT` or `sbix` table, read from a scanned file's table
/// directory and from an added font's data alike.
#[test]
fn colour_tables_mark_a_face_as_colour() {
    let root = temp("colour");
    let dir = root.join("usr/share/fonts/colour");
    let fixtures = [("Colour COLR", *b"COLR"), ("Colour SVG", *b"SVG "), ("Colour CBDT", *b"CBDT"), ("Colour sbix", *b"sbix")];
    for (family, tag) in fixtures {
        write(&dir.join(format!("{family}.ttf")), font(&Spec { tables: vec![tag], ..spec(family, "Regular", 400) }));
    }
    write(&dir.join("Plain.ttf"), font(&spec("Plain Sans", "Regular", 400)));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let added = Spec { tables: vec![*b"sbix"], ..spec("Added Colour", "Regular", 400) };
    cat.add_bytes(font(&added), Source::User, &Limits::default()).unwrap();
    cat.add_bytes(font(&spec("Added Plain", "Regular", 400)), Source::User, &Limits::default()).unwrap();
    let colour: HashSet<String> = cat.faces().iter().filter(|f| f.color).map(|f| f.family.clone()).collect();
    let expected: HashSet<String> = fixtures.iter().map(|(family, _)| family.to_string()).chain(["Added Colour".to_string()]).collect();
    assert_eq!(colour, expected);
    assert!(cat.resolve("Plain Sans", "Regular").is_some_and(|(f, _)| !f.color));
}

/// `"F (TT)"` and `"F (OTF)"` pick the family's faces of that technology; T1 takes any, and a suffix the family has
/// no faces of falls back to the whole family. A PostScript name with a suffix works the same way.
#[test]
fn a_format_suffix_picks_the_familys_faces_of_that_technology() {
    let root = temp("suffix");
    let dir = root.join("usr/share/fonts/suffix");
    let cff = |s: Spec| Spec { outlines: false, tables: vec![*b"CFF "], ..s };
    write(&dir.join("Dual-TT.ttf"), font(&Spec { postscript: Some("DualSansTT-Regular"), ..spec("Dual Sans", "Regular", 400) }));
    write(&dir.join("Dual-CFF.otf"), font(&cff(spec("Dual Sans", "Regular", 400))));
    write(&dir.join("Mono.otf"), font(&cff(spec("Mono Sans", "Regular", 400))));
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let faces = cat.styles("Dual Sans");
    assert_eq!(faces.len(), 2);
    assert_ne!(faces[0].outlines, faces[1].outlines);
    let outlines = |name: &str| cat.resolve(name, "Regular").map(|(f, _)| f.outlines);
    for face in &faces {
        let suffix = format_suffix(face);
        assert_eq!(outlines(&format!("Dual Sans ({suffix})")), Some(face.outlines));
        assert_eq!(cat.by_postscript_name(&format!("DualSans-Regular ({suffix})")).map(|f| f.outlines), Some(face.outlines));
    }
    assert_eq!(outlines("Dual Sans (ttf)"), outlines("Dual Sans (TT)"));
    assert!(outlines("Dual Sans (t1)").is_some());
    assert_eq!(cat.resolve("Mono Sans (TT)", "Regular").map(|(f, _)| f.family), Some("Mono Sans".into()));
}

/// The WWS and format suffix rules come after every older rule: with faces added whose WWS names are another face's
/// family, legacy or PostScript name, and a family whose own name ends in a suffix, every name that resolved resolves to
/// the same face.
#[test]
fn names_that_resolve_keep_their_face_beside_wws_and_suffixed_names() {
    let root = temp("keep");
    let cat = system(&root);
    let names = [
        ("TEST SANS", "bold"),
        ("Test Sans", ""),
        ("Test Sans", "Semibold"),
        ("Test Sans", "Bold Italic"),
        ("Test Sans", "Book Condensed"),
        ("Test Sans Light", "Regular"),
        ("Test Gothic W3", "Regular"),
        ("テストゴシック", "W3"),
        ("Test Sans Bold", ""),
        ("TestSans-Bold", "Regular"),
        ("Test Variable", "Thin"),
        ("Host Serif", "Bold"),
        ("Store Face", "Regular"),
    ];
    let resolve_all = || names.map(|(name, style)| cat.resolve(name, style).map(|(f, m)| (f.family, f.style, f.path, m)));
    let before = resolve_all();
    assert!(before.iter().all(Option::is_some));
    let added = [
        Spec { wws: Some(("Test Sans", "Bold")), ..spec("Clash Sans", "Bold", 700) },
        Spec { wws: Some(("Test Sans Light", "Regular")), ..spec("Clash Sans", "Light", 300) },
        Spec { wws: Some(("TestSans-Bold", "Regular")), ..spec("Clash Sans", "Black", 900) },
        Spec { outlines: false, tables: vec![*b"CFF "], ..spec("Test Sans (TT)", "Regular", 400) },
    ];
    for s in &added {
        cat.add_bytes(font(s), Source::User, &Limits::default()).unwrap();
    }
    assert_eq!(resolve_all(), before);
    assert_eq!(cat.resolve("Test Sans (TT)", "Regular").map(|(f, _)| f.family), Some("Test Sans (TT)".into()));
}

/// A WWS family with its WWS style (name IDs 21 and 22) finds the face, where no older rule knows the name.
#[test]
fn a_wws_family_and_style_resolve_to_their_face() {
    let cat = Catalog::new(linux_env(&temp("wws"))).with_font_service(false);
    let faces = [
        Spec { width: 3, wws: Some(("Wide Sans Condensed", "Bold")), ..spec("Wide Sans", "Bold Condensed", 700) },
        Spec { width: 3, wws: Some(("Wide Sans Condensed", "Book")), ..spec("Wide Sans", "Book Condensed", 400) },
        spec("Wide Sans", "Bold", 700),
    ];
    for s in &faces {
        cat.add_bytes(font(s), Source::User, &Limits::default()).unwrap();
    }
    let found = |name: &str, style: &str| cat.resolve(name, style).map(|(f, m)| (f.style, m));
    assert_eq!(found("Wide Sans Condensed", "Bold"), Some(("Bold Condensed".into(), Match::Exact)));
    assert_eq!(found("Wide Sans Condensed", "Book"), Some(("Book Condensed".into(), Match::Exact)));
}

/// Empty, very long and out-of-bounds WWS names (name IDs 21 and 22) scan without a panic, and the faces are listed.
#[test]
fn damaged_wws_names_scan_and_are_listed() {
    let long = utf16(&"W".repeat(30_000));
    let mut past_end = raw_name_font(&[(3, 1, 0x409, 1, utf16("Hostile Past")), (3, 1, 0x409, 21, utf16("W")), (3, 1, 0x409, 22, utf16("W"))]);
    // The lengths of the name ID 21 and 22 records run past the end of the `name` table.
    let tables = usize::from(u16::from_be_bytes([past_end[4], past_end[5]]));
    let dir = (0..tables).map(|t| 12 + 16 * t).find(|at| &past_end[*at..*at + 4] == b"name").unwrap();
    let name = u32::from_be_bytes(past_end[dir + 8..dir + 12].try_into().unwrap()) as usize;
    for record in [1, 2] {
        let at = name + 6 + 12 * record + 8;
        past_end[at..at + 2].copy_from_slice(&u16::MAX.to_be_bytes());
    }
    let fonts = [
        raw_name_font(&[(3, 1, 0x409, 1, utf16("Hostile Empty")), (3, 1, 0x409, 21, vec![]), (3, 1, 0x409, 22, vec![])]),
        raw_name_font(&[(3, 1, 0x409, 1, utf16("Hostile Long")), (3, 1, 0x409, 21, long.clone()), (3, 1, 0x409, 22, long)]),
        past_end,
    ];
    let cat = Catalog::new(linux_env(&temp("hostile-wws"))).with_font_service(false);
    for data in fonts {
        cat.add_bytes(data, Source::User, &Limits::default()).unwrap();
    }
    let listed = cat.listed_families();
    for family in ["Hostile Empty", "Hostile Long", "Hostile Past"] {
        assert!(listed.iter().any(|f| f == family), "{family} is listed");
    }
}

#[test]
fn a_scoped_face_is_seen_only_through_its_own_view() {
    let cat = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let limits = Limits::default();
    cat.add_bytes(font(&spec("Test Sans", "Regular", 400)), Source::User, &limits).unwrap();
    let (one, two) = (cat.new_scope(), cat.new_scope());
    // The global face's family, style and PostScript name, told apart by its scope.
    let scoped = cat.add_scoped_bytes(one, font(&spec("Test Sans", "Regular", 500)), Source::Document, &limits).unwrap();
    cat.add_scoped_bytes(two, font(&spec("Doc Serif", "Regular", 400)), Source::Document, &limits).unwrap();
    let (view_one, view_two) = (cat.view(one), cat.view(two));
    let scope_of = |face: Option<FaceInfo>| face.map(|f| f.scope());

    assert_eq!(view_one.by_postscript_name("TestSans-Regular"), scoped.first().cloned());
    assert_eq!(scope_of(view_one.resolve("Test Sans", "Regular").map(|(f, _)| f)), Some(Some(one)));
    assert_eq!(view_one.styles("Test Sans").len(), 1, "the scoped face supersedes the global one");
    assert_eq!(view_one.faces().first().and_then(FaceInfo::scope), Some(one), "the scope's faces come first");
    // The catalog and another scope's view find the global face.
    assert_eq!(scope_of(cat.by_postscript_name("TestSans-Regular")), Some(None));
    assert_eq!(scope_of(view_two.by_postscript_name("TestSans-Regular")), Some(None));
    assert!(cat.faces().iter().all(|f| f.scope().is_none()));
    assert_eq!(cat.family("Doc Serif"), None);
    assert_eq!(view_one.family("Doc Serif"), None);
    assert!(view_two.families().iter().any(|f| f == "Doc Serif"));

    assert_eq!(cat.remove_scope(one), scoped.len());
    assert_eq!(scope_of(view_one.by_postscript_name("TestSans-Regular")), Some(None), "the global face is back");
    assert!(view_two.family("Doc Serif").is_some(), "the other scope keeps its faces");
}

#[test]
fn scoped_changes_move_the_views_generation_and_not_the_catalogs() {
    let cat = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    cat.rescan();
    let scope = cat.new_scope();
    let view = cat.view(scope);
    let (global, empty) = (cat.generation(), view.generation());
    cat.add_scoped_bytes(scope, font(&spec("Doc Serif", "Regular", 400)), Source::Document, &Limits::default()).unwrap();
    let added = view.generation();
    assert_ne!(added, empty);
    cat.remove_scope(scope);
    assert_ne!(view.generation(), added);
    assert_ne!(view.generation(), empty, "a removed scope's generation doesn't go back");
    assert_eq!(cat.generation(), global);
}

/// A name with a format suffix whose family has no face of that technology finds another technology's face, which only
/// stands in for the font: not an exact match, whichever kind of name carries the suffix.
#[test]
fn a_suffix_the_family_has_no_face_of_is_not_an_exact_match() {
    let cat = Catalog::new(linux_env(&temp("suffix-missing"))).with_font_service(false);
    cat.add_bytes(font(&Spec { outlines: false, tables: vec![*b"CFF "], ..spec("Mono Sans", "Regular", 400) }), Source::User, &Limits::default())
        .unwrap();
    for name in ["Mono Sans (TT)", "Mono Sans Regular (TT)", "MonoSans-Regular (TT)"] {
        let found = cat.resolve(name, "Regular");
        assert!(found.is_some(), "{name} finds the family");
        assert_ne!(found.map(|(_, m)| m), Some(Match::Exact), "{name}");
    }
    assert_eq!(cat.resolve("Mono Sans (OTF)", "Regular").map(|(_, m)| m), Some(Match::Exact));
}

/// A colour table whose directory record points past the end of the file marks no colour face, whether the face was
/// scanned from the file or added as bytes.
#[test]
fn a_colour_table_past_the_end_of_the_file_is_read_alike_from_files_and_bytes() {
    let mut data = font(&Spec { tables: vec![*b"COLR"], ..spec("Broken Colour", "Regular", 400) });
    let tables = usize::from(u16::from_be_bytes([data[4], data[5]]));
    let at = (0..tables).map(|t| 12 + 16 * t).find(|at| &data[*at..*at + 4] == b"COLR").unwrap();
    let past = (data.len() as u32 + 64).to_be_bytes();
    data[at + 8..at + 12].copy_from_slice(&past);
    let root = temp("colour-past-end");
    write(&root.join("usr/share/fonts/broken/Broken.ttf"), &data);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    let added = cat.add_bytes(data, Source::User, &Limits::default()).unwrap();
    let scanned = cat.scanned_faces();
    assert_eq!(scanned.len(), 1);
    assert_eq!(scanned.iter().map(|f| f.color).collect::<Vec<_>>(), added.iter().map(|f| f.color).collect::<Vec<_>>());
}

/// A view built once sees a font added to the catalog afterwards.
#[test]
fn a_view_sees_a_font_added_to_the_catalog_after_it_was_read() {
    let cat = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let scope = cat.new_scope();
    cat.add_scoped_bytes(scope, font(&spec("Doc Serif", "Regular", 400)), Source::Document, &Limits::default()).unwrap();
    let view = cat.view(scope);
    assert!(view.family("Later Sans").is_none());
    cat.add_bytes(font(&spec("Later Sans", "Regular", 400)), Source::User, &Limits::default()).unwrap();
    assert!(view.family("Later Sans").is_some());
    assert!(view.family("Doc Serif").is_some(), "the scope keeps its own faces");
}

/// [`Limits::max_added_faces`] holds each scope to its own count, apart from other scopes and the catalog's added faces.
#[test]
fn each_scope_is_held_to_the_added_face_limit_on_its_own() {
    let cat = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    let limits = Limits { max_added_faces: 1, ..Limits::default() };
    let (one, two) = (cat.new_scope(), cat.new_scope());
    cat.add_scoped_bytes(one, font(&spec("Doc Serif", "Regular", 400)), Source::Document, &limits).unwrap();
    let over = cat.add_scoped_bytes(one, font(&spec("Doc Serif", "Bold", 700)), Source::Document, &limits);
    assert!(matches!(over, Err(FontFileError::TooManyFaces { .. })));
    assert!(cat.view(one).styles("Doc Serif").len() == 1, "the refused face isn't added");
    assert!(cat.add_scoped_bytes(two, font(&spec("Doc Serif", "Bold", 700)), Source::Document, &limits).is_ok());
    assert!(cat.add_bytes(font(&spec("Doc Serif", "Bold", 700)), Source::User, &limits).is_ok());
}

/// A scoped face with no PostScript name supersedes the catalog's face of its family and style.
#[test]
fn a_scoped_face_without_a_postscript_name_supersedes_by_family_and_style() {
    let cat = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    cat.add_bytes(font(&spec("Bare Sans", "Regular", 400)), Source::User, &Limits::default()).unwrap();
    let scope = cat.new_scope();
    let bare = raw_name_font(&[(3, 1, 0x409, 1, utf16("Bare Sans")), (3, 1, 0x409, 2, utf16("Regular"))]);
    let scoped = cat.add_scoped_bytes(scope, bare, Source::Document, &Limits::default()).unwrap();
    assert!(scoped.iter().all(|f| f.postscript_name.is_none()));
    let styles = cat.view(scope).styles("Bare Sans");
    assert_eq!(styles.len(), 1, "one face of the family and style");
    assert!(styles.iter().all(|f| f.scope() == Some(scope)), "the scope's face is the one kept");
    assert!(cat.styles("Bare Sans").iter().all(|f| f.scope().is_none()), "the catalog keeps its own face");
}

/// A view loads its scope's faces of a family, though the catalog has loaded its own faces of that family already.
#[test]
fn a_view_loads_the_scopes_faces_of_a_family_the_catalog_loaded() {
    let cat = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    cat.add_bytes(font(&spec("Test Sans", "Regular", 400)), Source::User, &Limits::default()).unwrap();
    cat.add_bytes(font(&spec("Plain Serif", "Regular", 400)), Source::User, &Limits::default()).unwrap();
    let scope = cat.new_scope();
    cat.add_scoped_bytes(scope, font(&spec("Test Sans", "Regular", 500)), Source::Document, &Limits::default()).unwrap();
    let view = cat.view(scope);
    assert!(cat.load_family("Test Sans").iter().all(|f| f.info.scope().is_none()));
    let loaded = view.load_family("Test Sans");
    assert!(!loaded.is_empty());
    assert!(loaded.iter().all(|f| f.info.scope() == Some(scope)));
    assert_eq!(view.load_family("Plain Serif").len(), cat.load_family("Plain Serif").len());
}
