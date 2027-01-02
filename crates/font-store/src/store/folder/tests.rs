use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// A folder deleted when dropped.
struct Root(PathBuf);

impl Root {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!("craft-font-store-folder-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    /// A folder named `name` with one file.
    fn folder(&self, name: &str, file: &str, text: &str) -> PathBuf {
        let folder = self.0.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(file), text).unwrap();
        folder
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_folder_goes_back_only_where_nothing_is() {
    let root = Root::new();
    let (aside, place) = (root.folder(".removing/1-1/removed", "Mine.ttf", "first"), root.0.join("place"));

    let stage = open_stage(aside.parent().unwrap()).unwrap();

    // An empty folder is made there once it is known what goes back.
    assert!(put_back_with(&stage, &aside, &place, &|| std::fs::create_dir(&place).unwrap()).is_err());
    assert_eq!(std::fs::read_dir(&place).unwrap().count(), 0, "the new folder is left as it was");
    assert_eq!(read(&aside.join("Mine.ttf")), "first");

    std::fs::remove_dir(&place).unwrap();
    put_back(&stage, &aside, &place).unwrap();
    assert_eq!(read(&place.join("Mine.ttf")), "first");
    assert!(!aside.exists());
}

#[test]
fn a_file_goes_back_only_where_nothing_is() {
    let root = Root::new();
    let (aside, place) = (root.folder(".removing/1-1", "A.ttf.old", "first").join("A.ttf.old"), root.0.join("A.ttf"));
    let stage = open_stage(aside.parent().unwrap()).unwrap();

    assert!(put_back_with(&stage, &aside, &place, &|| std::fs::write(&place, "second").unwrap()).is_err());
    assert_eq!((read(&place), read(&aside)), ("second".into(), "first".into()));

    std::fs::remove_file(&place).unwrap();
    put_back(&stage, &aside, &place).unwrap();
    assert_eq!(read(&place), "first");
    assert!(!aside.exists());
}

#[cfg(unix)]
thread_local! {
    /// Hard links fail in this thread, as on a volume that has none.
    pub(super) static NO_HARD_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[test]
fn a_file_goes_back_without_a_hard_link() {
    let root = Root::new();
    let aside = root.folder(".removing/1-1", "A.ttf.old", "first").join("A.ttf.old");
    let place = root.folder("family", "A.ttf", "second").join("A.ttf");
    let stage = open_stage(aside.parent().unwrap()).unwrap();
    NO_HARD_LINKS.set(true);

    assert_eq!(put_back(&stage, &aside, &place).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert_eq!((read(&place), read(&aside)), ("second".into(), "first".into()));

    std::fs::remove_file(&place).unwrap();
    put_back(&stage, &aside, &place).unwrap();
    NO_HARD_LINKS.set(false);
    assert_eq!(read(&place), "first");
    assert!(!aside.exists());
}

/// Another program's copy of a font has the same bytes and is another file.
#[test]
fn a_copy_with_the_same_bytes_is_another_file() {
    let root = Root::new();
    let folder = root.folder("family", "A.ttf", "font");
    let (font, copy) = (folder.join("A.ttf"), folder.join("copy"));
    std::fs::write(&copy, "font").unwrap();
    for held in [Folder::ByPath(folder.clone()), Folder::hold(&folder).unwrap()] {
        let id = held.file_stamp(&font);
        assert!(id.is_some());
        assert_eq!(held.file_stamp(&font), id);
        assert_ne!(held.file_stamp(&copy), id);
    }
}

#[cfg(unix)]
#[test]
fn a_link_goes_back_only_where_nothing_is() {
    let root = Root::new();
    let elsewhere = root.folder("elsewhere", "Mine.ttf", "outside");
    let (aside, place) = (root.0.join(".removing/1-1/removed"), root.0.join("place"));
    std::fs::create_dir_all(aside.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &aside).unwrap();
    let stage = open_stage(aside.parent().unwrap()).unwrap();

    assert!(put_back_with(&stage, &aside, &place, &|| std::fs::write(&place, "second").unwrap()).is_err());
    assert_eq!(read(&place), "second");
    assert_eq!(std::fs::read_link(&aside).unwrap(), elsewhere);

    std::fs::remove_file(&place).unwrap();
    put_back(&stage, &aside, &place).unwrap();
    assert_eq!(std::fs::read_link(&place).unwrap(), elsewhere);
    assert!(std::fs::symlink_metadata(&aside).is_err());
    assert_eq!(read(&elsewhere.join("Mine.ttf")), "outside");
}

/// A link takes the place of the folder of removals before something goes back.
#[cfg(unix)]
#[test]
fn a_folder_goes_back_from_the_temporary_folder_held() {
    let root = Root::new();
    let (aside, place) = (root.folder(".removing/1-1/removed", "Mine.ttf", "first"), root.0.join("place"));
    let theirs = root.folder("elsewhere/1-1/removed", "Mine.ttf", "second");
    let stage = open_stage(aside.parent().unwrap()).unwrap();
    std::fs::rename(root.0.join(".removing"), root.0.join("moved")).unwrap();
    std::os::unix::fs::symlink(root.0.join("elsewhere"), root.0.join(".removing")).unwrap();

    assert!(open_stage(aside.parent().unwrap()).is_err(), "the link is not followed");
    put_back(&stage, &aside, &place).unwrap();
    assert_eq!(read(&place.join("Mine.ttf")), "first");
    assert_eq!(read(&theirs.join("Mine.ttf")), "second");
    assert!(!root.0.join("moved/1-1/removed").exists());
}

#[test]
fn a_held_folder_reads_its_regular_files_up_to_a_size() {
    let root = Root::new();
    let folder = root.folder("family", "A.ttf", "font");
    std::fs::create_dir(folder.join("B.ttf")).unwrap();
    let held = Folder::hold(&folder).unwrap();
    assert_eq!(held.file_names().unwrap(), ["A.ttf"]);
    assert_eq!(held.read_file(&folder.join("A.ttf"), 4).unwrap().as_deref(), Some(&b"font"[..]));
    assert_eq!(held.read_file(&folder.join("A.ttf"), 3).unwrap(), None);
    assert_eq!(held.read_file(&folder.join("B.ttf"), 4).unwrap(), None);
    assert_eq!(held.read_file(&folder.join("C.ttf"), 4).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert!(held.same_file(&folder.join("A.ttf"), &folder.join("A.ttf")));
    assert!(!held.same_file(&folder.join("A.ttf"), &folder.join("C.ttf")));

    let missing = Folder::hold(&root.0.join("missing")).unwrap();
    assert!(missing.file_names().unwrap().is_empty());
}

/// A link to a folder with files of the same names takes the place of the folder held.
#[cfg(unix)]
#[test]
fn a_held_folder_is_read_also_when_a_link_takes_its_place() {
    let root = Root::new();
    let (folder, elsewhere) = (root.folder("family", "A.ttf", "font"), root.folder("elsewhere", "A.ttf", "mine"));
    std::fs::write(elsewhere.join("B.ttf"), "mine").unwrap();
    let held = Folder::hold(&folder).unwrap();
    std::fs::rename(&folder, root.0.join("moved")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();

    assert_eq!(held.file_names().unwrap(), ["A.ttf"]);
    assert_eq!(held.read_file(&folder.join("A.ttf"), 100).unwrap().as_deref(), Some(&b"font"[..]));
    assert_eq!(held.find(&folder.join("B.ttf")).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert!(!held.same_file(&folder.join("B.ttf"), &folder.join("B.ttf")));
}

/// The folder above a store with a relative path of one name is the empty path.
#[test]
fn the_empty_path_is_the_current_folder() {
    let root = Root::new();
    let (here, stage) = (Dir::open(Path::new(".")).unwrap(), Dir::open(&root.0).unwrap());
    assert!(here.holds(Path::new("")).unwrap() && !stage.holds(Path::new("")).unwrap());
    assert!(Dir::open(Path::new("")).unwrap().in_place());
    make_again(Path::new(""), &stage).unwrap();

    // The nearest folder that is there counts, which is the current one here, and nothing is made in it.
    let missing = Path::new("a-folder-that-is-gone/family");
    assert_eq!(make_again(missing, &here).unwrap_err().kind(), io::ErrorKind::Other);
    assert!(!missing.parent().unwrap().exists());
}
