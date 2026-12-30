//! Names no longer than a file system holds.

use crate::sanitize;

/// Most bytes (Linux) or UTF-16 code units (Windows, macOS) of a file or folder name.
const MAX_NAME: usize = 255;

/// How long a name may be, and how its length counts.
#[derive(Clone, Copy)]
pub(crate) struct NameLimit {
    utf16: bool,
}

impl NameLimit {
    /// The limit for a name beside or in place of `original`: bytes, which hold everywhere, unless
    /// `original` has too many of them itself and so is on a file system that counts code units.
    pub(crate) fn beside(original: &str) -> Self {
        Self { utf16: original.len() > MAX_NAME }
    }

    fn char_len(self, c: char) -> usize {
        if self.utf16 { c.len_utf16() } else { c.len_utf8() }
    }

    fn len(self, s: &str) -> usize {
        if self.utf16 { s.encode_utf16().count() } else { s.len() }
    }

    /// `s` without what is past `max`.
    pub(crate) fn cut(self, s: &str, max: usize) -> &str {
        let mut len = 0;
        let end = s.char_indices().find(|(_, c)| {
            len += self.char_len(*c);
            len > max
        });
        end.map_or(s, |(at, _)| &s[..at])
    }

    /// The safe name (see [`sanitize`]) `build` makes, short enough to take `extension` (which may be empty) and its dot.
    /// `build` is given the most length each value taken from the file may have, and the largest
    /// that fits is used: the longest values lose their end, while typed text and numbers stay.
    /// Only when those are too long alone is the whole name cut.
    pub(crate) fn fit(self, extension: &str, build: impl Fn(usize) -> String) -> String {
        let taken = if extension.is_empty() { 0 } else { self.len(extension) + 1 };
        let room = MAX_NAME.saturating_sub(taken).max(1);
        let built = build(usize::MAX);
        let whole = sanitize(&built);
        if self.len(&whole) <= room {
            return whole;
        }
        // Not `room`: spaces and dots at the start of a value don't count, as `sanitize` drops them.
        let (mut fits, mut too_long) = (None, self.len(&built) + 1);
        let mut least = 0;
        while least < too_long {
            let most = least + (too_long - least) / 2;
            let name = sanitize(&build(most));
            if self.len(&name) <= room {
                fits = Some(name);
                least = most + 1;
            } else {
                too_long = most;
            }
        }
        // A cut that leaves a device name gains a `-`, which may no longer fit.
        let cuts = || (1..=room).rev().map(|n| sanitize(self.cut(&whole, n))).find(|name| self.len(name) <= room);
        fits.or_else(cuts).unwrap_or_default()
    }
}
