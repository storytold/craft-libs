//! Where the layer properties and the renderer's optional-content reading mean the same thing, and
//! where they do not. Each table row is one file, read by `optional_content::properties` and drawn
//! by the renderer (the vendored interpreter), which must agree on whether the layer shows.
#![cfg(feature = "raster")]

use std::sync::Arc;

use craft_pdf::cos::{Document, ObjRef};
use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::optional_content::{LayerError, OutputState, all_properties, properties};
use craft_pdf::raster::{self, Options, RenderCache};
use craft_pdf::testing::Pdf;

/// The layer is object 5; objects from 6 on are `extra`.
const LAYER: ObjRef = ObjRef::new(5, 0);

/// A 100 x 100 page that fills a red square on layer `5 0 R` with `/OC`.
fn file(ocp: &str, group_entries: &str, extra: &[&str]) -> Vec<u8> {
    Pdf::new()
        .obj(format!("<< /Type /Catalog /Pages 2 0 R /OCProperties {ocp} >>"))
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Properties << /L1 5 0 R >> >> >>")
        .stream("", b"/OC /L1 BDC 1 0 0 rg 0 0 100 100 re f EMC")
        .obj(format!("<< /Type /OCG /Name (Walls) {group_entries} >>"))
        .objs(extra)
        .build()
}

/// Whether the renderer draws the layer's content.
fn drawn(bytes: &[u8]) -> bool {
    drawn_with(bytes, &InterpreterSettings::default())
}

fn drawn_with(bytes: &[u8], settings: &InterpreterSettings) -> bool {
    let doc = craft_pdf::open_slice(bytes, None).unwrap();
    let options = Options { background: [255; 4], ..Default::default() };
    let raster = raster::render(&doc.pages()[0], &RenderCache::new(), settings, &options).unwrap();
    let pixel = &raster.bytes()[(50 * 100 + 50) * 4..][..3];
    pixel == [255, 0, 0]
}

fn shows_in_properties(bytes: &[u8]) -> bool {
    let doc = Document::open(Arc::new(bytes.to_vec())).unwrap();
    let read = properties(&doc, LAYER).unwrap();
    let all = all_properties(&doc).unwrap();
    assert_eq!(all.iter().find(|(layer, _)| *layer == LAYER), Some(&(LAYER, read.clone())), "read with every layer");
    read.visible
}

const VIEW_APP: &str = "<< /Event /View /Category [/View] /OCGs [5 0 R] >>";
const STREAM_APP: &str = "<< /Event /View /Category [/View] /OCGs [5 0 R] /Length 0 >>\nstream\n\nendstream";
const STREAM_USAGE: &str = "<< /View << /ViewState /OFF >> /Length 0 >>\nstream\n\nendstream";
const STREAM_VIEW: &str = "<< /ViewState /OFF /Length 0 >>\nstream\n\nendstream";
const VIEW_OFF: &str = "/Usage << /View << /ViewState /OFF >> >>";
const VIEW_ON: &str = "/Usage << /View << /ViewState /ON >> >>";

fn ocp(config: &str) -> String {
    format!("<< /OCGs [5 0 R] /D << {config} >> >>")
}

/// One file both read the same way: what the row shows, the catalog's `/OCProperties`, the group's
/// entries, the objects after the group, and whether the layer shows.
struct Row(&'static str, String, &'static str, Vec<&'static str>, bool);

fn same_meaning() -> Vec<Row> {
    let auto = |app: &str| format!("/AS [{app}]");
    vec![
        Row("no /D at all", "<< /OCGs [5 0 R] >>".into(), "", vec![], true),
        Row("an empty default configuration", ocp(""), "", vec![], true),
        Row("/BaseState /OFF", ocp("/BaseState /OFF"), "", vec![], false),
        Row("/BaseState /OFF, listed in /ON", ocp("/BaseState /OFF /ON [5 0 R]"), "", vec![], true),
        Row("/BaseState /ON, listed in /OFF", ocp("/OFF [5 0 R]"), "", vec![], false),
        Row("listed in /ON and /OFF: /OFF is read last", ocp("/ON [5 0 R] /OFF [5 0 R]"), "", vec![], false),
        Row("/BaseState /Unchanged is as /ON", ocp("/BaseState /Unchanged"), "", vec![], true),
        Row("/BaseState /Unchanged, listed in /OFF", ocp("/BaseState /Unchanged /OFF [5 0 R]"), "", vec![], false),
        Row("an unknown /BaseState is as /ON", ocp("/BaseState /Maybe"), "", vec![], true),
        Row("an indirect /ON array", ocp("/BaseState /OFF /ON 6 0 R"), "", vec!["[5 0 R]"], true),
        Row("a reference that leads to a reference is not the layer", ocp("/OFF [6 0 R]"), "", vec!["5 0 R"], true),
        Row("/Intent /Design changes nothing", ocp("/OFF [5 0 R]"), "/Intent /Design", vec![], false),
        Row("a view state OFF beats /ON", ocp(&format!("/ON [5 0 R] {}", auto(VIEW_APP))), VIEW_OFF, vec![], false),
        Row("a view state ON beats /OFF", ocp(&format!("/OFF [5 0 R] {}", auto(VIEW_APP))), VIEW_ON, vec![], true),
        Row("a view state without an application is not applied", ocp("/ON [5 0 R] /OFF []"), VIEW_OFF, vec![], true),
        Row(
            "an application for another event is not applied",
            ocp(&auto("<< /Event /Print /Category [/View] /OCGs [5 0 R] >>")),
            VIEW_OFF,
            vec![],
            true,
        ),
        Row(
            "an application for another category is not applied",
            ocp(&auto("<< /Event /View /Category [/Zoom] /OCGs [5 0 R] >>")),
            VIEW_OFF,
            vec![],
            true,
        ),
        Row("a bare /Category name is not an array", ocp(&auto("<< /Event /View /Category /View /OCGs [5 0 R] >>")), VIEW_OFF, vec![], true),
        Row("an indirect /Category array is read", ocp(&auto("<< /Event /View /Category 6 0 R /OCGs [5 0 R] >>")), VIEW_OFF, vec!["[/View]"], false),
        Row(
            "a category name through a reference is not read",
            ocp(&auto("<< /Event /View /Category [6 0 R] /OCGs [5 0 R] >>")),
            VIEW_OFF,
            vec!["/View"],
            true,
        ),
        Row("an indirect application is read", ocp(&auto("6 0 R")), VIEW_OFF, vec![VIEW_APP], false),
        Row("an application that is a stream is read", ocp("/AS [6 0 R]"), VIEW_OFF, vec![STREAM_APP], false),
        Row("a /Usage that is a stream is read", ocp(&auto(VIEW_APP)), "/Usage 6 0 R", vec![STREAM_USAGE], false),
        Row("a /View usage category that is a stream is read", ocp(&auto(VIEW_APP)), "/Usage << /View 6 0 R >>", vec![STREAM_VIEW], false),
        Row("an indirect /AS array is read", ocp("/AS 6 0 R"), VIEW_OFF, vec!["[<< /Event /View /Category [/View] /OCGs [5 0 R] >>]"], false),
        Row(
            "a view state that is neither ON nor OFF gives no state",
            ocp(&format!("/OFF [5 0 R] {}", auto(VIEW_APP))),
            "/Usage << /View << /ViewState /Maybe >> >>",
            vec![],
            false,
        ),
    ]
}

/// The limits of the View applications, with the last entry read and the first that is not.
fn same_limits() -> Vec<Row> {
    let auto = |app: &str| format!("/AS [{app}]");
    let many = |n: usize, filler: &str, real: &str| format!("/AS [{}{real}]", format!("{filler} ").repeat(n));
    vec![
        Row("the 256th application is read", ocp(&many(255, "null", VIEW_APP)), VIEW_OFF, vec![], false),
        Row("the 257th application is not", ocp(&many(256, "null", VIEW_APP)), VIEW_OFF, vec![], true),
        Row(
            "the 16th category is read",
            ocp(&auto(&format!("<< /Event /View /Category [{}/View] /OCGs [5 0 R] >>", "/Zoom ".repeat(15)))),
            VIEW_OFF,
            vec![],
            false,
        ),
        Row(
            "the 17th category is not",
            ocp(&auto(&format!("<< /Event /View /Category [{}/View] /OCGs [5 0 R] >>", "/Zoom ".repeat(16)))),
            VIEW_OFF,
            vec![],
            true,
        ),
        Row(
            "the 4096th group of the applications is read",
            ocp(&auto(&format!("<< /Event /View /Category [/View] /OCGs [{}5 0 R] >>", "null ".repeat(4095)))),
            VIEW_OFF,
            vec![],
            false,
        ),
        Row(
            "the 4097th group is not",
            ocp(&auto(&format!("<< /Event /View /Category [/View] /OCGs [{}5 0 R] >>", "null ".repeat(4096)))),
            VIEW_OFF,
            vec![],
            true,
        ),
    ]
}

#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn the_properties_and_the_renderer_agree_on_whether_a_layer_shows() {
    for Row(what, ocp, group, extra, shows) in same_meaning().into_iter().chain(same_limits()) {
        let bytes = file(&ocp, group, &extra);
        assert_eq!(shows_in_properties(&bytes), shows, "{what}: properties");
        assert_eq!(drawn(&bytes), shows, "{what}: renderer");
    }
}

/// The renderer hides a group that a list names even when `/OCGs` does not list it; the layer
/// properties are of the groups `/OCGs` lists only, and refuse any other.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_group_missing_from_ocgs_is_hidden_by_the_renderer_and_not_a_layer_to_the_properties() {
    let bytes = file("<< /OCGs [] /D << /OFF [5 0 R] >> >>", "", &[]);
    assert!(!drawn(&bytes), "the renderer reads /OFF whatever /OCGs lists");
    let doc = Document::open(Arc::new(bytes)).unwrap();
    assert_eq!(properties(&doc, LAYER), Err(LayerError::NotALayer(5, 0)));
}

/// The renderer reads the View event only. A print state, which the properties read for a layer an
/// application for the Print event lists, does not change what it draws.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_print_state_is_read_by_the_properties_and_not_by_the_renderer() {
    let config = ocp("/AS [<< /Event /Print /Category [/Print] /OCGs [5 0 R] >>]");
    let bytes = file(&config, "/Usage << /Print << /PrintState /OFF >> >>", &[]);
    assert!(drawn(&bytes), "the renderer draws the layer whatever its print state");
    let doc = Document::open(Arc::new(bytes)).unwrap();
    let layer = properties(&doc, LAYER).unwrap();
    assert!(layer.visible);
    assert_eq!(layer.print, OutputState::Never);
}

/// A visibility membership dictionary names groups for content to follow; it is not a layer, and
/// the renderer reads its policy where the properties read none.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_membership_dictionary_is_not_a_layer() {
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R] /D << /OFF [5 0 R] >> >> >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Properties << /L1 6 0 R >> >> >>")
        .stream("", b"/OC /L1 BDC 1 0 0 rg 0 0 100 100 re f EMC")
        .obj("<< /Type /OCG /Name (Walls) >>")
        .obj("<< /Type /OCMD /OCGs [5 0 R] /P /AllOff >>")
        .build();
    assert!(drawn(&bytes), "all of its groups are off, so /AllOff shows the content");
    let doc = Document::open(Arc::new(bytes)).unwrap();
    assert_eq!(properties(&doc, ObjRef::new(6, 0)), Err(LayerError::NotALayer(6, 0)));
    assert!(!properties(&doc, LAYER).unwrap().visible);
}

/// Same page as `file`, with the group's object given whole (`group_object`), so it can be a
/// reference or null, and a membership dictionary at object 6.
fn page_with_group_object(ocp: &str, group_object: &str, content_group: &str) -> Vec<u8> {
    Pdf::new()
        .obj(format!("<< /Type /Catalog /Pages 2 0 R /OCProperties {ocp} >>"))
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Properties << /L1 {content_group} >> >> >>"
        ))
        .stream("", b"/OC /L1 BDC 1 0 0 rg 0 0 100 100 re f EMC")
        .obj(group_object)
        .obj("<< /Type /OCG /Name (Walls) >>")
        .build()
}

/// A membership dictionary that `/OCGs` lists is still not a layer: the properties refuse it, and
/// refuse the edit, while the renderer reads it as content membership.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_membership_dictionary_that_ocgs_lists_is_still_not_a_layer() {
    let bytes = Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [5 0 R 6 0 R] /D << /OFF [6 0 R] >> >> >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Properties << /L1 6 0 R >> >> >>")
        .stream("", b"/OC /L1 BDC 1 0 0 rg 0 0 100 100 re f EMC")
        .obj("<< /Type /OCG /Name (Walls) >>")
        .obj("<< /Type /OCMD /OCGs [5 0 R] /P /AllOn >>")
        .build();
    assert!(drawn(&bytes), "the renderer shows content whose groups are all on, whatever /OFF lists");
    let mut doc = Document::open(Arc::new(bytes)).unwrap();
    let member = ObjRef::new(6, 0);
    assert_eq!(properties(&doc, member), Err(LayerError::NotALayer(6, 0)));
    let edit = craft_pdf::optional_content::LayerEdit { visible: Some(true), ..Default::default() };
    assert_eq!(craft_pdf::optional_content::set_properties(&mut doc, member, &edit), Err(LayerError::NotALayer(6, 0)));
    assert!(properties(&doc, LAYER).unwrap().visible);
}

/// A listed group whose object is null, a stream or only a reference to the group is not a layer
/// to the properties; the renderer hides the content by `/OFF`.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_listed_group_that_is_null_or_a_reference_is_not_a_layer_to_the_properties() {
    let ocp = "<< /OCGs [5 0 R] /D << /OFF [5 0 R] >> >>";
    let stream = "<< /Type /OCG /Name (Walls) /Length 0 >>\nstream\n\nendstream";
    for (what, object) in [("null", "null"), ("a reference", "6 0 R"), ("a stream", stream)] {
        let bytes = page_with_group_object(ocp, object, "5 0 R");
        assert!(!drawn(&bytes), "{what}: the renderer reads /OFF");
        let doc = Document::open(Arc::new(bytes)).unwrap();
        assert_eq!(properties(&doc, LAYER), Err(LayerError::NotALayer(5, 0)), "{what}");
    }
}

/// With its view auto state off, as for output made for printing, the renderer draws the layer a
/// View application hides; the properties always apply the state.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn the_view_state_is_applied_by_the_properties_and_by_the_renderer_only_when_its_setting_is_on() {
    let bytes = file(&ocp(&format!("/AS [{VIEW_APP}]")), VIEW_OFF, &[]);
    assert!(!shows_in_properties(&bytes));
    assert!(!drawn(&bytes), "on by default");
    let off = InterpreterSettings { view_auto_state: false, ..Default::default() };
    assert!(drawn_with(&bytes, &off), "the renderer then reads /ON and /OFF alone");
}

/// The renderer has no notion of a locked layer; the properties read it.
#[cfg_attr(not(target_arch = "wasm32"), test)]
#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
fn a_locked_layer_is_read_by_the_properties_and_drawn_as_any_other() {
    let bytes = file(&ocp("/Locked [5 0 R]"), "", &[]);
    assert!(drawn(&bytes));
    let doc = Document::open(Arc::new(bytes)).unwrap();
    assert!(properties(&doc, LAYER).unwrap().locked);
}
