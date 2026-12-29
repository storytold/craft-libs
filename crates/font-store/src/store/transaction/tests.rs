use super::super::folder::go_on;
use super::*;

/// A folder deleted when dropped.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A folder that can't be opened now can still hold the font that an install moved out.
#[cfg(unix)]
#[test]
fn a_temporary_folder_that_cannot_be_opened_is_not_swept() {
    use std::os::unix::fs::PermissionsExt;
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-unopened-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let stage = Stage::new(&root.0).unwrap();
    let (path, name) = (root.0.join(STAGING), Path::new(stage.dir.file_name().unwrap()));
    let staging = open_or_create_folder(&path).unwrap();
    assert!(!is_waiting(&staging, name), "it has no record");
    let set_mode = |mode| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o000);
    if std::fs::metadata(&stage.dir).is_ok() {
        set_mode(0o755);
        return; // Modes don't hold root back.
    }
    let is_kept = is_waiting(&staging, name);
    set_mode(0o755);
    assert!(is_kept);
    assert!(!is_waiting(&staging, Path::new("1-1")), "it is gone");
}

/// A new font can't move to the temporary folder, where a folder has its name.
#[test]
fn a_new_font_that_cannot_move_out_is_deleted_only_while_it_is_the_stores() {
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-transaction-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let family = root.0.join("family");
    std::fs::create_dir_all(&family).unwrap();
    let stage = Stage::new(&root.0).unwrap();
    let staged = ["A.ttf", "B.ttf"].map(|name| stage.write(name, b"new").unwrap());
    let commit = Commit::apply(Folder::ByPath(family.clone()), &stage, &staged, &go_on).unwrap();
    for name in ["A.ttf.new", "B.ttf.new"] {
        std::fs::create_dir(stage.dir.join(name)).unwrap();
        std::fs::write(stage.dir.join(name).join("in the way"), b"").unwrap();
    }

    assert_eq!(commit.take_new_out(&commit.moved[0], &|| {}), None);
    assert!(!family.join("A.ttf").exists());

    // Another program replaces the font after the move failed.
    let theirs = family.join("B.ttf");
    let replace = || {
        std::fs::remove_file(&theirs).unwrap();
        std::fs::write(&theirs, b"mine").unwrap();
    };
    assert_eq!(commit.take_new_out(&commit.moved[1], &replace), None);
    assert_eq!(std::fs::read(&theirs).unwrap(), b"mine");
}
