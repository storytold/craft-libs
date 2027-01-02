//! Pictures that only link to a file outside the document (`r:link`, or an external target).
//!
//! The model names a picture by its `Document::media` key and has no place for a link. The key of
//! a linked picture is therefore its target after [`PREFIX`], with no entry in `Document::media`:
//! nothing is fetched, a missing picture is drawn, and saving writes the link back. A key made
//! from a part's name never has a `:`, and a key the document does have media for is that media's,
//! whatever its name.

const PREFIX: &str = "linked:";

/// Longest target kept; a longer one is not a usable address.
const MAX_TARGET: usize = 8192;

/// Most bytes the keys of a file's linked pictures can take together: any number of pictures can
/// link to one target, each with its own copy.
pub(crate) const MAX_KEYS: usize = 64 << 20;

/// The media key of a picture linked to `target`. `None` when it is empty or too long, or when
/// `charge` refuses the key's size ([`MAX_KEYS`]).
pub(crate) fn key(target: &str, charge: impl FnOnce(usize) -> bool) -> Option<String> {
    let fits = !target.trim().is_empty() && target.len() <= MAX_TARGET && charge(PREFIX.len() + target.len());
    fits.then(|| format!("{PREFIX}{target}"))
}

/// Where a linked picture's file is. `None` for any other media key.
pub(crate) fn target(media: &str) -> Option<&str> {
    media.strip_prefix(PREFIX)
}

/// The name of the file at `target`, for the picture's own name.
pub(crate) fn file_name(target: &str) -> String {
    let name: String = target.rsplit(['/', '\\']).next().unwrap_or_default().chars().take(80).collect();
    if name.is_empty() { "image".into() } else { name }
}
