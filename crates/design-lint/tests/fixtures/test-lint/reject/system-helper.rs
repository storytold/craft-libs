//! Helpers that every system compiles, and that only the tests of some systems use. Written for this rule.

fn socket_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(name)
}

#[cfg(unix)]
#[test]
fn a_socket_file_goes_with_its_listener() {
    let path = socket_path("gone");
    drop(listen(&path));
    assert!(!path.exists());
}

/// Used through another helper, which only the test for Linux uses.
const LIMIT: usize = 16;

/// The descriptors that this process has open.
fn open_files() -> usize {
    std::fs::read_dir("/proc/self/fd").unwrap().take(LIMIT).count()
}

#[test]
#[cfg(target_os = "linux")]
fn a_refused_file_leaves_no_descriptor() {
    let before = open_files();
    assert!(refuse().is_err());
    assert_eq!(open_files(), before);
}

mod windows {
    static NAME: &str = "craft-lint-test";

    #[test]
    fn the_name_of_a_pipe_has_its_prefix() {
        #[cfg(not(unix))]
        assert_eq!(pipe(NAME), format!(r"\\.\pipe\{NAME}"));
        assert_eq!(pipe(""), "");
    }
}

/// Every caller is in a block for one system.
fn owner(path: &Path) -> u32 {
    path.metadata().unwrap().uid()
}

#[test]
fn a_private_file_belongs_to_its_user() {
    let file = private();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        assert_eq!(owner(&file), user());
    }
    assert_eq!(file.metadata().unwrap().len(), 0);
}
