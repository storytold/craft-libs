//! The crate's tokenizer ([`crate::Lexer`]) as the document reader takes its tokens: text and
//! attribute values decoded, element and attribute names in lower case.

use crate::entity::reference;
use crate::{Token, unescape_attr};

#[derive(Debug)]
pub(super) enum Tok {
    Text(String),
    /// A run of space or tab characters written as character references (`&#32;`, `&#x20;`,
    /// `&#9;`). Unlike literal source white space, which collapses like browser indentation, these
    /// keep every character so pasted tabs and spacing match Word.
    Spaced(String),
    Start {
        name: String,
        attrs: Vec<(String, String)>,
        self_close: bool,
    },
    End(String),
}

pub(super) struct Lexer<'a> {
    inner: crate::Lexer<'a, 'static>,
    /// Remaining tokens split out of the current text node, stored in reverse for `pop()`.
    pending: Vec<Tok>,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(s: &'a str) -> Lexer<'a> {
        Lexer { inner: crate::Lexer::new(s), pending: Vec::new() }
    }

    /// Where the next token starts.
    pub(super) fn pos(&self) -> usize {
        self.inner.pos()
    }

    /// Read again from `pos` (an earlier [`Lexer::pos`]).
    pub(super) fn set_pos(&mut self, pos: usize) {
        self.inner.set_pos(pos);
        self.pending.clear();
    }

    /// Skip past the end tag of raw text element `tag`; returns where that end tag starts (the
    /// end of the input when there is none).
    pub(super) fn skip_past_end_tag(&mut self, tag: &str) -> usize {
        let from = self.inner.pos();
        from + self.inner.raw_content(tag).len()
    }

    /// Split a raw text node into [`Tok::Text`] (all other text and decoded references) and
    /// [`Tok::Spaced`] (runs of `' '` / `'\t'` produced by character references).
    fn text_tokens(raw: &str) -> Vec<Tok> {
        let mut out = Vec::new();
        let mut plain = String::with_capacity(raw.len());
        let mut spaced = String::new();
        let mut rest = raw;
        while let Some(k) = rest.find('&') {
            let prefix = rest.get(..k).unwrap_or("");
            if !prefix.is_empty() && !spaced.is_empty() {
                out.push(Tok::Spaced(std::mem::take(&mut spaced)));
            }
            plain.push_str(prefix);
            let after = rest.get(k + 1..).unwrap_or("");
            match reference(after, false) {
                Some((c @ (' ' | '\t'), e)) => {
                    if !plain.is_empty() {
                        out.push(Tok::Text(std::mem::take(&mut plain)));
                    }
                    spaced.push(c);
                    rest = after.get(e..).unwrap_or("");
                }
                Some((c, e)) => {
                    if !spaced.is_empty() {
                        out.push(Tok::Spaced(std::mem::take(&mut spaced)));
                    }
                    plain.push(c);
                    rest = after.get(e..).unwrap_or("");
                }
                None => {
                    if !spaced.is_empty() {
                        out.push(Tok::Spaced(std::mem::take(&mut spaced)));
                    }
                    plain.push('&');
                    rest = after;
                }
            }
        }
        if !rest.is_empty() && !spaced.is_empty() {
            out.push(Tok::Spaced(std::mem::take(&mut spaced)));
        }
        plain.push_str(rest);
        if !spaced.is_empty() {
            out.push(Tok::Spaced(spaced));
        }
        if !plain.is_empty() {
            out.push(Tok::Text(plain));
        }
        out
    }

    pub(super) fn next(&mut self) -> Option<Tok> {
        if let Some(tok) = self.pending.pop() {
            return Some(tok);
        }
        Some(match self.inner.next()? {
            Token::Text(t) => {
                if !t.contains('&') {
                    return Some(Tok::Text(t.to_string()));
                }
                let mut tokens = Self::text_tokens(t);
                tokens.reverse();
                let first = tokens.pop()?;
                self.pending = tokens;
                first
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
