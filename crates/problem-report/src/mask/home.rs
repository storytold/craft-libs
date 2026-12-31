//! The home folder, in each way in which a message can write it.

use std::ops::Range;

use super::path::{PATH_ENDS, new_path_after_space};
use super::scan::{char_at, decoded, fold, next, part, rest};
use crate::text::{Edit, ReportText};

/// What can stand before the home folder in another path to it.
const PREFIXES: &[&str] = &["/System/Volumes/Data", "/run/host", "/private", "/var", "\\\\?\\", "\\\\\\\\?\\\\"];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    /// One or more separators.
    Separator,
    Char(char),
}

/// A home folder to look for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Home {
    pieces: Vec<Piece>,
    windows: bool,
}

impl Home {
    /// The folder `path`, or nothing when it has no name in it, such as the root of a disk.
    pub(super) fn new(path: &str) -> Option<Self> {
        let windows = path.contains('\\') || path.chars().nth(1) == Some(':');
        let separates = |c: char| c == '/' || (windows && c == '\\');
        let path = path.trim_end_matches(separates);
        let named = path.split(separates).filter(|p| !p.is_empty() && !p.ends_with(':')).count();
        if named < 1 || !path.contains(separates) {
            return None;
        }
        let mut pieces = Vec::with_capacity(path.len());
        for c in path.chars() {
            if !separates(c) {
                pieces.push(Piece::Char(fold(c)));
            } else if pieces.last() != Some(&Piece::Separator) {
                pieces.push(Piece::Separator);
            }
        }
        Some(Self { pieces, windows })
    }

    /// The folder's own name, which is the account's name on most systems.
    pub(super) fn own_name(path: &str) -> &str {
        path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default()
    }

    /// Where the home folder ends in `text` when it starts at `at`.
    fn ends_at(&self, text: &str, mut at: usize, leading: &mut Range<usize>) -> Option<usize> {
        // The slashes of `file://` stay.
        if rest(text, at).starts_with("//") {
            return None;
        }
        for (i, piece) in self.pieces.iter().enumerate() {
            match piece {
                Piece::Separator => {
                    let end = if i == 0 { leading_end(text, at, self.windows, leading) } else { separators_end(text, at, self.windows) };
                    if end == at {
                        return None;
                    }
                    at = end;
                }
                Piece::Char(want) => {
                    let (c, end) = decoded(text, at, true)?;
                    if fold(c) != *want {
                        return None;
                    }
                    at = end;
                }
            }
        }
        whole_folder(text, at).then_some(at)
    }
}

/// Reuses the separator run when a home search starts inside it.
fn leading_end(text: &str, at: usize, windows: bool, leading: &mut Range<usize>) -> usize {
    if leading.contains(&at) && separator(text, at, windows).is_some() {
        return leading.end;
    }
    let end = separators_end(text, at, windows);
    if end > at {
        *leading = at..end;
    }
    end
}

/// Where the separators at `at` end, plain, doubled or with percent signs.
fn separators_end(text: &str, mut at: usize, windows: bool) -> usize {
    while let Some(end) = separator(text, at, windows) {
        at = end;
    }
    at
}

fn separator(text: &str, at: usize, windows: bool) -> Option<usize> {
    let (c, end) = decoded(text, at, true)?;
    (c == '/' || (c == '\\' && (windows || char_at(text, end) == Some('/')))).then_some(end)
}

/// Whether a folder name ends at `at`: `/Users/ann` is not the start of `/Users/annabel` or of `/Users/ann smith/x`.
fn whole_folder(text: &str, at: usize) -> bool {
    let Some((c, end)) = decoded(text, at, true) else { return true };
    match c {
        '.' => !decoded(text, end, true).is_some_and(|(c, _)| c.is_alphanumeric()),
        '_' | '-' | '~' | '$' | '@' | '+' | '#' => false,
        '\u{300}'..='\u{36f}' => false,
        ' ' => !goes_on_after_space(text, at),
        c => !c.is_alphanumeric(),
    }
}

/// Whether the folder name at `at` has more words, as in `/Users/ann smith/x`: a separator follows on the line, and nothing
/// before it ends the path.
fn goes_on_after_space(text: &str, at: usize) -> bool {
    let mut space = false;
    for (i, c) in rest(text, at).char_indices() {
        if matches!(c, '/' | '\\') {
            return !space;
        }
        if matches!(c, '\n' | '"' | '\'' | '`' | ')' | ']' | ',') || PATH_ENDS.iter().any(|end| rest(text, at + i).starts_with(end)) {
            break;
        }
        space = c == ' ';
        if space && new_path_after_space(rest(text, at + i + 1)) {
            break;
        }
    }
    false
}

/// Every home folder in the text becomes `~`.
pub(super) fn homes(homes: &[Home], text: &ReportText) -> Vec<Edit> {
    let t = text.as_str();
    let mut edits: Vec<Edit> = Vec::new();
    let mut at = 0;
    let mut unix = 0..0;
    let mut windows = 0..0;
    while at < t.len() && !homes.is_empty() {
        let Some(end) = homes.iter().filter_map(|home| home.ends_at(t, at, if home.windows { &mut windows } else { &mut unix })).max() else {
            at = next(t, at);
            continue;
        };
        let done = edits.last().map_or(0, |e| e.range.end);
        let head = part(t, done, at);
        let prefix = PREFIXES.iter().find(|p| head.ends_with(**p)).map_or(0, |p| p.len());
        // `file:///C:/Users/ann` has a slash before the drive.
        let slash = usize::from(head.ends_with("///") && char_at(t, at) != Some('/'));
        edits.push(Edit::new(at - prefix.max(slash)..end, "~"));
        at = end;
    }
    edits
}
