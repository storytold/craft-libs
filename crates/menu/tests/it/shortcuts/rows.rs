//! The table's model through the dialog: which rows are listed and which count as conflicts.

use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_keymap::{Binding, CommandDef, CommandRef, Keymap, KeymapCommands, Platform, Policy, Profiles, Scope, Scopes};
use craft_menu::shortcuts::{Area, HoldSetting, Outcome};
use craft_ui::contract::Role;
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::fixture::{self, Rig};

#[trial]
fn hidden_entries_are_not_listed_but_still_conflict() {
    let mut options = fixture::options();
    options.visible = Some(|b| b.command.id != "file.export");
    let mut rig = Rig::new(fixture::keymap(Platform::Mac), options, None);
    assert!(!rig.has("Export…: ⌘E"), "a hidden command is not listed");
    rig.shared.borrow_mut().km.assign(&CommandRef::from("file.save"), Binding::parse("Cmd+E").expect("a chord"), Policy::Keep).expect("assigns");
    rig.pass();
    rig.choose("Filter:", "Conflicts");
    assert!(rig.has("Save: ⌘S") && rig.has("Save: ⌘E"), "the hidden command still clashes with Save");
}

/// Every row that can take another shortcut shows its add button after its chips, in a narrow dialog too: the chips
/// give way to it.
#[trial]
fn every_row_that_can_take_a_shortcut_has_its_add_button() {
    let mut rig = Rig::new(fixture::keymap(Platform::Mac), fixture::options(), None);
    rig.fixture.room(egui::vec2(640.0, 600.0));
    rig.fixture.settle();
    for label in ["Save", "Save As…", "Export…", "Bring to Front", "Loop"] {
        let add = format!("Add a shortcut to {label}");
        assert!(rig.has(&add), "{label:?} has no add button; buttons {:?}", rig.names_with(craft_ui::contract::Role::BUTTON, "Add a shortcut"));
    }
}

/// Filter and Search share a line where they fit. In a narrow window they break onto lines of their own, nothing the
/// dialog shows runs past its edge, and OK ends the footer's last line.
#[trial]
fn the_filter_shares_the_search_line_and_a_narrow_dialog_cuts_nothing() {
    let mut options = fixture::options();
    options.area_tabs = true;
    let holds = HoldSetting::new(false, 0.25, 0.1..=1.0);
    let mut rig = Rig::with_holds(fixture::keymap(Platform::Mac), options, holds);
    let (filter, search) = (rig.find("Filter:").rect, rig.find("Search:").rect);
    assert!((filter.center().y - search.center().y).abs() < 1.0 && filter.right() <= search.left(), "one line: {filter:?}, {search:?}");

    rig.fixture.window(egui::vec2(420.0, 900.0));
    rig.fixture.settle();
    let (filter, search) = (rig.find("Filter:").rect, rig.find("Search:").rect);
    assert!(filter.bottom() <= search.top(), "a line each: {filter:?}, {search:?}");
    let ok = rig.find("OK").rect;
    let past: Vec<_> = rig.fixture.texts().iter().filter(|run| run.rect.right() > ok.right() + 0.5).map(|run| (&run.text, run.rect)).collect();
    assert!(past.is_empty(), "past the content's end edge at {}: {past:?}", ok.right());
    // Every button but OK: how many share the first line follows the theme's button width, so any of them can end it.
    let others = ["Undo", "Redo", "Reset All…", "Summarize…", "Cancel"].map(|label| rig.find(label).rect);
    let end = others.iter().map(|rect| rect.right()).fold(f32::NEG_INFINITY, f32::max);
    assert!((ok.right() - end).abs() < 1.0, "OK stands at the end edge: {ok:?}, {others:?}");
    assert!(others.iter().all(|rect| rect.bottom() < ok.bottom() + 0.5), "OK is on the last line: {ok:?}, {others:?}");
}

#[trial]
fn a_narrow_dialog_with_a_show_select_keeps_its_header_controls_inside() {
    let mut options = fixture::options();
    options.area_tabs = false;
    let holds = HoldSetting::new(true, 0.25, 0.1..=1.0);
    let mut rig = Rig::with_holds(fixture::keymap(Platform::Mac), options, holds);
    rig.fixture.window(egui::vec2(420.0, 900.0));
    rig.fixture.settle();
    let inside = |rig: &Rig, label, rect: egui::Rect| {
        let left = rig.named("Commands", Role::TABLE).rect.left();
        let right = rig.find("OK").rect.right();
        assert!(rect.is_positive() && rect.left() >= left - 0.5 && rect.right() <= right + 0.5, "{label} at {rect:?} fits inside {left}..{right}");
    };
    for (label, role) in [("Show:", Role::COMBO_BOX), ("Filter:", Role::COMBO_BOX), ("Search:", Role::TEXT_INPUT)] {
        inside(&rig, label, rig.control(label, role).rect);
    }

    rig.fixture.window(egui::vec2(300.0, 900.0));
    rig.fixture.settle();
    let switch = rig.control("Hold Shortcuts", Role::SWITCH).rect;
    let delay = rig.control("Hold delay (seconds):", Role::SPIN_BUTTON).rect;
    inside(&rig, "Hold Shortcuts", switch);
    inside(&rig, "Hold delay (seconds):", delay);
    let (table, search) = (rig.named("Commands", Role::TABLE).rect, rig.control("Search:", Role::TEXT_INPUT).rect);
    assert!(table.right() < 300.0 && search.right() < 300.0, "the window's edge cuts nothing: {table:?}, {search:?}");
    assert!(switch.bottom() <= delay.top(), "the delay field wraps below the switch: {switch:?}, {delay:?}");
}

/// The form of a new set breaks onto more lines in a narrow window, and its buttons stay inside the dialog.
#[trial]
fn a_narrow_dialog_keeps_the_new_set_form_inside() {
    let mut rig = Rig::mac_with_sets(Profiles::default());
    rig.fixture.window(egui::vec2(420.0, 900.0));
    rig.fixture.settle();
    rig.action("New Set…");
    rig.fixture.settle();
    let right = rig.find("OK").rect.right();
    let (name, create) = (rig.control("Name:", Role::TEXT_INPUT).rect, rig.find("Create").rect);
    assert!(create.right() <= right + 0.5 && name.right() <= right + 0.5, "inside the dialog, which ends at {right}: {name:?}, {create:?}");
    assert!(name.bottom() <= create.top(), "the buttons stand below the name: {name:?}, {create:?}");
}

/// A query typed in capitals finds the row: the search folds the dotted capital İ to `i`, where a lowercase fold
/// gives `i` plus a combining dot and finds nothing. The English alias finds it too.
#[trial]
fn the_search_folds_dotted_capitals() {
    let (i18n, _) = craft_i18n::I18n::from_owned([("az".to_owned(), String::new(), String::new())], &["az"]);
    let lang = i18n.from_code("az").expect("az is offered");
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).lang(lang).build());
    let path: Vec<String> = ["Image", "Image Size…"].iter().map(|s| (*s).to_owned()).collect();
    let size = CommandDef::new("image.size", "Şəkil ölçüsü…", Scope::app()).with_path(path).with_alias("Image Size");
    let other = CommandDef::new("file.save", "Saxla", Scope::app());
    let listed = |query: &str| {
        let keymap = Keymap::new(vec![size.clone(), other.clone()], Scopes::new(), Platform::Mac);
        let mut rig = Rig::new(keymap, fixture::options(), None);
        rig.fixture.host(host.clone());
        rig.pass();
        let field = rig.find("Search:");
        rig.fixture.click(&field);
        rig.fixture.type_text(query);
        rig.fixture.idle(2);
        (!rig.names_with(Role::ROW, "Şəkil ölçüsü").is_empty(), !rig.names_with(Role::ROW, "Saxla").is_empty())
    };
    assert_eq!(listed("ŞƏKİL ÖLÇÜSÜ"), (true, false), "capitals with the dotted İ");
    assert_eq!(listed("IMAGE SIZE"), (true, false), "the English alias");
}

/// Types `query` into Search and returns the rows whose names contain `part`.
fn rows_for(rig: &mut Rig, query: &str, part: &str) -> Vec<String> {
    let field = rig.find("Search:");
    rig.fixture.click(&field);
    rig.fixture.key(egui::Key::A, egui::Modifiers::COMMAND);
    rig.fixture.type_text(query);
    rig.fixture.idle(2);
    let field = rig.find("Search:");
    assert_eq!(rig.fixture.tree().value_of(field.node), Some(query), "Search holds only the new query");
    rig.names_with(Role::ROW, part)
}

/// The Match Case box, if the dialog shows one.
fn match_case_box(rig: &Rig) -> Option<craft_ui::testing::Target> {
    let tree = rig.fixture.tree();
    rig.fixture.by_role(Role::CHECK_BOX).into_iter().find(|node| tree.name_of(node.node) == Some("Match Case"))
}

/// Without `Options::match_case` there is no Match Case box, and the search ignores case.
#[trial]
fn match_case_is_not_offered_by_default() {
    let mut rig = Rig::mac();
    assert!(match_case_box(&rig).is_none(), "Match Case is opt-in");
    assert_eq!(rows_for(&mut rig, "save", "Save").len(), 2, "Save and Save As… match in any case");
}

/// Offered, Match Case starts off and the search ignores case; ticked, a name must contain the query with its exact case.
#[trial]
fn ticking_match_case_needs_the_exact_case() {
    let mut rig = Rig::tuned(Platform::Mac, |o| o.match_case = true);
    let check = match_case_box(&rig).expect("the dialog offers Match Case");
    assert_eq!(rig.fixture.tree().toggled_of(check.node), Some(craft_behavior::Mixed::Same(false)), "Match Case starts off");
    assert_eq!(rows_for(&mut rig, "save", "Save").len(), 2, "off, the search ignores case");
    let check = match_case_box(&rig).expect("the dialog offers Match Case");
    rig.fixture.click(&check);
    rig.fixture.settle();
    let check = match_case_box(&rig).expect("the dialog offers Match Case");
    assert_eq!(rig.fixture.tree().toggled_of(check.node), Some(craft_behavior::Mixed::Same(true)), "the click ticks it");
    let rows = rows_for(&mut rig, "save", "Save");
    assert!(rows.is_empty(), "\"save\" is written with a capital S in both names: {rows:?}");
    assert_eq!(rows_for(&mut rig, "Save", "Save").len(), 2, "\"Save\" finds Save and Save As…");
}

/// Ticked, only the command's name counts: its id, menu path and shortcut no longer find it.
#[trial]
fn match_case_matches_command_names_only() {
    let mut rig = Rig::tuned(Platform::Mac, |o| o.match_case = true);
    for query in ["file.export", "File", "Cmd+E"] {
        assert_eq!(rows_for(&mut rig, query, "Export").len(), 1, "off, {query:?} finds Export…");
    }
    let check = match_case_box(&rig).expect("the dialog offers Match Case");
    rig.fixture.click(&check);
    rig.fixture.settle();
    for query in ["file.export", "File", "Cmd+E"] {
        assert!(rows_for(&mut rig, query, "Export").is_empty(), "{query:?} is not in Export…'s name");
    }
    assert_eq!(rows_for(&mut rig, "Export", "Export").len(), 1);
}

/// Ticked, a query the search folds away entirely (a zero-width space) still needs a name that holds it, so it lists
/// nothing rather than every command.
#[trial]
fn with_match_case_a_query_that_folds_away_lists_nothing() {
    let mut rig = Rig::tuned(Platform::Mac, |o| o.match_case = true);
    assert_eq!(rows_for(&mut rig, "\u{200B}", "Save").len(), 2, "off, a folded-away query lists every command");
    let check = match_case_box(&rig).expect("the dialog offers Match Case");
    rig.fixture.click(&check);
    rig.fixture.settle();
    let rows = rows_for(&mut rig, "\u{200B}", "Save");
    assert!(rows.is_empty(), "no name holds a zero-width space: {rows:?}");
}

/// The name of the control that holds the keyboard focus.
fn focused(rig: &Rig) -> Option<String> {
    let tree = rig.fixture.tree();
    tree.name_of(craft_ui::testing::access::focused_key(tree)).map(str::to_owned)
}

/// Presses Tab until the control named `name` holds the focus.
fn tab_to(rig: &mut Rig, name: &str) {
    for _ in 0..40 {
        if focused(rig).as_deref() == Some(name) {
            return;
        }
        rig.press(Modifiers::NONE, Key::Tab);
    }
    panic!("Tab never reached {name:?}; the focus is on {:?}", focused(rig));
}

/// By keyboard alone, with Match Case ticked: a chord recorded by Search by key finds the command bound to it, and a
/// shortcut typed into Search still does not.
#[trial]
fn with_match_case_ticked_search_by_key_still_finds_the_binding() {
    let mut rig = Rig::tuned(Platform::Mac, |o| o.match_case = true);
    tab_to(&mut rig, "Match Case");
    rig.press(Modifiers::NONE, Key::Space);
    let check = match_case_box(&rig).expect("the dialog offers Match Case");
    assert_eq!(rig.fixture.tree().toggled_of(check.node), Some(craft_behavior::Mixed::Same(true)), "Space ticks Match Case");

    tab_to(&mut rig, "Search by key");
    rig.press(Modifiers::NONE, Key::Space);
    rig.press(Modifiers::COMMAND, Key::E);
    let rows = rig.names_with(Role::ROW, "Export");
    assert_eq!(rows.len(), 1, "the recorded chord finds Export…: {rows:?}");
    let check = match_case_box(&rig).expect("the dialog offers Match Case");
    assert_eq!(rig.fixture.tree().toggled_of(check.node), Some(craft_behavior::Mixed::Same(true)), "Match Case stays ticked");

    // Typing the recorded text over itself makes it a typed query.
    tab_to(&mut rig, "Search:");
    let recorded = rig.fixture.tree().value_of(rig.find("Search:").node).expect("Search holds the chord").to_owned();
    rig.press(Modifiers::COMMAND, Key::A);
    rig.fixture.type_text(&recorded);
    rig.fixture.idle(2);
    assert_eq!(rig.fixture.tree().value_of(rig.find("Search:").node), Some(recorded.as_str()), "the text is unchanged");
    let rows = rig.names_with(Role::ROW, "Export");
    assert!(rows.is_empty(), "the same text typed is not in Export…'s name: {rows:?}");

    rig.press(Modifiers::COMMAND, Key::A);
    rig.fixture.type_text("Cmd+E");
    rig.fixture.idle(2);
    let rows = rig.names_with(Role::ROW, "Export");
    assert!(rows.is_empty(), "a typed shortcut is not in Export…'s name: {rows:?}");
}

/// The plain text and the HTML that Summarize… writes.
fn summarize(rig: &mut Rig) -> (String, String) {
    let before = rig.outcomes().len();
    rig.click("Summarize…");
    rig.outcomes()
        .into_iter()
        .skip(before)
        .find_map(|o| match o {
            Outcome::Summary { text, html, .. } => Some((text, html)),
            _ => None,
        })
        .expect("a summary")
}

/// With holds on, Summarize… writes a hold binding in its command's line as its trigger text; with holds off the
/// summary leaves it out.
#[trial]
fn the_summary_lists_hold_bindings() {
    let mut km = fixture::keymap(Platform::Mac);
    km.set_holds(true);
    km.assign(&CommandRef::from("file.save"), Binding::parse("Hold K").expect("a hold"), Policy::Keep).expect("assigns");
    let mut rig = Rig::with_holds(km, fixture::options(), HoldSetting::new(true, 0.5, 0.2..=2.0));
    let (text, html) = summarize(&mut rig);
    assert!(text.lines().any(|line| line.contains("Save") && line.contains("Hold K")), "Save's line has its hold: {text}");
    assert!(html.contains("Hold K"), "the HTML has the hold: {html}");

    rig.click("Hold Shortcuts");
    let (text, html) = summarize(&mut rig);
    assert!(!text.contains("Hold K") && !html.contains("Hold K"), "with holds off the summary has no hold: {text}");
}

/// The summary written without a `Ui` (a command's file export) is the one Summarize… writes under the same host.
#[trial]
fn the_summary_without_a_ui_is_the_one_summarize_writes() {
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build());
    let km = fixture::keymap(Platform::Mac);
    let mut rig = Rig::new(km.clone(), fixture::options(), None);
    rig.fixture.host(host.clone());
    rig.pass();
    let (text, _) = summarize(&mut rig);
    let (title, _) = text.split_once('\n').expect("a title line");
    assert_eq!(craft_menu::shortcuts::summary::text_for(&km, &host, title), text);
}

/// Commands under menus the user named like the app's own: a folder "File" in File › Scripts beside an app submenu
/// with that name, a script "Object" beside an app command with that name, and a top menu "Object" with a submenu
/// "File". Blur is also under an "Object" in Window.
fn keymap_with_own_names() -> Keymap {
    let path = |parts: &[&str]| parts.iter().map(|part| (*part).to_owned()).collect::<Vec<_>>();
    let command = |id: &str, label: &str| CommandDef::new(id, label, Scope::app());
    let key = |text: &str| Binding::parse(text).expect("a chord");
    let catalog = vec![
        command("script.run", "Run").with_named_path(path(&["File", "Scripts", "File", "Run"]), [2]).with_default(key("Cmd+R")),
        command("script.manage", "Manage").with_path(path(&["File", "Scripts", "File", "Manage"])).with_default(key("Cmd+M")),
        command("script.object", "Object").with_named_path(path(&["File", "Scripts", "Object"]), [2]),
        command("file.object", "Object").with_path(path(&["File", "Place", "Object"])),
        command("plugin.blur", "Blur")
            .with_named_path(path(&["Object", "Blur"]), [0])
            .with_named_path(path(&["Window", "Object"]), [1])
            .with_default(key("Cmd+B")),
        command("plugin.play", "Play").with_named_path(path(&["Object", "File", "Play"]), [0, 1]),
    ];
    Keymap::new(catalog, Scopes::new(), Platform::Mac)
}

/// A French host with rows for File and Object.
fn french() -> Arc<Host> {
    let rows = "\tFile\tFichier\n\tObject\tObjet\n".to_owned();
    let (i18n, problems) = craft_i18n::I18n::from_owned([("fr".to_owned(), String::new(), rows)], &["fr"]);
    assert!(problems.is_empty(), "{problems:?}");
    let lang = i18n.from_code("fr").expect("fr is offered");
    let i18n = Arc::new(i18n);
    let commands = Arc::new(KeymapCommands::new(i18n.clone(), lang));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(i18n).lang(lang).commands(commands).build())
}

/// A menu name of the user's own shows as written in the table, the Show entries, the detail pane and the summary,
/// where the app's menu of the same name is translated; a search for the translation does not find it.
#[trial]
fn a_menu_name_of_the_users_own_is_not_translated() {
    let mut options = fixture::options();
    options.area_tabs = true;
    let mut rig = Rig::new(keymap_with_own_names(), options, None);
    rig.fixture.host(french());
    rig.pass();
    let painted = |rig: &Rig, part: &str| rig.fixture.texts().iter().any(|run| run.text.contains(part));
    assert!(painted(&rig, "Scripts › File › Run"), "the folder's name: {:?}", rig.names_with(Role::ROW, ""));
    assert!(painted(&rig, "Scripts › Fichier › Manage"), "the app's submenu follows the language");
    assert!(painted(&rig, "Scripts › Object") && painted(&rig, "Place › Objet"), "a script's name and the app command's label");
    let headings = rig.names_with(Role::HEADING, "");
    assert!(headings.iter().any(|name| name == "Object") && headings.iter().any(|name| name == "Fichier"), "{headings:?}");
    let tabs = rig.names_with(Role::TAB, "Menu");
    assert_eq!(tabs, ["Fichier Menu", "Object Menu"]);

    rig.shared.borrow_mut().state.select(&CommandRef::from("script.run"));
    rig.pass();
    assert!(painted(&rig, "Fichier › Scripts › File › Run"), "the detail pane");

    assert!(rows_for(&mut rig, "objet", "Blur").is_empty(), "no menu shows that name");
    assert!(!rows_for(&mut rig, "object", "Blur").is_empty(), "the name as written finds the command");

    rig.click("Object Menu");
    assert!(rig.has_role(Role::HEADING, "File"), "a submenu's heading in the menu's own entry: {:?}", rig.names_with(Role::HEADING, ""));

    let summary = craft_menu::shortcuts::summary::text_for(&keymap_with_own_names(), &french(), "Shortcuts");
    assert!(summary.lines().any(|line| line == "Object") && summary.lines().any(|line| line == "Fichier"), "{summary}");
    for name in ["Scripts › File › Run", "Scripts › Fichier › Manage", "Blur"] {
        assert!(summary.lines().any(|line| line.starts_with(&format!("  {name}\t"))), "{name} in {summary}");
    }
}

/// The summary names a command with the submenus between its group's menu and its label, so two scripts of one name in
/// two folders have lines of their own. A command right under the menu, and one without a menu, has its label alone.
#[trial]
fn the_summary_names_the_submenus_of_a_command() {
    let path = |parts: &[&str]| parts.iter().map(|part| (*part).to_owned()).collect::<Vec<_>>();
    let command = |id: &str, label: &str, key: &str| CommandDef::new(id, label, Scope::app()).with_default(Binding::parse(key).expect("a chord"));
    let catalog = vec![
        command("script.print", "Run", "Cmd+1").with_path(path(&["File", "Scripts", "Print", "Run"])),
        command("script.web", "Run", "Cmd+2").with_path(path(&["File", "Scripts", "Web", "Run"])),
        command("file.save", "Save", "Cmd+S").with_path(path(&["File", "Save"])),
        command("app.search", "Search", "Cmd+K"),
    ];
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), fixture::options(), None);
    let (text, html) = summarize(&mut rig);
    let (_, file) = text.split_once("\nFile\n").expect("a File group");
    assert!(file.starts_with("  Scripts › Print › Run\t⌘1\n  Scripts › Web › Run\t⌘2\n  Save\t⌘S\n"), "{text}");
    assert!(text.ends_with("\n  Search\t⌘K\n"), "{text}");
    for (name, key) in [("Scripts › Print › Run", "⌘1"), ("Scripts › Web › Run", "⌘2"), ("Save", "⌘S"), ("Search", "⌘K")] {
        assert!(html.contains(&format!("<th scope=\"row\">{name}</th><td><kbd dir=\"ltr\">{key}</kbd></td>")), "{name} in {html}");
    }
}

/// The summary skips an empty part between submenus.
#[trial]
fn the_summary_skips_empty_submenus() {
    let run = CommandDef::new("script.run", "Run", Scope::app())
        .with_path(["File", "Scripts", "", "Print", "Run"].map(str::to_owned).to_vec())
        .with_default(Binding::parse("Cmd+R").expect("a chord"));
    let mut rig = Rig::new(Keymap::new(vec![run], Scopes::new(), Platform::Mac), fixture::options(), None);
    let (text, html) = summarize(&mut rig);
    assert!(text.lines().any(|line| line.starts_with("  Scripts › Print › Run\t")), "{text}");
    assert!(html.contains("<th scope=\"row\">Scripts › Print › Run</th>"), "{html}");
}

/// The message about a shortcut in use names each holder: two of one label with their menus, if they have any, and one
/// whose label no other holder has by the label alone.
#[trial]
fn a_shortcut_two_commands_of_one_name_hold_names_both() {
    let path = |parts: &[&str]| parts.iter().map(|part| (*part).to_owned()).collect::<Vec<_>>();
    let command = |id: &str, label: &str, key: &str| CommandDef::new(id, label, Scope::app()).with_default(Binding::parse(key).expect("a chord"));
    let catalog = vec![
        command("script.print", "Run", "Cmd+1").with_path(path(&["File", "Scripts", "Print", "Run"])),
        command("script.web", "Run", "Cmd+1").with_path(path(&["File", "Scripts", "Web", "Run"])),
        command("file.print", "Print", "Cmd+1").with_path(path(&["File", "Print"])),
        command("window.reload", "Reload", "Cmd+1"),
        command("page.reload", "Reload", "Cmd+1"),
        command("file.save", "Save", "Cmd+S").with_path(path(&["File", "Save"])),
    ];
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), fixture::options(), None);
    rig.click("Save: ⌘S");
    rig.press(Modifiers::COMMAND, Key::Num1);
    let said = in_use(&rig);
    let names = "File › Scripts › Print › Run, File › Scripts › Web › Run, Print, Reload, Reload";
    assert!(said.iter().any(|text| text.contains(&format!("is used by {names}"))), "{said:?}");
}

/// An explicit home scope still names the selected command as the only holder.
#[trial]
fn the_detail_pane_names_the_selected_command_as_plain_text_when_it_alone_holds_the_shortcut() {
    let save = CommandDef::new("file.save", "Save", Scope::app()).with_default(Binding::parse("Cmd+J").expect("a chord"));
    let mut options = fixture::options();
    options.stored_key = Some(Box::new(|command, binding| Binding::in_scope(binding.trigger, command.scope.clone())));
    let mut rig = Rig::new(Keymap::new(vec![save], Scopes::new(), Platform::Mac), options, None);
    rig.shared.borrow_mut().state.select(&CommandRef::from("file.save"));
    rig.pass();
    rig.click("New shortcut: None");
    rig.press(Modifiers::COMMAND, Key::J);

    let heading = rig.named("Currently assigned to:", Role::LABEL).rect;
    let tree = rig.fixture.tree();
    assert!(rig.fixture.by_role(Role::LABEL).iter().any(|node| tree.name_of(node.node) == Some("Save") && node.rect.top() >= heading.bottom()));
    assert!(!rig.has_role(Role::LINK, "Save"));
    assert!(!rig.has_role(Role::LABEL, "Not assigned"));
}

/// The detail pane names same-label holders with their folders in the links.
#[trial]
fn the_detail_pane_names_same_label_holders_with_their_folders() {
    let run = |id: &str, folder: &str| {
        CommandDef::new(id, "Run", Scope::app())
            .with_path(["File", "Scripts", folder, "Run"].map(str::to_owned).to_vec())
            .with_default(Binding::parse("Cmd+J").expect("a chord"))
    };
    let catalog = vec![run("script.print", "Print"), run("script.web", "Web"), CommandDef::new("file.save", "Save", Scope::app())];
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new(), Platform::Mac), fixture::options(), None);
    rig.shared.borrow_mut().state.select(&CommandRef::from("file.save"));
    rig.pass();
    rig.click("New shortcut: None");
    rig.press(Modifiers::COMMAND, Key::J);
    let links = rig.names_with(Role::LINK, "Run");
    for name in ["File › Scripts › Print › Run", "File › Scripts › Web › Run"] {
        assert!(links.iter().any(|link| link == name), "{name} in {links:?}");
    }
}

/// The detail pane names both Run commands with their menus and marks the one in another scope.
#[trial]
fn the_detail_pane_marks_only_the_holder_in_another_scope_as_both_working() {
    let run = |id: &str, folder: &str| CommandDef::new(id, "Run", Scope::app()).with_path(["File", folder, "Run"].map(str::to_owned).to_vec());
    let chord = Binding::parse("Cmd+J").expect("a chord");
    let catalog = vec![
        run("script.print", "Print"),
        run("script.web", "Web").with_default(Binding::parse("Text: Cmd+J").expect("a chord")),
        CommandDef::new("file.place", "Place", Scope::app()).with_default(chord.clone()),
        CommandDef::new("file.save", "Save", Scope::app()).with_default(chord.clone()),
    ];
    let mut keymap = Keymap::new(catalog, Scopes::new().with_context("Text"), Platform::Mac);
    keymap.assign(&CommandRef::from("script.print"), chord, Policy::Keep).expect("assigns");
    let mut rig = Rig::new(keymap, fixture::options(), None);
    rig.shared.borrow_mut().state.select(&CommandRef::from("file.save"));
    rig.pass();
    rig.click("New shortcut: None");
    rig.press(Modifiers::COMMAND, Key::J);
    assert_eq!(rig.names_with(Role::LINK, "File ›"), ["File › Print › Run", "File › Web › Run (Text, both work)"]);
    assert_eq!(rig.names_with(Role::LINK, "Place"), ["Place"]);
}

/// "Both work" compares a holder's scope with the chosen Context, not with the selected command's own scope.
#[trial]
fn the_detail_pane_names_a_shared_default_in_the_chosen_context_by_its_label() {
    let command =
        |id: &str, label: &str| CommandDef::new(id, label, Scope::app()).with_default(Binding::parse("Text: Cmd+J").expect("a scoped chord"));
    let catalog = vec![command("file.place", "Place"), command("file.save", "Save")];
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new().with_context("Text"), Platform::Mac), fixture::options(), None);
    rig.shared.borrow_mut().state.select(&CommandRef::from("file.save"));
    rig.pass();
    rig.choose("Context:", "Text");
    rig.click("New shortcut: None");
    rig.press(Modifiers::COMMAND, Key::J);

    assert!(rig.has("New shortcut: ⌘J (Text)"));
    assert_eq!(rig.names_with(Role::LINK, "Place"), ["Place"]);
}

/// Long menu paths wrap in the detail pane, in the link of a command that conflicts and in one where both work.
#[trial]
fn long_holder_links_wrap_in_the_detail_pane() {
    let long_warn = ["File", "Scripts", "Document Preparation", "Production Workflows", "Export Presets", "Print", "Run"];
    let long_plain = ["File", "Scripts", "Document Preparation", "Production Workflows", "Export Presets", "Publish", "Run"];
    let short_warn = ["File", "Web", "Run"];
    let short_plain = ["File", "Text", "Run"];
    let run = |id: &str, path: &[&str], key: &str| {
        CommandDef::new(id, "Run", Scope::app())
            .with_path(path.iter().map(|part| (*part).to_owned()).collect())
            .with_default(Binding::parse(key).expect("a chord"))
    };
    let catalog = vec![
        run("script.print", &long_warn, "Cmd+J"),
        run("script.web", &short_warn, "Cmd+J"),
        run("script.publish", &long_plain, "Text: Cmd+J"),
        run("script.text", &short_plain, "Text: Cmd+J"),
        CommandDef::new("file.save", "Save", Scope::app()),
    ];
    let mut options = fixture::options();
    options.size = Some(egui::vec2(900.0, 650.0));
    let mut rig = Rig::new(Keymap::new(catalog, Scopes::new().with_context("Text"), Platform::Mac), options, None);
    rig.shared.borrow_mut().state.select(&CommandRef::from("file.save"));
    rig.pass();
    rig.click("New shortcut: None");
    rig.press(Modifiers::COMMAND, Key::J);

    let dialog = rig.fixture.by_role(Role::DIALOG).first().expect("the dialog").rect;
    let table = rig.named("Commands", Role::TABLE).rect;
    for (long, short) in [
        (long_warn.join(" › "), short_warn.join(" › ")),
        (format!("{} (Text, both work)", long_plain.join(" › ")), format!("{} (Text, both work)", short_plain.join(" › "))),
    ] {
        let long_link = rig.named(&long, Role::LINK).rect;
        let short_link = rig.named(&short, Role::LINK).rect;
        assert!(long_link.height() > short_link.height(), "the long link wraps: {long_link:?} against {short_link:?}");
        for (name, bounds) in [(&long, long_link), (&short, short_link)] {
            assert!(dialog.contains_rect(bounds) && bounds.left() >= table.right(), "{name} fits beside the table: {bounds:?} beside {table:?}");
            let text =
                rig.fixture.texts().iter().find(|text| &text.text == name && bounds.contains(text.rect.center())).expect("the link is painted");
            assert!(!text.elided && text.clip.contains_rect(text.rect), "{name} is fully visible: {text:?}");
        }
    }
}

/// A row's description says what its name leaves out: the submenus painted before the label, that the shortcut is
/// shared, and how to record one.
#[trial]
fn a_rows_description_has_its_submenus() {
    let command =
        |id: &str, folder: &str| CommandDef::new(id, "Run", Scope::app()).with_path(["File", "Scripts", folder, "Run"].map(str::to_owned).to_vec());
    let save = CommandDef::new("file.save", "Save", Scope::app()).with_path(["File", "Save"].map(str::to_owned).to_vec());
    let chord = Binding::parse("Cmd+J").expect("a chord");
    let catalog = vec![command("script.print", "Print"), command("script.web", "Web"), save.with_default(chord.clone())];
    let hint = "Click, then press the new keys. Esc cancels, Delete clears";
    let clash = "Shares a shortcut with another command";
    let shown = |editable: bool| {
        let mut options = fixture::options();
        options.editable = editable;
        let mut keymap = Keymap::new(catalog.clone(), Scopes::new(), Platform::Mac);
        keymap.assign(&CommandRef::from("script.web"), chord.clone(), Policy::Keep).expect("assigns");
        Rig::new(keymap, options, None)
    };
    let rig = shown(true);
    assert_eq!(rig.descriptions(Role::ROW, "Run"), [format!("Scripts › Print. {hint}")]);
    assert_eq!(rig.descriptions(Role::ROW, "Run (Changed)"), [format!("Scripts › Web. {clash}. {hint}")]);
    assert_eq!(rig.descriptions(Role::ROW, "Save"), [format!("{clash}. {hint}")]);

    let rig = shown(false);
    assert_eq!(rig.descriptions(Role::ROW, "Run"), ["Scripts › Print"]);
    assert_eq!(rig.descriptions(Role::ROW, "Run (Changed)"), [format!("Scripts › Web. {clash}")]);
}

/// On Windows, equivalent defaults from one command produce one bare holder name.
#[trial]
fn equivalent_windows_defaults_name_the_holder_once_by_its_label() {
    let run = CommandDef::new("script.run", "Run", Scope::app())
        .with_path(["File", "Scripts", "Run"].map(str::to_owned).to_vec())
        .with_default(Binding::parse("Cmd+J").expect("a chord"))
        .with_default(Binding::parse("Ctrl+J").expect("a chord"));
    let save = CommandDef::new("file.save", "Save", Scope::app()).with_default(Binding::parse("Ctrl+S").expect("a chord"));
    let mut rig = Rig::new(Keymap::new(vec![run, save], Scopes::new(), Platform::Windows), fixture::options(), None);
    rig.click("Save: Ctrl+S");
    rig.press(Modifiers::COMMAND, Key::J);
    let said = in_use(&rig);
    assert!(said.iter().any(|text| text.ends_with(" is used by Run")), "{said:?}");
}

/// What the dialog says about a shortcut in use.
fn in_use(rig: &Rig) -> Vec<String> {
    [Role::STATUS, Role::ALERT].into_iter().flat_map(|role| rig.names_with(role, "is used by")).collect()
}

/// A shortcut of another scope than its command's names that scope the same way in the table, the summary and the
/// message about a shortcut in use: a panel by its label, and the application by the dialog's own word for it.
#[trial]
fn a_shortcuts_scope_has_one_name_in_the_table_the_summary_and_the_messages() {
    let timeline = Scope::new("Timeline").expect("a scope name");
    let command =
        |id: &str, label: &str, scope: Scope, key: &str| CommandDef::new(id, label, scope).with_default(Binding::parse(key).expect("a chord"));
    let catalog = vec![
        command("timeline.loop", "Loop", timeline, "Application: Cmd+L"),
        command("script.addLine", "Add Line", Scope::app(), "Script: Cmd+J"),
        command("file.save", "Save", Scope::app(), "Cmd+S"),
    ];
    let scopes = Scopes::new().with_panel("Timeline").with_labelled_panel("Script", "Lined Script");
    let mut rig = Rig::new(Keymap::new(catalog, scopes, Platform::Mac), fixture::options(), None);
    let rows = "@id\tkeyboardShortcuts.application\tAppli\n".to_owned();
    let (i18n, problems) = craft_i18n::I18n::from_owned([("fr".to_owned(), String::new(), rows)], &["fr"]);
    assert!(problems.is_empty(), "{problems:?}");
    let lang = i18n.from_code("fr").expect("fr is offered");
    let app = AppInfo { id: "trial", name: "Trial", version: "0" };
    rig.fixture.host(Arc::new(Host::builder(app).i18n(Arc::new(i18n)).lang(lang).build()));
    rig.pass();

    for (label, scope) in [("Loop", "(Appli)"), ("Add Line", "(Lined Script)")] {
        assert!(rig.fixture.texts().iter().any(|run| run.text.contains(scope)), "the table names {scope}");
        let (text, html) = summarize(&mut rig);
        assert!(text.lines().any(|line| line.contains(label) && line.contains(scope)), "{label} {scope} in {text}");
        assert!(html.contains(scope), "{scope} in {html}");
    }

    rig.click("Save: ⌘S");
    rig.press(Modifiers::COMMAND, Key::L);
    let said = in_use(&rig);
    assert!(said.iter().any(|text| text.contains("Loop (Appli)")), "{said:?}");
}

/// The message about a shortcut in use names a panel scope of the holder by the panel's label.
#[trial]
fn a_shortcut_in_use_names_the_holders_panel_by_its_label() {
    let script = Scope::new("Script").expect("a scope name");
    let command =
        |id: &str, label: &str, scope: Scope, key: &str| CommandDef::new(id, label, scope).with_default(Binding::parse(key).expect("a chord"));
    let catalog = vec![command("file.addLine", "Add Line", Scope::app(), "Script: Cmd+J"), command("script.trim", "Trim", script, "Cmd+T")];
    let scopes = Scopes::new().with_labelled_panel("Script", "Lined Script");
    let mut rig = Rig::new(Keymap::new(catalog, scopes, Platform::Mac), fixture::options(), None);
    rig.click("Trim: ⌘T");
    rig.press(Modifiers::COMMAND, Key::J);
    let said = in_use(&rig);
    assert!(said.iter().any(|text| text.contains("Add Line (Lined Script)")), "{said:?}");
}

/// A folder that stops being a name of the user's own, in a keymap the app replaces while the dialog is open, is
/// translated from then on.
#[trial]
fn a_menu_name_that_becomes_the_apps_is_translated_at_once() {
    let mut rig = Rig::new(keymap_with_own_names(), fixture::options(), None);
    rig.fixture.host(french());
    rig.pass();
    let painted = |rig: &Rig, part: &str| rig.fixture.texts().iter().any(|run| run.text.contains(part));
    assert!(painted(&rig, "Scripts › File › Run"), "as the user wrote it: {:?}", rig.names_with(Role::ROW, ""));
    rig.replace_commands(|catalog| {
        catalog.iter_mut().find(|def| def.command.id == "script.run").expect("Run").own_names.clear();
    });
    assert!(painted(&rig, "Scripts › Fichier › Run") && !painted(&rig, "Scripts › File › Run"), "{:?}", rig.names_with(Role::ROW, ""));
}

/// In a tree, a folder the user named like the app's submenu beside it is a menu of its own: revealing a command
/// opens the folder and leaves the submenu closed.
#[trial]
fn a_folder_named_like_the_apps_submenu_opens_by_itself() {
    let mut options = fixture::options();
    options.own_areas = true;
    options.areas = vec![Area::new("menus", "Menus", |_| true).tree()];
    let mut rig = Rig::new(keymap_with_own_names(), options, None);
    rig.fixture.host(french());
    rig.shared.borrow_mut().state.select(&CommandRef::from("script.run"));
    rig.pass();
    let headings = rig.names_with(Role::HEADING, ">");
    assert_eq!(headings, ["Scripts>", "File>", "Fichier>", "Place>"]);
    assert!(!rig.names_with(Role::ROW, "Run").is_empty(), "the folder is open");
    assert!(rig.names_with(Role::ROW, "Manage").is_empty(), "the app's submenu is closed");
}

/// A top menu that both the app and the user named has one Show entry, in the interface language, whichever command
/// comes first. In a tree the two are apart, and the app's order places its own menu only.
#[trial]
fn a_top_menu_the_app_and_the_user_both_named() {
    let object = |id: &str| CommandDef::new(id, id, Scope::app());
    let path = |last: &str| vec!["Object".to_owned(), last.to_owned()];
    let users = object("plugin.blur").with_named_path(path("Blur"), [0]);
    let apps = object("object.front").with_path(path("Front"));
    for catalog in [vec![users.clone(), apps.clone()], vec![apps, users]] {
        let shown = |options| {
            let mut rig = Rig::new(Keymap::new(catalog.clone(), Scopes::new(), Platform::Mac), options, None);
            rig.fixture.host(french());
            rig.pass();
            rig
        };
        let mut options = fixture::options();
        options.area_tabs = true;
        assert_eq!(shown(options).names_with(Role::TAB, "Menu"), ["Objet Menu"]);

        let mut options = fixture::options();
        options.own_areas = true;
        options.areas = vec![Area::new("menus", "Menus", |_| true).tree_order(&["Object"])];
        assert_eq!(shown(options).names_with(Role::HEADING, "Ob"), ["Objet", "Object"]);
    }
}

fn is_tool(def: &CommandDef) -> bool {
    matches!(def.kind, craft_keymap::CommandKind::Tool { .. })
}

fn area(rig: &Rig) -> String {
    let shared = rig.shared.borrow();
    shared.state.snapshot(&shared.km).expect("the dialog has shown").area
}

/// With `own_areas`, Show lists only the app's own entries, the dialog opens on the first of them, and its table
/// lists that entry's rows. Without it, the built-in entries come first and the dialog opens on All Commands.
#[trial]
fn own_areas_show_only_the_apps_entries_and_open_on_the_first() {
    let tune = |own: bool| {
        move |options: &mut craft_menu::shortcuts::Options| {
            options.area_tabs = true;
            options.areas = vec![Area::new("tools", "Tools", is_tool), Area::new("menu", "Menu Commands", |def| !is_tool(def))];
            options.own_areas = own;
        }
    };
    let rig = Rig::tuned(Platform::Mac, tune(true));
    assert_eq!(rig.names_with(Role::TAB, ""), ["Tools", "Menu Commands"], "only the app's entries are tabs");
    assert_eq!(area(&rig), "tools", "the dialog opens on the first of them");
    let rows = rig.names_with(Role::ROW, "");
    assert!(rows.iter().all(|row| row.contains("Marquee")) && !rows.is_empty(), "the table lists the Tools rows only: {rows:?}");

    let rig = Rig::tuned(Platform::Mac, tune(false));
    let tabs = rig.names_with(Role::TAB, "");
    assert_eq!(tabs.first().map(String::as_str), Some("All Commands"), "the built-in entries come first: {tabs:?}");
    assert!(tabs.iter().any(|t| t == "Menu Commands"), "the app's entries follow them: {tabs:?}");
    assert_eq!(area(&rig), "all");
}

/// With `scope_areas`, Show lists Application and then each panel scope the keymap declares, in place of the built-in
/// entries, and the dialog opens on Application.
#[trial]
fn scope_areas_list_application_then_the_panels() {
    let rig = Rig::tuned(Platform::Mac, |options| {
        options.area_tabs = true;
        options.scope_areas = true;
    });
    let tabs = rig.names_with(Role::TAB, "");
    assert_eq!(tabs.first().map(String::as_str), Some("Application"), "Application comes first: {tabs:?}");
    assert!(tabs.iter().skip(1).all(|tab| tab.ends_with(" Panel")), "the panels follow it: {tabs:?}");
    assert!(!tabs.iter().any(|tab| tab == "All Commands"), "no built-in entry: {tabs:?}");
    assert_eq!(area(&rig), "application", "the dialog opens on Application");
}

/// With `scope_areas`, a panel's entry lists every command, the application's too, as its own panel's: it names a
/// context, as production's Commands list did, so a panel with no commands of its own does not show an empty table.
#[trial]
fn scope_areas_list_every_command_under_a_panel() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.area_tabs = true;
        options.scope_areas = true;
    });
    let rows = |rig: &Rig| rig.names_with(Role::ROW, "");
    let application = rows(&rig);
    rig.click("Timeline Panel");
    assert_eq!(area(&rig), "panel.Timeline", "the Timeline entry is picked");
    let timeline = rows(&rig);
    assert!(timeline.iter().any(|row| row.starts_with("Save")), "an application command is listed under the panel: {timeline:?}");
    assert!(timeline.iter().any(|row| row.starts_with("Loop")), "the panel's own command is listed: {timeline:?}");
    assert!(application.iter().all(|row| timeline.contains(row)), "the panel lists what Application lists: {application:?} {timeline:?}");
}

/// A panel scope registered with a label is shown and searched by that label, and a binding made in it keeps the
/// scope's id, so saved shortcuts do not change when the panel is renamed for its users.
#[trial]
fn a_labelled_panel_scope_shows_and_searches_its_label_and_keeps_its_id() {
    let script = Scope::new("Script").expect("a scope name");
    let catalog = vec![
        CommandDef::new("script.addLine", "Add Line", script.clone()).with_default(Binding::parse("Cmd+L").expect("a chord")),
        CommandDef::new("file.save", "Save", Scope::app()),
    ];
    let keymap = Keymap::new(catalog, Scopes::new().with_labelled_panel("Script", "Lined Script"), Platform::Mac);
    let mut options = fixture::options();
    options.area_tabs = true;
    let mut rig = Rig::new(keymap, options, None);
    let tabs = rig.names_with(Role::TAB, "");
    assert!(tabs.iter().any(|tab| tab == "Lined Script Panel"), "Show names the panel by its label: {tabs:?}");
    assert!(!tabs.iter().any(|tab| tab == "Script Panel"), "and not by its id: {tabs:?}");
    let field = rig.find("Search:");
    rig.fixture.click(&field);
    rig.fixture.type_text("Lined");
    rig.fixture.idle(2);
    assert!(!rig.names_with(Role::ROW, "Add Line").is_empty(), "searching the label finds the panel's command");
    assert!(rig.names_with(Role::ROW, "Save").is_empty(), "and not an application command");
    let shared = rig.shared.borrow();
    let bindings = shared.km.bindings(&CommandRef::from("script.addLine"));
    assert!(!bindings.is_empty(), "the panel command keeps its binding");
    assert!(shared.km.bindable(&CommandRef::from("script.addLine")).is_some_and(|b| b.scope.as_str() == "Script"), "its scope is still the id");
}

/// Show as tabs is a tab list named like the Show select it replaces.
#[trial]
fn area_tabs_are_named_show() {
    let rig = Rig::tuned(Platform::Mac, |options| options.area_tabs = true);
    assert_eq!(rig.names_with(Role::TAB_LIST, ""), ["Show:"]);
}

/// The table takes its share of a dialog that its footer makes wider than the page: with only a few short entries as
/// tabs over it, and with a column heading that makes the table the widest part of the page. The theme has capsule
/// buttons: ArtCraft's square ones are narrower, and with them the long heading, not the footer, sets the width.
#[trial]
fn the_table_takes_its_share_of_the_dialog_under_a_few_short_tabs() {
    let table = |tabs: bool, count: usize, heading: Option<&'static str>| {
        let mut rig = Rig::tuned(Platform::Mac, |options| {
            options.area_tabs = tabs;
            options.own_areas = true;
            let tools = Area::new("tools", "Tools", is_tool);
            let tools = match heading {
                Some(heading) => tools.heading(heading),
                None => tools,
            };
            options.areas = vec![tools, Area::new("menu", "Menu", |def| !is_tool(def))];
            options.areas.truncate(count);
        });
        rig.fixture.rounded_theme().settle();
        assert_eq!(rig.names_with(Role::TAB, "").len(), if tabs { count } else { 0 });
        (rig.named("Commands", Role::TABLE).rect, rig.fixture.by_role(Role::DIALOG).first().expect("the dialog").rect, rig)
    };
    let long = "Tool Panel Commands and Their Hidden Tools";
    for (tabs, count, heading) in [(true, 1, None), (true, 2, None), (false, 1, Some(long))] {
        let (shown, dialog, rig) = table(tabs, count, heading);
        assert!(shown.width() > 0.55 * dialog.width(), "{count} areas, tabs {tabs}: the table takes its share: {shown:?} in {dialog:?}");
        // The Show select stands in the header's line, so a dialog with it is wider than one with tabs.
        let (plain, ..) = table(tabs, 1, None);
        assert!((shown.width() - plain.width()).abs() < 1.0, "as with one plain entry: {shown:?} against {plain:?}");
        assert!(rig.has("Marquee Tool: M"), "the row has room for its shortcut");
        let add = rig.find("Add a shortcut to Marquee Tool").rect;
        assert!(shown.contains_rect(add) && add.width() >= 16.0, "and for its add button: {add:?} in {shown:?}");
    }
}

/// With `keep_empty_areas`, Show lists an app's own entry even when it holds no catalog entry, and its table says that
/// category has no commands yet. Without it the entry is left out, and the dialog opens on the entry that has rows.
#[trial]
fn keep_empty_areas_lists_the_apps_empty_category_and_says_so() {
    let tune = |keep: bool| {
        move |options: &mut craft_menu::shortcuts::Options| {
            options.area_tabs = true;
            options.own_areas = true;
            options.areas = vec![Area::new("taskspaces", "Taskspaces", |_| false), Area::new("tools", "Tools", is_tool)];
            options.keep_empty_areas = keep;
        }
    };

    let rig = Rig::tuned(Platform::Mac, tune(true));
    assert_eq!(rig.names_with(Role::TAB, ""), ["Taskspaces", "Tools"], "the empty category stays in Show");
    assert_eq!(area(&rig), "taskspaces", "and the dialog opens on the first of them");
    assert!(rig.names_with(Role::ROW, "").is_empty(), "its table has no rows");
    assert!(
        rig.has("No commands in this category yet"),
        "the empty table says the category has no commands yet; labels {:?}",
        rig.names_with(Role::LABEL, "")
    );

    let rig = Rig::tuned(Platform::Mac, tune(false));
    assert_eq!(rig.names_with(Role::TAB, ""), ["Tools"], "by default an empty category is left out");
    assert_eq!(area(&rig), "tools", "so the dialog opens on the entry that has rows");
    assert!(!rig.has("No commands in this category yet"), "and nothing says so for a listed category");
}

/// A search that finds nothing in a category that has commands still says there are no matching commands, not that the
/// category is empty.
#[trial]
fn a_search_that_finds_nothing_still_says_no_matching_commands() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.area_tabs = true;
        options.own_areas = true;
        options.areas = vec![Area::new("taskspaces", "Taskspaces", |_| false), Area::new("tools", "Tools", is_tool)];
        options.keep_empty_areas = true;
    });
    rig.click("Tools");
    assert_eq!(area(&rig), "tools", "the search runs in the category the user chose");
    let field = rig.find("Search:");
    rig.fixture.click(&field);
    rig.fixture.type_text("elliptical");
    rig.fixture.idle(2);
    assert!(rig.names_with(Role::ROW, "").iter().any(|row| row.contains("Elliptical Marquee")), "its row shows");
    rig.fixture.type_text(" nothing matches this");
    rig.fixture.idle(2);
    assert!(rig.names_with(Role::ROW, "").is_empty(), "the search leaves no row");
    assert!(rig.has("No matching commands"), "the list says the search found nothing");
    assert!(!rig.has("No commands in this category yet"), "not that the category is empty");
}

/// `area_label` names the Show dropdown and, with tabs, the tab strip; unset, both keep the framework word.
#[trial]
fn area_label_names_the_show_dropdown_and_the_tabs() {
    let rig = Rig::tuned(Platform::Mac, |options| options.area_label = Some("Shortcuts For:".to_owned()));
    let boxes = rig.names_with(Role::COMBO_BOX, "");
    assert!(boxes.iter().any(|name| name.contains("Shortcuts For")), "the dropdown reads the app's label: {boxes:?}");
    assert!(!boxes.iter().any(|name| name.contains("Show")), "and not the framework word: {boxes:?}");

    let rig = Rig::tuned(Platform::Mac, |options| {
        options.area_label = Some("Shortcuts For:".to_owned());
        options.area_tabs = true;
    });
    assert_eq!(rig.names_with(Role::TAB_LIST, ""), ["Shortcuts For:"], "the tabs carry it too");

    let rig = Rig::tuned(Platform::Mac, |_| {});
    let boxes = rig.names_with(Role::COMBO_BOX, "");
    assert!(boxes.iter().any(|name| name.contains("Show")), "unset: the framework word: {boxes:?}");
}

/// An app's own entry with a heading and a search hint names the command column and the search field's placeholder
/// while it is shown; switching to an entry without them brings back the dialog's "Command" and no placeholder.
#[trial]
fn an_entrys_heading_and_search_hint_follow_the_shown_entry() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.area_tabs = true;
        options.own_areas = true;
        options.areas = vec![
            Area::new("tools", "Tools", is_tool).heading("Tool Panel Command").search_hint("Search in Tools"),
            Area::new("menu", "Menu Commands", |def| !is_tool(def)),
        ];
    });
    let placeholders = |rig: &Rig| -> Vec<String> {
        rig.fixture.tree().update().nodes.iter().filter_map(|(_, node)| node.placeholder().map(str::to_owned)).collect()
    };
    assert_eq!(area(&rig), "tools");
    assert!(rig.has_role(Role::COLUMN_HEADER, "Tool Panel Command"), "the entry names the command column");
    assert!(!rig.has_role(Role::COLUMN_HEADER, "Command"), "in place of the dialog's word");
    assert!(placeholders(&rig).iter().any(|hint| hint == "Search in Tools"), "the search field says where it searches");

    rig.click("Menu Commands");
    assert_eq!(area(&rig), "menu");
    assert!(rig.has_role(Role::COLUMN_HEADER, "Command"), "an entry without a heading keeps the dialog's word");
    assert!(!rig.has_role(Role::COLUMN_HEADER, "Tool Panel Command"), "the other entry's heading is gone");
    assert!(!placeholders(&rig).iter().any(|hint| hint == "Search in Tools"), "and so is its search hint");
}

/// A dialog opened with a command selected, with Show listing only the app's entries, opens on the entry that lists it.
#[trial]
fn own_areas_open_on_the_selected_commands_entry() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.areas = vec![Area::new("tools", "Tools", is_tool), Area::new("menu", "Menu Commands", |def| !is_tool(def))];
        options.own_areas = true;
    });
    {
        let mut shared = rig.shared.borrow_mut();
        let mut state = craft_menu::shortcuts::DialogState::new();
        state.select(&CommandRef::from("file.export"));
        shared.state = state;
    }
    rig.pass();
    assert_eq!(area(&rig), "menu", "Export… is listed under Menu Commands");
    assert!(rig.names_with(Role::ROW, "").iter().any(|row| row.starts_with("Export…")), "its row shows");
}

/// Accept and Go to Conflict, with Show listing only the app's entries, shows the holder under the entry that lists
/// it.
#[trial]
fn going_to_a_conflict_picks_an_area_that_lists_the_holder() {
    let mut rig = Rig::tuned(Platform::Mac, |options| {
        options.areas = vec![Area::new("tools", "Tools", is_tool), Area::new("menu", "Menu Commands", |def| !is_tool(def))];
        options.own_areas = true;
    });
    rig.click("Marquee Tool: M");
    rig.press(Modifiers::COMMAND, Key::E);
    rig.click("Accept and Go to Conflict");
    assert_eq!(area(&rig), "menu", "Export… is listed under Menu Commands");
    assert!(rig.has("Export…"), "the holder's row shows");
}
