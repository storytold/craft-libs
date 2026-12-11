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

fn mirror() -> (web_sys::HtmlCanvasElement, Frames) {
    let doc = web_sys::window().unwrap().document().unwrap();
    let canvas = doc.create_element("canvas").unwrap().dyn_into::<web_sys::HtmlCanvasElement>().unwrap();
    doc.body().unwrap().append_child(&canvas).unwrap();
    let frames = Frames::new();
    assert!(craft_ui_contract::runtime::egui::plugin::attach_accessibility_canvas(&frames.ctx, &canvas));
    (canvas, frames)
}

#[wasm_bindgen_test]
fn numeric_inputs_step_from_the_endpoint_while_retaining_its_spoken_range() {
    use accesskit::{Action, ActionData, Role};
    let (canvas, mut frames) = mirror();
    let mut endpoint = 20.0;
    for role in [Role::Slider, Role::SpinButton] {
        let render = |frames: &mut Frames, endpoint: &mut f64| {
            frames.frame(vec![], |ui| {
                let control = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::click());
                ui.input(|input| {
                    for request in input.accesskit_action_requests(control.id, Action::SetValue) {
                        if let Some(ActionData::NumericValue(value)) = request.data {
                            *endpoint = value;
                        }
                    }
                });
                ui.ctx().accesskit_node_builder(control.id, |node| {
                    node.set_role(role);
                    node.set_label("Lower endpoint");
                    node.set_value("20 to 70");
                    node.set_numeric_value(*endpoint);
                    node.set_min_numeric_value(0.0);
                    node.set_max_numeric_value(100.0);
                    node.set_numeric_value_step(1.0);
                    node.add_action(Action::SetValue);
                });
            });
        };
        render(&mut frames, &mut endpoint);
        let root = canvas.next_element_sibling().unwrap();
        let input = root.query_selector("input[aria-label='Lower endpoint']").unwrap().unwrap().dyn_into::<web_sys::HtmlInputElement>().unwrap();
        assert_eq!(input.get_attribute("aria-valuetext").as_deref(), Some("20 to 70"));
        assert_eq!(input.value_as_number(), endpoint);

        let next = endpoint + 1.0;
        input.set_value_as_number(input.value_as_number() + 1.0);
        let event = web_sys::Event::new("input").unwrap();
        event.init_event_with_bubbles("input", true);
        input.dispatch_event(&event).unwrap();
        render(&mut frames, &mut endpoint);
        assert_eq!(endpoint, next);
    }
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn fractional_sliders_and_partial_number_edits_preserve_the_control_value() {
    let (canvas, mut frames) = mirror();
    let (mut fraction, mut number) = (0.5, 7.5);
    let render = |frames: &mut Frames, fraction: &mut f64, number: &mut f64| {
        frames.frame(vec![], |ui| {
            ui.add(egui::Slider::new(fraction, 0.0..=1.0).show_value(false));
            ui.add(egui::DragValue::new(number));
        });
    };
    render(&mut frames, &mut fraction, &mut number);
    let root = canvas.next_element_sibling().unwrap();
    let input = |selector| root.query_selector(selector).unwrap().unwrap().dyn_into::<web_sys::HtmlInputElement>().unwrap();
    let slider = input("input[type=range]");
    let field = input("input[type=number]");
    assert_eq!(slider.value_as_number(), fraction);
    let edit = |input: &web_sys::HtmlInputElement, value: &str| {
        input.set_value(value);
        let event = web_sys::Event::new("input").unwrap();
        event.init_event_with_bubbles("input", true);
        input.dispatch_event(&event).unwrap();
    };
    edit(&slider, "0.375");
    edit(&field, "");
    render(&mut frames, &mut fraction, &mut number);
    assert_eq!((fraction, number), (0.375, 7.5));
    edit(&field, "-2.25");
    render(&mut frames, &mut fraction, &mut number);
    assert_eq!(number, -2.25);
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn reordering_a_retained_row_preserves_browser_focus_without_taking_external_focus() {
    let (canvas, mut frames) = mirror();
    let render = |frames: &mut Frames, order: [&str; 2]| {
        frames.frame(vec![], |ui| {
            for row in order {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 24.0), egui::Sense::hover());
                let response = ui.interact(rect, ui.make_persistent_id(row), egui::Sense::click());
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, row));
                if row == "Selected row" {
                    response.request_focus();
                }
            }
        });
    };
    render(&mut frames, ["Other row", "Selected row"]);
    let doc = canvas.owner_document().unwrap();
    let root = canvas.next_element_sibling().unwrap();
    let selected = root.query_selector("[aria-label='Selected row']").unwrap().unwrap();
    selected.dyn_ref::<web_sys::HtmlElement>().unwrap().focus().unwrap();

    render(&mut frames, ["Selected row", "Other row"]);
    assert_eq!(doc.active_element().as_ref(), Some(&selected));
    assert_eq!(selected.next_element_sibling().unwrap().get_attribute("aria-label").as_deref(), Some("Other row"));

    canvas.set_tab_index(0);
    canvas.focus().unwrap();
    render(&mut frames, ["Other row", "Selected row"]);
    assert_eq!(doc.active_element().as_ref(), Some(canvas.as_ref()));
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn replacing_a_control_keeps_its_live_sibling_and_drops_the_removed_subtree() {
    use accesskit::Role;
    let (canvas, mut frames) = mirror();
    let render = |frames: &mut Frames, role, show_details| {
        frames.frame(vec![], |ui| {
            ui.button("Stable sibling").clicked();
            let control = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::click());
            ui.ctx().accesskit_node_builder(control.id, |n| {
                n.set_role(role);
                n.set_label("Replaced control");
                n.set_numeric_value(0.5);
            });
            if show_details {
                ui.group(|ui| {
                    ui.button("Removed child").clicked();
                });
            }
        });
    };
    let root = canvas.next_element_sibling().unwrap();
    let control = || root.query_selector("[aria-label='Replaced control']").unwrap().unwrap();
    render(&mut frames, Role::Button, true);
    let stable = root.query_selector("[aria-label='Stable sibling']").unwrap().unwrap();
    let old = control();
    let removed = root.query_selector("[aria-label='Removed child']").unwrap().unwrap();
    render(&mut frames, Role::Slider, false);
    assert!(!old.is_connected() && !removed.is_connected());
    assert!(control().dyn_ref::<web_sys::HtmlInputElement>().is_some());
    assert_eq!(root.query_selector("[aria-label='Stable sibling']").unwrap(), Some(stable));
    frames.ctx.on_exit();
    canvas.remove();
}
