//! Helpers of one system's tests in which clippy refuses `unwrap`, since it does not see the `test` in `all(..)`.

#[cfg(all(test, unix))]
fn pipe(path: &Path) -> PathBuf {
    std::fs::hard_link(path, other(path)).unwrap();
    other(path).canonicalize().expect("a pipe")
}

#[cfg(all(all(test, feature = "links"), target_os = "linux"))]
mod links {
    fn target(path: &Path) -> PathBuf {
        assert_eq!(path.read_link().unwrap(), other(path));
        match path.read_link() {
            Ok(link) => link,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn a_link_is_followed() {
        assert_eq!(target(path()).metadata().unwrap().len(), 1);
    }
}

impl Child {
    #[cfg(all(test, not(windows)))]
    fn refused(&self) -> Error {
        self.start().unwrap_err()
    }
}

fn start(child: &Child) {
    #[cfg(all(test, windows))]
    child.before_start.take().unwrap();
    child.run();
}

/// The attribute allows another lint.
#[cfg(all(test, unix))]
#[allow(clippy::expect_used, reason = "tests")]
fn mode(path: &Path) -> u32 {
    let found = path.metadata().expect("a file");
    found.mode().checked_sub(1).unwrap()
}

trait Owned {
    #[cfg(all(test, unix))]
    fn owner(&self) -> u32 {
        self.metadata().unwrap().uid()
    }
}

fn configure(mode: Mode) {
    match mode {
        #[cfg(all(test, windows))]
        Mode::Fake => fake().unwrap(),
        _ => real(),
    }
}

#[cfg(all(test, unix))]
fn owners(path: &Path) -> Vec<u32> {
    vec![path.metadata().unwrap().uid(); 2]
}

#[cfg(all(test, unix))]
fn is_link(path: &Path) -> bool {
    matches!(path.read_link().unwrap(), link if link == other(path).canonicalize().unwrap())
}

/// The closures in these constants run later.
impl Child {
    #[cfg(all(test, unix))]
    const READ: fn(&Path) -> PathBuf = |path| path.read_link().unwrap();
}

trait Reader {
    #[cfg(all(test, unix))]
    const READ: fn(&Path) -> PathBuf = |path| path.read_link().unwrap();
}

fn child() -> io::Result<Child> {
    #[cfg(all(test, windows))]
    fake().unwrap().start()?;
    Ok(Child {
        #[cfg(all(test, windows))]
        before_start: fake().unwrap(),
        names: [
            #[cfg(all(test, windows))]
            fake().unwrap().name,
        ],
    })
}

/// A call of a `const fn` can run in the tests.
#[cfg(all(test, unix))]
const fn half(mode: u32) -> u32 {
    mode.checked_div(2).unwrap()
}
