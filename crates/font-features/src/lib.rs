#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

//! Text interchange for directly editable OpenType layout rules.
//!
//! This codec covers feature blocks with named single and ligature substitutions, inline
//! alternates, reverse substitutions with one neighboring glyph per side, and compact
//! pair adjustments. It supports direct single and alternate substitutions in `aalt`
//! and preserves empty `aalt` blocks. It rejects `size` blocks, feature references,
//! and include directives.
//!
//! Syntax follows the [OpenType Feature File Specification](https://adobe-type-tools.github.io/afdko/OpenTypeFeatureFileSpecification.html).

use std::fmt::{self, Write as _};

const MAX_BYTES: usize = 2 * 1024 * 1024;

/// A position in UTF-8 source, with one-based line and character column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Location {
    pub line: usize,
    pub column: usize,
}

/// A four-character bare OpenType feature tag, with letters or digits after its initial letter.
/// The default script and language keywords `DFLT` and `dflt` are reserved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tag([u8; 4]);

impl Tag {
    pub fn new(text: &str) -> Option<Self> {
        let bytes: [u8; 4] = text.as_bytes().try_into().ok()?;
        (bytes[0].is_ascii_alphabetic()
            && bytes.iter().all(u8::is_ascii_alphanumeric)
            && !matches!(text, "DFLT" | "dflt")
            && (text == "mark" || !keyword(text)))
        .then_some(Self(bytes))
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            f.write_char(char::from(byte))?;
        }
        Ok(())
    }
}

/// A production or development glyph name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name(String);

impl Name {
    pub fn new(text: &str) -> Option<Self> {
        if text == ".notdef"
            || (text.len() <= 63
                && text.bytes().next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._*+-:^|~".contains(&b)))
        {
            Some(Self(text.to_owned()))
        } else {
            None
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A feature rule with explicit glyph names.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rule {
    Substitute { input: Vec<Name>, output: Name },
    Alternates { input: Name, outputs: Vec<Name> },
    Reverse { before: Name, input: Name, after: Name, output: Name },
    Pair { left: Name, right: Name, adjustment: i16 },
}

/// A rule and its original source position, if read from a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub rule: Rule,
    pub location: Option<Location>,
}

/// An ordered feature block. Blocks with the same tag are retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feature {
    pub tag: Tag,
    pub statements: Vec<Statement>,
}

/// The first malformed or unsupported construct, with its source position when available.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Error {
    pub location: Option<Location>,
    pub message: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(at) = self.location {
            write!(f, "{}:{} ", at.line, at.column)?;
        }
        f.write_str(self.message)
    }
}

impl std::error::Error for Error {}

/// Reads a feature file of at most 2 MiB, with an optional leading BOM and default
/// `languagesystem DFLT dflt;` declaration before the feature blocks.
/// Rejects unsupported statements atomically.
pub fn read(source: &str) -> Result<Vec<Feature>, Error> {
    check_size(source.len())?;
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut reader = Reader { source, location: Location { line: 1, column: 1 }, after_cr: false };
    let mut features = Vec::new();
    let mut declared_default = false;
    while let Some(token) = reader.next() {
        match token.text {
            "languagesystem" if features.is_empty() && !declared_default => {
                reader.expect("DFLT", "Only the default DFLT dflt language system is supported.")?;
                reader.expect("dflt", "Only the default DFLT dflt language system is supported.")?;
                reader.expect(";", "Expected a semicolon after the language system.")?;
                declared_default = true;
            }
            "feature" => features.push(reader.feature()?),
            _ => return Err(at(token.location, "Expected a feature block. This top-level statement is unsupported.")),
        }
    }
    Ok(features)
}

/// Writes the feature blocks in order, up to 2 MiB.
pub fn write(features: &[Feature]) -> Result<String, Error> {
    let mut text = String::new();
    for Feature { tag, statements } in features {
        check_block_tag(*tag, None)?;
        emit(&mut text, format_args!("feature {tag} {{\n"))?;
        for statement in statements {
            check_block_rule(*tag, &statement.rule, statement.location)?;
            match &statement.rule {
                Rule::Substitute { input, output } => {
                    if input.is_empty() {
                        return Err(Error { location: statement.location, message: "A substitution needs at least one input glyph." });
                    }
                    emit(&mut text, format_args!("    sub"))?;
                    write_names(&mut text, input)?;
                    emit(&mut text, format_args!(" by \\{};\n", output.as_str()))?;
                }
                Rule::Alternates { input, outputs } => {
                    if outputs.is_empty() {
                        return Err(Error { location: statement.location, message: "An alternate list needs at least one glyph." });
                    }
                    emit(&mut text, format_args!("    sub \\{} from [", input.as_str()))?;
                    write_names(&mut text, outputs)?;
                    emit(&mut text, format_args!(" ];\n"))?;
                }
                Rule::Reverse { before, input, after, output } => emit(
                    &mut text,
                    format_args!("    rsub \\{} \\{}' \\{} by \\{};\n", before.as_str(), input.as_str(), after.as_str(), output.as_str()),
                )?,
                Rule::Pair { left, right, adjustment } => {
                    emit(&mut text, format_args!("    pos \\{} \\{} {adjustment};\n", left.as_str(), right.as_str()))?;
                }
            }
        }
        emit(&mut text, format_args!("}} {tag};\n"))?;
    }
    Ok(text)
}

fn check_block_tag(tag: Tag, location: Option<Location>) -> Result<(), Error> {
    if tag == Tag(*b"size") {
        return Err(Error { location, message: "The size feature requires optical size parameters and is unsupported." });
    }
    Ok(())
}

fn check_block_rule(tag: Tag, rule: &Rule, location: Option<Location>) -> Result<(), Error> {
    if tag == Tag(*b"aalt") {
        match rule {
            Rule::Substitute { input, .. } if input.len() == 1 => (),
            Rule::Alternates { .. } => (),
            _ => return Err(Error { location, message: "The aalt feature only supports single substitutions and alternates." }),
        }
    }
    Ok(())
}

fn check_size(bytes: usize) -> Result<(), Error> {
    if bytes > MAX_BYTES { Err(Error { location: None, message: "The feature file is larger than 2 MiB." }) } else { Ok(()) }
}

fn emit(target: &mut String, args: fmt::Arguments<'_>) -> Result<(), Error> {
    target.write_fmt(args).map_err(|_| Error { location: None, message: "Could not write the feature file." })?;
    check_size(target.len())
}

fn write_names(target: &mut String, names: &[Name]) -> Result<(), Error> {
    for name in names {
        // A leading escape keeps a glyph named like a keyword unambiguous.
        emit(target, format_args!(" \\{}", name.as_str()))?;
    }
    Ok(())
}

struct Token<'a> {
    text: &'a str,
    location: Location,
}

struct Reader<'a> {
    source: &'a str,
    location: Location,
    after_cr: bool,
}

fn punctuation(ch: char) -> bool {
    matches!(ch, '{' | '}' | '[' | ']' | '\'' | ';' | '(' | ')' | '<' | '>')
}

/// The globally reserved words in the feature-file specification, section 2.c.
fn keyword(text: &str) -> bool {
    matches!(
        text,
        "anchor"
            | "anchorDef"
            | "anon"
            | "anonymous"
            | "by"
            | "contourpoint"
            | "cursive"
            | "device"
            | "enum"
            | "enumerate"
            | "exclude_dflt"
            | "feature"
            | "from"
            | "ignore"
            | "IgnoreBaseGlyphs"
            | "IgnoreLigatures"
            | "IgnoreMarks"
            | "include"
            | "include_dflt"
            | "language"
            | "languagesystem"
            | "locationDef"
            | "lookup"
            | "lookupflag"
            | "mark"
            | "MarkAttachmentType"
            | "markClass"
            | "nameid"
            | "NULL"
            | "parameters"
            | "pos"
            | "position"
            | "required"
            | "reversesub"
            | "RightToLeft"
            | "rsub"
            | "script"
            | "sub"
            | "substitute"
            | "subtable"
            | "table"
            | "useExtension"
            | "UseMarkFilteringSet"
            | "valueRecordDef"
            | "excludeDFLT"
            | "includeDFLT"
    )
}

/// A compact value record uses a signed decimal without leading zeroes (sections 2.e.i–ii and 2.e.iv).
fn metric(text: &str) -> Option<i16> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.len() > 1 && digits.starts_with('0') { None } else { text.parse().ok() }
}

fn at(location: Location, message: &'static str) -> Error {
    Error { location: Some(location), message }
}

impl<'a> Reader<'a> {
    fn next(&mut self) -> Option<Token<'a>> {
        let rest = loop {
            let trimmed = self.source.trim_start_matches(char::is_whitespace);
            self.advance(self.source.len() - trimmed.len());
            if !trimmed.starts_with('#') {
                break trimmed;
            }
            self.advance(trimmed.find(['\r', '\n']).unwrap_or(trimmed.len()));
        };
        let first = rest.chars().next()?;
        let len = if punctuation(first) {
            first.len_utf8()
        } else {
            rest.find(|ch: char| punctuation(ch) || ch == '#' || ch.is_whitespace()).unwrap_or(rest.len())
        };
        let location = self.location;
        self.advance(len);
        Some(Token { text: rest.get(..len)?, location })
    }

    fn advance(&mut self, len: usize) {
        let (head, tail) = self.source.split_at(len);
        self.source = tail;
        for ch in head.chars() {
            match ch {
                '\r' | '\n' if ch == '\r' || !self.after_cr => {
                    self.location.line += 1;
                    self.location.column = 1;
                }
                '\n' => (),
                _ => self.location.column += 1,
            }
            self.after_cr = ch == '\r';
        }
    }

    fn token(&mut self, message: &'static str) -> Result<Token<'a>, Error> {
        self.next().ok_or_else(|| at(self.location, message))
    }

    fn expect(&mut self, expected: &str, message: &'static str) -> Result<(), Error> {
        let token = self.token(message)?;
        if token.text == expected { Ok(()) } else { Err(at(token.location, message)) }
    }

    fn name_token(token: Token<'a>) -> Result<Name, Error> {
        let name = match token.text.strip_prefix('\\') {
            Some(name) => name,
            None if token.text == "NULL" => return Err(at(token.location, "Glyph deletion is unsupported.")),
            None if keyword(token.text) => return Err(at(token.location, "Escape a keyword when using it as a glyph name.")),
            None => token.text,
        };
        Name::new(name).ok_or_else(|| at(token.location, "Expected a glyph name. Only explicit glyph names are supported here."))
    }

    fn name(&mut self) -> Result<Name, Error> {
        let token = self.token("Expected a glyph name.")?;
        Self::name_token(token)
    }

    fn feature(&mut self) -> Result<Feature, Error> {
        let token = self.token("Expected an OpenType feature tag.")?;
        let tag = Tag::new(token.text).ok_or_else(|| at(token.location, "Expected a four-character bare OpenType feature tag."))?;
        check_block_tag(tag, Some(token.location))?;
        self.expect("{", "Expected an opening brace after the feature tag.")?;
        let mut statements = Vec::new();
        loop {
            let token = self.token("Expected a feature statement or closing brace.")?;
            if token.text == "}" {
                break;
            }
            let rule = match token.text {
                "sub" | "substitute" => self.substitution()?,
                "rsub" | "reversesub" => self.reverse()?,
                "pos" | "position" => self.pair()?,
                _ => return Err(at(token.location, "Unsupported feature statement.")),
            };
            self.expect(";", "Expected a semicolon after the rule. Only explicit editable glyph rules are supported.")?;
            check_block_rule(tag, &rule, Some(token.location))?;
            statements.push(Statement { rule, location: Some(token.location) });
        }
        self.expect(token.text, "The closing feature tag does not match the opening tag.")?;
        self.expect(";", "Expected a semicolon after the feature block.")?;
        Ok(Feature { tag, statements })
    }

    fn substitution(&mut self) -> Result<Rule, Error> {
        let mut input = vec![self.name()?];
        loop {
            let token = self.token("Expected 'by' or 'from' in the substitution.")?;
            match token.text {
                "by" => return Ok(Rule::Substitute { input, output: self.name()? }),
                "from" => {
                    let [input] = input.try_into().map_err(|_| at(token.location, "An alternate rule needs one input glyph."))?;
                    return self.alternates(input);
                }
                _ => input.push(Self::name_token(token)?),
            }
        }
    }

    fn alternates(&mut self, input: Name) -> Result<Rule, Error> {
        self.expect("[", "An alternate rule needs an inline glyph list.")?;
        let mut outputs = Vec::new();
        loop {
            let token = self.token("Expected an alternate glyph or closing bracket.")?;
            if token.text == "]" {
                return if outputs.is_empty() {
                    Err(at(token.location, "An alternate list needs at least one glyph."))
                } else {
                    Ok(Rule::Alternates { input, outputs })
                };
            }
            if token.text.contains('-') && !token.text.starts_with('\\') {
                return Err(at(token.location, "Glyph ranges in alternate lists are unsupported."));
            }
            outputs.push(Self::name_token(token)?);
        }
    }

    fn reverse(&mut self) -> Result<Rule, Error> {
        let before = self.name()?;
        let input = self.name()?;
        self.expect("'", "Mark the input glyph in a reverse substitution.")?;
        let after = self.name()?;
        self.expect("by", "A reverse substitution needs exactly one glyph on each side of its input.")?;
        Ok(Rule::Reverse { before, input, after, output: self.name()? })
    }

    fn pair(&mut self) -> Result<Rule, Error> {
        let token = self.token("Expected a glyph name.")?;
        if matches!(token.text, "base" | "ligature") {
            return Err(at(token.location, "Attachment positioning is unsupported."));
        }
        let left = Self::name_token(token)?;
        let right = self.name()?;
        let token = self.token("Expected an integer pair adjustment.")?;
        let adjustment = metric(token.text).ok_or_else(|| at(token.location, "Expected a 16-bit decimal adjustment without leading zeros."))?;
        Ok(Rule::Pair { left, right, adjustment })
    }
}

#[cfg(test)]
mod tests;
