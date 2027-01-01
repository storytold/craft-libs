//! The functions of a `proptest!`, whose parameters, such as `v in 0..9`, are no Rust signature.

use std::ops::Range;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::{Block, Macro};

use crate::time_bounds::FunctionLines;

/// A part of the body of a `proptest!`: an attribute of the macro itself, such as `#![proptest_config(..)]`, a function,
/// or what follows the last one.
pub(super) struct Part {
    pub(super) tokens: TokenStream,
    /// The function that the tokens end with.
    pub(super) property: Option<Property>,
}

/// A function of a `proptest!`.
pub(super) struct Property {
    /// Its lines, for a marker above it.
    pub(super) lines: FunctionLines,
    /// `None` when its body does not parse.
    pub(super) block: Option<Block>,
}

/// Whether a macro is a `proptest!`. Its functions are tests, as one with `#[test]` is anywhere.
pub(super) fn is_proptest(mac: &Macro) -> bool {
    mac.path.segments.last().is_some_and(|s| s.ident == "proptest")
}

/// The parts of the body of a `proptest!`, in order.
pub(super) fn parts(body: TokenStream) -> Vec<Part> {
    let tokens: Vec<TokenTree> = body.into_iter().collect();
    let is = |at: usize, punct: char| matches!(tokens.get(at), Some(TokenTree::Punct(p)) if p.as_char() == punct);
    let part = |range: Range<usize>, property: Option<Property>| Part { tokens: tokens[range].iter().cloned().collect(), property };
    let mut parts = Vec::new();
    // The first token of the function after its doc comments, the first one after its attributes, and its `fn`.
    let (mut start, mut signature, mut keyword) = (None, None, None);
    // The first token that no part has, and the current one.
    let (mut unread, mut at) = (0, 0);
    while let Some(token) = tokens.get(at) {
        let span = token.span();
        if is(at, '#') {
            let inner = is(at + 1, '!');
            let end = (at + 2 + usize::from(inner)).min(tokens.len());
            if inner {
                parts.push(part(unread..end, None));
                unread = end;
            } else if !tokens[at + 1..end].iter().any(is_doc) {
                start.get_or_insert(span);
            }
            at = end;
            continue;
        }
        at += 1;
        let first = *signature.get_or_insert(span);
        if matches!(token, TokenTree::Ident(word) if word == "fn") {
            keyword.get_or_insert(span);
        }
        if let (TokenTree::Group(group), Some(keyword_span)) = (token, keyword)
            && group.delimiter() == Delimiter::Brace
        {
            let lines = FunctionLines::between(start.unwrap_or(first), first, keyword_span, group.span_close());
            let block = syn::parse2(token.clone().into()).ok();
            parts.push(part(unread..at, Some(Property { lines, block })));
            unread = at;
            (start, signature, keyword) = (None, None, None);
        }
    }
    parts.push(part(unread..tokens.len(), None));
    parts
}

/// Whether the brackets of an attribute hold a doc comment.
fn is_doc(attribute: &TokenTree) -> bool {
    let TokenTree::Group(group) = attribute else { return false };
    matches!(group.stream().into_iter().next(), Some(TokenTree::Ident(name)) if name == "doc")
}
