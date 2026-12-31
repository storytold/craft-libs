//! Where the layer properties and the renderer's optional-content reading mean the same thing, and
//! where they do not. Each table row is one file, read by `optional_content::properties` and drawn
//! by the renderer (the vendored interpreter), which must agree on whether the layer shows.
#![cfg(feature = "raster")]

use std::sync::Arc;

use craft_pdf::cos::{Document, ObjRef};
use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::optional_content::{LayerError, OutputState, properties};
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
    let doc = craft_pdf::open_slice(bytes, None).unwrap();
    let options = Options { background: [255; 4], ..Default::default() };
    let raster = raster::render(&doc.pages()[0], &RenderCache::new(), &InterpreterSettings::default(), &options).unwrap();
    let pixel = &raster.bytes()[(50 * 100 + 50) * 4..][..3];
    pixel == [255, 0, 0]
}

fn shows_in_properties(bytes: &[u8]) -> bool {
    let doc = Document::open(Arc::new(bytes.to_vec())).unwrap();
    properties(&doc, LAYER).unwrap().visible
}

const VIEW_APP: &str = "<< /Event /View /Category [/View] /OCGs [5 0 R] >>";
const VIEW_OFF: &str = "/Usage << /View << /ViewState /OFF >> >>";
const VIEW_ON: &str = "/Usage << /View << /ViewState /ON >> >>";

fn ocp(config: &str) -> String {
    format!("<< /OCGs [5 0 R] /D << {config} >> >>")
}

/// Rows both read the same way: (what the row shows, the default configuration's entries, the
/// group's entries, the objects after the group, whether the layer shows).
#[allow(clippy::type_complexity)]
fn same_meaning() -> Vec<(&'static str, String, &'static str, Vec<&'static str>, bool)> {
    let auto = |app: &str| format!("/AS [{app}]");
    let many = |n: usize, filler: &str, real: &str| format!("/AS [{}{real}]", format!("{filler} ").repeat(n));
    vec![
        ("no /D at all", "<< /OCGs [5 0 R] >>".into(), "", vec![], true),
        ("an empty default configuration", ocp(""), "", vec![], true),
        ("/BaseState /OFF", ocp("/BaseState /OFF"), "", vec![], false),
        ("/BaseState /OFF, listed in /ON", ocp("/BaseState /OFF /ON [5 0 R]"), "", vec![], true),
        ("/BaseState /ON, listed in /OFF", ocp("/OFF [5 0 R]"), "", vec![], false),
        ("listed in /ON and /OFF: /OFF is read last", ocp("/ON [5 0 R] /OFF [5 0 R]"), "", vec![], false),
        ("/BaseState /Unchanged is as /ON", ocp("/BaseState /Unchanged"), "", vec![], true),
        ("/BaseState /Unchanged, listed in /OFF", ocp("/BaseState /Unchanged /OFF [5 0 R]"), "", vec![], false),
        ("an unknown /BaseState is as /ON", ocp("/BaseState /Maybe"), "", vec![], true),
        ("an indirect /ON array", ocp("/BaseState /OFF /ON 6 0 R"), "", vec!["[5 0 R]"], true),
        ("a reference that leads to a reference is not the layer", ocp("/OFF [6 0 R]"), "", vec!["5 0 R"], true),
        ("/Intent /Design changes nothing", ocp("/OFF [5 0 R]"), "/Intent /Design", vec![], false),
        ("a view state OFF beats /ON", ocp(&format!("/ON [5 0 R] {}", auto(VIEW_APP))), VIEW_OFF, vec![], false),
        ("a view state ON beats /OFF", ocp(&format!("/OFF [5 0 R] {}", auto(VIEW_APP))), VIEW_ON, vec![], true),
        ("a view state without an application is not applied", ocp("/ON [5 0 R] /OFF []"), VIEW_OFF, vec![], true),
        (
            "an application for another event is not applied",
            ocp(&auto("<< /Event /Print /Category [/View] /OCGs [5 0 R] >>")),
            VIEW_OFF,
            vec![],
            true,
        ),
        (
            "an application for another category is not applied",
            ocp(&auto("<< /Event /View /Category [/Zoom] /OCGs [5 0 R] >>")),
            VIEW_OFF,
            vec![],
            true,
        ),
        ("a bare /Category name is not an array", ocp(&auto("<< /Event /View /Category /View /OCGs [5 0 R] >>")), VIEW_OFF, vec![], true),
        ("an indirect /Category array is read", ocp(&auto("<< /Event /View /Category 6 0 R /OCGs [5 0 R] >>")), VIEW_OFF, vec!["[/View]"], false),
        (
            "a category name through a reference is not read",
            ocp(&auto("<< /Event /View /Category [6 0 R] /OCGs [5 0 R] >>")),
            VIEW_OFF,
            vec!["/View"],
            true,
        ),
        ("an indirect application is read", ocp(&auto("6 0 R")), VIEW_OFF, vec![VIEW_APP], false),
        ("an indirect /AS array is read", ocp("/AS 6 0 R"), VIEW_OFF, vec!["[<< /Event /View /Category [/View] /OCGs [5 0 R] >>]"], false),
        (
            "a view state that is neither ON nor OFF gives no state",
            ocp(&format!("/OFF [5 0 R] {}", auto(VIEW_APP))),
            "/Usage << /View << /ViewState /Maybe >> >>",
            vec![],
            false,
        ),
        ("the 256th application is read", ocp(&many(255, "null", VIEW_APP)), VIEW_OFF, vec![], false),
        ("the 257th application is not", ocp(&many(256, "null", VIEW_APP)), VIEW_OFF, vec![], true),
        (
            "the 16th category is read",
            ocp(&auto(&format!("<< /Event /View /Category [{}/View] /OCGs [5 0 R] >>", "/Zoom ".repeat(15)))),
            VIEW_OFF,
            vec![],
            false,
        ),
        (
            "the 17th category is not",
            ocp(&auto(&format!("<< /Event /View /Category [{}/View] /OCGs [5 0 R] >>", "/Zoom ".repeat(16)))),
            VIEW_OFF,
            vec![],
            true,
        ),
        (
            "the 4096th group of the applications is read",
            ocp(&auto(&format!("<< /Event /View /Category [/View] /OCGs [{}5 0 R] >>", "null ".repeat(4095)))),
            VIEW_OFF,
            vec![],
            false,
        ),
        (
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
    for (what, ocp, group, extra, shows) in same_meaning() {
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
