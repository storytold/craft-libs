//! Live preferences apply an edit without waiting for the window to close.

use craft_ui::contract::Bind;
use craft_ui::patterns::preferences::{
    Closed, PageSpec, PrefValue, PreferencesDraft, PreferencesLayout, PreferencesMode, PreferencesModel, PreferencesState, PreferencesWindow,
    PreferencesWords, RowKind, RowSpec,
};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::open::OpenRequest;
use craft_ui::runtime::words::CommonWords;
use craft_ui::sections::SectionWords;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Ui, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
struct Model {
    draft: bool,
    saved: bool,
    applies: usize,
    sets: usize,
    cancels: usize,
    resets: usize,
    reset_disabled: bool,
}

impl Model {
    fn calls(&self) -> (usize, usize, usize, usize) {
        (self.sets, self.applies, self.cancels, self.resets)
    }
}

impl PreferencesModel for Model {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        let page = PageSpec::new("general", "General", vec![RowSpec::new("snap", "Snap", RowKind::Bool(self.draft))]);
        vec![if self.reset_disabled { page.resettable(false) } else { page }]
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        if let PrefValue::Bool(value) = value {
            self.draft = value;
            self.sets += 1;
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
        self.resets += 1;
    }
}

impl PreferencesDraft for Model {
    fn differs(&self) -> bool {
        self.draft != self.saved
    }
    fn apply(&mut self) -> Result<(), String> {
        self.saved = self.draft;
        self.applies += 1;
        Ok(())
    }
    fn cancel(&mut self) {
        self.draft = self.saved;
        self.cancels += 1;
    }
}

#[trial]
fn an_edit_applies_before_ok() {
    let model = Rc::new(RefCell::new(Model::default()));
    let shown = model.clone();
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PreferencesWindow::new(Bind::bound(&mut state)).mode(PreferencesMode::Live).embedded().show(ui, &mut *shown.borrow_mut());
    });
    fixture.settle();
    let snap = fixture.by_label("Snap").expect("the setting");
    fixture.click(&snap).settle();
    assert!(model.borrow().saved, "the change applies while the window remains open");
    assert_eq!(model.borrow().applies, 1);
    let ok = fixture.by_label("OK").expect("the close button");
    fixture.click(&ok).settle();
    assert_eq!(model.borrow().applies, 1, "OK only closes");
}

#[derive(Default)]
struct CustomModel {
    draft: u8,
    saved: u8,
}

impl PreferencesModel for CustomModel {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![PageSpec::new("general", "General", vec![RowSpec::new("custom", "", RowKind::Custom)])]
    }
    fn set(&mut self, _: &str, _: PrefValue) {}
    fn custom_row(&mut self, ui: &mut Ui, _: &str) -> bool {
        let before = self.draft;
        if ui.button("Invalid").clicked() {
            self.draft = 1;
        }
        if ui.button("Correct").clicked() {
            self.draft = 2;
        }
        self.draft != before
    }
    fn custom_page(&mut self, _: &mut Ui, _: &str) -> bool {
        false
    }
    fn reset_page(&mut self, _: &str) {}
}

impl PreferencesDraft for CustomModel {
    fn differs(&self) -> bool {
        self.draft != self.saved
    }
    fn apply(&mut self) -> Result<(), String> {
        if self.draft == 1 {
            return Err("Invalid value".into());
        }
        self.saved = self.draft;
        Ok(())
    }
    fn cancel(&mut self) {}
}

#[trial]
fn corrected_custom_row_applies_after_an_error() {
    let model = Rc::new(RefCell::new(CustomModel::default()));
    let shown = model.clone();
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = PreferencesWindow::new(Bind::bound(&mut state)).mode(PreferencesMode::Live).embedded().show(ui, &mut *shown.borrow_mut());
    });
    fixture.settle();
    let invalid = fixture.by_label("Invalid").expect("invalid choice");
    fixture.click(&invalid).settle();
    assert_eq!(model.borrow().saved, 0);
    let correct = fixture.by_label("Correct").expect("correct choice");
    fixture.click(&correct).settle();
    assert_eq!(model.borrow().saved, 2, "a correction applies without closing the window");
}

#[derive(Default)]
struct TextModel {
    draft: String,
    saved: String,
}

impl PreferencesModel for TextModel {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![PageSpec::new("general", "General", vec![RowSpec::new("author", "Author", RowKind::Text(&self.draft))])]
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        if let PrefValue::Text(value) = value {
            self.draft = value;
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

impl PreferencesDraft for TextModel {
    fn differs(&self) -> bool {
        self.draft != self.saved
    }
    fn apply(&mut self) -> Result<(), String> {
        self.saved = self.draft.clone();
        Ok(())
    }
    fn cancel(&mut self) {
        self.draft = self.saved.clone();
    }
}

/// Types into a live window's text row, presses Escape and answers whether the window closed and what it kept.
fn escape_after_typing(keeps: bool) -> (bool, String) {
    let model = Rc::new(RefCell::new(TextModel::default()));
    let shown = model.clone();
    let closed = Rc::new(RefCell::new(false));
    let seen = closed.clone();
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        if *seen.borrow() {
            return;
        }
        let mut window = PreferencesWindow::new(Bind::bound(&mut state)).mode(PreferencesMode::Live).embedded();
        if keeps {
            window = window.escape_keeps_typing();
        }
        if window.show(ui, &mut *shown.borrow_mut()).closed.is_some() {
            *seen.borrow_mut() = true;
        }
    });
    fixture.settle();
    let field = fixture.by_label("Author").expect("the text row");
    fixture.click(&field).settle();
    fixture.type_text("Ada").settle();
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    let saved = model.borrow().saved.clone();
    (*closed.borrow(), saved)
}

/// The Help button is a `DialogRole::Other` footer button, as Apply is: a press asks the host once to open the help page
/// and neither applies the staged draft nor closes the window, while Apply still applies. Guards against a window that
/// applied on every `Other` button, so Help applied the draft.
#[trial]
fn the_help_button_applies_nothing_and_leaves_the_window_open() {
    const URL: &str = "https://example.com/help/preferences";
    let model = Rc::new(RefCell::new(Model::default()));
    let shown = model.clone();
    let closed = Rc::new(Cell::new(false));
    let seen = closed.clone();
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        if seen.get() {
            return;
        }
        let output = PreferencesWindow::new(Bind::bound(&mut state)).help(URL).embedded().show(ui, &mut *shown.borrow_mut());
        if output.closed.is_some() {
            seen.set(true);
        }
    });
    fixture.settle();
    let snap = fixture.by_label("Snap").expect("the setting");
    fixture.click(&snap).settle();
    assert!(model.borrow().draft && !model.borrow().saved, "the edit waits in the draft");
    assert!(fixture.opened().is_empty(), "nothing asked to open before Help");

    let help = fixture.by_label("Help").expect("the Help button");
    fixture.click(&help).settle();
    assert_eq!(model.borrow().applies, 0, "Help applied nothing");
    assert!(!model.borrow().saved, "the draft is still staged");
    assert!(!closed.get(), "the window stays open");
    let urls: Vec<&str> = fixture
        .opened()
        .iter()
        .filter_map(|request| match request {
            OpenRequest::Url { url, .. } => Some(url.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(urls, [URL], "Help asked once for its page");

    let apply = fixture.by_label("Apply").expect("the Apply button");
    fixture.click(&apply).settle();
    assert_eq!(model.borrow().applies, 1, "Apply still applies");
}

/// One number setting over a staged draft.
struct NumberModel {
    draft: i64,
    saved: i64,
}

/// The number the draft and the saved copy start at, inside the row's range on both sides.
const START: i64 = 100;

impl PreferencesModel for NumberModel {
    fn pages(&self) -> Vec<PageSpec<'_>> {
        vec![PageSpec::new("general", "General", vec![RowSpec::new("size", "Brush size", RowKind::int(self.draft, 0..=1000))])]
    }
    fn set(&mut self, _: &str, value: PrefValue) {
        if let PrefValue::Int(value) = value {
            self.draft = value;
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

impl PreferencesDraft for NumberModel {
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

/// A drag across the field from `from`, 60 points to the right in ten frames, with an Escape pressed and released
/// halfway when `escape`, then the release.
fn scrub(fixture: &mut Fixture, from: Pos2, escape: bool) {
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    for step in 1..=10 {
        fixture.frame(vec![moved(from + vec2(6.0 * step as f32, 0.0))]);
        if escape && step == 5 {
            fixture.key(Key::Escape, Modifiers::NONE);
        }
    }
    fixture.frame(vec![release(from + vec2(60.0, 0.0))]);
    fixture.settle();
}

/// An Escape while a number is being dragged takes the drag back: the number returns to its value before the drag and
/// the window stays open. The same drag without Escape changes the number, and an Escape with no drag closes the
/// window. Guards against the window's Escape closing it under a running drag, or the drag keeping its value (#580).
#[trial]
fn an_escape_during_a_value_drag_reverts_it_and_keeps_the_window() {
    let model = Rc::new(RefCell::new(NumberModel { draft: START, saved: START }));
    let shown = model.clone();
    let closed = Rc::new(Cell::new(false));
    let seen = closed.clone();
    let mut state = PreferencesState::default();
    let mut fixture = Fixture::new(move |ui| {
        if seen.get() {
            return;
        }
        let output = PreferencesWindow::new(Bind::bound(&mut state)).embedded().show(ui, &mut *shown.borrow_mut());
        if output.closed.is_some() {
            seen.set(true);
        }
    });
    fixture.settle();
    let from = fixture.by_label("Brush size").expect("the number row").center();

    scrub(&mut fixture, from, true);
    assert_eq!(model.borrow().draft, START, "the Escape put the number back");
    assert!(!closed.get(), "the Escape ended the drag, not the window");

    scrub(&mut fixture, from, false);
    assert_ne!(model.borrow().draft, START, "without Escape the same drag changes the number");
    assert!(!closed.get(), "a drag keeps the window open");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(closed.get(), "an Escape with no drag closes the window");
}

/// Upstream's default: one Escape closes a live window and cancels the field's typing with it.
#[trial]
fn escape_cancels_a_live_windows_typing_by_default() {
    let (closed, saved) = escape_after_typing(false);
    assert!(closed, "Escape closes the window");
    assert_eq!(saved, "", "the typing goes with the Escape");
}

/// `escape_keeps_typing`: Escape closes the window and the field's typing stays applied, as a live window whose rows
/// apply as they change keeps what was typed (PdfCraft's Preferences).
#[trial]
fn escape_keeps_a_live_windows_typing_when_asked() {
    let (closed, saved) = escape_after_typing(true);
    assert!(closed, "Escape closes the window");
    assert_eq!(saved, "Ada", "the typing stays applied");
}

#[derive(Clone, Copy, Debug)]
enum Answer {
    Ok,
    Cancel,
    Escape,
    Close,
}

/// Guards live application and the close result used by an app that owns its opening snapshot.
#[trial]
fn a_live_cancel_window_applies_each_change_and_any_close_but_ok_is_a_cancel_with_no_model_call() {
    for answer in [Answer::Ok, Answer::Cancel, Answer::Escape, Answer::Close] {
        let model = Rc::new(RefCell::new(Model::default()));
        let closed = Rc::new(Cell::new(None::<Closed>));
        let labels = Rc::new(RefCell::new(Vec::new()));
        let rerun = Rc::new(Cell::new(false));
        let (shown, ended, words, twice) = (model.clone(), closed.clone(), labels.clone(), rerun.clone());
        let mut state = PreferencesState::default();
        let mut fixture = Fixture::new(move |ui| {
            if ended.get().is_some() {
                return;
            }
            if twice.get() && ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("exercise live edits in two passes of one frame");
            }
            let env = Env::of(ui);
            let common = env.words::<CommonWords>();
            let own = env.words::<PreferencesWords>();
            let section = env.words::<SectionWords>();
            *words.borrow_mut() = vec![common.ok.clone(), common.cancel.clone(), section.close.clone(), own.apply.clone()];
            let output =
                PreferencesWindow::new(Bind::bound(&mut state)).mode(PreferencesMode::LiveCancel).embedded().show(ui, &mut *shown.borrow_mut());
            if let Some(result) = output.closed {
                ended.set(Some(result));
            }
        });
        fixture.settle();
        let labels = labels.borrow().clone();
        let [ok, cancel, close, apply] = labels.as_slice() else { panic!("the dialog words") };
        assert!(fixture.by_label(ok.as_str()).is_some() && fixture.by_label(cancel.as_str()).is_some());
        assert!(fixture.by_label(apply.as_str()).is_none(), "LiveCancel has no Apply action");

        let before = model.borrow().calls();
        let snap = fixture.by_label("Snap").expect("the setting");
        rerun.set(true);
        fixture.click(&snap).settle();
        assert!(model.borrow().saved, "the edit reaches the model before closing: {answer:?}");
        assert_eq!(model.borrow().applies, before.1 + 1, "a second pass must not apply the edit again");
        assert_eq!(model.borrow().sets, before.0 + 1, "only the pass receiving input edits the model");
        assert!(closed.get().is_none(), "an edit keeps the window open");

        let before_close = model.borrow().calls();
        let label = match answer {
            Answer::Ok => Some(ok),
            Answer::Cancel => Some(cancel),
            Answer::Close => Some(close),
            Answer::Escape => None,
        };
        if let Some(label) = label {
            let button = fixture.by_label(label.as_str()).expect("the closing action");
            fixture.click(&button).settle();
        } else {
            fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
        }
        let expected = if matches!(answer, Answer::Ok) { Closed::Ok } else { Closed::Cancel };
        assert_eq!(closed.get(), Some(expected), "{answer:?} reports its semantic result");
        assert_eq!(model.borrow().calls(), before_close, "closing calls no model mutation: {answer:?}");
        assert!(model.borrow().saved, "the framework leaves restoration to the app");
    }
}

/// A host can omit Reset Section in either layout without leaving a hidden action behind.
#[trial]
fn an_unavailable_reset_section_cannot_reset_the_page_in_either_layout() {
    for layout in [PreferencesLayout::Paged, PreferencesLayout::Cards] {
        let model = Rc::new(RefCell::new(Model { draft: true, saved: true, ..Model::default() }));
        let shown = model.clone();
        let reset_label = Rc::new(RefCell::new(String::new()));
        let words = reset_label.clone();
        let mut state = PreferencesState::default();
        let mut fixture = Fixture::new(move |ui| {
            *words.borrow_mut() = Env::of(ui).words::<PreferencesWords>().reset_section.as_str().to_owned();
            let _ = PreferencesWindow::new(Bind::bound(&mut state))
                .mode(PreferencesMode::LiveCancel)
                .layout(layout)
                .embedded()
                .show(ui, &mut *shown.borrow_mut());
        });
        fixture.settle();
        let reset = fixture.by_label(reset_label.borrow().as_str()).expect("reset is available by default");
        let before = model.borrow().resets;
        fixture.click(&reset).settle();
        assert!(model.borrow().resets > before && !model.borrow().saved, "the default action resets and applies");

        model.borrow_mut().reset_disabled = true;
        fixture.settle();
        assert!(fixture.by_label(reset_label.borrow().as_str()).is_none(), "the host can omit Reset Section");
        let snap = fixture.by_label("Snap").expect("the setting remains editable");
        fixture.click(&snap).settle();
        let before = model.borrow().calls();
        fixture.click(&reset).settle();
        assert_eq!(model.borrow().calls(), before, "the omitted action has no hit target");
        assert!(model.borrow().saved, "the edited value stays applied");
    }
}
