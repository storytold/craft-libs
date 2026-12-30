//! Helpers with the `cfg` of the tests that use them, and helpers of every system's tests. Written for this rule.

#[cfg(unix)]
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

/// Two tests, one for each system.
fn name() -> String {
    format!("craft-{}", std::process::id())
}

#[cfg(unix)]
#[test]
fn a_socket_has_the_name() {
    assert!(socket(&name()).ends_with(".sock"));
}

#[cfg(windows)]
#[test]
fn a_pipe_has_the_name() {
    assert!(pipe(&name()).starts_with(r"\\.\pipe\"));
}

/// The helper is inside the block for the system.
#[test]
fn a_window_opens_no_console() {
    let mut command = command();
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        fn quoted(name: &str) -> String {
            format!("\"{name}\"")
        }
        command.creation_flags(CREATE_NO_WINDOW).arg(quoted("name"));
    }
    assert!(command.status().unwrap().success());
}

/// `cfg!` compiles both branches.
fn separator() -> char {
    if cfg!(windows) { fallback() } else { '/' }
}

fn fallback() -> char {
    '\\'
}

#[test]
fn a_path_has_its_separator() {
    assert_eq!(joined(), format!("a{}b", separator()));
}

/// Used by its name in a string, a macro and an attribute.
const WIDTH: usize = 4;

fn hex(value: u32) -> String {
    format!("{value:08x}")
}

fn mode(text: &str) -> u32 {
    text.len() as u32
}

#[derive(Deserialize)]
struct Entry {
    #[serde(with = "mode")]
    mode: u32,
}

proptest! {
    #[test]
    fn a_number_keeps_its_width(value in 0..9_u32) {
        prop_assert_eq!(hex(value), format!("{value:>0WIDTH$}{WIDTH}"));
    }
}

#[cfg(unix)]
#[test]
fn a_mode_has_three_digits() {
    assert_eq!((hex(0o600), mode("abc"), WIDTH), (String::new(), 3, 4));
}

/// The author keeps it for the other systems.
#[allow(dead_code, reason = "for a failed test")]
fn dump(path: &Path) {
    println!("{path:?}");
}

/// The compiler says on every system that nothing uses it.
fn unused_everywhere() {}

/// Another crate can use it.
pub fn shared(path: &Path) -> bool {
    path.exists()
}

#[cfg(unix)]
#[test]
fn a_link_leads_to_its_file() {
    dump(&link());
    assert!(shared(&link()));
}

#[cfg(feature = "links")]
#[test]
fn a_feature_is_no_system() {
    assert_eq!(depth(3), 3);
}

fn depth(links: usize) -> usize {
    links
}
