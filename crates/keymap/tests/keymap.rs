//! Integration tests of craft-keymap: keymap.

use craft_keymap::{
    Active, Binding, Chord, CommandDef, CommandRef, DeleteKeys, Dispatch, DropReason, Key, KeyInput, Keymap, Layout, Lookup, MAX_COMMANDS, Matcher,
    Mods, Overrides, Platform, Policy, Press, Problem, Scope, Scopes, Trigger,
};
use serde_json::json;

fn chord(text: &str) -> Chord {
    Chord::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn scope(name: &str) -> Scope {
    Scope::new(name).unwrap()
}

fn b(text: &str) -> Binding {
    Binding::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn cmd(id: &str) -> CommandRef {
    CommandRef::new(id)
}

fn app(id: &str, keys: &[&str]) -> CommandDef {
    keys.iter().fold(CommandDef::new(id, id, Scope::app()), |e, k| e.with_default(b(k)))
}

#[test]
fn a_replacement_that_is_too_long_to_store_leaves_both_commands_intact() {
    let context = "Text".repeat(16);
    let scope = scope(&context);
    let command = cmd("text.save");
    let other = cmd("text.export");
    let trigger = Trigger::parse("Cmd+Ctrl+Alt+Shift+IntlBackslash Cmd+Ctrl+Alt+Shift+IntlBackslash").unwrap();
    let held = Binding::new(trigger);
    let catalog = || vec![app("text.save", &["Cmd+S"]), CommandDef::new("text.export", "Export Text", scope.clone()).with_default(held.clone())];
    let mut km = Keymap::new(catalog(), Scopes::new().with_context(&context), Platform::Mac);
    let original = Binding::in_scope(Trigger::parse("Cmd+K").unwrap(), scope.clone());
    km.set_bindings(&command, vec![original.clone()], Policy::Keep).unwrap();
    let saved = km.overrides().clone();

    let replacement = Binding::in_scope(trigger, scope.clone());
    assert!(matches!(km.set_bindings(&command, vec![replacement], Policy::Steal), Err(craft_keymap::AssignError::Unstorable { .. })));
    assert_eq!(km.bindings(&command), std::slice::from_ref(&original));
    assert_eq!(km.bindings(&other), std::slice::from_ref(&held));
    assert_eq!(km.overrides(), &saved);

    let mut reopened = Keymap::new(catalog(), Scopes::new().with_context(&context), Platform::Mac);
    reopened.set_overrides(km.overrides().clone());
    assert_eq!(reopened.bindings(&command), [original]);
}

#[test]
fn a_binding_that_would_reload_in_another_scope_is_refused() {
    let command = cmd("text.save");
    let mut km = Keymap::new(vec![app("text.save", &["Cmd+S"])], Scopes::new().with_context("Cmd+"), Platform::Mac);
    let binding = Binding::in_scope(Trigger::parse("Cmd+:").unwrap(), scope("Cmd+"));
    assert!(matches!(km.set_bindings(&command, vec![binding], Policy::Keep), Err(craft_keymap::AssignError::Unstorable { .. })));
    assert_eq!(km.bindings(&command), [b("Cmd+S")]);
    assert!(km.overrides().is_empty());
}

#[test]
fn editing_one_shortcut_keeps_a_saved_spelling_that_can_be_read_back() {
    let command = cmd("text.save");
    let catalog = || vec![app("text.save", &["Cmd+S"])];
    let scopes = || Scopes::new().with_context("Cmd+");
    let mut km = Keymap::new(catalog(), scopes(), Platform::Mac);
    let scoped = Binding::in_scope(Trigger::parse("Cmd+:").unwrap(), scope("Cmd+"));
    let stored = "Cmd+: Cmd + :";
    let mut overrides = Overrides::new();
    assert!(overrides.insert(command.key(), vec![stored.into(), "Cmd+S".into()]));
    km.set_overrides(overrides);
    assert!(km.bindings(&command).contains(&scoped));

    assert!(km.remove(&command, &b("Cmd+S")));
    assert_eq!(km.overrides().get(&command.key()).unwrap(), [stored]);
    let mut reopened = Keymap::new(catalog(), scopes(), Platform::Mac);
    reopened.set_overrides(km.overrides().clone());
    assert_eq!(reopened.bindings(&command), [scoped]);
}

fn in_scope(id: &str, home: &str, keys: &[&str]) -> CommandDef {
    keys.iter().fold(CommandDef::new(id, id, scope(home)), |e, k| e.with_default(b(k)))
}

fn run(id: &str) -> Lookup {
    Lookup::Run(cmd(id))
}

fn scopes() -> Scopes {
    Scopes::new().with_panel("Timeline").with_panel("Composition").with_share("Timeline", "Composition").with_context("Text")
}

fn press(km: &Keymap, text: &str, active: &Active) -> Lookup {
    km.lookup(&chord(text), false, active)
}

#[test]
fn lookup_picks_the_nearest_scope() {
    let catalog = vec![
        app("edit.copy", &["Cmd+C"]),
        in_scope("timeline.copy", "Timeline", &["Cmd+C"]),
        app("file.bake", &["Cmd+B"]),
        in_scope("text.bold", "Text", &["Cmd+B", "Cmd+I"]),
        in_scope("timeline.loop", "Timeline", &["L"]),
    ];
    let km = Keymap::new(catalog.clone(), scopes(), Platform::Mac);
    let text = ["Text"];
    assert_eq!(press(&km, "Cmd+C", &Active::NONE), run("edit.copy"));
    assert_eq!(press(&km, "Cmd+C", &Active::panel("Timeline")), run("timeline.copy"));
    assert_eq!(press(&km, "Cmd+C", &Active::panel("Composition")), run("timeline.copy"), "sharing panel");
    assert_eq!(press(&km, "Cmd+C", &Active::panel("Effects")), run("edit.copy"));
    assert_eq!(press(&km, "Cmd+B", &Active::panel("Timeline")), run("file.bake"));
    assert_eq!(press(&km, "Cmd+B", &Active { panel: Some("Timeline"), contexts: &text, typing: false }), run("text.bold"));
    assert_eq!(press(&km, "Cmd+I", &Active::NONE), Lookup::None, "inactive context");
    assert_eq!(press(&km, "L", &Active::panel("Effects")), run("timeline.loop"), "fallthrough");
    assert_eq!(km.lookup(&chord("L"), true, &Active::panel("Timeline")), Lookup::None, "double press is its own trigger");

    let strict = Keymap::new(catalog, scopes().with_panel_fallthrough(false), Platform::Mac);
    assert_eq!(press(&strict, "L", &Active::panel("Effects")), Lookup::None);
    assert_eq!(press(&strict, "L", &Active::panel("Timeline")), run("timeline.loop"));
}

/// A command shows a chord only where the lookup runs it: of two application commands on one chord the catalog-first
/// one shows it and is its holder, the other shows its next key; a panel or context binding shows where it applies,
/// and a panel-only chord's holder is the panel's command.
#[test]
fn a_command_shows_only_the_chords_the_lookup_runs_it_for() {
    let catalog = vec![
        app("layer.hide", &["Cmd+,"]),
        app("edit.settings", &["Cmd+,", "Cmd+Alt+,"]),
        app("view.extras", &["Cmd+H"]),
        in_scope("timeline.copy", "Timeline", &["Cmd+C"]),
        app("edit.copy", &["Cmd+C"]),
        in_scope("text.bold", "Text", &["Cmd+B"]),
        in_scope("timeline.loop", "Timeline", &["Cmd+L"]),
    ];
    let km = Keymap::new(catalog, scopes().with_panel_fallthrough(false), Platform::Mac);
    assert_eq!(km.shown_chord(&cmd("layer.hide")), Some(chord("Cmd+,")));
    assert_eq!(km.shown_chord(&cmd("edit.settings")), Some(chord("Cmd+Alt+,")), "the shadowed key is not shown");
    assert_eq!(km.holder(&chord("Cmd+,")), Some(cmd("layer.hide")));
    assert_eq!(km.shown_chord(&cmd("timeline.copy")), Some(chord("Cmd+C")), "in its panel the panel's command runs");
    assert_eq!(km.shown_chord(&cmd("edit.copy")), Some(chord("Cmd+C")));
    assert_eq!(km.holder(&chord("Cmd+C")), Some(cmd("edit.copy")), "with no panel focused");
    assert_eq!(km.shown_chord(&cmd("text.bold")), Some(chord("Cmd+B")));
    assert_eq!(km.holder(&chord("Cmd+L")), Some(cmd("timeline.loop")), "a panel-only chord");
    assert_eq!(km.holder(&chord("Cmd+K")), None);

    let alone = Keymap::new(vec![app("layer.hide", &["Cmd+,"]), app("edit.settings", &["Cmd+,"])], Scopes::new(), Platform::Mac);
    assert_eq!(alone.shown_chord(&cmd("edit.settings")), None, "every key shadowed");
}

/// Every single press that runs a command is among its shown chords, the shown chord first: a shadowed chord and a
/// double press are left out, and a chord bound in two scopes is there once.
#[test]
fn shown_chords_list_every_single_press_that_runs_the_command() {
    let catalog = vec![
        app("layer.hide", &["Cmd+,"]),
        app("edit.settings", &["Cmd+,", "Cmd+Alt+,", "F5", "F6"]),
        in_scope("timeline.loop", "Timeline", &["Cmd+L"]),
        app("view.extras", &[]),
        app("tool.brush", &["J", "B"]).with_dispatch(Dispatch::App),
    ];
    let mut km = Keymap::new(catalog, scopes(), Platform::Mac);
    assert_eq!(*km.shown_chords(&cmd("edit.settings")), [chord("Cmd+Alt+,"), chord("F5"), chord("F6")]);
    assert_eq!(km.shown_chord(&cmd("edit.settings")), Some(chord("Cmd+Alt+,")));
    assert_eq!(*km.shown_chords(&cmd("tool.brush")), [chord("J"), chord("B")], "a command the app runs itself");
    assert!(km.shown_chords(&cmd("view.extras")).is_empty() && km.shown_chords(&cmd("no.command")).is_empty());

    let loops = Trigger::single(chord("Cmd+L"));
    let list = vec![Binding::in_scope(loops, Scope::app()), Binding::in_scope(loops, scope("Timeline")), b("F7 F7"), b("F9")];
    km.set_bindings(&cmd("timeline.loop"), list, Policy::Refuse).expect("free chords");
    assert_eq!(*km.shown_chords(&cmd("timeline.loop")), [chord("Cmd+L"), chord("F9")]);
}

/// Several chords are a comma apart in one line, and a middle dot apart when one of them is on the comma key.
#[test]
fn a_list_of_chords_keeps_them_apart() {
    let list = |keys: &[&str]| Chord::display_list(&keys.iter().map(|key| chord(key)).collect::<Vec<_>>(), Platform::Windows);
    assert_eq!(list(&[]), "");
    assert_eq!(list(&[","]), ",");
    assert_eq!(list(&["Shift+/", "F1"]), "Shift+/, F1");
    assert_eq!(list(&[",", "Shift+,"]), ", · Shift+,");
}

/// A command the app runs itself keeps its bindings and the chord they show, and matching passes over it: the lookup
/// finds nothing for its chords, the command holds none, another command on a chord it binds still shows it, and an
/// assignment takes nothing from it.
#[test]
fn a_command_the_app_runs_itself_shows_its_chords_and_matches_none() {
    let own = |id: &str, keys: &[&str]| app(id, keys).with_dispatch(Dispatch::App);
    let km = Keymap::new(vec![own("tool.brush", &["J", "B"])], Scopes::new(), Platform::Mac);
    assert_eq!(km.shown_chord(&cmd("tool.brush")), Some(chord("J")), "its first binding shows");
    assert_eq!(km.bindings(&cmd("tool.brush")), [b("J"), b("B")], "and the shortcut editor lists them");
    assert_eq!(press(&km, "J", &Active::NONE), Lookup::None, "the lookup passes over its chords");
    assert_eq!(press(&km, "B", &Active::NONE), Lookup::None);
    assert_eq!(km.holder(&chord("J")), None, "it holds no chord");
    assert!(km.holders(&chord("J")).is_empty());

    // Another command on a chord it binds runs, and it still shows its own chord: nothing here shadows it.
    let shared = Keymap::new(vec![own("tool.brush", &["J"]), app("view.grid", &["J"])], Scopes::new(), Platform::Mac);
    assert_eq!(press(&shared, "J", &Active::NONE), run("view.grid"), "the chord is the other command's");
    assert_eq!(shared.shown_chord(&cmd("tool.brush")), Some(chord("J")));
    assert_eq!(shared.shown_chord(&cmd("view.grid")), Some(chord("J")));
    assert!(shared.conflicts().is_empty(), "a chord the app runs clashes with nothing here");

    // Assigning a chord it binds to another command takes nothing from it.
    let mut stealer = Keymap::new(vec![own("tool.brush", &["B"]), app("view.grid", &["J"])], Scopes::new(), Platform::Mac);
    let done = stealer.assign(&cmd("view.grid"), b("B"), Policy::Steal).expect("the assignment is taken");
    assert!(done.taken_from.is_empty(), "the command the app runs keeps its binding");
    assert_eq!(stealer.bindings(&cmd("tool.brush")), [b("B")]);
    assert_eq!(press(&stealer, "B", &Active::NONE), run("view.grid"));
}

/// A keymap's basis is equal for the keymap after an edit, for a clone and for one built again from the same parts, and
/// differs as soon as one of the parts does.
#[test]
fn a_basis_tells_a_replaced_keymap_from_an_equal_one() {
    let catalog = || vec![app("layer.hide", &["Cmd+,"]).with_path(vec!["Layer".into(), "Hide".into()]), app("view.extras", &["Cmd+H"])];
    let build = |catalog| Keymap::new(catalog, Scopes::new(), Platform::Mac);
    let mut km = build(catalog());
    let basis = km.basis();
    km.assign(&cmd("view.extras"), b("Cmd+J"), Policy::Keep).expect("assigns");
    km.set_holds(true);
    assert!(km.has_basis(&basis), "the user's edits and the holds are not part of it");
    assert!(km.clone().has_basis(&basis) && build(catalog()).has_basis(&basis), "the same parts");

    let edited = |edit: fn(&mut CommandDef)| {
        let mut catalog = catalog();
        edit(&mut catalog[0]);
        build(catalog)
    };
    let others = [
        ("label", edited(|def| def.label = "Conceal".into())),
        ("path", edited(|def| def.paths[0][0] = "Object".into())),
        ("own names", edited(|def| def.own_names = vec![(0, 0)])),
        ("default", edited(|def| def.defaults = vec![b("Cmd+.")])),
        ("order", build(catalog().into_iter().rev().collect())),
        ("scopes", Keymap::new(catalog(), Scopes::new().with_panel("Layers"), Platform::Mac)),
        ("platform", Keymap::new(catalog(), Scopes::new(), Platform::Windows)),
        ("reserved chords", build(catalog()).with_reserved(vec![chord("Cmd+Q")])),
        ("shared tool keys", build(catalog()).with_shared_tool_keys(true)),
    ];
    for (part, other) in others {
        assert!(!other.has_basis(&basis), "another {part}");
    }
}

/// Reserving other chords brings back a default that only the earlier chords dropped, so keymaps with an equal basis
/// list the same bindings.
#[test]
fn reserving_other_chords_restores_the_defaults_the_earlier_ones_dropped() {
    let build = || Keymap::new(vec![app("app.quit", &["Cmd+Q"]), app("file.save", &["Cmd+S"])], Scopes::new(), Platform::Mac);
    let km = build().with_reserved(vec![chord("Cmd+Q")]);
    assert_eq!((km.bindings(&cmd("app.quit")), km.bindings(&cmd("file.save"))), (vec![], vec![b("Cmd+S")]));
    let km = km.with_reserved(vec![chord("Cmd+S")]);
    assert_eq!((km.bindings(&cmd("app.quit")), km.bindings(&cmd("file.save"))), (vec![b("Cmd+Q")], vec![]));
    assert_eq!(press(&km, "Cmd+Q", &Active::NONE), run("app.quit"));
    assert!(build().with_reserved(vec![chord("Cmd+S")]).has_basis(&km.basis()));

    // A user's shortcut on a chord that becomes reserved rests while it is: its text stays.
    let mut km = build();
    km.set_bindings(&cmd("file.save"), vec![b("Cmd+K")], Policy::Refuse).expect("a free chord");
    let km = km.with_reserved(vec![chord("Cmd+K")]);
    assert_eq!(km.bindings(&cmd("file.save")), [b("Cmd+S")], "the default stands in");
    assert_eq!(km.with_reserved(vec![]).bindings(&cmd("file.save")), [b("Cmd+K")]);
}

/// The shown chords are worked out when the bindings change, not per call, and follow every change: a key freed by one
/// command shows on the command it no longer shadows, and a stolen key leaves the command it was taken from.
#[test]
fn shown_chords_follow_binding_changes_and_reads_work_out_nothing() {
    let catalog = vec![app("layer.hide", &["Cmd+,"]), app("edit.settings", &["Cmd+,", "Cmd+Alt+,"]), app("view.extras", &["Cmd+H"])];
    let mut km = Keymap::new(catalog, Scopes::new(), Platform::Mac);
    let built = km.shown_builds();
    for _ in 0..100 {
        assert_eq!(km.shown_chord(&cmd("edit.settings")), Some(chord("Cmd+Alt+,")));
    }
    assert_eq!(km.shown_builds(), built, "reads work out no chord");

    assert!(km.clear(&cmd("layer.hide")));
    assert_eq!(km.shown_chord(&cmd("edit.settings")), Some(chord("Cmd+,")), "the freed key shows on the command it no longer shadows");
    km.assign(&cmd("view.extras"), b("Cmd+,"), Policy::Steal).expect("steal");
    assert_eq!(km.shown_chord(&cmd("view.extras")), Some(chord("Cmd+H")));
    assert_eq!(km.shown_chord(&cmd("edit.settings")), Some(chord("Cmd+Alt+,")), "a stolen key leaves the command it was taken from");
    km.reset_all();
    assert_eq!(km.shown_chord(&cmd("layer.hide")), Some(chord("Cmd+,")));
    assert_eq!(km.shown_chord(&cmd("edit.settings")), Some(chord("Cmd+Alt+,")));
}

#[test]
fn overrides_write_the_map_form_unless_a_command_has_several_keys() {
    let mut o = Overrides::new();
    o.insert("edit.copy", vec!["Cmd+K".into()]);
    o.insert("edit.paste", vec![]);
    let text = serde_json::to_string(&o).unwrap();
    assert_eq!(text, r#"{"edit.copy":"Cmd+K","edit.paste":""}"#, "older builds read one text per command");
    assert_eq!(serde_json::from_str::<Overrides>(&text).unwrap(), o);

    o.insert("edit.cut", vec!["Cmd+X".into(), "Shift+Delete".into()]);
    let text = serde_json::to_string(&o).unwrap();
    assert!(text.starts_with(r#"[{"command":"edit.copy","keys":["Cmd+K"]},"#), "{text}");
    assert_eq!(serde_json::from_str::<Overrides>(&text).unwrap(), o);

    // A blank text is kept verbatim (it loads as the defaults), which the map form cannot say.
    let mut blank = Overrides::new();
    blank.insert("edit.copy", vec![" ".into()]);
    let text = serde_json::to_string(&blank).unwrap();
    assert!(text.starts_with('['), "{text}");
    assert_eq!(serde_json::from_str::<Overrides>(&text).unwrap(), blank);

    #[derive(serde::Serialize)]
    struct Prefs {
        #[serde(with = "craft_keymap::keymap::overrides_list")]
        shortcuts: Overrides,
    }
    let mut single = Overrides::new();
    single.insert("edit.copy", vec!["Cmd+K".into()]);
    let text = serde_json::to_string(&Prefs { shortcuts: single }).unwrap();
    assert_eq!(text, r#"{"shortcuts":[{"command":"edit.copy","keys":["Cmd+K"]}]}"#);
}

#[test]
fn hostile_overrides_load_without_panic_and_report_problems() {
    let mut doc = serde_json::Map::new();
    for i in 0..(MAX_COMMANDS + 100) {
        doc.insert(format!("junk.{i}"), json!(["Cmd+Z"]));
    }
    doc.insert("edit.copy".into(), json!(["Cmd+Nope", "x".repeat(10_000), 7, "Shift+C"]));
    doc.insert("a".into(), json!(["Shift+A"]));
    doc.insert("é".repeat(300), json!([]));
    doc.insert("b".into(), json!({"deep": [[[[1]]]]}));
    let o: Overrides = serde_json::from_value(serde_json::Value::Object(doc)).unwrap();
    assert!(o.len() <= MAX_COMMANDS);

    let km = Keymap::new(vec![app("edit.copy", &["Cmd+C"]), app("a", &[])], Scopes::new(), Platform::Linux).with_overrides(o.clone());
    assert_eq!(km.bindings(&cmd("edit.copy")), vec![b("Shift+C")]);
    assert_eq!(km.overrides().get("edit.copy"), Some(&["Cmd+Nope".to_string(), "Shift+C".to_string()][..]), "verbatim");
    let problems = km.problems();
    assert!(problems.iter().any(|p| matches!(p, Problem::TooManyCommands { .. })));
    assert!(problems.contains(&Problem::Dropped { key: "edit.copy".into(), reason: DropReason::TextTooLong }));
    assert!(problems.contains(&Problem::Dropped { key: "edit.copy".into(), reason: DropReason::NotText }));
    assert!(problems.iter().any(|p| matches!(p, Problem::Dropped { reason: DropReason::KeyTooLong, .. })));
    assert!(problems.iter().any(|p| matches!(p, Problem::BadBinding { text, .. } if text == "Cmd+Nope")));
    assert!(problems.iter().any(|p| matches!(p, Problem::UnknownCommand { key } if key == "junk.0")));

    let text = serde_json::to_string(&o).unwrap();
    let again: Overrides = serde_json::from_str(&text).unwrap();
    assert_eq!(again, o);
    assert!(text.starts_with(r#"[{"command":"a","keys":["Shift+A"]},"#), "{}", &text[..80]);
    assert!(serde_json::from_str::<Overrides>(r#"{"x": {"y": 1}, "z": true, "w": null, "v": "Cmd+V"}"#).is_ok());
    let items: Overrides =
        serde_json::from_str(r#"[{"command": "v", "keys": "Cmd+V"}, {"command": "x"}, {"keys": []}, 3, [], {"command": "y", "keys": [1]}]"#).unwrap();
    assert_eq!(items.iter().collect::<Vec<_>>(), [("v", &["Cmd+V".to_string()][..]), ("y", &[][..])]);
    assert_eq!(items.load_notes().len(), 5);

    let twice: Overrides = serde_json::from_str(r#"[{"command": "v", "keys": ["Cmd+V"]}, {"command": "v", "keys": []}]"#).unwrap();
    assert_eq!(twice.get("v"), Some(&["Cmd+V".to_string()][..]), "the first entry stays");
    assert_eq!(twice.load_notes(), [Problem::DuplicateKey { key: "v".into() }]);
    for text in [r#""x""#, "5", "true", "null"] {
        let o: Overrides = serde_json::from_str(text).unwrap();
        assert!(o.is_empty(), "{text}");
        assert_eq!(o.load_notes(), [Problem::Dropped { key: String::new(), reason: DropReason::NotAList }], "{text}");
    }
}

/// A command that opts in to the Alt variant runs on its bound chord with Alt added, wherever its key is rebound to,
/// unless a binding owns the Alt chord itself.
#[test]
fn the_alt_variant_follows_the_commands_key_and_yields_to_a_bound_alt_chord() {
    let alt = |key: Key, cmd: bool, shift: bool| KeyInput::new(Mods { cmd, ctrl: false, alt: true, shift }).with_physical(key);
    let hit = |km: &Keymap, input: &KeyInput| {
        let press = Press { input, repeat: false, now: 0.0, active: &Active::NONE, outer: &[] };
        Matcher::new().press(&Layout::new(), km, &press)
    };
    let new_layer = || app("layer.new.layer", &["F2"]).with_alt_variant();
    let km = Keymap::new(vec![new_layer()], Scopes::new(), Platform::Mac);
    let found = hit(&km, &alt(Key::F2, false, false)).expect("Alt+F2 runs the command bound to F2");
    assert_eq!((found.command, found.alt_variant), (cmd("layer.new.layer"), true));

    let owner = app("layer.new.copy", &["Alt+F2"]);
    let km = Keymap::new(vec![new_layer(), owner], Scopes::new(), Platform::Mac);
    let found = hit(&km, &alt(Key::F2, false, false)).expect("Alt+F2 is bound");
    assert_eq!((found.command, found.alt_variant), (cmd("layer.new.copy"), false), "the bound Alt chord runs its own command");

    let km = Keymap::new(vec![app("layer.new.layer", &["F2"])], Scopes::new(), Platform::Mac);
    assert!(hit(&km, &alt(Key::F2, false, false)).is_none(), "a command that did not opt in has no Alt variant");
}

/// Delete and Backspace: a press runs its own key's binding; with the keys one key (the default) a key with no
/// binding of its own runs the other's, and with the keys apart it runs nothing.
#[test]
fn delete_and_backspace_run_their_own_bindings_and_stand_in_only_as_one_key() {
    let hit = |km: &Keymap, key: Key| {
        let input = KeyInput::new(Mods::NONE).with_physical(key);
        let press = Press { input: &input, repeat: false, now: 0.0, active: &Active::NONE, outer: &[] };
        Matcher::new().press(&Layout::new(), km, &press).map(|hit| hit.command)
    };
    let both = || vec![app("layer.remove", &["Delete"]), app("path.removePoint", &["Backspace"])];
    for keys in [DeleteKeys::OneKey, DeleteKeys::Apart] {
        let km = Keymap::new(both(), Scopes::new(), Platform::Linux).with_delete_keys(keys);
        assert_eq!(hit(&km, Key::Delete), Some(cmd("layer.remove")), "{keys:?}: Delete runs its own binding");
        assert_eq!(hit(&km, Key::Backspace), Some(cmd("path.removePoint")), "{keys:?}: Backspace runs its own binding");
    }
    let delete_only = || vec![app("layer.remove", &["Delete"])];
    let km = Keymap::new(delete_only(), Scopes::new(), Platform::Mac);
    assert_eq!(hit(&km, Key::Backspace), Some(cmd("layer.remove")), "one key: Backspace runs the Delete binding");
    let km = Keymap::new(delete_only(), Scopes::new(), Platform::Mac).with_delete_keys(DeleteKeys::Apart);
    assert_eq!(hit(&km, Key::Backspace), None, "apart: Backspace runs nothing");
}

/// A press passes over the binding of a command the caller refuses (one disabled where it lands): the chord's binding
/// in an outer scope runs instead, the lookup says the same, and with every holder refused the press runs nothing.
#[test]
fn a_refused_command_leaves_its_chord_to_the_next_binding() {
    let km = Keymap::new(
        vec![in_scope("view.zoomIn", "Canvas", &["Cmd+="]), app("format.subscript", &["Cmd+="])],
        Scopes::new().with_panel("Canvas"),
        Platform::Linux,
    );
    let input = KeyInput::new(Mods { cmd: true, ctrl: false, alt: false, shift: false }).with_physical(Key::Equals);
    let active = Active::panel("Canvas");
    let press = Press { input: &input, repeat: false, now: 0.0, active: &active, outer: &[] };
    let hit = |accept: &dyn Fn(&CommandRef) -> bool| Matcher::new().press_where(&Layout::new(), &km, &press, accept).map(|hit| hit.command);
    assert_eq!(hit(&|_| true), Some(cmd("view.zoomIn")), "the canvas's binding ranks first");
    assert_eq!(hit(&|c| c.id != "view.zoomIn"), Some(cmd("format.subscript")), "refused, it leaves the chord to the app's binding");
    assert_eq!(hit(&|_| false), None, "with every holder refused the press runs nothing");
    let refused = |c: &CommandRef| c.id != "view.zoomIn";
    assert_eq!(km.lookup_where(&chord("Cmd+="), false, &active, &[], &refused), Lookup::Run(cmd("format.subscript")));
    let all = Matcher::new().press(&Layout::new(), &km, &press).map(|hit| hit.command);
    assert_eq!(all, Some(cmd("view.zoomIn")), "a plain press accepts every command");
}

/// A press whose twin chords (`Cmd++` beside `Cmd+=` for Cmd+Shift+=) are bound in different scopes runs the binding
/// nearest the focus: the focused panel's own `Cmd+=`, not the app's `Cmd++`; with the panel unfocused, the app's.
#[test]
fn twin_chords_run_the_binding_nearest_the_focus() {
    let km = Keymap::new(
        vec![in_scope("view.zoomIn", "Canvas", &["Cmd+="]), app("app.zoomIn", &["Cmd++"])],
        Scopes::new().with_panel("Canvas"),
        Platform::Linux,
    );
    let c = chord("Cmd+Shift++");
    let input = KeyInput::new(c.mods).with_typed(c.key).with_physical(Key::Equals);
    let ran = |active: &Active| {
        let press = Press { input: &input, repeat: false, now: 0.0, active, outer: &[] };
        Matcher::new().press(&Layout::new(), &km, &press).map(|hit| hit.command)
    };
    assert_eq!(ran(&Active::panel("Canvas")), Some(cmd("view.zoomIn")), "the focused panel's twin wins");
    assert_eq!(ran(&Active::NONE), Some(cmd("app.zoomIn")), "elsewhere the app's chord runs");
}

/// A `+` typed with Shift alone (Shift+`=` on the US keyboard) runs the app's Shift+`=` before a focused panel's plain
/// `=`: the plain `=` drops the Shift the person held, so it is a last resort. With no Shift+`=` or `+` bound anywhere,
/// the plain `=` still runs, so an app that binds only `=` zooms in with Shift+`=` too.
#[test]
fn a_shift_typed_plus_runs_shift_equals_before_a_nearer_plain_equals() {
    let shift_plus = KeyInput::new(Mods::SHIFT).with_typed(Key::Plus).with_physical(Key::Equals);
    let plain_equals = KeyInput::new(Mods::NONE).with_typed(Key::Equals).with_physical(Key::Equals);
    let ran = |defs: Vec<CommandDef>, input: &KeyInput, active: &Active| {
        let km = Keymap::new(defs, Scopes::new().with_panel("TimeArea"), Platform::Linux);
        let press = Press { input, repeat: false, now: 0.0, active, outer: &[] };
        Matcher::new().press(&Layout::new(), &km, &press).map(|hit| hit.command)
    };
    let both = || vec![in_scope("view.zoomIn", "TimeArea", &["="]), app("tracks.expandAll", &["Shift+="])];
    let in_area = Active::panel("TimeArea");
    assert_eq!(ran(both(), &shift_plus, &in_area), Some(cmd("tracks.expandAll")), "the app's Shift+= wins over the panel's =");
    assert_eq!(ran(both(), &plain_equals, &in_area), Some(cmd("view.zoomIn")), "a plain = still runs the panel's =");
    let only_equals = || vec![app("view.zoomIn", &["="])];
    assert_eq!(ran(only_equals(), &shift_plus, &Active::NONE), Some(cmd("view.zoomIn")), "only = bound: Shift+= runs it");
    let scoped_equals = vec![in_scope("view.zoomIn", "TimeArea", &["="])];
    assert_eq!(ran(scoped_equals, &shift_plus, &in_area), Some(cmd("view.zoomIn")), "only the panel's = bound: Shift+= runs it");
}

/// Of the panels around the focused one, the nearer one's binding runs, whatever the catalog order: a 3D view's F
/// inside a window whose F cycles the screen mode frames the view.
#[test]
fn the_nearest_enclosing_panel_takes_a_chord_they_share() {
    let km = Keymap::new(
        vec![in_scope("window.cycle", "Window", &["F"]), in_scope("view.frame", "View", &["F"])],
        Scopes::new().with_panel("Canvas").with_panel("View").with_panel("Window"),
        Platform::Linux,
    );
    let active = Active::panel("Canvas");
    assert_eq!(km.lookup_nested(&chord("F"), false, &active, &["View", "Window"]), run("view.frame"));
    assert_eq!(km.lookup_nested(&chord("F"), false, &active, &["Window"]), run("window.cycle"), "the outer one runs where it alone surrounds");
}

/// Rule 3's exception (lead ruling): on a layout where `=` is ⇧0 (German), Ctrl+Shift+0 types `=` with Shift held.
/// Rule 3 reads it as Ctrl+=, but when the keymap binds Ctrl+Shift+= that binding runs (Word's Superscript, not
/// Subscript), as the old app did; with Ctrl+Shift+= unbound the press is Ctrl+= as before. The layout's own reading,
/// which recording and claims use, keeps rule 3.
#[test]
fn a_held_shift_runs_the_shift_kept_binding_before_rule_3_drops_it() {
    let shift_zero = KeyInput::new(Mods { cmd: true, ctrl: false, alt: false, shift: true }).with_typed(Key::Equals).with_physical(Key::Num0);
    let ran = |defs: Vec<CommandDef>| {
        let km = Keymap::new(defs, Scopes::new(), Platform::Linux);
        let press = Press { input: &shift_zero, repeat: false, now: 0.0, active: &Active::NONE, outer: &[] };
        Matcher::new().press(&Layout::new(), &km, &press).map(|hit| hit.command)
    };
    let both = vec![app("format.subscript", &["Cmd+="]), app("format.superscript", &["Cmd+Shift+="])];
    assert_eq!(ran(both), Some(cmd("format.superscript")), "the Shift-kept binding wins");
    assert_eq!(ran(vec![app("format.subscript", &["Cmd+="])]), Some(cmd("format.subscript")), "unbound, rule 3 holds");
    assert_eq!(Layout::new().resolve(&shift_zero), Some(chord("Cmd+=")), "the press is still recorded as rule 3 reads it");
}

/// Tools that share a chord: within one group a press cycles through them, so each shows the chord; across groups the
/// first in catalog order runs, so only it shows the chord. `shown_chord` decides on catalog positions (#15493) and
/// must answer as the lookup does.
#[test]
fn tools_sharing_a_chord_show_it_as_the_lookup_runs_them() {
    use craft_keymap::CommandKind;
    let tool = |id: &str, group: &str, keys: &[&str]| app(id, keys).with_kind(CommandKind::Tool { group: Some(group.into()) });
    let catalog = vec![
        tool("tool.marquee", "select", &["M"]),
        tool("tool.ellipse", "select", &["M"]),
        tool("tool.move", "move", &["V"]),
        tool("tool.artboard", "board", &["V"]),
    ];
    let km = Keymap::new(catalog, scopes(), Platform::Mac);
    assert_eq!(press(&km, "M", &Active::NONE), Lookup::Cycle(vec![cmd("tool.marquee"), cmd("tool.ellipse")]));
    assert_eq!(km.shown_chord(&cmd("tool.marquee")), Some(chord("M")), "a cycle runs its first tool");
    assert_eq!(km.shown_chord(&cmd("tool.ellipse")), Some(chord("M")), "and its other tools");
    assert_eq!(press(&km, "V", &Active::NONE), run("tool.move"));
    assert_eq!(km.shown_chord(&cmd("tool.move")), Some(chord("V")), "of two groups the first runs");
    assert_eq!(km.shown_chord(&cmd("tool.artboard")), None, "the other group's tool never runs on V");
    // A command with empty parameters is the same command.
    assert_eq!(km.shown_chord(&CommandRef::with_params("tool.move", serde_json::json!({}))), Some(chord("V")));
}

/// A hold is `Hold X` in text, serde and display.
#[test]
fn hold_triggers_read_and_write_as_hold_and_the_chord() {
    for &key in Key::ALL {
        let hold = Trigger::hold(Chord::plain(key));
        let text = format!("Hold {}", key.name());
        assert_eq!(Trigger::parse(&text), Ok(hold), "{text}");
        assert_eq!(hold.to_string(), text);
        assert_eq!(serde_json::from_str::<Trigger>(&serde_json::to_string(&hold).unwrap()).unwrap(), hold, "{text} serde");
        assert!(hold.display(Platform::Windows).starts_with("Hold "), "{text} display");
    }
    for text in ["Hold", "Hold A B", "Hold Hold A"] {
        assert!(Trigger::parse(text).is_err(), "{text}");
    }
}

/// `edit.b` holds H (and presses F5); `app.hold` and the Timeline's `timeline.hold` both hold J. Holds start off.
fn hold_keymap() -> Keymap {
    let catalog =
        vec![app("edit.a", &["Cmd+K"]), app("edit.b", &[]), app("edit.c", &[]), app("app.hold", &[]), in_scope("timeline.hold", "Timeline", &[])];
    let mut o = Overrides::new();
    o.insert("edit.b", vec!["Hold H".into(), "F5".into()]);
    o.insert("app.hold", vec!["Hold J".into()]);
    o.insert("timeline.hold", vec!["Hold J".into()]);
    Keymap::new(catalog, scopes(), Platform::Mac).with_overrides(o)
}

/// While holds are off they stay in the overrides, through edits made without seeing them, but leave every reader;
/// turning holds on brings them back with one rebuild.
#[test]
fn hold_bindings_hide_while_off_and_survive_edits() {
    let mut km = hold_keymap();
    assert!(!km.holds());
    assert_eq!(km.bindings(&cmd("edit.b")), vec![b("F5")]);
    assert_eq!(km.hold_of(&chord("H"), &Active::NONE), None);
    assert_eq!(press(&km, "H", &Active::NONE), Lookup::None);
    assert!(km.conflicts().is_empty() && km.conflicts_with(&cmd("app.hold")).is_empty());
    assert_eq!(km.holder(&chord("H")), None);
    assert_eq!(km.shown_chord(&cmd("edit.b")), Some(chord("F5")));
    assert_eq!(km.overrides().get("edit.b"), Some(&["Hold H".to_string(), "F5".to_string()][..]), "the text stays");

    // Edits made without seeing the hold keep it.
    km.assign(&cmd("edit.b"), b("F6"), Policy::Steal).expect("assign");
    km.set_bindings(&cmd("edit.b"), vec![b("F7")], Policy::Steal).expect("set");
    assert!(km.clear(&cmd("edit.b")));
    assert_eq!(km.bindings(&cmd("edit.b")), vec![]);
    assert!(km.overrides().get("edit.b").is_some_and(|texts| texts.contains(&"Hold H".to_string())));

    let built = km.shown_builds();
    km.set_holds(true);
    assert_eq!(km.shown_builds(), built + 1, "one rebuild");
    km.set_holds(true);
    assert_eq!(km.shown_builds(), built + 1, "no change, no rebuild");
    assert_eq!(km.bindings(&cmd("edit.b")), vec![b("Hold H")]);
    assert_eq!(km.hold_of(&chord("H"), &Active::NONE), Some(cmd("edit.b")));
    assert_eq!(press(&km, "H", &Active::NONE), Lookup::None, "a hold is not a single press");
    assert_eq!(km.shown_chord(&cmd("edit.b")), None, "only single presses are shown");
    assert_eq!(km.hold_of(&chord("J"), &Active::NONE), Some(cmd("app.hold")));
    assert_eq!(km.hold_of(&chord("J"), &Active::panel("Timeline")), Some(cmd("timeline.hold")));
}

/// Holds clash only with holds, and only a chord that types a character can be held.
#[test]
fn hold_bindings_clash_only_with_holds() {
    use craft_keymap::AssignError;
    let mut km = hold_keymap();
    km.set_holds(true);
    let hold = |text: &str| Binding::new(Trigger::hold(chord(text)));
    assert!(matches!(km.assign(&cmd("edit.c"), hold("H"), Policy::Refuse), Err(AssignError::Taken(_))), "two holds on one chord clash");
    km.assign(&cmd("edit.c"), b("H"), Policy::Refuse).expect("a single press on a held chord does not clash");
    km.assign(&cmd("edit.c"), hold("Shift+H"), Policy::Refuse).expect("Shift keeps a chord holdable");
    for text in ["Alt+K", "Alt+Shift+K", "Alt+1", "Alt+Shift+1", "Alt+/", "Alt+Shift+/"] {
        km.assign(&cmd("edit.c"), hold(text), Policy::Refuse).expect("an Alt chord can be held");
        assert_eq!(km.hold_of(&chord(text), &Active::NONE), Some(cmd("edit.c")));
    }
    for text in ["Space", "`", "Cmd+K", "Ctrl+K"] {
        let binding = match Chord::parse(text) {
            Ok(c) => Binding::new(Trigger::hold(c)),
            Err(_) => Binding::new(Trigger::hold(Chord::plain(Key::Backtick))),
        };
        assert!(matches!(km.assign(&cmd("edit.c"), binding, Policy::Steal), Err(AssignError::NotHoldable(_))), "{text}");
    }
    assert!(matches!(
        km.assign(&cmd("edit.c"), Binding::new(Trigger::hold(Chord::plain(Key::Space))), Policy::Steal),
        Err(AssignError::NotHoldable(_))
    ));
}

/// A default hold on a chord the user cannot assign (`Hold F1`, `Hold Cmd+Space`) stays through an edit of its command
/// and the reload of that edit, and can be given back after it was removed.
#[test]
fn a_default_hold_on_any_chord_survives_an_edit_and_a_reload() {
    use craft_keymap::AssignError;
    let keymap = || {
        let catalog = vec![app("view.peek", &["Hold F1", "Hold Cmd+Space"]), app("edit.a", &[])];
        let mut km = Keymap::new(catalog, scopes(), Platform::Windows);
        km.set_holds(true);
        km
    };
    let (peek, f1) = (cmd("view.peek"), b("Hold F1"));
    let mut km = keymap();
    km.assign(&peek, b("K"), Policy::Steal).expect("assign");
    let reloaded = keymap().with_overrides(km.overrides().clone());
    assert_eq!(reloaded.bindings(&peek), [f1.clone(), b("Hold Cmd+Space"), b("K")]);
    assert_eq!(reloaded.hold_of(&chord("F1"), &Active::NONE), Some(peek.clone()));
    assert!(reloaded.problems().is_empty(), "{:?}", reloaded.problems());

    // Cmd and Ctrl are one modifier on Windows, so either spelling is the default.
    let mut o = Overrides::new();
    o.insert("view.peek", vec!["Hold Ctrl+Space".into()]);
    let respelled = keymap().with_overrides(o);
    assert_eq!(respelled.hold_of(&chord("Cmd+Space"), &Active::NONE), Some(peek.clone()));
    assert_eq!(respelled.bindings(&peek).len(), 1, "the stored entry is read, not the defaults");

    assert!(km.remove(&peek, &f1));
    assert_eq!(km.hold_of(&chord("F1"), &Active::NONE), None);
    km.assign(&peek, f1.clone(), Policy::Steal).expect("the command's own default can be given back");
    assert_eq!(km.hold_of(&chord("F1"), &Active::NONE), Some(peek));
    assert_eq!(km.assign(&cmd("edit.a"), f1.clone(), Policy::Keep), Err(AssignError::NotHoldable(f1.trigger)), "no default of this command");
}

/// A default hold on a chord outside the hold rules can be restored and reloaded only in the default's scope,
/// even when that scope differs from the command's home scope.
#[test]
fn a_default_hold_stays_in_its_scope() {
    use craft_keymap::AssignError;
    let keymap = || {
        let catalog = vec![in_scope("timeline.peek", "Timeline", &["Hold F1"]), in_scope("timeline.preview", "Timeline", &["Composition: Hold F1"])];
        let mut km = Keymap::new(catalog, scopes(), Platform::Mac);
        km.set_holds(true);
        km
    };
    let peek = cmd("timeline.peek");
    let elsewhere = Binding::in_scope(b("Hold F1").trigger, scope("Composition"));
    let mut km = keymap();
    assert_eq!(km.assign(&peek, elsewhere.clone(), Policy::Keep), Err(AssignError::NotHoldable(elsewhere.trigger)));
    let missing = Binding::in_scope(elsewhere.trigger, scope("Missing"));
    assert_eq!(km.assign(&peek, missing, Policy::Keep), Err(AssignError::UnknownScope(scope("Missing"))));

    let preview = cmd("timeline.preview");
    assert!(km.remove(&preview, &elsewhere));
    assert!(km.bindings(&preview).is_empty());
    km.assign(&preview, elsewhere.clone(), Policy::Keep).expect("restore the scoped default");
    assert_eq!(km.bindings(&preview), std::slice::from_ref(&elsewhere));
    km.assign(&preview, b("K"), Policy::Keep).expect("assign an extra binding");
    let reloaded = keymap().with_overrides(km.overrides().clone());
    assert!(reloaded.bindings(&preview).contains(&elsewhere));
    assert!(reloaded.bindings(&preview).contains(&b("K")));

    let mut o = Overrides::new();
    o.insert("timeline.peek", vec!["Composition: Hold F1".into(), "Missing: Hold F1".into(), "Hold F1".into(), "K".into()]);
    let km = keymap().with_overrides(o);
    assert_eq!(km.bindings(&peek), [b("Hold F1"), b("K")]);
    let expected = [
        Problem::NotHoldable { key: "timeline.peek".into(), text: "Composition: Hold F1".into() },
        Problem::UnknownScope { key: "timeline.peek".into(), text: "Missing: Hold F1".into() },
    ];
    assert_eq!(km.problems(), expected);
}

/// A default press does not make its chord holdable. An invalid hold is refused on assignment and stays in the
/// overrides as a reported problem without binding.
#[test]
fn a_stored_hold_that_cannot_be_held_is_reported() {
    use craft_keymap::AssignError;
    let mut o = Overrides::new();
    o.insert("edit.a", vec!["Hold F1".into(), "Hold H".into()]);
    let mut km = Keymap::new(vec![app("edit.a", &["F1"])], scopes(), Platform::Mac).with_overrides(o);
    km.set_holds(true);
    assert_eq!(km.bindings(&cmd("edit.a")), [b("Hold H")]);
    assert_eq!(km.problems(), [Problem::NotHoldable { key: "edit.a".into(), text: "Hold F1".into() }]);
    let hold = b("Hold F1");
    assert_eq!(km.assign(&cmd("edit.a"), hold.clone(), Policy::Keep), Err(AssignError::NotHoldable(hold.trigger)));
    km.assign(&cmd("edit.a"), b("K"), Policy::Steal).expect("assign");
    assert!(km.overrides().get("edit.a").is_some_and(|texts| texts.contains(&"Hold F1".to_string())), "the text stays");
}

#[test]
fn a_reserved_chord_takes_precedence_over_a_default_hold() {
    use craft_keymap::AssignError;
    let mut km = Keymap::new(vec![app("view.peek", &["Hold F1"])], scopes(), Platform::Mac).with_reserved(vec![chord("F1")]);
    km.set_holds(true);
    let peek = cmd("view.peek");
    let hold = b("Hold F1");
    assert!(km.bindings(&peek).is_empty());
    assert_eq!(km.assign(&peek, hold.clone(), Policy::Keep), Err(AssignError::Reserved(hold.trigger)));

    let mut o = Overrides::new();
    o.insert("view.peek", vec!["Hold F1".into()]);
    km.set_overrides(o);
    assert_eq!(km.problems(), [Problem::Reserved { key: "view.peek".into(), text: "Hold F1".into() }]);
}

/// Two command references are equal when their binding keys are: no parameters and an empty object are the same
/// command, other parameters tell commands apart. Guards against equality and the key disagreeing.
#[test]
fn command_refs_are_equal_when_their_keys_are() {
    let bare = CommandRef::new("tool.move");
    let empty = CommandRef::with_params("tool.move", json!({}));
    let given = CommandRef::with_params("tool.move", json!({"copy": true}));
    assert_eq!(bare.key(), empty.key());
    assert_eq!(bare, empty, "no parameters and an empty object are one command");
    assert_ne!(bare.key(), given.key());
    assert_ne!(bare, given, "parameters tell commands apart");
}

/// A press runs a binding only when it holds that binding's modifiers exactly: an extra Shift, Alt or Control is
/// another chord and never falls through to the shorter binding (Ctrl+Opt+Cmd+N ran New Project, bound to Cmd+Opt+N;
/// Shift+Delete must be Ripple Delete, not Delete, #680). Off macOS Ctrl and Cmd are one key, so either spelling of a
/// binding and either flag of a press meet (#245); on a Mac Control is a key of its own.
#[test]
fn an_extra_modifier_is_another_chord() {
    let catalog = || {
        vec![
            app("file.new.project", &["Cmd+Alt+N"]),
            app("file.new", &["Cmd+N"]),
            app("edit.undo", &["Ctrl+Z"]),
            app("edit.redo", &["Cmd+Shift+Z"]),
            app("timeline.delete", &["Delete"]),
            app("timeline.rippleDelete", &["Shift+Delete"]),
            app("shuttle.right", &["L"]),
            app("shuttle.slowRight", &["Shift+L"]),
            app("clip.markIn", &["I"]),
        ]
    };
    let hit = |platform: Platform, mods: Mods, key: Key| {
        let km = Keymap::new(catalog(), Scopes::new(), platform);
        let input = KeyInput::new(mods).with_physical(key);
        let press = Press { input: &input, repeat: false, now: 0.0, active: &Active::NONE, outer: &[] };
        Matcher::new().press(&Layout::new(), &km, &press).map(|hit| hit.command)
    };
    let held = |cmd: bool, ctrl: bool, alt: bool, shift: bool| Mods { cmd, ctrl, alt, shift };
    let cmd_alt = held(true, false, true, false);
    for platform in [Platform::Mac, Platform::Linux, Platform::Windows] {
        let at = format!("{platform:?}");
        assert_eq!(hit(platform, cmd_alt, Key::N), Some(cmd("file.new.project")), "{at}: Cmd+Alt+N runs its binding");
        assert_eq!(hit(platform, held(true, false, false, true), Key::N), None, "{at}: Cmd+Shift+N is not Cmd+N");
        assert_eq!(hit(platform, held(true, false, true, true), Key::N), None, "{at}: an extra Shift is not Cmd+Alt+N");
        assert_eq!(hit(platform, Mods::SHIFT, Key::Delete), Some(cmd("timeline.rippleDelete")), "{at}: Shift+Delete is not Delete");
        assert_eq!(hit(platform, Mods::NONE, Key::Delete), Some(cmd("timeline.delete")), "{at}: a plain Delete is Delete");
        assert_eq!(hit(platform, Mods::ALT, Key::I), None, "{at}: Alt+I is not I");
        assert_eq!(hit(platform, Mods::SHIFT, Key::L), Some(cmd("shuttle.slowRight")), "{at}: Shift+L is its own chord");
        assert_eq!(hit(platform, Mods::NONE, Key::L), Some(cmd("shuttle.right")), "{at}: a chord's Shift is required");
        assert_eq!(hit(platform, Mods::NONE, Key::Z), None, "{at}: a bare key never stands in for a chord");
    }

    let ctrl_cmd_alt = held(true, true, true, false);
    assert_eq!(hit(Platform::Mac, ctrl_cmd_alt, Key::N), None, "on a Mac an extra Control is not Cmd+Alt+N");
    assert_eq!(hit(Platform::Mac, held(true, true, false, false), Key::N), None, "on a Mac Control+Cmd+N is not Cmd+N");
    assert_eq!(hit(Platform::Mac, Mods::CMD, Key::Z), None, "on a Mac Cmd is not Control");
    assert_eq!(hit(Platform::Mac, held(false, true, false, false), Key::Z), Some(cmd("edit.undo")), "on a Mac Control+Z is Ctrl+Z");
    assert_ne!(chord("Ctrl+Z").effective(Platform::Mac), chord("Cmd+Z").effective(Platform::Mac), "two keys on a Mac");
    for platform in [Platform::Linux, Platform::Windows] {
        let at = format!("{platform:?}");
        for press in [Mods::CMD, held(false, true, false, false), held(true, true, false, false)] {
            assert_eq!(hit(platform, press, Key::Z), Some(cmd("edit.undo")), "{at}: {press:?} meets a Ctrl+Z binding");
        }
        assert_eq!(hit(platform, held(false, true, false, true), Key::Z), Some(cmd("edit.redo")), "{at}: Ctrl+Shift+Z meets Cmd+Shift+Z");
        assert_eq!(chord("Ctrl+Z").effective(platform), chord("Cmd+Z").effective(platform), "{at}: one key off a Mac");
    }
}
