//! Paths of files and folders.

use super::scan::{before, char_at, char_before, decoded, folded, is_sign, next, part, percent_decoded, rest, run};
use super::tables::{FOLDERS, UNIX_SYSTEM, WINDOWS_SYSTEM};
use super::{Masks, TextKind, is_mark};
use crate::text::{Edit, ReportText};

/// What ends a path that stands in a sentence without quotes.
pub(super) const PATH_ENDS: &[&str] = &[": ", ":\n", "; ", " -> ", " => ", " \u{2192} ", " (os error ", " | "];

/// Folders of the source of an app: what stands before them in a backtrace is the folder of the computer that built it.
const SOURCE_FOLDERS: &[&str] = &["crates", "apps", "vendor", "xtask"];

/// The first part of a content type such as `image/png`.
const CONTENT_TYPES: &[&str] = &["application", "audio", "font", "image", "text", "video"];

/// Pairs of words with a slash that are no folder and file, in lower case.
const WORD_PAIRS: &[&str] = &["and/or", "i/o", "input/output", "n/a", "on/off", "read/write", "true/false", "yes/no"];

/// Where a path starts, and how it is written.
#[derive(Clone, Copy, Debug)]
struct Start {
    /// The first character of the first folder's name.
    names: usize,
    root: Root,
    /// A backslash separates folders. In a path with slashes it can be a part of a name.
    backslash: bool,
    /// Percent signs stand for characters, as in a `file:` address.
    percent: bool,
    /// The quote that ends the path.
    quote: Option<char>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Root {
    Unix,
    Drive,
    /// The home folder, a network share or a relative path.
    Other,
}

/// One name in a path.
struct Name {
    start: usize,
    end: usize,
    /// Its extension, when a file name ends there.
    extension: Option<Extension>,
    /// Where the next name starts.
    next: Option<usize>,
}

/// A known extension at the end of a file's name.
#[derive(Clone, Copy)]
struct Extension {
    dot: usize,
    end: usize,
    /// Whether it is one of a document, whose name is hidden everywhere.
    document: bool,
}

/// Hides the names in every path. In the text of an earlier run the whole path goes.
pub(super) fn paths(masks: &Masks, text: &ReportText, kind: TextKind) -> Vec<Edit> {
    let t = text.as_str();
    let mut edits = Vec::new();
    let mut at = 0;
    while at < t.len() {
        let Some(start) = path_start(t, at) else {
            if let Some(end) = (kind == TextKind::EarlierLog).then(|| relative_end(t, at)).flatten() {
                edits.push(Edit::new(at..end, "<path>"));
                at = end;
            } else {
                at = next(t, at);
            }
            continue;
        };
        let (found, end) = path_edits(masks, t, start);
        if kind == TextKind::EarlierLog {
            edits.push(Edit::new(at..end, "<path>"));
        } else {
            edits.extend(found);
        }
        at = end.max(next(t, at));
    }
    edits
}

/// Where the relative path ends that starts at `at`, such as `projects/harbor`. A web address, a content type, a fraction and
/// the source file of a backtrace are no paths.
fn relative_end(t: &str, at: usize) -> Option<usize> {
    let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '=' | '|');
    if char_before(t, at).is_some_and(|c| !ends(c)) {
        return None;
    }
    let end = run(t, at, |c| !ends(c));
    let word = part(t, at, end).trim_end_matches([':', '.']);
    let (first, _) = word.split_once(['/', '\\'])?;
    let address = word.contains("://") || first.is_empty();
    let content = CONTENT_TYPES.contains(&first);
    let number = !word.contains(|c: char| c.is_alphabetic());
    let source = word.rsplit_once(".rs").is_some_and(|(_, place)| has_line_number(place)) && after_at(t, at);
    (!address && !content && !number && !source).then_some(at + word.len())
}

fn after_at(t: &str, at: usize) -> bool {
    let prefix = before(t, at);
    let trimmed = prefix.trim_end_matches(inline_space);
    trimmed.len() < prefix.len() && trimmed.strip_suffix("at").is_some_and(|head| head.chars().next_back().is_none_or(char::is_whitespace))
}

fn inline_space(c: char) -> bool {
    c != '\n' && c.is_whitespace()
}

/// Whether a path starts right after a space, at the start of `t`.
pub(super) fn new_path_after_space(t: &str) -> bool {
    path_start(t, 0).is_some()
}

fn path_start(t: &str, at: usize) -> Option<Start> {
    let c = char_at(t, at)?;
    let prev = char_before(t, at);
    let joined = prev.is_some_and(|p| p.is_alphanumeric() || matches!(p, '/' | '\\' | '.' | '~' | '_' | '%'));
    let quote = prev.and_then(closing_quote);
    let start = |names, root, backslash| Some(Start { names, root, backslash, percent: false, quote });
    match c {
        '~' if !joined || prev == Some('/') => {
            let sign = char_at(t, at + 1).filter(|c| matches!(c, '/' | '\\'))?;
            start(run(t, at + 1, |c| matches!(c, '/' | '\\')), Root::Other, sign == '\\')
        }
        '/' if !joined => {
            let names = run(t, at, |c| c == '/');
            // The slashes of `https://` start no path.
            let address = prev == Some(':') && names - at == 2;
            let root = if names - at > 1 { Root::Other } else { Root::Unix };
            (!address && starts_name(t, names, quote, false)).then(|| start(names, root, false)).flatten()
        }
        '.' if !joined => {
            let dots = run(t, at, |c| c == '.');
            let sign = char_at(t, dots).filter(|c| dots - at <= 2 && matches!(c, '/' | '\\'))?;
            let names = run(t, dots, |c| c == sign);
            starts_name(t, names, quote, sign == '\\').then(|| start(names, Root::Other, sign == '\\')).flatten()
        }
        '\\' if !joined && rest(t, at).starts_with(r"\\") => share_start(t, at, quote).and_then(|names| start(names, share_root(t, names), true)),
        'f' | 'F' if !joined && t.get(at..at + 5).is_some_and(|w| w.eq_ignore_ascii_case("file:")) => file_address(t, at + 5, quote),
        c if c.is_ascii_alphabetic() && !joined => {
            let names = drive_end(t, at)?;
            start(names, Root::Drive, true)
        }
        _ => None,
    }
}

/// Whether a folder or file name starts at `at`. Every system allows signs at the start of one, and prose has them after a slash
/// too, as in `'/'` and `/* x */`: with most of them the name has to have more than signs, and a path that goes on after it.
fn starts_name(t: &str, at: usize, quote: Option<char>, backslash: bool) -> bool {
    let Some(c) = char_at(t, at) else { return false };
    if c.is_alphanumeric() || matches!(c, '.' | '_' | '<' | '(' | '[' | '{' | '@' | '$' | '+' | '-' | '#' | '&') {
        return true;
    }
    if c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\') || Some(c) == quote {
        return false;
    }
    if !is_sign(c) {
        return true;
    }
    let separates = |c: char| c == '/' || (backslash && c == '\\');
    let end = run(t, at, |c| !separates(c) && c != '\n' && Some(c) != quote && (quote.is_some() || !c.is_whitespace()));
    let name = part(t, at, end);
    if name.chars().all(is_sign) {
        return false;
    }
    if matches!(c, '!' | '~' | '%') {
        return true;
    }
    let after = char_at(t, end);
    let goes_on = after.is_some_and(|c| separates(c) || Some(c) == quote);
    // `(see /tmp/),` closes a bracket, `/*x*/` is a comment, `<br />` is no path, and `\\"` is an escaped quote.
    let closes = matches!(c, ')' | ']' | '}' | '>') && char_at(t, next(t, at)).is_none_or(is_sign);
    let comment = c == '*' && name.ends_with('*');
    let escaped = backslash && matches!(c, '"' | '\'' | '`');
    goes_on && !closes && !comment && !escaped && !name.contains('<')
}

/// Where the names start after `C:\`, `C:/` or `C:\\`.
fn drive_end(t: &str, at: usize) -> Option<usize> {
    let sign = at + 1;
    let slash = char_at(t, sign).filter(|c| *c == ':').and_then(|_| char_at(t, sign + 1))?;
    // `a://` is an address.
    let double = slash == '/' && char_at(t, sign + 2) == Some('/');
    (matches!(slash, '/' | '\\') && !double).then(|| run(t, sign + 1, |c| matches!(c, '/' | '\\')))
}

/// Where the names start after `\\server` or `\\?\`.
fn share_start(t: &str, at: usize, quote: Option<char>) -> Option<usize> {
    let names = run(t, at, |c| c == '\\');
    if matches!(char_at(t, names), Some('?' | '.')) {
        let inner = run(t, names + 1, |c| c == '\\');
        return Some(drive_end(t, inner).unwrap_or(inner));
    }
    starts_name(t, names, quote, true).then_some(names)
}

fn share_root(t: &str, names: usize) -> Root {
    if before(t, names).trim_end_matches('\\').ends_with(':') { Root::Drive } else { Root::Other }
}

/// A `file:` address: `file:///home/x`, `file:///C:/x`, `file://server/x`, or one whose home folder is `~` by now.
fn file_address(t: &str, at: usize, quote: Option<char>) -> Option<Start> {
    let slashes = run(t, at, |c| c == '/');
    let drive = char_at(t, slashes).filter(char::is_ascii_alphabetic).and_then(|_| drive_end(t, slashes));
    let home = char_at(t, slashes) == Some('~');
    let names = match drive {
        Some(names) => names,
        None if home => run(t, slashes + 1, |c| c == '/'),
        None => slashes,
    };
    let root = if drive.is_some() {
        Root::Drive
    } else if slashes - at == 2 || home {
        Root::Other
    } else {
        Root::Unix
    };
    (slashes > at).then_some(Start { names, root, backslash: false, percent: true, quote })
}

pub(super) fn closing_quote(c: char) -> Option<char> {
    match c {
        '"' | '\'' | '`' => Some(c),
        '\u{201c}' | '\u{201e}' => Some('\u{201d}'),
        '\u{2018}' => Some('\u{2019}'),
        '\u{ab}' => Some('\u{bb}'),
        '\u{300c}' => Some('\u{300d}'),
        '\u{300e}' => Some('\u{300f}'),
        _ => None,
    }
}

/// The names of the path that are hidden, and where the path ends.
fn path_edits(masks: &Masks, t: &str, start: Start) -> (Vec<Edit>, usize) {
    let mut edits = Vec::new();
    let mut at = start.names;
    let mut system = false;
    let mut place = 0;
    loop {
        let name = read_name(masks, t, at, start, system);
        let shown = part(t, name.start, name.end);
        let plain = folded(if start.percent { percent_decoded(shown) } else { shown.to_owned() }.trim());
        if place == 0 {
            let after = name.next.map_or("", |next| rest(t, next));
            system = is_system(start.root, &plain) && !leads_home(&plain, after, start.percent);
        }
        place += 1;
        let last = name.next.is_none();
        let end = if last { last_name(masks, t, &name, &plain, system, &mut edits) } else { name.end };
        if !last && !system && !stays(masks, &plain) {
            edits.push(Edit::new(name.start..name.end, "<folder>"));
        }
        match name.next {
            Some(next) => at = next,
            None => return (edits, end),
        }
    }
}

fn is_system(root: Root, first: &str) -> bool {
    match root {
        Root::Unix => UNIX_SYSTEM.contains(&first),
        Root::Drive => WINDOWS_SYSTEM.contains(&first),
        Root::Other => false,
    }
}

/// `/usr/home/ann` on FreeBSD and `/System/Volumes/Data/Users/ann` on macOS lead to the folders of people. `after` is the path
/// after its `first` name, where `percent` says whether percent signs stand for characters.
fn leads_home(first: &str, after: &str, percent: bool) -> bool {
    let folder = match first {
        "usr" => "home",
        "system" => "volumes",
        _ => return false,
    };
    let second = before(after, run(after, 0, |c| c != '/' && c != '\n'));
    let second = if percent { percent_decoded(second) } else { second.to_owned() };
    second.trim_start_matches('/').get(..folder.len()).is_some_and(|head| head.eq_ignore_ascii_case(folder))
}

/// Whether a folder name says nothing about a person.
fn stays(masks: &Masks, name: &str) -> bool {
    name.is_empty() || matches!(name, "." | "..") || is_mark(name) || FOLDERS.contains(&name) || masks.is_own(name)
}

/// Hides the last name of a path, and returns where the path ends.
fn last_name(masks: &Masks, t: &str, name: &Name, plain: &str, system: bool, edits: &mut Vec<Edit>) -> usize {
    if let Some(Extension { dot, document, .. }) = name.extension {
        let stem = part(t, name.start, dot);
        if !stem.is_empty() && !is_mark(stem) && !masks.is_own(plain) && (document || !system) {
            edits.push(Edit::new(name.start..dot, "<file>"));
        }
        return name.end;
    }
    if system || stays(masks, plain) {
        return name.end;
    }
    // `~/Documents is full`: the words after a folder that stays are not a part of its name.
    let shown = part(t, name.start, name.end);
    if let Some(space) = shown.find(' ')
        && stays(masks, &folded(before(shown, space)))
    {
        return name.start + space;
    }
    edits.push(Edit::new(name.start..name.end, "<folder>"));
    name.end
}

/// Reads one name of a path. The last name runs to its extension, to the quote that ends the path or, without either, to the
/// end of the sentence's part, because it can have spaces.
fn read_name(masks: &Masks, t: &str, start: usize, path: Start, system: bool) -> Name {
    let mut open: Vec<char> = Vec::new();
    let mut document_end = 0;
    let mut at = start;
    let ended = |end: usize| Name { start, end: start + part(t, start, end).trim_end().len(), extension: None, next: None };
    while let Some(c) = char_at(t, at) {
        let after = next(t, at);
        if path.quote.is_none()
            && let Some(extension) = extension_at(masks, t, at, path.percent)
            && (system || path.percent || !folder_goes_on(t, extension.end, path.backslash))
        {
            return Name { start, end: extension.end, extension: Some(extension), next: None };
        }
        match c {
            '\n' => break,
            '/' | '\\' if c == '/' || path.backslash => {
                let next = run(t, at, |c| c == '/' || (path.backslash && c == '\\'));
                return Name { start, end: at, extension: None, next: Some(next) };
            }
            _ if Some(c) == path.quote && !(c == '\'' && char_at(t, after).is_some_and(char::is_alphanumeric)) => {
                return quoted_end(masks, t, start, at, path.percent);
            }
            // A name can start with one of the signs that end it later.
            ')' | ']' | '}' | '>' | '"' if at == start && starts_name(t, at, path.quote, path.backslash) => {}
            '(' | '[' | '{' | '<' => open.push(c),
            ')' | ']' | '}' | '>' if open.pop().is_none() && path.quote.is_none() => return ended(at),
            '"' | '\t' if path.quote.is_none() => return ended(at),
            c if c.is_whitespace() && path.quote.is_none() && ends_at_space(masks, t, at, path, system, &mut document_end) => return ended(at),
            _ if path.quote.is_none() && ends_sentence(t, at) => return ended(at),
            _ => {}
        }
        at = after;
    }
    ended(at)
}

/// The last name of a path in quotes, with its extension when that is a known one.
fn quoted_end(masks: &Masks, t: &str, start: usize, end: usize, percent: bool) -> Name {
    let is_dot = |&at: &usize| decoded(t, at, percent).is_some_and(|(c, _)| c == '.');
    let dot = part(t, start, end).char_indices().rev().map(|(i, _)| start + i).find(is_dot);
    let extension = dot.and_then(|dot| extension_at(masks, t, dot, percent)).filter(|extension| extension.end == end);
    Name { start, end, extension, next: None }
}

/// The known extension whose dot is at `dot`, when a file name can end after it. With `percent`, `%2Eotf` is one too.
fn extension_at(masks: &Masks, t: &str, dot: usize, percent: bool) -> Option<Extension> {
    let (_, start) = decoded(t, dot, percent).filter(|&(c, _)| c == '.')?;
    let mut name = String::new();
    let mut end = start;
    while let Some((c, after)) = decoded(t, end, percent).filter(|(c, _)| c.is_ascii_alphanumeric()) {
        name.push(c);
        end = after;
    }
    let goes_on = match decoded(t, end, percent) {
        Some(('/' | '\\' | '_' | '-', _)) => true,
        // `job.ai.bak`: the last extension ends the name.
        Some(('.', after)) => decoded(t, after, percent).is_some_and(|(c, _)| c.is_alphanumeric()),
        Some((c, _)) => c.is_alphanumeric(),
        None => false,
    };
    (masks.is_extension(&name) && !goes_on).then(|| Extension { dot, end, document: masks.is_document(&name) })
}

/// Whether a folder's name goes on after a space at `at`, as in `/tmp/Client.ai Backups/x`. The next word has to have the slash:
/// one that comes later can belong to anything.
fn folder_goes_on(t: &str, at: usize, backslash: bool) -> bool {
    let Some(word) = rest(t, at).strip_prefix(' ') else { return false };
    let word = before(word, run(word, 0, |c| !c.is_whitespace()));
    let Some((folder, _)) = word.split_once(|c| c == '/' || (backslash && c == '\\')) else { return false };
    let words = folded(word.trim_end_matches([':', '.', ',', ';', ')']));
    folder.contains(char::is_alphabetic)
        && !folder.contains([':', '"', '=', '<', '~'])
        && !CONTENT_TYPES.contains(&folder)
        && !WORD_PAIRS.contains(&words.as_str())
}

fn ends_at_space(masks: &Masks, t: &str, at: usize, path: Start, system: bool, document_end: &mut usize) -> bool {
    path.percent || path_start(t, next(t, at)).is_some() || (system && !has_document(masks, t, at, document_end))
}

/// Looks ahead for a document extension in a system path, reusing it at later spaces.
fn has_document(masks: &Masks, t: &str, at: usize, document_end: &mut usize) -> bool {
    if at < *document_end {
        return true;
    }
    for (i, c) in rest(t, at).char_indices() {
        let here = at + i;
        if matches!(c, '/' | '\\' | '"' | '\n') || ends_sentence(t, here) {
            break;
        }
        if let Some(extension) = extension_at(masks, t, here, false).filter(|extension| extension.document) {
            *document_end = extension.end;
            return true;
        }
    }
    false
}

fn ends_sentence(t: &str, at: usize) -> bool {
    let here = rest(t, at);
    PATH_ENDS.iter().any(|end| here.starts_with(end)) || here == ":" || here == ";"
}

/// The id of the user and of the document in the folders of a desktop portal.
pub(super) fn portals(text: &ReportText) -> Vec<Edit> {
    let t = text.as_str();
    let mut edits = Vec::new();
    for (i, folder) in t.match_indices("/run/") {
        let at = i + folder.len();
        let doc = if rest(t, at).starts_with("user/") {
            let id = at + "user/".len();
            let end = run(t, id, |c| c.is_ascii_digit());
            if end == id {
                continue;
            }
            edits.push(Edit::new(id..end, "<id>"));
            end + 1
        } else {
            at + "flatpak/".len()
        };
        if doc > 0 && rest(t, doc - 1).starts_with("/doc/") {
            let id = doc + "doc/".len();
            let end = run(t, id, |c| c.is_ascii_alphanumeric());
            if end > id {
                edits.push(Edit::new(id..end, "<id>"));
            }
        }
    }
    edits
}

/// The folder of the computer that built the app, before the source files of a backtrace: `crates/…` is left.
pub(super) fn build_folders(text: &ReportText) -> Vec<Edit> {
    let t = text.as_str();
    let mut edits: Vec<Edit> = Vec::new();
    let mut frame = None;
    for (at, c) in t.char_indices() {
        match c {
            '\n' => frame = None,
            'a' => {
                if let Some(start) = frame_start(t, at) {
                    frame = Some(start);
                }
            }
            '.' if rest(t, at).strip_prefix(".rs").is_some_and(has_line_number) => {
                if let Some(start) = frame.take().filter(|start| *start < at)
                    && let names = start + after_server(part(t, start, at))
                    && let Some(source) = source_start(part(t, names, at))
                {
                    edits.push(Edit::new(start..names + source, ""));
                }
            }
            _ => {}
        }
    }
    edits
}

/// Where an absolute path follows the word `at` on this line.
fn frame_start(t: &str, at: usize) -> Option<usize> {
    let space = at + "at".len();
    if !rest(t, at).starts_with("at") || char_before(t, at).is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    let start = run(t, space, inline_space);
    let absolute = |path: Start| path.root != Root::Other || rest(t, start).starts_with(r"\\");
    (start > space && path_start(t, start).is_some_and(absolute)).then_some(start)
}

/// Whether `t`, which comes after a file's name, starts with `:<line>`.
fn has_line_number(t: &str) -> bool {
    t.strip_prefix(':').is_some_and(|place| place.starts_with(|c: char| c.is_ascii_digit()))
}

/// Where the share's name starts after `\\server\` or `\\?\UNC\server\`, whose server can be called `crates`. 0 for other paths.
fn after_server(path: &str) -> usize {
    let names = path.trim_start_matches('\\');
    if path.len() - names.len() < 2 {
        return 0;
    }
    let long = r"?\UNC\";
    let names = if names.get(..long.len()).is_some_and(|start| start.eq_ignore_ascii_case(long)) { rest(names, long.len()) } else { names };
    path.len() - names.split_once('\\').map_or(0, |(_, share)| share.len())
}

/// Where the part of a source file's path starts that is the same on every computer.
fn source_start(path: &str) -> Option<usize> {
    let mut names = Vec::new();
    let mut at = 0;
    for name in path.split(['/', '\\']) {
        names.push((at, name));
        at += name.len() + 1;
    }
    let after = |folder: &str, by: usize| names.iter().position(|(_, n)| *n == folder).and_then(|i| names.get(i + by));
    let own = names.iter().rposition(|(_, name)| SOURCE_FOLDERS.contains(name)).and_then(|i| names.get(i));
    let library = after("rustc", 0).and_then(|_| after("library", 0));
    // `registry/src/<index>/<crate>-<version>/src/x.rs`
    let registry = after("registry", 1).filter(|(_, n)| *n == "src").and_then(|_| after("registry", 3));
    let source = names.iter().rposition(|(_, name)| *name == "src").and_then(|i| names.get(i));
    registry.or(own).or(library).or(source).map(|(at, _)| *at)
}
