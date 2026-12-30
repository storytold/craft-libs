//! A dialog with `outer_gesture`: the edits of its fields reach the app's undo history as one step, which OK keeps and
//! Cancel or Escape takes back.

use craft_behavior::Mixed;
use craft_host::target::Os;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::{Dialog, DialogPlacement};
use craft_ui::edit::{GestureHost, StepName, UndoMarks};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::{OuterEdit, take_output};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Context, Key, Modifiers, Pos2, Rect, Ui, ViewportInfo, vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TITLE: &str = "Grid Options";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Values {
    snap: bool,
    grid: bool,
}

/// A document with the history of an app: every applied edit records a step, and the history can fold or take back steps.
#[derive(Default)]
struct Doc {
    values: Values,
    steps: Vec<(Values, Option<String>)>,
}

impl Doc {
    fn set(&mut self, values: Values) {
        self.steps.push((self.values, None));
        self.values = values;
    }
}

impl UndoMarks for Doc {
    type Mark = usize;

    fn undo_mark(&self) -> usize {
        self.steps.len()
    }

    fn revert_to(&mut self, mark: usize) {
        if let Some((values, _)) = self.steps.get(mark) {
            self.values = *values;
        }
        self.steps.truncate(mark);
    }

    fn squash_since(&mut self, mark: usize, name: &StepName) {
        if self.steps.len() > mark {
            self.steps.truncate(mark + 1);
            self.steps[mark].1 = Some(name.label.to_string());
        }
    }
}

/// The app: its document and gesture host, the outer steps it read from the frame output, the dialog's open state and
/// the values its fields showed last.
#[derive(Default)]
struct App {
    doc: Doc,
    host: GestureHost<Doc>,
    outer: Vec<OuterEdit>,
    open: bool,
    shown: Vec<Option<Mixed<Arc<bool>>>>,
}

impl App {
    /// The app's end of frame: the frame output goes to its gesture host.
    fn drain(&mut self, ctx: &Context) {
        let output = take_output(ctx);
        self.outer.extend(output.outer_edits.iter().cloned());
        self.host.handle_output(&output, &mut self.doc);
    }
}

/// An open dialog with two check boxes over the document, whose events go to the app's gesture host.
fn dialog() -> (Fixture, Rc<RefCell<App>>) {
    let app = Rc::new(RefCell::new(App { open: true, ..App::default() }));
    let state = app.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut app = state.borrow_mut();
        app.drain(ui.ctx());
        let App { doc, host, open, shown, .. } = &mut *app;
        let values = doc.values;
        Dialog::new(TITLE)
            .opened(Bind::bound(open))
            .outer_gesture(true)
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                shown.clear();
                let snap = Checkbox::new(Bind::given(values.snap)).label("Snap").show(ui);
                shown.push(snap.shown.clone());
                for event in snap.events {
                    host.handle(doc, event, |doc, snap| doc.set(Values { snap, ..doc.values }));
                }
                let grid = Checkbox::new(Bind::given(values.grid)).label("Show Grid").show(ui);
                shown.push(grid.shown.clone());
                for event in grid.events {
                    host.handle(doc, event, |doc, grid| doc.set(Values { grid, ..doc.values }));
                }
            });
    });
    fixture.settle();
    (fixture, app)
}

/// Clicks both check boxes: two field edits inside the dialog.
fn edit_both(fixture: &mut Fixture, app: &Rc<RefCell<App>>) {
    for label in ["Snap", "Show Grid"] {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} check box is shown"));
        fixture.click(&target).settle();
    }
    let app = app.borrow();
    assert_eq!(app.doc.values, Values { snap: true, grid: true }, "each click edits the document");
    assert!(app.host.is_active(), "the dialog's gesture runs while it is open");
}

/// The outer steps in order, without their ids, and whether they all name one gesture.
fn outer_steps(app: &App) -> (Vec<&'static str>, bool) {
    let kind = |edit: &OuterEdit| match edit {
        OuterEdit::Begin { .. } => "Begin",
        OuterEdit::Commit { .. } => "Commit",
        OuterEdit::Cancel { .. } => "Cancel",
    };
    let id = |edit: &OuterEdit| match edit {
        OuterEdit::Begin { id, .. } | OuterEdit::Commit { id, .. } | OuterEdit::Cancel { id, .. } => Some(*id),
    };
    let one = app.outer.windows(2).all(|pair| id(&pair[0]) == id(&pair[1]));
    (app.outer.iter().map(kind).collect(), one)
}

/// Two field edits and OK: one outer `Begin` and `Commit`, and one undo step named by the dialog's title.
#[trial]
fn two_field_edits_and_ok_leave_one_undo_step_for_the_dialog() {
    let (mut fixture, app) = dialog();
    edit_both(&mut fixture, &app);
    let ok = fixture.by_label("OK").expect("the OK button is shown");
    fixture.click(&ok).settle();
    let mut app = app.borrow_mut();
    app.drain(fixture.ctx());
    assert!(!app.open, "OK closes the dialog");
    assert_eq!(outer_steps(&app), (vec!["Begin", "Commit"], true), "one outer gesture: {:?}", app.outer);
    assert!(!app.host.is_active(), "OK ends the dialog's gesture");
    assert_eq!(app.doc.steps, vec![(Values::default(), Some(TITLE.to_owned()))], "one step for the dialog, named by its title");
    assert_eq!(app.doc.values, Values { snap: true, grid: true }, "OK keeps both edits");
}

type Close<'a> = (&'a str, fn(&mut Fixture));

/// The same edits closed by Cancel or by Escape: the outer gesture is cancelled, the document is as before, and the
/// reopened dialog's fields show the values from before under a new outer gesture.
#[trial]
fn cancel_or_escape_takes_the_dialogs_field_edits_back() {
    let closes: [Close<'_>; 2] = [
        ("Cancel", |fixture| {
            let cancel = fixture.by_label("Cancel").expect("the Cancel button is shown");
            fixture.click(&cancel);
        }),
        ("Escape", |fixture| {
            fixture.key(Key::Escape, Modifiers::NONE);
        }),
    ];
    for (name, close) in closes {
        let (mut fixture, app) = dialog();
        edit_both(&mut fixture, &app);
        close(&mut fixture);
        fixture.settle();
        app.borrow_mut().drain(fixture.ctx());
        {
            let app = app.borrow();
            assert!(!app.open, "{name} closes the dialog");
            assert_eq!(outer_steps(&app), (vec!["Begin", "Cancel"], true), "{name}: one cancelled outer gesture: {:?}", app.outer);
            assert!(app.doc.steps.is_empty(), "{name} leaves no undo step: {:?}", app.doc.steps);
            assert_eq!(app.doc.values, Values::default(), "{name} restores both values");
        }
        app.borrow_mut().open = true;
        fixture.settle();
        let app = app.borrow();
        let before = Some(Mixed::Same(Arc::new(false)));
        assert_eq!(app.shown, vec![before.clone(), before], "{name}: the reopened fields show the values from before");
        assert_eq!(outer_steps(&app).0, vec!["Begin", "Cancel", "Begin"], "{name}: the reopened dialog begins a new gesture");
        assert!(matches!(app.outer[..], [OuterEdit::Begin { id: first, .. }, _, OuterEdit::Begin { id: second, .. }] if first != second));
    }
}

/// The app closing the dialog through its open binding takes the field edits back, as Cancel does.
#[trial]
fn a_close_through_the_open_binding_takes_the_dialogs_field_edits_back() {
    let (mut fixture, app) = dialog();
    edit_both(&mut fixture, &app);
    app.borrow_mut().open = false;
    // Past its exit fade the dialog shows nothing.
    fixture.settle();
    fixture.advance(1.0).idle(4);
    let mut app = app.borrow_mut();
    app.drain(fixture.ctx());
    assert!(!app.host.is_active(), "the close ends the dialog's gesture");
    assert!(app.doc.steps.is_empty(), "the close leaves no undo step: {:?}", app.doc.steps);
    assert_eq!(app.doc.values, Values::default(), "the close restores both values");
}

/// A tool window lets the user work elsewhere. Closing it must leave those edits in the document.
#[trial]
fn dialog_placement_keeps_edits_outside_a_modeless_dialog() {
    for embedded in [false, true] {
        let windows = craft_ui_test_kit::windows::Windows::new();
        windows.ctx.set_embed_viewports(embedded);
        let mut root = RootEnv::default();
        root.values.set(DialogPlacement::Viewport);
        windows.root_env(root);
        let mut app = App::default();
        let show = |mut open: bool| {
            windows.frame(vec![], vec![], |ui| {
                Dialog::new(TITLE).opened(Bind::bound(&mut open)).modeless().outer_gesture(true).show(ui, |ui, _| {
                    Checkbox::new(Bind::given(false)).label("Show Grid").show(ui);
                });
            });
        };
        show(true);
        app.drain(&windows.ctx);
        app.doc.set(Values { snap: true, ..app.doc.values });
        show(false);
        app.drain(&windows.ctx);
        assert!(app.doc.values.snap, "closing the tool leaves the document edit in place, embedded {embedded}");
        assert!(app.outer.is_empty(), "the tool holds no undo step, embedded {embedded}: {:?}", app.outer);
    }
}

/// An OS-framed window stands for the dialog's header, and the outer gesture still starts before the body's fields
/// run: two edits and OK leave one undo step named by the title, and Cancel takes the edits back.
#[trial]
fn an_os_framed_window_dialog_still_runs_its_outer_gesture() {
    for cancel in [false, true] {
        // The rule is the OS frame's: the shell runs on macOS whatever the OS the trial runs on, so the dialog
        // window opens with the system's decorations and title bar.
        let shell = craft_host::target::ShellInfo::default().os(Os::Mac).caps(craft_host::target::Caps::native(Os::Mac));
        let windows = craft_ui_test_kit::windows::Windows::with(craft_ui::runtime::InstallSpec::new(
            shell,
            Arc::new(craft_ui::testing::windows::FakeSystem::new()),
        ));
        let given = Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(900.0, 700.0));
        windows.child_info(ViewportInfo {
            inner_rect: Some(given),
            outer_rect: Some(given),
            native_pixels_per_point: Some(1.0),
            focused: Some(true),
            ..Default::default()
        });
        let app = Rc::new(RefCell::new(App { open: true, ..App::default() }));
        let state = Rc::clone(&app);
        let mut show = move |ui: &mut Ui| {
            let mut app = state.borrow_mut();
            app.drain(ui.ctx());
            let App { doc, host, open, .. } = &mut *app;
            let values = doc.values;
            Dialog::new(TITLE)
                .viewport()
                .opened(Bind::bound(open))
                .outer_gesture(true)
                .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
                .show(ui, |ui, _| {
                    let snap = Checkbox::new(Bind::given(values.snap)).label("Snap").show(ui);
                    for event in snap.events {
                        host.handle(doc, event, |doc, snap| doc.set(Values { snap, ..doc.values }));
                    }
                    let grid = Checkbox::new(Bind::given(values.grid)).label("Show Grid").show(ui);
                    for event in grid.events {
                        host.handle(doc, event, |doc, grid| doc.set(Values { grid, ..doc.values }));
                    }
                });
        };
        let place = |out: &craft_ui_test_kit::windows::Out, text: &str| {
            out.texts.iter().find_map(|(window, texts)| {
                texts
                    .iter()
                    .find(|painted| painted.text == text && painted.visible_bounds.is_positive())
                    .map(|painted| (*window, painted.visible_bounds.center()))
            })
        };
        let first = windows.frame(vec![], vec![], &mut show);
        let (window, builder) =
            first.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some(TITLE)).expect("the dialog opened a window");
        let window = *window;
        assert_eq!(builder.decorations, Some(true), "cancel {cancel}: the OS draws the window's frame and title bar");
        let mut out = first;
        for _ in 0..4 {
            out = windows.frame(vec![], vec![], &mut show);
        }
        let mut click = |text: &str| {
            let (at_window, at) = place(&out, text).unwrap_or_else(|| panic!("{text} shows"));
            assert_eq!(at_window, window, "cancel {cancel}: {text} shows in the dialog's window");
            for event in [pointer::moved(at), pointer::press(at), pointer::release(at)] {
                windows.send(window, vec![event]);
                out = windows.frame(vec![], vec![], &mut show);
            }
            for _ in 0..4 {
                out = windows.frame(vec![], vec![], &mut show);
            }
        };
        click("Snap");
        click("Show Grid");
        {
            let app = app.borrow();
            assert_eq!(app.doc.values, Values { snap: true, grid: true }, "cancel {cancel}: each click edits the document");
            assert!(app.host.is_active(), "cancel {cancel}: the dialog's gesture runs while it is open");
            assert_eq!(outer_steps(&app).0, vec!["Begin"], "cancel {cancel}: the gesture began before the fields ran: {:?}", app.outer);
        }
        click(if cancel { "Cancel" } else { "OK" });
        app.borrow_mut().drain(&windows.ctx);
        let app = app.borrow();
        assert!(!app.open, "cancel {cancel}: the button closes the dialog");
        if cancel {
            assert_eq!(outer_steps(&app), (vec!["Begin", "Cancel"], true), "Cancel: one cancelled outer gesture: {:?}", app.outer);
            assert!(app.doc.steps.is_empty(), "Cancel leaves no undo step: {:?}", app.doc.steps);
            assert_eq!(app.doc.values, Values::default(), "Cancel restores both values");
        } else {
            assert_eq!(outer_steps(&app), (vec!["Begin", "Commit"], true), "OK: one outer gesture: {:?}", app.outer);
            assert!(!app.host.is_active(), "OK ends the dialog's gesture");
            assert_eq!(app.doc.steps, vec![(Values::default(), Some(TITLE.to_owned()))], "one step for the dialog, named by its title");
            assert_eq!(app.doc.values, Values { snap: true, grid: true }, "OK keeps both edits");
        }
    }
}
