#![cfg(target_arch = "wasm32")]
//! A browser integration drives the settled runtime's real DOM mirror and AccessKit action input.
use craft_ui_contract::testing::Frames;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen_test]
fn a_browser_accessibility_activation_updates_the_same_egui_control_and_closes_cleanly() {
    let doc = web_sys::window().unwrap().document().unwrap();
    let canvas = doc.create_element("canvas").unwrap().dyn_into::<web_sys::HtmlCanvasElement>().unwrap();
    doc.body().unwrap().append_child(&canvas).unwrap();
    let mut frames = Frames::new();
    assert!(craft_ui_contract::runtime::egui::plugin::attach_accessibility_canvas(&frames.ctx, &canvas));
    let mut count = 0;
    let mut render = |frames: &mut Frames| {
        frames.frame(vec![], |ui| {
            if ui.button("Inspect graph").clicked() {
                count += 1;
            }
            ui.label(if count == 0 { "Waiting for inspection" } else { "Graph inspected" });
        });
    };
    render(&mut frames);
    let root = canvas.next_element_sibling().unwrap();
    let button = root.query_selector("[role=button][aria-label='Inspect graph']").unwrap().unwrap();
    button.dyn_ref::<web_sys::HtmlElement>().unwrap().click();
    render(&mut frames);
    render(&mut frames);
    assert_eq!(count, 1);
    assert!(root.text_content().unwrap().contains("Graph inspected"));
    assert_eq!(root.query_selector("[role=button]").unwrap(), Some(button));
    frames.ctx.on_exit();
    assert!(!root.is_connected());
    canvas.remove();
}
