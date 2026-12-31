//! The classic preferences window: OK, Cancel, Prev and Next in a column beside the page, Prev and Next clearing the
//! search and stepping through every page, OK and Cancel as before, the steps keyed under the window. The page list
//! of a short window scrolls on its own, in the classic layout and in the default paged one.

use craft_ui::contract::{Bind, Role};
use craft_ui::patterns::preferences::{
    GroupSpec, PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesModel, PreferencesState, PreferencesWindow, RowKind, RowSpec,
};
use craft_ui::runtime::env::Scale;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::Ui;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct Model {
    draft: bool,
    saved: bool,
    extra_pages: bool,
}

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let mut pages = vec![
            PageSpec::new("general", "General", vec![RowSpec::new("snap", "Snap", RowKind::Bool(self.draft))]),
            PageSpec::new("tools", "Tools", Vec::new())
                .group(GroupSpec::new(Some("Options"), vec![RowSpec::new("tips", "Show Tips", RowKind::Bool(true))])),
            PageSpec::new("type", "Type", vec![RowSpec::new("fonts", "Font Previews", RowKind::Bool(true))]),
        ];
        if self.extra_pages {
            for title in [
                "Interface",
                "Workspace",
                "Tools and Cursors",
                "File Handling",
                "Export",
                "Performance",
                "Scratch Disks",
                "Transparency",
                "Rulers",
                "Guides",
                "Grid",
                "Slices",
                "Plug-ins",
                "History",
                "Camera Raw",
                "Color Management",
                "Units",
                "Accessibility",
                "Language",
                "Input",
                "Shortcuts",
                "Sync",
                "Notifications",
                "Network",
            ] {
                pages.push(PageSpec::new(title, title, Vec::new()));
            }
            pages.push(PageSpec::new("updates", "Updates", vec![RowSpec::new("check", "Check for updates", RowKind::Bool(true))]));
        }
        pages
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        if let PrefValue::Bool(value) = value {
            self.draft = value;
        }
    }
    fn custom_row(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {
        self.draft = false;
    }
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        self.draft != self.saved
    }
    fn apply(&mut self) -> Result<(), String> {
        self.saved = self.draft;
        Ok(())
    }
    fn cancel(&mut self) {
        self.draft = self.saved;
    }
}

/// A classic window over a fresh model, opened on `page`, with the state it binds.
fn classic(page: &str) -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<PreferencesState>>) {
    laid_out(page, PreferencesLayout::Classic)
}

/// A window laid out as `layout` over a fresh model, opened on `page`, with the state it binds.
fn laid_out(page: &str, layout: PreferencesLayout) -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<PreferencesState>>) {
    let model = Rc::new(RefCell::new(Model::default()));
    let state = Rc::new(RefCell::new(PreferencesState::default()));
    state.borrow_mut().selected = page.to_string();
    let (shown, bound) = (model.clone(), state.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut state = bound.borrow_mut();
        let _ = PreferencesWindow::new(Bind::bound(&mut *state)).layout(layout).automation_key("prefs").embedded().show(ui, &mut *shown.borrow_mut());
    });
    fixture.settle();
    (fixture, model, state)
}

fn press(fixture: &mut Fixture, label: &str) {
    let button = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} button"));
    fixture.click(&button).settle();
}

#[trial]
fn a_short_classic_window_scrolls_its_categories_without_scrolling_the_page() {
    scrolls_its_categories(PreferencesLayout::Classic, Some(egui::vec2(650.0, 400.0)), 1.0, egui::vec2(700.0, 460.0));
}

#[trial]
fn a_short_paged_window_scrolls_its_categories_without_scrolling_the_page() {
    scrolls_its_categories(PreferencesLayout::Paged, Some(egui::vec2(650.0, 400.0)), 1.0, egui::vec2(700.0, 460.0));
}

/// With no window size given, the wheel reaches the last category at twice the interface scale on a 1440 by 900
/// screen (720 by 450 points).
#[trial]
fn a_paged_window_at_twice_the_interface_scale_scrolls_its_categories() {
    scrolls_its_categories(PreferencesLayout::Paged, None, 2.0, egui::vec2(720.0, 450.0));
}

/// On a screen too narrow for the page list beside the page, a select above the page lists the pages, and the arrow
/// keys in the search field step it as they step the list.
#[trial]
fn a_narrow_window_lists_its_pages_in_a_select_the_search_field_steps() {
    let (mut fixture, _, state) = laid_out("general", PreferencesLayout::Paged);
    assert!(fixture.by_label("Tools").is_some(), "the list shows the pages in a wide window");
    fixture.window(egui::vec2(360.0, 500.0)).settle();
    assert!(fixture.by_label("Tools").is_none(), "the other pages wait in the select's menu");
    let select = fixture.by_role(Role::COMBO_BOX).into_iter().next().expect("the page select");
    let page = fixture.by_label("Snap").expect("the page's row").rect;
    assert!(select.rect.bottom() <= page.top(), "the select stands above the page: {:?} {page:?}", select.rect);

    let search = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&search).settle();
    fixture.key(egui::Key::ArrowDown, egui::Modifiers::NONE).settle();
    assert_eq!(state.borrow().selected, "tools", "the arrow key steps to the next page");
    fixture.key(egui::Key::ArrowUp, egui::Modifiers::NONE).settle();
    assert_eq!(state.borrow().selected, "general", "and back");

    fixture.click(&select).settle();
    let row = fixture.by_label("Type").expect("the menu lists the pages");
    fixture.click(&row).settle();
    assert_eq!(state.borrow().selected, "type", "a pick in the menu shows the page");
}

/// A window laid out as `layout`, opened at `size` (its own when `None`) at interface scale `scale` on a screen of
/// `screen` points, over more categories than its list shows: the wheel over the list brings the last category into
/// view without moving the shown page, and a click on it opens its page.
fn scrolls_its_categories(layout: PreferencesLayout, size: Option<egui::Vec2>, scale: f32, screen: egui::Vec2) {
    let mut state = PreferencesState::default();
    state.selected = "general".to_owned();
    let mut model = Model { extra_pages: true, ..Model::default() };
    let mut fixture = Fixture::new(move |ui| {
        let mut window = PreferencesWindow::new(Bind::bound(&mut state)).layout(layout).embedded();
        if let Some(size) = size {
            window = window.size(size);
        }
        let _ = window.show(ui, &mut model);
    });
    fixture.scale(Scale::new(scale)).window(screen).settle();

    let over_categories = fixture.by_label("Tools").expect("an upper category is visible").center();
    let snap = fixture.by_label("Snap").expect("the General page is shown").rect;
    let updates_visible = |fixture: &Fixture| {
        fixture.by_label("Updates").and_then(|target| fixture.platform_tree().bounds_of(target.node)).is_some_and(|rect| rect.is_positive())
    };
    assert!(!updates_visible(&fixture), "the last category starts below the visible list");
    for _ in 0..8 {
        fixture.frame(vec![pointer::moved(over_categories), pointer::wheel(-120.0)]);
    }
    fixture.settle();

    assert_eq!(fixture.by_label("Snap").expect("scrolling the categories keeps the General page shown").rect, snap);
    assert!(updates_visible(&fixture), "the last category is visible to assistive technology after scrolling");
    let updates = fixture.by_label("Updates").expect("scrolling brings the last category into reach");
    fixture.click(&updates).settle();
    assert!(fixture.by_label("Check for updates").is_some(), "clicking the newly visible category opens its page");
}

#[trial]
fn next_and_prev_step_through_the_pages_and_wrap() {
    let (mut fixture, _, state) = classic("general");
    press(&mut fixture, "Next");
    assert_eq!(state.borrow().selected, "tools");
    press(&mut fixture, "Next");
    press(&mut fixture, "Next");
    assert_eq!(state.borrow().selected, "general", "Next on the last page shows the first");
    press(&mut fixture, "Prev");
    assert_eq!(state.borrow().selected, "type", "Prev on the first page shows the last");
    assert!(fixture.by_label("Font Previews").is_some(), "the page Prev picked is shown");
}

/// The page steps of a classic window are keyed under the window's key, and a script steps the pages by them.
#[trial]
fn the_page_steps_are_keyed_under_the_window_and_step_the_pages() {
    let (mut fixture, _, state) = classic("general");
    let step = |fixture: &mut Fixture, key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        let button = fixture.target(*node).unwrap_or_else(|| panic!("{key} is on screen"));
        fixture.click(&button).settle();
    };
    step(&mut fixture, "prefs.next");
    assert_eq!(state.borrow().selected, "tools", "the keyed Next shows the next page");
    step(&mut fixture, "prefs.prev");
    assert_eq!(state.borrow().selected, "general", "the keyed Previous shows the page before");
}

/// A row's control is keyed `<window key>.<row key>`, and a script edits the row through it.
#[trial]
fn a_rows_control_is_keyed_under_the_window_and_edits_the_row() {
    let (mut fixture, model, _) = classic("general");
    let keyed = fixture.tree().find_key("prefs.snap");
    let [node] = keyed.as_slice() else { panic!("prefs.snap names one node, not {}", keyed.len()) };
    let control = fixture.target(*node).expect("the Snap row's control is on screen");
    fixture.click(&control).settle();
    assert!(model.borrow().draft, "the keyed control edits its row");
}

#[trial]
fn the_buttons_stand_in_a_column_beside_the_page_with_no_apply() {
    let (fixture, _, _) = classic("tools");
    assert!(fixture.by_label("Apply").is_none(), "the classic window steps through pages instead of applying in place");
    let ok = fixture.by_label("OK").expect("OK").rect;
    let cancel = fixture.by_label("Cancel").expect("Cancel").rect;
    let prev = fixture.by_label("Prev").expect("Prev").rect;
    let next = fixture.by_label("Next").expect("Next").rect;
    let row = fixture.by_label("Show Tips").expect("the row").rect;
    for (name, button) in [("Cancel", cancel), ("Prev", prev), ("Next", next)] {
        assert!((button.left() - ok.left()).abs() < 1.0, "{name} stands under OK: {button:?} vs {ok:?}");
    }
    assert!(ok.top() < cancel.top() && cancel.top() < prev.top() && prev.top() < next.top(), "OK, Cancel, Prev, Next top to bottom");
    assert!(ok.left() > row.right(), "the buttons stand beside the page, not under it");
}

#[trial]
fn ok_applies_and_cancel_drops_the_draft() {
    let (mut fixture, model, _) = classic("general");
    press(&mut fixture, "Snap");
    press(&mut fixture, "Cancel");
    assert!(!model.borrow().saved && !model.borrow().draft, "Cancel drops the edit");

    let (mut fixture, model, _) = classic("general");
    press(&mut fixture, "Snap");
    press(&mut fixture, "OK");
    assert!(model.borrow().saved, "OK applies the edit");
}

/// The footer variant puts its buttons across the foot under the page, Reset… at the start before Cancel and OK (in the
/// platform's order), with no search field and no Apply; its keyed Reset… resets the shown page.
#[trial]
fn the_footer_variant_leads_the_foot_with_reset_which_resets_the_page() {
    let (mut fixture, model, _) = laid_out("general", PreferencesLayout::ClassicFooter);
    press(&mut fixture, "Snap");
    assert!(model.borrow().draft, "the row edits the draft");
    assert!(fixture.by_label("Apply").is_none(), "no Apply");
    assert!(fixture.by_label("Search settings").is_none(), "no search field");
    let row = fixture.by_label("Snap").expect("the row").rect;
    let ok = fixture.by_label("OK").expect("OK").rect;
    let cancel = fixture.by_label("Cancel").expect("Cancel").rect;
    let keyed = fixture.tree().find_key("prefs.reset");
    let [node] = keyed.as_slice() else { panic!("prefs.reset names one node, not {}", keyed.len()) };
    let reset = fixture.target(*node).expect("Reset… is on screen");
    assert!(ok.top() > row.bottom() && reset.rect.top() > row.bottom(), "the buttons stand under the page");
    // The foot keeps the platform's order of Cancel and OK (OK first on Windows), with Reset… at its start.
    if cfg!(windows) {
        assert!(reset.rect.right() < ok.left() && ok.right() <= cancel.left(), "Reset…, then OK, then Cancel along the foot");
    } else {
        assert!(reset.rect.right() < cancel.left() && cancel.right() <= ok.left(), "Reset…, then Cancel, then OK along the foot");
    }
    fixture.click(&reset).settle();
    assert!(!model.borrow().draft, "Reset… resets the shown page in the draft");
}

#[trial]
fn escape_from_search_cancels_the_window_and_discards_the_draft() {
    use craft_ui::patterns::preferences::Closed;
    use egui::{Key, Modifiers};

    for query in ["", "Snap", "zzqx"] {
        let model = Rc::new(RefCell::new(Model::default()));
        let shown = Rc::clone(&model);
        let closed = Rc::new(RefCell::new(None));
        let seen = Rc::clone(&closed);
        let mut state = PreferencesState::default();
        let mut fixture = Fixture::new(move |ui| {
            if seen.borrow().is_some() {
                return;
            }
            let result =
                PreferencesWindow::new(Bind::bound(&mut state)).layout(PreferencesLayout::Classic).embedded().show(ui, &mut *shown.borrow_mut());
            *seen.borrow_mut() = result.closed;
        });
        fixture.settle();
        press(&mut fixture, "Snap");
        assert!(model.borrow().draft, "a setting has an unsaved edit");
        let search = fixture.by_label("Search settings").expect("the search field");
        fixture.click(&search).type_text(query).settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(matches!(*closed.borrow(), Some(Closed::Cancel)), "one Escape cancels with query {query:?}");
        assert!(!model.borrow().draft && !model.borrow().saved, "Cancel discards the setting edit");
    }
}

#[trial]
fn prev_and_next_clear_search_and_step_from_the_shown_page() {
    for (selected, query, button, expected) in [
        ("general", "Tips", "Next", "type"),
        ("type", "Tips", "Prev", "general"),
        ("tools", "Snap", "Next", "tools"),
        ("tools", "Snap", "Prev", "type"),
        ("general", "Font", "Next", "general"),
    ] {
        let (mut fixture, _, state) = classic(selected);
        let search = fixture.by_label("Search settings").expect("the search field");
        fixture.click(&search).type_text(query).settle();
        assert_eq!(state.borrow().search, query);
        press(&mut fixture, button);
        assert!(state.borrow().search.is_empty(), "{button} clears {query}");
        assert_eq!(state.borrow().selected, expected, "{button} starts at the page the search showed");
        for page in ["General", "Tools", "Type"] {
            assert!(fixture.by_label(page).is_some(), "{page} is listed after clearing the search");
        }
    }
}

/// The search field toggles nothing on a press, so pressing back into it with the focus in the results closes them.
#[trial]
fn a_press_on_the_search_field_closes_the_search_results() {
    let (mut fixture, _, _) = classic("general");
    let search = fixture.by_label("Search settings").expect("the search field");
    fixture.click(&search).type_text("Snap").settle();
    assert!(!fixture.by_role(Role::DIALOG).is_empty(), "the results show");
    fixture.click(&search).settle();
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the press closed them");
}
