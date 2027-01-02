use std::ffi::OsString;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use craft_font_catalog::{Catalog, FaceInfo, FontFileError, Limits, Source};
use craft_settings::store::{CONFIG_FILE, MAX_CONFIG_BYTES};
use craft_settings::{LoadReport, Probe, ReadOnlyReason, SettingsStore};
use tempfile::TempDir;
use write_fonts::FontBuilder;
use write_fonts::tables::name::{Name, NameRecord};
use write_fonts::types::{NameId, Tag as TableTag};

use crate::installed::FileFaces;
use crate::reader::library_dir_in;
use crate::*;

fn mark(n: u128) -> MarkId {
    MarkId(n)
}

/// A folder with `text` as its `config.toml`.
fn folder(text: impl AsRef<[u8]>) -> TempDir {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join(CONFIG_FILE), text).unwrap();
    dir
}

/// The names and contents of everything in `dir`.
fn contents(dir: &Path) -> Vec<(OsString, Vec<u8>)> {
    let mut files: Vec<_> =
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()).map(|e| (e.file_name(), std::fs::read(e.path()).unwrap_or_default())).collect();
    files.sort();
    files
}

/// Saves `data` in `dir` the way the app that owns the library does.
fn save(dir: &Path, data: &LibraryData) {
    let (mut store, _) = SettingsStore::<LibraryData>::open_at(dir);
    store.set(data.clone());
    store.flush().unwrap();
}

fn sample() -> LibraryData {
    LibraryData {
        folders: vec![FolderEntry { id: mark(1), path: PathBuf::from("/fonts/work"), added: 10 }],
        collections: vec![Collection {
            id: mark(2),
            name: "Headings".into(),
            colour: 4,
            members: vec![FaceId(12), FaceId(11)],
            created: 20,
            modified: 30,
        }],
        tags: vec![Tag { id: mark(3), name: "Client".into(), colour: 6, members: vec![FaceId(11)], created: 40, modified: 50 }],
        favourites: vec![FaceId(13)],
        smart_filters: vec![SmartFilter {
            id: mark(4),
            name: "Wide".into(),
            all: false,
            rules: vec![Rule { field: Field::Width, op: Op::After, value: "wide".into() }],
        }],
    }
}

#[test]
fn data_saved_by_the_owning_app_reads_back_whole() {
    let dir = TempDir::new().unwrap();
    save(dir.path(), &sample());
    let reader = LibraryReader::open_at(dir.path());
    assert_eq!(reader.library().state, LibraryState::Loaded);
    assert_eq!(reader.library().data, sample());
}

/// The app that owns the data can run twice: faces both add to one collection are all kept.
#[test]
fn two_open_stores_merge_the_faces_each_adds() {
    let dir = TempDir::new().unwrap();
    save(dir.path(), &sample());
    let mut stores = [21, 22].map(|face| (FaceId(face), SettingsStore::<LibraryData>::open_at(dir.path()).0));
    for (face, store) in &mut stores {
        store.update(|data| data.collections[0].members.push(*face));
        store.flush().unwrap();
    }
    let reader = LibraryReader::open_at(dir.path());
    let members = &reader.library().data.collections[0].members;
    assert!([11, 12, 21, 22].iter().all(|face| members.contains(&FaceId(*face))), "{members:?}");
}

/// The stored form, as text: what a version of the owning app wrote, with keys and rules from a
/// later one.
#[test]
fn a_stored_file_reads_with_unknown_keys_and_rules() {
    let dir = folder(
        r#"schema_version = 1
later = "kept by its writer"
favourites = ["0000000000000000000000000000000d"]
members = [
    "00000000-0000-4000-8000-000000000002/0000000000000000000000000000000b",
    "00000000-0000-4000-8000-000000000002/0000000000000000000000000000000b",
    "00000000-0000-4000-8000-000000000003/0000000000000000000000000000000b",
    "00000000-0000-4000-8000-0000000000ff/0000000000000000000000000000000c",
]

[[collections]]
id = "00000000-0000-4000-8000-000000000002"
name = "Headings"
colour = 4
icon = "star"

[[tags]]
id = "00000000-0000-4000-8000-000000000003"
name = "Client"

[[tags]]
id = "00000000-0000-4000-8000-000000000004"
name = "Personal"

[[smart_filters]]
id = "00000000-0000-4000-8000-000000000005"
name = "Later"
rules = [{ field = "mood", op = "resembles", value = "calm" }]
"#,
    );
    let reader = LibraryReader::open_at(dir.path());
    let Library { data, state } = &**reader.library();
    assert_eq!(*state, LibraryState::Loaded);
    assert_eq!(data.favourites, [FaceId(13)]);
    assert_eq!((data.collections[0].name.as_str(), data.collections[0].colour), ("Headings", 4));
    assert_eq!(data.collections[0].members, [FaceId(11)], "a face is in a collection once");
    assert_eq!(data.tags[0].members, [FaceId(11)]);
    assert!(data.tags[1].members.is_empty());
    assert_ne!(data.tags[0].colour, data.tags[1].colour, "tags stored without a color are told apart");
    let rule = &data.smart_filters[0].rules[0];
    assert_eq!((rule.field.clone(), rule.op.clone()), (Field::Other("mood".into()), Op::Other("resembles".into())));
}

#[test]
fn a_damaged_value_leaves_out_its_list_and_is_named() {
    let dir = folder(
        "favourites = [\"not a face id\"]\n\n[[tags]]\nid = \"00000000-0000-4000-8000-000000000001\"\nname = \"kept\"\n\n[[collections]]\nid = 7\n",
    );
    let reader = LibraryReader::open_at(dir.path());
    let library = reader.library();
    let LibraryState::Partial(skipped) = &library.state else { panic!("{:?}", library.state) };
    let mut keys: Vec<_> = skipped.iter().map(|s| s.key.as_str()).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["collections", "favourites"]);
    assert!(library.state.is_problem());
    assert_eq!(library.data.tags[0].name, "kept");
    assert!(library.data.favourites.is_empty() && library.data.collections.is_empty());
}

#[test]
fn a_file_that_cannot_be_used_gives_empty_data_and_the_reason_and_stays_as_it_was() {
    let tag = "[[tags]]\nid = \"00000000-0000-4000-8000-000000000001\"\nname = \"t\"\n";
    let cases = [
        (b"not [valid toml".to_vec(), None, LibraryState::Damaged),
        ([tag.as_bytes(), b"# \xFF not UTF-8"].concat(), None, LibraryState::Damaged),
        (format!("schema_version = 2\n{tag}").into_bytes(), None, LibraryState::Newer { file: 2, supported: 1 }),
        (b"not [valid toml".to_vec(), Some("[tags"), LibraryState::Damaged),
        (b"not [valid toml".to_vec(), Some("schema_version = 2\n"), LibraryState::Newer { file: 2, supported: 1 }),
    ];
    for (text, backup, expected) in cases {
        let dir = folder(text);
        if let Some(backup) = backup {
            let path = craft_settings::recovery::backup_path(&dir.path().join(CONFIG_FILE));
            std::fs::write(path, backup).unwrap();
        }
        let before = contents(dir.path());
        let mut reader = LibraryReader::open_at(dir.path());
        assert_eq!(reader.library().state, expected);
        assert_eq!(reader.library().data, LibraryData::default());
        assert!(!reader.refresh());
        assert_eq!(contents(dir.path()), before, "nothing is moved aside, repaired or added");
    }
}

#[test]
fn a_blank_or_damaged_file_gives_the_data_of_its_backup_and_stays_as_it_was() {
    for text in ["", "not [valid toml"] {
        let dir = folder(text);
        let backup = craft_settings::recovery::backup_path(&dir.path().join(CONFIG_FILE));
        std::fs::write(backup, "[[tags]]\nid = \"00000000-0000-4000-8000-000000000001\"\nname = \"kept\"\n").unwrap();
        let before = contents(dir.path());
        let reader = LibraryReader::open_at(dir.path());
        assert_eq!(reader.library().state, LibraryState::Loaded);
        assert_eq!(reader.library().data.tags[0].name, "kept");
        assert_eq!(contents(dir.path()), before);
    }
}

#[test]
fn refresh_follows_backup_changes_while_the_config_is_blank_or_damaged() {
    let tag = |name: &str| format!("[[tags]]\nid = \"00000000-0000-4000-8000-000000000001\"\nname = \"{name}\"\n");
    for text in ["", " \n\t", "not [valid toml"] {
        let dir = folder(text);
        let config = dir.path().join(CONFIG_FILE);
        let backup = craft_settings::recovery::backup_path(&config);
        let mut reader = LibraryReader::open_at(dir.path());
        let without_backup = reader.library().clone();
        let reads = reader.reads();
        assert!(!reader.refresh());
        assert_eq!(reader.reads(), reads);

        std::fs::write(&backup, tag("first")).unwrap();
        assert!(reader.refresh());
        assert_eq!(reader.library().data.tags[0].name, "first");
        std::fs::write(&backup, tag("updated")).unwrap();
        assert!(reader.refresh());
        assert_eq!(reader.library().data.tags[0].name, "updated");
        let reads = reader.reads();
        assert!(!reader.refresh());
        assert_eq!(reader.reads(), reads);
        std::fs::remove_file(&backup).unwrap();
        assert!(reader.refresh());
        assert_eq!(reader.library(), &without_backup);

        std::fs::write(&backup, tag("updated")).unwrap();
        assert!(reader.refresh());
        std::fs::write(&config, tag("current")).unwrap();
        assert!(reader.refresh());
        let reads = reader.reads();
        std::fs::write(&backup, tag("previous version")).unwrap();
        assert!(!reader.refresh());
        assert_eq!(reader.reads(), reads);
        assert_eq!(reader.library().data.tags[0].name, "current");
    }
}

#[test]
fn a_file_over_the_limit_is_not_opened() {
    let dir = folder("");
    let file = std::fs::OpenOptions::new().write(true).open(dir.path().join(CONFIG_FILE)).unwrap();
    file.set_len(MAX_CONFIG_BYTES + 1).unwrap();
    let reader = LibraryReader::open_at(dir.path());
    assert_eq!(reader.library().state, LibraryState::TooLarge { max: MAX_CONFIG_BYTES });
    assert_eq!(reader.reads(), 0);
}

#[test]
fn a_file_that_exceeds_the_limit_during_the_read_is_too_large() {
    let report = LoadReport {
        dir: None,
        rule: String::new(),
        warning: None,
        source: craft_settings::Source::Defaults,
        damaged: None,
        restored_from: None,
        broken_moved_to: None,
        section_errors: Vec::new(),
        migrated_from: None,
        read_only: Some(ReadOnlyReason::Unreadable(std::io::Error::from(std::io::ErrorKind::FileTooLarge))),
    };
    let library = Library::from_report(LibraryData::default(), report);
    assert_eq!(library.state, LibraryState::TooLarge { max: MAX_CONFIG_BYTES });
}

#[test]
fn a_missing_file_is_no_problem_and_its_folder_is_not_made() {
    let dir = TempDir::new().unwrap();
    let library = dir.path().join("library");
    let mut reader = LibraryReader::open_at(&library);
    assert_eq!(reader.library().state, LibraryState::Missing);
    assert!(!reader.library().state.is_problem());
    assert!(!reader.refresh());
    assert!(!library.exists());

    save(&library, &sample());
    assert!(reader.refresh(), "a library made later is found");
    assert_eq!(reader.library().data, sample());
}

#[test]
fn something_that_is_not_a_file_is_unreadable_until_a_file_is_there() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join(CONFIG_FILE);
    std::fs::create_dir(&path).unwrap();
    let mut reader = LibraryReader::open_at(dir.path());
    assert!(matches!(reader.library().state, LibraryState::Unreadable(_)), "{:?}", reader.library().state);
    assert!(!reader.refresh(), "the same failure is no change");

    std::fs::remove_dir(&path).unwrap();
    save(dir.path(), &sample());
    assert!(reader.refresh());
    assert_eq!(reader.library().state, LibraryState::Loaded);
}

/// A file whose permissions change keeps its contents, so its failure must not be remembered.
#[cfg(unix)]
#[test]
fn a_file_without_permission_is_read_once_it_has_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    save(dir.path(), &sample());
    let path = dir.path().join(CONFIG_FILE);
    let allow = |mode| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    if std::fs::File::open(&path).is_ok() {
        eprintln!("SKIPPED: root can read a file whatever its mode is");
        return;
    }
    let mut reader = LibraryReader::open_at(dir.path());
    assert!(matches!(reader.library().state, LibraryState::Unreadable(_)), "{:?}", reader.library().state);
    assert!(!reader.refresh());
    assert_eq!(reader.reads(), 2, "it is tried again, although it looks the same");
    allow(0o600);
    assert!(reader.refresh());
    assert_eq!(reader.library().data, sample());
}

#[test]
fn a_replaced_file_is_read_again_and_an_unchanged_one_is_not_opened() {
    let dir = TempDir::new().unwrap();
    let mut data = sample();
    save(dir.path(), &data);
    let mut reader = LibraryReader::open_at(dir.path());
    let shown = reader.library().clone();
    assert!(!reader.refresh());
    assert_eq!((reader.reads(), reader.revision()), (1, 0));

    data.collections[0].members.push(FaceId(14));
    save(dir.path(), &data);
    assert!(reader.refresh());
    assert_eq!((reader.reads(), reader.revision()), (2, 1));
    assert_eq!(reader.library().data, data);
    assert_eq!(shown.data, sample(), "a version handed out earlier stays as it was");

    // Saved again with the same data: read, but nothing to show.
    std::fs::write(dir.path().join(CONFIG_FILE), [std::fs::read(dir.path().join(CONFIG_FILE)).unwrap(), b"\n# note\n".to_vec()].concat()).unwrap();
    assert!(!reader.refresh());
    assert_eq!((reader.reads(), reader.revision()), (3, 1));

    std::fs::remove_file(dir.path().join(CONFIG_FILE)).unwrap();
    assert!(reader.refresh());
    assert_eq!(reader.library().state, LibraryState::Missing);
}

#[test]
fn thousands_of_members_keep_their_order() {
    let faces: Vec<_> = (0..20_000).rev().map(FaceId).collect();
    let mut data = sample();
    data.collections[0].members.clone_from(&faces);
    data.tags[0].members.clone_from(&faces);
    let dir = TempDir::new().unwrap();
    save(dir.path(), &data);
    let reader = LibraryReader::open_at(dir.path());
    assert_eq!(reader.library().data, data);
}

#[test]
fn the_library_is_in_the_owning_apps_folder_unless_the_environment_names_another() {
    let probe = |value: Option<&str>| {
        let value = value.map(OsString::from);
        Probe {
            env: Box::new(move |name| (name == "FONTCRAFT_CONFIG_DIR").then(|| value.clone()).flatten()),
            exe_dir: None,
            platform_config_dir: Some(PathBuf::from("settings")),
        }
    };
    let data = Some(PathBuf::from("data"));
    assert_eq!(library_dir_in(&probe(None), data.clone()), Some(Path::new("data").join("library")));
    assert_eq!(library_dir_in(&probe(Some("mine")), data.clone()), Some(Path::new("mine").join("library")));
    assert_eq!(library_dir_in(&probe(Some("")), data), None, "an isolated profile has none");
    assert_eq!(library_dir_in(&probe(None), None), None);
}

#[test]
fn the_marks_index_says_what_a_face_is_in() {
    let index = MarksIndex::build(&sample(), 7);
    assert_eq!(index.revision(), 7);
    let bit = |id| 1u64 << index.bit_of(id).unwrap();
    assert_eq!(index.marks_of(FaceId(11)), bit(mark(2)) | bit(mark(3)));
    assert_eq!(index.marks_of(FaceId(12)), bit(mark(2)));
    assert_eq!(index.marks_of(FaceId(13)), FAVOURITE_BIT);
    assert!(index.is_favourite(FaceId(13)) && !index.is_favourite(FaceId(11)));
    assert_eq!(index.marks_of(FaceId(99)), 0);
    assert!(index.members(mark(3)).unwrap().contains(&FaceId(11)));
    assert!(index.members(mark(99)).is_none());
}

/// A face's marks have room for so many collections and tags. The rest are still known by their
/// faces.
#[test]
fn entries_past_the_last_bit_are_found_by_their_members() {
    let mut data = sample();
    let entry = data.collections[0].clone();
    data.collections = (0..=BITS as u128).map(|n| Collection { id: mark(100 + n), members: vec![FaceId(n)], ..entry.clone() }).collect();
    let index = MarksIndex::build(&data, 0);
    let last = BITS as u128;
    assert_eq!(index.marks_of(FaceId(last - 1)), 1 << 63);
    assert_eq!((index.bit_of(mark(100 + last)), index.marks_of(FaceId(last))), (None, 0));
    assert!(index.members(mark(100 + last)).unwrap().contains(&FaceId(last)));
}

/// A file edited by hand can repeat an id. The first entry has it, its faces included.
#[test]
fn a_repeated_mark_id_is_its_first_entrys() {
    let mut data = sample();
    data.tags.push(Tag { members: Vec::new(), name: "Again".into(), ..data.tags[0].clone() });
    let index = MarksIndex::build(&data, 0);
    let bit = 1 << index.bit_of(mark(3)).unwrap();
    assert_ne!(index.marks_of(FaceId(11)) & bit, 0);
    assert!(index.members(mark(3)).unwrap().contains(&FaceId(11)));
}

/// A font with only the tables the catalog and the ids read; `extra` tells versions apart.
fn font(family: &str, style: &str, extra: u8) -> Vec<u8> {
    let postscript = format!("{family}-{style}").replace(' ', "");
    let records = [(1, family), (2, style), (6, postscript.as_str())];
    let records = records.map(|(id, text)| NameRecord::new(3, 1, 0x409, NameId::new(id), text.to_owned().into()));
    let mut builder = FontBuilder::new();
    builder.add_table(&Name::new(records.to_vec())).unwrap();
    builder.add_raw(TableTag::new(b"glyf"), vec![extra; 4]);
    builder.build()
}

/// `fonts` in one collection file.
fn collection(fonts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = [b"ttcf".as_slice(), &0x0001_0000u32.to_be_bytes(), &(fonts.len() as u32).to_be_bytes()].concat();
    let mut base = out.len() + 4 * fonts.len();
    let mut bodies = Vec::new();
    for font in fonts {
        out.extend((base as u32).to_be_bytes());
        let mut font = font.clone();
        for table in 0..usize::from(u16::from_be_bytes([font[4], font[5]])) {
            let at = 12 + 16 * table + 8;
            let offset = u32::from_be_bytes(font[at..at + 4].try_into().unwrap()) + base as u32;
            font[at..at + 4].copy_from_slice(&offset.to_be_bytes());
        }
        base += font.len();
        bodies.extend(font);
    }
    out.extend(bodies);
    out
}

/// The id of the only face of the font `bytes`, named `postscript`.
fn id_of(bytes: &[u8], postscript: &str) -> FaceId {
    Sfnt::read(&mut Cursor::new(bytes), 0).unwrap().face_id(&[], Some(postscript))
}

#[test]
fn members_resolve_to_installed_faces_and_the_rest_are_reported() {
    let dir = TempDir::new().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let (serif, sans, sans_bold) = (font("Mark Serif", "Regular", 0), font("Mark Sans", "Regular", 0), font("Mark Sans", "Bold", 0));
    let files = vec![write("serif.ttf", &serif), write("sans.ttc", &collection(&[sans.clone(), sans_bold.clone()]))];
    let catalog = Catalog::of_files(files);
    let mut index = FaceIndex::new();
    assert!(index.update(&catalog));

    let [serif, sans, sans_bold] =
        [(serif, "MarkSerif-Regular"), (sans, "MarkSans-Regular"), (sans_bold, "MarkSans-Bold")].map(|(b, ps)| id_of(&b, ps));
    let gone = FaceId(1);
    let found = index.resolve(&[sans_bold, gone, serif, sans]);
    assert_eq!(found.installed.iter().map(|m| m.id).collect::<Vec<_>>(), [sans_bold, serif, sans]);
    assert_eq!(found.installed[0].face.style, "Bold");
    assert_eq!(found.missing, [gone]);
    assert_eq!(found.families(), ["Mark Sans", "Mark Serif"]);
    assert_eq!(index.faces().count(), 3);
}

/// Two versions of one font have the same names, and the catalog lists one of them.
#[test]
fn each_version_of_a_font_is_found_by_its_own_id() {
    let dir = TempDir::new().unwrap();
    let versions = [font("Mark Serif", "Regular", 1), font("Mark Serif", "Regular", 2)];
    let paths: Vec<_> = ["a.ttf", "b.ttf"].iter().map(|name| dir.path().join(name)).collect();
    for (path, bytes) in paths.iter().zip(&versions) {
        std::fs::write(path, bytes).unwrap();
    }
    let catalog = Catalog::of_files(paths.clone());
    assert_eq!(catalog.faces().len(), 1);
    let mut index = FaceIndex::new();
    index.update(&catalog);
    for (path, bytes) in paths.iter().zip(&versions) {
        let face = index.face(id_of(bytes, "MarkSerif-Regular")).unwrap();
        assert_eq!(face.path.as_ref(), Some(path));
    }

    // The same for fonts added for a session.
    let added = Catalog::of_files(Vec::new());
    for bytes in &versions {
        added.add_bytes(bytes.clone(), Source::Document, &Limits::default()).unwrap();
    }
    let mut index = FaceIndex::new();
    index.update(&added);
    for bytes in &versions {
        let face = index.face(id_of(bytes, "MarkSerif-Regular")).unwrap();
        assert_eq!(face.source, Source::Document);
    }
}

/// The names in an id are from the catalog's scan and the tables from the file, so a file saved
/// since the scan would get the id of no font at all.
#[test]
fn a_file_saved_since_the_scan_waits_for_the_next_one() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.ttf");
    std::fs::write(&path, font("Mark Serif", "Regular", 0)).unwrap();
    let catalog = Catalog::of_files(vec![path.clone()]);
    assert_eq!(catalog.faces().len(), 1);
    let newer = font("Mark Serif", "Semibold", 0);
    std::fs::write(&path, &newer).unwrap();
    let mut index = FaceIndex::new();
    index.update(&catalog);
    assert_eq!((index.faces().count(), index.reads()), (0, 0));

    catalog.rescan();
    assert!(index.update(&catalog));
    assert!(index.face(id_of(&newer, "MarkSerif-Semibold")).is_some());
}

#[test]
fn a_cached_id_is_skipped_when_the_catalog_has_an_older_face() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.ttf");
    std::fs::write(&path, font("Mark Serif", "Regular", 1)).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    drop(file);
    let older = Catalog::of_files(vec![path.clone()]);
    assert_eq!(older.faces().len(), 1);

    let replacement = font("Mark Serif", "Regular", 2);
    std::fs::write(&path, &replacement).unwrap();
    let newer = Catalog::of_files(vec![path]);
    let mut index = FaceIndex::new();
    assert!(index.update(&newer));
    assert!(index.face(id_of(&replacement, "MarkSerif-Regular")).is_some());

    assert!(index.update(&older));
    assert_eq!((index.faces().count(), index.reads()), (0, 1));
}

#[test]
fn an_update_reads_only_new_and_changed_files() {
    let dir = TempDir::new().unwrap();
    let paths: Vec<_> = ["a.ttf", "b.ttf"].iter().map(|name| dir.path().join(name)).collect();
    std::fs::write(&paths[0], font("Mark Serif", "Regular", 0)).unwrap();
    std::fs::write(&paths[1], font("Mark Sans", "Regular", 0)).unwrap();
    let catalog = Catalog::of_files(paths.clone());
    let mut index = FaceIndex::new();
    index.update(&catalog);
    assert_eq!(index.reads(), 2);
    assert!(!index.update(&catalog), "an unchanged catalog isn't looked at");

    let newer = font("Mark Sans", "Medium", 3);
    std::fs::write(&paths[1], &newer).unwrap();
    catalog.rescan();
    assert!(index.update(&catalog));
    assert_eq!(index.reads(), 3);
    assert!(index.face(id_of(&newer, "MarkSans-Medium")).is_some());
    assert!(index.face(id_of(&font("Mark Sans", "Regular", 0), "MarkSans-Regular")).is_none(), "the replaced version is gone");
}

#[cfg(unix)]
#[test]
fn an_unreadable_font_is_retried_when_the_catalog_is_unchanged() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let serif_path = dir.path().join("serif.ttf");
    let sans_path = dir.path().join("sans.ttf");
    let serif = font("Mark Serif", "Regular", 0);
    let sans = font("Mark Sans", "Regular", 0);
    std::fs::write(&serif_path, &serif).unwrap();
    std::fs::write(&sans_path, &sans).unwrap();
    let catalog = Catalog::of_files(vec![serif_path, sans_path.clone()]);
    assert_eq!(catalog.faces().len(), 2);

    let allow = |mode| std::fs::set_permissions(&sans_path, std::fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    if std::fs::File::open(&sans_path).is_ok() {
        eprintln!("SKIPPED: root can read a file whatever its mode is");
        return;
    }

    let serif = id_of(&serif, "MarkSerif-Regular");
    let sans = id_of(&sans, "MarkSans-Regular");
    let mut index = FaceIndex::new();
    assert!(index.update(&catalog));
    assert!(index.face(serif).is_some());
    assert!(index.face(sans).is_none());
    assert_eq!(index.reads(), 2);
    assert!(!index.update(&catalog));

    allow(0o600);
    assert!(index.update(&catalog));
    assert!(index.face(serif).is_some());
    assert!(index.face(sans).is_some());
    assert_eq!(index.reads(), 3);
    assert!(!index.update(&catalog));
}

#[test]
fn a_missing_font_is_retried_when_the_scanned_file_returns() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("serif.ttf");
    let away = dir.path().join("away.ttf");
    let bytes = font("Mark Serif", "Regular", 0);
    std::fs::write(&path, &bytes).unwrap();
    let catalog = Catalog::of_files(vec![path.clone()]);
    assert_eq!(catalog.faces().len(), 1);

    std::fs::rename(&path, &away).unwrap();
    let mut index = FaceIndex::new();
    let id = id_of(&bytes, "MarkSerif-Regular");
    assert!(index.update(&catalog));
    assert!(index.face(id).is_none());
    assert!(!index.update(&catalog));

    std::fs::rename(&away, &path).unwrap();
    assert!(index.update(&catalog));
    assert!(index.face(id).is_some());
}

#[test]
fn a_replaced_font_is_retried_when_the_scanned_file_returns() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("serif.ttf");
    let away = dir.path().join("away.ttf");
    let bytes = font("Mark Serif", "Regular", 0);
    std::fs::write(&path, &bytes).unwrap();
    let catalog = Catalog::of_files(vec![path.clone()]);
    assert_eq!(catalog.faces().len(), 1);

    std::fs::rename(&path, &away).unwrap();
    std::fs::write(&path, font("Mark Serif", "Semibold", 0)).unwrap();
    let mut index = FaceIndex::new();
    let id = id_of(&bytes, "MarkSerif-Regular");
    assert!(index.update(&catalog));
    assert!(index.face(id).is_none());
    assert!(!index.update(&catalog), "the replacement is not looked at again");

    std::fs::rename(&away, &path).unwrap();
    assert!(index.update(&catalog));
    assert!(index.face(id).is_some());
    assert!(!index.update(&catalog));
}

#[test]
fn a_missing_font_is_retried_when_a_later_cataloged_version_returns() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("serif.ttf");
    let away = dir.path().join("away.ttf");
    std::fs::write(&path, font("Mark Serif", "Regular", 1)).unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    let catalog = Catalog::of_files(Vec::new());
    let limits = Limits::default();
    catalog.add_file(&path, Source::User, &limits).unwrap();
    assert_eq!(catalog.faces().len(), 1);

    let newer = font("Mark Serif", "Regular", 2);
    std::fs::write(&path, &newer).unwrap();
    catalog.add_file(&path, Source::User, &limits).unwrap();
    assert_eq!(catalog.faces_with_versions().len(), 2);

    std::fs::rename(&path, &away).unwrap();
    let mut index = FaceIndex::new();
    assert!(index.update(&catalog));
    assert_eq!(index.faces().count(), 0);

    std::fs::rename(&away, &path).unwrap();
    assert!(index.update(&catalog));
    assert!(index.face(id_of(&newer, "MarkSerif-Regular")).is_some());
    assert!(!index.update(&catalog), "the older version alone does not rebuild the index");
}

#[test]
fn an_unrecognized_font_does_not_retry_when_the_catalog_is_unchanged() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("serif.ttf");
    let mut bytes = font("Mark Serif", "Regular", 0);
    bytes[..4].copy_from_slice(b"test");
    std::fs::write(&path, &bytes).unwrap();
    let catalog = Catalog::of_files(vec![path]);
    assert_eq!(catalog.faces().len(), 1);
    assert!(Sfnt::read(&mut Cursor::new(&bytes), 0).is_none());

    let mut index = FaceIndex::new();
    assert!(index.update(&catalog));
    assert_eq!(index.faces().count(), 0);
    assert!(!index.update(&catalog));
}

/// A link that takes a font's place leads to a file of the same size and modification time, so only the check of the
/// opened file tells that it is outside the confined folder.
#[cfg(unix)]
#[test]
fn a_font_in_a_confined_folder_is_not_read_through_a_link_out_of_it() {
    let dir = TempDir::new().unwrap();
    let (picked, elsewhere) = (dir.path().join("picked"), dir.path().join("elsewhere"));
    std::fs::create_dir_all(&picked).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let (path, outside, away) = (picked.join("serif.ttf"), elsewhere.join("serif.ttf"), elsewhere.join("away.ttf"));
    let (inside_bytes, outside_bytes) = (font("Mark Serif", "Regular", 1), font("Mark Serif", "Regular", 2));
    assert_eq!(inside_bytes.len(), outside_bytes.len());
    for (file, bytes) in [(&path, &inside_bytes), (&outside, &outside_bytes)] {
        std::fs::write(file, bytes).unwrap();
        std::fs::File::options().write(true).open(file).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    }
    let catalog = Catalog::of_files(vec![path.clone()]);
    catalog.set_confined_dirs(vec![picked]);
    assert_eq!(catalog.faces().len(), 1);

    std::fs::rename(&path, &away).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    assert!(catalog.faces()[0].is_file_current(), "the size and time do not tell the two files apart");
    let mut index = FaceIndex::new();
    assert!(index.update(&catalog));
    assert_eq!(index.faces().count(), 0, "the linked font has no id");
    assert!(!index.update(&catalog), "the link does not rebuild the index");

    // Added by its path, the linked font is read; the face of the confined folder takes nothing from that read.
    let linked = id_of(&outside_bytes, "MarkSerif-Regular");
    catalog.add_file(&path, Source::Document, &Limits::default()).unwrap();
    assert!(index.update(&catalog));
    assert_eq!(index.face(linked).unwrap().source, Source::Document);
    catalog.remove_added(Source::Document);
    assert!(index.update(&catalog));
    assert_eq!(index.faces().count(), 0, "the linked font's id went with the added font");

    std::fs::remove_file(&path).unwrap();
    std::fs::rename(&away, &path).unwrap();
    assert!(index.update(&catalog));
    assert!(index.face(id_of(&inside_bytes, "MarkSerif-Regular")).is_some());
    assert!(!index.update(&catalog));
}

/// The file is the same one, so its id is known, but it is no longer in the confined folder.
#[cfg(unix)]
#[test]
fn a_cached_confined_font_is_unavailable_when_its_folder_moves_outside() {
    let dir = TempDir::new().unwrap();
    let picked = dir.path().join("picked");
    let subfolder = picked.join("fonts");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&subfolder).unwrap();
    let path = subfolder.join("serif.ttf");
    let bytes = font("Mark Serif", "Regular", 1);
    let id = id_of(&bytes, "MarkSerif-Regular");
    std::fs::write(&path, bytes).unwrap();
    let key = FileKey::at(&path).unwrap();
    let catalog = Catalog::of_files(vec![path.clone()]);
    catalog.set_confined_dirs(vec![picked]);
    let mut index = FaceIndex::new();
    assert!(index.update(&catalog));
    assert!(index.face(id).is_some());

    std::fs::rename(&subfolder, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &subfolder).unwrap();
    assert_eq!(FileKey::at(&path), Some(key));
    assert!(index.face(id).unwrap().is_file_current());
    let added = font("Mark Sans", "Regular", 2);
    let added_id = id_of(&added, "MarkSans-Regular");
    catalog.add_bytes(added, Source::Document, &Limits::default()).unwrap();
    assert!(index.update(&catalog));
    assert!(index.face(added_id).is_some());
    assert!(index.face(id).is_none());

    std::fs::remove_file(&subfolder).unwrap();
    std::fs::rename(&outside, &subfolder).unwrap();
    assert!(index.update(&catalog));
    assert!(index.face(id).is_some());
}

/// The error of a read that a later one may not have.
fn timed_out() -> FontFileError {
    std::io::Error::from(std::io::ErrorKind::TimedOut).into()
}

#[test]
fn a_font_that_opens_but_fails_to_read_is_retried_less_and_less_often() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("serif.ttf");
    let bytes = font("Mark Serif", "Regular", 0);
    std::fs::write(&path, &bytes).unwrap();
    let catalog = Catalog::of_files(vec![path]);
    let id = id_of(&bytes, "MarkSerif-Regular");

    // It fails once: the next call reads it.
    let mut index = FaceIndex::new();
    let mut fails = |_: &FaceInfo, _: &FileKey| Err(timed_out());
    assert!(index.update_with(&catalog, &mut fails));
    assert!(index.face(id).is_none());
    assert!(index.update(&catalog));
    assert!(index.face(id).is_some());
    assert_eq!(index.reads(), 2);
    assert!(!index.update(&catalog));

    // It keeps failing: few of the calls read it.
    let mut index = FaceIndex::new();
    let tried: Vec<u32> = (1..=100).filter(|_| index.update_with(&catalog, &mut fails)).collect();
    assert_eq!(tried, [1, 2, 4, 8, 16, 32, 64]);
    assert_eq!(index.reads(), 7);
    // A scan that finds the same file starts over, and a readable file is found at the next try.
    catalog.rescan();
    assert!(index.update_with(&catalog, &mut fails));
    assert!(index.update(&catalog));
    assert!(index.face(id).is_some());
}

/// Each failing file waits for its own next try, also when another file rebuilds the index.
#[test]
fn a_failing_font_waits_while_another_font_comes_back() {
    let dir = TempDir::new().unwrap();
    let (serif_path, sans_path, away) = (dir.path().join("serif.ttf"), dir.path().join("sans.ttf"), dir.path().join("away.ttf"));
    let sans = font("Mark Sans", "Regular", 0);
    std::fs::write(&serif_path, font("Mark Serif", "Regular", 0)).unwrap();
    std::fs::write(&sans_path, &sans).unwrap();
    let catalog = Catalog::of_files(vec![serif_path.clone(), sans_path.clone()]);
    assert_eq!(catalog.faces().len(), 2);
    std::fs::rename(&sans_path, &away).unwrap();

    let mut index = FaceIndex::new();
    let mut read = Vec::new();
    let mut fails = |_: &FaceInfo, key: &FileKey| {
        read.push(key.path.clone());
        Err(timed_out())
    };
    // The serif font fails at calls 1, 2 and 4, so its next try is call 8.
    let tried: Vec<u32> = (1..=5).filter(|_| index.update_with(&catalog, &mut fails)).collect();
    assert_eq!(tried, [1, 2, 4]);
    std::fs::rename(&away, &sans_path).unwrap();
    // The sans font is back and fails for the first time: it is tried at the next call.
    let tried: Vec<u32> = (6..=8).filter(|_| index.update_with(&catalog, &mut fails)).collect();
    assert_eq!(tried, [6, 7, 8]);
    assert_eq!(read[3..], [sans_path.clone(), sans_path, serif_path]);
}

/// The faces of a suitcase share one read of its resource fork, also when it fails.
#[test]
fn a_failed_suitcase_read_is_made_once_for_all_its_faces() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("mark.ttc");
    std::fs::write(&path, collection(&[font("Mark Serif", "Regular", 0), font("Mark Serif", "Bold", 0)])).unwrap();
    let faces = Catalog::of_files(vec![path.clone()]).faces();
    assert_eq!(faces.len(), 2);
    let mut key = FileKey::at(&path).unwrap();
    let reads_of = |key: &FileKey| {
        let (mut file, mut reads) = (FileFaces::default(), 0);
        for face in faces.iter() {
            assert!(file.id(face, key, &mut reads, &mut |_, _| Err(timed_out())).is_none());
        }
        reads
    };
    assert_eq!(reads_of(&key), 2, "each face of a collection is read on its own");
    key.stamp.len = 0;
    assert_eq!(reads_of(&key), 1);
}

#[test]
fn a_font_added_as_bytes_has_the_id_of_its_file() {
    let bytes = font("Mark Serif", "Regular", 0);
    let catalog = Catalog::of_files(Vec::new());
    catalog.add_bytes(bytes.clone(), Source::Bundled, &Limits::default()).unwrap();
    let mut index = FaceIndex::new();
    index.update(&catalog);
    assert_eq!(index.face(id_of(&bytes, "MarkSerif-Regular")).unwrap().source, Source::Bundled);
}

/// A classic Mac font file: no data, and its fonts as `sfnt` resources in its resource fork.
#[cfg(target_os = "macos")]
#[test]
fn suitcase_fonts_are_identified_by_their_bytes_in_one_read() {
    let fonts = [font("Mark Serif", "Regular", 0), font("Mark Serif", "Bold", 0)];
    let mut data = Vec::new();
    let mut map = vec![0; 24];
    // The type list and name list offsets, then one type (`sfnt`) with two resources.
    map.extend([0, 28, 0, 62, 0, 0]);
    map.extend(b"sfnt");
    map.extend([0, 1, 0, 10]);
    for bytes in &fonts {
        map.extend([0x13, 0x88, 0xFF, 0xFF]);
        map.extend((data.len() as u32).to_be_bytes());
        map.extend([0; 4]);
        data.extend((bytes.len() as u32).to_be_bytes());
        data.extend(bytes);
    }
    let mut fork: Vec<u8> = [16, 16 + data.len(), data.len(), map.len()].iter().flat_map(|v| (*v as u32).to_be_bytes()).collect();
    fork.extend(data);
    fork.extend(map);

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("Mark Serif");
    std::fs::write(&path, []).unwrap();
    std::fs::write(path.join("..namedfork/rsrc"), fork).unwrap();
    let mut index = FaceIndex::new();
    index.update(&Catalog::of_files(vec![path]));
    for (bytes, name) in fonts.iter().zip(["MarkSerif-Regular", "MarkSerif-Bold"]) {
        let id = Sfnt::of_bytes(bytes).unwrap().face_id(&[], Some(name));
        assert!(index.face(id).is_some(), "{:?}", index.faces().collect::<Vec<_>>());
    }
    assert_eq!(index.reads(), 1);
}

/// Ids are stored in users' files, so they can't change. The expected ones were computed with the
/// reference xxHash library from the recipe: each table's tag, checksum and length, then the
/// number of axis settings, each one's tag and value, then the PostScript name.
#[test]
fn face_ids_are_the_ones_users_files_hold() {
    let bytes = |sums: [u32; 3]| {
        let bodies: [(&[u8; 4], Vec<u8>); 3] = [(b"glyf", vec![0, 0, 0, 1]), (b"head", (0..12).collect()), (b"name", vec![0, 0, 0, 0, 0, 6])];
        let mut out = vec![0, 1, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0];
        let mut at = 12 + 16 * bodies.len();
        for ((tag, body), sum) in bodies.iter().zip(sums) {
            out.extend(*tag);
            out.extend([sum, at as u32, body.len() as u32].iter().flat_map(|v| v.to_be_bytes()));
            at += body.len();
        }
        out.extend(bodies.into_iter().flat_map(|(_, body)| body));
        out
    };
    let id = |text: &str| text.parse::<FaceId>().unwrap();
    let summed = bytes([0x0102_0304, 0x0506_0708, 0x090A_0B0C]);
    let font = Sfnt::read(&mut Cursor::new(&summed), 0).unwrap();
    assert_eq!(font.face_id(&[], None), id("3eb49af585e0471fcfe3fd25f6ae5df8"));
    assert_eq!(font.face_id(&[(*b"wght", 700.0)], Some("Test-Bold")), id("3b332b4f0bd146a94016059c17e7d478"));
    assert_eq!(Sfnt::of_bytes(&summed).unwrap().face_id(&[], Some("Test")), id("5564e8244940f064f63d9d2a9fb159aa"));
    // Without checksums, `head` and `name` tell fonts apart.
    let unsummed = Sfnt::read(&mut Cursor::new(bytes([0; 3])), 0).unwrap();
    assert_eq!(unsummed.face_id(&[], Some("Test")), id("b5fc46ef936708b490ac71e477d71b4f"));
}

#[test]
fn a_damaged_font_has_no_id() {
    let bytes = collection(&[font("Mark Serif", "Regular", 0)]);
    let read = |bytes: &[u8], index| Sfnt::read(&mut Cursor::new(bytes), index);
    assert!(read(&bytes, 0).is_some());
    assert!(read(&bytes, 1).is_none(), "no such face");
    assert!(read(&bytes[..bytes.len().min(30)], 0).is_none(), "the table directory is cut off");
    assert!(read(b"", 0).is_none());
    assert!(read(&[0; 64], 0).is_none(), "no font signature");
}

#[test]
fn ids_that_are_not_ids_are_refused() {
    let face = FaceId(0xAB);
    assert_eq!(face.to_string().parse(), Ok(face));
    assert_eq!("ab".parse::<FaceId>(), Err(BadFaceId));
    assert_eq!("+0000000000000000000000000000000ab".get(..32).unwrap().parse::<FaceId>(), Err(BadFaceId));
    let id = mark(0xAB);
    assert_eq!(id.to_string().parse(), Ok(id));
    assert_eq!("000000000000000000000000000000ab".parse::<MarkId>(), Err(BadMarkId));
    assert_eq!("00000000-0000-0000-0000-0000000000-b".parse::<MarkId>(), Err(BadMarkId));
}

#[test]
fn a_file_key_changes_with_its_file_and_keeps_its_path() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.ttf");
    assert_eq!(FileKey::at(&path), None);
    assert_eq!(FileKey::at(dir.path()), None, "a folder is no font file");
    std::fs::write(&path, b"one").unwrap();
    let key = FileKey::at(&path).unwrap();
    assert_eq!(FileKey::at(&path), Some(key.clone()));
    std::fs::write(&path, b"three").unwrap();
    assert_ne!(FileKey::at(&path), Some(key));
    assert_eq!(path_bytes::from_bytes(path_bytes::to_bytes(&path)), Some(path));
}
