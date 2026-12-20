//! Page ranges with named groups of pages (a document's sections), a choice of absolute marker,
//! names matched without case, pages listed once in the order named, and the formatter that writes
//! a set of pages back as a range. [`select_pages`](super::select_pages) keeps its own rules; this
//! is a separate entry point, and its [`RangeRules::default`] reads a range with the same marker,
//! case and output as `select_pages`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;

use super::{MAX_SELECTED, subset_order};
use crate::Subset;

/// How a range names the page at a position, whatever its label.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AbsoluteMarker {
    /// `(n)`, as [`select_pages`](super::select_pages) reads it.
    #[default]
    Parentheses,
    /// `+n`.
    Plus,
}

/// How a [`PageResolver`] reads a range and lists its pages. Build one with
/// `..RangeRules::default()` so later fields keep their defaults. The default reads `(n)` as a
/// position, matches names exactly, lists pages in print order with repeats and lists a backwards
/// range in reverse, as [`select_pages`](super::select_pages) does. One difference holds under every
/// rule set: the absolute marker comes before labels, so where page 2 is labelled `(1)`, `(1)` names
/// page 1 here and page 2 in `select_pages`. That keeps the marker [`PageResolver::format`] writes
/// for a page whose label names another page unambiguous.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeRules {
    /// How a page is named by its position.
    pub absolute: AbsoluteMarker,
    /// Between a group's name and a page number inside it: `Body:3` with `:`. `,` and `;` separate
    /// the parts of a range, so with either one a group can only be named whole.
    pub group_separator: char,
    /// Labels, group names and group page numbers match without case: both sides in lower case,
    /// with a final sigma read as sigma (`ΟΔΟΣ` lowers to `οδος` and matches `οδοσ`).
    pub ignore_case: bool,
    /// A label several pages share names, as a range's end, its first page at or after the range's
    /// start (`Index:1-2` ends on the index's page 2, not the body's). Otherwise, and for any other
    /// reference, a shared label names its first page in the document.
    pub end_after_start: bool,
    /// Each page once, in the order first named. Otherwise every page named, repeats included, in
    /// print order.
    pub each_page_once: bool,
    /// A range whose start comes after its end is [`RangeError::Backwards`]. Otherwise its pages
    /// are listed in reverse.
    pub refuse_backwards: bool,
}

impl Default for RangeRules {
    fn default() -> Self {
        RangeRules {
            absolute: AbsoluteMarker::Parentheses,
            group_separator: ':',
            ignore_case: false,
            end_after_start: false,
            each_page_once: false,
            refuse_backwards: false,
        }
    }
}

/// A named run of consecutive pages, such as a document section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageGroup {
    /// The name a range uses for the group; trailing group separators are not part of it. A group
    /// without a name can't be named, but still breaks runs in [`PageResolver::format`].
    pub name: String,
    /// The group's first page (0-based).
    pub first: usize,
    /// The number shown on each of its pages, in order: the group spans `numbers.len()` pages.
    pub numbers: Vec<String>,
}

/// What a range may call pages by, besides their positions.
#[derive(Clone, Copy, Debug, Default)]
pub struct PageNames<'a> {
    /// Each page's label, by position (pages past the end have none).
    pub labels: &'a [String],
    /// The named groups; when two share a name, the first in the slice wins.
    pub groups: &'a [PageGroup],
}

/// Why a range can't be read under [`RangeRules`]. Apps may translate each variant.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RangeError {
    /// No pages remain after applying the range and subset, or the document has none.
    NoPages,
    /// A reference (as typed, trimmed) names no page or group.
    NotAPage(String),
    /// The one-based page number and the number of pages in the document.
    OutOfRange(usize, usize),
    /// A page number (as typed, trimmed) that is 0 or too large to read.
    BadNumber(String),
    /// A range (as typed, trimmed) whose start comes after its end, with
    /// [`RangeRules::refuse_backwards`].
    Backwards(String),
    /// Expanding the range would exceed this number of page placements.
    TooManySelected(usize),
}

impl std::fmt::Display for RangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPages => f.write_str("there are no pages to print"),
            Self::NotAPage(t) => write!(f, "{t:?} is not a page number, label or group"),
            Self::OutOfRange(n, count) => write!(f, "page {n} is out of range (1\u{2013}{count})"),
            Self::BadNumber(t) => write!(f, "{t:?} is not a page number"),
            Self::Backwards(t) => write!(f, "the range {t:?} runs backwards"),
            Self::TooManySelected(limit) => write!(f, "the range selects more than {limit} pages"),
        }
    }
}

impl std::error::Error for RangeError {}

/// The pages a range names (0-based), as [`PageResolver::select`] lists them.
pub fn select_pages_with(
    count: usize,
    range: Option<&str>,
    names: PageNames<'_>,
    rules: &RangeRules,
    subset: Subset,
    reverse: bool,
) -> Result<Vec<usize>, RangeError> {
    PageResolver::new(count, names, rules.clone()).select(range, subset, reverse)
}

/// The range text naming `pages`, as [`PageResolver::format`] writes it.
pub fn format_range(count: usize, pages: &[usize], names: PageNames<'_>, rules: &RangeRules) -> String {
    PageResolver::new(count, names, rules.clone()).format(pages)
}

/// Names looked up through one map, by key (folded to lower case with
/// [`RangeRules::ignore_case`]).
struct Keyed<'a, V> {
    map: HashMap<Cow<'a, str>, V>,
    /// No text longer than this, in bytes, can match a key, so it is not hashed or folded: a
    /// dash-heavy part would otherwise fold and hash every split of itself.
    limit: usize,
}

impl<'a, V> Keyed<'a, V> {
    fn new() -> Self {
        Keyed { map: HashMap::new(), limit: 0 }
    }

    /// The key's entry; the first insert of a key keeps it.
    fn entry(&mut self, name: &'a str, fold: bool) -> std::collections::hash_map::Entry<'_, Cow<'a, str>, V> {
        let key = if fold { Cow::Owned(fold_case(name)) } else { Cow::Borrowed(name) };
        // Folding never makes text shorter in characters, and a character is at most 4 bytes, so
        // text that folds to the key has at most 4 bytes for each of the key's characters.
        let limit = if fold { key.chars().count().saturating_mul(4) } else { key.len() };
        self.limit = self.limit.max(limit);
        self.map.entry(key)
    }

    fn get(&self, text: &str, fold: bool) -> Option<&V> {
        if text.len() > self.limit || self.map.is_empty() {
            None
        } else if fold {
            self.map.get(fold_case(text).as_str())
        } else {
            self.map.get(text)
        }
    }
}

/// A group's pages, clipped to the document.
struct GroupPages<'a> {
    first: usize,
    last: usize,
    /// The offset in the group of the first page showing each number.
    numbers: Keyed<'a, usize>,
}

/// What one reference names: its first and last page, and where a range it starts ends when the
/// range's end is left open (`Body:3-` ends with the group; `None` is the document's end).
#[derive(Clone, Copy)]
struct Span {
    first: usize,
    last: usize,
    open_end: Option<usize>,
}

impl Span {
    fn page(p: usize) -> Self {
        Span { first: p, last: p, open_end: None }
    }
}

/// Why one reference names no page; the caller adds the text.
enum Miss {
    NotAPage,
    OutOfRange(usize),
    BadNumber,
}

/// Reads ranges and writes them back for one document's page names, under one set of rules. The
/// names are indexed once, so a dialog may keep one resolver for many calls.
///
/// One reference names, by precedence: the page at a position written with the absolute marker
/// (so the formatter's escape for a page whose label names another page always works); a page in a
/// group (`Body:3`); a page label; a whole group (`Body`, one trailing separator allowed); a decimal
/// position. A part with a `-` is first read whole as one reference (labels such as `A-3`); if that
/// fails it is split at each `-` from left to right and the first split whose non-empty sides both
/// resolve is used, else the error is the leftmost split's. A range starts at its start's first page
/// and ends at its end's last page; `A-` ends at the document's last page, or the group's when `A`
/// is a page in a group; `-B` starts at the first page.
pub struct PageResolver<'a> {
    count: usize,
    rules: RangeRules,
    /// Each page's label, as given.
    page_labels: &'a [String],
    /// Each label's pages, ascending.
    labels: Keyed<'a, Vec<usize>>,
    /// Each group name's index in `groups`.
    group_names: Keyed<'a, usize>,
    groups: Vec<GroupPages<'a>>,
    /// The group separator, unless it is one of the delimiters between parts.
    sep: Option<char>,
    /// The longest text that can be a page in a group, in bytes.
    group_page_limit: usize,
    /// The longest text that can be a page number in a group, in bytes.
    number_limit: usize,
    /// Pages where a run in [`Self::format`] breaks: each group's first page and the page after it.
    breaks: HashSet<usize>,
}

impl<'a> PageResolver<'a> {
    /// Index the names of a document with `count` pages. Labels and group pages past `count` are
    /// ignored, as are empty labels and groups that start past the end.
    pub fn new(count: usize, names: PageNames<'a>, rules: RangeRules) -> Self {
        let fold = rules.ignore_case;
        let mut labels: Keyed<'a, Vec<usize>> = Keyed::new();
        for (p, label) in names.labels.iter().take(count).enumerate().filter(|(_, l)| !l.is_empty()) {
            labels.entry(label, fold).or_default().push(p);
        }
        let sep = Some(rules.group_separator).filter(|c| !matches!(c, ',' | ';'));
        let (mut group_names, mut groups, mut breaks) = (Keyed::new(), Vec::new(), HashSet::new());
        let mut number_limit = 0;
        for g in names.groups {
            let pages = g.numbers.len().min(count.saturating_sub(g.first));
            if pages == 0 {
                continue;
            }
            let mut numbers = Keyed::new();
            for (offset, number) in g.numbers.iter().take(pages).enumerate().filter(|(_, n)| !n.is_empty()) {
                numbers.entry(number, fold).or_insert(offset);
            }
            number_limit = number_limit.max(numbers.limit);
            let last = g.first + pages - 1;
            breaks.extend([g.first, last + 1]);
            let name = g.name.trim_end_matches(rules.group_separator);
            if !name.is_empty() {
                group_names.entry(name, fold).or_insert(groups.len());
            }
            groups.push(GroupPages { first: g.first, last, numbers });
        }
        let group_page_limit = group_names.limit.saturating_add(sep.map_or(0, char::len_utf8)).saturating_add(number_limit);
        PageResolver { count, rules, page_labels: names.labels, labels, group_names, groups, sep, group_page_limit, number_limit, breaks }
    }

    /// The pages a range names (0-based). `range` is `None` or blank for every page; otherwise it
    /// lists references and `-` ranges between `,` or `;`. The order and repeats follow
    /// [`RangeRules::each_page_once`]; the subset then keeps the odd or even pages by page number
    /// and `reverse` reverses the list, as in [`select_pages`](super::select_pages). Repeats count
    /// against [`MAX_SELECTED`] (or the page count, when larger).
    pub fn select(&self, range: Option<&str>, subset: Subset, reverse: bool) -> Result<Vec<usize>, RangeError> {
        let mut listing = Listing::new(self.count, self.rules.each_page_once);
        match range.map(str::trim).filter(|r| !r.is_empty()) {
            None => listing.pages.extend(0..self.count),
            Some(_) if self.count == 0 => return Err(RangeError::NoPages),
            Some(r) => {
                for part in r.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
                    let (from, to) = self.part(part)?;
                    if from > to && self.rules.refuse_backwards {
                        return Err(RangeError::Backwards(part.to_string()));
                    }
                    listing.add(from, to)?;
                }
            }
        }
        let pages = subset_order(listing.pages, subset, reverse);
        if pages.is_empty() { Err(RangeError::NoPages) } else { Ok(pages) }
    }

    /// The pages one reference names, without ranges: one page, or a whole group's (0-based).
    pub fn reference(&self, text: &str) -> Result<RangeInclusive<usize>, RangeError> {
        if self.count == 0 {
            return Err(RangeError::NoPages);
        }
        let text = text.trim();
        self.span(text, None, !text.contains('-')).map(|s| s.first..=s.last).map_err(|m| self.error(m, text))
    }

    /// The range naming `pages` (0-based, any order, repeats allowed): sorted runs of consecutive
    /// pages, `first-last` or one page, joined by `, `. Pages are written by label, or by position
    /// where they have none; runs break where a group starts or ends; a run whose labels would name
    /// other pages (a label shared by two pages, say) is written with the absolute marker at one or
    /// both ends. [`Self::select`] reads the result back as the sorted, deduplicated pages, in
    /// either output order. Pages past the end are left out; no pages give an empty string, which
    /// reads back as every page.
    pub fn format(&self, pages: &[usize]) -> String {
        let mut pages: Vec<usize> = pages.iter().copied().filter(|&p| p < self.count).collect();
        pages.sort_unstable();
        pages.dedup();
        let mut out = String::new();
        let mut rest = pages.iter().copied().peekable();
        while let Some(first) = rest.next() {
            let mut last = first;
            while let Some(&next) = rest.peek()
                && next == last + 1
                && !self.breaks.contains(&next)
            {
                last = next;
                rest.next();
            }
            if !out.is_empty() {
                out.push_str(", ");
            }
            self.write_run(first, last, &mut out);
        }
        out
    }

    fn write_run(&self, first: usize, last: usize, out: &mut String) {
        let (name, marker) = (self.name(first), self.marker(first));
        let candidates = if first == last {
            vec![name, marker]
        } else {
            let (last_name, last_marker) = (self.name(last), self.marker(last));
            vec![format!("{name}-{last_name}"), format!("{marker}-{last_name}"), format!("{name}-{last_marker}"), format!("{marker}-{last_marker}")]
        };
        if let Some(text) = candidates.into_iter().find(|t| self.names_run(t, first, last)) {
            out.push_str(&text);
            return;
        }
        // A label equal to the marked run itself: list the pages one by one, which the marker's
        // precedence always reads right.
        for p in first..=last {
            if p > first {
                out.push_str(", ");
            }
            out.push_str(&self.marker(p));
        }
    }

    /// Whether `text`, as one part of a range, names exactly `first..=last`.
    fn names_run(&self, text: &str, first: usize, last: usize) -> bool {
        !text.contains([',', ';']) && self.part(text.trim()).is_ok_and(|r| r == (first, last))
    }

    /// The page's label, or its position when it has none.
    fn name(&self, p: usize) -> String {
        self.page_labels.get(p).filter(|l| !l.is_empty()).map_or_else(|| (p + 1).to_string(), String::clone)
    }

    fn marker(&self, p: usize) -> String {
        match self.rules.absolute {
            AbsoluteMarker::Parentheses => format!("({})", p + 1),
            AbsoluteMarker::Plus => format!("+{}", p + 1),
        }
    }

    /// The first and last page of one part: a reference, or two joined by `-`.
    fn part(&self, part: &str) -> Result<(usize, usize), RangeError> {
        let Some(first_dash) = part.find('-') else {
            return self.span(part, None, true).map(|s| (s.first, s.last)).map_err(|m| self.error(m, part));
        };
        if let Ok(s) = self.span(part, None, false) {
            return Ok((s.first, s.last));
        }
        // Only the side before the first dash and the side after the last can be numbers, so a
        // digit run is read once, not again at every later dash.
        let last_dash = part.rfind('-').unwrap_or(first_dash);
        let mut leftmost = None;
        for (i, _) in part.match_indices('-') {
            let (a, b) = part.split_at(i);
            let (a, b) = ((a.trim(), i == first_dash), (b.get(1..).unwrap_or_default().trim(), i == last_dash));
            match self.split(a, b) {
                Ok(pages) => return Ok(pages),
                Err(e) => {
                    leftmost.get_or_insert(e);
                }
            }
        }
        // `part` has a '-', so the loop ran at least once.
        let (miss, text) = leftmost.unwrap_or((Miss::NotAPage, part));
        Err(self.error(miss, text))
    }

    /// The range from `a` to `b`, either of which may be empty (open), each with whether it may be
    /// a number.
    fn split<'t>(&self, (a, a_number): (&'t str, bool), (b, b_number): (&'t str, bool)) -> Result<(usize, usize), (Miss, &'t str)> {
        let (from, open_end) = if a.is_empty() {
            (0, None)
        } else {
            let s = self.span(a, None, a_number).map_err(|m| (m, a))?;
            (s.first, s.open_end)
        };
        let to = if b.is_empty() {
            open_end.unwrap_or(self.count.saturating_sub(1))
        } else {
            self.span(b, self.rules.end_after_start.then_some(from), b_number).map_err(|m| (m, b))?.last
        };
        Ok((from, to))
    }

    /// One reference. `after`: a shared label names its first page at or after this one. `number`:
    /// `t` may be a position (it has no `-`).
    fn span(&self, t: &str, after: Option<usize>, number: bool) -> Result<Span, Miss> {
        if number && let Some(n) = self.absolute(t) {
            return self.position(n).map(Span::page);
        }
        if let Some(span) = self.group_page(t) {
            return Ok(span);
        }
        if let Some(p) = self.label(t, after) {
            return Ok(Span::page(p));
        }
        let name = self.sep.and_then(|sep| t.strip_suffix(sep)).unwrap_or(t);
        if let Some(&g) = self.group_names.get(name, self.rules.ignore_case)
            && let Some(g) = self.groups.get(g)
        {
            return Ok(Span { first: g.first, last: g.last, open_end: None });
        }
        if number && is_number(t) {
            return self.position(t).map(Span::page);
        }
        Err(Miss::NotAPage)
    }

    /// The digits of an absolute reference.
    fn absolute<'t>(&self, t: &'t str) -> Option<&'t str> {
        let n = match self.rules.absolute {
            AbsoluteMarker::Plus => t.strip_prefix('+')?,
            AbsoluteMarker::Parentheses => {
                // "( 3 )" holds "3".
                let inner = t.strip_prefix('(')?.strip_suffix(')')?.trim_start();
                let digits = inner.find(|c: char| !c.is_ascii_digit()).unwrap_or(inner.len());
                let (n, rest) = inner.split_at(digits);
                if !rest.chars().all(char::is_whitespace) {
                    return None;
                }
                n
            }
        };
        is_number(n).then_some(n)
    }

    /// The page at a one-based position written in decimal digits.
    fn position(&self, digits: &str) -> Result<usize, Miss> {
        match digits.parse::<usize>() {
            Ok(0) | Err(_) => Err(Miss::BadNumber),
            Ok(n) if n > self.count => Err(Miss::OutOfRange(n)),
            Ok(n) => Ok(n - 1),
        }
    }

    /// `<group><separator><number>`: the first split whose group has a page with that number.
    fn group_page(&self, t: &str) -> Option<Span> {
        if self.groups.is_empty() || t.len() > self.group_page_limit {
            return None;
        }
        let (sep, fold) = (self.sep?, self.rules.ignore_case);
        // Only the separators where the name and number both fit the longest ones are searched: at
        // most one per byte of the longest group number, each folding a name no longer than the
        // longest group name. The cost per reference depends on the document's names, not on the
        // length of the range.
        let mut from = t.len().saturating_sub(sep.len_utf8().saturating_add(self.number_limit));
        let mut to = t.len().min(self.group_names.limit.saturating_add(sep.len_utf8()));
        while !t.is_char_boundary(from) {
            from += 1;
        }
        while !t.is_char_boundary(to) {
            to += 1;
        }
        let window = t.get(from..to)?;
        let mut splits = window.match_indices(sep).map(|(i, _)| from + i).take_while(|i| *i <= self.group_names.limit);
        splits.find_map(|i| {
            let (name, number) = t.split_at(i);
            let g = self.groups.get(*self.group_names.get(name, fold)?)?;
            let offset = *g.numbers.get(number.strip_prefix(sep)?, fold)?;
            Some(Span { first: g.first + offset, last: g.first + offset, open_end: Some(g.last) })
        })
    }

    fn label(&self, t: &str, after: Option<usize>) -> Option<usize> {
        let pages = self.labels.get(t, self.rules.ignore_case)?;
        after.and_then(|a| pages.get(pages.partition_point(|&p| p < a))).or(pages.first()).copied()
    }

    fn error(&self, miss: Miss, text: &str) -> RangeError {
        match miss {
            Miss::NotAPage => RangeError::NotAPage(text.to_string()),
            Miss::OutOfRange(n) => RangeError::OutOfRange(n, self.count),
            Miss::BadNumber => RangeError::BadNumber(text.to_string()),
        }
    }
}

/// Lower case, with a final sigma as sigma: Rust's lowering writes `ς` at the end of a word and `σ`
/// elsewhere, so a name typed in lower case would otherwise miss one written in capitals. Neither
/// step changes the number of characters, which the length limit relies on.
fn fold_case(s: &str) -> String {
    let lower = s.to_lowercase();
    if lower.contains('ς') { lower.replace('ς', "σ") } else { lower }
}

fn is_number(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
}

/// The pages a range lists: every page named in print order, counted against the limit, or each
/// page once.
struct Listing {
    pages: Vec<usize>,
    limit: usize,
    selected: usize,
    once: Option<Unlisted>,
    count: usize,
}

impl Listing {
    fn new(count: usize, each_page_once: bool) -> Self {
        Listing { pages: Vec::new(), limit: count.max(MAX_SELECTED), selected: 0, once: each_page_once.then_some(Unlisted::default()), count }
    }

    fn add(&mut self, from: usize, to: usize) -> Result<(), RangeError> {
        if let Some(once) = &mut self.once {
            once.list(self.count, from, to, &mut self.pages);
            return Ok(());
        }
        // Checked before the span is expanded, so the list never grows past the limit.
        self.selected = self.selected.saturating_add(from.abs_diff(to).saturating_add(1));
        if self.selected > self.limit {
            return Err(RangeError::TooManySelected(self.limit));
        }
        if from <= to {
            self.pages.extend(from..=to);
        } else {
            self.pages.extend((to..=from).rev());
        }
        Ok(())
    }
}

/// The pages not listed yet, so that listing each page once stays linear in the page count however
/// many ranges overlap: each listed page links to its neighbours (disjoint sets with path halving),
/// and a range skips listed runs in one step.
#[derive(Default)]
struct Unlisted {
    /// `up[i]` leads to the first unlisted page at or after `i` (`count`: none).
    up: Vec<usize>,
    /// `down[k]` leads to `k'`, where page `k' - 1` is the last unlisted page before `k` (0: none).
    down: Vec<usize>,
}

impl Unlisted {
    /// Append the unlisted pages of `from..=to` (or `to..=from` in reverse) to `out`. `from` and
    /// `to` are below `count`.
    fn list(&mut self, count: usize, from: usize, to: usize, out: &mut Vec<usize>) {
        if self.up.is_empty() {
            self.up = (0..=count).collect();
            self.down = (0..=count).collect();
        }
        if from <= to {
            let mut p = root(&mut self.up, from);
            while p <= to {
                out.push(p);
                self.mark(p);
                p = root(&mut self.up, p + 1);
            }
        } else {
            let mut k = root(&mut self.down, from + 1);
            while k > to {
                out.push(k - 1);
                self.mark(k - 1);
                k = root(&mut self.down, k - 1);
            }
        }
    }

    fn mark(&mut self, p: usize) {
        self.up[p] = p + 1;
        self.down[p + 1] = p;
    }
}

/// Follow `next` from `i` to an entry that leads to itself, halving the path on the way.
fn root(next: &mut [usize], mut i: usize) -> usize {
    while next[i] != i {
        let j = next[next[i]];
        next[i] = j;
        i = j;
    }
    i
}

#[cfg(test)]
pub(crate) mod tests;
