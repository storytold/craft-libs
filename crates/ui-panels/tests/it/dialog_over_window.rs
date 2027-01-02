//! A question opened over a dialog that stands in an OS window of its own shows and answers in that window.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::dialog::{
    ChildDialog, Dialog, DialogHost, DialogId, DialogResult, DialogStack, PromptAnswer, PromptChoice, StackDialog, StandardPrompt, dialog_id,
};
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
    /// Finishes at its next show.
    finish: bool,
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
        (self.finish || shown.output.closed.is_some()).then_some(DialogResult::Cancel)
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
        let settings = host.open(Settings { open: true, clicks: 0, finish: false });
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
        let (window, at) = self.place(text).unwrap_or_else(|| panic!("{text} shows"));
        for event in [pointer::moved(at), pointer::press(at), pointer::release(at)] {
            self.windows.send(window, vec![event]);
            self.frame(vec![]);
        }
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

/// A dialog in a window of its own, opened over another, that asks for the second question once told.
struct Inner {
    open: bool,
    ask: bool,
}

impl StackDialog for Inner {
    type Result = usize;

    fn id(&self) -> DialogId {
        dialog_id("inner")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<usize>> {
        let shown = Dialog::new("Inner").viewport().opened(Bind::bound(&mut self.open)).show(ui, |ui, _| {
            ui.set_min_size(vec2(500.0, 300.0));
            Button::new("Inner button").show(ui);
        });
        shown.output.closed.map(|_| DialogResult::Cancel)
    }

    fn take_child(&mut self) -> Option<ChildDialog> {
        std::mem::take(&mut self.ask).then(|| ChildDialog::new(SecondQuestion { open: true }))
    }
}

#[trial]
fn a_question_over_a_window_opened_from_a_window_shows_in_the_topmost() {
    ask_over_inner_window(Scene::new());
}

/// The app prefers separate windows, but a hosted question belongs to the window that asked it.
#[trial]
fn a_hosted_question_stays_in_its_parents_window_when_windows_are_preferred() {
    use craft_ui::dialog::DialogPlacement;
    use craft_ui::runtime::env::RootEnv;

    let scene = Scene::new();
    let mut root = RootEnv::default();
    root.values.set(DialogPlacement::Viewport);
    scene.windows.root_env(root);
    ask_over_inner_window(scene);
}

/// An explicit child window opens separately. Its own question stays inside it.
fn ask_over_inner_window(mut scene: Scene) {
    let (outer, _) = scene.place("Count").expect("the dialog shows");
    let inner = scene.host.open_child(Inner { open: true, ask: false }, scene.settings);
    scene.idle();
    let (window, _) = scene.place("Inner button").expect("the inner dialog shows");
    assert!(window != outer && window != ViewportId::ROOT, "the inner dialog has a window of its own");
    scene.ask(QUESTION, inner);
    assert_eq!(scene.place(QUESTION).map(|(shown, _)| shown), Some(window), "the question shows over the dialog that asked");
    scene.click("Yes");
    assert_eq!(scene.answer(), Some(PromptChoice::Proceed));
    assert!(scene.place(QUESTION).is_none() && scene.host.is_open::<Inner>(), "only the question closed");
}

#[trial]
fn a_question_cancelled_from_outside_and_asked_again_at_once_starts_anew() {
    let mut scene = Scene::new();
    scene.ask(QUESTION, scene.settings);
    scene.key(Key::Tab);
    scene.key(Key::Enter);
    assert_eq!(scene.answer(), Some(PromptChoice::Cancel), "Tab moves to No");

    let asked = scene.ask(QUESTION, scene.settings);
    scene.key(Key::Tab);
    assert!(scene.host.cancel_by_id(&scene.windows.ctx, asked));
    scene.ask(QUESTION, scene.settings);
    scene.key(Key::Enter);
    assert_eq!(scene.answer(), Some(PromptChoice::Proceed), "the question asked again starts on its default button");
}

#[trial]
fn a_dialog_that_finishes_drops_what_the_dialogs_over_it_ask_for() {
    let mut scene = Scene::new();
    scene.host.cancel_by_id(&scene.windows.ctx, scene.settings);
    let below = scene.host.open(SecondQuestion { open: true });
    let opening = scene.host.open_serial(below);
    scene.settings = scene.host.open(Settings { open: true, clicks: 0, finish: false });
    scene.host.open_child(Inner { open: true, ask: false }, scene.settings);
    scene.idle();
    scene.host.get_mut::<Inner>().expect("the inner dialog is open").ask = true;
    scene.host.get_mut::<Settings>().expect("the dialog is open").finish = true;
    scene.idle();
    assert!(scene.host.take::<Settings>().is_some(), "the dialog finished");
    assert!(scene.host.take::<Inner>().is_some(), "the one over it closed with it");
    assert!(!scene.host.is_open::<Settings>() && !scene.host.is_open::<Inner>());
    assert_eq!(scene.host.open_serial(below), opening, "the question it asked for replaced nothing");
}

/// A failed window is not the user's acknowledgement. The alert stays on its opener until answered.
#[trial]
fn a_refused_alert_waits_for_the_user_on_its_layer_and_retries_when_reopened() {
    use craft_ui::contract::Role;
    use craft_ui::dialog::{Alert, DialogPlacement, HostedAlert};
    use craft_ui::runtime::env::RootEnv;

    let alert = || HostedAlert::new(Alert::new("Could not save", "Choose a different path.").ok_label("Dismiss"));
    let setup = || {
        let windows = Windows::new();
        let mut root = RootEnv::default();
        root.values.set(DialogPlacement::Viewport);
        windows.root_env(root);
        let mut host = DialogHost::new();
        host.open(alert());
        (windows, host)
    };
    let (windows, mut host) = setup();
    let first = windows.frame(vec![], vec![], |ui| host.run(ui));
    let child = first.builders.iter().find(|(_, spec)| spec.title.as_deref() == Some("Could not save")).expect("the window opens").0;
    let (windows, mut host) = setup();
    windows.refuse(child);
    windows.focus(ViewportId::ROOT);
    let escape = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    for opening in 1..=3 {
        let mut out = windows.frame(vec![], vec![], |ui| host.run(ui));
        for _ in 0..4 {
            assert!(host.is_open::<HostedAlert>(), "a refused window did not answer the alert");
            out = windows.frame(vec![], vec![], |ui| host.run(ui));
        }
        let (_, tree) = out.trees.iter().find(|(id, _)| *id == ViewportId::ROOT).expect("the opener has a tree");
        assert!(tree.with_role(Role::BUTTON).iter().any(|button| tree.name_of(*button) == Some("Dismiss")));
        assert_eq!(windows.refused_attempts(child), opening, "the window is tried once per opening");
        windows.frame(vec![escape(true)], vec![], |ui| host.run(ui));
        assert_eq!(host.take::<HostedAlert>(), Some(DialogResult::Ok(())), "Escape answers opening {opening}");
        // A second alert can replace the first before key-up, without an empty frame between them.
        if opening == 1 {
            host.open(alert());
        }
        windows.frame(vec![escape(false)], vec![], |ui| host.run(ui));
        if opening == 2 {
            host.open(alert());
        }
    }
}

/// A modal route observed through the actual key capture path, either in a native dialog window
/// or as a child in that window. Each opening keeps a separate count.
struct ShortcutDialog {
    key: &'static str,
    open: bool,
    native: bool,
    tool: bool,
    hits: usize,
}

impl StackDialog for ShortcutDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(self.key)
    }

    fn instance(&self) -> Option<DialogId> {
        Some(self.id())
    }

    fn modeless(&self) -> bool {
        self.tool
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let dialog = Dialog::new(self.key).opened(Bind::bound(&mut self.open));
        let dialog = if self.native { dialog.viewport() } else { dialog };
        let dialog = if self.tool { dialog.modeless() } else { dialog };
        let hits = &mut self.hits;
        let shown = dialog.show(ui, |ui, _| {
            ui.set_min_width(280.0);
            if craft_ui::runtime::overlay::drawing_top_modal(ui.ctx()) && !craft_ui::runtime::measure::active(ui.ctx()) && !ui.is_sizing_pass() {
                let owner = ui.id().with("route-test-key");
                let chord = craft_keymap::Chord::new(craft_keymap::Mods::ALT, craft_keymap::Key::P);
                craft_ui::runtime::keys::capture(ui.ctx(), owner, chord);
                if craft_ui::runtime::keys::take_claimed(ui.ctx(), owner, chord) {
                    *hits += 1;
                }
            }
            Button::new("A control").show(ui);
        });
        shown.output.closed.map(|_| DialogResult::Cancel)
    }
}

#[trial]
fn a_native_window_modal_keeps_its_chord_until_a_live_modal_child_owns_it() {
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
    let parent = host.open(ShortcutDialog { key: "Parent", open: true, native: true, tool: false, hits: 0 });
    let idle = |host: &mut DialogHost| {
        for _ in 0..4 {
            windows.frame(vec![], vec![], |ui| host.run(ui));
        }
    };
    let chord_frame = |host: &mut DialogHost, pressed| {
        let key = Event::Key { key: Key::P, physical_key: None, pressed, repeat: false, modifiers: Modifiers::ALT };
        windows.frame(vec![], vec![key], |ui| host.run(ui));
    };
    let hits = |host: &DialogHost, id| host.get_by_id::<ShortcutDialog>(id).expect("live opening").hits;
    idle(&mut host);
    chord_frame(&mut host, true);
    chord_frame(&mut host, false);
    assert_eq!(hits(&host, parent), 1, "the native parent captures the chord");

    let tool = host.open_child(ShortcutDialog { key: "Tool", open: true, native: false, tool: true, hits: 0 }, parent);
    idle(&mut host);
    chord_frame(&mut host, true);
    chord_frame(&mut host, false);
    assert_eq!(hits(&host, parent), 2, "the modeless child in the parent's window supplies no modal veto");
    assert_eq!(hits(&host, tool), 0);

    let child = host.open_child(ShortcutDialog { key: "Child", open: true, native: false, tool: false, hits: 0 }, parent);
    chord_frame(&mut host, true);
    assert_eq!(hits(&host, parent), 2, "the previous viewport overlay cannot deliver the handoff key to the covered parent");
    chord_frame(&mut host, false);
    idle(&mut host);
    chord_frame(&mut host, true);
    chord_frame(&mut host, false);
    assert_eq!(hits(&host, child), 1, "the live modal child captures in the parent's OS window");
    assert_eq!(hits(&host, parent), 2);

    assert!(host.cancel_by_id(&windows.ctx, child));
    idle(&mut host);
    chord_frame(&mut host, true);
    chord_frame(&mut host, false);
    assert_eq!(hits(&host, parent), 3, "coverage is restored even while the modeless tool is still open");
    assert_eq!(hits(&host, tool), 0);
}
