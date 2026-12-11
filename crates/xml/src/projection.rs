//! Incremental reads of small metadata subtrees from a larger XML document.

use std::io::{self, BufRead, Read, Write};

use quick_xml::encoding::DecodingReader;
use quick_xml::events::Event;
use quick_xml::{Reader, Writer};

use crate::{Doctype, El, Error, Options};

impl Options<'_> {
    /// Read the root and only the direct children named in `keep` (by local name). Retained
    /// subtrees are parsed with these options, including namespace aliases declared on the root
    /// or within a subtree. Skipped subtrees still have to be well nested. The original input,
    /// each decoded token and the retained XML have separate byte ceilings. UTF-8 and UTF-16
    /// input use the same projection path.
    pub fn parse_projected(&self, input: impl BufRead, keep: &[&str], max_token: usize, max_retained: usize) -> Result<El, Error> {
        let allowance = (self.limits.max_input as u64).saturating_add(1);
        let mut reader = Reader::from_reader(TokenReader { inner: DecodingReader::new(input.take(allowance)), left: 0 });
        let mut writer = Writer::new(Capture { bytes: Vec::new(), max: max_retained });
        let mut scratch = Vec::new();
        let mut depth = 0usize;
        let mut root = false;
        let mut retained_child = false;
        loop {
            scratch.clear();
            // Allow a single byte of look-ahead for end-of-token detection.
            reader.get_mut().left = max_token.saturating_add(1);
            let from = reader.buffer_position();
            let event = reader.read_event_into(&mut scratch);
            if reader.get_ref().inner.get_ref().limit() == 0 {
                return Err(Error::TooLarge(self.limits.max_input));
            }
            if reader.get_ref().left == 0 || reader.buffer_position().saturating_sub(from) > max_token as u64 {
                return Err(Error::TooLarge(max_token));
            }
            let event = event.map_err(|e| Error::Syntax { at: reader.error_position() as usize, msg: e.to_string() })?;
            let keep_event = match &event {
                Event::Start(e) | Event::Empty(e) => {
                    if depth >= self.limits.max_depth {
                        return Err(Error::TooDeep(self.limits.max_depth));
                    }
                    if depth == 0 && std::mem::replace(&mut root, true) {
                        return Err(Error::Syntax { at: from as usize, msg: "more than one root element".into() });
                    }
                    let selected = depth == 0
                        || (depth == 1 && keep.iter().any(|name| name.as_bytes() == e.local_name().as_ref()))
                        || (depth > 1 && retained_child);
                    if matches!(&event, Event::Start(_)) {
                        if depth == 1 {
                            retained_child = selected;
                        }
                        depth += 1;
                    }
                    selected
                }
                Event::End(_) => {
                    let keep_end = depth == 1 || retained_child;
                    depth = depth.checked_sub(1).ok_or_else(|| Error::Syntax { at: from as usize, msg: "unmatched end tag".into() })?;
                    if depth == 1 {
                        retained_child = false;
                    }
                    keep_end
                }
                Event::DocType(doctype) => {
                    if self.doctype == Doctype::Reject || (self.doctype == Doctype::RejectInternalSubset && doctype.contains(&b'[')) {
                        return Err(Error::Doctype);
                    }
                    false
                }
                Event::Decl(_) => false,
                Event::Eof => break,
                _ => retained_child,
            };
            if keep_event {
                writer.write_event(event).map_err(|_| Error::TooLarge(max_retained))?;
            }
        }
        if depth != 0 {
            return Err(Error::Syntax { at: reader.buffer_position() as usize, msg: "an element is not closed".into() });
        }
        self.parse(&writer.into_inner().bytes)
    }
}

/// Limit one buffered XML event before quick-xml can grow its scratch allocation.
struct TokenReader<R> {
    inner: R,
    left: usize,
}

impl<R: BufRead> BufRead for TokenReader<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.left == 0 {
            return Err(io::Error::other("XML token exceeds its byte limit"));
        }
        let available = self.inner.fill_buf()?;
        Ok(&available[..available.len().min(self.left)])
    }

    fn consume(&mut self, amount: usize) {
        self.inner.consume(amount);
        self.left -= amount;
    }
}

impl<R: BufRead> Read for TokenReader<R> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let count = self.fill_buf()?.read(output)?;
        self.consume(count);
        Ok(count)
    }
}

struct Capture {
    bytes: Vec<u8>,
    max: usize,
}

impl Write for Capture {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        if input.len() > self.max.saturating_sub(self.bytes.len()) {
            return Err(io::Error::other("retained XML exceeds its byte limit"));
        }
        self.bytes.write(input)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::{Error, Options};

    #[test]
    fn projected_read_caps_single_tokens_and_retained_metadata() {
        let options = Options::default();
        let xml = b"<doc><rows>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</rows><info/></doc>";
        assert_eq!(options.parse_projected(xml.as_slice(), &["info"], 32, 128), Err(Error::TooLarge(32)));
        assert_eq!(options.parse_projected(xml.as_slice(), &["info"], 64, 12), Err(Error::TooLarge(12)));
        let doc = options.parse_projected(xml.as_slice(), &["info"], 64, 128).unwrap();
        assert!(doc.child("rows").is_none());
        assert!(doc.child("info").is_some());
        assert!(matches!(options.parse_projected(b"<doc><rows><row/></rows>" as &[u8], &[], 64, 128), Err(Error::Syntax { .. })));
    }
}
