//! The live keyboard pane (`Options::keyboard_live`): modifiers held on the real keyboard show, a clicked or pressed key
//! selects its command, and a drawn key clicked while a shortcut is being recorded presses it.

use craft_keymap::{Binding, CommandDef, CommandRef, Keymap, Platform, Policy, Scope, Scopes};
use craft_menu::shortcuts::{ClickCells, KeyboardPlace, Options};
use craft_ui::contract::Role;
use craft_ui::testing::access::focused_key;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Target, pointer, trial};
use egui::{Key, Modifiers};

use super::fixture::{self, Rig};

fn live(options: &mut Options) {
    options.keyboard = true;
    options.keyboard_live = true;
    options.size = Some(egui::vec2(980.0, 690.0));
}

fn rig(tune: impl FnOnce(&mut Options)) -> Rig {
    Rig::tuned(Platform::Mac, |options| {
        live(options);
        tune(options);
    })
}

fn cmd() -> Modifiers {
    Modifiers { mac_cmd: true, command: true, ..Modifiers::NONE }
}

/// The drawn key that types `key` with what is shown: it is named `key`, or `key: its commands`.
fn cap(rig: &Rig, key: &str) -> Target {
    let tree = rig.fixture.tree();
    rig.fixture
        .by_role(Role::BUTTON)
        .into_iter()
        .find(|node| tree.name_of(node.node).is_some_and(|name| name == key || name.starts_with(&format!("{key}: "))))
        .unwrap_or_else(|| panic!("no drawn key {key}: {:?}", rig.names_with(Role::BUTTON, key)))
}

fn click_cap(rig: &mut Rig, key: &str) {
    let target = cap(rig, key);
    rig.fixture.click(&target);
    rig.pass();
}

fn selected(rig: &Rig) -> Option<String> {
    let shared = rig.shared.borrow();
    shared.state.snapshot(&shared.km).and_then(|snapshot| snapshot.selected).map(|command| command.id)
}

fn recording(rig: &Rig) -> bool {
    rig.shared.borrow().state.is_recording()
}

fn has_key_named(rig: &Rig, start: &str) -> bool {
    rig.names_with(Role::BUTTON, start).iter().any(|name| name.starts_with(start))
}

fn query(rig: &Rig) -> String {
    let shared = rig.shared.borrow();
    shared.state.snapshot(&shared.km).expect("shown").query
}

fn focus_search(rig: &mut Rig) {
    let search = rig.fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("the search field");
    rig.fixture.click(&search);
    rig.pass();
}

/// Records into Loop's shortcut cell, as a second shortcut.
fn record_loop(rig: &mut Rig) {
    rig.shared.borrow_mut().state.select(&CommandRef::from("timeline.loop"));
    rig.pass();
    rig.click("Add a shortcut to Loop");
    assert!(recording(rig), "premise: the cell records");
}

#[trial]
fn held_modifiers_count_with_the_toggles_and_let_go_returns_to_them() {
    let mut rig = rig(|_| {});
    rig.click("\u{21e7} Shift");
    assert!(!has_key_named(&rig, "\u{21e7}\u{2318}S"), "premise: only Shift is on");
    rig.fixture.hold(cmd());
    rig.fixture.idle(2);
    let held = rig.names_with(Role::BUTTON, "\u{21e7}\u{2318}S:");
    assert!(held.iter().any(|name| name.contains("Save As")), "Shift toggled and Command held show Shift+Cmd+S: {held:?}");
    rig.fixture.hold(Modifiers::NONE);
    rig.fixture.idle(2);
    assert!(!has_key_named(&rig, "\u{21e7}\u{2318}S"), "let go: Command is off again");
    assert!(has_key_named(&rig, "\u{21e7}S"), "and the toggled Shift stays");
}

#[trial]
fn a_clicked_key_selects_the_command_it_runs() {
    let mut rig = rig(|_| {});
    assert_ne!(selected(&rig).as_deref(), Some("timeline.loop"), "premise");
    click_cap(&mut rig, "L");
    assert_eq!(selected(&rig).as_deref(), Some("timeline.loop"));
    // A free key lists itself and leaves the selection.
    click_cap(&mut rig, "Q");
    assert_eq!(selected(&rig).as_deref(), Some("timeline.loop"));
}

#[trial]
fn a_key_pressed_on_the_keyboard_selects_the_command_it_runs() {
    let mut rig = rig(|_| {});
    // Focus on the pane: a free key selects nothing.
    click_cap(&mut rig, "Q");
    let before = selected(&rig);
    rig.press(Modifiers::NONE, Key::L);
    assert_ne!(selected(&rig), before);
    assert_eq!(selected(&rig).as_deref(), Some("timeline.loop"));
    rig.press(cmd(), Key::E);
    assert_eq!(selected(&rig).as_deref(), Some("file.export"), "with its modifiers");
}

/// Typing elsewhere in the dialog is not a key of the pane.
#[trial]
fn a_key_typed_in_the_search_field_selects_nothing() {
    let mut rig = rig(|_| {});
    let search = rig.fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("the search field");
    rig.fixture.click(&search);
    rig.pass();
    let before = selected(&rig);
    rig.fixture.type_key(Key::L, "l");
    rig.pass();
    assert_eq!(selected(&rig), before);
    assert_eq!(rig.shared.borrow().state.snapshot(&rig.shared.borrow().km).expect("shown").query, "l");
}

/// The keys that move through the pane and work the dialog keep their work.
#[trial]
fn tab_arrows_space_and_escape_select_no_command_of_their_own() {
    let catalog = ["Tab", "Left", "Right", "Up", "Down", "Enter", "Space", "Escape"]
        .iter()
        .map(|key| {
            let binding = Binding::parse(key).unwrap_or_else(|e| panic!("{key}: {e}"));
            CommandDef::new(format!("key.{key}").as_str(), format!("Bound to {key}"), Scope::app()).with_default(binding)
        })
        .collect();
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), fixture::options().with(live), None);
    click_cap(&mut rig, "Q");
    let before = selected(&rig);
    let start = rig.fixture.focused_stop();
    rig.press(Modifiers::NONE, Key::ArrowRight);
    assert_ne!(rig.fixture.focused_stop(), start, "the arrow moves to the next key");
    for key in [Key::ArrowLeft, Key::ArrowDown, Key::ArrowUp, Key::Enter, Key::Space, Key::Tab] {
        rig.press(Modifiers::NONE, key);
        assert_eq!(selected(&rig), before, "{key:?}");
    }
    rig.press(Modifiers::NONE, Key::Escape);
    assert!(!rig.is_open(), "Escape still closes the dialog");
}

#[trial]
fn a_key_clicked_while_a_cell_records_is_recorded_with_the_shown_modifiers() {
    let mut rig = rig(|_| {});
    record_loop(&mut rig);
    // A modifier clicked while recording toggles it and the cell records on.
    rig.click("\u{2325} Option");
    assert!(recording(&rig), "a toggle does not end the recording");
    rig.fixture.hold(cmd());
    rig.fixture.idle(2);
    click_cap(&mut rig, "\u{2325}\u{2318}K");
    assert!(!recording(&rig));
    assert_eq!(rig.bindings("timeline.loop"), ["L", "Cmd+Alt+K"]);
}

#[trial]
fn a_drawn_modifier_and_key_clicked_while_recording_are_recorded() {
    let mut rig = rig(|_| {});
    record_loop(&mut rig);
    let option = rig.fixture.by_role(Role::BUTTON).into_iter().filter(|node| rig.fixture.tree().name_of(node.node) == Some("\u{2325} Option"));
    let drawn = option.max_by(|a, b| a.rect.top().total_cmp(&b.rect.top())).expect("the drawn Option key");
    rig.fixture.click(&drawn);
    rig.pass();
    assert!(recording(&rig), "a drawn modifier does not end the recording");
    click_cap(&mut rig, "\u{2325}K");
    assert_eq!(rig.bindings("timeline.loop"), ["L", "Alt+K"]);
}

#[trial]
fn a_clicked_key_that_is_taken_raises_the_conflict() {
    let mut rig = rig(|_| {});
    // Export… and the marquee tools work in the same scope, so the tools' M is a conflict for it.
    rig.click("Add a shortcut to Export\u{2026}");
    click_cap(&mut rig, "M");
    assert_eq!(rig.bindings("file.export"), ["Cmd+E"], "nothing is taken unasked");
    assert!(rig.has("Keep Both"), "the dialog asks: {:?}", rig.names_with(Role::BUTTON, ""));
}

#[trial]
fn a_key_clicked_while_new_shortcut_records_fills_its_field() {
    let mut rig = rig(|_| {});
    click_cap(&mut rig, "L");
    let field = rig.names_with(Role::BUTTON, "New shortcut").into_iter().next().expect("the recorder");
    rig.click(&field);
    assert!(recording(&rig), "premise");
    click_cap(&mut rig, "F9");
    assert!(!recording(&rig));
    rig.click("Assign");
    assert_eq!(rig.bindings("timeline.loop"), ["L", "F9"]);
}

#[trial]
fn a_key_clicked_while_a_shortcut_is_replaced_replaces_it() {
    let mut rig = rig(|_| {});
    click_cap(&mut rig, "L");
    rig.click("Replace L for Loop");
    assert!(recording(&rig), "premise");
    rig.click("\u{2325} Option");
    assert!(recording(&rig), "a toggle above the keys does not end it");
    click_cap(&mut rig, "\u{2325}F9");
    assert_eq!(rig.bindings("timeline.loop"), ["Alt+F9"]);
}

/// An assistive technology's click reaches a drawn key while a Mouse cell records: it is no key for that cell, so a
/// drawn Delete must not take the click the cell records over.
#[trial]
fn a_drawn_delete_leaves_a_mouse_cells_click_in_place() {
    let mut rig = rig(|options| options.clicks = ClickCells::Column);
    let alternate = Binding::parse("Alt+MMB").expect("a click");
    {
        let mut shared = rig.shared.borrow_mut();
        let save = CommandRef::from("file.save");
        let mut bindings = shared.km.bindings(&save);
        bindings.push(alternate);
        shared.km.set_bindings(&save, bindings, Policy::Keep).expect("set");
    }
    rig.pass();
    let chips = rig.names_with(Role::BUTTON, "Save: ");
    let chip = chips.iter().find(|name| name.contains("MMB")).unwrap_or_else(|| panic!("the click's chip: {chips:?}"));
    rig.click(chip);
    assert!(recording(&rig), "premise: the Mouse cell records");
    let delete = cap(&rig, "\u{2326}");
    rig.fixture.access(AccessActionKind::Click, &delete).settle();
    assert_eq!(rig.bindings("file.save").len(), 2);
}

#[trial]
fn assign_to_selected_can_be_left_out() {
    let mut rig = rig(|options| options.keyboard_assign = false);
    click_cap(&mut rig, "L");
    assert!(!rig.has("Assign to Selected"));
}

#[trial]
fn without_the_option_the_pane_keeps_to_its_toggles() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        live(options);
        options.keyboard_live = false;
    });
    let before = selected(&rig);
    click_cap(&mut rig, "L");
    rig.press(Modifiers::NONE, Key::E);
    assert_eq!(selected(&rig), before, "neither a click nor a key selects");
    assert!(rig.has("Assign to Selected"));
    rig.fixture.hold(cmd());
    rig.fixture.idle(2);
    assert!(!has_key_named(&rig, "\u{2318}S"), "a held modifier is not shown");
}

/// With the keyboard under the table, the table scrolls to the command a key selects.
#[trial]
fn the_selected_command_comes_into_view_with_the_keyboard_under_the_table() {
    let mut catalog: Vec<CommandDef> = (0..80).map(|n| CommandDef::new(format!("row.{n}").as_str(), format!("Row {n}"), Scope::app())).collect();
    catalog.push(CommandDef::new("last.one", "Last One", Scope::app()).with_default(Binding::parse("L").expect("L")));
    let options = fixture::options().with(|o| {
        live(o);
        o.keyboard_place = KeyboardPlace::Below;
    });
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), options, None);
    assert!(rig.names_with(Role::ROW, "Last One").is_empty(), "premise: the last row is far out of view");
    click_cap(&mut rig, "L");
    rig.fixture.idle(3);
    assert!(!rig.names_with(Role::ROW, "Last One").is_empty(), "{:?}", rig.names_with(Role::ROW, ""));
    // Scrolled away again, the key of the command already selected brings it back.
    let mut rows = rig.fixture.by_role(Role::ROW);
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    let row = rows.swap_remove(rows.len() / 2);
    rig.fixture.frame(vec![pointer::moved(row.center())]);
    for _ in 0..40 {
        rig.fixture.frame(vec![pointer::wheel(200.0)]);
    }
    rig.fixture.idle(30);
    assert!(rig.has_role(Role::ROW, "Row 0"), "premise: scrolled to the top: {:?}", rig.names_with(Role::ROW, ""));
    click_cap(&mut rig, "L");
    rig.fixture.idle(3);
    assert!(!rig.has_role(Role::ROW, "Row 0"), "back down at its row: {:?}", rig.names_with(Role::ROW, ""));
}

/// Copy, Cut and Paste reach an app as clipboard events, not as keys: with the focus on a drawn key they are presses of C,
/// X and V all the same.
#[trial]
fn a_copy_pressed_on_the_keyboard_selects_the_command_on_c() {
    let catalog = vec![CommandDef::new("edit.copy", "Copy", Scope::app()).with_default(Binding::parse("Cmd+C").expect("Cmd+C"))];
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), fixture::options().with(live), None);
    click_cap(&mut rig, "Q");
    rig.shared.borrow_mut().state.select(&CommandRef::from("nothing"));
    rig.fixture.hold(cmd());
    rig.fixture.frame(vec![egui::Event::Copy]).settle();
    assert_eq!(selected(&rig).as_deref(), Some("edit.copy"));
}

/// Each clipboard command of a frame is a press, not only the first.
#[trial]
fn two_edit_commands_before_the_next_frame_are_both_looked_up_in_order() {
    let catalog: Vec<CommandDef> = ["C", "V"]
        .iter()
        .map(|key| {
            let chord = format!("Cmd+{key}");
            let binding = Binding::parse(&chord).unwrap_or_else(|e| panic!("{chord}: {e}"));
            CommandDef::new(format!("on.{key}").as_str(), format!("On {key}"), Scope::app()).with_default(binding)
        })
        .collect();
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), fixture::options().with(live), None);
    click_cap(&mut rig, "Q");
    rig.fixture.hold(cmd());
    for (events, last) in
        [([egui::Event::Copy, egui::Event::Paste("text".into())], "on.V"), ([egui::Event::Paste("text".into()), egui::Event::Copy], "on.C")]
    {
        rig.fixture.frame(events.to_vec()).settle();
        assert_eq!(selected(&rig).as_deref(), Some(last));
    }
}

/// The dialog's own Undo keeps its key while a drawn key has the focus.
#[trial]
fn undo_still_undoes_with_the_focus_on_a_drawn_key() {
    let mut rig = rig(|_| {});
    record_loop(&mut rig);
    click_cap(&mut rig, "F9");
    assert_eq!(rig.bindings("timeline.loop"), ["L", "F9"], "premise");
    click_cap(&mut rig, "Q");
    rig.press(cmd(), Key::Z);
    assert_eq!(rig.bindings("timeline.loop"), ["L"]);
}

/// An app binds Cmd+Z to its Undo command: a press the dialog takes for its own Undo or Redo is not looked up too.
#[trial]
fn the_dialogs_undo_and_redo_keys_leave_the_selection_and_the_search() {
    let command = |id: &str, label: &str, key: &str| {
        let binding = Binding::parse(key).unwrap_or_else(|e| panic!("{key}: {e}"));
        CommandDef::new(id, label, Scope::app()).with_default(binding)
    };
    let catalog = vec![command("edit.undo", "Undo", "Cmd+Z"), command("edit.redo", "Redo", "Cmd+Shift+Z"), command("timeline.loop", "Loop", "L")];
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), fixture::options().with(live), None);
    let search = rig.fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("the search field");
    rig.fixture.click(&search);
    for (key, text) in [(Key::L, "l"), (Key::O, "o"), (Key::O, "o"), (Key::P, "p")] {
        rig.fixture.type_key(key, text);
    }
    rig.pass();
    record_loop(&mut rig);
    click_cap(&mut rig, "F9");
    assert_eq!(rig.bindings("timeline.loop"), ["L", "F9"], "premise");
    click_cap(&mut rig, "Q");
    let shown = |rig: &Rig| (selected(rig), rig.shared.borrow().state.snapshot(&rig.shared.borrow().km).expect("shown").query);
    let before = shown(&rig);
    assert_eq!(before, (Some("timeline.loop".to_owned()), "loop".to_owned()), "premise");
    rig.press(cmd(), Key::Z);
    assert_eq!(rig.bindings("timeline.loop"), ["L"], "the dialog undid");
    assert_eq!(shown(&rig), before, "Undo");
    rig.press(Modifiers { shift: true, ..cmd() }, Key::Z);
    assert_eq!(rig.bindings("timeline.loop"), ["L", "F9"], "the dialog redid");
    assert_eq!(shown(&rig), before, "Redo");
}

/// macOS hands a Control-click on as a secondary click: on a drawn key with Control held it is a click all the same.
#[trial]
fn a_control_click_on_a_drawn_key_is_recorded_on_a_mac() {
    let control = Modifiers { ctrl: true, ..Modifiers::NONE };
    for (held, cap_name, recorded) in [(control, "\u{2303}K", "Ctrl+K"), (Modifiers { shift: true, ..control }, "\u{2303}\u{21e7}K", "Ctrl+Shift+K")]
    {
        let mut rig = rig(|_| {});
        record_loop(&mut rig);
        rig.fixture.hold(held);
        rig.fixture.idle(2);
        click_cap(&mut rig, cap_name);
        assert!(!recording(&rig), "{recorded}");
        assert_eq!(rig.bindings("timeline.loop"), ["L", recorded]);
    }
}

#[trial]
fn a_control_click_on_a_drawn_key_selects_its_command_on_a_mac() {
    let catalog = vec![CommandDef::new("on.k", "On K", Scope::app()).with_default(Binding::parse("Ctrl+K").expect("Ctrl+K"))];
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), fixture::options().with(live), None);
    rig.fixture.hold(Modifiers { ctrl: true, ..Modifiers::NONE });
    rig.fixture.idle(2);
    click_cap(&mut rig, "\u{2303}K");
    assert_eq!(selected(&rig).as_deref(), Some("on.k"));
}

/// A Control-click on a Mac focuses the key as any other click does: the next key pressed is a key of the pane, not a
/// letter for the field that had the focus before.
#[trial]
fn a_control_click_on_a_drawn_key_takes_the_focus_on_a_mac() {
    let mut rig = rig(|_| {});
    focus_search(&mut rig);
    rig.fixture.hold(Modifiers { ctrl: true, ..Modifiers::NONE });
    rig.fixture.idle(2);
    click_cap(&mut rig, "\u{2303}K");
    rig.fixture.hold(Modifiers::NONE);
    rig.fixture.idle(2);
    rig.fixture.type_key(Key::L, "l");
    rig.pass();
    assert_eq!(query(&rig), "", "the letter is not typed into the search field");
    assert_eq!(selected(&rig).as_deref(), Some("timeline.loop"));
    assert_eq!(focused_key(rig.fixture.tree()), cap(&rig, "K").node, "the clicked key is the active one");
}

/// Only a secondary press that clicks a drawn key of a live pane moves the focus.
#[trial]
fn other_secondary_presses_leave_the_focus_where_it_was() {
    let control = Modifiers { ctrl: true, ..Modifiers::NONE };
    // A right-click on a drawn key, and a Control-click on a toggle above the keys.
    let mut live_rig = rig(|_| {});
    focus_search(&mut live_rig);
    let field = focused_key(live_rig.fixture.tree());
    let at = cap(&live_rig, "K").rect.center();
    live_rig.fixture.frame(vec![pointer::moved(at)]);
    live_rig.fixture.frame(vec![pointer::secondary(at, true)]);
    live_rig.fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert_eq!(focused_key(live_rig.fixture.tree()), field, "a right-click");
    live_rig.fixture.hold(control);
    live_rig.fixture.idle(2);
    live_rig.click("\u{21e7} Shift");
    assert_eq!(focused_key(live_rig.fixture.tree()), field, "a toggle");
    // Without the option.
    let mut plain = rig(|options| options.keyboard_live = false);
    focus_search(&mut plain);
    let field = focused_key(plain.fixture.tree());
    plain.fixture.hold(control);
    plain.fixture.idle(2);
    click_cap(&mut plain, "K");
    assert_eq!(focused_key(plain.fixture.tree()), field, "the option is off");
}

#[trial]
fn a_control_click_on_a_drawn_key_while_recording_leaves_it_unfocused() {
    let mut rig = rig(|_| {});
    record_loop(&mut rig);
    rig.fixture.hold(Modifiers { ctrl: true, ..Modifiers::NONE });
    rig.fixture.idle(2);
    click_cap(&mut rig, "\u{2303}K");
    assert_eq!(rig.bindings("timeline.loop"), ["L", "Ctrl+K"], "premise: recorded");
    assert_ne!(focused_key(rig.fixture.tree()), cap(&rig, "\u{2303}K").node);
}

#[trial]
fn a_key_clicked_while_searching_by_key_is_the_key_searched_for() {
    let mut rig = rig(|_| {});
    rig.click("Search by key");
    assert!(recording(&rig), "premise");
    click_cap(&mut rig, "L");
    let shared = rig.shared.borrow();
    assert_eq!(shared.state.snapshot(&shared.km).expect("shown").query, "L");
}

/// A command the app keeps out of the dialog is not the one a key selects.
#[trial]
fn a_key_selects_no_command_the_app_hides() {
    let mut rig = rig(|options| options.visible = Some(|command| command.command.id != "tool.marquee"));
    click_cap(&mut rig, "M");
    assert_eq!(selected(&rig).as_deref(), Some("tool.ellipse"));
}

/// Windows sends Shift+Delete as a Cut and Shift+Insert as a Paste: on a drawn key they are presses of Delete and Insert.
#[trial]
fn shift_delete_and_shift_insert_on_windows_are_not_x_and_v() {
    let catalog = ["Delete", "X", "Insert", "V"]
        .iter()
        .map(|key| {
            let chord = format!("Shift+{key}");
            let binding = Binding::parse(&chord).unwrap_or_else(|e| panic!("{chord}: {e}"));
            CommandDef::new(format!("on.{key}").as_str(), format!("On {key}"), Scope::app()).with_default(binding)
        })
        .collect();
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Windows), fixture::options().with(live), None);
    click_cap(&mut rig, "Q");
    rig.fixture.hold(Modifiers::SHIFT);
    for (event, command) in [(egui::Event::Cut, "on.Delete"), (egui::Event::Paste("text".into()), "on.Insert")] {
        rig.fixture.frame(vec![event]).settle();
        assert_eq!(selected(&rig).as_deref(), Some(command));
    }
}

/// In a narrow dialog the toggles' row is wider than the keys under it, and all of it is part of recording.
#[trial]
fn a_toggle_past_the_keys_does_not_end_recording_in_a_narrow_dialog() {
    for width in [560.0, 620.0] {
        let mut rig = rig(|options| {
            options.size = Some(egui::vec2(width, 690.0));
            options.keyboard_place = KeyboardPlace::Above;
        });
        click_cap(&mut rig, "L");
        rig.click("Replace L for Loop");
        assert!(recording(&rig), "premise at {width}");
        rig.click("\u{21e7} Shift");
        assert!(recording(&rig), "the Shift toggle ends the recording at {width}");
    }
}

/// A press and release as egui reports them, with the modifiers of that moment.
fn tap(key: Key, modifiers: Modifiers) -> [egui::Event; 2] {
    [true, false].map(|pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers })
}

#[trial]
fn every_key_pressed_before_the_next_frame_is_looked_up_in_order() {
    let mut rig = rig(|_| {});
    click_cap(&mut rig, "Q");
    rig.fixture.frame([tap(Key::L, Modifiers::NONE), tap(Key::M, Modifiers::NONE)].concat()).settle();
    assert!(selected(&rig).is_some_and(|command| command.starts_with("tool.")), "M came last: {:?}", selected(&rig));
    // A free key lists itself and leaves what the key before it selected.
    rig.fixture.frame([tap(Key::L, Modifiers::NONE), tap(Key::Q, Modifiers::NONE)].concat()).settle();
    assert_eq!(selected(&rig).as_deref(), Some("timeline.loop"));
}

/// Command let go, or pressed, before the frame that reads the press is not a modifier of that press.
#[trial]
fn a_key_is_looked_up_with_the_modifiers_of_its_own_press() {
    let mut rig = rig(|_| {});
    click_cap(&mut rig, "Q");
    rig.fixture.frame(tap(Key::E, cmd()).to_vec()).settle();
    assert_eq!(selected(&rig).as_deref(), Some("file.export"), "Command was down at the press");
    rig.fixture.hold(cmd());
    rig.fixture.idle(2);
    rig.fixture.frame(tap(Key::L, Modifiers::NONE).to_vec()).settle();
    assert_eq!(selected(&rig).as_deref(), Some("timeline.loop"), "Command came after the press");
}

/// Only the presses the dialog took for its own Undo or Redo are not looked up: the others of the same frame are.
#[trial]
fn a_press_the_dialog_does_not_take_is_looked_up_beside_one_it_does() {
    let command = |id: &str, label: &str, key: &str| {
        let binding = Binding::parse(key).unwrap_or_else(|e| panic!("{key}: {e}"));
        CommandDef::new(id, label, Scope::app()).with_default(binding)
    };
    let catalog = vec![command("edit.undo", "Undo", "Cmd+Z"), command("timeline.loop", "Loop", "L"), command("timeline.mark", "Mark", "K")];
    // The second Undo of a frame has nothing left to do in Toggle mode; a plain key is never the dialog's.
    for (second, found) in [(tap(Key::Z, cmd()), "edit.undo"), (tap(Key::K, Modifiers::NONE), "timeline.mark")] {
        let mut rig = Rig::new(Keymap::new(catalog.clone(), Scopes::new(), Platform::Mac), fixture::options().with(live), None);
        record_loop(&mut rig);
        click_cap(&mut rig, "F9");
        assert_eq!(rig.bindings("timeline.loop"), ["L", "F9"], "premise");
        click_cap(&mut rig, "Q");
        rig.fixture.frame([tap(Key::Z, cmd()), second].concat()).settle();
        assert_eq!(rig.bindings("timeline.loop"), ["L"], "the dialog undid, once");
        assert_eq!(selected(&rig).as_deref(), Some(found));
    }
}

/// A host that turns the option off while a shortcut is being replaced leaves no part of the pane in the recording.
#[trial]
fn a_key_clicked_as_the_option_goes_off_ends_the_recording() {
    let mut rig = rig(|options| options.keyboard_place = KeyboardPlace::Below);
    click_cap(&mut rig, "L");
    rig.click("Replace L for Loop");
    assert!(recording(&rig), "premise");
    let at = cap(&rig, "K").rect.center();
    rig.shared.borrow_mut().options.keyboard_live = false;
    rig.fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    assert!(!recording(&rig));
}
