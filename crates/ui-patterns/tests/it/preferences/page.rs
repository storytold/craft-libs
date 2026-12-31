//! `PreferencesPage` over a model with no draft: each edit reaches the model in the pass it lands in. With
//! [`PreferencesLayout::Cards`] the page is one scrolling column of cards: every page is shown at once, short choices
//! are segmented and the search counts its matches.

use craft_behavior::IconId;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Role, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::patterns::preferences::{
    GroupSpec, PageArrangement, PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesPage, PreferencesState,
    PreferencesWindow, PreferencesWords, RowKind, RowSpec,
};
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::runtime::words::CommonWords;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// One page with one check box row. Every `set` is recorded with the index of the pass it ran in. The model implements
/// no `PreferencesDraft`, so nothing can apply or cancel a draft.
#[derive(Default)]
struct Live {
    snap: bool,
    pass: usize,
    sets: Vec<(String, PrefValue, usize)>,
}

impl PreferencesModel for Live {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![PageSpec::new("general", "General", vec![RowSpec::new("general.snap", "Snap to grid", RowKind::Bool(self.snap))])]
    }

    fn set(&mut self, key: &str, value: PrefValue) {
        if let ("general.snap", PrefValue::Bool(on)) = (key, &value) {
            self.snap = *on;
        }
        self.sets.push((key.to_owned(), value, self.pass));
    }

    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

/// Guards the apply-at-once path of an options page: a click on a check box calls `set` once, with the new value, in
/// the pass that received the click, and a second pass of the same frame does not call it again. The page shows none
/// of a window's OK, Cancel or Apply.
#[trial]
fn a_page_edit_reaches_the_model_in_the_same_pass_and_no_draft_method_runs() {
    let live = Rc::new(RefCell::new(Live::default()));
    let footer = Rc::new(RefCell::new(Vec::<String>::new()));
    let rerun = Rc::new(Cell::new(false));
    let (shown, words, twice) = (Rc::clone(&live), Rc::clone(&footer), Rc::clone(&rerun));
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        if twice.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs a second pass");
        }
        let env = Env::of(ui);
        let (common, own) = (env.words::<CommonWords>(), env.words::<PreferencesWords>());
        *words.borrow_mut() = vec![common.ok.as_str().to_owned(), common.cancel.as_str().to_owned(), own.apply.as_str().to_owned()];
        let mut live = shown.borrow_mut();
        live.pass = ui.ctx().current_pass_index();
        PreferencesPage::new(Bind::bound(&mut state)).show(ui, &mut *live);
    });
    fixture.settle();

    let buttons: Vec<String> =
        fixture.by_role(Role::BUTTON).iter().filter_map(|button| fixture.tree().name_of(button.node).map(str::to_owned)).collect();
    assert!(!buttons.is_empty(), "the page shows Reset Section");
    assert!(buttons.iter().all(|name| !footer.borrow().contains(name)), "the page has no OK, Cancel or Apply: {buttons:?}");

    let check = fixture.by_role(Role::CHECK_BOX).into_iter().next().expect("the row shows a check box");
    fixture.frame(vec![moved(check.center())]);
    assert!(live.borrow().sets.is_empty(), "a hover edits nothing");
    rerun.set(true);
    fixture.frame(vec![press(check.center())]);
    fixture.frame(vec![release(check.center())]);
    assert!(fixture.passes() >= 2, "the click's frame ran a second pass");
    rerun.set(false);
    assert_eq!(
        live.borrow().sets,
        vec![("general.snap".to_owned(), PrefValue::Bool(true), 0)],
        "one set, with the new value, in the first pass of the click's frame"
    );
    fixture.settle();
    assert_eq!(live.borrow().sets.len(), 1, "later passes apply nothing again");
    assert!(live.borrow().snap, "the model holds the value");

    let label = fixture.texts().iter().find(|run| run.text == "Snap to grid").expect("the visible checkbox label").rect.center();
    fixture.frame(vec![moved(label), press(label)]);
    fixture.frame(vec![release(label)]);
    assert!(!live.borrow().snap, "clicking the words toggles the setting back");
    assert_eq!(live.borrow().sets.len(), 2, "the label click edits the setting once");
}

/// A page of two titled groups with labels of different lengths, and a host-labelled row that draws its own field.
struct Grouped;

impl PreferencesModel for Grouped {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let text = |key, label| RowSpec::new(key, label, RowKind::Text("v"));
        let mut page = PageSpec::new("general", "General", Vec::new());
        page.groups = vec![
            GroupSpec::new(Some("First"), vec![text("general.a", "Aa"), RowSpec::new("general.host", "Hosted", RowKind::CustomRows)]),
            GroupSpec::new(Some("Second"), vec![text("general.b", "A much longer label")]),
        ];
        vec![page]
    }

    fn set(&mut self, _: &str, _: PrefValue) {}

    fn custom_row(&mut self, ui: &mut Ui, _: &str) -> bool {
        let _ = Field::new("Hosted").show(ui, |ui, _| {
            Text::new("hosted value").show(ui);
        });
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

fn grouped_page() -> Fixture {
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).show(ui, &mut Grouped);
    });
    fixture.settle();
    fixture
}

#[trial]
fn the_rows_of_every_group_of_a_page_share_one_label_column() {
    let fixture = grouped_page();
    let end = |label: &str| {
        let run = fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == label).unwrap_or_else(|| panic!("no label {label}"));
        run.rect.right()
    };
    assert_eq!(end("Aa"), end("A much longer label"), "the labels of both groups end at one x");
}

#[trial]
fn a_host_labelled_custom_row_shows_its_label_once() {
    let fixture = grouped_page();
    let tree = fixture.tree();
    let fields = tree.keys().into_iter().filter(|key| tree.name_of(*key) == Some("Hosted") && tree.role_of(*key) == Some(Role::GROUP)).count();
    assert_eq!(fields, 1, "the host's field is the row's only labelled group");
}

/// A disabled host-labelled row with help: the host draws a button.
struct HelpedRows;

impl PreferencesModel for HelpedRows {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let row = RowSpec::new("general.host", "Hosted", RowKind::CustomRows).help("Drawn with its note").enabled(false);
        vec![PageSpec::new("general", "General", vec![row])]
    }

    fn set(&mut self, _: &str, _: PrefValue) {}

    fn custom_row(&mut self, ui: &mut Ui, _: &str) -> bool {
        Button::new("Hosted button").show(ui);
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

/// The rule's help shows under the rows the host draws, and a disabled rule disables them.
#[trial]
fn a_host_labelled_row_shows_its_rules_help_and_follows_its_enabled_state() {
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).show(ui, &mut HelpedRows);
    });
    fixture.settle();
    let button = fixture.by_label("Hosted button").expect("the host's button");
    let help = fixture.texts().iter().find(|run| run.text == "Drawn with its note").map(|run| run.rect).expect("the help shows");
    assert!(help.top() >= button.rect.bottom(), "the help {help:?} sits under the host's rows {:?}", button.rect);
    assert!(fixture.tree().is_disabled_key(button.node), "the disabled rule disables the host's button");
}

/// Number rows with units: a counted kind, unit text, both, and a float with unit text. Every `set` is recorded.
#[derive(Default)]
struct Counted {
    sets: Vec<(String, PrefValue)>,
}

impl PreferencesModel for Counted {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let rows = vec![
            RowSpec::new("output.size", "Brush size", RowKind::int(24, 1..=64).counting(UnitKind::Pixels)),
            RowSpec::new("output.bitrate", "Bitrate", RowKind::int(6000, 100..=200_000).unit_text("kbps")),
            RowSpec::new("output.delay", "Delay", RowKind::int(250, 0..=2000).counting(UnitKind::Milliseconds).unit_text("msec")),
            RowSpec::new("output.buffer", "Buffer", RowKind::float(1.5, 0.5..=64.0, 1).unit_text("GiB")),
        ];
        vec![PageSpec::new("output", "Output", rows)]
    }

    fn set(&mut self, key: &str, value: PrefValue) {
        self.sets.push((key.to_owned(), value));
    }

    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

/// An integer or number row shows its counted kind's symbol after the field, or its unit text when it counts no kind;
/// the counted kind wins over unit text, and reads the typed text.
#[trial]
fn number_rows_show_their_unit_or_unit_text_after_the_field() {
    let counted = Rc::new(RefCell::new(Counted::default()));
    let shown = Rc::clone(&counted);
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).show(ui, &mut *shown.borrow_mut());
    });
    fixture.room(Vec2::new(1280.0, 800.0)).settle();
    for (label, unit) in [("Brush size", "px"), ("Bitrate", "kbps"), ("Delay", "ms"), ("Buffer", "GiB")] {
        let field = fixture.by_label(label).expect("the number field");
        let painted = fixture
            .texts()
            .iter()
            .filter(|text| text.text == unit && !text.elided && text.clip.contains_rect(text.rect) && field.rect.contains_rect(text.rect))
            .count();
        assert_eq!(painted, 1, "one visible {unit} on {label}");
    }
    assert!(!fixture.texts().iter().any(|text| text.text == "msec"), "the counted kind's symbol wins over unit text");
    let field = fixture.by_label("Delay").expect("the delay field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("120ms").key(Key::Tab, Modifiers::NONE).settle();
    let last = counted.borrow().sets.last().cloned();
    assert_eq!(last, Some(("output.delay".to_owned(), PrefValue::Int(120))), "the counted kind reads the typed text");
}

struct Model {
    side: String,
}

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let sides = vec![Entry::new("left", "Left"), Entry::new("right", "Right")];
        vec![
            PageSpec::new("general", "General", vec![RowSpec::new("side", "Tools side", RowKind::choice(&self.side, sides))])
                .icon(IconId::new("settings")),
            PageSpec::new("canvas", "Canvas", vec![RowSpec::new("snap", "Snap", RowKind::Bool(true))]),
        ]
    }
    fn page_icon(&self, page: &str) -> Option<IconId> {
        (page == "canvas").then(|| IconId::new("grid"))
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        if let PrefValue::Choice(side) = value {
            self.side = side;
        }
    }
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {}
}

fn spacious_preferences() -> Fixture {
    let mut state = PreferencesState::default();
    let mut model = Model { side: "left".into() };
    Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).spacious(true).show(ui, &mut model);
    })
}

#[trial]
fn the_page_icon_survives_a_switch_to_spacious_navigation_with_an_extra_icon() {
    let mut fixture = spacious_preferences();
    let mut row_starts = |width| {
        fixture.room(Vec2::new(width, 640.0)).settle();
        let pages = fixture.by_label("Pages").expect("the page list");
        assert_eq!(fixture.tree().role_of(pages.node), Some(Role::LIST));
        let list = pages.rect;
        let start = |label: &str| {
            fixture.texts().iter().find(|text| text.text == label && list.contains(text.rect.center())).expect("the page name").rect.left()
        };
        (start("General"), start("Canvas"))
    };
    // The compact list needs room for the rows and the body's minimum dock column.
    let (general, canvas) = row_starts(520.0);
    assert!(general > canvas, "only General has an icon in compact navigation");
    let (general, canvas) = row_starts(960.0);
    assert!((general - canvas).abs() < 1.0, "both rows have an icon in spacious navigation");
}

#[trial]
fn a_spacious_page_uses_the_title_search_instead_of_drawing_a_second_field() {
    let mut state = PreferencesState::default();
    let mut model = Model { side: "left".into() };
    let mut fixture = Fixture::new(move |ui| {
        let dialog = Dialog::new("Settings").collection_body().title_room(275.0).overlay(|overlay| overlay.size(Vec2::new(960.0, 640.0)));
        let _ = dialog.show(ui, |ui, cx| {
            let page = PreferencesPage::new(Bind::bound(&mut state)).spacious(true);
            let page = match Dialog::title_slot(cx, ui) {
                Some(slot) => page.search_in(slot),
                None => page,
            };
            page.show(ui, &mut model);
        });
    });
    fixture.room(Vec2::new(1280.0, 800.0)).settle();
    let search = fixture.by_label("Search settings").expect("the field");
    let close = fixture.by_label("Close").expect("the title row's close button");
    assert!(search.rect.y_range().contains(close.rect.center().y), "the field stays in the title row");
    let tree = fixture.tree();
    let fields: Vec<_> = fixture.by_role(Role::TEXT_INPUT).iter().map(|field| tree.name_of(field.node)).collect();
    assert_eq!(fields, [Some("Search settings")]);
    fixture.click(&search).type_text("snap").settle();
    assert!(fixture.by_label("Snap").is_some() && fixture.by_label("General").is_none(), "the title field filters the page list");
}

#[trial]
fn spacious_search_keeps_focus_as_the_field_moves_in_and_out_of_the_column() {
    let mut fixture = spacious_preferences();
    let wide = Vec2::new(960.0, 640.0);
    fixture.room(wide).settle();
    let search = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&search).type_text("sna").settle();
    fixture.room(Vec2::new(380.0, 640.0)).settle().type_text("px").settle();
    assert!(fixture.by_label("Pages").is_none(), "continued typing in the narrow layout filters out every page");
    fixture.room(wide).settle().key(Key::Backspace, Modifiers::NONE).settle();
    assert!(fixture.by_label("Snap").is_some(), "correcting the query in the wide layout brings Snap back");
}

#[trial]
fn the_focused_spacious_search_drives_the_page_select_after_a_resize() {
    let mut fixture = spacious_preferences();
    let wide = Vec2::new(960.0, 640.0);
    fixture.room(wide).settle();
    let search = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&search).settle();
    for width in [380.0, 240.0] {
        fixture.room(Vec2::new(width, 640.0)).settle();
        let pages = fixture.by_label("Pages").expect("the page selector");
        assert_eq!(fixture.tree().role_of(pages.node), Some(Role::COMBO_BOX));
        assert_eq!(fixture.tree().name_of(fixture.tree().focused_key()), Some("Search settings"));
    }
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(fixture.by_label("Snap").is_some(), "Down in the search field steps to Canvas");
    fixture.room(wide).settle();
    let tree = fixture.tree();
    let canvas = fixture.by_role(Role::LIST_ITEM).into_iter().find(|row| tree.name_of(row.node) == Some("Canvas")).expect("Canvas in the list");
    assert_eq!(tree.selected_of(canvas.node), Some(true));
    assert_eq!(tree.name_of(tree.focused_key()), Some("Search settings"));
}

#[trial]
fn spacious_navigation_rows_fit_the_page_names_in_large_type() {
    let line = 40.0;
    let mut root = craft_ui::runtime::env::RootEnv::default();
    let sizes = std::sync::Arc::make_mut(&mut root.sizes);
    for (key, value) in [("typography.body.size", 32.0), ("typography.body.line_height", line), ("size.row.item", 24.0), ("size.bar.options", 28.0)] {
        sizes.all.insert(key.into(), craft_theme::SizeValue::Number(value));
    }
    let mut fixture = spacious_preferences();
    fixture.root(root).room(Vec2::new(960.0, 640.0)).settle();
    let pages = fixture.by_role(Role::LIST_ITEM);
    assert!(!pages.is_empty() && pages.iter().all(|page| page.rect.height() >= line), "each row must fit a full line of body text");
}

#[trial]
fn spacious_navigation_respects_the_theme_tree_height() {
    let tree = 48.0;
    let mut root = craft_ui::runtime::env::RootEnv::default();
    let sizes = std::sync::Arc::make_mut(&mut root.sizes);
    for (key, value) in [("size.row.tree", tree), ("size.row.item", 24.0), ("size.bar.options", 28.0)] {
        sizes.all.insert(key.into(), craft_theme::SizeValue::Number(value));
    }
    let mut fixture = spacious_preferences();
    fixture.root(root).room(Vec2::new(960.0, 640.0)).settle();
    let pages = fixture.by_role(Role::LIST_ITEM);
    assert!(!pages.is_empty() && pages.iter().all(|page| page.rect.height() >= tree), "the tree height is a minimum even for short labels");
}

#[trial]
fn spacious_search_updates_the_page_and_list_in_the_typing_frame() {
    let mut state = PreferencesState::default();
    let mut model = Model { side: "left".into() };
    let result = Rc::new(RefCell::new((None, Vec::new(), String::new())));
    let observed = result.clone();
    let mut fixture = Fixture::new(move |ui| {
        let output = PreferencesPage::new(Bind::bound(&mut state)).spacious(true).show(ui, &mut model);
        *observed.borrow_mut() = (output.page, output.pages, state.search.clone());
    });
    fixture.room(Vec2::new(960.0, 640.0)).settle();
    let search = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&search).settle();
    assert_eq!(result.borrow().0.as_deref(), Some("general"));
    fixture.type_text("snap");
    let result = result.borrow();
    assert_eq!(result.2, "snap", "typing commits the search in this frame");
    assert_eq!(result.0.as_deref(), Some("canvas"));
    assert_eq!(result.1, ["canvas"]);
    assert!(fixture.by_label("Snap").is_some() && fixture.by_label("General").is_none());
}

/// Filtering to no matches must not move the navigation's search out of its scope: typing and
/// correcting the query without a second click should still bring the matching page back.
#[trial]
fn spacious_search_keeps_focus_when_the_last_page_disappears() {
    let mut fixture = spacious_preferences();
    fixture.room(egui::vec2(960.0, 640.0)).settle();
    let search = fixture.by_label("Search settings").expect("the search field");
    let list = fixture.by_label("Pages").expect("the page list");
    let choice = fixture.by_role(Role::COMBO_BOX).into_iter().next().expect("the General page");
    assert!(search.rect.bottom() <= list.rect.top() && search.rect.right() < choice.rect.left());
    fixture.click(&search).type_text("snapx").settle();
    assert!(fixture.by_label("Pages").is_none());
    fixture.key(Key::Backspace, Modifiers::NONE).settle();
    let snap = fixture.by_role(Role::CHECK_BOX).into_iter().next().expect("Snap on the Canvas page");
    assert!(snap.rect.left() > search.rect.right());
}

/// A window of cards ([`PreferencesLayout::Cards`]) over two pages.
fn fixture() -> Fixture {
    let mut model = Model { side: "left".into() };
    let mut state = PreferencesState::default();
    Fixture::new(move |ui| {
        let _ = PreferencesWindow::new(Bind::bound(&mut state)).layout(PreferencesLayout::Cards).embedded().show(ui, &mut model);
    })
}

#[trial]
fn every_page_is_a_card_on_one_scrolling_page() {
    let mut fixture = fixture();
    fixture.room(egui::vec2(700.0, 900.0)).settle();
    assert!(fixture.by_label("General").is_some() && fixture.by_label("Canvas").is_some(), "both cards show at once");
    let column = fixture.by_label("Settings").expect("the cards column");
    let first = fixture.by_label("General").expect("the first card");
    assert_eq!(first.rect.top(), column.rect.top(), "the reveal marker takes no gap above the first card");
}

/// Two cards of twenty check boxes each, so the second card starts below a short window.
struct Tall(Vec<(String, String)>, Vec<(String, String)>);

impl Tall {
    fn new() -> Self {
        let rows = |page: &str| (1..=20).map(|n| (format!("{page}.{n}"), format!("{page} row {n}"))).collect();
        Tall(rows("First"), rows("Second"))
    }
}

impl PreferencesModel for Tall {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        fn rows(rows: &[(String, String)]) -> Vec<RowSpec<'_>> {
            rows.iter().map(|(key, label)| RowSpec::new(key, label, RowKind::Bool(true))).collect()
        }
        vec![PageSpec::new("first", "First", rows(&self.0)), PageSpec::new("second", "Second", rows(&self.1))]
    }
    fn set(&mut self, _: &str, _: PrefValue) {}
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Tall {
    fn differs(&self) -> bool {
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {}
}

#[trial]
fn naming_a_card_below_the_fold_scrolls_it_into_view() {
    let pick: Rc<RefCell<Option<String>>> = Rc::default();
    let mut state = PreferencesState::default();
    let mut tall = Tall::new();
    let mut fixture = Fixture::new({
        let pick = pick.clone();
        move |ui| {
            if let Some(page) = pick.borrow_mut().take() {
                state.selected = page;
            }
            let _ = PreferencesWindow::new(Bind::bound(&mut state)).layout(PreferencesLayout::Cards).embedded().show(ui, &mut tall);
        }
    });
    let room = egui::vec2(700.0, 300.0);
    fixture.room(room).settle();
    // The title against the clip it was painted under, which is the body, not the search row above it.
    let top = |fixture: &Fixture| fixture.texts().iter().find(|t| t.text == "Second").map(|t| (t.rect, t.clip));
    let below = |(title, clip): (egui::Rect, egui::Rect)| title.top() >= clip.max.y;
    let in_view = |(title, clip): (egui::Rect, egui::Rect)| clip.min.y <= title.top() && title.bottom() <= clip.max.y;
    assert!(top(&fixture).is_none_or(below), "the Second card starts below the view");
    *pick.borrow_mut() = Some("second".into());
    fixture.settle();
    // The glide to the card outlasts `settle`, so frames run until the title stops moving.
    let (mut still, mut last) = (0, top(&fixture));
    for _ in 0..600 {
        fixture.frame(vec![]);
        let now = top(&fixture);
        still = if now == last { still + 1 } else { 0 };
        last = now;
        if still >= 10 {
            break;
        }
    }
    assert!(top(&fixture).is_some_and(in_view), "naming Second brings its card into view: {:?}", top(&fixture));
}

#[trial]
fn a_short_choice_is_a_row_of_segments() {
    let mut fixture = fixture();
    fixture.room(egui::vec2(700.0, 900.0)).settle();
    let right = fixture.by_label("Right").expect("a segment for each option");
    fixture.click(&right).settle();
    assert!(fixture.texts().iter().any(|t| t.text == "Left"), "the other option stays shown beside it");
}

/// A field label longer than its column has room for on one line.
const LONG_FIELD: &str = "Name shown above every exported clip when the project is opened on another computer";

/// Two pages; the first holds a text field, a check box and a dropdown, each with a label longer than its room, as a
/// long translation makes them, and a dropdown whose choices are long too.
struct LongLabels {
    choice: String,
}

impl PreferencesModel for LongLabels {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let choices = vec![
            Entry::new("first", "Keep the original frame rate of every clip in the sequence"),
            Entry::new("second", "Conform every clip to the frame rate of the sequence"),
            Entry::new("third", "Ask each time a clip with another frame rate is added"),
            Entry::new("fourth", "Use the frame rate of the first clip added to the sequence"),
        ];
        vec![
            PageSpec::new(
                "general",
                "General",
                vec![
                    RowSpec::new("general.name", LONG_FIELD, RowKind::Text("Clip")),
                    RowSpec::new(
                        "general.check",
                        "Show the full description of a clip in the tooltip that appears when the pointer rests over it on the timeline",
                        RowKind::Bool(true),
                    ),
                    RowSpec::new(
                        "general.rate",
                        "What happens to the frame rate of a clip that differs from its sequence's frame rate",
                        RowKind::choice(&self.choice, choices),
                    ),
                ],
            ),
            PageSpec::new("advanced", "Advanced", vec![RowSpec::new("advanced.snap", "Snap", RowKind::Bool(false))]),
        ]
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        if let PrefValue::Choice(choice) = value {
            self.choice = choice;
        }
    }
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for LongLabels {
    fn differs(&self) -> bool {
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {}
}

/// Long labels wrap in the label column, and every control and label of the page stays right of the page list and
/// inside the window. Guards against long translations running left over the page list or past the window's edge
/// (#1517), a layout the shared component cases never reach because the window is a pattern.
#[trial]
fn long_labels_wrap_in_their_column_and_stay_on_the_page() {
    let mut model = LongLabels { choice: "first".into() };
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PreferencesWindow::new(Bind::bound(&mut state)).embedded().show(ui, &mut model);
    });
    fixture.room(egui::vec2(1100.0, 900.0)).settle();
    let list = fixture.by_label("Pages").expect("the page list").rect;
    let window = fixture.by_role(Role::DIALOG).into_iter().next().expect("the window").rect;
    let inside = |rect: egui::Rect| rect.left() >= list.right() - 0.5 && rect.right() <= window.right() + 0.5;

    let tree = fixture.tree();
    for role in [Role::TEXT_INPUT, Role::CHECK_BOX, Role::COMBO_BOX] {
        // The search field sits over the page list, not on the page.
        let controls: Vec<_> = fixture.by_role(role).into_iter().filter(|control| tree.name_of(control.node) != Some("Search settings")).collect();
        assert!(!controls.is_empty(), "the page shows a {role:?}");
        for control in controls {
            assert!(inside(control.rect), "the {role:?} at {:?} stays between the page list {list:?} and the window's edge {window:?}", control.rect);
        }
    }

    let label: Vec<egui::Rect> = fixture
        .texts()
        .iter()
        .filter(|run| {
            let text = run.text.trim().trim_end_matches(':');
            !text.is_empty() && LONG_FIELD.contains(text)
        })
        .map(|run| run.rect)
        .collect();
    assert!(!label.is_empty(), "the long label is painted");
    let label = label.iter().fold(egui::Rect::NOTHING, |all, rect| all.union(*rect));
    let one_line = fixture.texts().iter().find(|run| run.text == "Advanced").map(|run| run.rect.height()).expect("a one-line page name");
    assert!(label.height() > 1.5 * one_line, "the long label wraps onto more lines: {label:?}");
    assert!(inside(label), "the long label {label:?} stays in its column, right of the page list {list:?}");
    let pages = fixture.texts().iter().filter(|run| run.text == "General" || run.text == "Advanced").map(|run| run.rect);
    for name in pages.filter(|rect| list.contains_rect(*rect)) {
        assert!(!name.intersects(label), "the page name {name:?} and the long label {label:?} do not meet");
    }
}

#[trial]
fn the_search_shows_how_many_settings_match() {
    let mut fixture = fixture();
    fixture.room(egui::vec2(700.0, 900.0)).settle();
    assert!(!fixture.texts().iter().any(|t| t.text.contains("match")), "no count without a search");
    let search = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&search).type_text("snap").settle();
    assert!(fixture.texts().iter().any(|t| t.text == "1 match"), "{:?}", fixture.texts().iter().map(|t| &t.text).collect::<Vec<_>>());
}

/// The reason [`Blocking`] gives while the trial blocks it.
const BLOCKED: &str = "Two settings clash.";
/// The message of an Apply [`Blocking`] refuses.
const REFUSED: &str = "The name can't be applied.";

/// One text row over a draft whose `ok_blocked` and Apply refusal the trial switches; every `apply` call is counted.
struct Blocking {
    name: String,
    saved: String,
    blocked: Rc<Cell<bool>>,
    refuse: Rc<Cell<bool>>,
    applies: Rc<Cell<usize>>,
}

impl PreferencesModel for Blocking {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![PageSpec::new("general", "General", vec![RowSpec::new("general.name", "Name", RowKind::Text(&self.name))])]
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        if let PrefValue::Text(text) = value {
            self.name = text;
        }
    }
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Blocking {
    fn differs(&self) -> bool {
        self.name != self.saved
    }
    fn ok_blocked(&self) -> Option<Label> {
        self.blocked.get().then_some(Label::Static(BLOCKED))
    }
    fn apply(&mut self) -> Result<(), String> {
        self.applies.set(self.applies.get() + 1);
        if self.refuse.get() {
            return Err(REFUSED.to_owned());
        }
        self.saved.clone_from(&self.name);
        Ok(())
    }
    fn cancel(&mut self) {
        self.name.clone_from(&self.saved);
    }
}

/// Guards Enter running `apply` past a disabled OK: while the host blocks the draft, OK and Apply are disabled, the
/// footer shows the host's reason and Enter in the page neither applies nor closes; a failed Apply's message takes the
/// reason's place while it shows; unblocked, Enter applies once and closes.
#[trial]
fn a_blocked_draft_disables_ok_and_shows_its_reason_in_the_footer() {
    let (blocked, refuse, applies) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
    let closed = Rc::new(Cell::new(false));
    let mut model = Blocking {
        name: "Poster".to_owned(),
        saved: "Poster".to_owned(),
        blocked: Rc::clone(&blocked),
        refuse: Rc::clone(&refuse),
        applies: Rc::clone(&applies),
    };
    let ended = Rc::clone(&closed);
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        if ended.get() {
            return;
        }
        let out = PreferencesWindow::new(Bind::bound(&mut state)).embedded().show(ui, &mut model);
        ended.set(out.closed.is_some());
    });
    fixture.room(Vec2::new(1280.0, 900.0)).settle();
    let (ok, apply) = (CommonWords::default().ok.as_str().to_owned(), PreferencesWords::default().apply.as_str().to_owned());
    let disabled = |fixture: &Fixture, label: &str| {
        let button = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} button"));
        fixture.tree().is_disabled_key(button.node)
    };
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);
    let focus_name = |fixture: &mut Fixture| {
        let field = fixture.by_label("Name").expect("the name row's field");
        fixture.click(&field).settle();
    };
    // Every Enter goes from the name field, which leaves it to the dialog's default button: the unblocked ones apply,
    // so the blocked one reaches the same place.
    let enter_in_name = |fixture: &mut Fixture| {
        focus_name(fixture);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
    };

    focus_name(&mut fixture);
    fixture.type_text(" draft").settle();
    blocked.set(true);
    fixture.settle();
    assert!(disabled(&fixture, &ok), "a blocked draft disables OK");
    assert!(disabled(&fixture, &apply), "a blocked draft disables Apply");
    assert!(painted(&fixture, BLOCKED), "the footer shows the host's reason");
    enter_in_name(&mut fixture);
    assert_eq!(applies.get(), 0, "Enter does not apply a blocked draft");
    assert!(!closed.get(), "Enter does not close the window while OK is blocked");

    blocked.set(false);
    refuse.set(true);
    fixture.settle();
    assert!(!painted(&fixture, BLOCKED), "an unblocked draft shows no reason");
    enter_in_name(&mut fixture);
    assert_eq!(applies.get(), 1, "unblocked, Enter applies");
    assert!(!closed.get() && painted(&fixture, REFUSED), "a refused Apply keeps the window open with its message");
    blocked.set(true);
    fixture.settle();
    assert!(painted(&fixture, REFUSED) && !painted(&fixture, BLOCKED), "the failed Apply's message takes the reason's place");

    blocked.set(false);
    refuse.set(false);
    fixture.settle();
    enter_in_name(&mut fixture);
    assert_eq!(applies.get(), 2, "Enter applies once");
    assert!(closed.get(), "an applied OK closes the window");
}

/// A page of rows the host draws, over a draft whose Apply is counted and always refused with a message.
struct Refusing {
    applies: Rc<Cell<usize>>,
    message: &'static str,
}

impl PreferencesModel for Refusing {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![PageSpec::new("general", "General", vec![RowSpec::new("general.rows", "Rows", RowKind::CustomRows)])]
    }
    fn set(&mut self, _: &str, _: PrefValue) {}
    fn custom_row(&mut self, ui: &mut Ui, _: &str) -> bool {
        let _ = Text::new("Row").show(ui);
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for Refusing {
    fn differs(&self) -> bool {
        true
    }
    fn apply(&mut self) -> Result<(), String> {
        self.applies.set(self.applies.get() + 1);
        Err(self.message.to_owned())
    }
    fn cancel(&mut self) {}
}

/// The message of a refused Apply stands beside the footer's buttons, and they take the next click.
#[trial]
fn the_buttons_take_clicks_beside_the_message_of_a_refused_apply() {
    let long = "Alt+Shift+LMB is already the shortcut of Zoom at the pointer";
    let words = CommonWords::default();
    let (ok, cancel) = (words.ok.as_str().to_owned(), words.cancel.as_str().to_owned());
    let apply = PreferencesWords::default().apply.as_str().to_owned();
    for message in [REFUSED, long] {
        let (applies, closed) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        let mut model = Refusing { applies: Rc::clone(&applies), message };
        let ended = Rc::clone(&closed);
        let mut state = PreferencesState::default();
        let mut fixture = Fixture::new(move |ui| {
            if ended.get() {
                return;
            }
            let out = PreferencesWindow::new(Bind::bound(&mut state)).embedded().show(ui, &mut model);
            ended.set(out.closed.is_some());
        });
        fixture.room(Vec2::new(1600.0, 960.0)).settle();
        for (at, label) in [&apply, &apply, &ok, &ok].into_iter().enumerate() {
            let button = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} button"));
            fixture.click(&button).settle();
            assert_eq!(applies.get(), at + 1, "click {} on {label} applies beside {message:?}", at + 1);
            assert!(!closed.get(), "a refused {label} keeps the window open");
            assert!(fixture.texts().iter().any(|run| run.text == message), "the refused {label} shows its message: {message}");
        }
        let button = fixture.by_label(&cancel).expect("the Cancel button");
        fixture.click(&button).settle();
        assert!(closed.get(), "Cancel closes the window beside {message:?}");
        assert_eq!(applies.get(), 4, "Cancel does not apply");
    }
}

/// Why the trial's one disabled language can't be picked.
const NO_FONT: &str = "No font on this system can show this language";

/// Guards the page's copy of a choice's options dropping what each option says: a disabled option's list row is
/// disabled and carries its reason, and an enabled option's row carries its description.
#[trial]
fn a_choice_rows_options_keep_their_reasons_and_descriptions() {
    struct Languages;
    impl PreferencesModel for Languages {
        fn pages(&self) -> Vec<PageSpec<'_>> {
            let options = vec![
                Entry::new("en", "English").description("The interface's own words"),
                Entry::new("ja", "Japanese").disabled_reason(NO_FONT),
                Entry::new("fr", "French"),
            ];
            let row = RowSpec::new("general.language", "Language", RowKind::choice("en", options)).pills(false);
            vec![PageSpec::new("general", "General", vec![row])]
        }
        fn set(&mut self, _: &str, _: PrefValue) {}
        fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
            false
        }
        fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
            false
        }
        fn reset_page(&mut self, _: &str) {}
    }
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).show(ui, &mut Languages);
    });
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    let select =
        fixture.by_role(Role::COMBO_BOX).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Language")).expect("the select");
    fixture.click(&select).settle();
    let row_of = |fixture: &Fixture, name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("the list's {name} row")).node;
    let (japanese, english) = (row_of(&fixture, "Japanese"), row_of(&fixture, "English"));
    let tree = fixture.tree();
    assert!(tree.is_disabled_key(japanese), "the disabled option's row is disabled");
    assert_eq!(tree.description_of(japanese), Some(NO_FONT), "and says why");
    assert!(tree.description_of(english).is_some(), "an enabled option keeps its description");
}

/// One page whose Reset Section presses are recorded.
#[derive(Default)]
struct Resets {
    reset: Vec<String>,
}

impl PreferencesModel for Resets {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![PageSpec::new("general", "General", vec![RowSpec::new("general.snap", "Snap to grid", RowKind::Bool(true))])]
    }
    fn set(&mut self, _: &str, _: PrefValue) {}
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, page: &str) {
        self.reset.push(page.to_owned());
    }
}

impl PreferencesDraft for Resets {
    fn differs(&self) -> bool {
        false
    }
    fn apply(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn cancel(&mut self) {}
}

/// A keyed window keys its page's Reset Section under its own key (`<window key>.reset`), and a press on that node
/// resets the shown page.
#[trial]
fn a_keyed_windows_reset_section_is_keyed_under_the_window() {
    let model = Rc::new(RefCell::new(Resets::default()));
    let host = Rc::clone(&model);
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PreferencesWindow::new(Bind::bound(&mut state)).embedded().automation_key("settings").show(ui, &mut *host.borrow_mut());
    });
    fixture.room(egui::vec2(1000.0, 700.0)).settle();
    let keyed = fixture.tree().find_key("settings.reset");
    let [node] = keyed.as_slice() else { panic!("settings.reset names one node, not {}", keyed.len()) };
    let target = fixture.target(*node).expect("the Reset Section button is on screen");
    fixture.click(&target).settle();
    assert_eq!(model.borrow().reset, vec!["general".to_owned()], "the keyed button resets the shown page");
}

/// A text row with a placeholder shows it while the field is empty; one without shows none.
#[trial]
fn a_text_rows_placeholder_shows_while_empty() {
    struct Initials(bool);
    impl PreferencesModel for Initials {
        fn pages(&self) -> Vec<PageSpec<'_>> {
            let row = RowSpec::new("general.initials", "Initials", RowKind::Text(""));
            vec![PageSpec::new("general", "General", vec![if self.0 { row.placeholder("AB") } else { row }])]
        }
        fn set(&mut self, _: &str, _: PrefValue) {}
        fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
            false
        }
        fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
            false
        }
        fn reset_page(&mut self, _: &str) {}
    }
    let shown = |placeholder| {
        let mut state = PreferencesState::default();
        let mut fixture = Fixture::new(move |ui| {
            PreferencesPage::new(Bind::bound(&mut state)).show(ui, &mut Initials(placeholder));
        });
        fixture.settle();
        craft_ui::testing::text::painted(&fixture.frame_shapes()).iter().any(|text| text == "AB")
    };
    assert!(shown(true), "the placeholder is painted");
    assert!(!shown(false), "no placeholder, none painted");
}

/// Guards `hide_apply` dropping more than Apply: a staged window without Apply still shows OK and Cancel, and OK
/// applies the draft and closes.
#[trial]
fn a_staged_window_without_apply_keeps_ok_and_cancel() {
    let applies = Rc::new(Cell::new(0));
    let closed = Rc::new(Cell::new(false));
    let mut model = Blocking {
        name: "Poster".to_owned(),
        saved: "Poster".to_owned(),
        blocked: Rc::new(Cell::new(false)),
        refuse: Rc::new(Cell::new(false)),
        applies: Rc::clone(&applies),
    };
    let ended = Rc::clone(&closed);
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        if ended.get() {
            return;
        }
        let out = PreferencesWindow::new(Bind::bound(&mut state)).embedded().hide_apply().show(ui, &mut model);
        ended.set(out.closed.is_some());
    });
    fixture.room(Vec2::new(1280.0, 900.0)).settle();
    let (ok, cancel) = (CommonWords::default().ok.as_str().to_owned(), CommonWords::default().cancel.as_str().to_owned());
    let apply = PreferencesWords::default().apply.as_str().to_owned();
    assert!(fixture.by_label(&apply).is_none(), "the footer has no Apply");
    assert!(fixture.by_label(&cancel).is_some(), "Cancel stays");
    let field = fixture.by_label("Name").expect("the name row's field");
    fixture.click(&field).settle();
    fixture.type_text(" draft").settle();
    let ok = fixture.by_label(&ok).expect("OK stays");
    fixture.click(&ok).settle();
    assert_eq!(applies.get(), 1, "OK applies the draft");
    assert!(closed.get(), "and closes the window");
}

/// A row's hover text stays on demand: no line under the control shows it, the row describes itself with it to
/// assistive technology, and the search finds the row by it.
#[trial]
fn a_rows_tooltip_is_no_help_line_and_the_search_finds_it() {
    const TIP: &str = "Composes on the processor where the graphics card cannot";
    fn row() -> RowSpec<'static> {
        RowSpec::new("general.gpu", "Use GPU", RowKind::Bool(true)).tooltip(TIP)
    }
    struct Gpu;
    impl PreferencesModel for Gpu {
        fn pages(&self) -> Vec<PageSpec<'_>> {
            vec![PageSpec::new("general", "General", vec![row()])]
        }
        fn set(&mut self, _: &str, _: PrefValue) {}
        fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
            false
        }
        fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
            false
        }
        fn reset_page(&mut self, _: &str) {}
    }
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).show(ui, &mut Gpu);
    });
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Use GPU"), "the row shows");
    assert!(fixture.texts().iter().all(|run| run.text != TIP), "the hover text is not painted at rest");
    let tree = fixture.tree();
    assert!(tree.with_role(Role::GROUP).into_iter().any(|node| tree.description_of(node) == Some(TIP)), "the row describes itself with it");
    let matcher = craft_i18n::matcher::Matcher::new(&craft_i18n::Folder::new("en"), "processor");
    assert!(craft_ui::patterns::preferences::row_matches(&matcher, &row()), "the search finds the row by its hover text");
}

/// A page of a tall group and two short ones, its groups in two columns.
struct Columned;

impl PreferencesModel for Columned {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let check = |key, label| RowSpec::new(key, label, RowKind::Bool(true));
        let tall = ["One", "Two", "Three", "Four", "Five", "Six"].iter().map(|label| check(*label, *label)).collect();
        let mut page = PageSpec::new("general", "General", Vec::new()).arrangement(PageArrangement::Two);
        page.groups = vec![
            GroupSpec::new(Some("Tall group"), tall),
            GroupSpec::new(Some("Short group"), vec![check("short.row", "Seven")]),
            GroupSpec::new(Some("Last group"), vec![check("last.row", "Eight")]),
        ];
        vec![page]
    }

    fn set(&mut self, _: &str, _: PrefValue) {}

    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

/// The top-left corners of the three group titles of [`Columned`] in a room `width` wide.
fn columned_titles(width: f32) -> [egui::Pos2; 3] {
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).layout(PreferencesLayout::Classic).show(ui, &mut Columned);
    });
    fixture.room(Vec2::new(width, 900.0)).settle();
    let at = |title: &str| fixture.texts().iter().find(|run| run.text == title).unwrap_or_else(|| panic!("no title {title}")).rect.min;
    [at("Tall group"), at("Short group"), at("Last group")]
}

/// Guards `PageArrangement::Two`: each group in order goes to the column shorter so far, so the tall first group
/// stands alone in the first column and both short groups stack in the second, the columns' tops level.
#[trial]
fn a_two_column_page_puts_each_group_in_the_shorter_column() {
    let [tall, short, last] = columned_titles(1400.0);
    assert!(short.x > tall.x, "the second group starts the second column: {tall:?} {short:?}");
    assert!((short.y - tall.y).abs() < 1.0, "the columns' tops are level: {tall:?} {short:?}");
    assert!((last.x - short.x).abs() < 1.0 && last.y > short.y, "the third group goes under the second, in the shorter column: {short:?} {last:?}");
}

/// Guards the fallback of `PageArrangement::Two`: a room narrower than `size.dialog.columns` stacks the groups in their
/// order, in one column.
#[trial]
fn a_two_column_page_stacks_its_groups_in_order_in_a_narrow_room() {
    let [tall, short, last] = columned_titles(420.0);
    assert!((short.x - tall.x).abs() < 1.0 && (last.x - tall.x).abs() < 1.0, "one column: {tall:?} {short:?} {last:?}");
    assert!(tall.y < short.y && short.y < last.y, "the groups keep their order: {tall:?} {short:?} {last:?}");
}

/// A two-column page whose first group holds a line of buttons that does not wrap, so the group is wider than half the
/// room but fits the whole of it.
struct WideGroup;

/// The buttons of [`WideGroup`]'s line, the last named so the trial can find it.
const BUTTONS: [&str; 6] = ["First button", "Second button", "Third button", "Fourth button", "Fifth button", "Last button"];

impl PreferencesModel for WideGroup {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let wide = RowSpec::new("wide.buttons", "Buttons", RowKind::CustomRows);
        let mut page = PageSpec::new("general", "General", Vec::new()).arrangement(PageArrangement::Two);
        page.groups = vec![
            GroupSpec::new(Some("Wide group"), vec![wide]),
            GroupSpec::new(Some("Next group"), vec![RowSpec::new("next.row", "Seven", RowKind::Bool(true))]),
        ];
        vec![page]
    }

    fn set(&mut self, _: &str, _: PrefValue) {}

    fn custom_row(&mut self, ui: &mut Ui, _: &str) -> bool {
        craft_ui::layout_components::Row::new().show(ui, |ui, _| {
            for label in BUTTONS {
                let _ = Button::new(label).show(ui);
            }
        });
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

/// Guards `PageArrangement::Two` with a group wider than half the room: its line neither runs into the second column
/// nor past the room's end edge.
#[trial]
fn a_two_column_page_keeps_both_columns_in_the_room_when_a_group_is_wider_than_half() {
    let width = 1100.0;
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        PreferencesPage::new(Bind::bound(&mut state)).layout(PreferencesLayout::Classic).show(ui, &mut WideGroup);
    });
    fixture.room(Vec2::new(width, 900.0)).settle();
    let texts = fixture.texts();
    let at = |text: &str| texts.iter().find(|run| run.text == text).unwrap_or_else(|| panic!("no text {text}")).rect;
    let (wide, next, last) = (at("Wide group"), at("Next group"), at("Last button"));
    let stacked = (next.min.x - wide.min.x).abs() < 1.0 && next.min.y > last.max.y;
    assert!(stacked || last.max.x <= next.min.x, "the line runs into the next column: {wide:?} {last:?} {next:?}");
    assert!(last.max.x <= width, "the line's last button stays inside the room: {last:?}");
}

/// Three pages, two of them hinted ([`PageSpec::hint`]); no rows.
struct Hinted;

impl PreferencesModel for Hinted {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![
            PageSpec::new("audio", "Audio", Vec::new()).hint("Audio settings"),
            PageSpec::new("midi", "MIDI", Vec::new()).hint("MIDI settings"),
            PageSpec::new("theme", "Theme", Vec::new()),
        ]
    }

    fn set(&mut self, _: &str, _: PrefValue) {}

    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }

    fn reset_page(&mut self, _: &str) {}
}

/// A page's hint is what its tab, or its entry in the page list, shows under the pointer (LoopCraft's "Audio settings"
/// over its settings tabs); a page with none shows none.
#[trial]
fn a_pages_hint_shows_over_its_tab_and_its_list_entry() {
    for layout in [PreferencesLayout::Tabs, PreferencesLayout::Paged] {
        let seen: Rc<RefCell<Option<std::sync::Arc<str>>>> = Rc::new(RefCell::new(None));
        let read = Rc::clone(&seen);
        let mut state = PreferencesState::default();
        let mut fixture = Fixture::new(move |ui| {
            PreferencesPage::new(Bind::bound(&mut state)).layout(layout).show(ui, &mut Hinted);
            *read.borrow_mut() = craft_ui::contract::tooltip::hovered_hint(ui.ctx());
        });
        fixture.room(Vec2::new(700.0, 400.0)).settle();
        for (name, wanted) in [("MIDI", Some("MIDI settings")), ("Theme", None)] {
            let at = fixture.by_label(name).expect("the page's tab or entry").center();
            fixture.frame(vec![moved(at)]).idle(1);
            assert_eq!(seen.borrow().as_deref(), wanted, "over {name} in {layout:?}");
        }
    }
}
