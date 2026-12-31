//! Masks for private names in the text of a report.

mod files;
mod home;
mod names;
mod net;
mod path;
mod picks;
mod quotes;
mod scan;
mod secrets;
mod split;
mod tables;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use crate::text::{Edit, ReportText};
use home::Home;
use names::{Names, literal_end};
use picks::Pick;
pub(crate) use picks::ShortTexts;
pub(crate) use quotes::{DATE_PREFIX_LEN, starts_with_date, starts_with_date_bytes};
use scan::{before, char_at, folded, next, part, rest};
pub(crate) use split::{divided_tail, whole_head};
use tables::{DOCUMENTS, HOSTS, MAKERS, OTHERS, SHARED_ACCOUNTS};

/// What a mask writes.
const MARKS: &[&str] = &[
    "~",
    "<folder>",
    "<user>",
    "<computer>",
    "<file>",
    "<name>",
    "<path>",
    "<device>",
    "<host>",
    "<email>",
    "<address>",
    "<secret>",
    "<id>",
    "<data>",
    "<hidden>",
    "\u{2026}",
];

/// Finds what one mask replaces.
type Rule<'a> = dyn Fn(&ReportText) -> Vec<Edit> + 'a;

fn is_mark(text: &str) -> bool {
    MARKS.contains(&text)
}

/// Where a text comes from, which decides how much of it is hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextKind {
    /// Words that the person typed. Text in quotes stays.
    Typed,
    /// Facts, messages, panics and the log of this run. Text in quotes goes, except for what [`Masks::keep_quoted`] names.
    Message,
    /// The log of an earlier run. Paths are hidden, but source locations in backtraces stay. Built-in known words in
    /// quotes stay, but the app's [`Masks::keep_quoted`] list does not apply.
    EarlierLog,
}

/// The rules that take private names out of a report.
///
/// The rules for paths, file names, addresses, keys and quotes always apply. The app adds what only it knows: the names that
/// are open, its own folders and the words that can stay in quotes. A mask can miss something, so the person has to see the
/// whole text before it is shared.
///
/// ```
/// use craft_problem_report::{Masks, TextKind};
///
/// let masks = Masks::new().home("/Users/ann").name("Harbor Hotel");
/// let text = masks.mask("cannot read /Users/ann/Documents/Harbor Hotel/menu.ai: denied", TextKind::Message);
/// assert_eq!(text.as_str(), "cannot read ~/Documents/<name>/<file>.ai: denied");
/// ```
#[derive(Clone, Debug)]
pub struct Masks {
    homes: Vec<Home>,
    names: Names,
    own: Vec<String>,
    documents: HashSet<String>,
    hosts: HashSet<String>,
    quoted: HashSet<String>,
    device_phrases: Vec<Vec<char>>,
    /// In the order in which the person picked them.
    hidden: Vec<Pick>,
}

impl Default for Masks {
    fn default() -> Self {
        Self::new()
    }
}

impl Masks {
    /// The rules that need no names.
    pub fn new() -> Self {
        let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect();
        Self {
            homes: Vec::new(),
            names: Names::default(),
            own: Vec::new(),
            documents: owned(DOCUMENTS),
            hosts: owned(HOSTS),
            quoted: HashSet::new(),
            device_phrases: Vec::new(),
            hidden: Vec::new(),
        }
    }

    /// The rules with the home folder, the account's name and, where the system tells it, the computer's name. An app that
    /// knows the person's full name adds it with [`user`](Self::user).
    pub fn of_this_computer() -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let mut masks = Self::new();
        for home in
            [craft_platform::home::home_dir()].into_iter().flatten().chain(["HOME", "USERPROFILE"].into_iter().filter_map(var).map(Into::into))
        {
            masks = masks.home(&home);
            if let Ok(real) = std::fs::canonicalize(&home) {
                masks = masks.home(real);
            }
        }
        for name in ["USER", "LOGNAME", "USERNAME"].into_iter().filter_map(var) {
            masks = masks.user(&name);
        }
        for name in ["COMPUTERNAME", "HOSTNAME"].into_iter().filter_map(var).chain(host_name()) {
            masks = masks.computer(&name);
        }
        masks
    }

    /// A home folder, which becomes `~`. The folder's own name counts as the account's name.
    #[must_use]
    pub fn home(mut self, folder: impl AsRef<Path>) -> Self {
        let folder = folder.as_ref().to_string_lossy();
        let Some(home) = Home::new(&folder) else { return self };
        if !self.homes.contains(&home) {
            self.homes.push(home);
        }
        self.user(Home::own_name(&folder))
    }

    /// An account name or a full name, which becomes `<user>`. Names that every computer has, such as `root`, are left out.
    #[must_use]
    pub fn user(mut self, name: &str) -> Self {
        self.add_person(name, "<user>");
        self
    }

    /// The computer's name, which becomes `<computer>`, with and without the network's part after the first dot.
    #[must_use]
    pub fn computer(mut self, name: &str) -> Self {
        self.add_person(name, "<computer>");
        if let Some((first, _)) = name.split_once('.') {
            self.add_person(first, "<computer>");
        }
        self
    }

    fn add_person(&mut self, name: &str, with: &str) {
        if !SHARED_ACCOUNTS.contains(&folded(name.trim()).as_str()) {
            self.names.add(name, with);
        }
    }

    /// A name that is open in the app, which becomes `<name>`: a document's title, a layer, a swatch, a preset, a workspace, a
    /// printer or a plug-in. A name of one letter, or a number of less than four digits, is not hidden, because it is in every
    /// text.
    #[must_use]
    pub fn name(mut self, name: &str) -> Self {
        let name = name.trim();
        let extension = name.rsplit_once('.').filter(|(stem, extension)| !stem.is_empty() && self.is_extension(extension));
        if let Some((stem, extension)) = extension {
            self.names.add(name, &format!("<name>.{extension}"));
            self.names.add(stem, "<name>");
        } else {
            self.names.add(name, "<name>");
        }
        self
    }

    /// [`name`](Self::name) for several names.
    #[must_use]
    pub fn names<S: AsRef<str>>(self, names: impl IntoIterator<Item = S>) -> Self {
        names.into_iter().fold(self, |masks, name| masks.name(name.as_ref()))
    }

    /// A device, such as a pen, which becomes `<device>` unless its name begins with a known maker's name: a wireless pen can
    /// have a person's name.
    #[must_use]
    pub fn device(mut self, name: &str) -> Self {
        if !has_maker(name) {
            self.names.add(name, "<device>");
        }
        self
    }

    /// Words that stand before a device's name in brackets in the app's log, such as `pen found (`. The rule of
    /// [`device`](Self::device) applies to what follows, also when the device is no longer connected.
    #[must_use]
    pub fn device_after(mut self, phrase: &str) -> Self {
        if !phrase.is_empty() {
            self.device_phrases.push(phrase.chars().map(scan::fold).collect());
        }
        self
    }

    /// The name of the app's own folders and files, which stays in a path: `vectorcraft` also covers `vectorcraft.1.log`.
    #[must_use]
    pub fn own_name(mut self, name: &str) -> Self {
        let name = folded(name.trim());
        if !name.is_empty() {
            self.own.push(name);
        }
        self
    }

    /// One more extension of files whose names are hidden. Uses the ASCII letters and digits at the start of the part
    /// after the last dot, such as `gz` in `tar.gz` or `my` in `my-format`. An empty part adds nothing.
    #[must_use]
    pub fn extension(mut self, extension: &str) -> Self {
        let last = extension.rsplit('.').next().unwrap_or_default();
        let extension = part(last, 0, scan::run(last, 0, |c| c.is_ascii_alphanumeric())).to_ascii_lowercase();
        if !extension.is_empty() {
            self.documents.insert(extension);
        }
        self
    }

    /// A website of the app, whose name stays in an address.
    #[must_use]
    pub fn host(mut self, host: &str) -> Self {
        self.hosts.insert(host.to_ascii_lowercase());
        self
    }

    /// Commands, menu entries and settings, which stay in quotes in a [`TextKind::Message`].
    #[must_use]
    pub fn keep_quoted<S: AsRef<str>>(mut self, words: impl IntoIterator<Item = S>) -> Self {
        self.quoted.extend(words.into_iter().map(|w| folded(w.as_ref())));
        self
    }

    /// Something that the person picked in the finished text to hide it everywhere. It becomes `<hidden>`, in any case and
    /// inside other words too. Each line of it is hidden for itself. In a report, a pick with the ellipsis of a line that was too
    /// long hides the words before the ellipsis everywhere too. Add picks in the order in which the person made them, because each
    /// one is looked for in the text that the ones before it left.
    #[must_use]
    pub fn hide(mut self, text: &str) -> Self {
        self.hidden.extend(text.lines().map(str::trim).filter(|line| !line.is_empty()).map(Pick::new));
        self
    }

    /// `text` with everything private replaced. Masking a masked text again changes nothing.
    pub fn mask(&self, text: &str, kind: TextKind) -> ReportText {
        let mut out = ReportText::plain(printable(text));
        // Track picks in the original text, and look again for picks that include a marker.
        let mut selected = self.hidden(out.as_str());
        let mut previous = None;
        loop {
            out = self.automatic(out, kind, &mut selected);
            selected.extend(self.hidden(out.as_str()));
            if selected.is_empty() {
                return out;
            }
            out = out.edited(hidden_edits(std::mem::take(&mut selected)));
            if previous.as_deref() == Some(out.as_str()) {
                return out;
            }
            // A pick can make part of a word match an automatic rule.
            previous = Some(out.as_str().to_owned());
        }
    }

    fn automatic(&self, mut out: ReportText, kind: TextKind, selected: &mut Vec<Range<usize>>) -> ReportText {
        // The order matters: an address or a key can hold a path or a name, and a path can hold a name.
        let rules: [&Rule<'_>; 12] = [
            &secrets::secrets,
            &|t| net::urls(self, t),
            &net::addresses,
            &path::portals,
            &path::build_folders,
            &|t| home::homes(&self.homes, t),
            &|t| self.devices(t),
            &|t| self.names.find(self, t),
            &|t| path::paths(self, t, kind),
            &|t| files::file_names(self, t),
            &|t| if kind == TextKind::Typed { Vec::new() } else { quotes::quoted(self, t, kind) },
            // A name that reads like `build` made the number after it a version until the rules above hid the name.
            &net::addresses,
        ];
        for rule in rules {
            let edits = rule(&out);
            out = out.edited_tracking(edits, selected);
        }
        out
    }

    /// A heading or a label that the app wrote: only what the person picked to hide is hidden.
    pub(crate) fn mask_own_words(&self, text: &str) -> ReportText {
        self.mask_picks(ReportText::plain(text))
    }

    /// Applies the person's picks to the text as it appears in the preview.
    pub(crate) fn mask_picks(&self, mut text: ReportText) -> ReportText {
        loop {
            let edits = hidden_edits(self.hidden(text.as_str()));
            if edits.is_empty() {
                return text;
            }
            text = text.edited(edits);
        }
    }

    fn hidden(&self, text: &str) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        if self.hidden.is_empty() {
            return ranges;
        }
        for (at, _) in text.char_indices() {
            let Some(end) = self.hidden.iter().filter_map(|pick| pick.ends_at(text, at)).max() else {
                continue;
            };
            let first = mark_at(text, at);
            if first.as_ref().is_some_and(|mark| end <= mark.end) {
                continue;
            }
            let last = before(text, end).char_indices().next_back().and_then(|(at, _)| mark_at(text, at));
            ranges.push(first.map_or(at, |mark| mark.start)..last.map_or(end, |mark| mark.end));
        }
        ranges
    }

    fn devices(&self, text: &ReportText) -> Vec<Edit> {
        let t = text.as_str();
        let mut edits = Vec::new();
        let mut at = 0;
        while at < t.len() && !self.device_phrases.is_empty() {
            let Some(start) = self.device_phrases.iter().find_map(|phrase| literal_end(t, at, phrase)) else {
                at = next(t, at);
                continue;
            };
            let end = bracket_end(t, start);
            let name = part(t, start, end);
            if !name.is_empty() && !is_mark(name) && !has_maker(name) {
                edits.push(Edit::new(start..end, "<device>"));
            }
            at = end.max(next(t, at));
        }
        edits
    }

    fn is_document(&self, extension: &str) -> bool {
        self.documents.contains(&extension.to_ascii_lowercase())
    }

    fn is_extension(&self, extension: &str) -> bool {
        self.is_document(extension) || OTHERS.contains(&extension.to_ascii_lowercase().as_str())
    }

    /// Whether a folder or file name in lower case is one of the app's own, alone or with a number, a date or an extension.
    fn is_own(&self, name: &str) -> bool {
        self.own.iter().any(|own| {
            name.strip_prefix(own.as_str()).is_some_and(|after| {
                let numbers = |text: &str| text.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '_' | ' '));
                numbers(after) || after.rsplit_once('.').is_some_and(|(head, extension)| numbers(head) && self.is_extension(extension))
            })
        })
    }
}

/// Where the mark that starts at `at` ends, in a text that was masked before.
fn mark_end(t: &str, at: usize) -> Option<usize> {
    let from = rest(t, at);
    MARKS.iter().find(|mark| mark.starts_with('<') && from.starts_with(**mark)).map(|mark| at + mark.len())
}

/// The mask marker that covers this character.
fn mark_at(t: &str, at: usize) -> Option<Range<usize>> {
    if matches!(char_at(t, at), Some('~' | '\u{2026}')) {
        return Some(at..next(t, at));
    }
    let start = before(t, next(t, at)).char_indices().rev().take("<computer>".len()).find(|&(_, c)| c == '<')?.0;
    let end = mark_end(t, start)?;
    (at < end).then_some(start..end)
}

fn hidden_edits(mut ranges: Vec<Range<usize>>) -> Vec<Edit> {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut edits: Vec<Edit> = Vec::new();
    for range in ranges {
        if let Some(last) = edits.last_mut().filter(|last| range.start < last.range.end) {
            last.range.end = last.range.end.max(range.end);
        } else {
            edits.push(Edit::new(range, "<hidden>"));
        }
    }
    edits
}

/// Where the brackets that opened before `at` close, or the end of the line.
fn bracket_end(t: &str, at: usize) -> usize {
    let mut depth = 0;
    for (i, c) in rest(t, at).char_indices() {
        match c {
            '(' => depth += 1,
            '\n' => return at + i,
            ')' if depth == 0 => return at + i,
            ')' => depth -= 1,
            _ => {}
        }
    }
    t.len()
}

fn has_maker(name: &str) -> bool {
    let name = folded(name.trim());
    MAKERS.iter().any(|maker| name.strip_prefix(maker).is_some_and(|after| !char_at(after, 0).is_some_and(char::is_alphanumeric)))
}

/// `text` with one kind of line break, and with control characters and signs that change the reading direction written out, so
/// that the text a person checks is the text that is shared.
fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push('\n');
            }
            '\n' | '\t' => out.push(c),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{2028}' | '\u{2029}' => out.extend(c.escape_unicode()),
            c if c.is_control() => out.extend(c.escape_unicode()),
            c => out.push(c),
        }
    }
    out
}

#[cfg(all(feature = "diagnostics", any(unix, windows)))]
fn host_name() -> Option<String> {
    sysinfo::System::host_name()
}

#[cfg(not(all(feature = "diagnostics", any(unix, windows))))]
fn host_name() -> Option<String> {
    None
}
