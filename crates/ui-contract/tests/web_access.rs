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
    frames.frame(vec![], |ui| {
        ui.label("Runtime without a registered canvas");
    });
    assert!(doc.query_selector("[data-craft-accessibility]").unwrap().is_none(), "a browser runtime must not adopt the only canvas by default");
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
fn moving_a_control_preserves_its_dom_text_until_the_accessible_label_changes() {
    use accesskit::{Affine, Rect, Role};

    let (canvas, mut frames) = mirror();
    let render = |frames: &mut Frames, x: f64, scale: Option<f64>, label: &str| {
        frames.frame(vec![], |ui| {
            let parent = ui.allocate_response(egui::vec2(120.0, 24.0), egui::Sense::hover()).id;
            let id = parent.with("moving control");
            ui.ctx().register_accesskit_parent(id, parent);
            ui.ctx().accesskit_node_builder(id, |node| {
                node.set_role(Role::Button);
                node.set_label(label);
                node.set_bounds(Rect::new(x, 0.0, x + 120.0, 24.0));
                if let Some(scale) = scale {
                    node.set_transform(Affine::scale(scale));
                }
            });
        });
    };
    render(&mut frames, 0.0, None, "Inspect");
    let root = canvas.next_element_sibling().unwrap();
    let control = root.query_selector("[aria-label='Inspect']").unwrap().unwrap();
    let text = control.first_child().unwrap();
    for (x, scale) in [(10.0, None), (10.0, Some(2.0)), (20.0, None)] {
        render(&mut frames, x, scale, "Inspect");
        assert_eq!(control.first_child().as_ref(), Some(&text), "geometry alone rewrote accessible text");
    }

    render(&mut frames, 30.0, None, "Inspected");
    assert_eq!(root.query_selector("[aria-label='Inspected']").unwrap().as_ref(), Some(&control));
    assert_eq!(control.text_content().as_deref(), Some("Inspected"));
    frames.ctx.on_exit();
    canvas.remove();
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

/// The browser moves a range input on its own, so a slider that takes no value from assistive technology is another
/// element, with the same role and number; it is an input again once it takes one.
#[wasm_bindgen_test]
fn a_slider_that_takes_no_value_is_no_range_input() {
    use accesskit::{Action, Role};
    let (canvas, mut frames) = mirror();
    let render = |frames: &mut Frames, actions: &[Action], value| {
        frames.frame(vec![], |ui| {
            let control = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::hover());
            ui.ctx().accesskit_node_builder(control.id, |node| {
                node.set_role(Role::Slider);
                node.set_label("Hue");
                if let Some(value) = value {
                    node.set_numeric_value(value);
                }
                node.set_min_numeric_value(0.0);
                node.set_max_numeric_value(360.0);
                actions.iter().for_each(|action| node.add_action(*action));
            });
        });
    };
    let root = canvas.next_element_sibling().unwrap();
    for (actions, input, read_only) in [
        (&[][..], false, Some("true")),
        (&[Action::Increment, Action::Decrement][..], false, None),
        (&[Action::SetValue][..], true, None),
        (&[][..], false, Some("true")),
    ] {
        render(&mut frames, actions, Some(210.0));
        let slider = root.query_selector("[role=slider][aria-label='Hue']").unwrap().unwrap();
        assert_eq!(slider.dyn_ref::<web_sys::HtmlInputElement>().is_some(), input, "{actions:?}");
        assert_eq!(slider.get_attribute("aria-valuenow").as_deref(), Some("210"));
        assert_eq!(slider.get_attribute("aria-readonly").as_deref(), read_only, "{actions:?}");
    }
    for (actions, input) in [(&[Action::SetValue][..], true), (&[][..], false)] {
        render(&mut frames, actions, None);
        let slider = root.query_selector("[role=slider][aria-label='Hue']").unwrap().unwrap();
        assert_eq!(slider.get_attribute("aria-valuetext").as_deref(), Some("\u{2014}"));
        assert!(!slider.has_attribute("aria-valuenow"));
        assert_eq!(slider.has_attribute("data-craft-unset"), input);
    }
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
                n.add_action(accesskit::Action::SetValue);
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

#[wasm_bindgen_test]
fn multiline_selection_round_trips_between_run_characters_and_browser_utf16() {
    use accesskit::{Action, ActionData, Role, TextPosition, TextSelection};
    let (canvas, mut frames) = mirror();
    let a = egui::Id::unique("run-a");
    let b = egui::Id::unique("run-b");
    let end = |id: egui::Id, character_index| TextPosition { node: id.accesskit_id(), character_index };
    let mut selected = TextSelection { anchor: end(b, 1), focus: end(a, 1) };
    let render = |frames: &mut Frames, selected: &mut TextSelection| {
        frames.frame(vec![], |ui| {
            let owner = ui.allocate_response(egui::vec2(100.0, 30.0), egui::Sense::click()).id;
            ui.input(|i| {
                for r in i.accesskit_action_requests(owner, Action::SetTextSelection) {
                    if let Some(ActionData::SetTextSelection(s)) = r.data {
                        *selected = s;
                    }
                }
            });
            ui.ctx().accesskit_node_builder(owner, |n| {
                n.set_role(Role::MultilineTextInput);
                n.set_label("Notes");
                n.set_value("a🌲b\ncd");
                n.set_text_selection(*selected);
                n.add_action(Action::SetTextSelection);
            });
            for (id, text) in [(a, "a🌲b"), (b, "cd")] {
                ui.ctx().register_accesskit_parent(id, owner);
                ui.ctx().accesskit_node_builder(id, |n| {
                    n.set_role(Role::TextRun);
                    n.set_value(text);
                    n.set_character_lengths(text.chars().map(|c| c.len_utf8() as u8).collect::<Vec<_>>());
                });
            }
        });
    };
    render(&mut frames, &mut selected);
    let root = canvas.next_element_sibling().unwrap();
    let area = root.query_selector("textarea[aria-label=Notes]").unwrap().unwrap().dyn_into::<web_sys::HtmlTextAreaElement>().unwrap();
    assert_eq!((area.selection_start().unwrap(), area.selection_end().unwrap()), (Some(1), Some(6)));
    assert_eq!(area.selection_direction().unwrap().as_deref(), Some("backward"));
    area.set_selection_range_with_direction(3, 7, "forward").unwrap();
    let select = web_sys::Event::new("select").unwrap();
    select.init_event_with_bubbles("select", true);
    area.dispatch_event(&select).unwrap();
    render(&mut frames, &mut selected);
    assert_eq!(selected, TextSelection { anchor: end(a, 2), focus: end(b, 2) });
    // Two edits arrive between frames; the last one returns to the previous tree selection.
    area.set_selection_range_with_direction(1, 1, "forward").unwrap();
    area.dispatch_event(&select).unwrap();
    area.set_selection_range_with_direction(3, 7, "forward").unwrap();
    area.dispatch_event(&select).unwrap();
    render(&mut frames, &mut selected);
    assert_eq!(selected, TextSelection { anchor: end(a, 2), focus: end(b, 2) });
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn hidden_editors_are_inert_and_disclosure_uses_its_keyboard_action() {
    use accesskit::{Action, Role};
    let (canvas, mut frames) = mirror();
    let mut expanded = false;
    let render = |frames: &mut Frames, expanded: &mut bool| {
        frames.frame(vec![], |ui| {
            let root = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::click()).id;
            ui.input(|i| {
                if i.accesskit_action_requests(root, Action::Expand).next().is_some() {
                    *expanded = true;
                }
                if i.accesskit_action_requests(root, Action::Collapse).next().is_some() {
                    *expanded = false;
                }
            });
            ui.ctx().accesskit_node_builder(root, |n| {
                n.set_label("Details");
                n.set_role(Role::DisclosureTriangle);
                n.set_expanded(*expanded);
                n.remove_action(Action::Click);
                n.add_action(if *expanded { Action::Collapse } else { Action::Expand });
            });
            let hidden = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::focusable_noninteractive()).id;
            ui.ctx().accesskit_node_builder(hidden, |n| {
                n.set_hidden();
                n.set_role(Role::TextInput);
                n.set_label("Folded editor");
                n.add_action(Action::Focus);
            });
        });
    };
    render(&mut frames, &mut expanded);
    let root = canvas.next_element_sibling().unwrap();
    let hidden = root.query_selector("input[aria-label='Folded editor']").unwrap().unwrap();
    hidden.dyn_ref::<web_sys::HtmlElement>().unwrap().focus().unwrap();
    assert_ne!(canvas.owner_document().unwrap().active_element(), Some(hidden));
    let disclosure = root.query_selector("[aria-label=Details]").unwrap().unwrap();
    for (key, expected) in [("Enter", true), (" ", false)] {
        let init = web_sys::KeyboardEventInit::new();
        init.set_key(key);
        init.set_bubbles(true);
        init.set_cancelable(true);
        let event = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init).unwrap();
        disclosure.dispatch_event(&event).unwrap();
        render(&mut frames, &mut expanded);
        assert_eq!(expanded, expected);
    }
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn reversed_parent_edges_move_the_original_dom_elements() {
    use accesskit::Role;
    let (canvas, mut frames) = mirror();
    let render = |frames: &mut Frames, reverse: bool| {
        frames.frame(vec![], |ui| {
            let root = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::hover()).id;
            let (a, b) = (root.with("A"), root.with("B"));
            let (outer, inner) = if reverse { (b, a) } else { (a, b) };
            ui.ctx().register_accesskit_parent(outer, root);
            ui.ctx().register_accesskit_parent(inner, outer);
            for id in [outer, inner] {
                let name = if id == a { "A" } else { "B" };
                ui.ctx().accesskit_node_builder(id, |n| {
                    n.set_role(Role::Group);
                    n.set_label(name);
                });
            }
        });
    };
    render(&mut frames, false);
    let root = canvas.next_element_sibling().unwrap();
    let a = root.query_selector("[aria-label=A]").unwrap().unwrap();
    let b = root.query_selector("[aria-label=B]").unwrap().unwrap();
    assert_eq!(b.parent_element().as_ref(), Some(&a));
    render(&mut frames, true);
    assert_eq!(a.parent_element().as_ref(), Some(&b));
    assert!(root.contains(Some(&a)) && root.contains(Some(&b)));
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn password_drafts_survive_repaints_and_clear_on_blur() {
    let (canvas, mut frames) = mirror();
    let mut password = String::from("old");
    let render = |frames: &mut Frames, password: &mut String| {
        frames.frame(vec![], |ui| {
            ui.add(egui::TextEdit::singleline(password).password(true));
        });
    };
    render(&mut frames, &mut password);
    let root = canvas.next_element_sibling().unwrap();
    let input = root.query_selector("input[type=password]").unwrap().unwrap().dyn_into::<web_sys::HtmlInputElement>().unwrap();
    assert!(input.value().is_empty());
    input.focus().unwrap();
    for c in ['a', 'b'] {
        input.set_value(&format!("{}{c}", input.value()));
        let event = web_sys::Event::new("input").unwrap();
        event.init_event_with_bubbles("input", true);
        input.dispatch_event(&event).unwrap();
        render(&mut frames, &mut password);
        render(&mut frames, &mut password);
        assert_eq!(input.value(), password);
    }
    assert_eq!(password, "ab");
    input.blur().unwrap();
    assert!(input.value().is_empty());
    render(&mut frames, &mut password);
    assert_eq!(password, "ab");
    frames.ctx.on_exit();
    canvas.remove();
}

/// A slider with no value says so in place of the browser's middle of the range, and its arrows reach the app as keys
/// with their modifiers, up to the release. With a value, the browser moves the input.
#[wasm_bindgen_test]
fn a_slider_with_no_value_does_not_read_or_step_from_the_middle() {
    use accesskit::{Action, Role};
    let (canvas, mut frames) = mirror();
    let (steps, keys) = (std::cell::RefCell::new(Vec::new()), std::cell::RefCell::new(Vec::new()));
    let render = |frames: &mut Frames, value: Option<f64>, text: Option<&str>| {
        frames.frame(vec![], |ui| {
            let control = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::click());
            ui.input(|input| {
                for action in [Action::Increment, Action::Decrement, Action::SetValue] {
                    steps.borrow_mut().extend(input.accesskit_action_requests(control.id, action).map(|request| request.action));
                }
                keys.borrow_mut().extend(input.events.iter().filter_map(|event| match event {
                    egui::Event::Key { key, pressed, modifiers, .. } => Some((*key, *pressed, modifiers.shift)),
                    _ => None,
                }));
            });
            ui.ctx().accesskit_node_builder(control.id, |node| {
                node.set_role(Role::Slider);
                node.set_label("Opacity");
                node.set_min_numeric_value(0.0);
                node.set_max_numeric_value(100.0);
                for action in [Action::Increment, Action::Decrement, Action::SetValue] {
                    node.add_action(action);
                }
                if let Some(value) = value {
                    node.set_numeric_value(value);
                }
                if let Some(text) = text {
                    node.set_value(text);
                }
            });
        });
    };
    render(&mut frames, None, None);
    let slider = canvas.next_element_sibling().unwrap().query_selector("input[type=range]").unwrap().unwrap();
    let send = |kind: &str, name: &str, repeat: bool| {
        let init = web_sys::KeyboardEventInit::new();
        init.set_key(name);
        init.set_shift_key(true);
        init.set_repeat(repeat);
        init.set_bubbles(true);
        init.set_cancelable(true);
        let event = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(kind, &init).unwrap();
        slider.dispatch_event(&event).unwrap();
        event.default_prevented()
    };
    let spoken = || slider.get_attribute("aria-valuetext");
    assert_eq!(spoken().as_deref(), Some("\u{2014}"));
    render(&mut frames, None, Some("Mixed"));
    assert_eq!(spoken().as_deref(), Some("Mixed"));

    for (name, key) in [("ArrowRight", egui::Key::ArrowRight), ("ArrowDown", egui::Key::ArrowDown)] {
        render(&mut frames, None, None);
        assert!(send("keydown", name, false), "{name} does not move the input");
        render(&mut frames, Some(30.0), None);
        assert!(send("keydown", name, true), "a repeat reaches the app, also when the first press gave a value");
        assert!(send("keyup", name, false));
        render(&mut frames, Some(30.0), None);
        assert_eq!(keys.take(), [(key, true, true), (key, true, true), (key, false, true)]);
        assert!(!send("keydown", name, false), "with a value the browser moves the input");

        // The key went up outside the mirror, which saw no `keyup`.
        render(&mut frames, None, None);
        assert!(send("keydown", name, false));
        render(&mut frames, Some(30.0), None);
        assert_eq!(keys.take(), [(key, true, true)]);
        assert!(!send("keydown", name, false), "a new press on a slider with a value is the browser's");
        assert!(!send("keydown", name, true), "and so are its repeats");
        assert!(!send("keyup", name, false), "and its release");
        render(&mut frames, Some(30.0), None);
        assert_eq!(keys.take(), [(key, false, false)], "the app gets the release it missed");
    }
    assert!(steps.take().is_empty());
    assert_eq!(spoken(), None);
    assert_eq!(slider.dyn_ref::<web_sys::HtmlInputElement>().unwrap().value_as_number(), 30.0);
    render(&mut frames, None, None);
    assert!(!send("keydown", "Home", false), "Home moves the input to the start of its range");
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn mirror_keys_reach_the_app_while_browser_editing_and_tab_stay_native() {
    let (canvas, mut frames) = mirror();
    let mut text = String::new();
    let mut events = Vec::new();
    let mut dialog = true;
    let mut render = |frames: &mut Frames| {
        frames.frame(vec![], |ui| {
            ui.text_edit_singleline(&mut text);
            ui.input_mut(|i| {
                events.extend(i.events.iter().filter_map(|e| match e {
                    egui::Event::Key { key, pressed, modifiers, .. } => Some((*key, *pressed, modifiers.command)),
                    _ => None,
                }));
                if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                    dialog = false;
                }
            });
        });
    };
    render(&mut frames);
    let input = canvas.next_element_sibling().unwrap().query_selector("input").unwrap().unwrap();
    input.dyn_ref::<web_sys::HtmlElement>().unwrap().focus().unwrap();
    let send = |kind, name, ctrl, repeat| {
        let init = web_sys::KeyboardEventInit::new();
        init.set_key(name);
        init.set_ctrl_key(ctrl);
        init.set_repeat(repeat);
        init.set_bubbles(true);
        init.set_cancelable(true);
        let event = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict(kind, &init).unwrap();
        input.dispatch_event(&event).unwrap();
        event.default_prevented()
    };
    for (name, ctrl, owned) in [("a", false, false), ("a", true, false), ("Tab", false, false), ("s", true, true), ("Escape", false, true)] {
        assert_eq!(send("keydown", name, ctrl, false), owned);
        render(&mut frames);
        if name == "s" {
            assert!(!send("keydown", name, false, true), "the repeat stays native after Ctrl is released");
        }
        assert_eq!(send("keyup", name, ctrl, false), owned);
        render(&mut frames);
    }
    assert!(!dialog);
    assert_eq!(
        events,
        [(egui::Key::S, true, true), (egui::Key::S, false, true), (egui::Key::Escape, true, false), (egui::Key::Escape, false, false)]
    );
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn a_reused_button_announces_pressed_separately_from_checked() {
    use accesskit::{Role, Toggled};
    let (canvas, mut frames) = mirror();
    let render = |frames: &mut Frames, role, state| {
        frames.frame(vec![], |ui| {
            let control = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::click());
            ui.ctx().accesskit_node_builder(control.id, |node| {
                node.set_role(role);
                node.set_label("Show browser");
                node.set_toggled(state);
            });
        });
    };
    render(&mut frames, Role::Button, Toggled::True);
    let root = canvas.next_element_sibling().unwrap();
    let control = root.query_selector("[role=button][aria-label='Show browser']").unwrap().unwrap();
    assert_eq!(control.get_attribute("aria-pressed").as_deref(), Some("true"));
    assert!(!control.has_attribute("aria-checked"));

    render(&mut frames, Role::CheckBox, Toggled::Mixed);
    assert!(!control.has_attribute("aria-pressed"));
    assert_eq!(control.get_attribute("aria-checked").as_deref(), Some("mixed"));

    render(&mut frames, Role::Button, Toggled::False);
    assert_eq!(control.get_attribute("aria-pressed").as_deref(), Some("false"));
    assert!(!control.has_attribute("aria-checked"));
    frames.ctx.on_exit();
    canvas.remove();
}

/// Renders one button described by `describe`; the mirror keeps the same element for it.
fn describe(frames: &mut Frames, describe: impl Fn(&mut accesskit::Node)) {
    frames.frame(vec![], |ui| {
        let control = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::click());
        ui.ctx().accesskit_node_builder(control.id, |node| {
            node.set_role(accesskit::Role::Button);
            node.set_label("More options");
            describe(node);
        });
    });
}

#[wasm_bindgen_test]
fn a_button_says_which_kind_of_popup_it_opens() {
    use accesskit::HasPopup;
    let (canvas, mut frames) = mirror();
    describe(&mut frames, |_| {});
    let root = canvas.next_element_sibling().unwrap();
    let control = root.query_selector("[role=button][aria-label='More options']").unwrap().unwrap();
    assert!(!control.has_attribute("aria-haspopup"));
    let kinds =
        [(HasPopup::Menu, "menu"), (HasPopup::Listbox, "listbox"), (HasPopup::Tree, "tree"), (HasPopup::Grid, "grid"), (HasPopup::Dialog, "dialog")];
    for (kind, name) in kinds {
        describe(&mut frames, |node| node.set_has_popup(kind));
        assert_eq!(control.get_attribute("aria-haspopup").as_deref(), Some(name));
    }
    describe(&mut frames, |_| {});
    assert!(!control.has_attribute("aria-haspopup"), "a node that opens no popup any more says so");
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn a_node_says_its_states() {
    use accesskit::{AriaCurrent, Invalid};
    let (canvas, mut frames) = mirror();
    describe(&mut frames, |node| {
        node.set_required();
        node.set_busy();
        node.set_invalid(Invalid::Spelling);
        node.set_aria_current(AriaCurrent::Page);
    });
    let root = canvas.next_element_sibling().unwrap();
    let control = root.query_selector("[role=button][aria-label='More options']").unwrap().unwrap();
    let said = [("aria-required", "true"), ("aria-busy", "true"), ("aria-invalid", "spelling"), ("aria-current", "page")];
    for (name, value) in said {
        assert_eq!(control.get_attribute(name).as_deref(), Some(value), "{name}");
    }
    describe(&mut frames, |_| {});
    for (name, _) in said {
        assert!(!control.has_attribute(name), "{name} goes with the fact it says");
    }
    frames.ctx.on_exit();
    canvas.remove();
}

/// The element keeps its place in the set and its orientation only while its role takes them.
#[wasm_bindgen_test]
fn a_node_says_its_place_and_orientation_while_its_role_takes_them() {
    let (canvas, mut frames) = mirror();
    let tab = |node: &mut accesskit::Node| {
        node.set_role(accesskit::Role::Tab);
        node.set_position_in_set(1);
        node.set_size_of_set(4);
    };
    describe(&mut frames, tab);
    let root = canvas.next_element_sibling().unwrap();
    let control = root.query_selector("[aria-label='More options']").unwrap().unwrap();
    let place = || ["aria-posinset", "aria-setsize", "aria-orientation"].map(|name| control.get_attribute(name));
    assert_eq!(place(), [Some("2".to_owned()), Some("4".to_owned()), None]);
    describe(&mut frames, |node| {
        node.set_role(accesskit::Role::Toolbar);
        node.set_position_in_set(1);
        node.set_orientation(accesskit::Orientation::Vertical);
    });
    assert_eq!(place(), [None, None, Some("vertical".to_owned())]);
    frames.ctx.on_exit();
    canvas.remove();
}

/// The size of a set is on the list's node, past a generic container, and each item's element says it. The items' own
/// nodes stay the same when the list grows, and their elements say the new size.
#[wasm_bindgen_test]
fn an_items_element_follows_the_size_its_list_has() {
    use accesskit::Role;
    let (canvas, mut frames) = mirror();
    let render = |frames: &mut Frames, size: usize| {
        frames.frame(vec![], |ui| {
            let list = ui.allocate_response(egui::vec2(100.0, 48.0), egui::Sense::hover()).id;
            let (row, item) = (list.with("row"), list.with("item"));
            ui.ctx().register_accesskit_parent(row, list);
            ui.ctx().register_accesskit_parent(item, row);
            ui.ctx().accesskit_node_builder(list, |node| {
                node.set_role(Role::List);
                node.set_size_of_set(size);
            });
            ui.ctx().accesskit_node_builder(row, |node| node.set_role(Role::GenericContainer));
            ui.ctx().accesskit_node_builder(item, |node| {
                node.set_role(Role::ListItem);
                node.set_label("Harbour");
                node.set_position_in_set(1);
            });
        });
    };
    render(&mut frames, 4);
    let root = canvas.next_element_sibling().unwrap();
    let item = root.query_selector("[aria-label=Harbour]").unwrap().unwrap();
    let place = || ["aria-posinset", "aria-setsize"].map(|name| item.get_attribute(name));
    assert_eq!(place(), [Some("2".to_owned()), Some("4".to_owned())]);
    render(&mut frames, 5);
    assert_eq!(place(), [Some("2".to_owned()), Some("5".to_owned())], "a list that grew");
    frames.ctx.on_exit();
    canvas.remove();
}

/// A heading's element says its level counted from one, and says none once the role has no level.
#[wasm_bindgen_test]
fn a_heading_says_its_level_counted_from_one() {
    let (canvas, mut frames) = mirror();
    describe(&mut frames, |node| {
        node.set_role(accesskit::Role::Heading);
        node.set_level(1);
    });
    let root = canvas.next_element_sibling().unwrap();
    let control = root.query_selector("[aria-label='More options']").unwrap().unwrap();
    assert_eq!(control.get_attribute("aria-level").as_deref(), Some("2"));
    describe(&mut frames, |node| node.set_level(1));
    assert!(!control.has_attribute("aria-level"), "a button has no level");
    frames.ctx.on_exit();
    canvas.remove();
}

#[wasm_bindgen_test]
fn a_meter_follows_the_displayed_range_and_clears_a_stale_reading() {
    let (canvas, mut frames) = mirror();
    let render = |frames: &mut Frames, level: Option<f64>| {
        frames.frame(vec![], |ui| {
            let control = ui.allocate_response(egui::vec2(100.0, 24.0), egui::Sense::hover());
            ui.ctx().accesskit_node_builder(control.id, |node| {
                node.set_role(accesskit::Role::Meter);
                node.set_label("Output peak");
                node.set_min_numeric_value(-48.0);
                node.set_max_numeric_value(6.0);
                if let Some(value) = level {
                    node.set_numeric_value(value);
                }
            });
        });
    };
    render(&mut frames, Some(-120.0));
    let root = canvas.next_element_sibling().unwrap();
    let meter = root.query_selector("[role=meter][aria-label='Output peak']").unwrap().unwrap();
    assert_eq!(meter.get_attribute("aria-valuenow").unwrap(), meter.get_attribute("aria-valuemin").unwrap());
    render(&mut frames, Some(-12.0));
    assert_eq!(meter.get_attribute("aria-valuenow").as_deref(), Some("-12"));
    render(&mut frames, None);
    assert!(!meter.has_attribute("aria-valuenow"));
    assert!(root.query_selector("[role=meter][aria-label='Output peak']").unwrap().is_none());
    frames.ctx.on_exit();
    canvas.remove();
}
