//! Linux global menu (`com.canonical.dbusmenu`) protocol model, stable ids, host authorization,
//! and hosted-state transitions.

use std::cell::Cell;
use std::rc::Rc;

use craft_menu::linux::{EventOutcome, HostChange, MenuCore, MenuValue, REGISTRAR_NAME, UnauthorizedSender};
use craft_menu::{Backend, CommandRef, Dispatch, Event, Item, LayoutOptions, Menu, MenuBar, MenuRole, NativeMenu, Node, Target, desktop_layout};
use craft_ui::testing::trial;

use crate::sample::chord;

fn sample_linux_bar() -> MenuBar {
    let save = Item::new("file.save", "Save_As").shortcut(chord("Cmd+S"));
    let grid = Item::new("view.grid", "Show Grid").check(true);
    let mixed = Item::new("view.guides", "Guides").mixed();
    let mode = Item::new("view.mode.outline", "Outline").radio(true);
    let disabled = Item::new("edit.redo", "Redo").enabled(false);

    let scripts = Node::submenu(
        "Scripts",
        vec![
            Node::Item(Item::new(CommandRef::with_params("script.run", serde_json::json!({"path": "B.js"})), "B.js")),
            Node::Item(Item::new(CommandRef::with_params("script.run", serde_json::json!({"path": "C.js"})), "C.js")),
        ],
    );

    let file = Menu::new("File", vec![Node::heading("Document"), Node::Item(save), Node::Separator, scripts]).role(MenuRole::File);
    let view = Menu::new("View", vec![Node::Item(grid), Node::Item(mixed), Node::Item(mode), Node::Item(disabled)]).role(MenuRole::View);

    desktop_layout(&MenuBar::new(vec![file, view]), Target::Linux, &LayoutOptions::new("Sample")).bar
}

#[trial]
fn dbusmenu_layout_and_properties() {
    let bar = sample_linux_bar();
    let mut core = MenuCore::new(&bar, false);
    core.host_mut().set_service_owner("org.kde.plasmashell", Some(":1.42"));

    let (change, revision, root) = core.get_layout(Some(":1.42"), 0, -1, &[]);
    assert_eq!(change, HostChange::Confirmed);
    assert_eq!(revision, 1);
    assert_eq!(root.id, 0);
    assert_eq!(root.properties.get("children-display"), Some(&MenuValue::Str("submenu".to_owned())));
    assert!(!root.children.is_empty());

    // Escaped underscores, shortcuts, toggle states, headings, separators.
    let save_id = core.snapshot().item_id(&CommandRef::new("file.save")).expect("save item id");
    assert_eq!(core.get_property(save_id, "label"), Some(MenuValue::Str("Save__As".to_owned())));
    assert_eq!(core.get_property(save_id, "enabled"), Some(MenuValue::Bool(true)));
    assert_eq!(core.get_property(save_id, "shortcut"), Some(MenuValue::Shortcut(vec![vec!["Control".to_owned(), "S".to_owned()]])));
    // Spec defaults on unset known properties, None on unknown properties or unknown ids.
    assert_eq!(core.get_property(save_id, "type"), Some(MenuValue::Str("standard".to_owned())));
    assert_eq!(core.get_property(0, "label"), Some(MenuValue::Str(String::new())));
    assert_eq!(core.get_property(save_id, "not-a-real-property"), None);
    assert_eq!(core.get_property(999_999, "label"), None);

    let grid_id = core.snapshot().item_id(&CommandRef::new("view.grid")).expect("grid item id");
    assert_eq!(core.get_property(grid_id, "toggle-type"), Some(MenuValue::Str("checkmark".to_owned())));
    assert_eq!(core.get_property(grid_id, "toggle-state"), Some(MenuValue::I32(1)));

    let mixed_id = core.snapshot().item_id(&CommandRef::new("view.guides")).expect("mixed item id");
    assert_eq!(core.get_property(mixed_id, "toggle-type"), Some(MenuValue::Str("checkmark".to_owned())));
    assert_eq!(core.get_property(mixed_id, "toggle-state"), Some(MenuValue::I32(-1)));

    let radio_id = core.snapshot().item_id(&CommandRef::new("view.mode.outline")).expect("radio item id");
    assert_eq!(core.get_property(radio_id, "toggle-type"), Some(MenuValue::Str("radio".to_owned())));
    assert_eq!(core.get_property(radio_id, "toggle-state"), Some(MenuValue::I32(1)));

    // GetGroupProperties with empty ids returns every snapshot node; explicit ids filters to them.
    let (_, all_props) = core.get_group_properties(Some(":1.42"), &[], &["label".to_owned()]);
    assert!(all_props.len() > 4);
    assert_eq!(all_props[0].0, 0);
    let (_, explicit_props) = core.get_group_properties(Some(":1.42"), &[save_id, 999_999], &["label".to_owned()]);
    assert_eq!(explicit_props.len(), 1);
    assert_eq!(explicit_props[0].0, save_id);
}

#[trial]
fn dbusmenu_ids_stay_stable_and_stale_id_clicks_are_rejected() {
    let cmd_a = CommandRef::with_params("script.run", serde_json::json!({"path": "A.js"}));
    let cmd_b = CommandRef::with_params("script.run", serde_json::json!({"path": "B.js"}));
    let cmd_c = CommandRef::with_params("script.run", serde_json::json!({"path": "C.js"}));

    let bar_v1 = sample_linux_bar();
    let mut core = MenuCore::new(&bar_v1, false);
    core.host_mut().set_service_owner(REGISTRAR_NAME, Some(":1.13"));
    core.get_layout(Some(":1.13"), 0, -1, &[]);

    let id_b_v1 = core.snapshot().item_id(&cmd_b).expect("B.js in v1");
    let id_c_v1 = core.snapshot().item_id(&cmd_c).expect("C.js in v1");

    // Rebuilding the exact same bar does not bump revision or change ids.
    assert_eq!(core.sync(&bar_v1), None);
    assert_eq!(core.snapshot().item_id(&cmd_b), Some(id_b_v1));

    // Insert A.js before B.js and remove C.js.
    let mut bar_v2 = bar_v1.clone();
    for menu in &mut bar_v2.menus {
        for node in &mut menu.children {
            if let Node::Submenu { label, children, .. } = node
                && label == "Scripts"
            {
                *children = vec![Node::Item(Item::new(cmd_a.clone(), "A.js")), Node::Item(Item::new(cmd_b.clone(), "B.js"))];
            }
        }
    }
    assert_eq!(core.sync(&bar_v2), Some(2));

    let id_a_v2 = core.snapshot().item_id(&cmd_a).expect("A.js in v2");
    let id_b_v2 = core.snapshot().item_id(&cmd_b).expect("B.js in v2");
    assert_eq!(id_b_v2, id_b_v1, "surviving item keeps its id when a sibling is inserted before it");
    assert_ne!(id_a_v2, id_b_v1, "new item never takes a surviving item's id");
    assert_ne!(id_a_v2, id_c_v1, "new item never reuses a removed item's id");

    // Clicking the stale id of removed C.js runs nothing.
    assert_eq!(core.handle_event(Some(":1.13"), id_c_v1, "clicked"), EventOutcome::NotFound);
    assert!(core.drain().is_empty());

    // Clicking B.js's original id still runs B.js, not A.js.
    assert_eq!(core.handle_event(Some(":1.13"), id_b_v1, "clicked"), EventOutcome::Accepted { queued: true });
    assert_eq!(core.drain(), vec![Event::Click(cmd_b)]);
}

#[trial]
fn dbusmenu_refuses_unknown_and_non_host_senders() {
    let bar = sample_linux_bar();
    let mut core = MenuCore::new(&bar, false);
    let save_id = core.snapshot().item_id(&CommandRef::new("file.save")).expect("save item id");

    // Before any desktop host is confirmed, every caller (and missing sender) is refused.
    assert!(!core.is_hosted());
    assert_eq!(core.handle_event(None, save_id, "clicked"), EventOutcome::Refused);
    assert_eq!(core.handle_event(Some(":1.99"), save_id, "clicked"), EventOutcome::Refused);
    assert_eq!(core.handle_event_group(Some(":1.99"), &[(save_id, "clicked")]), Err(UnauthorizedSender));
    assert!(core.drain().is_empty());

    // An unknown peer calling GetLayout does not confirm hosting and cannot run commands.
    let (change, _, _) = core.get_layout(Some(":1.99"), 0, -1, &[]);
    assert_eq!(change, HostChange::Unchanged);
    assert!(!core.is_hosted());
    assert_eq!(core.handle_event(Some(":1.99"), save_id, "clicked"), EventOutcome::Refused);

    // Once a recognized desktop menu host reads the layout, only that host is accepted.
    core.host_mut().set_service_owner(REGISTRAR_NAME, Some(":1.13"));
    let (change, _, _) = core.get_layout(Some(":1.13"), 0, -1, &[]);
    assert_eq!(change, HostChange::Confirmed);
    assert!(core.is_hosted());

    assert_eq!(core.handle_event(Some(":1.99"), save_id, "clicked"), EventOutcome::Refused);
    assert_eq!(core.handle_event_group(Some(":1.99"), &[(save_id, "clicked")]), Err(UnauthorizedSender));
    assert!(core.drain().is_empty());

    assert_eq!(core.handle_event(Some(":1.13"), save_id, "clicked"), EventOutcome::Accepted { queued: true });
    assert_eq!(core.drain(), vec![Event::Click(CommandRef::new("file.save"))]);

    // After the host leaves the bus, even its old unique name is refused again.
    assert_eq!(core.host_mut().peer_disconnected(":1.13"), HostChange::Lost);
    assert!(!core.is_hosted());
    assert_eq!(core.handle_event(Some(":1.13"), save_id, "clicked"), EventOutcome::Refused);
    assert!(core.drain().is_empty());
}

#[trial]
fn x11_registrar_departure_and_replacement_restores_in_window_bar() {
    let bar = sample_linux_bar();
    let mut core = MenuCore::new(&bar, true);
    core.host_mut().set_service_owner(REGISTRAR_NAME, Some(":1.20"));
    core.host_mut().set_service_owner("org.kde.plasmashell", Some(":1.21"));

    // RegisterWindow alone does not hide the in-window bar until the panel actually reads the menu.
    assert!(!core.is_hosted());
    assert_eq!(core.get_layout(Some(":1.21"), 0, -1, &[]).0, HostChange::Confirmed);
    assert!(core.is_hosted());

    // If the registrar leaves the bus, hosted drops to false so the in-window bar returns.
    let gone = core.host_mut().set_service_owner(REGISTRAR_NAME, None);
    assert_eq!(gone.host_change, HostChange::Lost);
    assert!(!gone.reregister_x11);
    assert!(!core.is_hosted());

    // When a new registrar appears, X11 re-registration is requested while remaining unhosted until read.
    let replaced = core.host_mut().set_service_owner(REGISTRAR_NAME, Some(":1.30"));
    assert!(replaced.reregister_x11);
    assert!(!core.is_hosted());
}

#[trial]
fn x11_registrar_appearing_after_install_registers_and_confirms_on_read() {
    // Installed on X11 while com.canonical.AppMenu.Registrar is not yet running: stays unhosted.
    let bar = sample_linux_bar();
    let mut core = MenuCore::new(&bar, true);
    assert!(!core.is_hosted());

    // Initial owner lookup reports no registrar on the bus yet.
    let initial = core.host_mut().set_service_owner(REGISTRAR_NAME, None);
    assert_eq!(initial.host_change, HostChange::Unchanged);
    assert!(!initial.reregister_x11);
    assert!(!core.is_hosted());

    // Later, a global menu widget starts and acquires com.canonical.AppMenu.Registrar:
    // NameOwnerChanged triggers X11 RegisterWindow, while staying unhosted until the host reads.
    let appeared = core.host_mut().set_service_owner(REGISTRAR_NAME, Some(":1.55"));
    assert_eq!(appeared.host_change, HostChange::Unchanged);
    assert!(appeared.reregister_x11);
    assert!(!core.is_hosted());

    // Once the registrar reads the exported layout, the menu becomes hosted and accepts clicks.
    let (change, _, _) = core.get_layout(Some(":1.55"), 0, -1, &[]);
    assert_eq!(change, HostChange::Confirmed);
    assert!(core.is_hosted());
    let save_id = core.snapshot().item_id(&CommandRef::new("file.save")).expect("save id");
    assert_eq!(core.handle_event(Some(":1.55"), save_id, "clicked"), EventOutcome::Accepted { queued: true });
}

struct HostedBackend(Rc<Cell<bool>>);

impl Backend for HostedBackend {
    fn sync(&mut self, _: &MenuBar) {}
    fn drain(&mut self) -> Vec<Event> {
        Vec::new()
    }
    fn hosted(&self) -> bool {
        self.0.get()
    }
    fn attach(&mut self, _: Dispatch) {}
}

#[trial]
fn native_menu_is_hosted_tracks_backend_host_lifecycle() {
    let hosted = Rc::new(Cell::new(false));
    let menu = NativeMenu::new(Box::new(HostedBackend(hosted.clone())));
    assert!(!menu.is_hosted(), "in-window bar stays visible before a host confirms");
    hosted.set(true);
    assert!(menu.is_hosted(), "in-window bar hides once a host confirms");
    hosted.set(false);
    assert!(!menu.is_hosted(), "in-window bar returns when the host leaves");
}

#[trial]
fn all_disabled_submenu_honors_open_with_disabled_children() {
    let disabled_closed = Node::submenu("DisabledClosed", vec![Node::Item(Item::new("a.one", "One").enabled(false))]);
    let disabled_open = Node::submenu("DisabledOpen", vec![Node::Item(Item::new("a.two", "Two").enabled(false))]).open_with_disabled_children(true);
    let file = Menu::new("File", vec![disabled_closed, disabled_open]).role(MenuRole::File);
    let bar = MenuBar::new(vec![file]);
    let mut core = MenuCore::new(&bar, false);
    core.host_mut().set_service_owner(REGISTRAR_NAME, Some(":1.13"));

    let (_, _, root) = core.get_layout(Some(":1.13"), 0, -1, &[]);
    let file_node = &root.children[0];
    let closed_node = file_node
        .children
        .iter()
        .find(|n| n.properties.get("label") == Some(&MenuValue::Str("DisabledClosed".to_owned())))
        .expect("DisabledClosed submenu");
    let open_node = file_node
        .children
        .iter()
        .find(|n| n.properties.get("label") == Some(&MenuValue::Str("DisabledOpen".to_owned())))
        .expect("DisabledOpen submenu");
    assert_eq!(closed_node.properties.get("enabled"), Some(&MenuValue::Bool(false)));
    assert_eq!(open_node.properties.get("enabled"), Some(&MenuValue::Bool(true)));
}

#[trial]
fn linux_text_editing_click_taps_linux_redo_chord_and_normalizes_ctrl() {
    let redo = Item::new("edit.redo", "Redo").shortcut(chord("Cmd+Y"));
    let undo = Item::new("edit.undo", "Undo").shortcut(chord("Ctrl+Z"));
    let edit = Menu::new("Edit", vec![Node::Item(undo), Node::Item(redo)]).role(MenuRole::Edit);
    let bar = MenuBar::new(vec![edit]);
    let mut core = MenuCore::new(&bar, false);

    // Exercise MenuCore directly through a Dispatch configured with text_editing=true.
    struct AttachGrab(Rc<std::cell::RefCell<Option<Dispatch>>>);
    impl Backend for AttachGrab {
        fn sync(&mut self, _: &MenuBar) {}
        fn drain(&mut self) -> Vec<Event> {
            Vec::new()
        }
        fn attach(&mut self, dispatch: Dispatch) {
            *self.0.borrow_mut() = Some(dispatch);
        }
    }
    let grabbed = Rc::new(std::cell::RefCell::new(None));
    let mut driver = NativeMenu::new(Box::new(AttachGrab(grabbed.clone())));
    driver.set_gate(craft_menu::Gate::default().text_editing(true));
    core.attach(grabbed.borrow_mut().take().expect("dispatch attached"));
    core.host_mut().set_service_owner(REGISTRAR_NAME, Some(":1.13"));
    core.get_layout(Some(":1.13"), 0, -1, &[]);

    let redo_id = core.snapshot().item_id(&CommandRef::new("edit.redo")).expect("redo id");
    let undo_id = core.snapshot().item_id(&CommandRef::new("edit.undo")).expect("undo id");
    assert_eq!(core.handle_event(Some(":1.13"), redo_id, "clicked"), EventOutcome::Accepted { queued: true });
    assert_eq!(core.handle_event(Some(":1.13"), undo_id, "clicked"), EventOutcome::Accepted { queued: true });
    assert_eq!(core.drain(), vec![Event::Tap(chord("Cmd+Y")), Event::Tap(chord("Cmd+Z"))]);
}

#[trial]
fn clear_host_drops_cached_confirmation_on_bus_loss() {
    let bar = sample_linux_bar();
    let mut core = MenuCore::new(&bar, false);
    core.host_mut().set_service_owner(REGISTRAR_NAME, Some(":1.13"));
    core.get_layout(Some(":1.13"), 0, -1, &[]);
    assert!(core.is_hosted());

    assert_eq!(core.host_mut().clear_host(), HostChange::Lost);
    assert!(!core.is_hosted());
    assert_eq!(core.host_mut().clear_host(), HostChange::Unchanged);
}

#[trial]
fn modal_gate_greys_items_using_backends_platform_rules() {
    struct SyncCapture {
        platform: craft_keymap::Platform,
        synced: Rc<std::cell::RefCell<Option<MenuBar>>>,
    }
    impl Backend for SyncCapture {
        fn sync(&mut self, bar: &MenuBar) {
            *self.synced.borrow_mut() = Some(bar.clone());
        }
        fn drain(&mut self) -> Vec<Event> {
            Vec::new()
        }
        fn platform(&self) -> craft_keymap::Platform {
            self.platform
        }
        fn attach(&mut self, _: Dispatch) {}
    }

    let build = || {
        let redo = Item::new("edit.redo", "Redo").shortcut(chord("Cmd+Y"));
        let save = Item::new("file.save", "Save").shortcut(chord("Cmd+S"));
        let bar = MenuBar::new(vec![Menu::new("Edit", vec![Node::Item(redo), Node::Item(save)]).role(MenuRole::Edit)]);
        desktop_layout(&bar, Target::Linux, &LayoutOptions::new("Test"))
    };

    let states = |bar: &MenuBar| -> Vec<(String, bool)> {
        bar.menus
            .iter()
            .find(|m| m.role == MenuRole::Edit)
            .expect("edit menu")
            .children
            .iter()
            .filter_map(|n| match n {
                Node::Item(it) => Some((it.command.id.clone(), it.enabled)),
                _ => None,
            })
            .collect()
    };

    let linux_synced = Rc::new(std::cell::RefCell::new(None));
    let mut linux_driver = NativeMenu::new(Box::new(SyncCapture { platform: craft_keymap::Platform::Linux, synced: linux_synced.clone() }));
    assert_eq!(linux_driver.platform(), craft_keymap::Platform::Linux);
    linux_driver.set_gate(craft_menu::Gate::default().modal(true));
    linux_driver.sync_with(&1u32, build);
    let linux_bar = linux_synced.borrow().clone().expect("linux synced bar");
    assert_eq!(states(&linux_bar), vec![("edit.redo".to_owned(), true), ("file.save".to_owned(), false)]);

    let mac_synced = Rc::new(std::cell::RefCell::new(None));
    let mut mac_driver = NativeMenu::new(Box::new(SyncCapture { platform: craft_keymap::Platform::Mac, synced: mac_synced.clone() }));
    assert_eq!(mac_driver.platform(), craft_keymap::Platform::Mac);
    mac_driver.set_gate(craft_menu::Gate::default().modal(true));
    mac_driver.sync_with(&1u32, build);
    let mac_bar = mac_synced.borrow().clone().expect("mac synced bar");
    assert_eq!(states(&mac_bar), vec![("edit.redo".to_owned(), false), ("file.save".to_owned(), false)]);
}
