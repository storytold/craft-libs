//! Tests of one system that clippy takes for test code, or that it refuses on every system.

#[cfg(test)]
#[cfg(unix)]
fn pipe(path: &Path) -> PathBuf {
    std::fs::hard_link(path, other(path)).unwrap();
    other(path)
}

#[cfg(all(test, unix))]
#[test]
fn a_pipe_is_not_read() {
    fn size(path: &Path) -> u64 {
        path.metadata().unwrap().len()
    }
    assert_eq!(size(path()), 0);
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "tests")]
mod links {
    fn target(path: &Path) -> PathBuf {
        path.read_link().unwrap()
    }
}

#[cfg(test)]
mod tests {
    #[cfg(all(test, windows))]
    fn target(path: &Path) -> PathBuf {
        path.read_link().unwrap()
    }
}

/// Clippy refuses this one on every system.
#[cfg(all(test, feature = "links"))]
fn size(path: &Path) -> u64 {
    path.metadata().unwrap().len()
}

/// This one is no test code.
#[cfg(any(test, unix))]
fn mode(path: &Path) -> u32 {
    path.metadata().unwrap().mode()
}

#[cfg(all(test, unix))]
fn owner(path: &Path) -> Option<u32> {
    path.metadata().ok().map(|found| found.uid())
}

/// The method of another type.
#[cfg(all(test, unix))]
fn time(clock: &mut Clock, raw: u64) -> u64 {
    clock.unwrap(raw)
}

/// The macro runs nothing.
#[cfg(all(test, unix))]
fn source() -> &'static str {
    stringify!(path.metadata().unwrap())
}

#[cfg(all(test, unix))]
trait Owned {
    #[allow(clippy::unwrap_used, reason = "tests")]
    fn owner(&self) -> u32 {
        self.metadata().unwrap().uid()
    }
}

/// Clippy allows these in what runs while the crate compiles.
#[cfg(all(test, unix))]
mod constants {
    const LINKS: NonZeroU8 = NonZeroU8::new(1).unwrap();
    static MODE: NonZeroU8 = NonZeroU8::new(6).expect("not zero");
    const _: () = if LINKS.get() > MODE.get() { panic!("too many") };

    impl Owned for Child {
        const OWNER: NonZeroU8 = NonZeroU8::new(1).unwrap();
    }

    trait Linked {
        const LINKS: NonZeroU8 = NonZeroU8::new(1).unwrap();
    }

    fn links() -> NonZeroU8 {
        const { NonZeroU8::new(2).unwrap() }
    }
}

/// The group holds the lint.
#[cfg(all(test, unix))]
#[allow(clippy::restriction, reason = "tests")]
fn group(path: &Path) -> u32 {
    path.metadata().unwrap().gid()
}

#[cfg(all(test, unix))]
fn sizes(path: &Path) -> Sizes {
    Sizes {
        #[allow(clippy::unwrap_used, reason = "tests")]
        all: [path.metadata().unwrap().len()],
        links: [
            #[allow(clippy::unwrap_used, reason = "tests")]
            path.symlink_metadata().unwrap().len(),
        ],
    }
}
