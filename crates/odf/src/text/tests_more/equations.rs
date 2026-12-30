//! Equations written as ODF formula objects (ODF 1.3 §10.4.3 `draw:object`, Part 2 packages: a
//! formula sub-document holding MathML), read back by the reader that opens LibreOffice's.

use crate::text::{export, import};
use craft_wordmodel::para::{InlineObject, OBJ};
use craft_wordmodel::{Document, Paragraph, para_block};

fn eq_para(before: &str, linear: &str, display: bool) -> std::sync::Arc<craft_wordmodel::Block> {
    let mut p = Paragraph::new();
    p.text = format!("{before}{OBJ}");
    p.objects.push(InlineObject::Equation { linear: linear.into(), display, math: Default::default() });
    p.runs = vec![craft_wordmodel::para::Run { len: p.text.len(), props: Default::default() }];
    para_block(p)
}

fn equations(d: &Document) -> Vec<(String, bool)> {
    d.body
        .iter()
        .filter_map(|b| b.as_para())
        .flat_map(|p| p.objects.iter())
        .filter_map(|o| if let InlineObject::Equation { linear, display, .. } = o { Some((linear.clone(), *display)) } else { None })
        .collect()
}

#[test]
fn equations_round_trip_as_formula_objects() {
    let mut d = Document::new();
    d.body = vec![eq_para("Inline ", "x^2+y^2", false), eq_para("", "a/b", true)];
    let bytes = export(&d).unwrap();
    // A formula sub-document per equation, declared in the manifest.
    let mut z = crate::Package::open(bytes.as_slice(), &crate::Limits::DEFAULT).unwrap();
    let names: Vec<String> = z.names().map(String::from).collect();
    assert!(names.iter().any(|n| n == "Object 1/content.xml") && names.iter().any(|n| n == "Object 2/content.xml"), "{names:?}");
    let manifest = String::from_utf8(z.read("META-INF/manifest.xml").unwrap().unwrap()).unwrap();
    assert!(
        manifest
            .contains(r#"manifest:full-path="Object 1/" manifest:version="1.3" manifest:media-type="application/vnd.oasis.opendocument.formula""#),
        "{manifest}"
    );
    // A formula document's content.xml has a `math:math` root (ODF 1.3 Part 3 §2.2.9 B), not an
    // `office:document-content` (the schema's start pattern doesn't cover it; the spec does).
    let object = String::from_utf8(z.read("Object 1/content.xml").unwrap().unwrap()).unwrap();
    let root = object.trim_start_matches(|c| c != '>').get(1..).unwrap_or("").trim_start();
    assert!(root.starts_with("<math ") && root.contains(r#"xmlns="http://www.w3.org/1998/Math/MathML""#), "{object}");
    let back = import(&bytes).unwrap();
    assert_eq!(equations(&back), [("x^2+y^2".to_string(), false), ("a/b".to_string(), true)]);
    // The equation is no longer written as text beside itself.
    assert_eq!(back.body[0].as_para().unwrap().text.replace(OBJ, "#"), "Inline #");
}

#[test]
fn a_formula_wrapped_in_office_math_still_reads() {
    use crate::text::tests::{NS_T, zip_of};
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink"><office:body><office:text><text:p><draw:frame text:anchor-type="as-char"><draw:object xlink:href="./Object 1"/></draw:frame></text:p></office:text></office:body></office:document-content>"#
    );
    let math = br#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"><office:body><office:math><math xmlns="http://www.w3.org/1998/Math/MathML" display="block"><mi>x</mi></math></office:math></office:body></office:document-content>"#;
    let bytes =
        zip_of(&[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", content.as_bytes()), ("Object 1/content.xml", math)]);
    assert_eq!(equations(&import(&bytes).unwrap()), [("x".to_string(), true)]);
}

/// A formula object with words beside it in its paragraph is part of the sentence, though its
/// MathML says `display="block"` (writers that say so of every formula object); alone in its
/// paragraph it is a display equation.
#[test]
fn a_formula_inside_a_sentence_is_inline() {
    use crate::text::tests::{NS_T, zip_of};
    let frame = |n: u8| format!(r#"<draw:frame text:anchor-type="as-char"><draw:object xlink:href="./Object {n}"/></draw:frame>"#);
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink"><office:body><office:text><text:p>Half is {} of it.</text:p><text:p>{}</text:p><text:p> {} </text:p></office:text></office:body></office:document-content>"#,
        frame(1),
        frame(2),
        frame(3)
    );
    let math = |inner: &str| format!(r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="block"><semantics>{inner}</semantics></math>"#);
    let (one, two, three) =
        (math("<mfrac><mn>1</mn><mn>2</mn></mfrac>"), math("<msup><mi>x</mi><mn>2</mn></msup>"), math("<msqrt><mi>y</mi></msqrt>"));
    let bytes = zip_of(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("Object 1/content.xml", one.as_bytes()),
        ("Object 2/content.xml", two.as_bytes()),
        ("Object 3/content.xml", three.as_bytes()),
    ]);
    let back = import(&bytes).unwrap();
    let display: Vec<bool> = equations(&back).into_iter().map(|(_, display)| display).collect();
    assert_eq!(display, [false, true, true]);
    assert_eq!(back.body[0].as_para().unwrap().text.replace(OBJ, "#"), "Half is # of it.");
}

/// A package whose text is `lead` (what stands before the paragraphs: tracked changes) and then
/// `paras` (the content of each `text:p`), and whose formula objects are `maths`, numbered from
/// 1; [`formula_frame`] puts one in a paragraph.
fn formula_doc(lead: &str, paras: &[String], maths: &[String]) -> Document {
    use crate::text::tests::{NS_T, zip_of};
    let body: String = paras.iter().map(|p| format!("<text:p>{p}</text:p>")).collect();
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink"><office:body><office:text>{lead}{body}</office:text></office:body></office:document-content>"#
    );
    let names: Vec<String> = (1..=maths.len()).map(|n| format!("Object {n}/content.xml")).collect();
    let mut files: Vec<(&str, &[u8])> = vec![("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", content.as_bytes())];
    files.extend(names.iter().zip(maths).map(|(n, m)| (n.as_str(), m.as_bytes())));
    import(&zip_of(&files)).unwrap()
}

fn formula_frame(n: usize) -> String {
    format!(r#"<draw:frame text:anchor-type="as-char"><draw:object xlink:href="./Object {n}"/></draw:frame>"#)
}

/// A formula that says `display="block"`, as some writers say of every formula object.
fn block_formula(inner: &str) -> String {
    format!(r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="block"><semantics>{inner}</semantics></math>"#)
}

/// What a field or a ruby shows are words too: a formula beside them is part of the sentence.
#[test]
fn a_formula_beside_a_field_or_a_ruby_is_inline() {
    let ruby = "<text:ruby><text:ruby-base>base</text:ruby-base><text:ruby-text>over</text:ruby-text></text:ruby>";
    let paras = [
        format!("<text:page-count>3</text:page-count>{}", formula_frame(1)),
        format!("{ruby}{}", formula_frame(2)),
        // A field that shows nothing is no word.
        format!("<text:page-count></text:page-count>{}", formula_frame(3)),
    ];
    let math = block_formula("<mfrac><mn>1</mn><mn>2</mn></mfrac>");
    let back = formula_doc("", &paras, &[math.clone(), math.clone(), math]);
    let display: Vec<bool> = equations(&back).into_iter().map(|(_, display)| display).collect();
    assert_eq!(display, [false, false, true]);
}

/// A formula from elsewhere in a sentence does not decide for a display equation WordCraft wrote
/// in the same paragraph: each formula says, or doesn't, which it is.
#[test]
fn a_foreign_formula_leaves_our_own_display_equation_beside_it() {
    let ours =
        block_formula(&format!(r#"<mfrac><mi>a</mi><mi>b</mi></mfrac><annotation encoding="{}">a/b</annotation>"#, craft_math::mathml::UNICODEMATH));
    let theirs = block_formula("<msup><mi>x</mi><mn>2</mn></msup>");
    let paras =
        [format!("Area: {} where {} holds.", formula_frame(1), formula_frame(2)), format!("First {} then {}", formula_frame(3), formula_frame(4))];
    let back = formula_doc("", &paras, &[ours.clone(), theirs.clone(), theirs, ours]);
    let display: Vec<bool> = equations(&back).into_iter().map(|(_, display)| display).collect();
    assert_eq!(display, [true, false, false, true]);
}

/// A tracked deletion of two paragraphs splits the paragraph it is in. Each half is a paragraph
/// with its own equations: a formula from elsewhere in one half is decided there, and does not
/// decide for our own display equation in the other.
#[test]
fn a_deletion_that_splits_a_paragraph_leaves_each_half_its_own_equations() {
    let region = |id: &str| {
        format!(
            r#"<text:changed-region text:id="{id}"><text:deletion><office:change-info><dc:creator xmlns:dc="http://purl.org/dc/elements/1.1/">Ada</dc:creator></office:change-info><text:p>gone one</text:p><text:p>gone two</text:p></text:deletion></text:changed-region>"#
        )
    };
    let lead = format!("<text:tracked-changes>{}{}</text:tracked-changes>", region("d1"), region("d2"));
    let ours =
        block_formula(&format!(r#"<mfrac><mi>a</mi><mi>b</mi></mfrac><annotation encoding="{}">a/b</annotation>"#, craft_math::mathml::UNICODEMATH));
    let theirs = block_formula("<msup><mi>x</mi><mn>2</mn></msup>");
    let paras = [
        format!(r#"Area: {} <text:change text:change-id="d1"/>where {} holds."#, formula_frame(1), formula_frame(2)),
        format!(r#"First {} <text:change text:change-id="d2"/>then {} here."#, formula_frame(3), formula_frame(4)),
    ];
    let back = formula_doc(&lead, &paras, &[ours.clone(), theirs.clone(), theirs, ours]);
    // Each host paragraph became two, with one equation each.
    let per_para: Vec<usize> = back.body.iter().filter_map(|b| b.as_para()).map(|p| p.objects.len()).collect();
    assert_eq!(per_para, [1, 1, 1, 1]);
    let display: Vec<bool> = equations(&back).into_iter().map(|(_, display)| display).collect();
    assert_eq!(display, [true, false, false, true]);
}

/// A display equation WordCraft wrote beside text (its own line of a paragraph, or with its
/// number) is still one when read back: its formula says which it is.
#[test]
fn our_own_display_equation_beside_text_stays_display() {
    let mut d = Document::new();
    d.body = vec![eq_para("Area: ", "a/b", true), eq_para("Inline ", "x^2", false)];
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(equations(&back), [("a/b".to_string(), true), ("x^2".to_string(), false)]);
}

/// Hidden text (`text:display="none"`) shows no words: a formula beside it alone is still alone
/// on its line, and beside text that shows it is part of the sentence.
#[test]
fn a_formula_beside_hidden_text_is_still_a_display_equation() {
    use crate::text::tests::{NS_T, zip_of};
    let math = block_formula("<mfrac><mn>1</mn><mn>2</mn></mfrac>");
    let paras: String = [r#"<text:span text:style-name="T1">unseen</text:span>"#, "<text:span>seen</text:span>"]
        .iter()
        .zip(1..)
        .map(|(span, n)| format!("<text:p>{span}{}</text:p>", formula_frame(n)))
        .collect();
    let content = format!(
        r#"<office:document-content {NS_T} xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"><office:automatic-styles><style:style style:name="T1" style:family="text"><style:text-properties text:display="none"/></style:style></office:automatic-styles><office:body><office:text>{paras}</office:text></office:body></office:document-content>"#
    );
    let back = import(&zip_of(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content.as_bytes()),
        ("Object 1/content.xml", math.as_bytes()),
        ("Object 2/content.xml", math.as_bytes()),
    ]))
    .unwrap();
    let display: Vec<bool> = equations(&back).into_iter().map(|(_, display)| display).collect();
    assert_eq!(display, [true, false]);
}
