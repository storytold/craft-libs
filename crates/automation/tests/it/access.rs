//! Named controls through the protocol (`control` targets, `ui.find`), `ui.inspect` over the window's kept access
//! tree, and `ui.click` and `ui.focus` on a node it names: tree order and filters, what an open modal hides, a click,
//! a context menu and a focus reaching their widget, and the targets refused before anything is queued.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_automation::access::{AMBIGUOUS, NO_CONTROL, NO_TREE, NodeTarget, access_method, inspect, resolve};
use craft_automation::synthetic::input_method;
use craft_ui::buttons::Button;
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, Props as _, Role, Show as _, ShowContainer as _, clicked};
use craft_ui::dialog::Dialog;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::egui::access::Declared;
use craft_ui::runtime::egui::injected::hook_without_pass;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Pos2, ViewportId};
use serde_json::{Value, json};

/// Two buttons and a text field named "Name", with the clicks each button got and where the pointer was.
struct Rig {
    fx: Fixture,
    host: WindowHost,
    clicks: Rc<[Cell<u32>; 2]>,
    pointer: Rc<Cell<Option<Pos2>>>,
}

impl Rig {
    fn new(names: [&'static str; 2]) -> Self {
        let clicks: Rc<[Cell<u32>; 2]> = Rc::default();
        let pointer = Rc::new(Cell::new(None));
        let text = RefCell::new(String::new());
        let (seen, at) = (clicks.clone(), pointer.clone());
        let fx = Fixture::new(move |ui| {
            for (n, name) in names.iter().enumerate() {
                if clicked(&Button::new(*name).show(ui)) {
                    seen[n].set(seen[n].get() + 1);
                }
            }
            TextField::new("Name", Bind::bound(&mut *text.borrow_mut())).show(ui);
            at.set(ui.input(|input| input.pointer.latest_pos()));
        });
        let host = WindowHost::of(fx.ctx());
        Self { fx, host, clicks, pointer }
    }

    /// The same, after the host kept its first access tree.
    fn kept(names: [&'static str; 2]) -> Self {
        let mut rig = Self::new(names);
        rig.host.keep_access_trees();
        rig.fx.idle(2);
        rig
    }

    /// Sends `method`; when it is accepted, runs frames until the host has processed the input.
    fn send(&mut self, method: &str, params: Value) -> Result<(), String> {
        input_method(method, &params, &self.host, ViewportId::ROOT, &|_, _| None).expect("an input method")?;
        for _ in 0..32 {
            self.fx.frame(Vec::new());
            if self.host.injected_idle() {
                break;
            }
        }
        assert!(self.host.injected_idle(), "{method} was processed");
        self.fx.frame(Vec::new());
        Ok(())
    }

    fn find(&self, params: Value) -> Result<Value, String> {
        access_method("ui.find", &params, &self.host, ViewportId::ROOT).expect("an access method")
    }

    fn counts(&self) -> [u32; 2] {
        [self.clicks[0].get(), self.clicks[1].get()]
    }
}

/// A click `{control: {name}}` presses that button and no other, also for a text field named by its label, and
/// `ui.find` reports where the control is.
#[trial]
fn a_click_on_a_named_control_lands_on_it() {
    let mut rig = Rig::kept(["Save", "Cancel"]);
    rig.send("ui.click", json!({"control": {"name": "Save"}})).expect("valid");
    assert_eq!(rig.counts(), [1, 0]);
    rig.send("ui.click", json!({"control": {"name": "Cancel:"}})).expect("valid");
    assert_eq!(rig.counts(), [1, 1], "a trailing colon of the name is ignored");

    let field = rig.find(json!({"name": "Name"})).expect("the field is found");
    assert_eq!(field["enabled"], json!(true));
    assert_eq!(field["focused"], json!(false));
    let rect: Vec<f64> = field["rect"].as_array().expect("a rect").iter().map(|v| v.as_f64().expect("a number")).collect();
    rig.send("ui.click", json!({"control": {"name": "Name"}})).expect("valid");
    let at = rig.pointer.get().expect("the pointer arrived");
    let (x, y) = (f64::from(at.x), f64::from(at.y));
    assert!(x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3], "{at:?} lies in {rect:?}");
    assert_eq!(rig.find(json!({"name": "Name"})).expect("found")["focused"], json!(true), "the click focused the field");
}

/// A move to a node (`label`, or a fraction `fx`, `fy` of it) rests the pointer inside that node and not on another,
/// and a click of a node with modifiers presses it at that place, as a user does, instead of being refused.
#[trial]
fn a_move_or_a_modified_click_at_a_node_lands_inside_it() {
    let mut rig = Rig::kept(["Save", "Cancel"]);
    let rect_of = |rig: &Rig, name: &str| -> egui::Rect {
        let found = rig.find(json!({"name": name})).expect("found");
        let r: Vec<f32> = found["rect"].as_array().expect("a rect").iter().map(|v| v.as_f64().expect("a number") as f32).collect();
        egui::Rect::from_min_size(egui::pos2(r[0], r[1]), egui::vec2(r[2], r[3]))
    };
    let (save, cancel) = (rect_of(&rig, "Save"), rect_of(&rig, "Cancel"));
    rig.send("ui.move", json!({"label": "Cancel"})).expect("valid");
    let at = rig.pointer.get().expect("the pointer arrived");
    assert!(cancel.contains(at) && !save.contains(at), "{at:?} rests on Cancel {cancel:?}");
    rig.send("ui.move", json!({"label": "Cancel", "fx": 0.1})).expect("valid");
    let near_start = rig.pointer.get().expect("the pointer arrived");
    assert!(cancel.contains(near_start) && near_start.x < at.x, "a fraction 0.1 lies left of the centre: {near_start:?}");
    rig.send("ui.click", json!({"label": "Save", "shift": true})).expect("valid");
    assert_eq!(rig.counts(), [1, 0], "the modified click pressed Save");
    assert!(save.contains(rig.pointer.get().expect("the pointer arrived")));
}

/// `ui.move {label}` puts the pointer inside the one widget with that label, ignoring case, and clicks nothing; a
/// label two widgets share or none has is refused before anything is queued.
#[trial]
fn a_move_to_a_label_hovers_that_widget() {
    let mut rig = Rig::kept(["Save", "Cancel"]);
    let rect: Vec<f64> = rig.find(json!({"name": "Cancel"})).expect("found")["rect"]
        .as_array()
        .expect("a rect")
        .iter()
        .map(|v| v.as_f64().expect("a number"))
        .collect();
    rig.send("ui.move", json!({"label": "cancel"})).expect("valid");
    let at = rig.pointer.get().expect("the pointer arrived");
    let (x, y) = (f64::from(at.x), f64::from(at.y));
    assert!(x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3], "{at:?} lies in {rect:?}");
    assert_eq!(rig.counts(), [0, 0], "a move clicks nothing");

    let mut twins = Rig::kept(["Go", "Go"]);
    assert!(twins.send("ui.move", json!({"label": "Go"})).is_err(), "two widgets share the label");
    assert!(twins.send("ui.move", json!({"label": "Stop"})).is_err(), "no widget has it");
    assert!(twins.host.injected_idle(), "nothing was queued");
}

/// A name two controls share needs an `index`; an unknown name matches none; neither queues anything. Before the
/// first kept pass there is no tree to look in.
#[trial]
fn an_ambiguous_or_missing_name_queues_nothing() {
    let mut early = Rig::new(["Go", "Go"]);
    assert_eq!(early.send("ui.click", json!({"control": {"name": "Go"}})), Err(NO_TREE.to_owned()));
    assert_eq!(early.find(json!({"name": "Go"})), Err(NO_TREE.to_owned()));

    let mut rig = Rig::kept(["Go", "Go"]);
    let ambiguous = rig.send("ui.click", json!({"control": {"name": "Go"}})).expect_err("two match");
    assert!(ambiguous.starts_with(AMBIGUOUS), "{ambiguous}");
    let missing = rig.send("ui.click", json!({"control": {"name": "Stop"}})).expect_err("none matches");
    assert!(missing.starts_with(NO_CONTROL), "{missing}");
    assert!(rig.host.injected_idle(), "nothing was queued");
    assert_eq!(rig.counts(), [0, 0]);

    rig.send("ui.click", json!({"control": {"name": "Go", "index": 1}})).expect("valid");
    assert_eq!(rig.counts(), [0, 1], "index 1 is the second in reading order");
}

/// The listed widgets of `params`, from the window's kept tree.
fn listed(host: &WindowHost, params: Value) -> Value {
    inspect(host, ViewportId::ROOT, &params).expect("an inspect reply")
}

/// The labels of a reply's widgets, in its order.
fn labels(reply: &Value) -> Vec<String> {
    reply["widgets"].as_array().into_iter().flatten().filter_map(|w| w["label"].as_str().map(str::to_owned)).collect()
}

/// The widget of a reply labelled `label`.
fn widget<'a>(reply: &'a Value, label: &str) -> &'a Value {
    reply["widgets"].as_array().into_iter().flatten().find(|w| w["label"] == label).unwrap_or_else(|| panic!("{label} is listed: {reply}"))
}

/// Where `label` sits in `order`.
fn place(order: &[String], label: &str) -> usize {
    order.iter().position(|l| l == label).unwrap_or_else(|| panic!("{label} is listed in {order:?}"))
}

/// Every reported node is listed once in tree order with its state, the root left out; `query`, `role` and `focused`
/// keep a subset, `limit` cuts the list but not the count; a node behind an open modal is neither listed nor
/// resolved, and the modal's own buttons are.
#[trial]
fn inspect_lists_reported_nodes_in_tree_order_with_their_filters() {
    let open = Rc::new(Cell::new(false));
    let (shown, name) = (open.clone(), Rc::new(RefCell::new(String::from("Draft"))));
    let mut fx = Fixture::new(move |ui| {
        Button::new("Open").show(ui);
        Button::new("Save").show(ui);
        Button::new("Archive").enabled(false).show(ui);
        TextField::new("Name", Bind::bound(&mut *name.borrow_mut())).show(ui);
        let mut now = shown.get();
        Dialog::new("Options").opened(Bind::bound(&mut now)).buttons([FooterButton::new("Apply", DialogRole::Accept)]).show(ui, |_, _| {});
        shown.set(now);
    });
    let host = WindowHost::of(fx.ctx());
    host.keep_access_tree();
    fx.settle();

    let all = listed(&host, json!({}));
    let order = labels(&all);
    assert!(place(&order, "Open") < place(&order, "Save") && place(&order, "Save") < place(&order, "Archive"), "tree order: {order:?}");
    let widgets = all["widgets"].as_array().expect("a widget list");
    assert_eq!(all["count"].as_u64(), Some(widgets.len() as u64), "{all}");
    assert_eq!(all["truncated"], false);
    assert!(widgets.iter().all(|w| w["depth"].as_u64().is_some_and(|depth| depth >= 1)), "the root is not listed: {all}");
    let ids: Vec<&str> = widgets.iter().filter_map(|w| w["id"].as_str()).collect();
    assert!(ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id)), "each node once: {ids:?}");
    let (save, archive) = (widget(&all, "Save"), widget(&all, "Archive"));
    assert!(save["enabled"] == true && save["clickable"] == true, "{save}");
    assert!(archive["enabled"] == false, "{archive}");
    let rect = |w: &Value| w["rect"].as_array().map(|r| r.iter().filter_map(Value::as_f64).collect::<Vec<_>>()).expect("a rect");
    assert!(rect(widget(&all, "Open"))[3] <= rect(save)[1] + 0.5, "Open lies above Save");

    let queried = listed(&host, json!({"query": "SAV"}));
    assert!(labels(&queried).contains(&"Save".to_owned()) && !labels(&queried).contains(&"Open".to_owned()), "{queried}");
    let buttons = listed(&host, json!({"role": "button"}));
    assert!(["Open", "Save", "Archive"].iter().all(|label| labels(&buttons).contains(&(*label).to_owned())), "{buttons}");
    assert!(buttons["widgets"].as_array().into_iter().flatten().all(|w| w["role"].as_str().is_some_and(|role| role.eq_ignore_ascii_case("button"))));
    let fields = listed(&host, json!({"role": "textinput"}));
    assert_eq!(fields["count"], 1, "the one text field, its role matched ignoring case: {fields}");
    assert!(buttons["widgets"].as_array().into_iter().flatten().all(|w| w["id"] != fields["widgets"][0]["id"]), "the field is no button");

    let (focused, unfocused) = (listed(&host, json!({"focused": true})), listed(&host, json!({"focused": false})));
    assert_eq!(focused["count"].as_u64().unwrap_or(0) + unfocused["count"].as_u64().unwrap_or(0), all["count"].as_u64().unwrap_or(0));
    assert!(focused["widgets"].as_array().into_iter().flatten().all(|w| w["focused"] == true), "{focused}");

    let first = listed(&host, json!({"limit": 1}));
    assert_eq!(first["widgets"].as_array().map(Vec::len), Some(1));
    assert_eq!((first["count"].clone(), first["truncated"].clone()), (all["count"].clone(), json!(true)));
    assert_eq!(first["widgets"][0], all["widgets"][0], "the limit keeps the first in tree order");
    assert!(inspect(&host, ViewportId::ROOT, &json!({"nodes": true})).is_err(), "an unknown field is refused");

    open.set(true);
    fx.idle(30);
    let tree = host.access_tree_view(ViewportId::ROOT).expect("the kept tree");
    let behind = listed(&host, json!({}));
    assert!(!labels(&behind).contains(&"Open".to_owned()), "a node behind the modal is not listed: {behind}");
    assert!(labels(&behind).contains(&"Apply".to_owned()), "the modal's own button is: {behind}");
    assert!(resolve(&tree, &NodeTarget::Label("Open".into()), Declared::Click).is_err(), "nor is it resolved");
    assert!(resolve(&tree, &NodeTarget::Label("apply".into()), Declared::Click).is_ok(), "a label matches ignoring case");
}

/// A click by label addresses its widget, not a point: when the application withdraws its input because the layout
/// changed, the click still activates its button and answers with success. Only when the node is gone does it fail,
/// naming the node, and nothing is clicked.
#[trial]
fn a_labelled_click_survives_a_target_change_and_fails_only_when_its_node_is_gone() {
    use craft_automation::control::{ControlChannel, ControlRequest, Reply};

    let saves = Rc::new(Cell::new(0));
    let shown = Rc::new(Cell::new(true));
    let (counted, showing) = (saves.clone(), shown.clone());
    let mut fx = Fixture::new(move |ui| {
        if showing.get() && Button::new("Save").show(ui).clicked() {
            counted.set(counted.get() + 1);
        }
    });
    let host = WindowHost::of(fx.ctx());
    host.keep_access_tree();
    fx.settle();
    let (_transport, requests) = std::sync::mpsc::channel();
    let mut channel = ControlChannel::new(requests);
    let none = |_: usize, _: Pos2| None;
    let wait = |fx: &mut Fixture, channel: &mut ControlChannel, reply: std::sync::mpsc::Receiver<Value>| {
        for _ in 0..32 {
            channel.poll_input(&host);
            if let Ok(answer) = reply.try_recv() {
                return answer;
            }
            fx.frame(Vec::new());
        }
        panic!("the waiter is answered");
    };
    let click = |channel: &mut ControlChannel| {
        input_method("ui.click", &json!({"label": "Save"}), &host, ViewportId::ROOT, &none).expect("a method").expect("Save is on screen");
        let (req, reply) = ControlRequest::new("ui.click", json!({"label": "Save"}));
        channel.settle(req, Reply::AfterInput, None, 0.0);
        reply
    };

    let reply = click(&mut channel);
    host.withdraw_injected(ViewportId::ROOT);
    let answer = wait(&mut fx, &mut channel, reply);
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(saves.get(), 1, "the click reached Save after the change");

    // A key ahead of the click runs a pass with Save gone, so the click's node is gone when the change comes.
    input_method("ui.key", &json!({"key": "A"}), &host, ViewportId::ROOT, &none).expect("a method").expect("valid");
    let reply = click(&mut channel);
    shown.set(false);
    fx.frame(Vec::new());
    host.withdraw_injected(ViewportId::ROOT);
    let answer = wait(&mut fx, &mut channel, reply);
    let error = answer["error"].as_str().unwrap_or_default();
    assert!(error.contains("Save") && error.contains("no longer on screen"), "the failure names the node: {answer}");
    assert_eq!(saves.get(), 1, "nothing was clicked");
    assert!(host.injected_idle());
}

/// A click by label activates its button once; a secondary click opens the node's context menu; a focus by the id
/// `ui.inspect` lists moves the key focus there. A missing, ambiguous, disabled or undeclared target is refused and
/// queues nothing.
#[trial]
fn click_and_focus_by_label_or_id_reach_the_widget_and_refuse_what_they_cannot_name() {
    let saves = Rc::new(Cell::new(0));
    let (counted, name) = (saves.clone(), Rc::new(RefCell::new(String::new())));
    let mut fx = Fixture::new(move |ui| {
        if Button::new("Save").show(ui).clicked() {
            counted.set(counted.get() + 1);
        }
        let layer = Button::new("Layer").show(ui);
        Menu::context("Layer menu", &layer).show(ui, |ui, _| {
            MenuItem::new("Delete layer").show(ui);
        });
        Button::new("Copy").id_salt("first copy").show(ui);
        Button::new("Copy").id_salt("second copy").show(ui);
        Button::new("Archive").enabled(false).show(ui);
        TextField::new("Name", Bind::bound(&mut *name.borrow_mut())).show(ui);
    });
    let (host, ctx) = (WindowHost::of(fx.ctx()), fx.ctx().clone());
    host.keep_access_tree();
    fx.settle();
    let none = |_: usize, _: Pos2| None;
    let send = |fx: &mut Fixture, method: &str, params: Value| {
        input_method(method, &params, &host, ViewportId::ROOT, &none).expect("an input method").expect("a target it can name");
        fx.run_injected().settle();
    };

    send(&mut fx, "ui.click", json!({"label": "save"}));
    assert_eq!(saves.get(), 1, "the click by label activated Save once");

    let field = listed(&host, json!({"role": "TextInput"}))["widgets"][0]["id"].clone();
    assert!(field.is_string(), "the text field is listed with its id");
    let before = listed(&host, json!({"focused": true}));
    assert!(before["widgets"].as_array().into_iter().flatten().all(|w| w["id"] != field), "the field has no focus yet: {before}");
    send(&mut fx, "ui.focus", json!({"id": field}));
    let focused = listed(&host, json!({"focused": true}));
    assert_eq!(focused["widgets"].as_array().map(|w| w.iter().map(|w| w["id"].clone()).collect::<Vec<_>>()), Some(vec![field]), "{focused}");

    // Refused while no popup is open, so each is refused for what it names, not for a covered window.
    let refused = [
        ("ui.click", json!({"label": "Nothing here"})),
        ("ui.click", json!({"id": "1"})),
        ("ui.click", json!({"label": "copy"})),
        ("ui.click", json!({"label": "Archive"})),
        ("ui.click", json!({"label": "Save", "button": "secondary"})),
        ("ui.focus", json!({"label": "Nothing here"})),
    ];
    for (method, params) in refused {
        let answer = input_method(method, &params, &host, ViewportId::ROOT, &none);
        assert!(matches!(answer, Some(Err(_))), "{method} {params} is refused: {answer:?}");
        assert!(host.injected_idle(), "{method} {params} left nothing waiting");
        assert!(hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "{method} {params} queued nothing");
    }
    fx.settle();
    assert_eq!(saves.get(), 1, "no refused request clicked");

    assert_eq!(listed(&host, json!({"query": "Delete layer"}))["count"], 0, "the menu starts closed");
    send(&mut fx, "ui.click", json!({"label": "Layer", "button": "secondary"}));
    assert!(listed(&host, json!({"query": "Delete layer"}))["count"].as_u64().is_some_and(|n| n >= 1), "the context menu opened");
    assert_eq!(saves.get(), 1, "nothing else was clicked");
}

/// An `id` that is not a number is an automation key: a click by it reaches the one node reported with that key, and
/// `ui.inspect` lists the key. A key two nodes share is refused with their count, a key no node has is refused, and
/// neither queues anything; a decimal `id` still names the node by its id.
#[trial]
fn a_key_names_exactly_one_reported_node() {
    let saves = Rc::new(Cell::new(0));
    let counted = saves.clone();
    let mut fx = Fixture::new(move |ui| {
        if Button::new("Save").automation_key("save").show(ui).clicked() {
            counted.set(counted.get() + 1);
        }
        Button::new("Copy").id_salt("first copy").automation_key("copy").show(ui);
        Button::new("Copy").id_salt("second copy").automation_key("copy").show(ui);
        Button::new("Plain").show(ui);
    });
    let (host, ctx) = (WindowHost::of(fx.ctx()), fx.ctx().clone());
    host.keep_access_tree();
    fx.settle();
    let none = |_: usize, _: Pos2| None;
    let click = |params: &Value| input_method("ui.click", params, &host, ViewportId::ROOT, &none).expect("an input method");

    click(&json!({"id": "save"})).expect("the key names Save");
    fx.run_injected().settle();
    assert_eq!(saves.get(), 1, "the click by key activated Save once");

    let all = listed(&host, json!({}));
    let save = widget(&all, "Save");
    assert_eq!(save["key"], "save", "inspect lists the key: {save}");
    assert!(widget(&all, "Plain").get("key").is_none(), "a node with no key lists none: {all}");

    click(&json!({"id": "copy"})).expect_err("two nodes share the key");
    click(&json!({"id": "nothing"})).expect_err("no node has the key");
    assert!(host.injected_idle(), "the refusals left nothing waiting");
    assert!(hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "the refusals queued nothing");
    fx.settle();
    assert_eq!(saves.get(), 1, "no refused request clicked");

    click(&json!({"id": save["id"].clone()})).expect("a decimal id names the node by id");
    fx.run_injected().settle();
    assert_eq!(saves.get(), 2, "the click by id activated Save");
}

/// A click by key on a disabled widget is delivered and the widget refuses it, as a user's click is: nothing acts,
/// `ui.inspect` still reports it disabled, and a click by its label is still refused.
#[trial]
fn a_click_by_key_reaches_a_disabled_widget_which_refuses_it() {
    let archives = Rc::new(Cell::new(0));
    let counted = archives.clone();
    let mut fx = Fixture::new(move |ui| {
        if Button::new("Archive").automation_key("archive").enabled(false).show(ui).clicked() {
            counted.set(counted.get() + 1);
        }
    });
    let host = WindowHost::of(fx.ctx());
    host.keep_access_tree();
    fx.settle();
    let none = |_: usize, _: Pos2| None;
    let click = |params: &Value| input_method("ui.click", params, &host, ViewportId::ROOT, &none).expect("an input method");

    click(&json!({"id": "archive"})).expect("a click by key is delivered to the disabled widget");
    fx.run_injected().settle();
    assert_eq!(archives.get(), 0, "the disabled widget refused the press");
    assert_eq!(widget(&listed(&host, json!({})), "Archive")["enabled"], false, "inspect reports it disabled");
    click(&json!({"label": "Archive"})).expect_err("a click by label is refused");
}

/// A click by key on a button a scrolling stack's view clips asks the stack to scroll it into view first and then
/// presses it, as a user scrolls to a control before clicking it: the button ends inside the view and is pressed once.
/// A key the tree does not have stays an error and queues nothing.
#[trial]
fn a_click_by_key_on_a_clipped_node_scrolls_it_into_view_first() {
    use craft_ui::contract::Scroll;
    use craft_ui::layout_components::Stack;
    use craft_ui::testing::layout::Block;

    let (presses, view) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(egui::Rect::NOTHING)));
    let (counted, seen) = (presses.clone(), view.clone());
    let mut fx = Fixture::new(move |ui| {
        Stack::new().fill_width().room_height(100.0).show(ui, |ui, _| {
            Stack::new().fill_width().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                if !ui.is_sizing_pass() {
                    seen.set(cx.rect);
                }
                Block::new(egui::Vec2::new(100.0, 300.0)).show(ui);
                if Button::new("Far").automation_key("far").show(ui).clicked() {
                    counted.set(counted.get() + 1);
                }
            });
        });
    });
    fx.room(egui::Vec2::new(300.0, 200.0));
    let (host, ctx) = (WindowHost::of(fx.ctx()), fx.ctx().clone());
    host.keep_access_tree();
    fx.settle();
    let none = |_: usize, _: Pos2| None;
    let far = |host: &WindowHost| {
        let tree = host.access_tree_view(ViewportId::ROOT).expect("the kept tree");
        let key = resolve(&tree, &NodeTarget::Key("far".into()), Declared::Click).expect("the button is in the tree");
        tree.bounds_of(key).expect("the button's bounds")
    };
    let shows = |view: egui::Rect, rect: egui::Rect| rect.height() > 1.0 && view.expand(0.5).contains_rect(rect);
    assert!(!shows(view.get(), far(&host)), "the button starts clipped: {:?} in {:?}", far(&host), view.get());

    input_method("ui.click", &json!({"id": "far"}), &host, ViewportId::ROOT, &none).expect("an input method").expect("the key names the button");
    fx.run_injected().settle();
    assert!(shows(view.get(), far(&host)), "the click scrolled the button into view: {:?} in {:?}", far(&host), view.get());
    assert_eq!(presses.get(), 1, "and then pressed it once");

    let missing = input_method("ui.click", &json!({"id": "nowhere"}), &host, ViewportId::ROOT, &none).expect("an input method");
    assert!(missing.is_err(), "a key not in the tree is refused: {missing:?}");
    assert!(host.injected_idle() && hook_without_pass(&ctx, ViewportId::ROOT).is_empty(), "the refusal queued nothing");
}

/// A part declared with `SubNode::automation_key` is keyed `<owner key>.<part>` once the owner has a key (a segment
/// of a keyed `Segmented`, its entry keyed `ok`), and a click by that key resolves to the part; the same part under an
/// owner with no key reports no key at all.
#[trial]
fn a_part_key_is_the_owner_key_and_the_part_name() {
    let entries = [Entry::new(0_u8, "OK").key("ok"), Entry::new(1_u8, "Cancel")];
    let mut fx = Fixture::new(move |ui| {
        Segmented::new("Answer", Bind::given(1_u8), &entries).automation_key("dlg").show(ui);
        Segmented::new("Unkeyed", Bind::given(1_u8), &entries).id_salt("unkeyed").show(ui);
    });
    let host = WindowHost::of(fx.ctx());
    host.keep_access_tree();
    fx.settle();
    let tree = host.access_tree_view(ViewportId::ROOT).expect("the kept tree");

    let keyed = tree.find_key("dlg.ok");
    assert_eq!(keyed.len(), 1, "one node is keyed with the owner's key and the part name");
    assert_eq!(tree.name_of(keyed[0]), Some("OK"), "it is the keyed segment");
    assert_eq!(tree.find_key("dlg").len(), 1, "the owner keeps its own key");
    assert!(tree.find_key("ok").is_empty(), "a part name is never a key alone");
    let oks: Vec<_> = tree.with_role(Role::RADIO_BUTTON).into_iter().filter(|key| tree.name_of(*key) == Some("OK")).collect();
    assert_eq!(oks.len(), 2, "both owners show the part");
    assert_eq!(oks.iter().filter(|key| tree.key_of(**key).is_some()).count(), 1, "the part of the unkeyed owner reports no key");
    assert_eq!(resolve(&tree, &NodeTarget::Key("dlg.ok".into()), Declared::Click), Ok(keyed[0]), "a click by the part key reaches it");
}

/// A `ui.click` on a node is processed, as the control channel answers it at a pass end, only once a widget drawn
/// before the node shows what the click changed. Guards the reply going out with the pass the click acted in, whose
/// earlier widgets still drew the state before it, so a client reading the window after the reply saw a half-updated
/// frame (a toolbar above a clicked list without the buttons the pick enables).
#[trial]
fn a_click_is_processed_once_widgets_drawn_before_its_node_show_it() {
    let (adds, waiting) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(false)));
    let processed: Rc<Cell<Option<(u32, u32)>>> = Rc::default();
    let (count, wait, seen) = (adds.clone(), waiting.clone(), processed.clone());
    let mut fx = Fixture::new(move |ui| {
        let shown = count.get();
        ui.label(format!("{shown} added"));
        if Button::new("Add").show(ui).clicked() {
            count.set(count.get() + 1);
        }
        if wait.get() && WindowHost::of(ui.ctx()).injected_idle_at_pass_end() {
            wait.set(false);
            seen.set(Some((shown, count.get())));
        }
    });
    let host = WindowHost::of(fx.ctx());
    host.keep_access_tree();
    fx.settle();
    input_method("ui.click", &json!({"label": "Add"}), &host, ViewportId::ROOT, &|_, _| None).expect("an input method").expect("Add is named");
    waiting.set(true);
    for _ in 0..8 {
        fx.frame(Vec::new());
    }
    let (shown, added) = processed.get().expect("the click was processed");
    assert_eq!(added, 1, "the click added once");
    assert_eq!(shown, added, "the label drawn before Add showed the click when it was processed");
}
