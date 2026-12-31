//! The search of the Glyphs panel: what a typed text asks for, the glyph names it is compared with, and the job that
//! reads the names of a face.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};

use craft_host::Host;

use super::{GlyphCell, GlyphFont, GlyphSource};
use crate::panel::jobs;

/// The most names kept for a face, as many as a font file can number its glyphs.
const MOST_NAMES: usize = 1 << 16;
/// The most bytes kept of one name.
const LONGEST_NAME: usize = 255;
/// The number of Unicode code points, used to cap character entries before deduplication.
const MOST_CHARS: usize = 0x11_0000;
/// The names of how many faces are kept.
const FACES_HELD: usize = 4;
/// Follows each name in [`GlyphNames::text`]. No name and no search text holds it.
const NAME_END: char = '\n';

/// `text` in lowercase, each character by itself: `str::to_lowercase` writes a sigma by its place in the word, so a part
/// of a name would not match the name.
fn lowercase(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().flat_map(char::to_lowercase)
}

/// The glyph ids and names of a face, which the panel's [search](super::GlyphsPanel::search) looks in. It keeps 65,536
/// names, and 255 bytes of each.
#[derive(Clone, Debug, Default)]
pub struct GlyphNames {
    /// The characters with their glyph ids, in code point order once [`sorted`](Self::sorted).
    chars: Vec<(char, u32)>,
    /// The names in lowercase, each with [`NAME_END`] after it.
    text: String,
    /// The glyph id of each name and where the name starts in `text`.
    names: Vec<(u32, usize)>,
}

impl GlyphNames {
    /// No glyphs yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The face draws the character `c` with the glyph `gid`. The first glyph given for a character counts.
    /// Only the first 1,114,112 entries are kept, including duplicates.
    pub fn add_char(&mut self, c: char, gid: u32) {
        if self.chars.len() < MOST_CHARS {
            self.chars.push((c, gid));
        }
    }

    /// The glyph `gid` is called `name`. A glyph may have several names. Newline characters (LF) are left out.
    /// An empty name is left out, and so is one past the 65,536th.
    pub fn add_name(&mut self, gid: u32, name: &str) {
        if self.names.len() >= MOST_NAMES {
            return;
        }
        let start = self.text.len();
        for c in lowercase(name).filter(|c| *c != NAME_END) {
            if self.text.len() - start + c.len_utf8() > LONGEST_NAME {
                break;
            }
            self.text.push(c);
        }
        if self.text.len() > start {
            self.text.push(NAME_END);
            self.names.push((gid, start));
        }
    }

    /// With the characters in order, as [`GidLookup`] needs them.
    fn sorted(mut self) -> Self {
        self.chars.sort_by_key(|(c, _)| *c);
        self.chars.dedup_by_key(|(c, _)| *c);
        self
    }

    /// The glyphs whose names have `text`, which is in lowercase, with how well the best name of each matches.
    fn named(&self, text: &str) -> HashMap<u32, Rank> {
        let mut found = HashMap::new();
        if text.is_empty() || text.contains(NAME_END) {
            return found;
        }
        let mut at = 0;
        for (from, _) in self.text.match_indices(text) {
            while self.names.get(at + 1).is_some_and(|(_, start)| *start <= from) {
                at += 1;
            }
            let Some(&(gid, start)) = self.names.get(at) else { break };
            let ends = self.text[from + text.len()..].starts_with(NAME_END);
            let rank = match (from == start, ends) {
                (true, true) => Rank::Name,
                (true, false) => Rank::NameStart,
                (false, _) => Rank::NamePart,
            };
            found.entry(gid).and_modify(|held: &mut Rank| *held = rank.min(*held)).or_insert(rank);
        }
        found
    }
}

/// Reads the [`GlyphNames`] of a face. It runs on a background thread when the host provides one. If the reader
/// returns `None` or panics, the panel reports that the names could not be read. It asks again when the search
/// changes, when the source revision changes, or when the face is searched after four other faces.
pub type ReadGlyphNames = Box<dyn FnOnce() -> Option<GlyphNames> + Send>;

/// The glyph ids of characters asked for mostly in code point order, as a list of cells holds them.
struct GidLookup<'a> {
    chars: &'a [(char, u32)],
    next: usize,
}

impl GidLookup<'_> {
    fn gid(&mut self, c: char) -> Option<u32> {
        if self.chars.get(self.next).is_none_or(|(at, _)| *at != c) {
            self.next = self.chars.binary_search_by_key(&c, |(at, _)| *at).ok()?;
        }
        let gid = self.chars.get(self.next)?.1;
        self.next += 1;
        Some(gid)
    }
}

/// How a glyph matches, the best first: the results are listed in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// The typed character itself.
    Character,
    /// The typed code point.
    Code,
    /// The typed glyph id.
    Id,
    /// The whole name.
    Name,
    /// The start of a name.
    NameStart,
    /// Another part of a name.
    NamePart,
}

/// What a typed text asks for. One text can ask for several things: `1234` is a code point, a glyph id and a part of a
/// name.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Query {
    /// The text in lowercase, for the names.
    text: String,
    character: Option<char>,
    code: Option<char>,
    gid: Option<u32>,
}

impl Query {
    /// The query of `typed`, `None` for one that is empty or only spaces.
    pub(super) fn new(typed: &str) -> Option<Self> {
        // Other white space stays: a no-break space can be the character looked for.
        let typed = typed.trim_matches([' ', '\t']);
        let mut chars = typed.chars();
        let first = chars.next()?;
        let text: String = lowercase(typed).collect();
        Some(Query { character: chars.next().is_none().then_some(first), code: code_point(&text), gid: glyph_id(&text), text })
    }

    /// How well `cell`, drawn with the glyph `gid`, matches; `None` where it does not.
    fn rank(&self, cell: GlyphCell, gid: Option<u32>, named: &HashMap<u32, Rank>) -> Option<Rank> {
        if let GlyphCell::Char(c) = cell {
            if self.character == Some(c) {
                return Some(Rank::Character);
            }
            if self.code == Some(c) {
                return Some(Rank::Code);
            }
        }
        let gid = gid?;
        if self.gid == Some(gid) { Some(Rank::Id) } else { named.get(&gid).copied() }
    }
}

/// The digits of `text` without any sign, which `parse` would take.
fn digits(text: &str, radix: u32) -> Option<u32> {
    if text.chars().all(|c| c.is_digit(radix)) { u32::from_str_radix(text, radix).ok() } else { None }
}

/// The code point `text` (in lowercase) writes: `u+41`, `0x41`, or four to six hex digits alone.
fn code_point(text: &str) -> Option<char> {
    let hex = match text.strip_prefix("u+").or_else(|| text.strip_prefix("0x")) {
        Some(hex) => hex,
        None if (4..=6).contains(&text.len()) => text,
        None => return None,
    };
    digits(hex, 16).and_then(char::from_u32)
}

/// The glyph id `text` (in lowercase) writes: `gid 36`, `gid: 36`, `glyph 36`, or a number alone without a leading zero,
/// which only a code point has.
fn glyph_id(text: &str) -> Option<u32> {
    if let Some(id) = text.strip_prefix("gid").or_else(|| text.strip_prefix("glyph")) {
        return digits(id.trim_start_matches([' ', ':']), 10);
    }
    if text.len() > 1 && text.starts_with('0') { None } else { digits(text, 10) }
}

/// What is known of a face's names.
#[derive(Clone, Debug, Default)]
pub(super) enum Names {
    /// The source has none.
    #[default]
    None,
    /// A job reads them.
    Reading,
    /// They could not be read: the job ended without them.
    Unread,
    /// They are read.
    Read(Arc<GlyphNames>),
}

impl Names {
    fn read(&self) -> Option<&Arc<GlyphNames>> {
        match self {
            Names::Read(names) => Some(names),
            _ => None,
        }
    }
}

/// A job that reads names. `job` is alive while the job waits or runs.
#[derive(Clone, Debug)]
struct Reading {
    result: Arc<OnceLock<Arc<GlyphNames>>>,
    job: Weak<()>,
}

impl Reading {
    /// Hands `read` to the host's jobs.
    fn start(host: Option<&Arc<Host>>, read: ReadGlyphNames) -> Self {
        let result = Arc::new(OnceLock::new());
        let alive = Arc::new(());
        let reading = Reading { result: Arc::clone(&result), job: Arc::downgrade(&alive) };
        jobs::spawn(
            host,
            "glyph-names",
            Box::new(move || {
                let _alive = alive;
                if let Ok(Some(names)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)) {
                    let _ = result.set(Arc::new(names.sorted()));
                }
            }),
        );
        reading
    }

    fn names(&self) -> Names {
        // The job is looked at first: one that ends after this look has left its result.
        let ended = self.job.strong_count() == 0;
        match self.result.get() {
            Some(names) => Names::Read(Arc::clone(names)),
            None if ended => Names::Unread,
            None => Names::Reading,
        }
    }
}

/// The names of the faces searched last, the latest at the end.
#[derive(Clone, Default)]
pub(super) struct HeldNames(Vec<Held>);

/// A face at a source revision with its names, `None` where the source has none.
#[derive(Clone)]
struct Held {
    font: GlyphFont,
    revision: u64,
    reading: Option<Reading>,
}

impl Held {
    fn names(&self) -> Names {
        self.reading.as_ref().map_or(Names::None, Reading::names)
    }
}

impl HeldNames {
    /// What is known of the names of `face` at `revision`, for a measuring run: it starts no job, as what it writes is
    /// dropped and the run that shows the panel would start another.
    pub(super) fn known(&self, face: (&str, &str), revision: u64) -> Names {
        self.0.iter().find(|held| held.font.face() == face && held.revision == revision).map_or(Names::Reading, Held::names)
    }

    /// The names of `face` at `revision`. The first call for a face starts the job that reads them, unless the job of
    /// another face still runs: one runs at a time, so going through a font list does not start one for each font. With
    /// `retry`, names that could not be read are asked for again.
    pub(super) fn of(&mut self, source: &dyn GlyphSource, host: Option<&Arc<Host>>, face: (&str, &str), revision: u64, retry: bool) -> Names {
        if let Some(at) = self.0.iter().position(|held| held.font.face() == face && held.revision == revision) {
            let held = self.0.remove(at);
            let names = held.names();
            if !(retry && matches!(names, Names::Unread)) {
                self.0.push(held);
                return names;
            }
        }
        if self.0.iter().any(|held| matches!(held.names(), Names::Reading)) {
            return Names::Reading;
        }
        // The names of an older revision of the face are of no more use.
        self.0.retain(|held| held.font.face() != face);
        if self.0.len() >= FACES_HELD {
            self.0.remove(0);
        }
        let reading = source.names(face.0, face.1).map(|read| Reading::start(host, read));
        let held = Held { font: GlyphFont::new(face.0, face.1), revision, reading };
        let names = held.names();
        self.0.push(held);
        names
    }
}

/// The last search and its result, kept until the text, the list or the names change.
#[derive(Clone, Default)]
pub(super) struct Found {
    query: Query,
    names: Option<Arc<GlyphNames>>,
    /// The glyphs whose names match.
    named: Arc<HashMap<u32, Rank>>,
    cells: Option<FoundCells>,
}

/// The list searched and what was found in it.
type FoundCells = (Arc<Vec<GlyphCell>>, Arc<Vec<GlyphCell>>);

impl Found {
    fn follow(&mut self, query: &Query, names: &Names) {
        let names = names.read();
        let same_names = self.names.as_ref().map(Arc::as_ptr) == names.map(Arc::as_ptr);
        if self.query == *query && same_names {
            return;
        }
        let named = names.map(|names| names.named(&query.text)).unwrap_or_default();
        *self = Found { query: query.clone(), names: names.cloned(), named: Arc::new(named), cells: None };
    }

    /// The items whose cells match, the best match first and equal ones in the order of `items`. `in_face` is false for
    /// an item in another font than the names are of: it matches by its character only.
    fn search<T: Clone>(&self, items: &[T], cell_of: impl Fn(&T) -> (GlyphCell, bool)) -> Vec<T> {
        let by_gid = self.query.gid.is_some() || !self.named.is_empty();
        let mut lookup = GidLookup { chars: self.names.as_ref().map_or(&[], |names| &names.chars), next: 0 };
        let mut found: Vec<(Rank, &T)> = Vec::new();
        for item in items {
            let (cell, in_face) = cell_of(item);
            let gid = match cell {
                _ if !(by_gid && in_face) => None,
                GlyphCell::Char(c) => lookup.gid(c),
                GlyphCell::Glyph(id) => Some(id),
            };
            found.extend(self.query.rank(cell, gid, &self.named).map(|rank| (rank, item)));
        }
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, item)| item.clone()).collect()
    }

    /// The `cells` of the face that `query` asks for.
    pub(super) fn cells(&mut self, query: &Query, names: &Names, cells: &Arc<Vec<GlyphCell>>) -> Arc<Vec<GlyphCell>> {
        self.follow(query, names);
        if let Some((_, found)) = self.cells.as_ref().filter(|(of, _)| Arc::ptr_eq(of, cells)) {
            return Arc::clone(found);
        }
        let found = Arc::new(self.search(cells, |cell| (*cell, true)));
        self.cells = Some((Arc::clone(cells), Arc::clone(&found)));
        found
    }

    /// The recent glyphs that `query` asks for. The names are those of `face`.
    pub(super) fn recent(
        &mut self,
        query: &Query,
        names: &Names,
        recent: &[(GlyphCell, GlyphFont)],
        face: (&str, &str),
    ) -> Vec<(GlyphCell, GlyphFont)> {
        self.follow(query, names);
        self.search(recent, |(cell, font)| (*cell, font.face() == face))
    }
}
