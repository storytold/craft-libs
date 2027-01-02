//! Find what text: options, errors and the compiled [`FindPattern`].

use std::ops::Range;
use std::time::Duration;

use craft_host::time::Instant;

use super::PageMatches;

/// A paragraph mark in the searched text: `^p` finds it.
pub const PARAGRAPH_MARK: char = '\r';

/// The mark of a paragraph that ends a section, in the searched text only: `^b` finds it.
pub const SECTION_MARK: char = '\u{1D}';

/// The longest Find what text, in characters (Word's 255 is too short for pasted text; WordCraft
/// allows 1024).
pub const MAX_PATTERN: usize = 1024;

/// The steps the backtracking engine (expressions with look-around or back-references) may take
/// at one start position before the search gives up with [`RegexError::TooComplex`]. Every start
/// position has its own count, so the length of the text alone never reaches the limit. The whole
/// call, over all its start positions and matches, has [`SEARCH_TIME`].
pub const BACKTRACK_LIMIT: usize = 1_000_000;

/// The time one call may search with the backtracking engine before it gives up with
/// [`RegexError::TooComplex`]: many start positions, each within [`BACKTRACK_LIMIT`], can still add
/// up, and one step can read to the end of the text. It is checked between start positions, so a
/// call can pass it by the time one position takes. On a host without a clock (see
/// `craft_host::time`) only [`BACKTRACK_LIMIT`] applies.
pub const SEARCH_TIME: Duration = Duration::from_secs(2);

/// The steps the backtracking engine first gets for a search over many start positions at once,
/// which is fast for an expression that needs few. Few enough that the search soon goes on
/// position by position, where [`SEARCH_TIME`] is checked.
const SWEEP_STEPS: usize = 100;

/// The most instructions the backtracking engine's program may hold. Without subroutine calls
/// (refused) its program grows with the expression, which [`MAX_PATTERN`] bounds far below this;
/// the cap stops a construct that still expands, and such an expression is refused as
/// [`RegexError::TooBig`]. It covers the program only: what the program hands to automata (the
/// linear-time pieces, a variable-length look-behind's reverse automaton) has [`MAX_AUTOMATON`].
const MAX_PROGRAM: usize = 1 << 16;

/// The most memory, in bytes, each automaton the backtracking engine builds may take: the
/// linear-time engine's own default (10 MiB). Without it, a variable-length look-behind's reverse
/// automaton has no limit, and `(?<=(?:a{1000}){1000}b*)x` builds a million states.
const MAX_AUTOMATON: usize = 10 << 20;

/// The largest count in a wildcard `{n,m}`.
pub const MAX_COUNT: u32 = 1000;

/// How the Find what text is read. The default is a plain search ignoring case.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FindOptions {
    #[allow(missing_docs)]
    pub match_case: bool,
    /// Whole words only: a match starts and ends at a word boundary.
    pub whole_word: bool,
    /// Match prefix: a match starts at a word's start.
    pub prefix: bool,
    /// Match suffix: a match ends at a word's end.
    pub suffix: bool,
    /// Ignore punctuation characters between the letters of the text found.
    pub ignore_punctuation: bool,
    /// Ignore white-space characters between the letters of the text found.
    pub ignore_space: bool,
    /// Word's Use wildcards. Wildcards always match case and turn off the five options above, as
    /// Word greys them out.
    pub wildcards: bool,
    /// A regular expression (WordCraft's own option; wins over `wildcards`).
    pub regex: bool,
    /// Take the text literally: no `^` codes (Acrobat and PowerPoint, which have none).
    pub literal: bool,
}

/// Why a Find what text can't be searched for. The app shows it under the field in its own
/// words (`FindLabels::error` in the `ui` module).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FindError {
    /// Longer than [`MAX_PATTERN`] characters.
    TooLong,
    /// A wildcard pattern Word would refuse.
    Wildcards(WildcardError),
    /// A regular expression the engine refuses.
    Regex(RegexError),
}

/// What is wrong with a wildcard pattern (WordCraft's engine names the same problems).
// wordcraft: crates/engine/src/cmd/find_pattern.rs:250,290,314,330 (its error strings).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WildcardError {
    /// A `{` with no closing `}`.
    UnclosedBrace,
    /// A `[` with no closing `]`.
    UnclosedBracket,
    /// `\1` in Find what: back-references belong in Replace with.
    BackReference,
    /// The text between braces is not a count (`{x}`, or an upper bound below the lower one).
    BadCount(String),
    /// A count above [`MAX_COUNT`].
    CountTooLarge,
    /// `[]` or `[!]`.
    EmptyClass,
    /// A range of a class that runs downwards (`[z-a]`).
    ReversedRange {
        /// The range's first character.
        from: char,
        /// The range's last character, which sorts before `from`.
        to: char,
    },
    /// The translated expression is one the engine refuses (an unbalanced parenthesis).
    Refused,
}

/// Why the engine refuses a regular expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RegexError {
    /// A `(` with no `)`.
    UnclosedGroup,
    /// A `)` with no `(`.
    UnopenedGroup,
    /// A `[` with no `]`.
    UnclosedClass,
    /// A repetition (`*`, `+`, `?`, `{n}`) with nothing before it.
    NothingToRepeat,
    /// A `{n,m}` that is not a count, is unclosed, or runs downwards.
    BadRepetition,
    /// A class range that runs downwards (`[z-a]`).
    ReversedRange,
    /// A `\` followed by something that is not an escape.
    BadEscape,
    /// A group name that is empty, repeated or not a name.
    BadGroupName,
    /// What neither engine reads (a back-reference to a group that is not there, an unknown
    /// look-around form).
    Unsupported,
    /// `(?R)`: recursion, which neither engine has (both would read it as the CRLF flag and
    /// match something else).
    Recursion,
    /// The expression backtracks too much on this text (look-around and back-references use a
    /// backtracking engine, stopped after [`BACKTRACK_LIMIT`] steps at one start position and after
    /// [`SEARCH_TIME`] in one call).
    TooComplex,
    /// A flag group (`(?i)`) the engine does not read.
    BadFlag,
    /// The expression is too big or too deeply nested to compile.
    TooBig,
    /// Any other refusal.
    Invalid,
}

impl RegexError {
    /// The kind of `pattern`'s refusal.
    fn of(pattern: &str, error: &regex::Error) -> RegexError {
        if matches!(error, regex::Error::CompiledTooBig(_)) {
            return RegexError::TooBig;
        }
        match regex_syntax::ParserBuilder::new().build().parse(pattern) {
            Err(error) => RegexError::of_syntax(&error),
            Ok(_) => RegexError::Invalid,
        }
    }

    /// The kind of a refusal by regex-syntax's parser.
    fn of_syntax(error: &regex_syntax::Error) -> RegexError {
        use regex_syntax::ast::ErrorKind as Ast;
        match error {
            regex_syntax::Error::Parse(parse) => match parse.kind() {
                Ast::GroupUnclosed => RegexError::UnclosedGroup,
                Ast::GroupUnopened => RegexError::UnopenedGroup,
                Ast::ClassUnclosed => RegexError::UnclosedClass,
                Ast::RepetitionMissing => RegexError::NothingToRepeat,
                Ast::RepetitionCountInvalid
                | Ast::RepetitionCountUnclosed
                | Ast::DecimalEmpty
                | Ast::DecimalInvalid
                | Ast::SpecialWordOrRepetitionUnexpectedEof => RegexError::BadRepetition,
                Ast::ClassRangeInvalid | Ast::ClassRangeLiteral => RegexError::ReversedRange,
                Ast::EscapeUnrecognized
                | Ast::EscapeUnexpectedEof
                | Ast::EscapeHexEmpty
                | Ast::EscapeHexInvalid
                | Ast::EscapeHexInvalidDigit
                | Ast::ClassEscapeInvalid
                | Ast::SpecialWordBoundaryUnclosed
                | Ast::SpecialWordBoundaryUnrecognized => RegexError::BadEscape,
                Ast::GroupNameDuplicate { .. } | Ast::GroupNameEmpty | Ast::GroupNameInvalid | Ast::GroupNameUnexpectedEof => {
                    RegexError::BadGroupName
                }
                Ast::UnsupportedBackreference | Ast::UnsupportedLookAround => RegexError::Unsupported,
                Ast::FlagDanglingNegation
                | Ast::FlagDuplicate { .. }
                | Ast::FlagRepeatedNegation { .. }
                | Ast::FlagUnexpectedEof
                | Ast::FlagUnrecognized => RegexError::BadFlag,
                Ast::NestLimitExceeded(_) | Ast::CaptureLimitExceeded => RegexError::TooBig,
                _ => RegexError::Invalid,
            },
            _ => RegexError::Invalid,
        }
    }

    /// The kind of the backtracking engine's refusal of `pattern` (as given to it), in the words
    /// the linear-time engine's refusals use.
    fn of_backtracking(pattern: &str, error: &fancy_regex::Error) -> RegexError {
        use fancy_regex::{CompileError as C, Error, ParseError as P};
        match error {
            Error::ParseError(at, kind) => match kind {
                P::UnclosedOpenParen => RegexError::UnclosedGroup,
                // The parse stopped at a `)` with no `(`, text left over.
                P::GeneralParseError(_) if pattern.get(*at..).is_some_and(|rest| rest.starts_with(')')) => RegexError::UnopenedGroup,
                // Also a class holding what is not a character; at the end, it is unclosed.
                P::InvalidClass if *at >= pattern.len() => RegexError::UnclosedClass,
                P::TargetNotRepeatable => RegexError::NothingToRepeat,
                P::InvalidRepeat => RegexError::BadRepetition,
                P::TrailingBackslash | P::InvalidEscape(_) | P::UnclosedUnicodeName | P::InvalidHex | P::InvalidCodepointValue => {
                    RegexError::BadEscape
                }
                P::InvalidGroupName | P::InvalidGroupNameBackref(_) => RegexError::BadGroupName,
                P::InvalidBackref => RegexError::Unsupported,
                P::UnknownFlag(_) => RegexError::BadFlag,
                P::RecursionExceeded => RegexError::TooBig,
                _ => RegexError::Invalid,
            },
            Error::CompileError(compile) => match compile.as_ref() {
                // A piece the backtracking engine hands to the linear-time one.
                C::InnerError(inner) if inner.size_limit().is_some() => RegexError::TooBig,
                C::InnerError(inner) => inner.syntax_error().map_or(RegexError::Invalid, RegexError::of_syntax),
                C::InvalidGroupName | C::InvalidGroupNameBackref(_) => RegexError::BadGroupName,
                C::PatternTooComplex => RegexError::TooBig,
                // A variable-length look-behind's reverse automaton. The engine hands its piece to
                // regex-syntax unchecked (`(?<=[z-a]*)x`), so a mistake there is reported as the
                // linear-time engine reports it; a piece that parses was past [`MAX_AUTOMATON`].
                C::DfaBuildError(piece, _) => match regex_syntax::ParserBuilder::new().build().parse(piece) {
                    Err(error) => RegexError::of_syntax(&error),
                    Ok(_) => RegexError::TooBig,
                },
                C::InvalidBackref(_)
                | C::NamedBackrefOnly
                | C::LookBehindNotConst
                | C::VariableLookBehindRequiresFeature
                | C::FeatureNotYetSupported(_)
                | C::SubroutineCallTargetNotFound(..)
                | C::LeftRecursiveSubroutineCall(_)
                | C::NeverEndingRecursion => RegexError::Unsupported,
                _ => RegexError::Invalid,
            },
            _ => RegexError::Invalid,
        }
    }
}

impl std::fmt::Display for FindError {
    // The words shown to people are `FindLabels::error`; this is for logs.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FindError::TooLong => write!(f, "the Find what text is longer than {MAX_PATTERN} characters"),
            FindError::Wildcards(kind) => write!(f, "wildcard pattern refused: {kind:?}"),
            FindError::Regex(kind) => write!(f, "regular expression refused: {kind:?}"),
        }
    }
}

impl std::error::Error for FindError {}

/// A Find what text compiled with its options. `Send + Sync`: one pattern searches the pages of a
/// document on several threads.
#[derive(Clone, Debug)]
pub struct FindPattern {
    options: FindOptions,
    /// The plain needle (after `^` codes), lowercased unless `match_case`, for the plain path.
    needle: Vec<char>,
    /// The translated expression for wildcards, regular expressions and the ignore options.
    expression: Option<String>,
    /// The pattern can match a paragraph mark, so the app must search across paragraphs.
    spans_paragraphs: bool,
    regex: Option<Engine>,
}

/// The engine an expression compiled to: the linear-time one, or the backtracking one for
/// look-around and back-references.
#[derive(Clone, Debug)]
enum Engine {
    Linear(regex::Regex),
    Backtracking(Backtracking),
}

/// An expression compiled for the backtracking engine.
#[derive(Clone, Debug)]
struct Backtracking {
    /// Stopped after [`BACKTRACK_LIMIT`] steps; tried at one start position at a time.
    regex: fancy_regex::Regex,
    /// The same expression stopped after [`SWEEP_STEPS`]; searches from a position onwards. What
    /// the engine turns into a linear-time expression (`\w+(?=:)`) takes no steps and never stops.
    sweep: fancy_regex::Regex,
}

/// A search with a [`Backtracking`] expression: its matches that are not empty, in order.
struct BacktrackingSearch<'a, Expired> {
    engine: &'a Backtracking,
    text: &'a str,
    /// Where the next match is searched from, in bytes.
    from: usize,
    /// The sweep gave up, so the search tries one start position at a time.
    by_position: bool,
    /// Whether the call's time is over.
    expired: Expired,
}

impl<Expired: FnMut() -> bool> BacktrackingSearch<'_, Expired> {
    /// The byte range of the next match, or [`RegexError::TooComplex`].
    fn next(&mut self) -> Result<Option<Range<usize>>, RegexError> {
        while let Some(rest) = self.text.get(self.from..).filter(|rest| !rest.is_empty()) {
            if (self.expired)() {
                return Err(RegexError::TooComplex);
            }
            let found = if self.by_position {
                let here = fancy_regex::RegexInput::new(self.text).from_pos(self.from).anchored(true);
                self.engine.regex.find_input(here).map_err(|_| RegexError::TooComplex)?
            } else {
                match self.engine.sweep.find_from_pos(self.text, self.from) {
                    Ok(None) => return Ok(None),
                    Ok(found) => found,
                    Err(_) => {
                        self.by_position = true;
                        continue;
                    }
                }
            };
            match found {
                Some(found) if found.start() < found.end() => {
                    self.from = found.end();
                    return Ok(Some(found.range()));
                }
                // An empty match, or none at this position: on from the next character.
                Some(found) => self.from = found.end() + self.text.get(found.end()..).and_then(|rest| rest.chars().next()).map_or(1, char::len_utf8),
                None => self.from += rest.chars().next().map_or(1, char::len_utf8),
            }
        }
        Ok(None)
    }
}

impl FindPattern {
    /// The pattern `query` stands for. A plain query with no `^` codes and none of the ignore
    /// options takes the plain path (PdfCraft's prefix-table search over chars); everything else
    /// is translated to an expression: `^` codes as WordCraft's `find_code`, wildcards as its
    /// `wildcards`, the ignore options as optional runs of punctuation or spaces between the
    /// characters.
    // wordcraft: crates/engine/src/cmd/find_pattern.rs:142 `compile`, :174 `special`, :221
    // `wildcards`; pdfcraft: crates/render/src/text/search.rs (the plain search with case and
    // whole words).
    pub fn compile(query: &str, options: &FindOptions) -> Result<FindPattern, FindError> {
        if query.chars().count() > MAX_PATTERN {
            return Err(FindError::TooLong);
        }
        let options = *options;
        let empty = FindPattern { options, needle: Vec::new(), expression: None, spans_paragraphs: false, regex: None };
        let plain =
            !options.regex && !options.wildcards && !options.ignore_punctuation && !options.ignore_space && (options.literal || !query.contains('^'));
        if plain {
            let needle: Vec<char> = query.chars().map(|c| fold(c, options.match_case)).collect();
            return Ok(FindPattern { needle, ..empty });
        }
        let (pattern, spans) = if options.regex {
            (query.to_string(), can_match_mark(query))
        } else if options.literal {
            (escape(query), false)
        } else if options.wildcards {
            wildcards(query).map_err(FindError::Wildcards)?
        } else {
            special(query, &options)
        };
        if pattern.is_empty() {
            return Ok(empty);
        }
        let wrap = |p: String| format!("(?:{p})");
        let pattern = if options.wildcards && !options.regex {
            pattern
        } else if options.whole_word {
            format!(r"\b{}\b", wrap(pattern))
        } else {
            match (options.prefix, options.suffix) {
                (true, true) => format!(r"\b{}\b", wrap(pattern)),
                (true, false) => format!(r"\b{}", wrap(pattern)),
                (false, true) => format!(r"{}\b", wrap(pattern)),
                (false, false) => pattern,
            }
        };
        expression_pattern(pattern, spans, options, empty)
    }

    /// The options the pattern was built with.
    pub fn options(&self) -> &FindOptions {
        &self.options
    }

    /// Whether the pattern can match a paragraph mark (`^p`, `^b`, an expression with `\r`): the
    /// app then searches a whole story as one text instead of paragraph by paragraph.
    pub fn spans_paragraphs(&self) -> bool {
        self.spans_paragraphs
    }

    /// Whether the query was empty (or only white space with Ignore white-space): a search
    /// finds nothing and the find bar shows no count.
    pub fn is_empty(&self) -> bool {
        self.needle.is_empty() && self.expression.is_none()
    }

    /// The char ranges of the matches in `text`, in order, not overlapping, at most `limit`
    /// (PdfCraft caps a page at its `limit` so a one-letter search can't build millions).
    // pdfcraft: crates/render/src/text.rs:142 `find_opts_limited`; wordcraft:
    // crates/engine/src/cmd/find_pattern.rs:142 (the compiled expression's use).
    ///
    /// An expression with look-around or back-references that backtracks too much stops at the
    /// matches found so far: [`try_find_all`](Self::try_find_all) says when it did.
    pub fn find_all(&self, text: &str, limit: usize) -> Vec<Range<usize>> {
        self.find_until(text, limit).0
    }

    /// [`find_all`](Self::find_all), or [`RegexError::TooComplex`] when the backtracking engine
    /// gave up before the end of `text` (its matches would be incomplete): after
    /// [`BACKTRACK_LIMIT`] steps at one start position, or after [`SEARCH_TIME`] for the whole call.
    pub fn try_find_all(&self, text: &str, limit: usize) -> Result<Vec<Range<usize>>, FindError> {
        match self.find_until(text, limit) {
            (_, Some(error)) => Err(error),
            (found, None) => Ok(found),
        }
    }

    /// The matches, and the error that stopped the search early.
    fn find_until(&self, text: &str, limit: usize) -> (Vec<Range<usize>>, Option<FindError>) {
        let mut started = None;
        self.find_while(text, limit, || started.get_or_insert_with(Instant::now).elapsed() >= SEARCH_TIME)
    }

    /// [`find_until`](Self::find_until), with the backtracking engine stopped once `expired`, which
    /// it asks before each start position (or each sweep over many).
    pub(crate) fn find_while(&self, text: &str, limit: usize, expired: impl FnMut() -> bool) -> (Vec<Range<usize>>, Option<FindError>) {
        if limit == 0 {
            return (Vec::new(), None);
        }
        let mut chars_before = 0;
        let mut byte = 0;
        let mut out = Vec::new();
        let mut push = |start: usize, end: usize| {
            chars_before += text.get(byte..start).map_or(0, |s| s.chars().count());
            let length = text.get(start..end).map_or(0, |s| s.chars().count());
            out.push(chars_before..chars_before + length);
            chars_before += length;
            byte = end;
            out.len() == limit
        };
        match &self.regex {
            Some(Engine::Linear(regex)) => {
                for found in regex.find_iter(text).filter(|m| !m.is_empty()) {
                    if push(found.start(), found.end()) {
                        break;
                    }
                }
            }
            Some(Engine::Backtracking(engine)) => {
                let mut search = BacktrackingSearch { engine, text, from: 0, by_position: false, expired };
                loop {
                    match search.next() {
                        Ok(Some(found)) if push(found.start, found.end) => break,
                        Ok(Some(_)) => {}
                        Ok(None) => break,
                        Err(kind) => return (out, Some(FindError::Regex(kind))),
                    }
                }
            }
            None => return (self.find_plain(text, limit), None),
        }
        (out, None)
    }

    /// One page's matches for `FindMatches::set_page`: [`find_all`](Self::find_all) with
    /// `limit`, and whether the page had more than `limit` matches (the bar then counts "12+").
    ///
    /// An expression that backtracks too much gives the matches found until it stopped, as if the
    /// page had no more: [`try_find_page`](Self::try_find_page) says when it did.
    pub fn find_page(&self, text: &str, limit: usize) -> PageMatches {
        page(self.find_all(text, limit.saturating_add(1)), limit)
    }

    /// [`find_page`](Self::find_page), or [`RegexError::TooComplex`] when the backtracking engine
    /// gave up before the end of `text` (the page's matches and count would be incomplete).
    pub fn try_find_page(&self, text: &str, limit: usize) -> Result<PageMatches, FindError> {
        self.try_find_all(text, limit.saturating_add(1)).map(|ranges| page(ranges, limit))
    }

    /// The names of the pattern's named groups with their group numbers, in group order. Plain
    /// patterns have none. `resolve_group_names` takes [`group_index`](Self::group_index).
    pub fn group_names(&self) -> Vec<(usize, &str)> {
        let names: Box<dyn Iterator<Item = Option<&str>>> = match &self.regex {
            Some(Engine::Linear(regex)) => Box::new(regex.capture_names()),
            Some(Engine::Backtracking(engine)) => Box::new(engine.regex.capture_names()),
            None => return Vec::new(),
        };
        names.enumerate().filter_map(|(index, name)| name.map(|name| (index, name))).collect()
    }

    /// The number of the group named `name`, if the pattern has one.
    pub fn group_index(&self, name: &str) -> Option<usize> {
        self.group_names().into_iter().find(|(_, group)| *group == name).map(|(index, _)| index)
    }

    /// The match's groups for a replacement: group 0 is the match; `None` past the last group or
    /// for a group that took part in no match. Plain patterns have group 0 only.
    pub fn groups(&self, text: &str, found: Range<usize>) -> Vec<Option<Range<usize>>> {
        let whole = vec![Some(found.clone())];
        let to_byte = |char_index: usize| text.char_indices().nth(char_index).map_or(text.len(), |(b, _)| b);
        let (start, end) = (to_byte(found.start), to_byte(found.end));
        let bytes: Vec<Option<(usize, usize)>> = match &self.regex {
            Some(Engine::Linear(regex)) => match regex.captures_at(text, start) {
                Some(captures) => captures.iter().map(|g| g.map(|m| (m.start(), m.end()))).collect(),
                None => return whole,
            },
            Some(Engine::Backtracking(engine)) => match engine.regex.captures_from_pos(text, start) {
                Ok(Some(captures)) => captures.iter().map(|g| g.map(|m| (m.start(), m.end()))).collect(),
                _ => return whole,
            },
            None => return whole,
        };
        if bytes.first().copied().flatten() != Some((start, end)) {
            return whole;
        }
        let to_char = |byte: usize| text.get(..byte).map_or(0, |s| s.chars().count());
        bytes.into_iter().map(|group| group.map(|(s, e)| to_char(s)..to_char(e))).collect()
    }

    /// The plain path: a prefix-table search over chars, non-overlapping, with the word rules.
    // pdfcraft: crates/render/src/text/search.rs:6 `find`.
    fn find_plain(&self, text: &str, limit: usize) -> Vec<Range<usize>> {
        let needle = &self.needle;
        if needle.is_empty() {
            return Vec::new();
        }
        let options = &self.options;
        let chars: Vec<char> = text.chars().collect();
        let folded: Vec<char> = chars.iter().map(|&c| fold(c, options.match_case)).collect();
        let mut prefix = vec![0; needle.len()];
        let mut matched = 0;
        for (i, &c) in needle.iter().enumerate().skip(1) {
            matched = advance(needle, &prefix, matched, c);
            if let Some(slot) = prefix.get_mut(i) {
                *slot = matched;
            }
        }
        matched = 0;
        let word = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(|c| c.is_alphanumeric());
        let (starts_word, ends_word) = (options.whole_word || options.prefix, options.whole_word || options.suffix);
        let mut hits = Vec::new();
        for (i, &c) in folded.iter().enumerate() {
            matched = advance(needle, &prefix, matched, c);
            if matched != needle.len() {
                continue;
            }
            let end = i + 1;
            let start = end - needle.len();
            if (!starts_word || !word(start.checked_sub(1))) && (!ends_word || !word(Some(end))) {
                hits.push(start..end);
                if hits.len() == limit {
                    break;
                }
                matched = 0;
            } else {
                // A boundary rejection still allows an overlapping later candidate.
                matched = prefix.last().copied().unwrap_or_default();
            }
        }
        hits
    }
}

/// Whether the expression `query` can match a paragraph or section mark, read from its parsed form so classes such as
/// `[^a]`, `\W` or `(?s).` count. An expression that does not parse counts, as the safe side.
fn can_match_mark(query: &str) -> bool {
    regex_syntax::ParserBuilder::new().build().parse(query).map_or(true, |hir| hir_matches_mark(&hir))
}

fn hir_matches_mark(hir: &regex_syntax::hir::Hir) -> bool {
    use regex_syntax::hir::{Class, HirKind};
    const MARKS: [char; 2] = [PARAGRAPH_MARK, SECTION_MARK];
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => false,
        // Both marks are ASCII, so their bytes never occur inside another character's UTF-8.
        HirKind::Literal(literal) => literal.0.iter().any(|&byte| MARKS.contains(&char::from(byte))),
        HirKind::Class(Class::Unicode(class)) => {
            class.ranges().iter().any(|range| MARKS.iter().any(|mark| (range.start()..=range.end()).contains(mark)))
        }
        HirKind::Class(Class::Bytes(class)) => class
            .ranges()
            .iter()
            .any(|range| MARKS.iter().any(|&mark| u8::try_from(mark).is_ok_and(|byte| (range.start()..=range.end()).contains(&byte)))),
        HirKind::Repetition(repetition) => repetition.max != Some(0) && hir_matches_mark(&repetition.sub),
        HirKind::Capture(capture) => hir_matches_mark(&capture.sub),
        HirKind::Concat(parts) | HirKind::Alternation(parts) => parts.iter().any(hir_matches_mark),
    }
}

/// A page's matches from up to `limit + 1` of them.
fn page(mut ranges: Vec<Range<usize>>, limit: usize) -> PageMatches {
    let limit_reached = ranges.len() > limit;
    ranges.truncate(limit);
    PageMatches { ranges, limit_reached }
}

/// Any character except a paragraph mark (`?`, `^?`, `*`).
const ANY: &str = r"[^\r\x{1D}]";

fn escape(text: &str) -> String {
    regex::escape(text)
}

/// The char as the plain path compares it: lowercased unless `match_case`, one char to one char
/// so indices stay the text's.
fn fold(c: char, match_case: bool) -> char {
    if match_case {
        return c;
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// Extend a matched prefix, falling back through shorter prefixes on a mismatch.
fn advance(needle: &[char], prefix: &[usize], mut matched: usize, c: char) -> usize {
    while matched > 0 && needle.get(matched) != Some(&c) {
        matched = prefix.get(matched - 1).copied().unwrap_or_default();
    }
    if needle.get(matched) == Some(&c) { matched + 1 } else { 0 }
}

/// Build the expression; `empty` is the pattern that finds nothing.
fn expression_pattern(pattern: String, spans: bool, options: FindOptions, empty: FindPattern) -> Result<FindPattern, FindError> {
    // Word's wildcard search always matches case.
    let case_insensitive = !options.match_case && (!options.wildcards || options.regex);
    let backtracking = |pattern: &str| {
        let flags = if case_insensitive { "(?i)" } else { "" };
        let pattern = format!("{flags}{pattern}");
        // What the engine reads but this search does not support, read from the engine's own
        // parse, which skips `(?x)` comments.
        if let Ok(tree) = fancy_regex::Expr::parse_tree(&pattern) {
            if options.regex && backtracking_recursion(&pattern) {
                return Err(FindError::Regex(RegexError::Recursion));
            }
            if let Some(kind) = refusal(&tree.expr) {
                return Err(FindError::Regex(kind));
            }
        }
        let build = |steps: usize| {
            let built =
                fancy_regex::RegexBuilder::new(&pattern).backtrack_limit(steps).max_prog_size(MAX_PROGRAM).delegate_size_limit(MAX_AUTOMATON).build();
            built.map_err(|error| FindError::Regex(RegexError::of_backtracking(&pattern, &error)))
        };
        let regex = build(BACKTRACK_LIMIT)?;
        // The engine takes a repeated group name (and looks names up by the last group) and names
        // regex-syntax refuses, such as digits; refused, as the linear-time engine refuses them.
        let names: Vec<&str> = regex.capture_names().flatten().collect();
        if names.iter().enumerate().any(|(i, name)| !is_group_name(name) || names.iter().take(i).any(|before| before == name)) {
            return Err(FindError::Regex(RegexError::BadGroupName));
        }
        Ok(Engine::Backtracking(Backtracking { sweep: build(SWEEP_STEPS)?, regex }))
    };
    let regex = match regex::RegexBuilder::new(&pattern).case_insensitive(case_insensitive).build() {
        Ok(_) if options.regex && linear_recursion(&pattern) => return Err(FindError::Regex(RegexError::Recursion)),
        Ok(regex) => Engine::Linear(regex),
        Err(_) if options.wildcards && !options.regex => return Err(FindError::Wildcards(WildcardError::Refused)),
        Err(error) => match RegexError::of(&pattern, &error) {
            // Look-around and back-references: the backtracking engine, with its step limit.
            RegexError::Unsupported => backtracking(&pattern)?,
            // regex-syntax reads `\k<name>` as an unknown escape and `(?P=name)` as an unknown
            // flag, not as back-references.
            RegexError::BadEscape | RegexError::BadFlag if named_reference(&pattern) => backtracking(&pattern)?,
            // Nor does it know `\K`, `\G` and subroutine calls, which are refused as what they are.
            RegexError::BadEscape | RegexError::BadFlag if unsupported_form(&pattern) => return Err(FindError::Regex(RegexError::Unsupported)),
            kind => return Err(FindError::Regex(kind)),
        },
    };
    Ok(FindPattern { expression: Some(pattern), spans_paragraphs: spans, regex: Some(regex), ..empty })
}

/// Why `e` is refused though the backtracking engine reads it. Every kind of node is named, so a
/// new one fails to build here rather than going unchecked.
///
/// - `\K` and `\G` make a match's groups depend on where the search started, which a
///   replacement's look-up of them does not know (the linear-time engine refuses them too).
/// - Subroutine calls (`\g<1>`, `(?P>name)`) are not a feature of this search, and the
///   engine inlines them while compiling, so a short expression could build a huge program.
/// - A count that runs downwards, which the linear-time engine refuses.
fn refusal(e: &fancy_regex::Expr) -> Option<RegexError> {
    use fancy_regex::{Absent, AstNode, Expr as E};
    match e {
        E::KeepOut | E::ContinueFromPreviousMatchEnd | E::SubroutineCall(_) | E::AstNode(AstNode::SubroutineCall(_), _) => {
            Some(RegexError::Unsupported)
        }
        // `x{2,1}`, which the engine reads as it is.
        E::Repeat { lo, hi, .. } if hi < lo => Some(RegexError::BadRepetition),
        E::Concat(v) | E::Alt(v) => v.iter().find_map(refusal),
        E::Group(c) => refusal(c),
        E::LookAround(c, _) | E::AtomicGroup(c) | E::Repeat { child: c, .. } | E::DefineGroup { definitions: c } => refusal(c),
        E::Conditional { condition, true_branch, false_branch } => [condition, true_branch, false_branch].into_iter().find_map(|c| refusal(c)),
        E::Absent(Absent::Repeater(c) | Absent::Stopper(c)) | E::AstNode(AstNode::AstGroup { inner: c, .. }, _) => refusal(c),
        E::Absent(Absent::Expression { absent, exp }) => refusal(absent).or_else(|| refusal(exp)),
        E::Absent(Absent::Clear)
        | E::AstNode(..)
        | E::Empty
        | E::Any { .. }
        | E::Assertion(_)
        | E::GeneralNewline { .. }
        | E::Literal { .. }
        | E::LiteralBytes { .. }
        | E::Delegate { .. }
        | E::Backref { .. }
        | E::BackrefWithRelativeRecursionLevel { .. }
        | E::BackrefExistsCondition { .. }
        | E::BacktrackingControlVerb(_) => None,
    }
}

/// Whether `pattern`, which the linear-time engine refuses for an escape or a flag, holds a form
/// that only the backtracking engine reads and this search refuses ([`refusal`]): `\K`, `\G` or a
/// subroutine call. An expression with a mistake neither engine reads is not one.
fn unsupported_form(pattern: &str) -> bool {
    fancy_regex::Expr::parse_tree(pattern).is_ok_and(|tree| refusal(&tree.expr) == Some(RegexError::Unsupported))
}

/// Whether regex-syntax takes `name` as a group name: a letter or `_`, then letters, digits, `_`,
/// `.`, `[` and `]`.
fn is_group_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first == '_' || first.is_alphabetic())
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '[' | ']'))
}

/// Whether the linear-time engine reads `(?R)`, PCRE's recursion of the whole expression, in
/// `pattern` (which it takes): a flag group whose only flag is `R`, the CRLF flag to it. Read from
/// its own parse, which skips `(?x)` white space and comments, classes and escapes.
fn linear_recursion(pattern: &str) -> bool {
    use regex_syntax::ast::{Ast, Flag, FlagsItemKind, Visitor};
    struct Recursion;
    impl Visitor for Recursion {
        type Output = ();
        type Err = ();
        fn finish(self) -> Result<(), ()> {
            Ok(())
        }
        fn visit_pre(&mut self, ast: &Ast) -> Result<(), ()> {
            match ast {
                Ast::Flags(set) if matches!(set.flags.items.as_slice(), [item] if item.kind == FlagsItemKind::Flag(Flag::CRLF)) => Err(()),
                _ => Ok(()),
            }
        }
    }
    regex_syntax::ast::parse::Parser::new().parse(pattern).is_ok_and(|ast| regex_syntax::ast::visit(&ast, Recursion).is_err())
}

/// Whether the backtracking engine reads `(?R)` in `pattern` (which it parses). Its parse keeps no
/// trace of a flag group, so each `R` in turn is made an unknown flag: the parse then refuses it
/// as a flag group's first flag exactly when the `R` was one, and it was the only one when a `)`
/// follows it, past what the parser skips between flags ([`past_skipped`]).
fn backtracking_recursion(pattern: &str) -> bool {
    use fancy_regex::{Error, ParseError};
    pattern.match_indices('R').any(|(at, _)| {
        let (before, after) = (pattern.get(..at).unwrap_or_default(), pattern.get(at + 1..).unwrap_or_default());
        let probe = format!("{before}Q{after}");
        let first_flag = match fancy_regex::Expr::parse_tree(&probe) {
            // The flags read so far, from `(?`: the `Q` must come first, past what is skipped.
            Err(Error::ParseError(_, ParseError::UnknownFlag(flags))) => flags.strip_prefix("(?").is_some_and(|flags| past_skipped(flags) == "Q"),
            _ => false,
        };
        first_flag && past_skipped(after).starts_with(')')
    })
}

/// `text` past the white space and comments fancy-regex's parser skips between a flag group's
/// flags: spaces, `#` to the line's end, `(?#…)` (with `\` taking the next character). Only an
/// expression that parsed is read, so any found there were skipped, whatever its mode.
fn past_skipped(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start_matches([' ', '\r', '\n', '\t']);
        if let Some(rest) = trimmed.strip_prefix('#') {
            text = rest.split_once('\n').map_or("", |(_, after)| after);
        } else if let Some(rest) = trimmed.strip_prefix("(?#") {
            let mut chars = rest.char_indices();
            let mut end = rest.len();
            while let Some((i, c)) = chars.next() {
                if c == '\\' {
                    chars.next();
                } else if c == ')' {
                    end = i + 1;
                    break;
                }
            }
            text = rest.get(end..).unwrap_or_default();
        } else {
            return trimmed;
        }
    }
}

/// Whether the linear-time engine's refusal of `pattern` is at a named back-reference, `\k<name>`
/// (also `\k{name}`, `\k'name'`) or `(?P=name)`, which the backtracking engine reads.
fn named_reference(pattern: &str) -> bool {
    use regex_syntax::ast::ErrorKind;
    let Err(error) = regex_syntax::ast::parse::Parser::new().parse(pattern) else {
        return false;
    };
    let at = error.span().start.offset;
    let rest = pattern.get(at..).unwrap_or_default();
    match error.kind() {
        ErrorKind::EscapeUnrecognized => rest.strip_prefix(r"\k").is_some_and(|name| name.starts_with(['<', '{', '\''])),
        ErrorKind::FlagUnrecognized => rest.starts_with("P=") && pattern.get(..at).is_some_and(|before| before.ends_with('?')),
        _ => false,
    }
}

/// What a `^` code stands for in Find what.
// wordcraft: crates/engine/src/cmd/find_pattern.rs:44 `find_code`.
fn find_code(c: char) -> Option<&'static str> {
    Some(match c {
        'p' => r"\r",
        'b' => r"\x{1D}",
        't' => r"\t",
        '?' => ANY,
        '#' => "[0-9]",
        '$' => r"\p{L}",
        '^' => r"\^",
        'l' => r"\n",
        'm' => r"\x{0C}",
        'n' => r"\x{0E}",
        '+' => r"\x{2014}",
        '=' => r"\x{2013}",
        's' => r"\x{A0}",
        '~' => r"\x{2011}",
        '-' => r"\x{AD}",
        'w' => r"[ \t\x{A0}]+",
        'g' => r"\x{FFFC}",
        '%' => "§",
        'v' => "¶",
        _ => return None,
    })
}

/// A character code (`^13`, `^0151`, `^u8212`) as the character it stands for here.
fn code_char(n: u32) -> Option<char> {
    Some(match n {
        13 => PARAGRAPH_MARK,
        11 => '\n',
        12 => '\u{0C}',
        14 => '\u{0E}',
        30 => '\u{2011}',
        31 => '\u{AD}',
        n => char::from_u32(n).filter(|c| !c.is_control() || *c == '\t')?,
    })
}

/// A Windows-1252 code as its Unicode scalar: 128–159 hold typographic characters there (151 is
/// an em dash); the five undefined slots and every other code stay as they are.
fn ansi(n: u32) -> u32 {
    const HIGH: [u32; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018,
        0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    n.checked_sub(128).and_then(|k| HIGH.get(k as usize)).copied().unwrap_or(n)
}

/// Read a numeric code after `^` (`13`, `0151`, `u8212`) starting at `chars[i]`; returns the
/// character and how many characters it took.
pub(super) fn numeric_code(chars: &[char], i: usize) -> Option<(char, usize)> {
    let (start, max) = if chars.get(i) == Some(&'u') { (i + 1, 5) } else { (i, 4) };
    let digits: String = chars.get(start..).unwrap_or(&[]).iter().take(max).take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let n: u32 = digits.parse().ok()?;
    // `^0nnn` is a Windows-1252 code; `^nnn` and `^unnnn` are Unicode.
    let n = if start == i && digits.starts_with('0') { ansi(n) } else { n };
    Some((code_char(n)?, start - i + digits.chars().count()))
}

/// A literal character as an expression atom.
fn lit(c: char) -> String {
    if c == PARAGRAPH_MARK {
        return r"\r".into();
    }
    escape(c.encode_utf8(&mut [0; 4]))
}

/// Normal search: literal text with `^` codes, optionally skipping punctuation and white space.
// wordcraft: crates/engine/src/cmd/find_pattern.rs:174 `special`.
fn special(query: &str, options: &FindOptions) -> (String, bool) {
    let chars: Vec<char> = query.chars().collect();
    let mut atoms: Vec<String> = Vec::new();
    let mut spans = false;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        i += 1;
        if c == '^'
            && let Some(&n) = chars.get(i)
        {
            if let Some(code) = find_code(n) {
                spans |= matches!(n, 'p' | 'b');
                atoms.push(code.to_string());
                i += 1;
                continue;
            }
            if let Some((ch, used)) = numeric_code(&chars, i) {
                spans |= ch == PARAGRAPH_MARK;
                atoms.push(lit(ch));
                i += used;
                continue;
            }
            // Not a code: the caret itself.
        }
        if (options.ignore_punctuation && is_punct(c)) || (options.ignore_space && is_space(c)) {
            continue;
        }
        atoms.push(lit(c));
    }
    let filler = match (options.ignore_punctuation, options.ignore_space) {
        (true, true) => r"[\p{P} \t\x{A0}]*",
        (true, false) => r"\p{P}*",
        (false, true) => r"[ \t\x{A0}]*",
        (false, false) => "",
    };
    (atoms.join(filler), spans)
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation() || matches!(c, '\u{2010}'..='\u{2027}' | '\u{00A1}' | '\u{00BF}' | '\u{00AB}' | '\u{00BB}')
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{A0}')
}

/// "Use wildcards" search.
// wordcraft: crates/engine/src/cmd/find_pattern.rs:221 `wildcards`.
fn wildcards(query: &str) -> Result<(String, bool), WildcardError> {
    let chars: Vec<char> = query.chars().collect();
    let mut out = String::new();
    let mut spans = false;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        i += 1;
        match c {
            '?' => out.push_str(ANY),
            '*' => {
                out.push_str(ANY);
                out.push_str("*?");
            }
            '@' => out.push('+'),
            '<' => out.push_str(r"\b{start}"),
            '>' => out.push_str(r"\b{end}"),
            '(' | ')' => out.push(c),
            '{' => {
                let end = chars.get(i..).and_then(|r| r.iter().position(|c| *c == '}')).ok_or(WildcardError::UnclosedBrace)?;
                let body: String = chars.get(i..i + end).unwrap_or(&[]).iter().collect();
                out.push_str(&count(&body)?);
                i += end + 1;
            }
            '[' => {
                let end = chars.get(i..).and_then(|r| r.iter().position(|c| *c == ']')).ok_or(WildcardError::UnclosedBracket)?;
                out.push_str(&class(chars.get(i..i + end).unwrap_or(&[]))?);
                i += end + 1;
            }
            '\\' => match chars.get(i) {
                Some(d) if d.is_ascii_digit() => return Err(WildcardError::BackReference),
                Some(&n) => {
                    out.push_str(&lit(n));
                    i += 1;
                }
                None => out.push_str(r"\\"),
            },
            '^' => {
                let Some(&n) = chars.get(i) else {
                    out.push_str(r"\^");
                    continue;
                };
                if let Some(code) = find_code(n) {
                    spans |= matches!(n, 'p' | 'b');
                    out.push_str(code);
                    i += 1;
                } else if let Some((ch, used)) = numeric_code(&chars, i) {
                    spans |= ch == PARAGRAPH_MARK;
                    out.push_str(&lit(ch));
                    i += used;
                } else {
                    out.push_str(r"\^");
                }
            }
            c => out.push_str(&lit(c)),
        }
    }
    Ok((out, spans))
}

/// `{n}`, `{n,}`, `{n,m}` (and `{,m}`).
fn count(body: &str) -> Result<String, WildcardError> {
    let bad = || WildcardError::BadCount(body.to_owned());
    let num = |s: &str| -> Result<Option<u32>, WildcardError> {
        let s = s.trim();
        if s.is_empty() {
            return Ok(None);
        }
        let n: u32 = s.parse().map_err(|_| bad())?;
        if n > MAX_COUNT {
            return Err(WildcardError::CountTooLarge);
        }
        Ok(Some(n))
    };
    match body.split_once([',', ';']) {
        None => Ok(format!("{{{}}}", num(body)?.ok_or_else(bad)?)),
        Some((a, b)) => {
            let a = num(a)?.unwrap_or(0);
            match num(b)? {
                Some(b) if b < a => Err(bad()),
                Some(b) => Ok(format!("{{{a},{b}}}")),
                None => Ok(format!("{{{a},}}")),
            }
        }
    }
}

/// `[abc]`, `[a-z]`, `[!x]`: the characters inside are literal.
fn class(inner: &[char]) -> Result<String, WildcardError> {
    let (negated, inner) = match inner.split_first() {
        Some(('!', rest)) => (true, rest),
        _ => (false, inner),
    };
    if inner.is_empty() {
        return Err(WildcardError::EmptyClass);
    }
    let mut out = String::from(if negated { r"[^\r\x{1D}" } else { "[" });
    let mut i = 0;
    while let Some(&c) = inner.get(i) {
        let c = if c == '\\' && i + 1 < inner.len() {
            i += 1;
            inner.get(i).copied().unwrap_or(c)
        } else {
            c
        };
        i += 1;
        if inner.get(i) == Some(&'-')
            && let Some(&hi) = inner.get(i + 1)
        {
            if hi < c {
                return Err(WildcardError::ReversedRange { from: c, to: hi });
            }
            out.push_str(&format!("{}-{}", lit(c), lit(hi)));
            i += 2;
        } else {
            out.push_str(&lit(c));
        }
    }
    out.push(']');
    Ok(out)
}
