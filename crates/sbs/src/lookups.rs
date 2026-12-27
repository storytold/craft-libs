//! Records the external file contents a package reader observes, including missing sidecars.
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io};

#[derive(Clone, Default, Debug)]
/// Source names and content digests observed while loading a package.
pub struct ResourceLookups {
    sources: BTreeMap<String, Option<[u8; 32]>>,
}

impl ResourceLookups {
    /// Read a dependency and record its presence and content.
    pub fn read(&mut self, name: &str, mut load: impl FnMut(&str) -> io::Result<Option<Vec<u8>>>) -> io::Result<Option<Vec<u8>>> {
        let bytes = located(load(name))?;
        let digest = bytes.as_ref().map(|b| Sha256::digest(b).into());
        self.sources.insert(name.to_owned(), digest);
        Ok(bytes)
    }
    /// Recheck the exact lookups that contributed to the cached package.
    pub fn is_current(&self, mut load: impl FnMut(&str) -> io::Result<Option<Vec<u8>>>) -> io::Result<bool> {
        for (name, previous) in &self.sources {
            let digest = located(load(name))?.map(|b| <[u8; 32]>::from(Sha256::digest(&b)));
            if &digest != previous {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn located(result: io::Result<Option<Vec<u8>>>) -> io::Result<Option<Vec<u8>>> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appearing_or_changed_sidecars_invalidate_a_package() {
        let mut deps = ResourceLookups::default();
        for (name, bytes) in [("tile", Some(vec![1])), ("profile", None)] {
            deps.read(name, |_| Ok(bytes.clone())).unwrap();
        }
        deps.read("absent", |_| Err(io::ErrorKind::NotFound.into())).unwrap();
        assert!(deps.is_current(|name| Ok((name == "tile").then(|| vec![1]))).unwrap());
        assert!(!deps.is_current(|_| Ok(Some(vec![1]))).unwrap());
        assert!(!deps.is_current(|name| Ok((name == "tile").then(|| vec![2]))).unwrap());
    }
}
