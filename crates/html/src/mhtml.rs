//! Resolve references in an HTML root to attachments already in a MIME web archive.
//!
//! The base applies to relative references (RFC 2557 §5). HTML supplies the first
//! eligible `base[href]`. The HTML and MIME root selection and decoding belong to
//! the caller.

use craft_mime::{Part, Resources};

use crate::{Lexer, Options, Token};

/// Looks up HTML resource references in a MIME archive without fetching anything.
pub struct AttachmentResolver<'a> {
    resources: Resources<'a>,
    base: String,
    alternate: Option<String>,
}

impl<'a> AttachmentResolver<'a> {
    /// Index the whole MIME archive and choose a base for the decoded HTML root.
    ///
    /// `mime_location` is that HTML part's Content-Location, or an empty string
    /// when absent. It remains the base if the HTML supplies no usable base.
    pub fn new(archive: &'a Part, html: &str, mime_location: &str) -> Self {
        let (base, alternate) = html_base_location(html, mime_location).unwrap_or_else(|| (mime_location.to_owned(), None));
        Self { resources: Resources::of(archive), base, alternate }
    }

    /// Find an attached part by Content-ID, literal location, or location relative
    /// to the selected base. A normalized alternate base is tried last.
    pub fn find(&self, reference: &str) -> Option<&'a Part> {
        self.resources.find(reference, &self.base).or_else(|| self.alternate.as_ref().and_then(|base| self.resources.find(reference, base)))
    }
}

// Read metadata through the start of the body, stopping at the first body content.
fn html_base_href(html: &str) -> Option<String> {
    let options = Options {
        drop: &["script", "style", "title", "noscript", "noframes"],
        raw_text: &["textarea", "xmp", "iframe", "noembed"],
        ..Options::default()
    };
    let mut templates = 0;
    for token in Lexer::with(html.trim_start_matches('\u{feff}'), options) {
        match token {
            // Plaintext consumes the rest of the document, even inside a template.
            Token::Start(tag) if tag.name == "plaintext" => break,
            Token::Start(tag) if tag.name == "template" => templates += 1,
            Token::End(name) if templates > 0 && name == "template" => templates -= 1,
            _ if templates > 0 => (),
            Token::Start(tag) if tag.name == "base" => {
                if let Some(href) = tag.attr("href") {
                    return Some(href);
                }
            }
            Token::Start(tag) if matches!(tag.name.as_str(), "html" | "head" | "body" | "meta" | "link") => (),
            Token::End(name) if name == "head" => (),
            Token::Text(text) if text.trim().is_empty() => (),
            _ => break,
        }
    }
    None
}

// Backslashes in the authority or path are separators for special URL schemes.
fn slash_separated_location(location: &str) -> Option<String> {
    let (path, suffix) = location.split_at(location.find(['?', '#']).unwrap_or(location.len()));
    path.contains('\\').then(|| path.replace('\\', "/") + suffix)
}

fn html_base_location(html: &str, mime_location: &str) -> Option<(String, Option<String>)> {
    let href = html_base_href(html)?;
    // HTML URL preprocessing removes internal ASCII tabs and line endings.
    let href = href.trim().replace(['\t', '\n', '\r'], "");
    if href.is_empty() {
        return None;
    }
    let (parsed, relative) = match url::Url::parse(&href) {
        Ok(absolute) => (absolute, false),
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            // Content-Location may itself be relative or absent. Use a placeholder only for validation.
            let base = url::Url::parse(mime_location).or_else(|_| url::Url::parse("https://mhtml.invalid/")).ok()?;
            (base.join(&href).ok()?, true)
        }
        Err(_) => return None,
    };
    if matches!(parsed.scheme(), "javascript" | "data") {
        return None;
    }
    // Keep an absolute archive base's original spelling first. For a relative special URL,
    // resolve its backslash path as separators before looking up any attachment.
    let location = craft_mime::resolve_location(mime_location, &href);
    let scheme = location.split_once(':').map_or("", |(scheme, _)| scheme);
    let alternate = if ["ftp", "file", "http", "https", "ws", "wss"].iter().any(|special| scheme.eq_ignore_ascii_case(special)) {
        let mime_slashes = slash_separated_location(mime_location);
        let href_slashes = slash_separated_location(&href);
        let normalized = (mime_slashes.is_some() || href_slashes.is_some())
            .then(|| craft_mime::resolve_location(mime_slashes.as_deref().unwrap_or(mime_location), href_slashes.as_deref().unwrap_or(&href)));
        if relative && href_slashes.is_some() {
            return normalized.map(|base| (base, None));
        }
        normalized
    } else {
        None
    };
    Some((location, alternate))
}

#[cfg(test)]
mod tests;
