//! The built-in sources this build trusts: a commit of the index repository and the sha256 of its
//! `sources.json`.

use crate::source::encode_path;

/// `sources.json` pinned by commit and sha256. The indexes it lists are checked against the
/// sha256s in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexPin {
    /// The GitHub repository holding the indexes (`owner/name`).
    pub repo: &'static str,
    /// The repository's commit.
    pub commit: &'static str,
    /// The sha256 of `sources.json` at that commit, lowercase hex.
    pub sha256: &'static str,
}

impl IndexPin {
    /// Where `sources.json` is downloaded from: jsDelivr, then raw GitHub.
    pub fn urls(&self) -> Vec<String> {
        self.file_urls("sources.json")
    }

    /// Where a file of the repository at the pinned commit is downloaded from (an index's
    /// `path` or `gz_path`): jsDelivr, then raw GitHub.
    pub fn file_urls(&self, path: &str) -> Vec<String> {
        file_urls(self.repo, self.commit, path)
    }
}

/// [`IndexPin::file_urls`] for a repository and commit that aren't compiled in (a signed record's).
pub(crate) fn file_urls(repo: &str, commit: &str, path: &str) -> Vec<String> {
    let path = encode_path(path);
    vec![format!("https://cdn.jsdelivr.net/gh/{repo}@{commit}/{path}"), format!("https://raw.githubusercontent.com/{repo}/{commit}/{path}")]
}

/// The built-in sources of this build: storytold/craft-font-index at `96acbe2` (Google Fonts at
/// google/fonts `45e3d52`, Noto, and Craft Fonts, format 1.3), the copy `Index::bundled` compiles in.
pub const PINNED_INDEX: IndexPin = IndexPin {
    repo: "storytold/craft-font-index",
    commit: "96acbe21fe22804645b33ffeeb7e86f97a2d905a",
    sha256: "f7639737a11e7ee509a1f2d16b2b2c8bac3b0d886060de1efb26299583426143",
};
