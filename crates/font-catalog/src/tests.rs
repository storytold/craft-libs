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
}

fn spec(family: &'static str, style: &'static str, weight: u16) -> Spec {
    Spec { family, style, legacy: None, ja: None, legacy_ja: None, weight, width: 5, italic: false, fs_type: 0, instances: vec![], outlines: true }
}

fn font(s: &Spec) -> Vec<u8> {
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
    names.push((4, "Typo Family Regular".into()));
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
    use crate::catalog::read_capped;
    let path = std::env::temp_dir().join(format!("craft-font-catalog-cap-{}", std::process::id()));
    std::fs::write(&path, b"0123456789").unwrap();
    assert_eq!(read_capped(&path, 10).unwrap(), b"0123456789");
    assert!(matches!(read_capped(&path, 9), Err(FontFileError::TooLarge { size: 10, max: 9 })));
    assert!(matches!(read_capped(&path.with_extension("missing"), 9), Err(FontFileError::Io(_))));
    let _ = std::fs::remove_file(&path);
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

fn font_with_names(mut records: Vec<NameRecord>, weight: u16, italic: bool) -> Vec<u8> {
    records.sort_by_key(|r| (r.platform_id, r.encoding_id, r.language_id, r.name_id));
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).unwrap();
    let os2 = Os2 {
        us_weight_class: weight,
        us_width_class: 5,
        fs_type: 0,
        fs_selection: if italic { SelectionFlags::ITALIC } else { SelectionFlags::REGULAR },
        ul_code_page_range_1: Some(1),
        ul_code_page_range_2: Some(0),
        ..Default::default()
    };
    builder.add_table(&os2).unwrap();
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    builder.build()
}

fn font_with_raw_name(name_table: Vec<u8>) -> Vec<u8> {
    let mut builder = FontBuilder::new();
    builder.add_raw(Tag::new(b"name"), name_table);
    let os2 = Os2 {
        us_weight_class: 400,
        us_width_class: 5,
        fs_type: 0,
        fs_selection: SelectionFlags::REGULAR,
        ul_code_page_range_1: Some(1),
        ul_code_page_range_2: Some(0),
        ..Default::default()
    };
    builder.add_table(&os2).unwrap();
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    builder.build()
}

fn utf16be(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn raw_name_table(entries: &[(u16, u16, u16, u16, &[u8])], lang_tags: &[&str]) -> Vec<u8> {
    let format: u16 = if lang_tags.is_empty() { 0 } else { 1 };
    let lang_section = if lang_tags.is_empty() { 0 } else { 2 + 4 * lang_tags.len() };
    let storage_offset = u16::try_from(6 + 12 * entries.len() + lang_section).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(&format.to_be_bytes());
    out.extend_from_slice(&u16::try_from(entries.len()).unwrap().to_be_bytes());
    out.extend_from_slice(&storage_offset.to_be_bytes());
    let mut storage = Vec::new();
    let mut intern = |bytes: &[u8]| -> (u16, u16) {
        if let Some(pos) = (!bytes.is_empty()).then(|| storage.windows(bytes.len()).position(|w| w == bytes)).flatten() {
            return (u16::try_from(bytes.len()).unwrap(), u16::try_from(pos).unwrap());
        }
        let off = u16::try_from(storage.len()).unwrap();
        storage.extend_from_slice(bytes);
        (u16::try_from(bytes.len()).unwrap(), off)
    };
    for &(plat, enc, lang, nid, bytes) in entries {
        let (len, off) = intern(bytes);
        for v in [plat, enc, lang, nid, len, off] {
            out.extend_from_slice(&v.to_be_bytes());
        }
    }
    if !lang_tags.is_empty() {
        out.extend_from_slice(&u16::try_from(lang_tags.len()).unwrap().to_be_bytes());
        for tag in lang_tags {
            let bytes = utf16be(tag);
            let (len, off) = intern(&bytes);
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(&off.to_be_bytes());
        }
    }
    out.extend_from_slice(&storage);
    out
}

#[test]
fn forked_thai_it9_family_coexists_with_parent_in_both_path_orders() {
    let styles = [
        ("Regular", "Regular", 400u16, false),
        ("Bold", "Bold", 700, false),
        ("Italic", "Italic", 400, true),
        ("Bold Italic", "BoldItalic", 700, true),
    ];
    let make_it9 = |style: &str, weight: u16, italic: bool| {
        let records = vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "TH SarabunIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), style.to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "THSarabunIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "THSarabunIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "TH SarabunPSK".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), style.to_string().into()),
            NameRecord::new(1, 0, 0, NameId::new(1), "TH SarabunPSK".to_string().into()),
            NameRecord::new(1, 0, 0, NameId::new(2), style.to_string().into()),
            NameRecord::new(1, 0, 0, NameId::new(4), "TH SarabunPSK".to_string().into()),
            NameRecord::new(1, 0, 0, NameId::new(6), "TH SarabunPSK".to_string().into()),
            NameRecord::new(1, 0, 0, NameId::new(16), "TH SarabunPSK".to_string().into()),
            NameRecord::new(1, 0, 0, NameId::new(17), style.to_string().into()),
        ];
        font_with_names(records, weight, italic)
    };

    let it9_regular = make_it9("Regular", 400, false);
    let sfnt_faces = crate::sfnt::read_faces_bytes(&it9_regular);
    assert_eq!(sfnt_faces.len(), 1);
    assert_eq!(sfnt_faces[0].family, "TH SarabunIT๙");

    for (label, it9_dir, psk_dir) in [("it9-first", "a_users", "z_windows"), ("psk-first", "z_users", "a_windows")] {
        let root = temp(&format!("thai-it9-{label}"));
        let dir = root.join("fonts");
        for &(style, tag, weight, italic) in &styles {
            write(&dir.join(it9_dir).join(format!("THSarabunIT9-{tag}.ttf")), make_it9(style, weight, italic));
            write(&dir.join(psk_dir).join(format!("THSarabunPSK-{tag}.ttf")), font(&Spec { italic, ..spec("TH SarabunPSK", style, weight) }));
        }
        let cat = Catalog::new(linux_env(&root)).with_font_service(false);
        cat.set_app_dirs(vec![dir.clone()]);

        let families = cat.families();
        assert!(families.iter().any(|f| f == "TH SarabunIT๙"), "{label}: IT๙ family missing");
        assert!(families.iter().any(|f| f == "TH SarabunPSK"), "{label}: PSK family missing");
        assert_eq!(cat.styles("TH SarabunIT๙").len(), 4, "{label}: IT๙ should have 4 styles");
        assert_eq!(cat.styles("TH SarabunPSK").len(), 4, "{label}: PSK should have 4 styles");

        for &(style, tag, _, _) in &styles {
            let expected_it9 = dir.join(it9_dir).join(format!("THSarabunIT9-{tag}.ttf"));
            let (it9, m) = cat.resolve("TH SarabunIT๙", style).unwrap();
            assert_eq!(m, Match::Exact, "{label}: IT๙ {style}");
            assert_eq!(it9.family, "TH SarabunIT๙");
            assert_eq!(it9.path.as_deref(), Some(expected_it9.as_path()));
            assert!(it9.localized_families.is_empty(), "{label}: Mac PSK must not leak into IT๙ localized_families");

            let expected_psk = dir.join(psk_dir).join(format!("THSarabunPSK-{tag}.ttf"));
            let (psk, m) = cat.resolve("TH SarabunPSK", style).unwrap();
            assert_eq!(m, Match::Exact, "{label}: PSK {style}");
            assert_eq!(psk.family, "TH SarabunPSK");
            assert_eq!(psk.path.as_deref(), Some(expected_psk.as_path()));
        }

        let ps = cat.by_postscript_name("THSarabunPSK-Regular").unwrap();
        assert_eq!(ps.family, "TH SarabunPSK", "{label}: PSK PostScript lookup");
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn trailing_whitespace_and_stale_mac_ps_name_keep_fork_merged_and_distinct() {
    let root = temp("niramit-trim");
    let dir = root.join("fonts");

    let it9_reg_bytes = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "TH NiramitIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "TH NiramitIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "THNiramitIT9-Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "TH Niramit AS".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    let it9_bi_bytes = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "TH NiramitIT๙ ".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Bold Italic".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "TH NiramitIT๙ Bold Italic".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "TH Niramit AS".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Bold Italic".to_string().into()),
            NameRecord::new(1, 0, 0, NameId::new(6), "THNiramitAS-BoldItalic".to_string().into()),
        ],
        700,
        true,
    );
    let as_bi_bytes = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "TH Niramit AS".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Bold Italic".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "TH Niramit AS Bold Italic".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "THNiramitAS-BoldItalic".to_string().into()),
        ],
        700,
        true,
    );

    let it9_reg_path = dir.join("a_it9/THNiramitIT9-Regular.ttf");
    let it9_bi_path = dir.join("a_it9/THNiramitIT9-BoldItalic.ttf");
    let as_bi_path = dir.join("z_as/THNiramitAS-BoldItalic.ttf");
    write(&it9_reg_path, it9_reg_bytes);
    write(&it9_bi_path, it9_bi_bytes);
    write(&as_bi_path, as_bi_bytes);

    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);

    let families = cat.families();
    let it9_families: Vec<_> = families.iter().filter(|f| f.trim() == "TH NiramitIT๙").map(String::as_str).collect();
    assert_eq!(it9_families, vec!["TH NiramitIT๙"]);

    let styles = cat.styles("TH NiramitIT๙");
    assert_eq!(styles.len(), 2);
    let style_names: HashSet<_> = styles.iter().map(|f| f.style.as_str()).collect();
    assert_eq!(style_names, HashSet::from(["Regular", "Bold Italic"]));

    let (it9_bi, m) = cat.resolve("TH NiramitIT๙", "Bold Italic").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(it9_bi.family, "TH NiramitIT๙");
    assert_eq!(it9_bi.path.as_deref(), Some(it9_bi_path.as_path()));
    assert_eq!(cat.versions(&it9_bi).len(), 1);

    let (as_bi, m) = cat.resolve("TH Niramit AS", "Bold Italic").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(as_bi.family, "TH Niramit AS");
    assert_eq!(as_bi.path.as_deref(), Some(as_bi_path.as_path()));
    assert_eq!(cat.versions(&as_bi).len(), 1);
    assert_eq!(cat.by_postscript_name("THNiramitAS-BoldItalic").map(|f| f.family), Some("TH Niramit AS".into()));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn typographic_family_matches_keeps_legitimate_families_and_rejects_stale_forks() {
    let check = |id16, id1, id2, id17, id4, has_named_instances| {
        crate::scan::typographic_family_matches(&crate::scan::NameFields { id16, id1, id2, id17, id4, has_named_instances })
    };

    // Legitimate subfamilies and legacy naming conventions.
    assert!(check("Roboto", "Roboto Light", Some("Regular"), Some("Light"), Some("Roboto Light"), false));
    assert!(check("DejaVu Sans", "DejaVu Sans ExtraLight", Some("Regular"), Some("ExtraLight"), Some("DejaVu Sans ExtraLight"), false));
    assert!(check("Candara", "Candara Light", Some("Regular"), Some("Light"), Some("Candara Light"), false));
    assert!(check("Noto Sans Georgian", "Noto Sans Georgian Bold", Some("Bold"), Some("Bold"), Some("Noto Sans Georgian Bold"), false));
    assert!(check("Noto Sans", "Noto Sans Bold Italic", Some("BoldItalic"), Some("BoldItalic"), Some("Noto Sans Bold Italic"), false));
    assert!(check("MyVar", "MyVar Light", Some("Regular"), None, Some("MyVar Light"), true));
    assert!(check("Very Long Super Typographic Family Name", "Very Long Super Typographic Fam", Some("Regular"), Some("Regular"), None, false));
    assert!(check("Times New Roman Pro", "Times New Roman", Some("Regular"), Some("Regular"), Some("Times New Roman Pro Regular"), false));
    assert!(check(
        "Neue Haas Grotesk Text Pro",
        "NHaasGroteskTXPro-55Rg",
        Some("Regular"),
        Some("55 Roman"),
        Some("Neue Haas Grotesk Text Pro 55 Roman"),
        false,
    ));
    assert!(check("Neue Haas Grotesk Text Pro", "NHaasGroteskTXPro-55Rg", Some("Regular"), Some("55 Roman"), None, false));

    // Stale parent-family forks.
    assert!(!check("TH SarabunPSK", "TH SarabunIT๙", Some("Regular"), Some("Regular"), Some("THSarabunIT๙"), false));
    assert!(!check("TH SarabunPSK", "TH SarabunIT๙ Light", Some("Regular"), Some("Light"), Some("TH SarabunIT๙ Light"), false));
    assert!(!check("TH SarabunPSK", "TH SarabunPSK IT๙", Some("Regular"), Some("Regular"), Some("TH SarabunPSK IT๙ Regular"), false));
    assert!(!check("TH SarabunPSK", "TH SarabunPSK IT๙", Some("Bold Italic"), Some("BoldItalic"), Some("TH SarabunPSK IT๙ Bold Italic"), false));
    assert!(!check("Garuda", "GarudaIT๙", Some("Regular"), Some("Regular"), Some("Garuda"), false));
    assert!(!check("TH SarabunPSK", "TH Sarabun", Some("Regular"), Some("Regular"), Some("TH Sarabun Regular"), false));

    // OpenType format-1 language_id 0x8009 (langTagRecord index 9) must neither outrank 0x0409 nor
    // be misclassified as a Windows English sublanguage against 0x0809 (en-GB).
    let tags = ["aa", "bb", "cc", "dd", "ee", "ff", "gg", "hh", "ii", "th"];
    let tag_name = utf16be("Format1 NonEnglish");
    let tag_ucs4 = utf16be("Format1 Ucs4");
    let en_us = utf16be("Real EnUS");
    let en_gb = utf16be("Real EnGB");
    let reg = utf16be("Regular");

    let vs_us = font_with_raw_name(raw_name_table(&[(3, 1, 0x8009, 1, &tag_name), (3, 1, 0x0409, 1, &en_us), (3, 1, 0x0409, 2, &reg)], &tags));
    assert_eq!(crate::scan::data_faces(&vs_us, 1, None, Source::System)[0].info.family, "Real EnUS");
    assert_eq!(crate::sfnt::read_faces_bytes(&vs_us)[0].family, "Real EnUS");

    let vs_gb = font_with_raw_name(raw_name_table(
        &[(3, 1, 0x8009, 1, &tag_name), (3, 1, 0x0809, 1, &en_gb), (3, 10, 0x8009, 1, &tag_ucs4), (3, 1, 0x0809, 2, &reg)],
        &tags,
    ));
    assert_eq!(crate::scan::data_faces(&vs_gb, 1, None, Source::System)[0].info.family, "Real EnGB");
    assert_eq!(crate::sfnt::read_faces_bytes(&vs_gb)[0].family, "Real EnGB");
}

#[test]
fn stale_postscript_and_full_names_do_not_hijack_parent_family() {
    let root = temp("stale-ps-full");
    let dir = root.join("fonts");

    let garuda_it9 = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Garuda-Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    let garuda_real = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Garuda-Regular".to_string().into()),
        ],
        400,
        false,
    );

    let it9_path = dir.join("a_first/GarudaIT9.ttf");
    let real_path = dir.join("z_second/Garuda.ttf");
    write(&it9_path, garuda_it9);
    write(&real_path, garuda_real);

    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);

    let (garuda, m) = cat.resolve("Garuda", "Regular").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(garuda.family, "Garuda");
    assert_eq!(garuda.path.as_deref(), Some(real_path.as_path()));

    let ps = cat.by_postscript_name("Garuda-Regular").unwrap();
    assert_eq!(ps.family, "Garuda");
    assert_eq!(ps.path.as_deref(), Some(real_path.as_path()));

    let (it9, m) = cat.resolve("GarudaIT๙", "Regular").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(it9.family, "GarudaIT๙");
    assert_eq!(it9.path.as_deref(), Some(it9_path.as_path()));
    assert_eq!(it9.full_name, None);
    assert_eq!(it9.postscript_name, None);

    // An ASCII-transliterated PostScript name on a prefix-overlapping Thai fork (such as
    // `GarudaIT9-Regular` on `GarudaIT๙` with stale `id16 = "Garuda"`) must be kept intact.
    let translit = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "GarudaIT9-Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    let faces = crate::scan::data_faces(&translit, 1, None, Source::System);
    assert_eq!(faces[0].info.family, "GarudaIT๙");
    assert_eq!(faces[0].info.postscript_name.as_deref(), Some("GarudaIT9-Regular"));

    // Both `scan` and `sfnt` rank Windows UCS-4 (3, 10, 0x0409) ahead of BMP (3, 1, 0x0409).
    let bmp = utf16be("Bmp Family");
    let ucs4 = utf16be("Ucs4 Family");
    let reg = utf16be("Regular");
    let ucs4_font = font_with_raw_name(raw_name_table(&[(3, 1, 0x0409, 1, &bmp), (3, 10, 0x0409, 1, &ucs4), (3, 1, 0x0409, 2, &reg)], &[]));
    assert_eq!(crate::scan::data_faces(&ucs4_font, 1, None, Source::System)[0].info.family, "Ucs4 Family");
    assert_eq!(crate::sfnt::read_faces_bytes(&ucs4_font)[0].family, "Ucs4 Family");

    // Space-free RIBBI suffix ("Foo BoldItalic") keeps typographic family "Foo".
    assert!(crate::scan::typographic_family_matches(&crate::scan::NameFields {
        id16: "Foo",
        id1: "Foo BoldItalic",
        id2: Some("Bold Italic"),
        id17: Some("Bold Italic"),
        id4: Some("Foo Bold Italic"),
        has_named_instances: false,
    }));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn hostile_whitespace_name_records_stay_bounded() {
    let spaces3 = utf16be("   ");
    let spaces64 = utf16be(&" ".repeat(64));
    let real = utf16be("Bounded Font");
    let reg = utf16be("Regular");

    // Within MAX_NAME_RECORD_DECODES: 255 whitespace-only Windows English records followed by the real name.
    let mut within_entries: Vec<(u16, u16, u16, u16, &[u8])> = vec![(3, 1, 0x0409, 1, &spaces3); crate::scan::MAX_NAME_RECORD_DECODES - 1];
    within_entries.push((3, 1, 0x0409, 1, &real));
    within_entries.push((3, 1, 0x0409, 2, &reg));
    let within_font = font_with_raw_name(raw_name_table(&within_entries, &[]));
    assert_eq!(crate::scan::data_faces(&within_font, 1, None, Source::System)[0].info.family, "Bounded Font");
    assert_eq!(crate::sfnt::read_faces_bytes(&within_font)[0].family, "Bounded Font");

    // Hostile table: 2,000 64-space Windows English records followed by the real name hits the
    // decode cap cleanly without panic or unbounded work.
    let mut hostile_entries: Vec<(u16, u16, u16, u16, &[u8])> = vec![(3, 1, 0x0409, 1, &spaces64); 2_000];
    hostile_entries.push((3, 1, 0x0409, 1, &real));
    hostile_entries.push((3, 1, 0x0409, 2, &reg));
    let hostile_font = font_with_raw_name(raw_name_table(&hostile_entries, &[]));
    assert!(crate::scan::data_faces(&hostile_font, 1, None, Source::System).is_empty());
    assert!(crate::sfnt::read_faces_bytes(&hostile_font).is_empty());
}

fn variable_font_with_names(mut records: Vec<NameRecord>, instances: Vec<InstanceRecord>) -> Vec<u8> {
    records.sort_by_key(|r| (r.platform_id, r.encoding_id, r.language_id, r.name_id));
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records)).unwrap();
    let os2 = Os2 {
        us_weight_class: 400,
        us_width_class: 5,
        fs_type: 0,
        fs_selection: SelectionFlags::REGULAR,
        ul_code_page_range_1: Some(1),
        ul_code_page_range_2: Some(0),
        ..Default::default()
    };
    builder.add_table(&os2).unwrap();
    let axis = VariationAxisRecord {
        axis_tag: Tag::new(b"wght"),
        min_value: Fixed::from_f64(100.0),
        default_value: Fixed::from_f64(400.0),
        max_value: Fixed::from_f64(900.0),
        flags: 0,
        axis_name_id: NameId::new(255),
    };
    builder.add_table(&Fvar::new(AxisInstanceArrays::new(vec![axis], instances))).unwrap();
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    builder.build()
}

#[test]
fn typographic_family_matching_handles_suffix_abbreviations_marks_and_gdi_limits() {
    let check = |id16, id1, id2, id17, id4, has_named_instances| {
        crate::scan::typographic_family_matches(&crate::scan::NameFields { id16, id1, id2, id17, id4, has_named_instances })
    };

    // Prefix forks that carry a non-RIBBI style suffix alongside a fork tag must still be rejected.
    assert!(!check("Garuda", "GarudaIT๙ Light", Some("Regular"), Some("Light"), Some("GarudaIT๙ Light"), false));
    assert!(!check("TH Sarabun", "TH SarabunIT๙ Light", Some("Regular"), Some("Light"), Some("TH SarabunIT๙ Light"), false));
    assert!(!check("Garuda", "GarudaIT๙", Some("Regular"), None, Some("GarudaIT๙"), true));

    // Legitimate prefix + subfamily combinations remain accepted.
    assert!(check("Roboto", "Roboto Light", Some("Italic"), Some("Light Italic"), Some("Roboto Light Italic"), false));
    assert!(check(
        "Bahnschrift",
        "Bahnschrift SemiLight SemiConde",
        Some("Regular"),
        Some("SemiLight SemiCondensed"),
        Some("Bahnschrift SemiLight SemiCondensed"),
        false,
    ));

    // Abbreviated legacy family + abbreviated legacy ID 4 still keeps the typographic family.
    assert!(check(
        "Neue Haas Grotesk Text Pro",
        "NHaasGroteskTXPro-55Rg",
        Some("Regular"),
        Some("55 Roman"),
        Some("NHaasGroteskTXPro-55Rg Regular"),
        false,
    ));

    // Combining marks (such as Thai tone marks) distinguish family names.
    assert!(!check("กา", "ก่า", Some("Regular"), Some("Regular"), Some("ก่า Regular"), false));
    assert!(!check("ก่า", "กา", Some("Regular"), Some("Regular"), Some("กา Regular"), false));

    // Reverse-prefix without ID 4 confirmation only accepts the 30..=31 UTF-16 GDI window.
    assert!(!check("Acme Studio Professional Family XY", "Acme Studio Professional Family X", Some("Regular"), Some("Regular"), None, false));
}

#[test]
fn compact_stale_aliases_and_mac_fallback_preserve_valid_fork_postscript_names() {
    // Compact compound stale aliases are stripped while valid fork aliases survive.
    let semi_oblique = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda-DemiBoldOblique".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Garuda-SemiboldOblique".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        600,
        true,
    );
    let faces = crate::scan::data_faces(&semi_oblique, 1, None, Source::System);
    assert_eq!(faces[0].info.family, "GarudaIT๙");
    assert_eq!(faces[0].info.full_name, None);
    assert_eq!(faces[0].info.postscript_name, None);
    assert!(faces[0].keys.full_names.is_empty());
    assert!(faces[0].keys.postscript.is_empty());

    // Face's own non-standard style suffix on the rejected family is also treated as stale.
    let own_style_stale = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "W3".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Garuda-W3".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "W3".to_string().into()),
        ],
        300,
        false,
    );
    let faces = crate::scan::data_faces(&own_style_stale, 1, None, Source::System);
    assert_eq!(faces[0].info.postscript_name, None);

    // Stale Windows ID 6 + valid Mac ID 6 recovers the Mac PostScript name after filtering.
    let root = temp("mac-fallback-ps");
    let dir = root.join("fonts");
    let win_stale_mac_valid = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "GarudaIT๙ Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Garuda-Regular".to_string().into()),
            NameRecord::new(1, 0, 0, NameId::new(6), "GarudaIT9-Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    write(&dir.join("GarudaIT9.ttf"), win_stale_mac_valid);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);

    let (face, m) = cat.resolve("GarudaIT๙", "Regular").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(face.postscript_name.as_deref(), Some("GarudaIT9-Regular"));
    assert_eq!(cat.by_postscript_name("GarudaIT9-Regular").map(|f| f.family), Some("GarudaIT๙".into()));
    assert_eq!(cat.by_postscript_name("Garuda-Regular"), None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn missing_id16_preserves_typographic_subfamily_id17() {
    let root = temp("id17-without-id16");
    let dir = root.join("fonts");
    let bytes = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "Example Sans".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Example Sans Book".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "ExampleSans-Book".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Book".to_string().into()),
        ],
        400,
        false,
    );

    let scan_faces = crate::scan::data_faces(&bytes, 1, None, Source::System);
    assert_eq!(scan_faces[0].info.family, "Example Sans");
    assert_eq!(scan_faces[0].info.style, "Book");

    let sfnt_faces = crate::sfnt::read_faces_bytes(&bytes);
    assert_eq!(sfnt_faces[0].family, "Example Sans");
    assert_eq!(sfnt_faces[0].style, "Book");

    write(&dir.join("ExampleSans-Book.ttf"), bytes);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);
    let (face, m) = cat.resolve("Example Sans", "Book").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(face.family, "Example Sans");
    assert_eq!(face.style, "Book");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn variable_fork_filters_stale_id25_and_instance_postscript_names() {
    let root = temp("var-fork-stale-ps");
    let dir = root.join("fonts");
    let var_fork = variable_font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Garuda-Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(25), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(256), "Bold".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(257), "Garuda-Bold".to_string().into()),
        ],
        vec![InstanceRecord {
            subfamily_name_id: NameId::new(256),
            flags: 0,
            coordinates: vec![Fixed::from_f64(700.0)],
            post_script_name_id: Some(NameId::new(257)),
        }],
    );
    write(&dir.join("GarudaIT9-VF.ttf"), var_fork);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);

    let (bold, m) = cat.resolve("GarudaIT๙", "Bold").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(bold.family, "GarudaIT๙");
    assert_eq!(bold.postscript_name.as_deref(), Some("GarudaIT๙-Bold"));
    assert_eq!(cat.by_postscript_name("Garuda-Bold"), None);
    assert_eq!(cat.by_postscript_name("GarudaIT๙-Bold").map(|f| (f.family, f.style)), Some(("GarudaIT๙".into(), "Bold".into())));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn sfnt_reads_fvar_instance_count_and_agrees_with_scan_when_zero_instances() {
    let garuda_zero_inst = variable_font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
        ],
        vec![],
    );
    assert_eq!(crate::scan::data_faces(&garuda_zero_inst, 1, None, Source::System)[0].info.family, "GarudaIT๙");
    assert_eq!(crate::sfnt::read_faces_bytes(&garuda_zero_inst)[0].family, "GarudaIT๙");

    // A variable font with 1 axis and 0 named instances must not trigger the named-instance bypass
    // in `sfnt` when `scan` sees zero named instances.
    let myvar_zero_inst = variable_font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "MyVar Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "MyVar".to_string().into()),
        ],
        vec![],
    );
    assert_eq!(crate::scan::data_faces(&myvar_zero_inst, 1, None, Source::System)[0].info.family, "MyVar Light");
    assert_eq!(crate::sfnt::read_faces_bytes(&myvar_zero_inst)[0].family, "MyVar Light");

    // Once `fvar` has at least one named instance, both `scan` and `sfnt` accept the typographic family.
    let myvar_with_inst = variable_font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "MyVar Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "MyVar".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(256), "Light".to_string().into()),
        ],
        vec![InstanceRecord { subfamily_name_id: NameId::new(256), flags: 0, coordinates: vec![Fixed::from_f64(300.0)], post_script_name_id: None }],
    );
    assert_eq!(crate::scan::data_faces(&myvar_with_inst, 1, None, Source::System)[0].info.family, "MyVar");
    assert_eq!(crate::sfnt::read_faces_bytes(&myvar_with_inst)[0].family, "MyVar");

    // Truncated 16-byte `fvar` claiming 1 axis and 1 instance without payload must be rejected by
    // `sfnt` just like `skrifa`/`scan`.
    let mut trunc_fvar = Vec::new();
    for v in [1u16, 0, 16, 2, 1, 20, 1, 8] {
        trunc_fvar.extend_from_slice(&v.to_be_bytes());
    }
    let mut builder = FontBuilder::new();
    let mut recs = vec![
        NameRecord::new(3, 1, 0x0409, NameId::new(1), "MyVar SemiLight".to_string().into()),
        NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
        NameRecord::new(3, 1, 0x0409, NameId::new(16), "MyVar".to_string().into()),
    ];
    recs.sort_by_key(|r| (r.platform_id, r.encoding_id, r.language_id, r.name_id));
    builder.add_table(&Name::new(recs)).unwrap();
    builder.add_raw(Tag::new(b"fvar"), trunc_fvar);
    builder.add_raw(Tag::new(b"glyf"), vec![0u8; 4]);
    let trunc_bytes = builder.build();
    assert_eq!(crate::scan::data_faces(&trunc_bytes, 1, None, Source::System)[0].info.family, "MyVar SemiLight");
    assert_eq!(crate::sfnt::read_faces_bytes(&trunc_bytes)[0].family, "MyVar SemiLight");
}

#[test]
fn abbreviation_guards_reject_shorter_or_hyphenated_forks_and_keep_omitted_id17_subfamily() {
    // Shorter-named non-RIBBI fork ("TH Sarabun Light" from "TH SarabunPSK") must not collapse.
    assert!(!crate::scan::typographic_family_matches(&crate::scan::NameFields {
        id16: "TH SarabunPSK",
        id1: "TH Sarabun Light",
        id2: Some("Regular"),
        id17: Some("Light"),
        id4: Some("TH Sarabun Light"),
        has_named_instances: false,
    }));
    // Hyphenated fork tag ("TH Sarabun-IT๙") must not bypass abbreviation checks.
    assert!(!crate::scan::typographic_family_matches(&crate::scan::NameFields {
        id16: "TH SarabunPSK",
        id1: "TH Sarabun-IT๙",
        id2: Some("Regular"),
        id17: Some("Light"),
        id4: Some("TH Sarabun-IT๙ Light"),
        has_named_instances: false,
    }));
    // Omitted id17 when id2 carries the non-RIBBI subfamily ("Test Gothic W3" / id2="W3").
    assert!(crate::scan::typographic_family_matches(&crate::scan::NameFields {
        id16: "Test Gothic",
        id1: "Test Gothic W3",
        id2: Some("W3"),
        id17: None,
        id4: Some("Test Gothic W3"),
        has_named_instances: false,
    }));
    // `SemiLight` is recognized as a style atom for variable fonts omitting id17 and stale aliases.
    assert!(crate::scan::typographic_family_matches(&crate::scan::NameFields {
        id16: "MyVar",
        id1: "MyVar SemiLight",
        id2: Some("Regular"),
        id17: None,
        id4: None,
        has_named_instances: true,
    }));
    let stale_semilight = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Garuda-SemiLight".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    assert_eq!(crate::scan::data_faces(&stale_semilight, 1, None, Source::System)[0].info.postscript_name, None);
}

#[test]
fn canonical_nfc_equivalence_and_combining_marks() {
    let root = temp("nfc-equivalence");
    let dir = root.join("fonts");

    // NFD id1 ("Cafe\u{0301} Sans") matches NFC id16 ("Café Sans") across scan, sfnt, and Catalog::resolve.
    let cafe = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "Cafe\u{0301} Sans".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Cafe\u{0301} Sans Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Caf\u{00E9} Sans".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    assert_eq!(crate::scan::data_faces(&cafe, 1, None, Source::System)[0].info.family, "Caf\u{00E9} Sans");
    assert_eq!(crate::sfnt::read_faces_bytes(&cafe)[0].family, "Caf\u{00E9} Sans");

    write(&dir.join("CafeSans.ttf"), cafe);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);

    let (nfc_hit, m1) = cat.resolve("Caf\u{00E9} Sans", "Regular").unwrap();
    assert_eq!(m1, Match::Exact);
    assert_eq!(nfc_hit.family, "Caf\u{00E9} Sans");
    let (nfd_hit, m2) = cat.resolve("Cafe\u{0301} Sans", "Regular").unwrap();
    assert_eq!(m2, Match::Exact);
    assert_eq!(nfd_hit.family, "Caf\u{00E9} Sans");

    // NFD prefix + style suffix still matches NFC typographic family.
    let cafe_light = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "Cafe\u{0301} Sans Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Cafe\u{0301} Sans Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Caf\u{00E9} Sans".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Light".to_string().into()),
        ],
        300,
        false,
    );
    assert_eq!(crate::scan::data_faces(&cafe_light, 1, None, Source::System)[0].info.family, "Caf\u{00E9} Sans");
    assert_eq!(crate::sfnt::read_faces_bytes(&cafe_light)[0].family, "Caf\u{00E9} Sans");

    // Combining tone marks in Thai stay distinct even after NFC normalization.
    let check = |id16, id1| {
        crate::scan::typographic_family_matches(&crate::scan::NameFields {
            id16,
            id1,
            id2: Some("Regular"),
            id17: Some("Regular"),
            id4: None,
            has_named_instances: false,
        })
    };
    assert!(!check("กา", "ก่า"));
    assert!(!check("ก่า", "กา"));
    assert!(!check("ก", "ก่"));
    assert!(!check("ก", "ก่ Regular"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn variable_font_omitting_id17_accepts_id2_subfamily_and_rejects_fork() {
    let check = |id16, id1, id2| {
        crate::scan::typographic_family_matches(&crate::scan::NameFields {
            id16,
            id1,
            id2: Some(id2),
            id17: None,
            id4: None,
            has_named_instances: true,
        })
    };
    assert!(check("Test Gothic", "Test Gothic W3", "W3"));
    assert!(check("MyVar", "MyVar Light", "Regular"));
    assert!(!check("MyVar", "MyVarIT9 Light", "Regular"));

    let test_gothic = variable_font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "Test Gothic W3".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "W3".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Test Gothic".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(256), "W3".to_string().into()),
        ],
        vec![InstanceRecord { subfamily_name_id: NameId::new(256), flags: 0, coordinates: vec![Fixed::from_f64(300.0)], post_script_name_id: None }],
    );
    assert_eq!(crate::scan::data_faces(&test_gothic, 1, None, Source::System)[0].info.family, "Test Gothic");
    assert_eq!(crate::sfnt::read_faces_bytes(&test_gothic)[0].family, "Test Gothic");
}

fn stale(alias: &str, rejected: &str, family: &str, style: &str) -> bool {
    crate::scan::is_stale_alias(alias, Some(crate::scan::Rejected { family: rejected, style: None }), family, style)
}

#[test]
fn resolved_fork_postscript_names_are_preserved_while_stale_parent_aliases_drop() {
    let root = temp("fork-ps-keep");
    let dir = root.join("fonts");

    let garuda_book = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "Garuda Book".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda Book Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "GarudaBook-Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    let acme_light = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "Acme-Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Acme-Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Acme-Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Acme".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        300,
        false,
    );
    write(&dir.join("GarudaBook.ttf"), garuda_book);
    write(&dir.join("Acme-Light.ttf"), acme_light);

    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);

    let (gb, m) = cat.resolve("Garuda Book", "Regular").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(gb.postscript_name.as_deref(), Some("GarudaBook-Regular"));
    assert_eq!(cat.by_postscript_name("GarudaBook-Regular").map(|f| f.family), Some("Garuda Book".into()));

    let (al, m) = cat.resolve("Acme-Light", "Regular").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(al.postscript_name.as_deref(), Some("Acme-Light"));
    assert_eq!(cat.by_postscript_name("Acme-Light").map(|f| f.family), Some("Acme-Light".into()));

    assert!(!stale("GarudaBook-Regular", "Garuda", "Garuda Book", "Regular"));
    assert!(stale("Garuda-Regular", "Garuda", "Garuda Book", "Regular"));
    assert!(!stale("Acme-Light", "Acme", "Acme-Light", "Regular"));
    assert!(stale("Acme-Regular", "Acme", "Acme-Light", "Regular"));
    assert!(stale("THSarabunLight-Regular", "TH Sarabun Light", "TH Sarabun", "Regular"));
    assert!(stale("AcmeLight", "Acme Light", "Acme", "Light"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn compact_id17_style_abbreviates_like_spaced_style() {
    let check = |id1, id17| {
        crate::scan::typographic_family_matches(&crate::scan::NameFields {
            id16: "Neue Haas Grotesk Text Pro",
            id1,
            id2: Some("Regular"),
            id17: Some(id17),
            id4: None,
            has_named_instances: false,
        })
    };
    for id17 in ["Bold Italic", "BoldItalic", "bolditalic", "BOLDITALIC"] {
        assert!(check("NHaasGroteskTXPro-BdIt", id17), "ID 17 {id17:?}");
        assert!(!check("NHaasGroteskTXPro-BdFork", id17), "ID 17 {id17:?}");
    }
}

#[test]
fn hyphen_tail_digits_missing_id4_and_gdi_contradicting_id4() {
    let check = |id16, id1, id2, id17, id4| {
        crate::scan::typographic_family_matches(&crate::scan::NameFields { id16, id1, id2, id17, id4, has_named_instances: false })
    };

    // Numeric hyphen tail must only accept recognized style abbreviations, not arbitrary fork tags.
    assert!(!check(
        "Neue Haas Grotesk Text Pro",
        "NHaasGroteskTXPro-55Fork",
        Some("Regular"),
        Some("55 Roman"),
        Some("NHaasGroteskTXPro-55Fork Regular"),
    ));
    assert!(!check("Neue Haas Grotesk Text Pro", "NHaasGroteskTXPro-55Ra", Some("Regular"), Some("55 Roman"), None));
    assert!(check("Neue Haas Grotesk Text Pro", "NHaasGroteskTXPro-55Rg", Some("Regular"), Some("55 Roman"), Some("NHaasGroteskTXPro-55Rg Regular")));
    assert!(check("Neue Haas Grotesk Text Pro", "NHaasGroteskTXPro-55Rm", Some("Regular"), Some("55 Roman"), None));
    assert!(check("Neue Haas Grotesk Text Pro", "NHaasGroteskTXPro-75BdIt", Some("Regular"), Some("75 Bold Italic"), None));

    // Missing ID 4 must not unconditionally accept unrelated forks, while legitimate abbreviations pass.
    assert!(!check("TH SarabunPSK", "TH Sarabun Light", Some("Regular"), Some("Light"), None));
    assert!(check("Adobe Garamond Pro", "AGaramondPro", Some("Regular"), Some("Semibold"), None));
    let no_id4_fork = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "TH Sarabun Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "TH SarabunPSK".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Light".to_string().into()),
        ],
        300,
        false,
    );
    assert_eq!(crate::scan::data_faces(&no_id4_fork, 1, None, Source::System)[0].info.family, "TH Sarabun Light");
    assert_eq!(crate::sfnt::read_faces_bytes(&no_id4_fork)[0].family, "TH Sarabun Light");

    // 31-char GDI window respects contradicting ID 4 while accepting confirming or absent ID 4.
    assert_eq!("Acme Studio Professional Family".encode_utf16().count(), 31);
    assert!(!check(
        "Acme Studio Professional Family Pro",
        "Acme Studio Professional Family",
        Some("Regular"),
        Some("Regular"),
        Some("Acme Studio Professional Family Regular"),
    ));
    assert!(check(
        "Acme Studio Professional Family Pro",
        "Acme Studio Professional Family",
        Some("Regular"),
        Some("Regular"),
        Some("Acme Studio Professional Family Pro Regular"),
    ));
    assert!(check("Acme Studio Professional Family Pro", "Acme Studio Professional Family", Some("Regular"), Some("Regular"), None));
}

#[test]
fn sfnt_truncated_fvar_eof_stale_id4_format1_lang_and_decode_budget() {
    // 1. Truncated file ending 16 bytes into a declared 44-byte `fvar` table: both scan and sfnt reject `MyVar`.
    let complete = variable_font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "MyVar Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "MyVar".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(256), "Light".to_string().into()),
        ],
        vec![InstanceRecord { subfamily_name_id: NameId::new(256), flags: 0, coordinates: vec![Fixed::from_f64(300.0)], post_script_name_id: None }],
    );
    assert_eq!(crate::scan::data_faces(&complete, 1, None, Source::System)[0].info.family, "MyVar");
    assert_eq!(crate::sfnt::read_faces_bytes(&complete)[0].family, "MyVar");

    let mut eof_trunc = complete.clone();
    let num_tables = usize::from(u16::from_be_bytes([eof_trunc[4], eof_trunc[5]]));
    let mut patched = false;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if &eof_trunc[rec..rec + 4] == b"fvar" {
            let old_off = u32::from_be_bytes(eof_trunc[rec + 8..rec + 12].try_into().unwrap()) as usize;
            let declared_len = u32::from_be_bytes(eof_trunc[rec + 12..rec + 16].try_into().unwrap());
            assert_eq!(declared_len, 44);
            let fvar_header = eof_trunc[old_off..old_off + 16].to_vec();
            let new_off = u32::try_from(eof_trunc.len()).unwrap();
            eof_trunc.extend_from_slice(&fvar_header);
            eof_trunc[rec + 8..rec + 12].copy_from_slice(&new_off.to_be_bytes());
            patched = true;
            break;
        }
    }
    assert!(patched);
    assert_eq!(crate::scan::data_faces(&eof_trunc, 1, None, Source::System)[0].info.family, "MyVar Light");
    assert_eq!(crate::sfnt::read_faces_bytes(&eof_trunc)[0].family, "MyVar Light");

    // 2. Stale preferred Windows ID 4 falls back to a second non-stale Unicode ID 4 in both scan and sfnt.
    let stale_id4_fallback = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda Regular".to_string().into()),
            NameRecord::new(0, 3, 0, NameId::new(4), "GarudaIT๙ Edition".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    assert_eq!(crate::scan::data_faces(&stale_id4_fallback, 1, None, Source::System)[0].info.full_name.as_deref(), Some("GarudaIT๙ Edition"));
    assert_eq!(crate::sfnt::read_faces_bytes(&stale_id4_fallback)[0].full_name, "GarudaIT๙ Edition");

    // 3. Windows format-1 English language tag outranks preceding Windows Japanese record.
    let ja = utf16be("日本語フォント");
    let en_fmt1 = utf16be("Format1 English");
    let reg = utf16be("Regular");
    for tag in ["en-US", "en-GB"] {
        let fmt1_font = font_with_raw_name(raw_name_table(&[(3, 1, 0x0411, 1, &ja), (3, 1, 0x8000, 1, &en_fmt1), (3, 1, 0x0409, 2, &reg)], &[tag]));
        assert_eq!(crate::scan::data_faces(&fmt1_font, 1, None, Source::System)[0].info.family, "Format1 English");
        assert_eq!(crate::sfnt::read_faces_bytes(&fmt1_font)[0].family, "Format1 English");
    }

    // 4. 256 blank Unicode-platform (0, 3, 0) records cannot starve a later Windows English (3, 1, 0x0409) record.
    let spaces = utf16be("   ");
    let real = utf16be("Budget Fair Font");
    let mut entries: Vec<(u16, u16, u16, u16, &[u8])> = vec![(0, 3, 0, 1, &spaces); crate::scan::MAX_NAME_RECORD_DECODES];
    entries.push((3, 1, 0x0409, 1, &real));
    entries.push((3, 1, 0x0409, 2, &reg));
    let budget_font = font_with_raw_name(raw_name_table(&entries, &[]));
    assert_eq!(crate::scan::data_faces(&budget_font, 1, None, Source::System)[0].info.family, "Budget Fair Font");
    assert_eq!(crate::sfnt::read_faces_bytes(&budget_font)[0].family, "Budget Fair Font");
}

#[test]
fn sfnt_scan_fallback_parity_style_synonyms_and_thai_vowels() {
    // 1. Fork ID 4 fallback parity: language-less Unicode (0, 3, 0) outranks Windows Japanese (3, 1, 0x0411)
    //    after stale Windows English (3, 1, 0x0409) is rejected.
    let stale_vs_ja = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0411, NameId::new(4), "GarudaIT๙ 日本語".to_string().into()),
            NameRecord::new(0, 3, 0, NameId::new(4), "GarudaIT๙ Edition".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    assert_eq!(crate::scan::data_faces(&stale_vs_ja, 1, None, Source::System)[0].info.full_name.as_deref(), Some("GarudaIT๙ Edition"));
    assert_eq!(crate::sfnt::read_faces_bytes(&stale_vs_ja)[0].full_name, "GarudaIT๙ Edition");

    // 2. CJK font with Mac English (1, 0, 0) + Windows Japanese (3, 1, 0x0411) selects Mac English in both scan and sfnt.
    let cjk = font_with_names(
        vec![
            NameRecord::new(1, 0, 0, NameId::new(1), "Gothic Pro".to_string().into()),
            NameRecord::new(3, 1, 0x0411, NameId::new(1), "ゴシック Pro".to_string().into()),
            NameRecord::new(3, 1, 0x0411, NameId::new(2), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    assert_eq!(crate::scan::data_faces(&cjk, 1, None, Source::System)[0].info.family, "Gothic Pro");
    assert_eq!(crate::sfnt::read_faces_bytes(&cjk)[0].family, "Gothic Pro");

    // 3. 256 stale Windows English (3, 1, 0x0409) ID 4 records must not starve Pass 2 from finding (0, 3, 0).
    let id1 = utf16be("GarudaIT๙");
    let reg = utf16be("Regular");
    let stale_id16 = utf16be("Garuda");
    let stale_id4 = utf16be("Garuda Regular");
    let valid_id4 = utf16be("GarudaIT๙ Edition");
    let mut entries: Vec<(u16, u16, u16, u16, &[u8])> = vec![(3, 1, 0x0409, 4, &stale_id4); crate::scan::MAX_NAME_RECORD_DECODES];
    entries.push((0, 3, 0, 4, &valid_id4));
    entries.push((3, 1, 0x0409, 1, &id1));
    entries.push((3, 1, 0x0409, 2, &reg));
    entries.push((3, 1, 0x0409, 16, &stale_id16));
    entries.push((3, 1, 0x0409, 17, &reg));
    let pass2_starve = font_with_raw_name(raw_name_table(&entries, &[]));
    assert_eq!(crate::scan::data_faces(&pass2_starve, 1, None, Source::System)[0].info.full_name.as_deref(), Some("GarudaIT๙ Edition"));
    assert_eq!(crate::sfnt::read_faces_bytes(&pass2_starve)[0].full_name, "GarudaIT๙ Edition");

    // 4. Canonical style synonyms (Oblique/Italic, Roman/Regular) preserve resolved fork PostScript names.
    let root = temp("fork-ps-synonyms");
    let dir = root.join("fonts");
    let garuda_book_italic = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "Garuda Book".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Italic".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda Book Italic".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "GarudaBook-Oblique".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Italic".to_string().into()),
        ],
        400,
        true,
    );
    write(&dir.join("GarudaBook-Oblique.ttf"), garuda_book_italic);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false);
    cat.set_app_dirs(vec![dir]);
    let (face, m) = cat.resolve("Garuda Book", "Italic").unwrap();
    assert_eq!(m, Match::Exact);
    assert_eq!(face.postscript_name.as_deref(), Some("GarudaBook-Oblique"));
    assert_eq!(cat.by_postscript_name("GarudaBook-Oblique").map(|f| f.family), Some("Garuda Book".into()));

    assert!(!stale("GarudaBook-Oblique", "Garuda", "Garuda Book", "Italic"));
    assert!(!stale("GarudaBook-BoldOblique", "Garuda", "Garuda Book", "Bold Italic"));
    assert!(!stale("GarudaBook-Roman", "Garuda", "Garuda Book", "Regular"));
    assert!(stale("Garuda-Oblique", "Garuda", "Garuda Book", "Italic"));
    assert!(stale("Garuda-BoldOblique", "Garuda", "Garuda Book", "Bold Italic"));
    assert!(stale("THSarabunLight-Regular", "TH Sarabun Light", "TH Sarabun", "Regular"));
    assert!(stale("AcmeLight", "Acme Light", "Acme", "Light"));
    let _ = std::fs::remove_dir_all(&root);

    // 5. Thai combining vowels (Mn: ิ, ี, etc.) distinguish family names.
    let check_vowel = |id16, id1| {
        crate::scan::typographic_family_matches(&crate::scan::NameFields {
            id16,
            id1,
            id2: Some("Regular"),
            id17: Some("Regular"),
            id4: None,
            has_named_instances: false,
        })
    };
    assert!(!check_vowel("กิ", "กี"));
    assert!(!check_vowel("กี", "กิ"));
    assert!(!check_vowel("ก", "กิ"));
    assert!(!check_vowel("กิ", "ก"));
    assert!(!check_vowel("ก", "กี"));
    assert!(!check_vowel("กี", "ก"));
}

#[test]
fn thai_tone_marks_keep_fork_and_parent_lookup_keys_apart() {
    let fork = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "ก่า".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "ก่า Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "กา".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "Regular".to_string().into()),
        ],
        400,
        false,
    );
    let parent = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "กา".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "กา Regular".to_string().into()),
        ],
        400,
        false,
    );

    for (label, fork_dir, parent_dir) in [("fork-first", "a_fork", "z_parent"), ("parent-first", "z_fork", "a_parent")] {
        let root = temp(&format!("thai-tone-{label}"));
        let dir = root.join("fonts");
        let fork_path = dir.join(fork_dir).join("Fork.ttf");
        let parent_path = dir.join(parent_dir).join("Parent.ttf");
        write(&fork_path, &fork);
        write(&parent_path, &parent);

        let cat = Catalog::new(linux_env(&root)).with_font_service(false);
        cat.set_app_dirs(vec![dir]);

        let (resolved_parent, m) = cat.resolve("กา Regular", "Regular").unwrap();
        assert_eq!(m, Match::Exact, "{label}: parent");
        assert_eq!(resolved_parent.path.as_deref(), Some(parent_path.as_path()), "{label}: parent path");

        let (resolved_fork, m) = cat.resolve("ก่า Regular", "Regular").unwrap();
        assert_eq!(m, Match::Exact, "{label}: fork");
        assert_eq!(resolved_fork.path.as_deref(), Some(fork_path.as_path()), "{label}: fork path");

        let _ = std::fs::remove_dir_all(&root);
    }
}

#[test]
fn readers_agree_on_fvar_tag_budget_mac_roman_and_symbol_names() {
    // 1. Variable font with `fvar.axisSize` patched to 0: scan and sfnt agree on `MyVar`.
    let mut zero_axis_size = variable_font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "MyVar Light".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "MyVar".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(256), "Light".to_string().into()),
        ],
        vec![InstanceRecord { subfamily_name_id: NameId::new(256), flags: 0, coordinates: vec![Fixed::from_f64(300.0)], post_script_name_id: None }],
    );
    let num_tables = usize::from(u16::from_be_bytes([zero_axis_size[4], zero_axis_size[5]]));
    let mut patched = false;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if &zero_axis_size[rec..rec + 4] == b"fvar" {
            let off = u32::from_be_bytes(zero_axis_size[rec + 8..rec + 12].try_into().unwrap()) as usize;
            zero_axis_size[off + 10..off + 12].copy_from_slice(&0u16.to_be_bytes());
            patched = true;
            break;
        }
    }
    assert!(patched);
    let scan_fvar = crate::scan::data_faces(&zero_axis_size, 1, None, Source::System);
    let sfnt_fvar = crate::sfnt::read_faces_bytes(&zero_axis_size);
    assert_eq!(scan_fvar.first().map(|f| f.info.family.as_str()), sfnt_fvar.first().map(|f| f.family.as_str()));
    assert_eq!(scan_fvar.first().map(|f| f.info.family.as_str()), Some("MyVar"));

    // 2. Format-1 lang-tag lookup budget: 255 vs 256 non-English tagged records before `en-US`.
    let thai = utf16be("Thai Name");
    let english = utf16be("English Name");
    let reg = utf16be("Regular");
    let tags = ["th", "en-US"];
    let build_tagged = |n: usize| {
        let mut entries: Vec<(u16, u16, u16, u16, &[u8])> = vec![(3, 1, 0x8000, 1, &thai); n];
        entries.push((3, 1, 0x8001, 1, &english));
        entries.push((0, 3, 0, 2, &reg));
        font_with_raw_name(raw_name_table(&entries, &tags))
    };
    let within_budget = build_tagged(crate::scan::MAX_NAME_RECORD_DECODES - 1);
    let scan_255 = crate::scan::data_faces(&within_budget, 1, None, Source::System);
    let sfnt_255 = crate::sfnt::read_faces_bytes(&within_budget);
    assert_eq!(scan_255.first().map(|f| f.info.family.as_str()), Some("English Name"));
    assert_eq!(sfnt_255.first().map(|f| f.family.as_str()), Some("English Name"));

    let over_budget = build_tagged(crate::scan::MAX_NAME_RECORD_DECODES);
    let scan_256 = crate::scan::data_faces(&over_budget, 1, None, Source::System);
    let sfnt_256 = crate::sfnt::read_faces_bytes(&over_budget);
    assert!(!scan_256.is_empty());
    assert_eq!(scan_256.first().map(|f| f.info.family.as_str()), sfnt_256.first().map(|f| f.family.as_str()));

    // 3. Mac Roman (1, 0, 0) non-ASCII byte 0x8E ('é') decoded consistently by both readers.
    let mac_cafe = [b'C', b'a', b'f', 0x8E];
    let ja = utf16be("ゴシック");
    let mac_font = font_with_raw_name(raw_name_table(&[(1, 0, 0, 1, &mac_cafe), (3, 1, 0x0411, 1, &ja), (3, 1, 0x0411, 2, &reg)], &[]));
    let scan_mac = crate::scan::data_faces(&mac_font, 1, None, Source::System);
    let sfnt_mac = crate::sfnt::read_faces_bytes(&mac_font);
    assert_eq!(scan_mac.first().map(|f| f.info.family.as_str()), Some("Café"));
    assert_eq!(sfnt_mac.first().map(|f| f.family.as_str()), Some("Café"));

    // 4. Windows Symbol (3, 0, 0x0409) records decoded consistently by both readers.
    let sym = utf16be("Symbol Test");
    let sym_font = font_with_raw_name(raw_name_table(&[(3, 0, 0x0409, 1, &sym), (3, 0, 0x0409, 2, &reg)], &[]));
    let scan_sym = crate::scan::data_faces(&sym_font, 1, None, Source::System);
    let sfnt_sym = crate::sfnt::read_faces_bytes(&sym_font);
    assert_eq!(scan_sym.first().map(|f| f.info.family.as_str()), Some("Symbol Test"));
    assert_eq!(sfnt_sym.first().map(|f| f.family.as_str()), Some("Symbol Test"));
}

#[test]
fn abbreviation_and_full_name_guards_need_word_boundaries() {
    let check = |id16, id1, id2, id17, id4| {
        crate::scan::typographic_family_matches(&crate::scan::NameFields { id16, id1, id2, id17, id4, has_named_instances: false })
    };

    assert!(!check("Neue Haas Grotesk Text Pro", "NHaasGroteskTXPro-Bolt", Some("Regular"), Some("Bold Italic"), None));
    assert!(!check("Acme B", "Acme", Some("Bold"), None, Some("Acme Bold")));
    assert!(!check("ACME B", "ACME", Some("Bold"), None, Some("ACME BOLD")));
    assert!(!check("Bar B", "Foo", Some("Bold"), None, Some("Bar Bold")));
    assert!(!check("BAR B", "FOO", Some("Bold"), None, Some("BAR BOLD")));
    assert!(check("Acme Book", "Acme", Some("Regular"), Some("Regular"), Some("Acme Book Regular")));
    assert!(check("Acme Pro", "Acme", Some("Regular"), Some("Regular"), Some("AcmeProRegular")));
}

#[test]
fn stale_alias_filter_checks_rejected_typographic_subfamily() {
    let fork = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(4), "Garuda 55 Roman".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "Garuda-55Roman".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "55 Roman".to_string().into()),
        ],
        400,
        false,
    );
    let scan_faces = crate::scan::data_faces(&fork, 1, None, Source::System);
    let face = scan_faces.first().expect("a face");
    assert_eq!(face.info.family, "GarudaIT๙");
    assert_eq!(face.info.style, "Regular");
    assert_eq!(face.info.postscript_name, None);
    assert_eq!(face.info.full_name, None);
    assert!(!face.keys.full_names.iter().any(|k| k == "garuda55roman"));
    assert!(!face.keys.postscript.iter().any(|k| k == "garuda55roman"));

    let sfnt_faces = crate::sfnt::read_faces_bytes(&fork);
    let sfnt_face = sfnt_faces.first().expect("a face");
    assert_eq!(sfnt_face.family, "GarudaIT๙");
    assert_ne!(sfnt_face.full_name, "Garuda 55 Roman");

    // Guard: an ASCII-transliterated fork PostScript name carrying the same subfamily survives.
    let fork_kept = font_with_names(
        vec![
            NameRecord::new(3, 1, 0x0409, NameId::new(1), "GarudaIT๙".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(2), "Regular".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(6), "GarudaIT9-55Roman".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(16), "Garuda".to_string().into()),
            NameRecord::new(3, 1, 0x0409, NameId::new(17), "55 Roman".to_string().into()),
        ],
        400,
        false,
    );
    let kept_faces = crate::scan::data_faces(&fork_kept, 1, None, Source::System);
    assert_eq!(kept_faces.first().and_then(|f| f.info.postscript_name.as_deref()), Some("GarudaIT9-55Roman"));
}
