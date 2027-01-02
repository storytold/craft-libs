//! The functions and the closure of a `proptest!`, whose parameters, such as `v in 0..9`, are no Rust signature.

use std::ops::Range;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::parse::ParseStream;
use syn::{Block, Expr, Macro, Pat, Token, Type};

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
    /// The patterns of its parameters. Empty when the parameters do not parse.
    pub(super) parameters: Vec<Pat>,
    /// Whether it has `#[should_panic]`.
    pub(super) must_panic: bool,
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
    let (mut patterns, mut must_panic) = (None, false);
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
            } else if !tokens[at + 1..end].iter().any(|attribute| is_named(attribute, "doc")) {
                start.get_or_insert(span);
                must_panic |= tokens[at + 1..end].iter().any(|attribute| is_named(attribute, "should_panic"));
            }
            at = end;
            continue;
        }
        at += 1;
        let first = *signature.get_or_insert(span);
        if matches!(token, TokenTree::Ident(word) if word == "fn") {
            keyword.get_or_insert(span);
        }
        if let (TokenTree::Group(group), Some(keyword_span)) = (token, keyword) {
            match group.delimiter() {
                Delimiter::Parenthesis => {
                    patterns.get_or_insert_with(|| syn::parse::Parser::parse2(parameters, group.stream()).unwrap_or_default());
                }
                Delimiter::Brace => {
                    let lines = FunctionLines::between(start.unwrap_or(first), first, keyword_span, group.span_close());
                    let block = syn::parse2(token.clone().into()).ok();
                    let parameters = patterns.take().unwrap_or_default();
                    let must_panic = std::mem::take(&mut must_panic);
                    parts.push(part(unread..at, Some(Property { lines, block, parameters, must_panic })));
                    unread = at;
                    (start, signature, keyword) = (None, None, None);
                }
                _ => {}
            }
        }
    }
    parts.push(part(unread..tokens.len(), None));
    parts
}

/// The patterns and the block of a property that a function gives `proptest!` as a closure, such as `|(v in 0..9)| { .. }`.
/// A configuration can be before it. `None` for functions, and for a closure with no block.
pub(super) fn closure(body: TokenStream) -> Option<(Vec<Pat>, Block)> {
    let tokens: Vec<TokenTree> = body.into_iter().collect();
    let [.., TokenTree::Punct(open), TokenTree::Group(inputs), TokenTree::Punct(close), block @ TokenTree::Group(_)] = tokens.as_slice() else {
        return None;
    };
    if open.as_char() != '|' || close.as_char() != '|' {
        return None;
    }
    let block = syn::parse2(block.clone().into()).ok()?;
    Some((syn::parse::Parser::parse2(parameters, inputs.stream()).unwrap_or_default(), block))
}

/// Reads the parameters of a property, such as `v in 0..9` and `v: u8`, and keeps their patterns.
fn parameters(input: ParseStream<'_>) -> syn::Result<Vec<Pat>> {
    let mut patterns = Vec::new();
    while !input.is_empty() {
        patterns.push(input.call(Pat::parse_single)?);
        if input.peek(Token![in]) {
            input.parse::<Token![in]>()?;
            input.parse::<Expr>()?;
        } else {
            input.parse::<Token![:]>()?;
            input.parse::<Type>()?;
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(patterns)
}

/// Whether the brackets of an attribute hold the one of this name. A doc comment is a `doc`.
fn is_named(attribute: &TokenTree, name: &str) -> bool {
    let TokenTree::Group(group) = attribute else { return false };
    matches!(group.stream().into_iter().next(), Some(TokenTree::Ident(first)) if first == name)
}
