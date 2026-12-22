//! The run boundaries and revision ids a paragraph had in the DOCX file it was read from, kept as
//! hints so that an unedited paragraph is saved with the same runs (craft-libs#3306).
use std::hash::{DefaultHasher, Hash, Hasher};

use serde::{Deserialize, Serialize};

/// Original run boundaries, guarded by a text fingerprint. No copy of deleted text is
/// retained. Changing the text invalidates the hints; changing its formatting
/// does not. [`super::Paragraph`]'s editing methods drop the hints when they change the text; the
/// fingerprint guards hints that reach a paragraph another way (a native document, text assigned
/// directly). It is a compatibility hint, not a security checksum.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRuns {
    text_hash: u64,
    offsets: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    formatting_revisions: Vec<(usize, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    editing_revisions: Vec<(usize, String)>,
}

impl SourceRuns {
    /// Hints for `text`: the offsets where its source runs meet, and each run's `w:rsidRPr`
    /// (`formatting`) and `w:rsidR` (`editing`) as (run start, id). Offsets off a character
    /// boundary and ids that are not eight hex digits are dropped; `None` when nothing is left.
    pub fn new_with_revisions(
        text: &str,
        mut offsets: Vec<usize>,
        mut formatting: Vec<(usize, String)>,
        mut editing: Vec<(usize, String)>,
    ) -> Option<Self> {
        offsets.retain(|&i| i > 0 && i < text.len() && text.is_char_boundary(i));
        offsets.sort_unstable();
        offsets.dedup();
        for revisions in [&mut formatting, &mut editing] {
            revisions.retain(|(i, id)| *i < text.len() && (*i == 0 || offsets.binary_search(i).is_ok()) && valid_id(id));
            revisions.sort_unstable_by_key(|r| r.0);
            revisions.dedup_by_key(|r| r.0);
        }
        (!offsets.is_empty() || !formatting.is_empty() || !editing.is_empty()).then(|| Self {
            text_hash: fingerprint(text),
            offsets,
            formatting_revisions: formatting,
            editing_revisions: editing,
        })
    }

    /// Empty for edited text or malformed hints from a native JSON document.
    pub fn offsets_for(&self, text: &str) -> &[usize] {
        if self.valid_for(text) { &self.offsets } else { &[] }
    }

    /// Validated source-run starts and their formatting revision IDs.
    pub fn formatting_revisions_for(&self, text: &str) -> &[(usize, String)] {
        self.revisions_for(text, &self.formatting_revisions)
    }

    /// Validated source-run starts and their editing revision IDs.
    pub fn editing_revisions_for(&self, text: &str) -> &[(usize, String)] {
        self.revisions_for(text, &self.editing_revisions)
    }

    /// Rough bytes a clone of the hints allocates: the offsets and each id, whatever its length
    /// (a native document's ids are checked when used, not when stored).
    pub(crate) fn heap_len(&self) -> usize {
        let ids = |revisions: &[(usize, String)]| revisions.iter().fold(std::mem::size_of_val(revisions), |n, (_, id)| n.saturating_add(id.len()));
        std::mem::size_of::<Self>()
            .saturating_add(std::mem::size_of_val(self.offsets.as_slice()))
            .saturating_add(ids(&self.formatting_revisions))
            .saturating_add(ids(&self.editing_revisions))
    }

    fn revisions_for<'a>(&self, text: &str, revisions: &'a [(usize, String)]) -> &'a [(usize, String)] {
        if self.valid_for(text)
            && revisions.iter().all(|(i, id)| *i < text.len() && (*i == 0 || self.offsets.binary_search(i).is_ok()) && valid_id(id))
            && revisions.windows(2).all(|w| w[0].0 < w[1].0)
        {
            revisions
        } else {
            &[]
        }
    }

    fn valid_for(&self, text: &str) -> bool {
        !(self.text_hash != fingerprint(text)
            || self.offsets.iter().any(|&i| i == 0 || i >= text.len() || !text.is_char_boundary(i))
            || self.offsets.windows(2).any(|w| w[0] >= w[1]))
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// If std's hasher ever changes, hints stored in a native document are dropped, never misapplied.
fn fingerprint(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hints come back from a native document as stored: ones that no longer fit the text (an
    /// offset inside a character, out of order, or past the end) must not reach a writer that
    /// slices the text at them.
    #[test]
    fn stored_hints_that_do_not_fit_the_text_are_ignored() {
        let text = "aé b";
        let good = SourceRuns::new_with_revisions(text, vec![1, 3], vec![(1, "00AAAAAA".into())], Vec::new()).unwrap();
        assert_eq!(good.offsets_for(text), [1, 3]);
        assert_eq!(good.formatting_revisions_for(text).len(), 1);
        for offsets in [vec![2], vec![3, 1], vec![1, 1], vec![0], vec![text.len()]] {
            let mut stored = serde_json::to_value(&good).unwrap();
            stored["offsets"] = serde_json::json!(offsets);
            let hints: SourceRuns = serde_json::from_value(stored).unwrap();
            assert!(hints.offsets_for(text).is_empty(), "{offsets:?}");
            assert!(hints.formatting_revisions_for(text).is_empty(), "{offsets:?}");
        }
        let mut stored = serde_json::to_value(&good).unwrap();
        stored["formattingRevisions"] = serde_json::json!([[2, "00AAAAAA"]]);
        let hints: SourceRuns = serde_json::from_value(stored).unwrap();
        assert!(hints.formatting_revisions_for(text).is_empty(), "an id must sit at a run start");
    }
}
