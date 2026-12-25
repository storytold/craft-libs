//! The crate's tokenizer ([`crate::Lexer`]) as the document reader takes its tokens: text and
//! attribute values decoded, element and attribute names in lower case.

use std::ops::Range;

use crate::entity::unescape_in;
use crate::{Token, unescape_attr};

/// Where [`Tok::Text`] has spaces and tabs written as character references (`&#32;`, `&#9;`): byte ranges, in
/// order. Unlike literal source white space they are kept, as Word keeps them on paste. They are told apart out of
/// band, so the text is exactly what the source says and no character of it can pass for a mark. Paragraph text is
/// what keeps them: titles and ruby still collapse referenced white space like any other.
pub(super) type Kept = Vec<Range<usize>>;

#[derive(Debug)]
pub(super) enum Tok {
    Text(String, Kept),
    Start { name: String, attrs: Vec<(String, String)>, self_close: bool },
    End(String),
}

pub(super) struct Lexer<'a> {
    inner: crate::Lexer<'a, 'static>,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(s: &'a str) -> Lexer<'a> {
        Lexer { inner: crate::Lexer::new(s) }
    }

    /// Where the next token starts.
    pub(super) fn pos(&self) -> usize {
        self.inner.pos()
    }

    /// Read again from `pos` (an earlier [`Lexer::pos`]).
    pub(super) fn set_pos(&mut self, pos: usize) {
        self.inner.set_pos(pos);
    }

    /// Skip past the end tag of raw text element `tag`; returns where that end tag starts (the
    /// end of the input when there is none).
    pub(super) fn skip_past_end_tag(&mut self, tag: &str) -> usize {
        let from = self.inner.pos();
        from + self.inner.raw_content(tag).len()
    }

    pub(super) fn next(&mut self) -> Option<Tok> {
        Some(match self.inner.next()? {
            Token::Text(t) => {
                let mut kept = Kept::new();
                let text = unescape_in(t, false, |at, c| {
                    if matches!(c, ' ' | '\t') {
                        match kept.last_mut() {
                            Some(last) if last.end == at => last.end += 1,
                            _ => kept.push(at..at + 1),
                        }
                    }
                });
                Tok::Text(text, kept)
            }
            Token::Start(tag) => Tok::Start {
                attrs: tag.attrs.iter().map(|(n, v)| (n.to_ascii_lowercase(), unescape_attr(v))).collect(),
                name: tag.name,
                self_close: tag.self_close,
            },
            Token::End(name) => Tok::End(name),
        })
    }
}
