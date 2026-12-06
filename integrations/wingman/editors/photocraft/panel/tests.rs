use super::*;

#[test]
fn home_chat_cannot_inspect_or_edit_the_image_behind_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":32,"height":24})).unwrap();
    let count = app.session.documents().len();
    app.ui.chrome.home = Some(count);
    assert!(!app.supports_visual());
    assert!(app.reference("document").is_none());
    assert!(app.visual_png().is_err());
    assert!(app.call("new_layer", &json!({"name":"Hidden"})).is_err());
    app.ui.chrome.home = None;
    app.jobs.focus = Some(photocraft_engine::jobs::JobId(1));
    assert!(app.reference("document").is_none());
    assert!(app.visual_png().is_err());
    assert!(app.call("new_layer", &json!({"name":"Hidden"})).is_err());
    app.jobs.focus = None;
    assert!(app.reference("document").is_some());
    let edit = json!({"id":"view.colorSamplers.add","parameters":{"x":7,"y":3}});
    assert!(app.call("read_photo_command", &edit).is_err());
    assert_eq!(app.call("edit_photo_command", &edit).unwrap()["count"], 1);
    assert_eq!(app.call("read_photo_command", &json!({"id":"view.colorSamplers.list","parameters":{}})).unwrap()["samplers"].as_array().unwrap().len(), 1);
}

#[test]
fn selected_rectangle_is_reported_in_tool_coordinates() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":32,"height":24})).unwrap();
    let rect = json!({"x":7,"y":3,"width":9,"height":11});
    app.call("select_rectangle", &rect).unwrap();
    assert_eq!(app.reference("selection").unwrap()["bounds"], rect);
}

#[test]
fn mentions_and_point_picker_distinguish_a_hole_from_the_selection_bounds() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":36,"height":28,"background":"white"})).unwrap();
    let layer = app.reference("layer").unwrap()["activeLayer"].clone();
    assert_eq!(layer["id"], app.reference("selection").unwrap()["activeLayer"]);
    assert_eq!(app.reference("layers").unwrap()["layers"][0], layer);
    app.call("select_rectangle", &json!({"x":3,"y":4,"width":18,"height":14})).unwrap();
    let before = app.target();
    app.call("select_rectangle", &json!({"x":8,"y":8,"width":6,"height":5,"mode":"subtract"})).unwrap();
    assert_ne!(before, app.target());
    let selection = app.reference("selection").unwrap();
    assert_eq!(selection["bounds"], json!({"x":3,"y":4,"width":18,"height":14}));
    let rows = selection["maskSamples"]["rows"].as_array().unwrap();
    assert!(rows.iter().filter_map(Value::as_str).any(|r| r.contains('0') && r.contains('9')));
    let before = app.target();
    let point = app.call("inspect_canvas_point", &json!({"x":10,"y":10})).unwrap();
    assert_eq!(point["layers"][0]["layer"], layer["id"]);
    assert_eq!(point["selectionCoverage"], 0.0);
    assert_eq!(app.call("inspect_canvas_point", &json!({"x":6,"y":6})).unwrap()["selectionCoverage"], 1.0);
    assert!(app.call("inspect_canvas_point", &json!({"x":36,"y":6})).is_err());
    assert_eq!(app.target(), before, "hit testing cannot change the approved target");
    app.wingman_selection_preview = true;
    let png = image::load_from_memory(&app.visual_png().unwrap()).unwrap();
    assert_eq!((png.width(), png.height()), (18, 14));
    let rgba = png.into_rgba8();
    assert_eq!(rgba.get_pixel(7, 6).0, [0; 4], "unselected opaque white content inside the bounding box is never sent");
    assert_eq!(rgba.get_pixel(2, 2).0, [255; 4]);
    app.wingman_selection_preview = false;
    assert_eq!(image::load_from_memory(&app.visual_selection_png().unwrap()).unwrap().into_rgba8(), rgba);
    app.call("deselect", &json!({})).unwrap();
    assert!(app.visual_selection_png().is_err(), "a crop request must never fall back to disclosing the entire image");
}

#[test]
fn selection_menu_opens_an_opted_in_local_preview_without_editing() {
    use crate::canvas::canvas_tool_menu::{MenuKind, available, choose, open};
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":32,"height":24})).unwrap();
    app.call("select_rectangle", &json!({"x":2,"y":3,"width":8,"height":9})).unwrap();
    let open_menu = |app: &mut PhotocraftApp| open(app, crate::state::Tool::Lasso, MenuKind::Tool, egui::pos2(5.0, 5.0), [5.0, 5.0], None);
    assert!(open_menu(&mut app));
    let id = "wingman.openSelection";
    assert!(!available(&app, app.ui.canvas_tool_menu.as_ref().unwrap(), id));
    app.session.edit_prefs(|p| p.interface.show_wingman_pane = true);
    assert!(available(&app, app.ui.canvas_tool_menu.as_ref().unwrap(), id));
    let doc = app.reference("document").unwrap();
    choose(&mut app, &egui::Context::default(), id);
    assert!(app.wingman_open && app.wingman_selection_preview);
    assert_eq!(doc["revision"], app.reference("document").unwrap()["revision"]);
}

#[test]
fn document_tools_are_scoped_and_edits_use_native_undo() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    assert!(!app.session.prefs().interface.show_wingman_pane);
    assert!(app.reference("document").is_none());
    app.run("file.new", json!({"width":32,"height":24,"background":"white"})).unwrap();
    let before = app.call("list_layers", &json!({})).unwrap()["layers"].as_array().unwrap().len();
    let target = app.target();
    assert!(app.call("file.save", &json!({})).is_err());
    assert!(app.call("new_layer", &json!({"name":"Unexpected","path":"example.txt"})).is_err());
    assert_eq!(app.target(), target);
    app.call("new_layer", &json!({"name":"Wingman layer"})).unwrap();
    assert_ne!(app.target(), target);
    assert_eq!(app.call("list_layers", &json!({})).unwrap()["layers"].as_array().unwrap().len(), before + 1);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(app.call("list_layers", &json!({})).unwrap()["layers"].as_array().unwrap().len(), before);
}
