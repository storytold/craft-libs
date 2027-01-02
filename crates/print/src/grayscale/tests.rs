//! Synthetic PDF objects and pixel samples exercise the existing PdfCraft print-copy formulas.

use std::borrow::Cow;
use std::sync::Arc;

use craft_pdf::cos::content::ops;
use craft_pdf::cos::{Dict, Document, Object, SaveOptions, Stream, write_full};
use craft_ui::testing::trial;

use super::prepare;
use crate::Job;

fn fixture(content: &[u8], configure: impl FnOnce(&mut Document, &mut Dict)) -> Vec<u8> {
    let mut doc = Document::new_empty();
    let pages = doc.get(doc.root().unwrap()).as_dict().unwrap().reference(b"Pages").unwrap();
    let content = doc.add(Object::Stream(Stream::flate(Dict::new(), content)));
    let mut page = Dict::new();
    page.set("Type", Object::name("Page"));
    page.set("Parent", Object::Ref(pages));
    page.set("MediaBox", Object::Array([0, 0, 200, 300].map(Object::Int).to_vec()));
    page.set("Contents", Object::Ref(content));
    configure(&mut doc, &mut page);
    let page = doc.add(page);
    doc.update_dict(pages, |d| {
        d.set("Count", Object::Int(1));
        d.set("Kids", Object::Array(vec![Object::Ref(page)]));
    })
    .unwrap();
    write_full(&doc, &SaveOptions::default()).unwrap()
}

fn page(doc: &Document) -> Dict {
    let catalog = doc.get(doc.root().unwrap());
    let pages = doc.resolve(catalog.as_dict().unwrap().get(b"Pages").unwrap());
    let kids = doc.resolve(pages.as_dict().unwrap().get(b"Kids").unwrap());
    doc.dict(kids.as_array().unwrap().first().unwrap()).unwrap()
}

fn decoded(doc: &Document, reference: &Object) -> Vec<u8> {
    let object = doc.resolve(reference);
    let Object::Stream(stream) = object.as_ref() else { panic!("expected a stream") };
    stream.decoded().unwrap()
}

fn grayscale() -> Job {
    Job { grayscale: true, ..Job::default() }
}

#[trial]
fn grayscale_spool_copy_rewrites_fill_and_stroke_without_changing_geometry() {
    let body = b"q\n1 0 0 rg\n0 1 0 RG\n0 0 5 5 re B\n0 0 0 1 k\n1 1 4 4 re f\nQ";
    let original = fixture(body, |_, _| {});
    let job = grayscale();
    let (copy, actual_job) = prepare(&original, &job, 1);
    assert!(matches!(copy, Cow::Owned(_)));
    assert!(actual_job.grey_pages);
    assert!(!job.grey_pages);
    assert!(copy.starts_with(&original), "only the spool copy receives an incremental update");

    let changed = Document::open(Arc::new(copy.into_owned())).unwrap();
    let grey_page = page(&changed);
    let before = Document::open(Arc::new(original)).unwrap();
    let original_page = page(&before);
    assert_eq!(grey_page.get(b"MediaBox"), original_page.get(b"MediaBox"));
    assert_eq!(decoded(&before, original_page.get(b"Contents").unwrap()), body);
    let changed_content = decoded(&changed, grey_page.get(b"Contents").unwrap());
    let changed_ops: Vec<_> = ops(&changed_content).collect();
    assert_eq!(
        changed_ops.iter().map(|op| op.op.as_slice()).collect::<Vec<_>>(),
        [b"q".as_slice(), b"g", b"G", b"re", b"B", b"g", b"re", b"f", b"Q"]
    );
    assert!(changed_ops[1].num(0).unwrap() < changed_ops[2].num(0).unwrap());
    assert_eq!(changed_ops[5].num(0), Some(0.0));
    assert_eq!(
        changed_ops.iter().filter(|op| op.is("re")).map(|op| op.operands.clone()).collect::<Vec<_>>(),
        ops(body).filter(|op| op.is("re")).map(|op| op.operands).collect::<Vec<_>>()
    );
}

#[trial]
fn inherited_resources_include_vector_forms_and_plain_rgb_images() {
    let original = fixture(b"q /Art Do /Im Do Q", |doc, page| {
        let mut form = Dict::new();
        form.set("Subtype", Object::name("Form"));
        form.set("BBox", Object::Array([0, 0, 10, 10].map(Object::Int).to_vec()));
        let form = doc.add(Object::Stream(Stream::flate(form, b"0 1 0 rg 0 0 10 10 re f")));
        let mut image = Dict::new();
        image.set("Subtype", Object::name("Image"));
        image.set("Width", Object::Int(2));
        image.set("Height", Object::Int(1));
        image.set("BitsPerComponent", Object::Int(8));
        image.set("ColorSpace", Object::name("DeviceRGB"));
        let image = doc.add(Object::Stream(Stream::flate(image, &[255, 0, 0, 0, 255, 0])));
        let mut objects = Dict::new();
        objects.set("Art", Object::Ref(form));
        objects.set("Im", Object::Ref(image));
        let mut resources = Dict::new();
        resources.set("XObject", Object::Dict(objects));
        doc.update_dict(page.reference(b"Parent").unwrap(), |d| d.set("Resources", Object::Dict(resources))).unwrap();
    });
    let job = grayscale();
    let (copy, actual_job) = prepare(&original, &job, 1);
    assert!(actual_job.grey_pages);
    let doc = Document::open(Arc::new(copy.into_owned())).unwrap();
    let parent = doc.dict(page(&doc).get(b"Parent").unwrap()).unwrap();
    let resources = doc.dict(parent.get(b"Resources").unwrap()).unwrap();
    let objects = doc.dict(resources.get(b"XObject").unwrap()).unwrap();
    let form = decoded(&doc, objects.get(b"Art").unwrap());
    assert!(ops(&form).next().unwrap().is("g"));
    let image = doc.resolve(objects.get(b"Im").unwrap());
    let Object::Stream(image) = image.as_ref() else { panic!("expected an image stream") };
    assert_eq!(image.dict.name(b"ColorSpace"), Some(b"DeviceGray".as_slice()));
    let decoded = image.decoded().unwrap();
    assert_eq!(decoded.len(), 2);
    assert!(decoded[0] < decoded[1]);
}

#[trial]
fn unknown_paint_sources_leave_the_whole_job_for_driver_conversion() {
    let job = grayscale();
    for unsupported in [
        b"1 0 0 rg /Gradient sh".as_slice(),
        b"1 0 0 rg /Pattern cs /Tile scn",
        b"1 0 0 rg /Transfer gs",
        b"1 0 0 rg BI /W 1 /H 1 /BPC 8 /CS /RGB ID xyz EI",
        b"1 0 0 rg 8",
    ] {
        let pdf = fixture(unsupported, |_, _| {});
        let (copy, request) = prepare(&pdf, &job, 1);
        assert!(matches!(copy, Cow::Borrowed(bytes) if bytes == pdf));
        assert!(request.grayscale && !request.grey_pages);
    }

    let inherited_default = fixture(b"1 0 0 rg 0 0 1 1 re f", |doc, page| {
        let mut spaces = Dict::new();
        spaces.set("DefaultGray", Object::name("DeviceRGB"));
        let mut resources = Dict::new();
        resources.set("ColorSpace", Object::Dict(spaces));
        doc.update_dict(page.reference(b"Parent").unwrap(), |d| d.set("Resources", Object::Dict(resources))).unwrap();
    });
    assert!(matches!(prepare(&inherited_default, &job, 1).1, Cow::Borrowed(_)));
}

#[trial]
fn bypasses_color_and_caller_prepared_jobs_and_borrows_already_gray_pages() {
    let rgb = fixture(b"1 0 0 rg 0 0 5 5 re f", |_, _| {});
    for job in [Job::default(), Job { grey_pages: true, ..grayscale() }] {
        assert!(matches!(prepare(&rgb, &job, 1), (Cow::Borrowed(_), Cow::Borrowed(_))));
    }
    let grey = fixture(b"0.5 g 0 0 5 5 re f", |_, _| {});
    let job = grayscale();
    let (bytes, prepared) = prepare(&grey, &job, 1);
    assert!(matches!(bytes, Cow::Borrowed(_)));
    assert!(prepared.grey_pages);
}

/// Empty and malformed input is printed as it is: no panic, and the bytes and the job come back unchanged.
#[trial]
fn empty_and_malformed_input_is_printed_as_it_is() {
    let job = Job { grayscale: true, ..Job::default() };
    for bytes in [&b""[..], &b"not a pdf"[..], &b"%PDF-1.4\n%garbage"[..]] {
        let (pdf, out_job) = prepare(bytes, &job, 1);
        assert!(matches!(pdf, Cow::Borrowed(b) if b == bytes));
        assert!(matches!(out_job, Cow::Borrowed(_)));
    }
}
