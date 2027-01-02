//! The user's own font folder and font registry key, in place of the stand-ins the other tests use.

use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::process::Command;

use write_fonts::from_obj::ToOwnedTable;
use write_fonts::read::{FontRef, TableProvider};
use write_fonts::types::Fixed;

use super::*;

/// `FILE_SHARE_READ`: while such a handle is open, no program can move or delete the file.
const SHARE_READ_ONLY: u32 = 1;

/// Build `build` of a font that Windows loads: the Ubuntu test font under the name `family`.
fn build(family: &str, build: i32) -> Vec<u8> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../font-subset/tests/data/ubuntu/Ubuntu-Regular.ttf");
    let source = std::fs::read(source).unwrap();
    let source = FontRef::new(&source).unwrap();
    let mut head: Head = source.head().unwrap().to_owned_table();
    head.font_revision = Fixed::from_i32(build);
    let names = name_table(&[(1, family), (2, "Regular"), (3, family), (4, family), (6, family)]);
    let mut builder = FontBuilder::new();
    builder.add_table(&names).unwrap().add_table(&head).unwrap().copy_missing_tables(source);
    builder.build()
}

fn hold(path: &Path) -> File {
    File::options().read(true).share_mode(SHARE_READ_ONLY).open(path).unwrap()
}

/// The names and paths of the user's font registry values for `family`, as `reg` reads them.
fn registry_values(family: &str) -> Vec<(String, PathBuf)> {
    let family = format!("{family} (");
    let key = format!(r"HKCU\{}", craft_font_os_windows::FONTS_KEY);
    let out = Command::new("reg").args(["query", &key]).output().unwrap();
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    let values = out.lines().filter_map(|line| line.split_once("REG_SZ"));
    values.map(|(name, path)| (name.trim().to_string(), PathBuf::from(path.trim()))).filter(|(name, _)| name.starts_with(&family)).collect()
}

/// A family in a store of its own whose copies go in the user's font folder. Dropping it takes out
/// of the folder, the registry and the session whatever is left of the family.
struct RealFonts {
    root: PathBuf,
    store: FontStore,
    family: String,
    /// The folder of the family's copies.
    copies: PathBuf,
}

impl RealFonts {
    /// Installs the first build in the store only.
    fn new() -> (Self, InstalledFamily) {
        let family = format!("CraftStoreTest{}", std::process::id());
        let root = std::env::temp_dir().join(&family);
        let folder = OsFontFolder::for_env(&FontEnv::from_process()).unwrap();
        let fonts = folder.dir().to_path_buf();
        let store = FontStore::new(root.join("store"), Caller::User).with_os_fonts(folder);
        let installed = store.install_own_family(APP, &[&build(&family, 1)]).unwrap();
        (Self { root, store, copies: fonts.join(&installed.dir), family }, installed)
    }

    fn store_file(&self, installed: &InstalledFamily) -> PathBuf {
        self.store.dir.join(&installed.dir).join(&installed.files[0].name)
    }

    fn copy(&self, installed: &InstalledFamily) -> PathBuf {
        self.copies.join(&installed.files[0].name)
    }

    /// The store holds `installed` whole, and Windows lists its copy and has loaded that file.
    fn assert_everywhere(&self, installed: &InstalledFamily) {
        assert_eq!(self.store.installed_family(SOURCE, &self.family).as_ref(), Some(installed));
        assert_eq!(self.store.verify(), []);
        let copy = self.copy(installed);
        assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(self.store_file(installed)).unwrap());
        assert_eq!(registry_values(&self.family), [(format!("{} (TrueType)", self.family), copy.clone())]);
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let loaded = craft_font_os_windows::gdi_font_files(true);
        let ours: Vec<String> = loaded.iter().map(|p| lower(p)).filter(|p| p.contains(&lower(&self.copies))).collect();
        assert_eq!(ours, [lower(&copy)]);
    }
}

impl Drop for RealFonts {
    fn drop(&mut self) {
        let _ = self.store.remove_family(SOURCE, &self.family);
        for name in entries(&self.copies) {
            craft_font_os_windows::unload(&self.copies.join(name));
        }
        for (name, _) in registry_values(&self.family).iter().filter(|(_, path)| path.starts_with(&self.copies)) {
            let key = format!(r"HKCU\{}", craft_font_os_windows::FONTS_KEY);
            let _ = Command::new("reg").args(["delete", &key, "/v", name, "/f"]).status();
        }
        let _ = std::fs::remove_dir_all(&self.copies);
        // The store's own folder there, unless it holds another family.
        let _ = self.copies.parent().map(std::fs::remove_dir);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Another program has the copy open that a crash left aside, with a folder in its place, while the
/// user makes a new build available. The next change after that deletes it. In a folder of the test.
#[test]
fn a_copy_a_withdrawal_left_aside_is_deleted_once_it_is_closed() {
    let f = Fixture::new();
    let copy = withdrawal_stopped(&f);
    let aside = copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()));
    std::fs::rename(&copy, &aside).unwrap();
    std::fs::create_dir(&copy).unwrap();
    let held = hold(&aside);
    let new = font("My Sans", "Regular", 600);
    f.install(&[&new]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    // The result names only the copy that is there to use; the ledger lists both.
    assert_eq!(contents(&copies), std::slice::from_ref(&new));
    assert!(f.store.available_files(SOURCE, "My Sans").contains(&copy) && aside.is_file());

    // A change to another family settles this one too.
    drop(held);
    f.install(&[&font("Other Sans", "Regular", 500)]);
    f.store.make_available(SOURCE, "Other Sans").unwrap();
    assert!(!aside.exists() && copy.is_dir());
    assert_eq!(contents(&f.store.available_files(SOURCE, "My Sans")), [new]);
}

#[test]
#[ignore = "changes the user's fonts: runs only on a CI runner, with CRAFT_FONT_STORE_REAL_INSTALL=1"]
fn a_family_for_every_program_waits_for_its_files_in_use() {
    let set = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    assert!(set("CRAFT_FONT_STORE_REAL_INSTALL", "1") && set("GITHUB_ACTIONS", "true"), "this test changes the user's fonts");

    let (f, old) = RealFonts::new();
    assert_eq!(registry_values(&f.family), []);
    assert_eq!(f.store.make_available(SOURCE, &f.family).unwrap(), [f.copy(&old)]);
    f.assert_everywhere(&old);

    // An update goes in beside the files of the old build that another program has open.
    let newer = build(&f.family, 2);
    let held = [hold(&f.store_file(&old)), hold(&f.copy(&old))];
    let new = f.store.install_own_family(APP, &[&newer]).unwrap();
    assert_ne!(f.copy(&new), f.copy(&old));
    f.assert_everywhere(&new);
    assert_eq!(f.store.pending_files(SOURCE, &f.family), [""; 0]);
    assert!(f.store_file(&old).is_file() && f.copy(&old).is_file());

    // Installing the build again once they are closed takes them out.
    drop(held);
    assert_eq!(f.store.install_own_family(APP, &[&newer]).unwrap(), new);
    f.assert_everywhere(&new);
    assert!(!f.store_file(&old).exists() && !f.copy(&old).exists());

    // A removal fails while the copy, or the store's file, is open, and the family stays whole.
    for path in [f.copy(&new), f.store_file(&new)] {
        let held = hold(&path);
        assert!(matches!(f.store.remove_family(SOURCE, &f.family), Err(Error::Io { .. })), "{}", path.display());
        f.assert_everywhere(&new);
        drop(held);
    }

    f.store.remove_family(SOURCE, &f.family).unwrap();
    assert_eq!(registry_values(&f.family), []);
    assert!(!f.copies.exists() && !f.store_file(&new).exists());
    assert_eq!(f.store.installed_family(SOURCE, &f.family), None);
    assert!(f.store.available_files(SOURCE, &f.family).is_empty());
}
