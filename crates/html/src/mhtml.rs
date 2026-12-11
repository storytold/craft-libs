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
    bases: BaseLocations,
}

struct BaseLocations {
    primary: String,
    alternates: [Option<String>; 2],
}

impl<'a> AttachmentResolver<'a> {
    /// Index the whole MIME archive and choose a base for the decoded HTML root.
    ///
    /// `mime_location` is that HTML part's Content-Location, or an empty string
    /// when absent. It remains the base if the HTML supplies no usable base.
    pub fn new(archive: &'a Part, html: &str, mime_location: &str) -> Self {
        let bases =
            html_base_location(html, mime_location).unwrap_or_else(|| BaseLocations { primary: mime_location.to_owned(), alternates: [None, None] });
        Self { resources: Resources::of(archive), bases }
    }

    /// Find an attached part by Content-ID, literal location, or location relative
    /// to the selected base. Alternate spellings of the base are tried last.
    pub fn find(&self, reference: &str) -> Option<&'a Part> {
        self.resources
            .find(reference, &self.bases.primary)
            .or_else(|| self.bases.alternates.iter().flatten().find_map(|base| self.resources.find(reference, base)))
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
            Token::Start(tag) if matches!(tag.name.as_str(), "html" | "head" | "body" | "meta" | "link" | "basefont" | "bgsound") => (),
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

// Escape only path spaces in the archive's own relative spelling. URL serialization
// against a synthetic origin could add an authority or turn a relative path into a rooted one.
fn escaped_archive_base(location: &str) -> Option<String> {
    let (head, suffix) = location.split_at(location.find(['?', '#']).unwrap_or(location.len()));
    if head.split('/').next().is_some_and(|first| first.contains(':')) {
        return None;
    }
    let path_start = head.strip_prefix("//").map_or(0, |rest| 2 + rest.find('/').unwrap_or(rest.len()));
    let (prefix, path) = head.split_at(path_start);
    path.contains(' ').then(|| format!("{prefix}{}{suffix}", path.replace(' ', "%20")))
}

fn html_base_location(html: &str, mime_location: &str) -> Option<BaseLocations> {
    let href = html_base_href(html)?;
    // HTML URL preprocessing removes internal ASCII tabs and line endings.
    let href = href.trim().replace(['\t', '\n', '\r'], "");
    if href.is_empty() {
        return None;
    }
    let (parsed, relative, real_url) = match url::Url::parse(&href) {
        Ok(absolute) => (absolute, false, true),
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            // Content-Location may itself be relative or absent. Use a placeholder only for validation.
            match url::Url::parse(mime_location) {
                Ok(base) => (base.join(&href).ok()?, true, true),
                Err(_) => (url::Url::parse("https://mhtml.invalid/").ok()?.join(&href).ok()?, true, false),
            }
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
    let (primary, slash_alternate) = if ["ftp", "file", "http", "https", "ws", "wss"].iter().any(|special| scheme.eq_ignore_ascii_case(special)) {
        let mime_slashes = slash_separated_location(mime_location);
        let href_slashes = slash_separated_location(&href);
        let normalized = (mime_slashes.is_some() || href_slashes.is_some())
            .then(|| craft_mime::resolve_location(mime_slashes.as_deref().unwrap_or(mime_location), href_slashes.as_deref().unwrap_or(&href)));
        if relative && href_slashes.is_some() { (normalized?, None) } else { (location, normalized) }
    } else {
        (location, None)
    };
    // Keep literal and slash-normalized lookups ahead of the escaped spelling.
    let escaped = if real_url { primary.contains(' ').then(|| parsed.to_string()) } else { escaped_archive_base(&primary) };
    let escaped = escaped.filter(|base| base != &primary && slash_alternate.as_ref() != Some(base));
    Some(BaseLocations { primary, alternates: [slash_alternate, escaped] })
}

#[cfg(test)]
mod tests;
