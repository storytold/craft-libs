//! A question opened over a dialog that stands in an OS window of its own shows and answers in that window.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::dialog::{Dialog, DialogHost, DialogId, DialogResult, DialogStack, PromptAnswer, PromptChoice, StackDialog, StandardPrompt, dialog_id};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::{pointer, trial};
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Key, Modifiers, Pos2, Rect, Ui, ViewportId, ViewportInfo, vec2};

const QUESTION: &str = "Reset the warnings?";
const NEXT_QUESTION: &str = "Reset the others too?";

/// A dialog in a window of its own, with a button that counts its clicks.
struct Settings {
    open: bool,
    clicks: usize,
}

impl StackDialog for Settings {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("settings")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let clicks = &mut self.clicks;
        let shown = Dialog::new("Settings")
            .viewport()
            .opened(Bind::bound(&mut self.open))
            .buttons([FooterButton::new("Close", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                ui.set_min_size(vec2(500.0, 300.0));
                if Button::new("Count").show(ui).clicked() {
                    *clicks += 1;
                }
            });
        shown.output.closed.map(|_| DialogResult::Cancel)
    }
}

/// The windows with the dialog open on a host, and the last frame's output.
struct Scene {
    windows: Windows,
    host: DialogHost,
    settings: DialogId,
    out: Out,
}

impl Scene {
    fn new() -> Self {
        let windows = Windows::new();
        let place = Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(700.0, 500.0));
        windows.child_info(ViewportInfo {
            inner_rect: Some(place),
            outer_rect: Some(place),
            native_pixels_per_point: Some(1.0),
            focused: Some(true),
            ..Default::default()
        });
        let mut host = DialogHost::new();
        let settings = host.open(Settings { open: true, clicks: 0 });
        let out = windows.frame(vec![], vec![], |ui| host.run(ui));
        let mut scene = Scene { windows, host, settings, out };
        scene.idle();
        scene
    }

    /// Runs a frame with `events` for the dialog's window.
    fn frame(&mut self, events: Vec<Event>) {
        let host = &mut self.host;
        self.out = self.windows.frame(vec![], events, |ui| host.run(ui));
    }

    fn idle(&mut self) {
        for _ in 0..4 {
            self.frame(vec![]);
        }
    }

    fn ask(&mut self, question: &str, parent: DialogId) -> DialogId {
        let prompt = StandardPrompt::custom(question.to_owned()).button(PromptChoice::Proceed, "Yes").button(PromptChoice::Cancel, "No");
        let id = self.host.open_child(prompt, parent);
        self.idle();
        id
    }

    /// The window that shows `text`, and where.
    fn place(&self, text: &str) -> Option<(ViewportId, Pos2)> {
        self.out.texts.iter().find_map(|(window, texts)| {
            texts
                .iter()
                .find(|painted| painted.text == text && painted.visible_bounds.is_positive())
                .map(|painted| (*window, painted.visible_bounds.center()))
        })
    }

    fn click(&mut self, text: &str) {
        let (_, at) = self.place(text).unwrap_or_else(|| panic!("{text} shows"));
        self.frame(vec![pointer::moved(at)]);
        self.frame(vec![pointer::press(at)]);
        self.frame(vec![pointer::release(at)]);
        self.idle();
    }

    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
        }
        self.idle();
    }

    fn answer(&mut self) -> Option<PromptChoice> {
        match self.host.take::<StandardPrompt>() {
            Some(DialogResult::Ok(PromptAnswer { choice, .. })) => Some(choice),
            _ => None,
        }
    }

    fn clicks(&self) -> Option<usize> {
        self.host.get::<Settings>().map(|settings| settings.clicks)
    }
}

/// The host's own window lies under the dialog's: drawn there, the question was covered while it held the input.
#[trial]
fn a_question_over_a_dialog_in_its_own_window_shows_and_answers_there() {
    type Answer = fn(&mut Scene);
    let answers: [(&str, Answer, PromptChoice); 4] = [
        ("a click on Yes", |scene| scene.click("Yes"), PromptChoice::Proceed),
        ("a click on No", |scene| scene.click("No"), PromptChoice::Cancel),
        ("Enter", |scene| scene.key(Key::Enter), PromptChoice::Proceed),
        ("Escape", |scene| scene.key(Key::Escape), PromptChoice::Cancel),
    ];
    let mut scene = Scene::new();
    let (window, _) = scene.place("Count").expect("the dialog shows");
    assert_ne!(window, ViewportId::ROOT, "the dialog has a window of its own");
    for (at, (how, answer, choice)) in answers.into_iter().enumerate() {
        scene.ask(QUESTION, scene.settings);
        assert_eq!(scene.place(QUESTION).map(|(shown, _)| shown), Some(window), "{how}: the question shows in the dialog's window");
        scene.click("Count");
        assert_eq!(scene.clicks(), Some(at), "{how}: the dialog waits for the answer");
        answer(&mut scene);
        assert_eq!(scene.answer(), Some(choice), "{how} answers the question");
        assert!(scene.place(QUESTION).is_none(), "{how} closes the question");
        scene.click("Count");
        assert_eq!(scene.clicks(), Some(at + 1), "{how}: the dialog takes input again");
    }
    scene.key(Key::Escape);
    assert_eq!(scene.clicks(), None, "Escape with no question open closes the dialog");
}

#[trial]
fn a_question_over_a_question_stands_in_the_same_window_and_closes_with_the_dialog() {
    let mut scene = Scene::new();
    let (window, _) = scene.place("Count").expect("the dialog shows");
    let first = scene.ask(QUESTION, scene.settings);
    // One prompt is open per instance, so the second question is another dialog type's.
    let second = SecondQuestion { open: true };
    scene.host.open_child(second, first);
    scene.idle();
    assert_eq!(scene.place(NEXT_QUESTION).map(|(shown, _)| shown), Some(window), "the second question shows in the same window");
    scene.key(Key::Escape);
    assert!(scene.place(NEXT_QUESTION).is_none(), "Escape answers the top question");
    assert_eq!(scene.place(QUESTION).map(|(shown, _)| shown), Some(window), "the first one still stands");

    assert!(scene.host.cancel_by_id(&scene.windows.ctx, scene.settings));
    scene.idle();
    assert!(scene.host.is_empty(), "the question closed with the dialog");
    assert!(scene.place(QUESTION).is_none());
}

/// A plain dialog that asks the second question.
struct SecondQuestion {
    open: bool,
}

impl StackDialog for SecondQuestion {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("second question")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = Dialog::prompt(NEXT_QUESTION)
            .opened(Bind::bound(&mut self.open))
            .buttons([FooterButton::new("Done", DialogRole::Accept)])
            .show(ui, |_, _| {});
        shown.output.closed.map(|_| DialogResult::Ok(()))
    }
}
