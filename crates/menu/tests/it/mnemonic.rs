//! A label with no typable letter takes its English label's letter as its mnemonic: shown after it in a CJK language,
//! "文件(F)", and hidden in any other script, so "Файл" stays as written and Alt+F still opens it. In Turkish the
//! dotless ı takes the I key and the dotted i none.

use std::sync::Arc;

use craft_host::target::Os;
use craft_host::{AppInfo, Host};
use craft_menu::{CommandRef, Item, LayoutOptions, Menu, MenuBar, MenuBarUi, Node, Row, Target, from_items};
use craft_ui::contract::Tracked;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

#[trial]
fn a_cjk_title_shows_its_english_letter_and_alt_with_the_letter_opens_it() {
    let mut bar = from_items(&["文件"], &[Row::new(&["文件"], CommandRef::new("file.new"), "新建").english("New")]);
    bar.menus[0].english = Some("File".to_owned());
    let bar = Tracked::new(bar);
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    // A Mac bar has no letters.
    fixture.os(Os::Linux).host(host_in("zh"));
    fixture.settle();
    assert!(fixture.by_label("文件(F)").is_some(), "the title shows the English letter after it");
    fixture.key(Key::F, Modifiers::ALT);
    fixture.settle();
    assert!(fixture.by_label("新建(N)").is_some(), "Alt+F opens the title's menu, whose row shows its own English letter");
}

#[trial]
fn a_cyrillic_label_hides_its_english_letter_and_the_letter_still_opens_it() {
    let recent = Node::submenu("Последние", vec![Item::new("file.open", "Открыть").english("Open").into()]).english("Open Recent");
    let bar = Tracked::new(MenuBar::new(vec![Menu::new("Файл", vec![recent]).english("File")]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Linux).host(host_in("ru"));
    fixture.settle();
    assert!(fixture.by_label("Файл").is_some() && fixture.by_label("Файл(F)").is_none(), "the title shows as written");
    fixture.key(Key::F, Modifiers::ALT);
    fixture.settle();
    assert!(fixture.by_label("Последние").is_some(), "Alt+F opens the title by its hidden English letter");
    assert!(fixture.by_label("Последние(O)").is_none(), "the row shows as written");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let title = fixture.by_label("Файл").expect("the title");
    fixture.click(&title).settle();
    // The O key on a Russian layout types щ.
    fixture.type_key(Key::O, "щ");
    fixture.settle();
    assert!(fixture.by_label("Открыть").is_some(), "O opens the submenu by its hidden English letter");
}

#[trial]
fn help_search_lists_an_item_by_its_english_name_in_a_translated_model() {
    let bar = from_items(&["文件"], &[Row::new(&["文件"], CommandRef::new("file.new"), "新建").english("New")]);
    let entries = bar.help_entries(Target::Linux, &LayoutOptions::new("Sample"));
    let entry = entries.iter().find(|entry| *entry.command() == CommandRef::new("file.new")).expect("the command is listed");
    assert_eq!(entry.english().map(|label| label.as_str()), Some("New"));
}

/// A host whose interface language is `code`, with an empty catalog.
pub(crate) fn host_in(code: &str) -> Arc<Host> {
    let (i18n, _) = craft_i18n::I18n::from_owned([(code.to_owned(), String::new(), String::new())], &[code]);
    let lang = i18n.from_code(code).unwrap_or_else(|| panic!("{code} is offered"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).lang(lang).build())
}

/// The rows shown after Alt with `key` on a Linux bar titled `ix` and `ı` under a Turkish host: `One` is `ix`'s, `Two`
/// is `ı`'s.
fn opened_by(key: Key) -> (bool, bool) {
    let bar = Tracked::new(from_items(
        &["ix", "ı"],
        &[Row::new(&["ix"], CommandRef::new("menu.one"), "One"), Row::new(&["ı"], CommandRef::new("menu.two"), "Two")],
    ));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    // A Mac bar has no letters; the host gives the Turkish folder.
    fixture.os(Os::Linux).host(host_in("tr"));
    fixture.settle();
    assert!(fixture.by_label("ix").is_some() && fixture.by_label("ı").is_some(), "the titles show as written");
    fixture.key(key, Modifiers::ALT);
    fixture.settle();
    (fixture.by_label("One").is_some(), fixture.by_label("Two").is_some())
}

#[trial]
fn turkic_labels_keep_dotted_and_dotless_i_apart() {
    // ı's capital is I, so ı holds the I key; the dotted i has no key of its own, so ix takes X.
    assert_eq!(opened_by(Key::I), (false, true), "Alt+I opens ı");
    assert_eq!(opened_by(Key::X), (true, false), "Alt+X opens ix");
}

/// A menu Alt with a letter opened takes its rows' letters after Alt comes up in a later frame, as a keyboard sends it.
#[trial]
fn a_menu_alt_with_a_letter_opened_takes_a_row_letter_after_alt_is_released() {
    let recent = Node::submenu("Recent", vec![Item::new("file.open", "Open").into()]);
    let bar = Tracked::new(MenuBar::new(vec![Menu::new("File", vec![recent])]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).show(ui);
    });
    fixture.os(Os::Windows);
    fixture.settle().idle(2);
    let key = |key, pressed, modifiers| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    fixture.frame(vec![egui::Event::ModifiersChanged(Modifiers::ALT), key(Key::F, true, Modifiers::ALT), key(Key::F, false, Modifiers::ALT)]);
    fixture.idle(2);
    assert!(fixture.by_label("Recent").is_some(), "Alt+F opens File");
    fixture.frame(vec![egui::Event::ModifiersChanged(Modifiers::NONE)]);
    fixture.idle(2);
    assert!(fixture.by_label("Recent").is_some(), "the Alt release leaves File open");
    fixture.frame(vec![key(Key::R, true, Modifiers::NONE), egui::Event::Text("r".into())]);
    fixture.frame(vec![key(Key::R, false, Modifiers::NONE)]);
    fixture.settle();
    assert!(fixture.by_label("Open").is_some(), "R opens Recent");
}

/// Rows with fixed letters: Light and Levels hold L together, Lookup has none, and Color, which has no fixed letter,
/// picks one no fixed row holds. A shared letter moves between its rows and runs none until Enter; a letter one enabled
/// row holds runs it at once. A translated row without a letter does not take its English one, and the title "File"
/// keeps its letter: the fixed letters are the rows'.
#[trial]
fn a_shared_letter_moves_between_its_rows_and_an_unlettered_row_has_none() {
    const FIXED: &[(&str, Option<char>)] = &[
        ("new.light", Some('L')),
        ("new.levels", Some('L')),
        ("new.lookup", None),
        ("new.curves", Some('C')),
        ("new.grain", Some('G')),
        ("new.paste", None),
        ("File", None),
    ];
    let rows = vec![
        Item::new("new.light", "Light").into(),
        Item::new("new.color", "Color").into(),
        Item::new("new.grain", "Grain").enabled(false).into(),
        Item::new("new.levels", "Levels").into(),
        Item::new("new.lookup", "Lookup").into(),
        Item::new("new.curves", "Curves").into(),
        Item::new("new.paste", "粘贴").english("Paste").into(),
    ];
    let bar = Tracked::new(MenuBar::new(vec![Menu::new("File", rows)]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).fixed_mnemonics(FIXED).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let letter = |fixture: &Fixture, label: &str| {
        let row = fixture.by_label(label).unwrap_or_else(|| panic!("no row {label}"));
        fixture.tree().access_key_of(row.node)
    };
    let title = fixture.by_label("File").expect("File title");
    fixture.click(&title).settle();
    assert_eq!((letter(&fixture, "Light"), letter(&fixture, "Levels")), (Some('L'), Some('L')));
    assert_eq!((letter(&fixture, "Lookup"), letter(&fixture, "粘贴"), letter(&fixture, "File")), (None, None, Some('F')));
    assert_eq!(letter(&fixture, "Curves"), Some('C'));
    assert_eq!(letter(&fixture, "Color"), Some('O'), "a picked letter leaves the fixed ones alone");

    // Nothing is highlighted in a menu the pointer opened: the first L goes to the first row, then on and around.
    let fired = |fixture: &Fixture| -> Vec<String> {
        craft_ui::runtime::frame::take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id.to_string()).collect()
    };
    for label in ["Light", "Levels", "Light", "Levels"] {
        fixture.type_key(Key::L, "l").settle();
        assert!(fired(&fixture).is_empty(), "a shared letter runs nothing");
        let row = fixture.by_label(label).unwrap_or_else(|| panic!("no row {label}"));
        assert_eq!(fixture.tree().focused_key(), row.node, "L moves to {label}");
    }
    fixture.type_key(Key::G, "g").settle();
    assert!(fired(&fixture).is_empty(), "a greyed row's letter runs nothing");
    let levels = fixture.by_label("Levels").expect("a greyed row's letter leaves the menu open");
    assert_eq!(fixture.tree().focused_key(), levels.node, "and leaves the focus on Levels");
    fixture.key(Key::Enter, Modifiers::NONE);
    assert_eq!(fired(&fixture), ["new.levels"], "Enter runs the row L is on");
}

/// Two presses of a shared letter in one frame move on by two rows, and two letters in one frame take effect in the
/// order they were typed, not in the order of the rows.
#[trial]
fn presses_of_one_frame_move_a_shared_letter_in_the_order_typed() {
    const FIXED: &[(&str, Option<char>)] =
        &[("new.light", Some('L')), ("new.levels", Some('L')), ("new.lens", Some('L')), ("new.grain", Some('G')), ("new.gap", Some('G'))];
    let rows = vec![
        Item::new("new.light", "Light").into(),
        Item::new("new.grain", "Grain").into(),
        Item::new("new.levels", "Levels").into(),
        Item::new("new.gap", "Gap").into(),
        Item::new("new.lens", "Lens").into(),
    ];
    let bar = Tracked::new(MenuBar::new(vec![Menu::new("File", rows)]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).fixed_mnemonics(FIXED).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let title = fixture.by_label("File").expect("File title");
    fixture.click(&title).settle();
    // The key comes up after each press: a press of a key that is still down is a repeat.
    let press = |key: Key, text: &str| {
        let event = |pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
        [event(true), egui::Event::Text(text.to_owned()), event(false)]
    };
    let focused = |fixture: &Fixture, label: &str| {
        let row = fixture.by_label(label).unwrap_or_else(|| panic!("no row {label}"));
        fixture.tree().focused_key() == row.node
    };
    // Nothing is highlighted in a menu the pointer opened: two presses of L reach the second of its three rows.
    fixture.frame([press(Key::L, "l"), press(Key::L, "l")].concat()).settle();
    assert!(focused(&fixture, "Levels"), "two presses of L in one frame move two rows");
    // G, then L: G moves on from Levels to Gap, and the later L on from Gap to Lens. In the order of the rows the L
    // would come first and move on to Lens, and the G from there to Grain.
    fixture.frame([press(Key::G, "g"), press(Key::L, "l")].concat()).settle();
    assert!(focused(&fixture, "Lens"), "the presses of a frame take effect in the order they were typed");
    assert_eq!(craft_ui::runtime::frame::take_output(fixture.ctx()).fired.len(), 0, "a shared letter runs nothing");
}

/// Enter typed in the frame of a shared letter belongs to the press order: after the letter it runs the row the letter
/// moved to, before the letter it runs the row that held the focus.
#[trial]
fn enter_in_the_frame_of_a_shared_letter_runs_the_row_by_press_order() {
    const FIXED: &[(&str, Option<char>)] = &[("new.light", Some('L')), ("new.levels", Some('L'))];
    let rows = vec![Item::new("new.light", "Light").into(), Item::new("new.levels", "Levels").into()];
    let bar = Tracked::new(MenuBar::new(vec![Menu::new("File", rows)]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).fixed_mnemonics(FIXED).show(ui);
    });
    fixture.os(Os::Linux).settle();
    // The key comes up after each press: an Enter still down when the menu opens again is a repeat and runs no row of it.
    let press = |key: Key, text: &str| {
        let event = |pressed| egui::Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
        let mut events = vec![event(true)];
        if !text.is_empty() {
            events.push(egui::Event::Text(text.to_owned()));
        }
        events.push(event(false));
        events
    };
    let fired = |fixture: &Fixture| -> Vec<String> {
        craft_ui::runtime::frame::take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id.to_string()).collect()
    };
    // The keyboard drives the menu and the focus is on Light; L then Enter in one frame runs Levels.
    for (events, ran) in [([press(Key::L, "l"), press(Key::Enter, "")], "new.levels"), ([press(Key::Enter, ""), press(Key::L, "l")], "new.light")] {
        let title = fixture.by_label("File").expect("File title");
        fixture.click(&title).settle();
        fixture.type_key(Key::L, "l").settle();
        assert!(fired(&fixture).is_empty(), "the first L only moves to Light");
        fixture.frame(events.concat()).settle();
        assert_eq!(fired(&fixture), [ran], "the press order decides which row Enter runs");
        fixture.settle();
    }
}

/// A screen reader's click in the frame of a letter names its own row: the letter moves the focus or runs its row, and
/// does not take the click along.
#[trial]
fn an_accessibility_click_in_the_frame_of_a_shared_letter_runs_the_row_it_names() {
    use egui::accesskit::{Action, ActionRequest, NodeId, TreeId};

    const FIXED: &[(&str, Option<char>)] = &[("new.light", Some('L')), ("new.levels", Some('L'))];
    let rows = vec![Item::new("new.light", "Light").into(), Item::new("new.levels", "Levels").into(), Item::new("new.color", "Color").into()];
    let bar = Tracked::new(MenuBar::new(vec![Menu::new("File", rows)]));
    let mut fixture = Fixture::new(move |ui| {
        MenuBarUi::new(&bar).fixed_mnemonics(FIXED).show(ui);
    });
    fixture.os(Os::Linux).settle();
    let title = fixture.by_label("File").expect("File title");
    fixture.click(&title).settle();
    let color = fixture.by_label("Color").expect("Color row");
    fixture.frame(vec![
        egui::Event::Key { key: Key::L, physical_key: Some(Key::L), pressed: true, repeat: false, modifiers: Modifiers::NONE },
        egui::Event::Text("l".to_owned()),
        egui::Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: NodeId(color.node.raw()),
            data: None,
        }),
    ]);
    fixture.settle();
    let fired: Vec<String> =
        craft_ui::runtime::frame::take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id.to_string()).collect();
    assert_eq!(fired, ["new.color"], "the click runs the row it names, and the shared letter runs nothing");
}
