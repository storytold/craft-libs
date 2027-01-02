//! A tolerant HTML tokenizer: text, start tags and end tags.
//!
//! It follows the general syntax of the HTML Living Standard closely enough for documents, mail
//! and clipboard fragments, and reads anything: a `<` that starts no tag is text, a tag or
//! comment that never ends runs to the end of the input. Comments, doctypes and processing
//! instructions never leave it.

use std::collections::HashMap;

use crate::entity::unescape_attr;

/// What a [`Lexer`] caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Most attributes kept per tag; the rest are read and dropped. Default 64.
    pub max_attrs: usize,
    /// Longest tag name kept, in bytes; a longer one is no real element and its name is empty.
    /// Default 64.
    pub max_tag_name: usize,
}

impl Limits {
    pub const DEFAULT: Limits = Limits { max_attrs: 64, max_tag_name: 64 };
}

impl Default for Limits {
    fn default() -> Limits {
        Limits::DEFAULT
    }
}

/// How a [`Lexer`] reads. Element names are lower case.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options<'o> {
    pub limits: Limits,
    /// Elements that never leave the lexer: the start tag, the content (raw text, not markup)
    /// and the end tag are skipped. For `script`, `style`, `title` and the like, when the caller
    /// has no use for them. A caller that wants a `style`'s text leaves it out of this list and
    /// calls [`Lexer::raw_content`] on its start tag.
    pub drop: &'o [&'o str],
    /// Elements whose content is text, not markup, and is given: after the start tag comes one
    /// [`Token::Text`] with everything up to the end tag. For `textarea`, `xmp`, `plaintext`.
    pub raw_text: &'o [&'o str],
}

/// A start tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag<'a> {
    /// Lower case; empty for a name longer than [`Limits::max_tag_name`].
    pub name: String,
    /// Names and values as written, in the order written.
    pub attrs: Vec<(&'a str, &'a str)>,
    /// The tag ends in `/>`.
    pub self_close: bool,
}

impl Tag<'_> {
    /// An attribute's value with character references decoded ([`unescape_attr`]); the first
    /// of a name wins, as in browsers. Names match in any letter case.
    pub fn attr(&self, name: &str) -> Option<String> {
        self.raw_attr(name).map(unescape_attr)
    }

    /// An attribute's value as written, character references and all.
    pub fn raw_attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| *v)
    }

    /// Whether the tag has the attribute, with or without a value.
    pub fn has(&self, name: &str) -> bool {
        self.attrs.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
    }

    /// Every attribute in the order written: the name as written, the value decoded.
    pub fn attributes(&self) -> impl Iterator<Item = (&str, String)> + '_ {
        self.attrs.iter().map(|(n, v)| (*n, unescape_attr(v)))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token<'a> {
    /// Character data as written: references are not decoded ([`crate::unescape`]).
    Text(&'a str),
    Start(Tag<'a>),
    /// An end tag's name, lower case (empty when longer than [`Limits::max_tag_name`]).
    End(String),
}

/// The tokenizer: an iterator of [`Token`]s over a string.
pub struct Lexer<'a, 'o> {
    src: &'a str,
    pos: usize,
    opts: Options<'o>,
    /// Set after the start tag of a raw-text element: its content comes next.
    raw: Option<RawText>,
    svg_scopes: Option<SvgContext>,
}

enum RawText {
    Configured(String),
    Rcdata(&'static str),
    RcdataEnd { name: &'static str, after: usize },
}

// These scopes are only used to distinguish HTML text elements from SVG elements.
// They do not build an element tree or assign namespaces to the returned tokens.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SvgScope {
    Svg,
    ForeignObject,
    Desc,
    Title,
    Math,
    MathText,
    AnnotationXml,
}

const SCOPE_KINDS: usize = 7;

impl SvgScope {
    fn named(name: &str) -> Option<Self> {
        match name {
            "svg" => Some(Self::Svg),
            "foreignobject" => Some(Self::ForeignObject),
            "desc" => Some(Self::Desc),
            "title" => Some(Self::Title),
            "math" => Some(Self::Math),
            "mi" | "mo" | "mn" | "ms" | "mtext" => Some(Self::MathText),
            "annotation-xml" => Some(Self::AnnotationXml),
            _ => None,
        }
    }

    /// Elements whose children are HTML, and that bound an end tag's search for a heading.
    fn is_integration_point(self) -> bool {
        !matches!(self, Self::Svg | Self::Math)
    }
}

/// HTML tags that leave SVG foreign content and are processed as HTML.
fn breaks_out_of_svg(name: &str, font_breakout: bool) -> bool {
    match name {
        "font" => font_breakout,
        "b" | "big" | "blockquote" | "body" | "br" | "center" | "code" | "dd" | "div" | "dl" | "dt" | "em" | "embed" | "h1" | "h2" | "h3" | "h4"
        | "h5" | "h6" | "head" | "hr" | "i" | "img" | "li" | "listing" | "menu" | "meta" | "nobr" | "ol" | "p" | "pre" | "ruby" | "s" | "small"
        | "span" | "strong" | "strike" | "sub" | "sup" | "table" | "tt" | "u" | "ul" | "var" => true,
        _ => false,
    }
}

/// HTML elements that have no end tag.
fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "basefont"
            | "bgsound"
            | "br"
            | "col"
            | "embed"
            | "frame"
            | "hr"
            | "img"
            | "input"
            | "keygen"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

#[derive(Default)]
struct SvgContext {
    stack: Vec<SvgScope>,
    // Indexed heights let a close compare matching HTML and SVG elements without scanning either stack.
    scope_heights: [Vec<usize>; SCOPE_KINDS],
    // HTML elements with the SVG stack height when they opened, including children of integration points.
    html: Vec<(String, usize)>,
    html_positions: HashMap<String, Vec<usize>>,
    // Ordinary SVG elements with the height of the named scope that contains them.
    foreign: Vec<(String, usize)>,
    // Open positions per name, so an unmatched close never scans the foreign elements.
    foreign_positions: HashMap<String, Vec<usize>>,
}

impl SvgContext {
    /// Whether the current element is in foreign content: SVG or MathML outside an integration point.
    fn in_foreign(&self) -> bool {
        matches!(self.stack.last(), Some(SvgScope::Svg | SvgScope::Math))
    }

    /// The scope a start tag opens, if any, given the foreign content it appears in.
    fn scope_for(&self, tag: &Tag<'_>) -> Option<SvgScope> {
        let scope = SvgScope::named(&tag.name)?;
        let top = self.stack.last().copied();
        match scope {
            SvgScope::Svg => match top {
                Some(SvgScope::Math) => self.directly_in("annotation-xml").then_some(scope),
                _ => Some(scope),
            },
            SvgScope::Math => (!self.in_foreign()).then_some(scope),
            SvgScope::ForeignObject | SvgScope::Desc | SvgScope::Title => (top == Some(SvgScope::Svg)).then_some(scope),
            SvgScope::MathText => (top == Some(SvgScope::Math)).then_some(scope),
            SvgScope::AnnotationXml => (top == Some(SvgScope::Math)
                && tag
                    .attr("encoding")
                    .is_some_and(|encoding| encoding.eq_ignore_ascii_case("text/html") || encoding.eq_ignore_ascii_case("application/xhtml+xml")))
            .then_some(scope),
        }
    }

    /// Whether the innermost open foreign element, with no HTML element after it, has this name.
    fn directly_in(&self, name: &str) -> bool {
        self.foreign.last().is_some_and(|(open, height)| open == name && *height == self.stack.len()) && !self.html_between(self.stack.len())
    }

    fn push(&mut self, scope: SvgScope) {
        self.stack.push(scope);
        self.scope_heights[scope as usize].push(self.stack.len());
    }

    fn pop(&mut self) -> Option<SvgScope> {
        let scope = self.stack.pop()?;
        self.scope_heights[scope as usize].pop();
        while self.foreign.last().is_some_and(|(_, height)| *height > self.stack.len()) {
            self.pop_foreign();
        }
        // HTML elements opened inside a scope that is gone are gone with it.
        while self.html.last().is_some_and(|(_, height)| *height > self.stack.len()) {
            self.pop_html();
        }
        Some(scope)
    }

    fn pop_html(&mut self) {
        let Some((name, _)) = self.html.pop() else { return };
        if let Some(positions) = self.html_positions.get_mut(&name) {
            positions.pop();
            if positions.is_empty() {
                self.html_positions.remove(&name);
            }
        }
    }

    fn open_html(&mut self, name: &str) {
        if name.is_empty() || matches!(name, "title" | "textarea") || is_void(name) {
            return;
        }
        self.html_positions.entry(name.to_owned()).or_default().push(self.html.len());
        self.html.push((name.to_owned(), self.stack.len()));
    }

    fn html_position(&self, name: &str) -> Option<(usize, usize)> {
        let &index = self.html_positions.get(name)?.last()?;
        self.html.get(index).map(|(_, height)| (index, *height))
    }

    /// Whether a real HTML element stops the foreign search at this height.
    fn html_between(&self, height: usize) -> bool {
        self.html.last().is_some_and(|(_, open_height)| *open_height >= height)
    }

    /// Close the HTML element and any SVG scopes that opened inside it.
    fn close_html(&mut self, index: usize, height: usize) {
        while self.html.len() > index {
            self.pop_html();
        }
        self.unwind_scopes(height);
    }

    fn unwind_scopes(&mut self, height: usize) {
        while self.stack.len() > height {
            let _ = self.pop();
        }
    }

    fn open_foreign(&mut self, name: &str) {
        if !name.is_empty() {
            self.foreign_positions.entry(name.to_owned()).or_default().push(self.foreign.len());
            self.foreign.push((name.to_owned(), self.stack.len()));
        }
    }

    fn pop_foreign(&mut self) {
        let Some((name, _)) = self.foreign.pop() else { return };
        if let Some(positions) = self.foreign_positions.get_mut(&name) {
            positions.pop();
            if positions.is_empty() {
                self.foreign_positions.remove(&name);
            }
        }
    }

    /// Close the nearest matching ordinary SVG element, within the current foreign ancestry.
    fn close_foreign(&mut self, name: &str) -> bool {
        let Some(&index) = self.foreign_positions.get(name).and_then(|positions| positions.last()) else { return false };
        let Some(&(_, height)) = self.foreign.get(index) else { return false };
        if self.html_between(height) {
            return false;
        }
        self.unwind_scopes(height);
        while self.foreign.len() > index {
            self.pop_foreign();
        }
        true
    }

    fn leave_foreign(&mut self) {
        while self.in_foreign() {
            let _ = self.pop();
        }
    }

    fn close_paragraph_after_breakout(&mut self) {
        let Some((index, height)) = self.html_position("p") else { return };
        // The retained integration point and intervening HTML button-scope elements
        // bound the paragraph search. An implied empty paragraph needs no tracking.
        if height == self.stack.len()
            && !["applet", "button", "caption", "html", "marquee", "object", "select", "table", "td", "template", "th"]
                .iter()
                .any(|name| self.html_position(name).is_some_and(|(open, _)| open > index))
        {
            self.close_html(index, height);
        }
    }

    /// The latest open heading, whatever its level, unless an integration point or an HTML
    /// scope boundary opened after it hides it from an end tag.
    fn heading_in_scope(&self) -> Option<(usize, usize)> {
        const BOUNDARIES: [&str; 9] = ["applet", "caption", "html", "marquee", "object", "table", "td", "template", "th"];
        let (index, height) =
            ["h1", "h2", "h3", "h4", "h5", "h6"].iter().filter_map(|name| self.html_position(name)).max_by_key(|(index, _)| *index)?;
        let hidden_by_scope = self.stack.iter().skip(height).any(|scope| scope.is_integration_point());
        let hidden_by_html = BOUNDARIES.iter().any(|name| self.html_position(name).is_some_and(|(open, _)| open > index));
        (!hidden_by_scope && !hidden_by_html).then_some((index, height))
    }

    fn close_element(&mut self, name: &str) {
        let html = self.html_position(name);
        if let Some(scope) = SvgScope::named(name) {
            // An HTML child of a named SVG scope can have the same tag name.
            // Close whichever matching element opened later.
            if let Some(&height) = self.scope_heights[scope as usize].last()
                && html.is_none_or(|(_, html_height)| html_height < height)
            {
                if !self.html_between(height) {
                    self.unwind_scopes(height - 1);
                }
                // An older same-name HTML element cannot close through this boundary either.
                return;
            }
        }
        if self.close_foreign(name) {
            return;
        }
        if let Some((index, height)) = html {
            self.close_html(index, height);
        } else if matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
            && let Some((index, height)) = self.heading_in_scope()
        {
            // An end tag of any heading level closes the open heading, and what opened inside it.
            self.close_html(index, height);
        }
    }
}

impl<'a> Lexer<'a, 'static> {
    /// A lexer with [`Options::default`]: nothing dropped, no raw-text elements.
    pub fn new(src: &'a str) -> Lexer<'a, 'static> {
        Lexer::with(src, Options::default())
    }
}

impl<'a, 'o> Lexer<'a, 'o> {
    pub fn with(src: &'a str, opts: Options<'o>) -> Lexer<'a, 'o> {
        Lexer { src, pos: 0, opts, raw: None, svg_scopes: None }
    }

    /// A sequential token stream that treats HTML `title` and `textarea` contents as text.
    ///
    /// Character references remain in the returned text. SVG `title` keeps its markup;
    /// children of SVG integration points are processed as HTML. Options for dropping
    /// elements and keeping raw text still apply. This is a token stream, not a tree builder.
    pub fn with_html_text(src: &'a str, opts: Options<'o>) -> impl Iterator<Item = Token<'a>> + use<'a, 'o> {
        Lexer { svg_scopes: Some(SvgContext::default()), ..Lexer::with(src, opts) }
    }

    /// How far into the input the tokens given so far go, in bytes.
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// Goes back (or forward) to `pos`, a byte offset an earlier [`Lexer::pos`] gave, to read
    /// from there again: for a reader that looked at a token and hands it back. An offset past the
    /// end, or inside a character, moves to the next character boundary.
    pub fn set_pos(&mut self, pos: usize) {
        let mut pos = pos.min(self.src.len());
        while !self.src.is_char_boundary(pos) {
            pos += 1;
        }
        self.pos = pos;
        self.raw = None;
    }

    /// The raw content of element `name`, whose start tag was the last token: everything up to
    /// its end tag (any letter case), or to the end of the input when it has none. The end tag
    /// is consumed. For `style` and `script`, whose content is not markup.
    pub fn raw_content(&mut self, name: &str) -> &'a str {
        self.raw = None;
        let b = self.bytes();
        let end = find_end_tag(b, self.pos, name).unwrap_or(b.len());
        let text = self.slice(self.pos, end);
        self.pos = find_byte(b, end, b'>').map_or(b.len(), |i| i + 1);
        text
    }

    fn bytes(&self) -> &'a [u8] {
        self.src.as_bytes()
    }

    fn slice(&self, start: usize, end: usize) -> &'a str {
        self.src.get(start..end).unwrap_or("")
    }

    /// A tag name in lower case; empty when it is too long to be a real element.
    fn tag_name(&self, raw: &str) -> String {
        if raw.len() > self.opts.limits.max_tag_name { String::new() } else { raw.to_ascii_lowercase() }
    }

    /// Whether the `<` at `i` starts a tag, a comment or a declaration (rather than being text).
    fn markup_at(&self, i: usize) -> bool {
        let b = self.bytes();
        match b.get(i + 1) {
            Some(c) if c.is_ascii_alphabetic() => true,
            Some(b'!' | b'?') => true,
            Some(b'/') => matches!(b.get(i + 2), Some(c) if c.is_ascii_alphabetic() || *c == b'>'),
            _ => false,
        }
    }

    /// The end of the text run that starts at `self.pos`: the next `<` that starts markup.
    fn text_end(&self) -> usize {
        let b = self.bytes();
        let mut i = self.pos + 1;
        loop {
            match find_byte(b, i, b'<') {
                Some(j) if self.markup_at(j) => return j,
                Some(j) => i = j + 1,
                None => return b.len(),
            }
        }
    }

    /// Skip a comment, doctype or processing instruction at `self.pos`.
    fn skip_declaration(&mut self) {
        let b = self.bytes();
        let end = if b.get(self.pos..self.pos + 4) == Some(b"<!--") {
            let body = self.pos + 4;
            if b.get(body) == Some(&b'>') {
                body + 1
            } else if b.get(body..body + 2) == Some(b"->") {
                body + 2
            } else {
                find_sub(b, body, b"-->").map_or(b.len(), |i| i + 3)
            }
        } else {
            find_byte(b, self.pos, b'>').map_or(b.len(), |i| i + 1)
        };
        self.pos = end.min(b.len());
    }

    /// What the comment at the reading position says, read past, or `None` when none is there.
    /// `<![if x]>` says `[if x]` as `<!--[if x]-->` does: HTML reads any `<!` that starts nothing
    /// else as a comment (HTML Living Standard §13.2.5.42).
    #[cfg(feature = "flow")]
    pub(crate) fn comment(&mut self) -> Option<&'a str> {
        // Nothing reads a processing instruction (§13.2.5.72); a comment can come right after one.
        while self.bytes().get(self.pos..self.pos + 2) == Some(b"<?") {
            self.skip_declaration();
        }
        let start = self.pos;
        if self.bytes().get(start..start + 2) != Some(b"<!") {
            return None;
        }
        self.skip_declaration();
        let text = self.slice(start + 2, self.pos);
        let text = text.strip_suffix('>').unwrap_or(text);
        Some(text.strip_prefix("--").and_then(|text| text.strip_suffix("--")).unwrap_or(text))
    }

    /// Read the end tag at `self.pos` (`</name ...>`).
    fn close_tag(&mut self) -> Option<Token<'a>> {
        let b = self.bytes();
        let start = self.pos + 2;
        let mut i = start;
        while let Some(c) = b.get(i) {
            if c.is_ascii_whitespace() || *c == b'/' || *c == b'>' {
                break;
            }
            i += 1;
        }
        let name = self.slice(start, i);
        self.pos = find_byte(b, i, b'>').map_or(b.len(), |j| j + 1);
        // `</>` is nothing at all.
        (!name.is_empty()).then(|| Token::End(self.tag_name(name)))
    }

    /// Read the start tag at `self.pos` (`<name attr=value ...>`).
    fn open_tag(&mut self) -> (Tag<'a>, bool) {
        let b = self.bytes();
        let start = self.pos + 1;
        let mut i = start;
        while let Some(c) = b.get(i) {
            if c.is_ascii_whitespace() || *c == b'/' || *c == b'>' {
                break;
            }
            i += 1;
        }
        let name = self.tag_name(self.slice(start, i));
        let mut attrs = Vec::new();
        let foreign_font = name == "font" && self.svg_scopes.as_ref().is_some_and(SvgContext::in_foreign);
        let mut font_breakout = false;
        let (end, self_close) = self
            .scan_attributes(i, |attr, value| {
                if foreign_font && ["color", "face", "size"].iter().any(|name| attr.eq_ignore_ascii_case(name)) {
                    font_breakout = true;
                }
                if attrs.len() < self.opts.limits.max_attrs {
                    attrs.push((attr, value));
                }
            })
            .unwrap_or((b.len(), false));
        self.pos = end;
        (Tag { name, attrs, self_close }, font_breakout)
    }

    /// Read to the end of the tag after its name, reporting attributes as written.
    /// Returns no end for a tag that runs to EOF.
    fn scan_attributes(&self, mut i: usize, mut attr: impl FnMut(&'a str, &'a str)) -> Option<(usize, bool)> {
        let b = self.bytes();
        let mut self_close = false;
        loop {
            while matches!(b.get(i), Some(c) if c.is_ascii_whitespace() || *c == b'/') {
                self_close = b.get(i) == Some(&b'/') && b.get(i + 1) == Some(&b'>');
                i += 1;
            }
            if *b.get(i)? == b'>' {
                return Some((i + 1, self_close));
            }
            // An attribute name runs to white space, `/`, `>` or `=`; a leading `=` is part of it.
            let name = i;
            i += 1;
            while let Some(c) = b.get(i) {
                if c.is_ascii_whitespace() || matches!(*c, b'/' | b'>' | b'=') {
                    break;
                }
                i += 1;
            }
            let (value, next) = self.attr_value(i);
            attr(self.slice(name, i), value);
            i = next;
        }
    }

    fn start_context(&mut self, tag: &Tag<'_>, font_breakout: bool, dropped: bool) -> Option<&'static str> {
        let scopes = self.svg_scopes.as_mut()?;
        let mut foreign = scopes.in_foreign();
        if foreign && breaks_out_of_svg(&tag.name, font_breakout) {
            scopes.leave_foreign();
            foreign = false;
        }
        if !dropped {
            let scope = scopes.scope_for(tag);
            if !foreign && scope.is_none() {
                scopes.open_html(&tag.name);
            } else if !tag.self_close {
                if let Some(scope) = scope {
                    scopes.push(scope);
                } else {
                    scopes.open_foreign(&tag.name);
                }
            }
        }
        if !foreign {
            match tag.name.as_str() {
                "title" => return Some("title"),
                "textarea" => return Some("textarea"),
                _ => {}
            }
        }
        None
    }

    fn end_context(&mut self, name: &str) {
        let Some(scopes) = self.svg_scopes.as_mut() else { return };
        if scopes.in_foreign() && matches!(name, "br" | "p") {
            scopes.leave_foreign();
            if name == "p" {
                scopes.close_paragraph_after_breakout();
            }
        } else {
            scopes.close_element(name);
        }
    }

    /// Start and end offsets of a complete, appropriately delimited HTML RCDATA closer.
    fn rcdata_end(&self, from: usize, name: &str) -> Option<(usize, usize)> {
        let start = find_end_tag(self.bytes(), from, name)?;
        let (after, _) = self.scan_attributes(start + 2 + name.len(), |_, _| {})?;
        Some((start, after))
    }

    fn read_raw(&mut self, raw: RawText) -> Option<Token<'a>> {
        let start = self.pos;
        match raw {
            RawText::Configured(name) => {
                self.pos = find_end_tag(self.bytes(), start, &name).unwrap_or(self.src.len());
            }
            RawText::Rcdata(name) => {
                if let Some((end, after)) = self.rcdata_end(start, name) {
                    if end == start {
                        self.pos = after;
                        return Some(Token::End(name.into()));
                    }
                    self.pos = end;
                    self.raw = Some(RawText::RcdataEnd { name, after });
                } else {
                    self.pos = self.src.len();
                }
            }
            RawText::RcdataEnd { name, after } => {
                self.pos = after;
                return Some(Token::End(name.into()));
            }
        }
        (self.pos > start).then(|| Token::Text(self.slice(start, self.pos)))
    }

    /// The value after an attribute name that ends at `i` (empty when it has none), and where
    /// reading goes on.
    fn attr_value(&self, i: usize) -> (&'a str, usize) {
        let b = self.bytes();
        let mut j = i;
        while matches!(b.get(j), Some(c) if c.is_ascii_whitespace()) {
            j += 1;
        }
        if b.get(j) != Some(&b'=') {
            return ("", j);
        }
        j += 1;
        while matches!(b.get(j), Some(c) if c.is_ascii_whitespace()) {
            j += 1;
        }
        match b.get(j) {
            Some(&q) if q == b'"' || q == b'\'' => {
                let end = find_byte(b, j + 1, q).unwrap_or(b.len());
                (self.slice(j + 1, end), (end + 1).min(b.len()))
            }
            _ => {
                let mut end = j;
                while let Some(c) = b.get(end) {
                    if c.is_ascii_whitespace() || *c == b'>' {
                        break;
                    }
                    end += 1;
                }
                (self.slice(j, end), end)
            }
        }
    }
}

impl<'a> Iterator for Lexer<'a, '_> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let b = self.bytes();
            if self.pos >= b.len() {
                return None;
            }
            if let Some(raw) = self.raw.take() {
                if let Some(token) = self.read_raw(raw) {
                    return Some(token);
                }
                continue;
            }
            if b.get(self.pos) != Some(&b'<') || !self.markup_at(self.pos) {
                let start = self.pos;
                self.pos = self.text_end();
                return Some(Token::Text(self.slice(start, self.pos)));
            }
            match b.get(self.pos + 1) {
                Some(b'!' | b'?') => self.skip_declaration(),
                Some(b'/') => {
                    if let Some(Token::End(name)) = self.close_tag() {
                        self.end_context(&name);
                        return Some(Token::End(name));
                    }
                }
                _ => {
                    let (tag, font_breakout) = self.open_tag();
                    let dropped = self.opts.drop.contains(&tag.name.as_str());
                    let rcdata = self.start_context(&tag, font_breakout, dropped);
                    if dropped {
                        if let Some(name) = rcdata {
                            self.pos = self.rcdata_end(self.pos, name).map_or(self.src.len(), |(_, after)| after);
                        } else {
                            self.raw_content(&tag.name);
                        }
                        continue;
                    }
                    if let Some(name) = rcdata {
                        self.raw = Some(RawText::Rcdata(name));
                    } else if self.opts.raw_text.contains(&tag.name.as_str()) {
                        self.raw = Some(RawText::Configured(tag.name.clone()));
                    }
                    return Some(Token::Start(tag));
                }
            }
        }
    }
}

fn find_byte(b: &[u8], from: usize, byte: u8) -> Option<usize> {
    b.get(from..)?.iter().position(|c| *c == byte).map(|i| i + from)
}

fn find_sub(b: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    b.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|i| i + from)
}

/// Where `</name` starts (any letter case, followed by white space, `/`, `>` or the end), at or after `from`.
fn find_end_tag(b: &[u8], from: usize, name: &str) -> Option<usize> {
    let mut i = from;
    while let Some(lt) = find_byte(b, i, b'<') {
        let after = lt + 2 + name.len();
        let named = b.get(lt + 1) == Some(&b'/') && b.get(lt + 2..after).is_some_and(|n| n.eq_ignore_ascii_case(name.as_bytes()));
        if named && b.get(after).is_none_or(|c| c.is_ascii_whitespace() || matches!(*c, b'/' | b'>')) {
            return Some(lt);
        }
        i = lt + 1;
    }
    None
}

#[cfg(test)]
mod tests;
