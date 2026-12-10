//! Device-colour portion of PdfCraft's print-copy conversion (storytold/pdfcraft#6863).
//! Trust a converted page only when all of its paint sources can be checked. Keep the original
//! job and leave colour conversion to the driver when the PDF uses other paint sources.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use craft_pdf::cos::content::{Op, ops, write_op};
use craft_pdf::cos::{DecodeBudget, Dict, Document, ObjRef, Object, SaveOptions, Stream, write_incremental};

use crate::Job;

const MAX_STREAM: usize = 8 << 20;
const MAX_DECODED: usize = 64 << 20;
const MAX_DEPTH: usize = 64;
const MAX_VISITS: usize = 100_000;
const MAX_OPERATORS: usize = 250_000;

/// Prepare the spool copy and signal to ticket verification only when every page is grey.
pub(crate) fn prepare<'a>(pdf: &'a [u8], job: &'a Job, page_count: usize) -> (Cow<'a, [u8]>, Cow<'a, Job>) {
    if job.grayscale
        && !job.grey_pages
        && let Some(bytes) = convert(pdf, page_count)
    {
        return (bytes.map_or(Cow::Borrowed(pdf), Cow::Owned), Cow::Owned(Job { grey_pages: true, ..job.clone() }));
    }
    (Cow::Borrowed(pdf), Cow::Borrowed(job))
}

fn convert(pdf: &[u8], page_count: usize) -> Option<Option<Vec<u8>>> {
    let doc = Document::open(Arc::new(pdf.to_vec())).ok()?;
    let catalog = doc.get(doc.root()?);
    let catalog = catalog.as_dict()?;
    if doc.security().is_some() || catalog.contains(b"OutputIntents") || catalog.contains(b"AcroForm") {
        return None;
    }
    let mut conversion = Conversion {
        doc,
        budget: DecodeBudget::new(MAX_DECODED, 0),
        pages: HashSet::new(),
        contents: HashSet::new(),
        xobjects: HashSet::new(),
        visits: MAX_VISITS,
        operators: MAX_OPERATORS,
        page_count: 0,
        changed: false,
    };
    conversion.page_tree(catalog.reference(b"Pages")?, 0)?;
    if conversion.page_count != page_count {
        return None;
    }
    if conversion.changed { Some(Some(write_incremental(&conversion.doc, &SaveOptions::default()).ok()?)) } else { Some(None) }
}

struct Conversion {
    doc: Document,
    budget: DecodeBudget,
    pages: HashSet<ObjRef>,
    contents: HashSet<ObjRef>,
    xobjects: HashSet<ObjRef>,
    visits: usize,
    operators: usize,
    page_count: usize,
    changed: bool,
}

impl Conversion {
    fn visit(&mut self, depth: usize) -> Option<()> {
        self.visits = self.visits.checked_sub(1)?;
        (depth <= MAX_DEPTH).then_some(())
    }

    fn page_tree(&mut self, reference: ObjRef, depth: usize) -> Option<()> {
        self.visit(depth)?;
        if !self.pages.insert(reference) {
            return None;
        }
        let object = self.doc.get(reference);
        let dict = object.as_dict()?;
        self.resources(dict.get(b"Resources"), depth)?;
        match dict.name(b"Type")? {
            b"Pages" => {
                let kids = self.doc.resolve(dict.get(b"Kids")?);
                for kid in kids.as_array()? {
                    self.page_tree(reference_of(kid)?, depth + 1)?;
                }
            }
            b"Page" => {
                self.page_count += 1;
                checked_group(&self.doc, dict)?;
                if dict.get(b"Annots").is_some_and(|a| !matches!(a, Object::Null) && !self.doc.resolve(a).as_array().is_some_and(Vec::is_empty)) {
                    return None;
                }
                if let Some(contents) = dict.get(b"Contents").filter(|c| !matches!(c, Object::Null)) {
                    self.page_contents(contents)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    fn page_contents(&mut self, contents: &Object) -> Option<()> {
        let resolved = self.doc.resolve(contents);
        if matches!(resolved.as_ref(), Object::Stream(_)) {
            return self.content_object(reference_of(contents)?);
        }
        // A Contents array is one lexical stream. Do not edit pieces independently.
        let [piece] = resolved.as_array()?.as_slice() else { return None };
        let reference = reference_of(piece)?;
        self.content_object(reference)
    }

    fn content_object(&mut self, reference: ObjRef) -> Option<()> {
        if !self.contents.insert(reference) {
            return Some(());
        }
        let original = self.doc.get(reference);
        let Object::Stream(stream) = original.as_ref() else { return None };
        if stream.dict.contains(b"Subtype") {
            return None;
        }
        self.content_stream(reference, stream)
    }

    fn resources(&mut self, entry: Option<&Object>, depth: usize) -> Option<()> {
        let Some(entry) = entry.filter(|r| !matches!(r, Object::Null)) else { return Some(()) };
        let resources = self.doc.dict(entry)?;
        if let Some(spaces) = resources.get(b"ColorSpace") {
            let spaces = self.doc.dict(spaces)?;
            if [b"DefaultGray".as_slice(), b"DefaultRGB", b"DefaultCMYK"].iter().any(|key| spaces.contains(key)) {
                return None;
            }
        }
        if let Some(fonts) = resources.get(b"Font") {
            for (_, font) in self.doc.dict(fonts)?.iter() {
                self.visit(depth)?;
                let font = self.doc.dict(font)?;
                if !matches!(font.name(b"Subtype")?, b"Type0" | b"Type1" | b"MMType1" | b"TrueType") {
                    return None;
                }
            }
        }
        if let Some(xobjects) = resources.get(b"XObject") {
            for (_, xobject) in self.doc.dict(xobjects)?.iter() {
                self.xobject(reference_of(xobject)?, depth + 1)?;
            }
        }
        Some(())
    }

    fn xobject(&mut self, reference: ObjRef, depth: usize) -> Option<()> {
        self.visit(depth)?;
        if !self.xobjects.insert(reference) {
            return Some(());
        }
        let original = self.doc.get(reference);
        let Object::Stream(stream) = original.as_ref() else { return None };
        match stream.dict.name(b"Subtype")? {
            b"Form" if !stream.dict.contains(b"Ref") && !stream.dict.contains(b"OPI") => {
                checked_group(&self.doc, &stream.dict)?;
                self.resources(stream.dict.get(b"Resources"), depth)?;
                self.content_stream(reference, stream)
            }
            b"Image" => {
                if let Some(grey) = grey_image(stream, &mut self.budget)? {
                    self.replace(reference, grey);
                }
                Some(())
            }
            _ => None,
        }
    }

    fn content_stream(&mut self, reference: ObjRef, stream: &Stream) -> Option<()> {
        let data = decode(stream, &mut self.budget)?;
        if let Some(grey) = grey_content(&data, &mut self.operators)? {
            let mut dict = stream.dict.clone();
            dict.remove(b"DL");
            self.replace(reference, Stream::flate(dict, &grey));
        }
        Some(())
    }

    fn replace(&mut self, reference: ObjRef, stream: Stream) {
        self.doc.set(reference, Object::Stream(stream));
        self.changed = true;
    }
}

fn reference_of(object: &Object) -> Option<ObjRef> {
    match object {
        Object::Ref(reference) => Some(*reference),
        _ => None,
    }
}

fn checked_group(doc: &Document, dict: &Dict) -> Option<()> {
    if let Some(group) = dict.get(b"Group") {
        let group = doc.dict(group)?;
        if group.contains(b"CS") && !matches!(group.name(b"CS"), Some(b"DeviceGray" | b"DeviceRGB")) {
            return None;
        }
    }
    Some(())
}

fn decode(stream: &Stream, budget: &mut DecodeBudget) -> Option<Vec<u8>> {
    if stream.dict.contains(b"F") || stream.dict.contains(b"DecodeParms") {
        return None;
    }
    match stream.dict.get(b"Filter") {
        None => (),
        Some(Object::Name(name)) if name == b"FlateDecode" => (),
        _ => return None,
    }
    budget.decode_within(stream, MAX_STREAM).ok()
}

fn grey_content(data: &[u8], operators: &mut usize) -> Option<Option<Vec<u8>>> {
    let mut parsed = ops(data);
    let mut cursor = 0;
    let mut output = Vec::new();
    for op in parsed.by_ref() {
        *operators = operators.checked_sub(1)?;
        if let Some(grey) = grey_operator(&op)? {
            output.extend_from_slice(data.get(cursor..op.span.start)?);
            write_op(&grey, &mut output);
            cursor = op.span.end;
        }
    }
    if parsed.skipped() != 0 || parsed.ambiguous_images() != 0 {
        return None;
    }
    if cursor == 0 {
        return Some(None);
    }
    output.extend_from_slice(data.get(cursor..)?);
    Some(Some(output))
}

fn grey_operator(op: &Op) -> Option<Option<Op>> {
    let rgb = match op.op.as_slice() {
        b"rg" | b"RG" if op.operands.len() == 3 => op.nums::<3>()?.map(unit),
        b"k" | b"K" if op.operands.len() == 4 => {
            let [c, m, y, k] = op.nums::<4>()?.map(unit);
            [c, m, y].map(|v| (1.0 - v) * (1.0 - k))
        }
        b"g" | b"G" if op.operands.len() == 1 && op.num(0).is_some_and(f64::is_finite) => return Some(None),
        // Graphics, text and marked-content operators that set no colour. Patterns, shadings,
        // inline images, custom spaces and graphics-state resources require driver conversion.
        b"q" | b"Q" | b"cm" | b"w" | b"J" | b"j" | b"M" | b"d" | b"ri" | b"i" | b"m" | b"l" | b"c" | b"v" | b"y" | b"h" | b"re" | b"S" | b"s"
        | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" | b"W" | b"W*" | b"BT" | b"ET" | b"Tc" | b"Tw" | b"Tz" | b"TL" | b"Tf" | b"Tr"
        | b"Ts" | b"Td" | b"TD" | b"Tm" | b"T*" | b"Tj" | b"TJ" | b"'" | b"\"" | b"d0" | b"d1" | b"Do" | b"MP" | b"DP" | b"BMC" | b"BDC" | b"EMC"
        | b"BX" | b"EX" => return Some(None),
        _ => return None,
    };
    let [r, g, b] = rgb;
    let grey = if rgb.into_iter().all(|v| v < 0.02) { 0.0 } else { 0.299 * r + 0.587 * g + 0.114 * b };
    let operator = if matches!(op.op.as_slice(), b"RG" | b"K") { "G" } else { "g" };
    Some(Some(Op::new(operator, vec![Object::Real((grey * 1000.0).round() / 1000.0)])))
}

fn unit(value: f64) -> f64 {
    if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 }
}

fn grey_image(stream: &Stream, budget: &mut DecodeBudget) -> Option<Option<Stream>> {
    let dict = &stream.dict;
    let ambiguous = [b"F".as_slice(), b"Alternates", b"Decode", b"ImageMask", b"Mask", b"SMask", b"SMaskInData", b"OPI"];
    if ambiguous.iter().any(|key| dict.contains(key)) {
        return None;
    }
    if dict.int(b"BitsPerComponent") != Some(8) {
        return None;
    }
    let components = match dict.name(b"ColorSpace")? {
        b"DeviceGray" => 1,
        b"DeviceRGB" => 3,
        _ => return None,
    };
    let width = usize::try_from(dict.int(b"Width")?).ok()?;
    let height = usize::try_from(dict.int(b"Height")?).ok()?;
    let pixels = width.checked_mul(height)?;
    let data = decode(stream, budget)?;
    if pixels == 0 || pixels.checked_mul(components)? != data.len() {
        return None;
    }
    if components == 1 {
        return Some(None);
    }
    let grey: Vec<u8> =
        data.as_chunks::<3>().0.iter().map(|&[r, g, b]| ((299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000) as u8).collect();
    let mut dict = dict.clone();
    dict.set("ColorSpace", Object::name("DeviceGray"));
    dict.remove(b"DL");
    Some(Some(Stream::flate(dict, &grey)))
}

#[cfg(test)]
pub(crate) mod tests;
