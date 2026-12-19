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

/// The built-in sources of this build: storytold/craft-font-index at `995ef20` (Google Fonts at
/// google/fonts `45e3d52`, and Noto), the copy `Index::bundled` compiles in.
pub const PINNED_INDEX: IndexPin = IndexPin {
    repo: "storytold/craft-font-index",
    commit: "995ef2000a0159d70da245e22cfa0797a0756ae8",
    sha256: "743cfb4c57176befe8190108efcba43f315de33e747b15ec8694c0625a14c24f",
};
