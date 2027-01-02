//! What the renderer draws for content that names optional content: a marked-content sequence, a
//! form or image, an annotation's appearance, and a membership dictionary with its policy and
//! visibility expression. Only the renderer reads these; `optional_content` reads the groups and
//! the default configuration, and `tests/optional_content/renderer.rs` compares those.
//! Each table row is one file and whether its red square shows.
#![cfg(feature = "raster")]

use craft_pdf::testing::Pdf;

use super::renderer::drawn;

/// Objects 1 to 4 are the catalog, the page tree, the page and its contents; object 5 is a layer
/// that is off, 6 one that is on, and from 7 on the file's own `extra` objects.
const OFF: &str = "5 0 R";
const ON: &str = "6 0 R";
const RED: &str = "1 0 0 rg 0 0 100 100 re f";
const CONFIG: &str = "<< /OCGs [5 0 R 6 0 R] /D << /OFF [5 0 R] >> >>";

/// A stream object's body.
fn stream(dict: &str, data: &str) -> String {
    format!("<< {dict} /Length {} >>\nstream\n{data}\nendstream", data.len())
}

/// A 100 x 100 page with one red square, painted as `content`.
struct Page {
    content: String,
    properties: String,
    xobjects: String,
    annots: String,
    ocp: String,
    extra: Vec<String>,
}

impl Page {
    fn new(content: &str) -> Self {
        Self {
            content: content.into(),
            properties: String::new(),
            xobjects: String::new(),
            annots: String::new(),
            ocp: CONFIG.into(),
            extra: Vec::new(),
        }
    }

    /// The square inside `/OC /M BDC ... EMC`, with `M` in the page's properties as `value`.
    fn named(value: &str) -> Self {
        let mut page = Self::new(&format!("/OC /M BDC {RED} EMC"));
        page.properties = format!("/M {value}");
        page
    }

    /// The square inside a membership dictionary with `entries`, object 7, which lists its groups;
    /// object 8 is a layer that is on and that `/OCGs` does not list.
    fn membership(entries: &str) -> Self {
        let mut page = Self::named("7 0 R");
        page.extra = vec![format!("<< /Type /OCMD {entries} >>"), "<< /Type /OCG /Name (Loose) >>".into()];
        page
    }

    fn with(mut self, extra: &[&str]) -> Self {
        self.extra.extend(extra.iter().map(|s| s.to_string()));
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let resources = format!("<< /Properties << {} >> /XObject << {} >> >>", self.properties, self.xobjects);
        let annots = if self.annots.is_empty() { String::new() } else { format!("/Annots [{}]", self.annots) };
        Pdf::new()
            .obj(format!("<< /Type /Catalog /Pages 2 0 R /OCProperties {} >>", self.ocp))
            .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
            .obj(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources {resources} {annots} >>"))
            .stream("", self.content.as_bytes())
            .obj("<< /Type /OCG /Name (Off) >>")
            .obj("<< /Type /OCG /Name (On) >>")
            .objs(&self.extra)
            .build()
    }
}

fn check(rows: Vec<(String, Page, bool)>) {
    for (what, page, shows) in rows {
        assert_eq!(drawn(&page.bytes()), shows, "{what}");
    }
}

fn row(what: &str, entries: &str, shows: bool) -> (String, Page, bool) {
    (what.into(), Page::membership(entries), shows)
}

fn row_with(what: &str, entries: &str, extra: &[&str], shows: bool) -> (String, Page, bool) {
    (what.into(), Page::membership(entries).with(extra), shows)
}

/// Whether a policy shows content whose groups are in these states (`true` is on).
fn policy_shows(policy: &str, states: &[bool]) -> bool {
    match policy {
        "AllOn" => states.iter().all(|on| *on),
        "AnyOn" => states.iter().any(|on| *on),
        "AnyOff" => states.iter().any(|on| !*on),
        _ => states.iter().all(|on| !*on),
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_membership_policy_follows_the_states_of_its_groups() {
    let sets: [(&str, &[bool]); 3] = [("5 0 R", &[false]), ("6 0 R", &[true]), ("5 0 R 6 0 R", &[false, true])];
    for (groups, states) in sets {
        for policy in ["AllOn", "AnyOn", "AnyOff", "AllOff"] {
            let page = Page::membership(&format!("/OCGs [{groups}] /P /{policy}"));
            assert_eq!(drawn(&page.bytes()), policy_shows(policy, states), "/{policy} over [{groups}]");
        }
        let page = Page::membership(&format!("/OCGs [{groups}]"));
        assert_eq!(drawn(&page.bytes()), policy_shows("AnyOn", states), "no policy is /AnyOn over [{groups}]");
    }
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_membership_dictionary_that_is_missing_or_malformed_reads_as_far_as_it_can() {
    check(vec![
        row("an unknown policy is /AnyOn: a group is on", "/OCGs [5 0 R 6 0 R] /P /Maybe", true),
        row("an unknown policy is /AnyOn: no group is on", "/OCGs [5 0 R] /P /Maybe", false),
        row("a policy that is a string is /AnyOn", "/OCGs [5 0 R] /P (AllOff)", false),
        row("a policy is case sensitive: /allon is /AnyOn, not /AllOn", "/OCGs [5 0 R 6 0 R] /P /allon", true),
        row("no /OCGs shows the content", "/P /AllOn", true),
        row("an empty /OCGs shows it, whatever the policy", "/OCGs [] /P /AllOff", true),
        row("a null /OCGs shows it", "/OCGs null /P /AnyOn", true),
        row("an /OCGs that is a number shows it", "/OCGs 42 /P /AnyOn", true),
        row("an /OCGs of nothing but non-references shows it", "/OCGs [null 42 (x)] /P /AnyOn", true),
        row("entries that are not references are skipped", "/OCGs [null 5 0 R] /P /AnyOn", false),
        row("a single reference is one group: off", "/OCGs 5 0 R", false),
        row("a single reference is one group: on", "/OCGs 6 0 R", true),
        row_with("an /OCGs that is a reference to an array is read", "/OCGs 9 0 R", &["[5 0 R]"], false),
        row_with("a reference to a reference is not the group: it is not off", "/OCGs [9 0 R]", &["5 0 R"], true),
        row("a reference to nothing is a group that is not off", "/OCGs [99 0 R] /P /AllOn", true),
        row("a generation other than the group's is another group", "/OCGs [5 1 R] /P /AllOn", true),
        row("a group /OCGs does not list is read by the lists: on", "/OCGs [8 0 R] /P /AllOn", true),
        row("a group /OCGs does not list and no list names is on: /AnyOff hides", "/OCGs [8 0 R] /P /AnyOff", false),
    ]);
    let mut page = Page::membership("/OCGs [8 0 R] /P /AnyOff");
    page.ocp = "<< /OCGs [5 0 R 6 0 R] /D << /OFF [5 0 R 8 0 R] >> >>".into();
    assert!(drawn(&page.bytes()), "a group /OCGs does not list is off when /OFF names it: /AnyOff shows");
    let unlisted = "<< /OCGs [6 0 R] /D << /OFF [5 0 R] >> >>";
    let mut page = Page::membership("/OCGs [5 0 R] /P /AnyOn");
    page.ocp = unlisted.into();
    assert!(!drawn(&page.bytes()), "/OFF hides a group that /OCGs does not list, for a policy as for a group");
    let mut page = Page::named(OFF);
    page.ocp = unlisted.into();
    assert!(!drawn(&page.bytes()), "and for content that names the group");
}

/// A dictionary without `/Type /OCMD` in the properties is read as a group, by its reference: the
/// entries a membership dictionary has are not read.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_membership_dictionary_without_its_type_is_read_as_a_group() {
    let mut page = Page::named("7 0 R").with(&["<< /OCGs [5 0 R] /P /AllOn >>"]);
    assert!(drawn(&page.bytes()), "not off, whatever it lists");
    page.ocp = "<< /OCGs [5 0 R 6 0 R 7 0 R] /D << /OFF [7 0 R] >> >>".into();
    assert!(!drawn(&page.bytes()), "off when the lists say it is");
    page.ocp = "<< /OCGs [5 0 R 6 0 R 7 0 R] /D << /BaseState /OFF /ON [5 0 R 6 0 R] >> >>".into();
    assert!(!drawn(&page.bytes()), "off by /BaseState /OFF when /OCGs lists it");
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_visibility_expression_combines_its_groups_and_the_expressions_inside_it() {
    check(vec![
        row("and of an off and an on group", "/VE [/And 5 0 R 6 0 R]", false),
        row("and of on groups", "/VE [/And 6 0 R 6 0 R]", true),
        row("and of one operand is that operand", "/VE [/And 5 0 R]", false),
        row("or of an off and an on group", "/VE [/Or 5 0 R 6 0 R]", true),
        row("or of off groups", "/VE [/Or 5 0 R 5 0 R]", false),
        row("or of one operand is that operand", "/VE [/Or 6 0 R]", true),
        row("not of an off group", "/VE [/Not 5 0 R]", true),
        row("not of an on group", "/VE [/Not 6 0 R]", false),
        row("not of an expression", "/VE [/Not [/Or 5 0 R 6 0 R]]", false),
        row("an expression inside an expression", "/VE [/Or [/And 5 0 R 6 0 R] 6 0 R]", true),
        row("an expression beside a group", "/VE [/And [/Not 5 0 R] 6 0 R]", true),
        row_with("an expression that is a reference to an array is read", "/VE 9 0 R", &["[/Not 5 0 R]"], true),
        row("the expression decides over /OCGs and /P: shown", "/OCGs [5 0 R] /P /AllOn /VE [/Not 5 0 R]", true),
        row("the expression decides over /OCGs and /P: hidden", "/OCGs [6 0 R] /P /AnyOn /VE [/Not 6 0 R]", false),
    ]);
}

/// Each of these is no expression, so `/OCGs` and `/P` decide instead; they name an off group
/// under `/AnyOn`, which hides the content, where a reader that made the best of the expression
/// would show it.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_malformed_visibility_expression_is_ignored_and_the_groups_and_policy_decide() {
    let fallback = "/OCGs [5 0 R] /P /AnyOn";
    let malformed = [
        ("an empty expression", "[]"),
        ("an expression with no operator", "[6 0 R]"),
        ("an operator that is a reference", "[9 0 R 6 0 R]"),
        ("an operator that is a string", "[(Or) 6 0 R]"),
        ("an unknown operator", "[/Xor 6 0 R]"),
        ("an operator in another case", "[/or 6 0 R]"),
        ("and without an operand", "[/And]"),
        ("not with two operands", "[/Not 5 0 R 6 0 R]"),
        ("an operand that is a number", "[/Or 6 0 R 42]"),
        ("an operand that is null", "[/Or 6 0 R null]"),
        ("an operand that is a name", "[/Or 6 0 R /On]"),
        ("an operand that is a dictionary", "[/Or 6 0 R << /Type /OCG >>]"),
        ("a group /OCGs does not list", "[/Or 8 0 R]"),
        ("a reference to nothing", "[/Or 99 0 R]"),
        ("a reference to a reference to a group", "[/Or 10 0 R]"),
        ("a malformed expression inside one", "[/Or 6 0 R [/Xor 6 0 R]]"),
        ("an empty expression inside one", "[/Or 6 0 R []]"),
    ];
    for (what, expression) in malformed {
        let page = Page::membership(&format!("{fallback} /VE {expression}")).with(&["/Or", "6 0 R"]);
        assert!(!drawn(&page.bytes()), "{what}: the groups and policy decide");
    }
    // Read as an expression, each of these would hide the content where the fallback shows it.
    let shown = "/OCGs [6 0 R] /P /AnyOn";
    for (what, expression) in
        [("or without an operand", "[/Or]"), ("not without an operand", "[/Not]"), ("not with one group twice", "[/Not 6 0 R 6 0 R]")]
    {
        let page = Page::membership(&format!("{shown} /VE {expression}"));
        assert!(drawn(&page.bytes()), "{what}: the groups and policy decide");
    }
    check(vec![
        row("an expression that is a name is ignored", "/OCGs [5 0 R] /P /AnyOn /VE /Or", false),
        row("an expression that is null is ignored", "/OCGs [5 0 R] /P /AnyOn /VE null", false),
        row("an expression that is a dictionary is ignored", "/OCGs [5 0 R] /P /AnyOn /VE << /Or 6 0 R >>", false),
        row("without a fallback the content shows", "/VE [/Xor 6 0 R]", true),
    ]);
}

/// `n` expressions of `/Not` around the layer that is off, which the content names.
fn nested_not(n: usize) -> String {
    format!("{}5 0 R{}", "[/Not ".repeat(n), "]".repeat(n))
}

/// The outermost expression is the first of the 33 a reader evaluates, and one more is malformed.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_visibility_expression_nested_past_the_limit_is_ignored() {
    let fallback = "/OCGs [5 0 R] /P /AnyOn";
    for n in [1, 2, 33, 34, 35, 100] {
        let page = Page::membership(&format!("{fallback} /VE {}", nested_not(n)));
        // An odd number of `/Not` around a layer that is off shows the content once it is read;
        // past the limit the expression is ignored and the fallback hides it.
        let shows = n <= 33 && n % 2 == 1;
        assert_eq!(drawn(&page.bytes()), shows, "{n} nested expressions");
    }
    // Around a group that is on, with a fallback that hides: read shows, ignored hides, at any depth.
    for n in [1, 32, 33, 34, 35] {
        let nested = format!("{}6 0 R{}", "[/Or ".repeat(n), "]".repeat(n));
        let page = Page::membership(&format!("{fallback} /VE {nested}"));
        assert_eq!(drawn(&page.bytes()), n <= 33, "{n} nested /Or expressions");
    }
}

/// Only the tag `/OC` makes marked content optional (ISO 32000-2, 14.6 and 8.11.3.2); another tag
/// with the same property list is plain marked content and shows whatever the group's state.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn only_the_oc_tag_makes_marked_content_optional() {
    let square = |colour: &str, x: u32| format!("{colour} rg {x} 0 50 100 re f");
    let painted = |content: &str| {
        let mut page = Page::new(content);
        page.properties = format!("/Off {OFF} /On {ON} /Ocmd 7 0 R");
        page.extra = vec!["<< /Type /OCMD /OCGs [5 0 R] >>".into()];
        super::renderer::pixels(&page.bytes())
    };
    let (red, blue, white) = ([255, 0, 0], [0, 0, 255], [255, 255, 255]);
    let left = |tag: &str, property: &str| painted(&format!("/{tag} {property} BDC {} EMC", square("1 0 0", 0))).0;
    assert_eq!(left("OC", "/Off"), white, "the /OC tag over a group that is off hides");
    assert_eq!(left("OC", "/On"), red, "the /OC tag over a group that is on shows");
    assert_eq!(left("Span", "/Off"), red, "another tag over a group that is off shows");
    assert_eq!(left("Span", "/Ocmd"), red, "another tag over a membership dictionary that hides shows");
    assert_eq!(left("OC", "/Ocmd"), white, "the /OC tag over the same membership dictionary hides");
    assert_eq!(left("OC", "<< /OC 5 0 R >>"), white, "the /OC tag with the group inline hides");
    assert_eq!(left("Span", "<< /OC 5 0 R >>"), red, "another tag with the group inline shows");
    let nested = painted(&format!("/OC /On BDC /Span /Off BDC {} EMC /OC /Off BDC {} EMC EMC", square("1 0 0", 0), square("0 0 1", 50)));
    assert_eq!(nested, (red, white), "a sequence of another tag shows, and its EMC closes only itself");
    let inside = painted(&format!("/OC /Off BDC /Span /On BDC {} EMC EMC {}", square("1 0 0", 0), square("0 0 1", 50)));
    assert_eq!(inside, (white, blue), "inside a hidden sequence it stays hidden; the content after shows");
}

/// A membership dictionary written in place in `/Resources /Properties` is evaluated like one
/// given by reference; a dictionary there that is not a membership dictionary has no state to read.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_membership_dictionary_written_in_the_properties_is_evaluated() {
    let direct = |entries: &str| format!("<< /Type /OCMD {entries} >>");
    let rows = [
        ("a group that is off hides", direct("/OCGs [5 0 R]"), false),
        ("a group that is on shows", direct("/OCGs [6 0 R]"), true),
        ("/AllOn over an off and an on group hides", direct("/OCGs [5 0 R 6 0 R] /P /AllOn"), false),
        ("/AnyOn over an off and an on group shows", direct("/OCGs [5 0 R 6 0 R] /P /AnyOn"), true),
        ("/AllOff over an off group shows", direct("/OCGs [5 0 R] /P /AllOff"), true),
        ("/AllOff over an on group hides", direct("/OCGs [6 0 R] /P /AllOff"), false),
        ("an expression over an off group hides", direct("/VE [/Or 5 0 R]"), false),
        ("an expression of not an off group shows", direct("/VE [/Not 5 0 R]"), true),
        ("no groups shows", direct(""), true),
        ("a dictionary with no type shows", "<< /OCGs [5 0 R] /P /AnyOn >>".into(), true),
        ("a group written in place shows", "<< /Type /OCG /Name (D) >>".into(), true),
        ("a dictionary of another type shows", "<< /Type /Foo /OCGs [5 0 R] >>".into(), true),
    ];
    for (what, value, shows) in rows {
        assert_eq!(drawn(&Page::named(&value).bytes()), shows, "{what}");
    }
    let mut base_off = Page::named(&direct("/OCGs [5 0 R 6 0 R] /P /AllOff"));
    base_off.ocp = "<< /OCGs [5 0 R 6 0 R] /D << /BaseState /OFF >> >>".into();
    assert!(drawn(&base_off.bytes()), "the base state turns the listed groups off, so /AllOff shows");
    base_off.ocp = "<< /OCGs [5 0 R 6 0 R] /D << /BaseState /OFF /ON [6 0 R] >> >>".into();
    assert!(!drawn(&base_off.bytes()), "a group turned on again breaks /AllOff");
}

/// Object 9 on: `n` expressions in a row, the first in the `/VE` itself and each of the others an
/// object naming the next, the last one over the group that is on.
fn chain_by_reference(n: usize) -> (String, Vec<String>) {
    let objects = (1..n).map(|i| if i + 1 < n { format!("[/Or {} 0 R]", 9 + i) } else { "[/Or 6 0 R]".into() }).collect();
    (if n == 1 { "[/Or 6 0 R]".into() } else { "[/Or 9 0 R]".into() }, objects)
}

/// A nested expression given by reference is read like one written in place, to the same depth; a
/// cycle is malformed, so `/OCGs` and `/P` decide.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_visibility_expression_given_by_reference_is_read_to_the_same_depth() {
    let hides = "/OCGs [5 0 R] /P /AnyOn";
    let shows = "/OCGs [6 0 R] /P /AnyOn";
    let drawn_with =
        |fallback: &str, expression: &str, objects: &[&str]| drawn(&Page::membership(&format!("{fallback} /VE {expression}")).with(objects).bytes());
    assert!(drawn_with(hides, "[/Or 9 0 R]", &["[/Or 6 0 R]"]), "an expression by reference over a group that is on shows");
    assert!(!drawn_with(shows, "[/Or 9 0 R]", &["[/Or 5 0 R]"]), "over a group that is off it hides, where the fallback shows");
    assert!(drawn_with(hides, "[/And [/Not 9 0 R] 6 0 R]", &["[/Or 5 0 R]"]), "beside a group and inside an expression written in place");
    assert!(drawn_with(hides, "9 0 R", &["[/Not 10 0 R]", "[/Or 5 0 R]"]), "the expression itself and one inside it, both by reference");
    // A cycle is malformed: the groups and policy decide, whichever way they would.
    for (what, expression, objects) in [
        ("an array naming itself", "[/Or 9 0 R]", vec!["[/Or 9 0 R]"]),
        ("two arrays naming each other", "[/Or 9 0 R]", vec!["[/Or 10 0 R]", "[/Or 9 0 R]"]),
        ("a cycle beside a group that is on", "[/Or 6 0 R 9 0 R]", vec!["[/Or 9 0 R]"]),
        ("the expression itself in a cycle", "9 0 R", vec!["[/Or 6 0 R 9 0 R]"]),
    ] {
        assert!(!drawn_with(hides, expression, &objects), "{what}: the fallback hides");
        assert!(drawn_with(shows, expression, &objects), "{what}: the fallback shows");
    }
    // The same object twice, not inside itself, is no cycle.
    assert!(drawn_with(hides, "[/And 9 0 R 9 0 R]", &["[/Or 6 0 R]"]), "one object used twice is read twice");
    // A reference does not take an expression past the limit: 33 arrays are read, 34 are not.
    for n in [1, 2, 32, 33, 34, 35, 100] {
        let (expression, objects) = chain_by_reference(n);
        let objects: Vec<&str> = objects.iter().map(String::as_str).collect();
        assert_eq!(drawn_with(hides, &expression, &objects), n <= 33, "{n} nested expressions, all but the first by reference");
    }
    // An object read near the top counts its full depth again where a deeper expression names it:
    // objects 9 to 28 are a chain of 20, and a second chain of `n` leads to it.
    for n in [1, 11, 12, 13, 20] {
        let (_, mut objects) = chain_by_reference(21);
        objects.extend((0..n).map(|i| format!("[/Or {} 0 R]", if i + 1 < n { 30 + i } else { 9 })));
        let objects: Vec<&str> = objects.iter().map(String::as_str).collect();
        for expression in ["[/Or 9 0 R 29 0 R]", "[/Or 29 0 R 9 0 R]"] {
            assert_eq!(drawn_with(hides, expression, &objects), n <= 12, "{expression}, the second chain {n} long");
        }
    }
}

/// Expressions may share operands by reference, so a few objects can describe a tree of billions.
/// Each object is read once; read again wherever it is named, this page would not finish.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn expressions_that_share_operands_are_each_read_once() {
    let objects: Vec<String> = (10..40).map(|next| format!("[/Or {next} 0 R {next} 0 R]")).chain(["[/Or 6 0 R]".into()]).collect();
    let objects: Vec<&str> = objects.iter().map(String::as_str).collect();
    assert!(drawn(&Page::membership("/OCGs [5 0 R] /P /AnyOn /VE [/Or 9 0 R]").with(&objects).bytes()));
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn content_finds_its_group_through_the_page_properties() {
    let mut no_properties = Page::named(OFF);
    no_properties.properties = String::new();
    let mut other_name = Page::new(&format!("/OC /Other BDC {RED} EMC"));
    other_name.properties = format!("/M {OFF}");
    check(vec![
        ("a group that is off hides it".into(), Page::named(OFF), false),
        ("a group that is on shows it".into(), Page::named(ON), true),
        ("a name the properties do not have shows it".into(), other_name, true),
        ("a page without properties shows it".into(), no_properties, true),
        ("a null entry shows it".into(), Page::named("null"), true),
        ("a group that is not listed by any list shows it".into(), Page::named("8 0 R").with(&["<< /Type /OCG /Name (Loose) >>"]), true),
        ("a group written directly has no reference to be off by".into(), Page::named("<< /Type /OCG /Name (Direct) >>"), true),
    ]);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_sequence_is_hidden_by_the_sequences_around_it() {
    let square = |colour: &str, x: u32| format!("{colour} rg {x} 0 50 100 re f");
    let page = |content: String| {
        let mut page = Page::new(&content);
        page.properties = format!("/Off {OFF} /On {ON}");
        page
    };
    let painted = |content: &str| super::renderer::pixels(&page(content.into()).bytes());
    // Left half red in a sequence that is on, right half blue in one inside it.
    let inner =
        |outer: &str, inside: &str| painted(&format!("/OC /{outer} BDC {} /OC /{inside} BDC {} EMC EMC", square("1 0 0", 0), square("0 0 1", 50)));
    assert_eq!(inner("On", "On"), ([255, 0, 0], [0, 0, 255]), "both on");
    assert_eq!(inner("On", "Off"), ([255, 0, 0], [255, 255, 255]), "the inner one off hides its part only");
    assert_eq!(inner("Off", "On"), ([255, 255, 255], [255, 255, 255]), "the outer one off hides what is inside it");
    let plain = painted(&format!("/OC /Off BDC /Span BMC {} EMC EMC", square("0 0 1", 50)));
    assert_eq!(plain.1, [255, 255, 255], "a sequence with no group inside one that is off is hidden with it");
    let after = painted(&format!("/OC /Off BDC {} EMC {}", square("1 0 0", 0), square("0 0 1", 50)));
    assert_eq!(after, ([255, 255, 255], [0, 0, 255]), "the content after it shows");
}

/// An image 1 x 1 in red.
fn red_image(oc: &str) -> String {
    stream(
        &format!("/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode {oc}"),
        "FF0000>",
    )
}

fn form(oc: &str, content: &str) -> String {
    stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 100 100] {oc}"), content)
}

/// `Do`, the form or image that is object 7, with `oc` as its `/OC`.
fn xobject(object: String) -> Page {
    let mut page = Page::new("q 100 0 0 100 0 0 cm /X Do Q");
    page.xobjects = "/X 7 0 R".into();
    page.extra = vec![object];
    page
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_form_or_image_is_shown_or_hidden_by_its_own_group() {
    let member = |entries: &str| format!("<< /Type /OCMD {entries} >>");
    let mut rows: Vec<(String, Page, bool)> = Vec::new();
    for (kind, object) in [("form", (|oc: &str| form(oc, RED)) as fn(&str) -> String), ("image", red_image)] {
        rows.extend([
            (format!("a {kind} with no /OC shows"), xobject(object("")), true),
            (format!("a {kind} of a group that is off is hidden"), xobject(object("/OC 5 0 R")), false),
            (format!("a {kind} of a group that is on shows"), xobject(object("/OC 6 0 R")), true),
            (format!("a {kind} with a null /OC shows"), xobject(object("/OC null")), true),
            (format!("a {kind} with an /OC that is a number shows"), xobject(object("/OC 42")), true),
            (format!("a {kind} with an /OC that names nothing shows"), xobject(object("/OC 99 0 R")), true),
            (
                format!("a {kind} of a membership dictionary follows it: hidden"),
                xobject(object("/OC 8 0 R")).with(&[&member("/OCGs [5 0 R] /P /AnyOn")]),
                false,
            ),
            (
                format!("a {kind} of a membership dictionary follows it: shown"),
                xobject(object("/OC 8 0 R")).with(&[&member("/VE [/Not 5 0 R]")]),
                true,
            ),
            (
                format!("a {kind} with a membership dictionary written in place: hidden"),
                xobject(object("/OC << /Type /OCMD /OCGs [5 0 R] >>")),
                false,
            ),
            (format!("a {kind} with a membership dictionary written in place: shown"), xobject(object("/OC << /Type /OCMD /OCGs [6 0 R] >>")), true),
            (
                format!("a {kind} with a dictionary written in place and no /Type is a membership dictionary: hidden"),
                xobject(object("/OC << /OCGs [5 0 R] >>")),
                false,
            ),
            (
                format!("a {kind} with a dictionary written in place and no /Type is a membership dictionary: shown"),
                xobject(object("/OC << /OCGs [6 0 R] >>")),
                true,
            ),
        ]);
    }
    check(rows);
}

/// A sequence inside a form names its group in the form's own resources, and in the page's only
/// when the form has none.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_form_without_resources_names_its_groups_in_the_pages() {
    let sequence = format!("/OC /M BDC {RED} EMC");
    let mut bare = xobject(form("", &sequence));
    bare.properties = format!("/M {OFF}");
    let mut own = xobject(form("/Resources << /Properties << /Other 6 0 R >> >>", &sequence));
    own.properties = format!("/M {OFF}");
    check(vec![
        ("a form with no resources reads the page's properties".into(), bare, false),
        ("a form with resources of its own does not".into(), own, true),
    ]);
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_form_and_what_is_inside_it_both_decide() {
    let inside =
        |oc: &str, inner: &str| xobject(form(&format!("{oc} /Resources << /Properties << /M {inner} >> >>"), &format!("/OC /M BDC {RED} EMC")));
    check(vec![
        ("a form that shows, with a sequence that is off inside".into(), inside("/OC 6 0 R", OFF), false),
        ("a form that is off, with a sequence that is on inside".into(), inside("/OC 5 0 R", ON), false),
        ("a form that shows, with a sequence that is on inside".into(), inside("/OC 6 0 R", ON), true),
        ("a form with no group, with a sequence that is on inside".into(), inside("", ON), true),
        ("a form with no group, with a sequence that is off inside".into(), inside("", OFF), false),
    ]);
}

/// The annotation's appearance stream, as object 7.
fn annotation(appearance_oc: &str, annotation_entries: &str) -> Page {
    let mut page = Page::new("");
    page.annots = format!("<< /Type /Annot /Subtype /Square /Rect [0 0 100 100] /AP << /N 7 0 R >> {annotation_entries} >>");
    page.extra = vec![form(appearance_oc, RED)];
    page
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn an_annotation_appearance_is_hidden_by_its_own_group() {
    check(vec![
        ("an appearance with no group shows".into(), annotation("", ""), true),
        ("an appearance of a group that is on shows".into(), annotation("/OC 6 0 R", ""), true),
        ("an appearance of a group that is off is hidden".into(), annotation("/OC 5 0 R", ""), false),
    ]);
}
