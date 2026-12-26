//! A row describes itself to the keymap: one description for the keymap, the menus and the palette.

#![cfg(feature = "keymap")]

use std::sync::Arc;

use craft_command::{CommandSpec, DynCommand, Enablement, Owner, Registry, ShortcutError, Visibility};
use craft_keymap::{Binding, Scope};
use serde_json::Value;

fn enabled_ok(_s: &()) -> Result<(), String> {
    Ok(())
}

fn run_ok(_s: &mut (), _p: &Value) -> Result<Value, String> {
    Ok(Value::Null)
}

const MENU: &[&str] = &["Edit", "Clipboard"];

static ROWS: [CommandSpec<(), String>; 2] = [
    CommandSpec {
        id: "edit.copy",
        label: "Copy",
        menu: MENU,
        shortcut: Some("Ctrl+C"),
        alt_shortcuts: &["Ctrl+Insert"],
        params: "{}",
        enabled: enabled_ok,
        run: run_ok,
        journal: false,
    },
    CommandSpec {
        id: "edit.bad",
        label: "Bad",
        menu: &[],
        shortcut: Some("Ctrl+"),
        alt_shortcuts: &[],
        params: "{}",
        enabled: enabled_ok,
        run: run_ok,
        journal: false,
    },
];

fn scope() -> Scope {
    Scope::new("global").expect("a scope name")
}

#[test]
fn a_row_becomes_a_command_def_with_its_menu_path_and_bindings() {
    let def = ROWS[0].def(scope()).unwrap();
    assert_eq!(def.label, "Copy");
    assert_eq!(def.command.to_string(), "edit.copy");
    assert_eq!(def.paths, vec![vec!["Edit".to_string(), "Clipboard".to_string(), "Copy".to_string()]]);
    // The shown shortcut comes first, then the alternates, each a parsed binding.
    assert_eq!(def.defaults, vec![Binding::parse("Ctrl+C").unwrap(), Binding::parse("Ctrl+Insert").unwrap()]);
}

#[test]
fn a_shortcut_that_is_not_a_binding_is_reported_with_its_command() {
    let err: ShortcutError = ROWS[1].def(scope()).unwrap_err();
    assert_eq!(err.id, "edit.bad");
    assert_eq!(err.text, "Ctrl+");
    assert!(err.to_string().contains("edit.bad"), "{err}");
}

#[test]
fn a_dynamic_command_describes_itself_through_its_view() {
    let reg = Registry::<(), String>::new(&ROWS);
    reg.register(DynCommand {
        id: Arc::from("plugin.plug.run"),
        label: Arc::from("Run"),
        params: Arc::from("{}"),
        shortcut: Some(Arc::from("Ctrl+Shift+R")),
        menu: Arc::from([Arc::<str>::from("Plug-ins")]),
        owner: Owner { plugin_id: Arc::from("plug"), generation: 1 },
        enablement: Enablement::Always,
        visibility: Visibility { menu: true, palette: true, shortcut: true },
        journal: false,
        run: Arc::new(|_session, _params| Ok(Value::Null)),
    })
    .unwrap();
    let mut seen = None;
    reg.for_each(|view| {
        if view.id == "plugin.plug.run" {
            seen = Some(view.def(scope()).unwrap());
        }
    });
    let def = seen.expect("the dynamic command is listed");
    assert_eq!(def.paths, vec![vec!["Plug-ins".to_string(), "Run".to_string()]]);
    assert_eq!(def.defaults, vec![Binding::parse("Ctrl+Shift+R").unwrap()]);
}
