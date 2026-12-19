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
        let (repo, commit, path) = (self.repo, self.commit, encode_path(path));
        vec![format!("https://cdn.jsdelivr.net/gh/{repo}@{commit}/{path}"), format!("https://raw.githubusercontent.com/{repo}/{commit}/{path}")]
    }
}

/// The built-in sources of this build: storytold/craft-font-index at `ce7835e` (Google Fonts at
/// google/fonts `45e3d52`, Noto, and Craft Fonts, format 1.3), the copy `Index::bundled` compiles in.
pub const PINNED_INDEX: IndexPin = IndexPin {
    repo: "storytold/craft-font-index",
    commit: "ce7835e2d20a3f8ef7776820df1d405691271643",
    sha256: "495fbe6b18461c4782ae0922fb2385703923c21cbba64157334e7f05ca7c78e9",
};
