//! `PreferencesPage` over a model with no draft: each edit reaches the model in the pass it lands in. With
//! [`PreferencesLayout::Cards`] the page is one scrolling column of cards: every page is shown at once, short choices
//! are segmented and the search counts its matches.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Role, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::form::Field;
use craft_ui::patterns::preferences::{
    GroupSpec, PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesPage, PreferencesState, PreferencesWindow,
    PreferencesWords, RowKind, RowSpec,
};
use craft_ui::runtime::env::{Env, UnitKind};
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
            PageSpec::new("general", "General", vec![RowSpec::new("side", "Tools side", RowKind::choice(&self.side, sides))]),
            PageSpec::new("canvas", "Canvas", vec![RowSpec::new("snap", "Snap", RowKind::Bool(true))]),
        ]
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

#[trial]
fn the_search_shows_how_many_settings_match() {
    let mut fixture = fixture();
    fixture.room(egui::vec2(700.0, 900.0)).settle();
    assert!(!fixture.texts().iter().any(|t| t.text.contains("match")), "no count without a search");
    let search = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&search).type_text("snap").settle();
    assert!(fixture.texts().iter().any(|t| t.text == "1 match"), "{:?}", fixture.texts().iter().map(|t| &t.text).collect::<Vec<_>>());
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
