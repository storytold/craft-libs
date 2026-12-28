//! The question before a plug-in is installed.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::PointerButton;
use craft_plugin_ui::ui::{InstallPrompt, PromptText};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Event, Key, Modifiers, ViewportId, vec2};
use serde_json::json;

/// The open question in its host.
struct Rig {
    fixture: Fixture,
    host: Rc<RefCell<DialogHost>>,
}

impl Rig {
    fn open(prompt: InstallPrompt) -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = host.clone();
        host.borrow_mut().open(prompt);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(vec2(900.0, 700.0)).frame(vec![Event::WindowFocused(true)]);
        fixture.settle();
        Rig { fixture, host }
    }

    /// Lets the wait of OK run out.
    fn wait(&mut self) {
        self.fixture.advance(1.0).idle(1).settle();
    }

    #[track_caller]
    fn find(&self, label: &str) -> Target {
        self.fixture.by_label(label).unwrap_or_else(|| panic!("nothing is named `{label}`"))
    }

    #[track_caller]
    fn click(&mut self, label: &str) {
        let target = self.find(label);
        self.fixture.click(&target).settle();
    }

    fn tab_to_ok(&mut self) {
        let ok = self.find("OK").node;
        for _ in 0..4 {
            if self.fixture.tree().focused_key() == ok {
                break;
            }
            self.fixture.key(Key::Tab, Modifiers::NONE).settle();
        }
        assert_eq!(self.fixture.tree().focused_key(), ok, "Tab focuses OK");
    }

    fn is_open(&self) -> bool {
        self.host.borrow().is_open::<InstallPrompt>()
    }

    fn answer(&mut self) -> Option<DialogResult<()>> {
        self.host.borrow_mut().take::<InstallPrompt>()
    }
}

fn prompt() -> InstallPrompt {
    InstallPrompt::new(1, "Install Plug-in", PromptText::filled("Install “{name}”?", &[("name", "Grid")]))
}

#[trial]
fn ok_answers_only_after_its_wait() {
    let mut rig = Rig::open(prompt());
    rig.click("OK");
    assert!(rig.is_open(), "a click meant for what was there before installs nothing");
    rig.wait();
    rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(rig.is_open(), "Enter does not answer OK without the focus");
    rig.tab_to_ok();
    rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(matches!(rig.answer(), Some(DialogResult::Ok(()))));

    // A question that takes the place of one whose OK was ready.
    let mut rig = Rig::open(prompt());
    rig.wait();
    rig.host.borrow_mut().cancel::<InstallPrompt>(rig.fixture.ctx());
    rig.host.borrow_mut().open(InstallPrompt::new(2, "Install Plug-in", PromptText::words("Install another?")));
    rig.fixture.settle();
    rig.click("OK");
    assert!(rig.is_open(), "its OK waits too");

    let mut rig = Rig::open(prompt());
    rig.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(matches!(rig.answer(), Some(DialogResult::Cancel)), "leaving does not wait");
}

#[trial]
fn an_injected_press_leaves_the_question_open() {
    let mut rig = Rig::open(prompt());
    rig.wait();
    let at = rig.find("OK").rect.center();
    WindowHost::of(rig.fixture.ctx()).inject_click(ViewportId::ROOT, at, PointerButton::Primary, 1, Default::default(), false);
    rig.fixture.run_injected().settle();
    assert!(rig.is_open());
    let refused = |rig: &Rig| rig.host.borrow_mut().get_mut::<InstallPrompt>().expect("the question is open").take_refused();
    assert!(refused(&rig) && !refused(&rig), "the app is told once");
    assert!(!rig.host.borrow_mut().confirm::<InstallPrompt>(rig.fixture.ctx()), "automation cannot confirm it");
    rig.tab_to_ok();
    // Decode the automation key name as WindowHost's key type.
    let enter = serde_json::from_value(json!("Enter")).expect("an injectable key");
    WindowHost::of(rig.fixture.ctx()).inject_key(ViewportId::ROOT, enter, Default::default(), false);
    rig.fixture.run_injected().settle();
    assert!(rig.is_open(), "an injected Enter on OK leaves the question open");
    assert!(refused(&rig), "the app is told about the injected Enter");
    rig.wait();
    rig.click("OK");
    assert!(matches!(rig.answer(), Some(DialogResult::Ok(()))), "the person still can");
}

#[trial]
fn a_question_automation_asked_has_no_ok() {
    let mut rig = Rig::open(prompt().asked_by_automation("Choose Install Plug-in… yourself."));
    rig.wait();
    rig.find("Choose Install Plug-in… yourself.");
    rig.click("OK");
    assert!(rig.is_open());
    rig.click("Cancel");
    assert!(matches!(rig.answer(), Some(DialogResult::Cancel)));
}

/// A manifest's texts show their hidden characters, and none is read as a placeholder of the app's words.
#[trial]
fn the_manifests_texts_are_shown_as_they_are_written() {
    let rig = Rig::open(
        prompt()
            .paragraph([PromptText::filled("ID: {id}, {version}", &[("id", "a\u{202E}b"), ("version", "{id}")])])
            .paragraph([])
            .permissions([PromptText::words("Show a panel"), PromptText::listed("Run: {ids}", "ids", &["edit.undo", "x\ny"])]),
    );
    let text = |wanted: &str| rig.fixture.texts().iter().any(|text| text.text.contains(wanted));
    assert!(text("ID: a\\u{202E}b, {id}"));
    assert!(text("• Show a panel") && text("• Run: edit.undo, x\\u{000A}y"));
}

#[trial]
fn command_ids_are_shown_in_full() {
    let prefix = "a".repeat(70);
    let first = format!("{prefix}1");
    let second = format!("{prefix}2");
    let rig = Rig::open(prompt().permissions([PromptText::listed("Run: {ids}", "ids", &[&first, &second])]));
    let texts = rig.fixture.texts();
    assert!(texts.iter().any(|text| text.text.contains(&first) && text.text.contains(&second)));
}
