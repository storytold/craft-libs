//! A DWG's DXF text written out as it is made, never held whole.
//!
//! The text is the one [`super::dwg_to_dxf_noted_options`] returns: the same changes are made to
//! acadrust's groups, each as the group goes by. The purge preventers that function restores are
//! not looked for here, because the acadrust this crate is pinned to writes them itself.

use std::io::{BufWriter, Write};
use std::panic::AssertUnwindSafe;

use super::{MTextContents, ReadProgress, TableStyleStrings, incomplete_pair, push_header_var, read_document, unwritten_header_vars};
use crate::StreamLimits;

/// How much text is collected before it is handed on.
const CHUNK: usize = 256 << 10;

/// Why no whole DXF was written.
enum Reason {
    /// The next piece would take the text past the limit.
    Limit,
    /// The writer failed.
    Io(std::io::Error),
}

/// Why a DWG's DXF was not written out, for [`crate::worker`].
#[derive(Debug)]
pub(crate) enum Stopped {
    /// The DWG can't be read or converted, or is over the limit.
    Failed(String),
    /// The writer failed with this.
    Writer(std::io::Error),
}

/// Reads the DWG that starts at `from` in `file` and writes its ASCII DXF to `out`, at most
/// `limits.max_dxf_bytes` of it. The caller has checked the size of the DWG. Returns the notes on
/// what was left out. The file's bytes are freed before the DXF is written.
pub(crate) fn dwg_to_dxf_streamed(
    file: Vec<u8>,
    from: usize,
    limits: StreamLimits,
    out: &mut impl Write,
    progress: Option<ReadProgress>,
) -> Result<Vec<String>, Stopped> {
    let dwg = file.get(from..).unwrap_or_default();
    let size = dwg.len() as u64;
    let (doc, notes) = read_document(dwg, limits.max_dwg_bytes, progress).map_err(Stopped::Failed)?;
    drop(file);
    let mut capped = Capped { out, written: 0, limit: limits.max_dxf_bytes, failed: None };
    let written = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let mut groups = Groups { out: BufWriter::with_capacity(CHUNK, &mut capped), pending: Vec::new(), changes: Changes::of(&doc) };
        let written = acadrust::DxfWriter::new(&doc).write_to_writer(&mut groups).map_err(|e| e.to_string());
        let ended = written.and_then(|()| groups.end().map_err(|e| e.to_string()));
        // What is still buffered after a failure is not written: a failed writer would be asked again.
        let (_, _unwritten) = groups.out.into_parts();
        ended
    }));
    super::free_later(doc);
    match capped.failed {
        Some(Reason::Limit) => return Err(Stopped::Failed(crate::dxf_too_large(size, limits.max_dxf_bytes))),
        Some(Reason::Io(e)) => return Err(Stopped::Writer(e)),
        None => {}
    }
    match written {
        Ok(Ok(())) => Ok(notes),
        Ok(Err(e)) => Err(Stopped::Failed(format!("DWG→DXF: {e}"))),
        Err(_) => Err(Stopped::Failed("the DWG→DXF conversion failed on this file".to_string())),
    }
}

/// Counts what is written, and keeps the reason when a write fails: acadrust turns the error into
/// one of its own.
struct Capped<'w, W> {
    out: &'w mut W,
    written: u64,
    limit: u64,
    failed: Option<Reason>,
}

impl<W: Write> Capped<'_, W> {
    fn attempt(&mut self, work: impl FnOnce(&mut W) -> std::io::Result<()>) -> std::io::Result<()> {
        if self.failed.is_some() {
            return Err(std::io::Error::other("the DXF was stopped before"));
        }
        work(self.out).map_err(|e| {
            let shown = std::io::Error::new(e.kind(), e.to_string());
            self.failed = Some(Reason::Io(e));
            shown
        })
    }
}

impl<W: Write> Write for Capped<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let written = self.written.saturating_add(b.len() as u64);
        if self.failed.is_none() && written > self.limit {
            self.failed = Some(Reason::Limit);
        }
        self.attempt(|out| out.write_all(b))?;
        self.written = written;
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.attempt(Write::flush)
    }
}

/// Splits the text acadrust writes into groups (a code line and a value line) and makes the
/// [`Changes`] to each.
struct Groups<'d, W> {
    out: W,
    /// The start of a group whose value line is not complete yet.
    pending: Vec<u8>,
    changes: Changes<'d>,
}

impl<W: Write> Groups<'_, W> {
    /// Writes the complete groups of `pending`.
    fn hand_on(&mut self) -> std::io::Result<()> {
        let mut rest = self.pending.as_slice();
        while let Some((code, after)) = first_line(rest)
            && let Some((value, after)) = first_line(after)
        {
            self.changes.write(code, value, &mut self.out)?;
            rest = after;
        }
        let done = self.pending.len() - rest.len();
        self.pending.drain(..done);
        Ok(())
    }

    /// Ends the text: a last group may have no line end.
    fn end(&mut self) -> std::io::Result<()> {
        if !self.pending.is_empty() {
            let (code, value) = first_line(&self.pending).filter(|(_, value)| !value.is_empty()).ok_or_else(incomplete_pair)?;
            self.changes.write(code, value, &mut self.out)?;
            self.pending.clear();
        }
        self.out.flush()
    }
}

impl<W: Write> Write for Groups<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(b);
        if b.contains(&b'\n') {
            self.hand_on()?;
        }
        Ok(b.len())
    }
    /// Passes the complete groups on; the start of another one stays until its end is written.
    fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

/// The first line of `text` with its line feed, and the text after it.
fn first_line(text: &[u8]) -> Option<(&[u8], &[u8])> {
    text.iter().position(|b| *b == b'\n').and_then(|end| text.split_at_checked(end + 1))
}

/// What the bridge changes in acadrust's text, for each of its groups in order.
struct Changes<'d> {
    header: HeaderVars,
    contents: Option<MTextContents<'d>>,
    styles: Option<TableStyleStrings<'d>>,
}

impl<'d> Changes<'d> {
    fn of(doc: &'d acadrust::CadDocument) -> Self {
        Self { header: HeaderVars::of(&doc.header), contents: MTextContents::of(doc), styles: TableStyleStrings::of(doc) }
    }

    fn write(&mut self, code: &[u8], value: &[u8], out: &mut impl Write) -> std::io::Result<()> {
        let failed = |e: acadrust::error::DxfError| std::io::Error::other(e.to_string());
        self.header.before(code, value, out)?;
        if let Some(styles) = &mut self.styles {
            styles.before(code, value, out).map_err(failed)?;
        }
        if let Some(contents) = &mut self.contents
            && contents.replaces(code, value, out).map_err(failed)?
        {
            return Ok(());
        }
        out.write_all(code)?;
        out.write_all(value)
    }
}

/// Where [`HeaderVars`] is in the text.
#[derive(Clone, Copy, PartialEq)]
enum HeaderPlace {
    /// At the first group.
    Start,
    /// At the second one, after a `SECTION`.
    Name,
    Section,
    /// After the HEADER section, or in text that does not start with one.
    Done,
}

/// Adds the [`unwritten_header_vars`] at the end of the HEADER section, as
/// [`super::add_header_vars`] does.
struct HeaderVars {
    place: HeaderPlace,
    /// The variables not seen in the section so far.
    missing: Vec<(&'static str, i32, String)>,
}

impl HeaderVars {
    fn of(header: &acadrust::document::HeaderVariables) -> Self {
        Self { place: HeaderPlace::Start, missing: unwritten_header_vars(header).into() }
    }

    /// Writes what goes before this group.
    fn before(&mut self, code: &[u8], value: &[u8], out: &mut impl Write) -> std::io::Result<()> {
        if self.place == HeaderPlace::Done {
            return Ok(());
        }
        let (code, value) = (code.trim_ascii(), value.trim_ascii());
        self.place = match (self.place, code, value) {
            (HeaderPlace::Start, b"0", b"SECTION") => HeaderPlace::Name,
            (HeaderPlace::Name, b"2", b"HEADER") => HeaderPlace::Section,
            (HeaderPlace::Section, b"0", b"ENDSEC") => {
                let mut add = String::new();
                for (name, code, value) in &self.missing {
                    push_header_var(&mut add, name, *code, value);
                }
                out.write_all(add.as_bytes())?;
                HeaderPlace::Done
            }
            (HeaderPlace::Section, b"9", name) => {
                self.missing.retain(|(missing, ..)| missing.as_bytes() != name);
                HeaderPlace::Section
            }
            (HeaderPlace::Section, ..) => HeaderPlace::Section,
            _ => HeaderPlace::Done,
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CADCRAFT_APP, CappedWriter, mtext_contents};
    use super::*;
    use crate::{Limits, dwg_to_dxf_noted, dxf_to_dwg_as};

    /// A DWG whose DXF the bridge changes in each of its ways: contents acadrust's writer would
    /// change, strings on a table style, and header variables it leaves out.
    fn dwg(version: &str) -> Vec<u8> {
        let mut doc = acadrust::CadDocument::new();
        doc.version = acadrust::DxfVersion::AC1032;
        // A DWG names the application of its xdata by the handle in the APPID table, so xdata of
        // an application that is not registered is left out of every version.
        let mut app = acadrust::tables::AppId::new(CADCRAFT_APP);
        app.handle = doc.allocate_handle();
        doc.app_ids.add(app).unwrap();
        let style = doc.objects.values_mut().find_map(|o| match o {
            acadrust::objects::ObjectType::TableStyle(style) => Some(style),
            _ => None,
        });
        style.unwrap().raw_dxf_codes = Some(vec![(1001, CADCRAFT_APP.to_string()), (1000, "a row of costs".to_string())]);
        for value in ["one ^ two ", "plain "] {
            let text = acadrust::MText::with_value(value.repeat(90), acadrust::Vector3::ZERO);
            doc.add_entity(acadrust::EntityType::MText(Box::new(text))).unwrap();
        }
        let mut dxf = CappedWriter { buf: Vec::new(), limit: usize::MAX, exceeded: false };
        acadrust::DxfWriter::new(&doc).write_to_writer(&mut dxf).unwrap();
        mtext_contents(&doc, &mut dxf).unwrap();
        dxf_to_dwg_as(&dxf.buf, version).unwrap()
    }

    fn up_to(max_dxf_bytes: u64) -> StreamLimits {
        StreamLimits { max_dxf_bytes, ..StreamLimits::default() }
    }

    #[test]
    fn the_streamed_text_is_the_one_returned_whole() {
        for version in ["AC1018", "AC1032"] {
            let dwg = dwg(version);
            let (whole, notes) = dwg_to_dxf_noted(&dwg, Limits::DEFAULT).unwrap();
            let text = String::from_utf8_lossy(&whole);
            for changed in ["one ^  two", "a row of costs", "$FILLETRAD"] {
                assert!(text.contains(changed), "{version}: the drawing has {changed:?}");
            }
            // The file may start after other bytes, as a request to the worker does.
            let file = [b"head".as_slice(), &dwg].concat();
            let mut out = Vec::new();
            assert_eq!(dwg_to_dxf_streamed(file, 4, up_to(u64::MAX), &mut out, None).unwrap(), notes, "{version}");
            assert!(out == whole, "{version}: {} bytes streamed, {} returned whole", out.len(), whole.len());
        }
    }

    #[test]
    fn the_text_stops_at_the_limit_and_at_a_writer_that_fails() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::StorageFull.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let dwg = dwg("AC1032");
        let whole = dwg_to_dxf_noted(&dwg, Limits::DEFAULT).unwrap().0.len() as u64;
        let mut out = Vec::new();
        assert!(dwg_to_dxf_streamed(dwg.clone(), 0, up_to(whole), &mut out, None).is_ok(), "the limit itself fits");
        out.clear();
        let over = dwg_to_dxf_streamed(dwg.clone(), 0, up_to(whole - 1), &mut out, None).unwrap_err();
        assert!(matches!(&over, Stopped::Failed(why) if why.contains("(the limit)")), "{over:?}");
        assert!((out.len() as u64) < whole);
        let full = dwg_to_dxf_streamed(dwg, 0, up_to(whole), &mut Full, None).unwrap_err();
        assert!(matches!(&full, Stopped::Writer(e) if e.kind() == std::io::ErrorKind::StorageFull), "{full:?}");
    }

    #[test]
    fn groups_that_arrive_in_pieces_are_handed_on_whole() {
        let doc = acadrust::CadDocument::new();
        let text = b"  0\r\nSECTION\r\n  2\r\nENTITIES\r\n  0\r\nEOF";
        let mut groups = Groups { out: Vec::new(), pending: Vec::new(), changes: Changes::of(&doc) };
        for piece in text.chunks(3) {
            groups.write_all(piece).unwrap();
        }
        assert!(groups.out.ends_with(b"ENTITIES\r\n"), "the group without a line end waits");
        groups.end().unwrap();
        assert_eq!(groups.out, text);
        // A code without a value is an error, not a group that is left out.
        groups.write_all(b"  0\r\n").unwrap();
        assert!(groups.end().is_err());
    }
}
