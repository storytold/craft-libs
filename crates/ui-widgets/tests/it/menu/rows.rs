//! Menu rows: the detail line under the label, the row's own tooltip, the sample column and which shortcut a row shows.

use craft_behavior::MotionMode;
use craft_host::target::Os;
use craft_i18n::Direction;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{CommandSet, Entry, PopupKind, Props as _, Show as _, ShowContainer as _, TooltipSpec, Trigger};
use craft_ui::list::{CommandHighlight, ThumbAspect};
use craft_ui::menu::{
    ContextMenuShortcuts, GroupItem, Menu, MenuHeadingLook, MenuIcon, MenuIconRow, MenuIconScale, MenuIcons, MenuItem, MenuRow, MenuShortcutType, PanelMenu, PanelRow,
    ValueMark, menu_rows,
};
use craft_ui::primitives::FacePaint;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandRef, CommandState, Scope};
use craft_ui::runtime::env::{EnvValue, Scale, with_env};
use craft_ui::testing::{Fixture, Room, pointer, trial};
use egui::{Id, Key, Modifiers, Rect};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// A disabled row with a reason stays focusable so the keyboard can read the reason; arrows move past it rather
/// than stalling on the row the menu still had active.
#[trial]
fn arrow_keys_move_past_a_focused_disabled_row_with_a_reason() {
    let rows: Rc<RefCell<HashMap<&'static str, Id>>> = Rc::default();
    let seen = rows.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open actions").show(ui);
        Menu::new("Actions").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            let alpha = MenuItem::new("Alpha").show(ui);
            let bravo = MenuItem::new("Bravo").enabled(false).tooltip(TooltipSpec::new("Unavailable now").disabled_text("Unavailable now")).show(ui);
            let charlie = MenuItem::new("Charlie").show(ui);
            for (label, response) in [("Alpha", alpha), ("Bravo", bravo), ("Charlie", charlie)] {
                seen.borrow_mut().insert(label, response.response.id);
            }
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open actions").expect("the opener");
    fixture.click(&opener).settle();
    let focused = |fixture: &Fixture| {
        let (id, _) = fixture.focused_stop()?;
        rows.borrow().iter().find(|(_, row)| **row == id).map(|(label, _)| *label)
    };
    let press = |fixture: &mut Fixture, key: Key| {
        fixture.key(key, Modifiers::NONE).settle();
        focused(fixture)
    };
    assert_eq!(press(&mut fixture, Key::ArrowDown), Some("Alpha"), "Down enters at the first row");
    assert_eq!(press(&mut fixture, Key::ArrowDown), Some("Bravo"), "Down reaches the disabled row and its reason");
    assert_eq!(press(&mut fixture, Key::ArrowDown), Some("Charlie"), "Down leaves the disabled row for the next");
    assert_eq!(press(&mut fixture, Key::ArrowUp), Some("Bravo"), "Up returns to the disabled row");
    assert_eq!(press(&mut fixture, Key::ArrowUp), Some("Alpha"), "and continues past it");
}

#[trial]
fn panel_row_groups_show_one_separator_with_no_empty_edge_groups() {
    let host = || PanelRow::Item(Entry::new(GroupItem::ClosePanel, "Host action"));
    let dock = || PanelRow::Item(Entry::new(GroupItem::Maximize, "Dock action"));
    let spacing = |host: Vec<PanelRow>, group: Vec<PanelRow>| {
        let height = Rc::new(Cell::new(0.0));
        let seen = height.clone();
        let mut fixture = Fixture::new(move |ui| {
            let menu = Menu::inline("Panel options").show(ui, |ui, _| PanelMenu::new(host.clone(), group.clone()).show(ui));
            seen.set(menu.output.response.rect.height());
        });
        fixture.settle();
        let first = fixture.by_label("Host action").expect("the host row").rect;
        let second = fixture.by_label("Dock action").expect("the dock row").rect;
        (second.top() - first.bottom(), height.get())
    };
    let single = spacing(vec![host()], vec![dock()]);
    assert!(single.0 > 0.0, "the group break has a divider");
    assert_eq!(spacing(vec![host(), PanelRow::Separator], vec![dock()]), single, "the host and dock share a divider");
    assert_eq!(
        spacing(
            vec![],
            vec![
                PanelRow::Separator,
                host(),
                PanelRow::keyed("group", PanelRow::Separator),
                PanelRow::Item(Entry::separator()),
                dock(),
                PanelRow::Separator,
            ],
        ),
        single,
        "precomposed dock menus keep the spacing of one group break",
    );
}

/// A panel menu's submenu row with its enabled state off keeps its submenu arrow's popup role but is disabled and opens
/// nothing, while an enabled sibling submenu row opens its submenu.
#[trial]
fn a_disabled_panel_submenu_row_keeps_its_popup_role_and_opens_nothing() {
    let item = |label: &'static str| PanelRow::Item(Entry::new(GroupItem::ClosePanel, label));
    let host = vec![
        PanelRow::SubmenuEnabled("Features".into(), true, vec![item("Ligatures")]),
        PanelRow::SubmenuEnabled("Alignment".into(), false, vec![item("Align Left")]),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Panel options").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            let _ = PanelMenu::new(host.clone(), Vec::new()).show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let alignment = fixture.by_label("Alignment").expect("the disabled submenu row");
    let features = fixture.by_label("Features").expect("the enabled submenu row");
    assert!(
        matches!(fixture.tree().has_popup_of(alignment.node), Some(PopupKind::Menu)),
        "the disabled row keeps the submenu popup role its arrow stands for"
    );
    assert!(fixture.tree().is_disabled_key(alignment.node), "the row whose enabled state is off is disabled");
    assert!(!fixture.tree().is_disabled_key(features.node), "the row whose enabled state is on is enabled");
    fixture.frame(vec![pointer::moved(features.rect.center())]).idle(1);
    assert!(fixture.by_label("Ligatures").is_some(), "the enabled row opens its submenu");
    fixture.frame(vec![pointer::moved(alignment.rect.center())]).idle(2);
    fixture.click(&alignment).idle(2);
    assert!(fixture.by_label("Align Left").is_none(), "the disabled row opens no submenu, by pointer or click");
}

/// The rect each sample was painted in, by the face's key.
type Cells = Arc<Mutex<HashMap<u64, Rect>>>;

/// The texts painted inside `row` other than `label`.
fn other_runs(fixture: &Fixture, row: Rect, label: &str) -> Vec<(String, Rect)> {
    let runs = fixture.texts().iter().filter(|run| row.contains(run.rect.center()) && run.text != label);
    runs.map(|run| (run.text.clone(), run.rect)).collect()
}

/// The painted run `text`.
fn run(fixture: &Fixture, text: &str) -> Option<Rect> {
    fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect)
}

fn tip_card(fixture: &Fixture, text: &str) -> Rect {
    let text = run(fixture, text).expect("the tooltip text is painted");
    craft_ui::testing::snapshot::layer_rects(fixture.ctx())
        .into_iter()
        .filter(|rect| rect.contains(text.center()))
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the tooltip layer contains its text")
}

#[trial]
fn a_value_menu_shortcut_is_announced_and_selects_the_original_value() {
    let picked = Rc::new(Cell::new(None));
    let seen = picked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open layer menu").show(ui);
        Menu::new("Layer").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            let rows = [MenuRow::Shortcut(Entry::new(7, "Merge Down"), "F5".into()), MenuRow::from(Entry::new(8, "Layer Options"))];
            if let Some(value) = menu_rows(ui, &rows) {
                seen.set(Some(value));
            }
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open layer menu").expect("the opener is shown");
    fixture.click(&opener).settle();
    let merge = fixture.by_label("Merge Down").expect("the entry is shown");
    let plain = fixture.by_label("Layer Options").expect("the plain entry is shown");
    let shortcut = run(&fixture, "F5").expect("the displayed shortcut is painted");
    assert!(run(&fixture, "Merge Down").expect("the label is painted").right() < shortcut.left());
    assert_eq!(fixture.tree().shortcut_of(merge.node).map(str::to_owned).as_deref(), Some("F5"));
    assert_eq!(fixture.tree().shortcut_of(plain.node), None);

    fixture.key(egui::Key::F5, egui::Modifiers::NONE).settle();
    assert_eq!(picked.get(), None, "the hint does not register a shortcut");
    let merge = fixture.by_label("Merge Down").expect("the menu stays open");
    fixture.click(&merge).settle();
    assert_eq!(picked.get(), Some(7));
}

#[trial]
fn emphasized_separator_stays_out_of_the_menu_keyboard_order() {
    let picked = Rc::new(Cell::new(None));
    let seen = picked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open preset actions").show(ui);
        let entries = [Entry::new(1, "First action"), Entry::emphasized_separator(), Entry::new(2, "Second action")];
        if let Some(value) = Menu::new("Preset actions").opened_by(&opener, Trigger::Click).pick(ui, &entries).picked {
            seen.set(Some(value));
        }
    });
    fixture.settle();
    let opener = fixture.by_label("Open preset actions").unwrap();
    fixture.click(&opener).settle();
    assert!(fixture.by_label("First action").is_some());
    assert!(fixture.by_label("Second action").is_some());
    fixture.key(egui::Key::Home, egui::Modifiers::NONE).settle();
    fixture.key(egui::Key::ArrowDown, egui::Modifiers::NONE).settle();
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    assert_eq!(picked.get(), Some(2));
}

/// Where the label, the sample and the shortcut of a row with all three lie under `direction`, and, for a
/// `sample_only` row: whether its label text is painted, whether its name is in the access tree, and its sample.
struct SampleRows {
    label: Rect,
    sample: Rect,
    shortcut: Rect,
    only_label_painted: bool,
    only_named: bool,
    only_sample: Rect,
}

fn sample_rows(direction: Direction) -> SampleRows {
    let cells = Cells::default();
    let painted = cells.clone();
    let mut fixture = Fixture::new(move |ui| {
        Menu::inline("Swatches").show(ui, |ui, _| {
            let face = |key: u64| {
                let painted = painted.clone();
                FacePaint::new(key, move |_, rect| {
                    painted.lock().unwrap().insert(key, rect);
                })
            };
            MenuItem::new("Shade").sample(ThumbAspect::new(3, 1), face(1)).shortcut("F5").show(ui);
            MenuItem::new("Ocean").sample(ThumbAspect::new(3, 1), face(2)).sample_only().show(ui);
        });
    });
    fixture.direction(direction);
    fixture.settle();
    let cells = cells.lock().unwrap().clone();
    SampleRows {
        label: run(&fixture, "Shade").expect("the label is painted"),
        sample: cells.get(&1).copied().unwrap_or(Rect::NOTHING),
        shortcut: run(&fixture, "F5").expect("the shortcut is painted"),
        only_label_painted: run(&fixture, "Ocean").is_some(),
        only_named: fixture.by_label("Ocean").is_some(),
        only_sample: cells.get(&2).copied().unwrap_or(Rect::NOTHING),
    }
}

#[trial]
fn a_row_sample_sits_between_the_label_and_the_shortcut_and_mirrors() {
    let ltr = sample_rows(Direction::Ltr);
    assert!(ltr.sample.width() > 0.0, "the sample is painted into a slot: {:?}", ltr.sample);
    assert!(ltr.label.max.x <= ltr.sample.min.x + 0.5, "the sample follows the label: {:?} then {:?}", ltr.label, ltr.sample);
    assert!(ltr.sample.max.x <= ltr.shortcut.min.x + 0.5, "and comes before the shortcut: {:?} then {:?}", ltr.sample, ltr.shortcut);

    let rtl = sample_rows(Direction::Rtl);
    assert!(rtl.sample.width() > 0.0, "the sample is painted under right-to-left too");
    assert!(rtl.sample.max.x <= rtl.label.min.x + 0.5, "right to left, the sample lies left of the label: {:?} {:?}", rtl.sample, rtl.label);
    assert!(rtl.shortcut.max.x <= rtl.sample.min.x + 0.5, "and the shortcut left of the sample: {:?} {:?}", rtl.shortcut, rtl.sample);

    for (rows, direction) in [(&ltr, "left to right"), (&rtl, "right to left")] {
        assert!(!rows.only_label_painted, "a sample-only row paints no label text ({direction})");
        assert!(rows.only_named, "and keeps its label as its name in the access tree ({direction})");
        assert!(rows.only_sample.width() > 0.0, "its sample takes the label's place ({direction})");
    }
}

/// A row whose label sets the menu's width keeps `space.gap.section` between the label and its sample, as between the
/// label and a shortcut, so a font's name does not run into its sample.
#[trial]
fn a_wide_label_keeps_the_section_gap_before_its_sample() {
    const LABEL: &str = "A family name long enough to set the width of the whole menu";
    let cells = Cells::default();
    let painted = cells.clone();
    let section = Rc::new(Cell::new(0.0));
    let seen = Rc::clone(&section);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(craft_ui::runtime::env::Env::of(ui).tokens.tokens().space.gap.section);
        Menu::inline("Fonts").show(ui, |ui, _| {
            let painted = painted.clone();
            let face = FacePaint::new(1, move |_, rect| {
                painted.lock().unwrap().insert(1, rect);
            });
            MenuItem::new(LABEL).sample(ThumbAspect::new(4, 1), face).show(ui);
        });
    });
    fixture.settle();
    let label = run(&fixture, LABEL).expect("the label is painted");
    let sample = cells.lock().unwrap().get(&1).copied().expect("the sample is painted");
    let (gap, section) = (sample.min.x - label.max.x, section.get());
    assert!(section > 0.0, "the tokens give a section gap");
    assert!(gap >= section - 0.5, "the sample stands {gap} after the label, under the section gap {section}: {label:?} then {sample:?}");
}

/// The app commands the shortcut trial's rows bind, each with a chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "menuRowsTrial")]
#[non_exhaustive]
enum RowCommand {
    #[command(label = "Find", default = "Cmd+K", modal = "always")]
    Find,
    #[command(label = "Replace", default = "Cmd+J", modal = "always")]
    Replace,
    #[command(label = "Jump", default = "Cmd+L", modal = "always")]
    Jump,
}

#[trial]
fn a_caller_shortcut_wins_over_the_bound_commands_chord_and_hide_shortcut_shows_none() {
    let mut fixture = Fixture::new(|ui| {
        Menu::inline("Search").show(ui, |ui, _| {
            MenuItem::command(RowCommand::Find).show(ui);
            MenuItem::command(RowCommand::Replace).shortcut("X").show(ui);
            MenuItem::command(RowCommand::Jump).hide_shortcut().show(ui);
            MenuItem::new("Plain").show(ui);
        });
    });
    for command in [RowCommand::Find, RowCommand::Replace, RowCommand::Jump] {
        fixture.command_state(command, CommandState::new());
    }
    fixture.settle();
    let row = |fixture: &Fixture, label: &str| fixture.by_label(label).expect("each row is in the access tree");
    let listed = |fixture: &Fixture, label: &str| {
        let node = row(fixture, label).node;
        fixture.tree().shortcut_of(node).map(str::to_owned)
    };

    let find = row(&fixture, "Find");
    assert!(!other_runs(&fixture, find.rect, "Find").is_empty(), "a command row shows its command's chord");
    assert!(listed(&fixture, "Find").is_some(), "and lists it as its shortcut");

    let replace = row(&fixture, "Replace");
    let shown: Vec<String> = other_runs(&fixture, replace.rect, "Replace").into_iter().map(|(text, _)| text).collect();
    assert_eq!(shown, ["X"], "the caller's shortcut text wins over the chord");
    assert_eq!(listed(&fixture, "Replace").as_deref(), Some("X"), "and is the row's listed shortcut");

    let jump = row(&fixture, "Jump");
    assert!(other_runs(&fixture, jump.rect, "Jump").is_empty(), "a hidden shortcut paints none");
    assert_eq!(listed(&fixture, "Jump"), None, "and lists none");

    let plain = row(&fixture, "Plain");
    assert!(other_runs(&fixture, plain.rect, "Plain").is_empty(), "a row with no command and no text shows no shortcut");
    assert_eq!(listed(&fixture, "Plain"), None, "and lists none");
}

/// A panel menu row with a label and a shortcut text of its own shows and lists both in place of its command's title and
/// chord, takes its key, its tint and its command's check and enabled state, and runs its command.
#[trial]
fn a_panel_row_with_its_own_label_and_shortcut_text_shows_both_and_runs_its_command() {
    use craft_behavior::Mixed;
    use craft_ui::runtime::frame::take_output;
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Panel options").automation_key("panelMenu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            let own =
                |label: &'static str, command: RowCommand, keys: &'static str| PanelRow::LabelledShortcut(label.into(), command.into(), keys.into());
            let tint = craft_theme::Rgba::rgb(190, 60, 60);
            let host = vec![
                PanelRow::keyed("find", own("Show Find Panel", RowCommand::Find, "X")),
                PanelRow::keyed("replace", PanelRow::tinted(tint, own("Show Replace Panel", RowCommand::Replace, "Y"))),
                own("Show Jump Panel", RowCommand::Jump, "Z"),
            ];
            let _ = PanelMenu::new(host, Vec::new()).show(ui);
        });
    });
    fixture.command_state(RowCommand::Find, CommandState::new().checked(true));
    fixture.command_state(RowCommand::Replace, CommandState::new().enabled(false));
    fixture.command_state(RowCommand::Jump, CommandState::new().enabled(false));
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();

    for (label, title, keys) in [("Show Find Panel", "Find", "X"), ("Show Replace Panel", "Replace", "Y"), ("Show Jump Panel", "Jump", "Z")] {
        let row = fixture.by_label(label).expect("the row is named by its own label");
        assert!(run(&fixture, label).is_some(), "{label}: the label is painted");
        assert!(fixture.by_label(title).is_none(), "{label}: the command's title names no row");
        assert_eq!(beside(&fixture, label), [keys], "{label}: the caller's text shows in place of the command's chord");
        assert_eq!(fixture.tree().shortcut_of(row.node), Some(keys), "{label}: and is the row's listed shortcut");
    }

    let find = fixture.by_label("Show Find Panel").expect("the checked row");
    let replace = fixture.by_label("Show Replace Panel").expect("the tinted row");
    let jump = fixture.by_label("Show Jump Panel").expect("the row without a tint");
    assert_eq!(fixture.tree().find_key("panelMenu.find"), [find.node], "the row takes its key under the menu's");
    assert_eq!(fixture.tree().find_key("panelMenu.replace"), [replace.node], "and so does a tinted one");
    assert_eq!(fixture.tree().key_of(jump.node), None, "a row without a key has none");
    assert_eq!(fixture.tree().toggled_of(find.node), Some(Mixed::Same(true)), "the check comes from the command");
    assert!(!fixture.tree().is_disabled_key(find.node), "the row of an enabled command is enabled");
    assert!(fixture.tree().is_disabled_key(replace.node), "the row of a disabled command is disabled");

    let shapes = fixture.frame_shapes();
    assert!(!fills_in(&shapes, replace.rect).is_empty(), "the tinted row is filled");
    assert!(fills_in(&shapes, jump.rect).is_empty(), "the row without a tint is not");

    take_output(fixture.ctx());
    fixture.click(&find).settle();
    let fired: Vec<String> = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect();
    assert_eq!(fired, [CommandRef::from(RowCommand::Find).id], "the row runs its command once");
}

/// A caller's shortcut text that is a word draws in the scope's language, the same text the row lists as its shortcut.
#[trial]
fn a_callers_shortcut_word_draws_translated_as_it_is_listed() {
    use craft_i18n::{Word, WordRows};
    use craft_ui::runtime::env::{Label, WordsOverride};
    const TWICE: Word = Word::keyed("menuRowsTrial.twice", "Twice");
    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |env| env.words = Some(WordsOverride::Overlay(WordRows::new().row(TWICE, "Zweimal"))),
            |ui| {
                Menu::inline("Keys").show(ui, |ui, _| {
                    MenuItem::new("Plain").shortcut(Label::Word(TWICE)).show(ui);
                });
            },
        );
    });
    fixture.settle();
    let row = fixture.by_label("Plain").expect("the row");
    let shown: Vec<String> = other_runs(&fixture, row.rect, "Plain").into_iter().map(|(text, _)| text).collect();
    let listed = fixture.tree().shortcut_of(row.node).map(str::to_owned);
    assert!(!shown.is_empty() && !shown.iter().any(|text| text == "Twice"), "the shortcut draws translated: {shown:?}");
    assert_eq!(listed.as_deref(), shown.first().map(String::as_str), "the drawn and the listed shortcut are one text");
}

/// A command row's shortcut part is named by its chord spoken, the name its `Kbd` face gives itself, not by the row's
/// command label.
#[trial]
fn a_command_rows_shortcut_part_is_named_by_its_chord_spoken() {
    let save =
        CommandDef::new(CommandRef::new("demo.save"), "Save", Scope::app()).with_default(Binding::parse("Cmd+S").expect("the trial's chord parses"));
    let catalog = AppCatalog::new(vec![save], 1).expect("the trial's catalog is valid");
    let mut fixture = Fixture::new(|ui| {
        Menu::inline("m").show(ui, |ui, _| {
            MenuItem::command(CommandRef::new("demo.save")).show(ui);
        });
    });
    fixture.os(Os::Linux).commands(CommandInput::new().catalog(catalog));
    fixture.settle();
    let row = fixture.by_label("Save").expect("the row is named by its command");
    let shortcut = fixture.by_label("Ctrl+S").expect("a node is named by the row's chord spoken");
    assert!(row.rect.contains(shortcut.rect.center()), "the chord's node is the row's shortcut part: {:?} in {:?}", shortcut.rect, row.rect);
    assert_ne!(shortcut.node, row.node, "the chord names the shortcut part's sub-node, not the row");
}

/// A command row shows an `&` in its command's label as written, names itself with it and takes no letter from it;
/// a label the row was given, a command row's included, still marks its letter with `&`.
#[trial]
fn a_command_rows_label_shows_its_ampersand_and_marks_no_letter() {
    let commands = [("demo.mirrorCut", "Mirror & Cut Tool"), ("demo.notes", "R&D Notes"), ("demo.bound", "Bend & Bind")];
    let defs = commands.iter().map(|(id, label)| CommandDef::new(CommandRef::new(*id), *label, Scope::app())).collect();
    let catalog = AppCatalog::new(defs, 1).expect("the trial's catalog is valid");
    let mut fixture = Fixture::new(move |ui| {
        Menu::inline("m").show(ui, |ui, _| {
            MenuItem::command(CommandRef::new("demo.mirrorCut")).show(ui);
            MenuItem::command(CommandRef::new("demo.notes")).show(ui);
            let unlabeled = MenuItem::new(craft_ui::runtime::env::Label::Empty);
            craft_ui::contract::Props::command(unlabeled, CommandRef::new("demo.bound")).show(ui);
            MenuItem::new("Own Ro&w").show(ui);
            MenuItem::command(CommandRef::new("demo.notes")).label("Gi&ven Name").id_salt("given").show(ui);
        });
    });
    // A Mac menu has no letters.
    fixture.os(Os::Linux).commands(CommandInput::new().catalog(catalog));
    fixture.settle();
    for (_, label) in commands {
        assert!(run(&fixture, label).is_some(), "the row paints {label:?} as written: {:?}", fixture.texts());
        assert!(fixture.by_label(label).is_some(), "and is named {label:?}");
    }
    let notes = fixture.by_label("R&D Notes").expect("the row is named by its command's label");
    assert_eq!(fixture.tree().access_key_of(notes.node), Some('R'), "the label's `&` marks no letter: the row takes its first");
    for (label, letter) in [("Own Row", 'W'), ("Given Name", 'V')] {
        let row = fixture.by_label(label).unwrap_or_else(|| panic!("a label the row was given drops its marker: {label:?}"));
        assert_eq!(fixture.tree().access_key_of(row.node), Some(letter), "{label:?} takes the letter it marks");
        assert!(run(&fixture, label).is_some(), "{label:?} paints without its marker");
    }
}

/// A row given a name from data ("Noise & Tone") shows its `&`: an `&` before a space marks no letter and is not
/// dropped, while `&` before a letter still marks it.
#[trial]
fn an_ampersand_before_a_space_shows_as_written() {
    let mut fixture = Fixture::new(|ui| {
        Menu::inline("m").show(ui, |ui, _| {
            MenuItem::new("Noise & Tone").show(ui);
            MenuItem::new("&Bass").show(ui);
        });
    });
    fixture.os(Os::Linux);
    fixture.settle();
    assert!(run(&fixture, "Noise & Tone").is_some(), "the row paints its `&`: {:?}", fixture.texts());
    assert!(fixture.by_label("Noise & Tone").is_some(), "and is named with it");
    let bass = fixture.by_label("Bass").expect("a marker before a letter is dropped");
    assert_eq!(fixture.tree().access_key_of(bass.node), Some('B'), "and marks its letter");
}

#[trial]
fn a_detail_shows_as_a_second_line_under_the_label() {
    let mut fixture = Fixture::new(|ui| {
        Menu::inline("Paper").show(ui, |ui, _| {
            MenuItem::new("Letter").show(ui);
            MenuItem::new("A4").detail("210 × 297 mm").show(ui);
        });
    });
    fixture.settle();
    let plain = fixture.by_label("Letter").expect("the plain row").rect;
    let detailed = fixture.by_label("A4").expect("the row with a detail").rect;
    assert!(detailed.height() > plain.height(), "the row with a detail is a line taller");
    let text = |wanted: &str| fixture.texts().iter().find(|run| run.text == wanted).map(|run| run.rect).expect("the run is painted");
    let (label, detail) = (text("A4"), text("210 × 297 mm"));
    assert!(detail.min.y >= label.max.y - 0.5, "the detail lies under the label");
    assert!((detail.min.x - label.min.x).abs() < 1.0, "the detail starts where the label starts");
}

/// A detail placed after the label stands on the label's line, after the label and inside the row, and the row is no
/// taller than a plain one: LoopCraft's Recent rows (file, then folder).
#[trial]
fn a_detail_after_the_label_stays_on_its_line() {
    use craft_ui::menu::MenuDetailPlace;
    let mut fixture = Fixture::new(|ui| {
        Menu::inline("Recent").show(ui, |ui, _| {
            MenuItem::new("Clear list").show(ui);
            MenuItem::new("Drum machine.loop").detail("~/Music/Sketches").detail_place(MenuDetailPlace::After).show(ui);
        });
    });
    fixture.settle();
    let plain = fixture.by_label("Clear list").expect("the plain row").rect;
    let row = fixture.by_label("Drum machine.loop").expect("the row with a detail").rect;
    assert!(row.height() <= plain.height() + 0.5, "the row is one line high");
    let text = |wanted: &str| fixture.texts().iter().find(|run| run.text == wanted).map(|run| run.rect).expect("the run is painted");
    let (label, detail) = (text("Drum machine.loop"), text("~/Music/Sketches"));
    assert!(detail.min.x > label.max.x, "the detail follows the label");
    assert!(detail.center().y > label.min.y && detail.center().y < label.max.y, "on the label's line");
    assert!(row.contains_rect(detail), "inside the row");
}

#[trial]
fn a_row_shows_its_tooltip_when_the_pointer_rests_on_it_in_an_open_menu() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Edit").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Undo").tooltip("Take back the last change".to_owned()).show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let row = fixture.by_label("Undo").expect("the menu is open").center();
    fixture.frame(vec![pointer::moved(row)]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Take back the last change"), "the row's tooltip shows");
}

#[trial]
fn a_disabled_row_shows_its_tooltip_beside_the_row_clear_of_the_row_under_it() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Color Effects").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Find Nearest Swatch").tooltip("Nothing selected".to_owned()).enabled(false).show(ui);
            MenuItem::new("Create Swatch Legend").show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let row = fixture.by_label("Find Nearest Swatch").expect("the menu is open").rect;
    let next = fixture.by_label("Create Swatch Legend").expect("the row under it").rect;
    fixture.frame(vec![pointer::moved(row.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let tip = tip_card(&fixture, "Nothing selected");
    assert!(!tip.intersects(next), "the tooltip {tip:?} covers none of the row under it {next:?}");
    assert!(tip.min.x >= row.max.x - 0.5, "the tooltip {tip:?} stands beside the row {row:?}");
}

#[trial]
fn a_row_of_a_menu_as_wide_as_its_window_shows_its_tooltip_whole_and_clear_of_the_row_under_it() {
    const LABEL: &str = "Find the Nearest Swatch of the Fill and the Stroke of Every Object";
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Color Effects").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Recolor Artwork").show(ui);
            MenuItem::new(LABEL).tooltip("Nothing selected".to_owned()).enabled(false).show(ui);
            MenuItem::new("Create Swatch Legend").show(ui);
        });
    });
    fixture.window(egui::vec2(460.0, 300.0));
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let row = fixture.by_label(LABEL).expect("the menu is open").rect;
    assert!(row.width() > 380.0, "the row {row:?} leaves little room beside it");
    let next = fixture.by_label("Create Swatch Legend").expect("the row under it").rect;
    fixture.frame(vec![pointer::moved(row.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let text = run(&fixture, "Nothing selected").expect("the disabled row's tooltip shows");
    let tip = tip_card(&fixture, "Nothing selected");
    assert!(text.height() < row.height(), "the tooltip text {text:?} takes one line");
    assert!(!tip.intersects(next), "the tooltip {tip:?} covers none of the row under it {next:?}");
}

#[trial]
fn an_icon_tooltip_stays_outside_the_other_icons_in_its_menu_row() {
    let mut fixture = Fixture::new(|ui| {
        let icons = [
            MenuIcon::new(craft_behavior::IconId::new("align_edge_left"), "Align Left Edges"),
            MenuIcon::new(craft_behavior::IconId::new("align_edge_right"), "Align Right Edges"),
        ];
        let opener = Button::new("Open").show(ui);
        Menu::new("Arrange").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuIconRow::new("Align", &icons).show(ui);
            MenuItem::new("Ungroup").show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let left = fixture.by_label("Align Left Edges").expect("the first icon").rect;
    let right = fixture.by_label("Align Right Edges").expect("the second icon").rect;
    fixture.frame(vec![pointer::moved(left.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let tip = tip_card(&fixture, "Align Left Edges");
    assert!(!tip.intersects(right), "the tooltip {tip:?} covers the next icon {right:?}");
}

#[trial]
fn a_tall_tooltip_of_a_wide_first_menu_row_stays_clear_of_following_rows() {
    const LABEL: &str = "Find the Nearest Swatch of the Fill and the Stroke of Every Object";
    const TIP: &str = "Nothing selected\nSelect an object\nUse its fill\nOr use its stroke\nThen try again";
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Color Effects").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new(LABEL).tooltip(TIP.to_owned()).enabled(false).show(ui);
            MenuItem::new("Create Swatch Legend").show(ui);
        });
    });
    fixture.window(egui::vec2(460.0, 300.0));
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let row = fixture.by_label(LABEL).expect("the first row").rect;
    let next = fixture.by_label("Create Swatch Legend").expect("the following row").rect;
    fixture.frame(vec![pointer::moved(row.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    for _ in 0..3 {
        let card = tip_card(&fixture, TIP);
        assert!(!card.intersects(next), "the tooltip card {card:?} covers the following row {next:?}");
        fixture.frame(Vec::new());
        fixture.settle();
    }
}

#[trial]
fn a_letter_no_row_takes_while_a_menu_is_open_does_not_reach_the_text_field_under_it() {
    let text = std::rc::Rc::new(std::cell::RefCell::new("hello".to_owned()));
    let held = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.borrow_mut();
        let field = craft_ui::text::TextField::new("Name", craft_ui::contract::Bind::bound(&mut *value)).own_context_menu().show(ui);
        Menu::context("Field menu", &field.response).show(ui, |ui, _| {
            MenuItem::new("Copy").show(ui);
            MenuItem::new("Paste").show(ui);
        });
    });
    fixture.settle();
    let at = fixture.by_label("Name").expect("the field").center();
    fixture.click_at(at);
    fixture.settle();
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    assert!(fixture.by_label("Copy").is_some(), "the context menu is open over the field");
    fixture.type_text("q");
    fixture.settle();
    assert_eq!(*text.borrow(), "hello", "the letter does not reach the field");
}

/// A radio row that is not the choice shows an empty ring in its mark column, so the choices read as a group; the
/// chosen one shows the dot.
#[trial]
fn an_unchosen_radio_row_shows_an_empty_ring() {
    let mut fixture = Fixture::new(|ui| {
        Menu::inline("Zoom").show(ui, |ui, _| {
            MenuItem::new("Fit").radio_mark(false).show(ui);
        });
    });
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let ring = shapes.iter().any(|shape| match shape {
        egui::Shape::Circle(circle) => circle.stroke.width > 0.0 && circle.fill == egui::Color32::TRANSPARENT,
        _ => false,
    });
    assert!(ring, "an unchosen radio row paints a ring");
}

/// The fills painted as rects inside `row`, a row's highlight among them.
fn fills_in(shapes: &[egui::Shape], row: egui::Rect) -> Vec<egui::Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 && row.expand(0.5).contains_rect(rect.rect) && rect.rect.height() > row.height() / 2.0 => {
                Some(rect.fill)
            }
            _ => None,
        })
        .collect()
}

/// A menu highlight switches rows in the frame that moves the pointer onto the next row
/// itself: the row it reaches paints the full highlight and the row it left none, with no time passing in between, so the
/// highlight never trails the pointer (photocraft#15477).
#[trial]
fn the_menu_highlight_moves_to_the_next_row_in_the_frame_the_pointer_reaches_it() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Edit").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Undo").show(ui);
            MenuItem::new("Redo").show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let (undo, redo) = (fixture.by_label("Undo").expect("the menu is open").rect, fixture.by_label("Redo").expect("the second row").rect);
    fixture.frame(vec![pointer::moved(undo.center())]);
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let [lit] = fills_in(&shapes, undo)[..] else { panic!("the row under the pointer paints one highlight: {:?}", fills_in(&shapes, undo)) };
    assert!(fills_in(&shapes, redo).is_empty(), "the other row paints no highlight");
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(redo.center())]);
    assert_eq!(fills_in(&shapes, redo), [lit], "the row the pointer reached paints the full highlight at once");
    assert!(fills_in(&shapes, undo).is_empty(), "the row the pointer left paints no highlight at once: {:?}", fills_in(&shapes, undo));
}

/// The fill of an open menu's row under the pointer, with `highlight` set at the root or the default.
fn lit_fill(highlight: Option<CommandHighlight>) -> egui::Color32 {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                if let Some(highlight) = highlight {
                    overrides.values.set(highlight);
                }
            },
            |ui| {
                let opener = Button::new("Open").show(ui);
                Menu::new("Edit").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    MenuItem::new("Undo").show(ui);
                    MenuItem::new("Redo").show(ui);
                });
            },
        );
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let undo = fixture.by_label("Undo").expect("the menu is open").rect;
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(undo.center())]);
    let [lit] = fills_in(&shapes, undo)[..] else { panic!("the row under the pointer paints one highlight: {:?}", fills_in(&shapes, undo)) };
    lit
}

/// An app that sets `CommandHighlight::Hover` at its root gets a highlight other than the default accent on the row
/// under the pointer, and the menu still shows which row is active.
#[trial]
fn a_root_command_highlight_changes_the_active_rows_fill() {
    assert_eq!(lit_fill(Some(CommandHighlight::Accent)), lit_fill(None), "the accent is the default");
    assert_ne!(lit_fill(Some(CommandHighlight::Hover)), lit_fill(None), "the hover highlight is not the accent");
}

/// An open value menu of "Fit" and the current "100%" under the value mark `mark`: the fixture, and each row's rect.
fn value_menu(mark: ValueMark) -> (Fixture, Rect, Rect) {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(mark);
            },
            |ui| {
                let entries = [Entry::new(0u8, "Fit"), Entry::new(1u8, "100%").checked(true)];
                let opener = Button::new("Zoom").show(ui);
                let _ = Menu::new("Zoom").values().opened_by(&opener, Trigger::Click).pick(ui, &entries);
            },
        );
    });
    fixture.settle();
    let opener = fixture.by_label("Zoom").expect("the opener");
    fixture.click(&opener).settle();
    let fit = fixture.by_label("Fit").expect("the menu is open").rect;
    let current = fixture.by_label("100%").expect("the current row").rect;
    (fixture, fit, current)
}

/// Whether `shapes` paint a circle: a radio row's ring or dot.
fn paints_circle(shapes: &[egui::Shape]) -> bool {
    shapes.iter().any(|shape| matches!(shape, egui::Shape::Circle(_)))
}

/// A value menu under `ValueMark::Fill` marks its current row with a fill and draws no radio circles; the default
/// keeps the radio rows, with no fill on the current row.
#[trial]
fn a_filled_value_menu_fills_the_current_row_and_draws_no_radio_marks() {
    let (mut fixture, _, current) = value_menu(ValueMark::Radio);
    let shapes = fixture.frame_shapes();
    assert!(paints_circle(&shapes), "the default value menu paints radio marks");
    assert!(fills_in(&shapes, current).is_empty(), "the default value menu paints no fill on its current row");

    let (mut fixture, fit, current) = value_menu(ValueMark::Fill);
    for (name, selected) in [("Fit", false), ("100%", true)] {
        let row = fixture.by_label(name).expect("value row");
        assert_eq!(fixture.tree().role_of(row.node), Some(craft_ui::contract::Role::MENU_ITEM_RADIO));
        assert_eq!(fixture.tree().toggled_of(row.node), Some(craft_behavior::Mixed::Same(selected)));
    }
    let shapes = fixture.frame_shapes();
    assert!(!paints_circle(&shapes), "a filled value menu paints no radio marks");
    assert_eq!(fills_in(&shapes, current).len(), 1, "the current row paints the selection fill");
    assert!(fills_in(&shapes, fit).is_empty(), "another row paints no fill");
}

/// A button whose menu is open shows it: it paints the pressed plate while the menu shows, with the pointer away, and
/// none once the menu has closed.
#[trial]
fn a_button_shows_open_while_the_menu_it_opened_shows() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Effects").show(ui);
        Menu::new("Effects").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Glow").show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Effects").expect("the opener").rect;
    let away = opener.right_bottom() + egui::vec2(200.0, 200.0);
    let rest = fills_in(&fixture.frame_shapes_with(vec![pointer::moved(away)]), opener);
    fixture.click_at(opener.center()).settle();
    fixture.frame(vec![pointer::moved(fixture.by_label("Glow").expect("the menu is open").rect.center())]);
    fixture.settle();
    let open = fills_in(&fixture.frame_shapes(), opener);
    assert!(open.len() > rest.len(), "the opener paints a plate while its menu is open: {open:?} against {rest:?}");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    let closed = fills_in(&fixture.frame_shapes_with(vec![pointer::moved(away)]), opener);
    assert_eq!(closed, rest, "the plate goes with the menu");
}

/// A label long enough that a menu of it is wider than a popup's least width, so a sample column shows in the width.
const LONG: &str = "Neue Grotesk Display Condensed Extra Light Italic";

/// An open "Font family" menu of a long-labelled row and a short one, with a wide and a narrow sample when `samples`:
/// the fixture and where the samples were painted.
fn font_family(samples: bool) -> (Fixture, Cells) {
    let cells = Cells::default();
    let painted = cells.clone();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Font family").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            for (key, label, wide) in [(1_u64, LONG, 12_u16), (2, "Mono", 6)] {
                let mut row = MenuItem::new(label);
                if samples {
                    let painted = painted.clone();
                    row = row.sample(
                        ThumbAspect::new(wide, 1),
                        FacePaint::new(key, move |_, rect| {
                            painted.lock().unwrap().insert(key, rect);
                        }),
                    );
                }
                row.show(ui);
            }
        });
    });
    // A window's room, so the long row shows unelided beside its sample.
    fixture.in_room(Room::Window).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    (fixture, cells)
}

/// A font menu's samples sit in one column after the labels: the narrower sample starts where the wider one does,
/// and the column widens the menu by the widest sample once. A menu without samples reserves no column.
#[trial]
fn a_level_with_samples_shares_one_sample_column_and_a_level_without_has_none() {
    let (sampled, cells) = font_family(true);
    let cells = cells.lock().unwrap().clone();
    let (wide, narrow) = (cells[&1], cells[&2]);
    assert!(wide.width() > narrow.width(), "the aspect sets a sample's width");
    assert!((wide.height() - narrow.height()).abs() < 0.5, "every sample is as high as its row's text line");
    assert!((wide.min.x - narrow.min.x).abs() < 0.5, "the narrower sample starts where the wider one does: one column");
    let row = |fixture: &Fixture, label: &str| fixture.by_label(label).expect("the menu is open").rect;
    assert!(row(&sampled, "Mono").expand(0.5).contains_rect(narrow), "the sample lies inside its row");
    let label = |text: &str| sampled.texts().iter().find(|run| run.text == text).map(|run| run.rect).expect("the label is painted");
    assert!(label(LONG).max.x <= wide.min.x + 0.5, "the long label ends before the column");

    let (plain, none) = font_family(false);
    assert!(none.lock().unwrap().is_empty(), "a level without samples paints none");
    let grown = row(&sampled, "Mono").width() - row(&plain, "Mono").width();
    assert!(grown >= wide.width() && grown < wide.width() + narrow.width(), "the column is the widest sample and its gap, once: {grown}");
}

#[trial]
fn the_open_submenu_parent_keeps_the_accent_when_the_pointer_enters_its_child() {
    for scale in [1.0, 1.25, 1.5] {
        let parent_state = Rc::new(Cell::new((false, false)));
        let observed = Rc::clone(&parent_state);
        let mut fixture = Fixture::new(move |ui| {
            let opener = Button::new("Open").show(ui);
            Menu::new("Filter").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                MenuItem::new("Liquify").show(ui);
                let blur = Menu::submenu_row(ui, "Blur", |ui, _| {
                    for label in ["Average", "Gaussian Blur", "Motion Blur", "Shape Blur", "Smart Blur"] {
                        MenuItem::new(label).show(ui);
                    }
                });
                observed.set((blur.active, blur.submenu_open));
                Menu::submenu_row(ui, "Distort", |ui, _| {
                    MenuItem::new("Wave").show(ui);
                });
            });
        });
        fixture.os(Os::Windows).room(egui::vec2(660.0, 460.0)).scale(Scale::new(scale)).motion(MotionMode::Off).settle();
        let opener = fixture.by_label("Open").expect("the opener");
        fixture.click(&opener).settle();
        let plain = fixture.by_label("Liquify").expect("the plain row").rect;
        let parent = fixture.by_label("Blur").expect("the submenu row").rect;
        let sibling = fixture.by_label("Distort").expect("the sibling submenu row").rect;

        let shapes = fixture.frame_shapes_with(vec![pointer::moved(plain.center())]);
        let accent = fills_in(&shapes, plain);
        assert_eq!(accent.len(), 1, "the plain row paints one highlight at {scale}×");

        let shapes = fixture.frame_shapes_with(vec![pointer::moved(parent.center())]);
        assert_eq!(fills_in(&shapes, parent), accent, "the submenu row immediately uses the same highlight at {scale}×");
        assert_eq!(parent_state.get(), (true, true), "the parent is active and open while hovered");
        let child = fixture.by_label("Average").expect("the submenu opens on hover").rect;

        fixture.frame(vec![pointer::moved(parent.center())]);
        let crossing = egui::pos2(sibling.max.x - 2.0, sibling.center().y);
        let shapes = fixture.frame_shapes_with(vec![pointer::moved(crossing)]);
        assert_eq!(fills_in(&shapes, sibling), accent, "the crossed sibling highlights immediately at {scale}×");
        assert_ne!(fills_in(&shapes, parent), accent, "while aiming through a sibling, the parent keeps its subdued tint");
        assert!(fixture.by_label("Average").is_some() && fixture.by_label("Wave").is_none(), "aim still holds the original submenu open");

        let shapes = fixture.frame_shapes_with(vec![pointer::moved(child.center())]);
        assert_eq!(fills_in(&shapes, child), accent, "the child row immediately uses the same highlight at {scale}×");
        assert_eq!(parent_state.get(), (false, true), "the parent remains open with the active row now in its submenu");
        assert_eq!(fills_in(&shapes, parent), accent, "the parent keeps its accent while its child is active at {scale}×");
    }
}

/// A menu row stands `size.row.menu` high (VectorCraft's 29-point rows), and an app that sets only the control height
/// keeps its rows a control high.
#[trial]
fn a_menu_row_stands_a_menu_row_high() {
    let row = |overrides: &[(&str, f32)]| {
        let mut sizes = craft_theme::AppSizes::default();
        for (path, value) in overrides {
            sizes.all.insert((*path).to_owned(), craft_theme::SizeValue::Number(*value));
        }
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = Arc::new(sizes);
        let mut fixture = Fixture::new(|ui| {
            Menu::inline("File").show(ui, |ui, _| {
                MenuItem::new("Open").show(ui);
                MenuItem::new("Save").show(ui);
            });
        });
        fixture.root(root).settle();
        fixture.by_label("Save").expect("the row is shown").rect.height()
    };
    let (standard, menu, control) = (row(&[]), row(&[("size.row.menu", 44.0)]), row(&[("size.control.md", 44.0)]));
    assert!(menu > standard + 10.0, "a taller menu row raises the row: {standard} then {menu}");
    assert!((control - menu).abs() < 0.5, "a row follows the control height when the app sets no menu row: {control} and {menu}");
}

/// The pointer resting on a disabled row closes the submenu another row opened, as it does on an enabled row (#4136).
#[trial]
fn resting_on_a_disabled_row_closes_another_rows_open_submenu() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Edit").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            Menu::submenu_row(ui, "Transform", |ui, _| {
                MenuItem::new("Rotate").show(ui);
            });
            MenuItem::new("Paste Special").enabled(false).show(ui);
        });
    });
    fixture.os(Os::Windows).room(egui::vec2(660.0, 460.0)).motion(MotionMode::Off).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let parent = fixture.by_label("Transform").expect("the submenu row").rect;
    let disabled = fixture.by_label("Paste Special").expect("the disabled row").rect;

    fixture.frame(vec![pointer::moved(parent.center())]);
    fixture.settle();
    assert!(fixture.by_label("Rotate").is_some(), "resting on the submenu row opens its submenu");

    fixture.frame(vec![pointer::moved(disabled.center())]);
    fixture.settle();
    assert!(fixture.by_label("Rotate").is_none(), "resting on the disabled row closes the submenu");
}

#[trial]
fn resting_on_a_disabled_submenu_row_closes_another_rows_open_submenu() {
    let mut fixture = Fixture::new(|ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("Edit").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            Menu::submenu_row(ui, "Transform", |ui, _| {
                MenuItem::new("Rotate").show(ui);
            });
            Menu::submenu_row_enabled(ui, "Arrange", false, |ui, _| {
                MenuItem::new("Bring Forward").show(ui);
            });
        });
    });
    fixture.os(Os::Windows).room(egui::vec2(660.0, 460.0)).motion(MotionMode::Off).settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let parent = fixture.by_label("Transform").expect("the submenu row").rect;
    let disabled = fixture.by_label("Arrange").expect("the disabled submenu row").rect;

    fixture.frame(vec![pointer::moved(parent.center())]);
    fixture.settle();
    assert!(fixture.by_label("Rotate").is_some(), "resting on the submenu row opens its submenu");

    fixture.frame(vec![pointer::moved(disabled.center())]);
    fixture.settle();
    assert!(fixture.by_label("Rotate").is_none(), "resting on the disabled submenu row closes the other submenu");
    assert!(fixture.by_label("Bring Forward").is_none(), "the disabled submenu row opens nothing");
}

/// The stroke inside `row` that is a flat two-point line: the mixed dash, when the row paints one. Its left edge
/// stays in the row's mark column, before the label.
fn dash_in(shapes: &[egui::Shape], row: Rect) -> Option<Rect> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Path(path) if !path.closed && path.points.len() == 2 && path.points[0].y == path.points[1].y => {
            let dash = Rect::from_two_pos(path.points[0], path.points[1]).expand(path.stroke.width / 2.0);
            (row.contains_rect(dash) && dash.min.x - row.min.x < 40.0).then_some(dash)
        }
        _ => None,
    })
}

/// A mixed row paints the framework's mixed dash in its mark column and reports the mixed state, where a checked
/// row paints the tick and reports On: checked, but not in use.
#[trial]
fn a_mixed_menu_row_paints_the_dash_and_reports_mixed() {
    use craft_behavior::Mixed;
    use craft_ui::testing::access::NodeKey;
    let ids = Rc::new(Cell::new((egui::Id::NULL, egui::Id::NULL)));
    let seen = ids.clone();
    let mut fixture = Fixture::new(move |ui| {
        Menu::inline("View").show(ui, |ui, _| {
            let mixed = MenuItem::new("Snap").check(true).mixed().show(ui).response.id;
            let on = MenuItem::new("Rulers").check(true).show(ui).response.id;
            seen.set((mixed, on));
        });
    });
    fixture.settle();
    let (mixed, on) = ids.get();
    let tree = fixture.tree();
    assert_eq!(tree.toggled_of(NodeKey::of(mixed)), Some(Mixed::Mixed), "the mixed row reports the mixed state");
    assert_eq!(tree.toggled_of(NodeKey::of(on)), Some(Mixed::Same(true)), "a checked row still reports checked");
    let shapes = fixture.frame_shapes();
    let (snap, rulers) = (fixture.by_label("Snap").expect("the mixed row").rect, fixture.by_label("Rulers").expect("the checked row").rect);
    let dash = dash_in(&shapes, snap).expect("the mixed row paints the dash in its mark column");
    assert!(dash.width() >= 4.0 && dash.height() <= 4.0, "the mark is a dash, not a tick: {dash:?}");
    assert!(dash_in(&shapes, rulers).is_none(), "the checked row paints no dash");
}

/// The mark decides what the row says: a row given both a radio mark and the mixed mark paints the radio, so it
/// reports checked rather than mixed. `flags` follows the mark it actually paints.
#[trial]
fn a_radio_mark_wins_over_the_mixed_mark_in_look_and_state() {
    use craft_behavior::Mixed;
    use craft_ui::testing::access::NodeKey;
    let ids = Rc::new(Cell::new((egui::Id::NULL, egui::Id::NULL)));
    let seen = ids.clone();
    let mut fixture = Fixture::new(move |ui| {
        Menu::inline("View").show(ui, |ui, _| {
            let both = MenuItem::new("Snap").radio_mark(true).mixed().show(ui).response.id;
            let dashed = MenuItem::new("Rulers").mixed().show(ui).response.id;
            seen.set((both, dashed));
        });
    });
    fixture.settle();
    let (both, dashed) = ids.get();
    let tree = fixture.tree();
    assert_eq!(tree.toggled_of(NodeKey::of(both)), Some(Mixed::Same(true)), "the row showing the radio reports checked");
    assert_eq!(tree.toggled_of(NodeKey::of(dashed)), Some(Mixed::Mixed), "a mixed row on its own still reports mixed");
    let shapes = fixture.frame_shapes();
    let (snap, rulers) = (fixture.by_label("Snap").expect("the row with both marks").rect, fixture.by_label("Rulers").expect("the mixed row").rect);
    assert!(dash_in(&shapes, snap).is_none(), "the radio mark wins the mark column, so no dash is painted");
    assert!(dash_in(&shapes, rulers).is_some(), "the mixed row on its own paints the dash");
}

/// The flags a row reports, straight from `flags`: Mixed is set and Checked cleared for a mixed row, even one whose
/// props say checked, and a row whose radio mark won says Checked with no Mixed. The a11y emit maps Mixed first, so
/// only these flags pin the clearing.
#[trial]
fn a_mixed_row_flags_mixed_and_clears_checked() {
    use craft_ui::contract::Component as _;
    use craft_ui::style::Flags;
    let mixed = MenuItem::new("Snap").check(true).mixed().flags();
    assert!(mixed.contains(Flags::MIXED), "the mixed row sets Mixed");
    assert!(!mixed.contains(Flags::CHECKED), "the mixed row clears Checked, as its mark is the dash");
    let on = MenuItem::new("Rulers").check(true).flags();
    assert!(on.contains(Flags::CHECKED) && !on.contains(Flags::MIXED), "a checked row says Checked and nothing else");
    let radio = MenuItem::new("Fit").radio_mark(true).mixed().flags();
    assert!(radio.contains(Flags::CHECKED) && !radio.contains(Flags::MIXED), "the row showing the radio says Checked, not Mixed");
    let plain = MenuItem::new("Show Grid").flags();
    assert!(!plain.intersects(Flags::CHECKED | Flags::MIXED), "a plain row says neither");
}

/// The texts painted beside a row's label: the shortcut a row shows.
fn beside(fixture: &Fixture, label: &str) -> Vec<String> {
    let row = fixture.by_label(label).unwrap_or_else(|| panic!("the row {label} shows")).rect;
    other_runs(fixture, row, label).into_iter().map(|(text, _)| text).collect()
}

/// The shortcut texts the rows show under the root value `shortcuts`: Copy of a menu a right click on "Target" opens,
/// Paste of its submenu, and Cut of a menu a click on "Tools" opens.
fn shown_shortcuts(shortcuts: ContextMenuShortcuts) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(shortcuts);
            },
            |ui| {
                ui.horizontal(|ui| {
                    let target = Button::new("Target").show(ui);
                    Menu::context("Edit", &target).show(ui, |ui, _| {
                        MenuItem::new("Copy").shortcut("Ctrl+C").show(ui);
                        Menu::submenu_row(ui, "More", |ui, _| {
                            MenuItem::new("Paste").shortcut("Ctrl+V").show(ui);
                        });
                    });
                    let tools = Button::new("Tools").show(ui);
                    Menu::new("Tools menu").opened_by(&tools, Trigger::Click).show(ui, |ui, _| {
                        MenuItem::new("Cut").shortcut("Ctrl+X").show(ui);
                    });
                });
            },
        );
    });
    fixture.settle();
    let tools = fixture.by_label("Tools").expect("the tools button");
    fixture.click(&tools).settle();
    let in_click = beside(&fixture, "Cut");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    let at = fixture.by_label("Target").expect("the target").center();
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    let in_context = beside(&fixture, "Copy");
    let more = fixture.by_label("More").expect("the submenu row").center();
    fixture.frame(vec![pointer::moved(more)]);
    fixture.advance(1.0);
    fixture.settle();
    let in_submenu = beside(&fixture, "Paste");
    (in_context, in_submenu, in_click)
}

/// An app that hides a context menu's shortcuts (`ContextMenuShortcuts::Hidden`, FilmCraft's) gets none on the rows of
/// a menu a right click opens, nor on its submenu's, while a menu a click opens keeps them; by default all show.
#[trial]
fn hidden_context_menu_shortcuts_leave_a_right_click_menu_without_them_and_keep_a_click_menus() {
    let (context, submenu, click) = shown_shortcuts(ContextMenuShortcuts::Shown);
    assert!(context.iter().any(|text| text == "Ctrl+C"), "by default a context menu row shows its shortcut: {context:?}");
    assert!(submenu.iter().any(|text| text == "Ctrl+V"), "and so does its submenu's: {submenu:?}");
    assert!(click.iter().any(|text| text == "Ctrl+X"), "as a click menu's row does: {click:?}");
    let (context, submenu, click) = shown_shortcuts(ContextMenuShortcuts::Hidden);
    assert!(context.is_empty(), "hidden, a context menu row shows no shortcut: {context:?}");
    assert!(submenu.is_empty(), "nor does its submenu's: {submenu:?}");
    assert!(click.iter().any(|text| text == "Ctrl+X"), "a click menu's row keeps its shortcut: {click:?}");
}

/// The heights of the label "Copy" and its shortcut "Ctrl+C" in an open click menu under the root value `shortcuts`.
fn label_and_shortcut_heights(shortcuts: MenuShortcutType) -> (f32, f32) {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(shortcuts);
            },
            |ui| {
                let opener = Button::new("Edit").show(ui);
                Menu::new("Edit menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    MenuItem::new("Copy").shortcut("Ctrl+C").show(ui);
                });
            },
        );
    });
    fixture.settle();
    let opener = fixture.by_label("Edit").expect("the opener");
    fixture.click(&opener).settle();
    let label = run(&fixture, "Copy").expect("the label");
    let shortcut = run(&fixture, "Ctrl+C").expect("the shortcut");
    (label.height(), shortcut.height())
}

/// By default a menu row's shortcut reads in the smaller caption a `Kbd` takes elsewhere.
#[trial]
fn a_menu_rows_shortcut_reads_smaller_than_its_label_by_default() {
    let (label, shortcut) = label_and_shortcut_heights(MenuShortcutType::Caption);
    assert!(shortcut < label - 0.5, "the shortcut is the smaller caption: label {label}, shortcut {shortcut}");
}

/// Under `MenuShortcutType::Label` (FilmCraft's) a menu row's shortcut reads at its label's size, as a native menu's
/// does.
#[trial]
fn a_label_type_menu_shortcut_and_label_share_one_text_size() {
    let (label, shortcut) = label_and_shortcut_heights(MenuShortcutType::Label);
    assert!((label - shortcut).abs() < 0.5, "one text size: label {label}, shortcut {shortcut}");
}

/// Where the labels "New" (a row naming an icon) and "Rulers" (a checked row) of an open click menu start under the
/// env value `icons`.
fn label_starts<V: EnvValue + Copy>(icons: V) -> (f32, f32) {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(icons);
            },
            |ui| {
                let opener = Button::new("File").show(ui);
                Menu::new("File menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    MenuItem::new("New").icon(craft_behavior::IconId::new("image")).show(ui);
                    MenuItem::new("Rulers").icon(craft_behavior::IconId::new("image")).check(true).show(ui);
                });
            },
        );
    });
    fixture.settle();
    let opener = fixture.by_label("File").expect("the opener");
    fixture.click(&opener).settle();
    let start = |text: &str| run(&fixture, text).unwrap_or_else(|| panic!("the label {text} shows")).left();
    (start("New"), start("Rulers"))
}

/// An app whose menus show no icons (`MenuIcons::Hidden`, FilmCraft's) reserves no icon slot: with a row that has both
/// a check and an icon, the lead column holds two slots while icons show and one, the mark's, while they are hidden, so
/// every row's label starts nearer the menu's edge and the labels still line up after the mark.
#[trial]
fn hidden_menu_icons_drop_the_icon_column_and_keep_the_mark_column() {
    let (new_shown, rulers_shown) = label_starts(MenuIcons::Shown);
    let (new_hidden, rulers_hidden) = label_starts(MenuIcons::Hidden);
    assert!(new_hidden < new_shown, "hidden, the icon column is gone: {new_hidden} against {new_shown}");
    assert!(rulers_hidden < rulers_shown, "and every row's label moves with it: {rulers_hidden} against {rulers_shown}");
    assert!((new_hidden - rulers_hidden).abs() < 0.5, "the labels still line up: {new_hidden} against {rulers_hidden}");
}

/// Larger menu icons (`MenuIconScale`) widen the lead column for the marks and the icons, so every label starts farther
/// from the menu's edge and the labels still line up; at 100 percent the rows are the unscaled ones.
#[trial]
fn a_menus_icon_scale_widens_the_lead_column_and_keeps_the_labels_in_line() {
    let (new, rulers) = label_starts(MenuIconScale::default());
    let (new_large, rulers_large) = label_starts(MenuIconScale::new(150));
    assert_eq!(label_starts(MenuIconScale::new(100)), (new, rulers), "100 percent is the unscaled menu");
    assert!(new_large > new, "the larger icons push the label over: {new_large} against {new}");
    assert!((new_large - rulers_large).abs() < 0.5, "the labels still line up: {new_large} against {rulers_large}");
}

/// A menu icon scale outside 100 to 300 percent becomes the nearer end, so a row's marks never draw at no size.
#[trial]
fn a_menu_icon_scale_stays_within_its_range() {
    assert_eq!(MenuIconScale::new(0), MenuIconScale::new(100));
    assert_eq!(MenuIconScale::new(u16::MAX), MenuIconScale::new(300));
}

/// The texts an open menu with the heading "Add effect" over a row paints under the root value `look`, and the heading's
/// accessible name.
fn heading_texts(look: MenuHeadingLook) -> (bool, bool, bool) {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(look);
            },
            |ui| {
                let opener = Button::new("Effects").show(ui);
                Menu::new("Effects menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    MenuItem::heading("Add effect").show(ui);
                    MenuItem::new("Blur").show(ui);
                });
            },
        );
    });
    fixture.settle();
    let opener = fixture.by_label("Effects").expect("the opener");
    fixture.click(&opener).settle();
    let named = fixture.by_label("Add effect").is_some();
    (run(&fixture, "Add effect").is_some(), run(&fixture, "ADD EFFECT").is_some(), named)
}

/// An app whose menu headings are overlines (`MenuHeadingLook::Overline`, TextureCraft's) paints a heading in capitals
/// and keeps its accessible name as written; by default it reads as written.
#[trial]
fn overline_menu_headings_read_in_capitals_and_keep_their_name() {
    let (written, capitals, _) = heading_texts(MenuHeadingLook::Caption);
    assert!(written && !capitals, "by default the heading reads as written");
    let (written, capitals, named) = heading_texts(MenuHeadingLook::Overline);
    assert!(capitals && !written, "an overline heading reads in capitals");
    assert!(named, "its accessible name stays as written");
}

/// Where the label "Cut" of an open iconless click menu starts, with a check row ("Enable") beside it or a plain one.
fn cut_start(checkable: bool) -> f32 {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(MenuIcons::Hidden);
            },
            |ui| {
                let opener = Button::new("Clip").show(ui);
                Menu::new("Clip menu").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
                    MenuItem::new("Cut").show(ui);
                    let enable = MenuItem::new("Enable");
                    if checkable { enable.check(false) } else { enable }.show(ui);
                });
            },
        );
    });
    fixture.settle();
    let opener = fixture.by_label("Clip").expect("the opener");
    fixture.click(&opener).settle();
    run(&fixture, "Cut").expect("the label Cut shows").left()
}

/// A menu none of whose rows can be checked reserves no mark column: its labels start nearer the menu's edge than
/// beside a check row, unchecked as it may be (FilmCraft's menus only mark the rows that can be checked).
#[trial]
fn a_menu_without_check_rows_reserves_no_mark_column() {
    let (plain, beside_check) = (cut_start(false), cut_start(true));
    assert!(plain < beside_check, "with no check row the label starts nearer the edge: {plain} against {beside_check}");
}

/// A greyed row with a label colour keeps its tint across the row; the pointer resting on it draws the row plain, and the
/// tint returns when the pointer leaves (photocraft#25066).
#[trial]
fn a_greyed_tinted_row_keeps_its_tint_until_the_pointer_rests_on_it() {
    let magenta = craft_theme::Rgba::rgb(0xCC, 0x33, 0xCC);
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Open").show(ui);
        Menu::new("File").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
            MenuItem::new("Revert").enabled(false).tint(magenta).show(ui);
            MenuItem::new("Close Others").enabled(true).tint(magenta).show(ui);
            MenuItem::new("Plain").enabled(false).show(ui);
        });
    });
    fixture.settle();
    let opener = fixture.by_label("Open").expect("the opener");
    fixture.click(&opener).settle();
    let greyed = fixture.by_label("Revert").expect("the greyed row").rect;
    let enabled = fixture.by_label("Close Others").expect("the enabled row").rect;
    let plain = fixture.by_label("Plain").expect("the uncoloured greyed row").rect;
    let away = egui::pos2(greyed.min.x - 400.0, greyed.center().y);
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(away)]);
    let tint = fills_in(&shapes, enabled);
    assert!(!tint.is_empty(), "the enabled coloured row shows its tint");
    assert_eq!(fills_in(&shapes, greyed), tint, "the greyed row shows the same tint as the enabled one");
    assert!(fills_in(&shapes, plain).is_empty(), "a greyed row with no colour stays plain");
    fixture.frame(vec![pointer::moved(greyed.center())]);
    fixture.settle();
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(greyed.center())]);
    assert!(fills_in(&shapes, greyed).is_empty(), "with the pointer on it the greyed row shows neither colour nor highlight");
    fixture.frame(vec![pointer::moved(away)]);
    fixture.settle();
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(away)]);
    assert_eq!(fills_in(&shapes, greyed), tint, "the tint returns when the pointer leaves");
}

/// Where the parts of an iconless menu lie under the root value `gutters`: the row "Cut", its label and its shortcut
/// "Ctrl+X", and the arrow the submenu row "More" paints (the rightmost shape in that row other than text).
fn gutter_parts(gutters: craft_ui::menu::MenuGutters) -> (Rect, Rect, Rect, Rect) {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(gutters);
                overrides.values.set(MenuIcons::Hidden);
            },
            |ui| {
                Menu::inline("File").show(ui, |ui, _| {
                    MenuItem::new("Cut").shortcut("Ctrl+X").show(ui);
                    Menu::submenu_row(ui, "More", |ui, _| {
                        MenuItem::new("Paste").show(ui);
                    });
                });
            },
        );
    });
    fixture.settle();
    let row = fixture.by_label("Cut").expect("the row Cut shows").rect;
    let more = fixture.by_label("More").expect("the submenu row shows").rect;
    let (label, shortcut) = (run(&fixture, "Cut").expect("the label shows"), run(&fixture, "Ctrl+X").expect("the shortcut shows"));
    let label_more = run(&fixture, "More").expect("the submenu label shows");
    let arrow = fixture
        .frame_shapes()
        .iter()
        .filter(|shape| !matches!(shape, egui::Shape::Text(_)))
        .map(egui::Shape::visual_bounding_rect)
        .filter(|bounds| bounds.is_positive() && more.contains_rect(bounds.shrink(0.5)) && bounds.min.x > label_more.max.x)
        .max_by(|a, b| a.max.x.total_cmp(&b.max.x))
        .expect("the submenu row paints its arrow");
    (row, label, shortcut, arrow)
}

/// Under `craft_ui::menu::MenuGutters::Both` (PhotoCraft's) a menu keeps a slot at both ends of its rows, as a classic desktop menu
/// does: a menu with no mark still starts its labels a slot in, its labels start as far in from one edge as its
/// shortcuts end from the other, and a submenu row's arrow sits past the shortcuts instead of in their column.
#[trial]
fn both_menu_gutters_keep_even_edges_and_put_the_arrow_past_the_shortcuts() {
    let (row, label, shortcut, arrow) = gutter_parts(craft_ui::menu::MenuGutters::Both);
    let (start, end) = (label.left() - row.left(), row.right() - shortcut.right());
    assert!((start - end).abs() < 1.0, "the label starts as far in as the shortcut ends: {start} against {end}");
    assert!(arrow.left() >= shortcut.right(), "the arrow sits past the shortcuts: {arrow:?} against {shortcut:?}");
    let (fit_row, fit_label, fit_shortcut, fit_arrow) = gutter_parts(craft_ui::menu::MenuGutters::Fit);
    assert!(label.left() - row.left() > fit_label.left() - fit_row.left(), "a menu with no mark still keeps a start slot");
    assert!(fit_arrow.left() < fit_shortcut.right(), "by default the arrow ends where the shortcuts end: {fit_arrow:?} against {fit_shortcut:?}");
}
