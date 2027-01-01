//! Delete Workspace's Alt keys: Alt+W focuses the list and Alt+D presses Delete, never on macOS
//! (storytold/photocraft#30180).

use craft_behavior::dock::{Workspace, WorkspaceChrome, WorkspaceKeeps, WorkspaceSet};
use craft_host::target::Os;
use craft_ui::contract::Role;
use craft_ui::patterns::dock::DeleteWorkspaceDialog;
use craft_ui::testing::input::{key_press, text};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The dialog on `os` over `saved`, the last of them current, and what it has answered.
fn dialog(os: Os, saved: &[&str]) -> (Fixture, Rc<RefCell<Vec<String>>>) {
    let mut set = WorkspaceSet::<u32>::new(Vec::new());
    for name in saved {
        set.save(name, Workspace::default(), WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    }
    let answers: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = answers.clone();
    let mut fixture = Fixture::new(move |ui| seen.borrow_mut().extend(DeleteWorkspaceDialog::new(&set).show(ui).accepted));
    fixture.os(os);
    // Wide enough to show every label whole.
    fixture.room(Vec2::new(900.0, 700.0));
    fixture.idle(30);
    (fixture, answers)
}

/// `key` with `modifiers`, as a keyboard sends it: the press carries the text it would type.
fn press(fixture: &mut Fixture, key: Key, modifiers: Modifiers, typed: &str) {
    fixture.frame(vec![key_press(key, modifiers), text(typed)]).idle(10);
}

fn focused(fixture: &Fixture) -> Option<String> {
    fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned)
}

/// Moves the focus from the list to Cancel.
fn focus_cancel(fixture: &mut Fixture) {
    for _ in 0..4 {
        if focused(fixture).as_deref() == Some("Cancel") {
            return;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(10);
    }
    panic!("Tab reaches Cancel");
}

/// The underlined text of the frame, each with the text it is part of.
fn underlined(fixture: &mut Fixture) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for shape in fixture.frame_shapes() {
        if let egui::Shape::Text(text) = shape {
            let job = &text.galley.job;
            for section in job.sections.iter().filter(|section| !section.format.underline.is_empty()) {
                found.push((job.text[section.byte_range.start.0..section.byte_range.end.0].to_owned(), job.text.clone()));
            }
        }
    }
    found.sort();
    found
}

/// Saved workspaces whose names start with the letters, so a letter that reached the list would pick one of them.
const SAVED: &[&str] = &["Alpha", "Draft", "Web", "Mine"];

#[trial]
fn alt_w_focuses_the_list_and_only_alt_d_deletes() {
    for os in [Os::Windows, Os::Linux] {
        let (mut fixture, answers) = dialog(os, SAVED);
        focus_cancel(&mut fixture);
        press(&mut fixture, Key::W, Modifiers::NONE, "w");
        press(&mut fixture, Key::D, Modifiers::NONE, "d");
        // AltGr arrives as Ctrl with Alt.
        press(&mut fixture, Key::W, Modifiers::CTRL | Modifiers::ALT, "");
        press(&mut fixture, Key::D, Modifiers::CTRL | Modifiers::ALT, "");
        assert_eq!(focused(&fixture).as_deref(), Some("Cancel"), "{os:?}: a letter without Alt alone moves nothing");
        assert!(answers.borrow().is_empty(), "{os:?}: and deletes nothing");
        // Alt goes down before the letter, as on a keyboard. The second Alt+W finds the list focused.
        fixture.hold(Modifiers::ALT).idle(10);
        for _ in 0..2 {
            press(&mut fixture, Key::W, Modifiers::ALT, "w");
            assert_eq!(focused(&fixture).as_deref(), Some("Workspace"), "{os:?}: Alt+W focuses the list");
            assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "{os:?}: and leaves it closed");
        }
        press(&mut fixture, Key::D, Modifiers::ALT, "d");
        assert_eq!(*answers.borrow(), ["alpha"], "{os:?}: Alt+D deletes the pick, which no letter changed");

        let (mut fixture, answers) = dialog(os, SAVED);
        focus_cancel(&mut fixture);
        press(&mut fixture, Key::D, Modifiers::ALT, "d");
        assert_eq!(*answers.borrow(), ["alpha"], "{os:?}: Alt+D deletes from Cancel too");
    }
}

#[trial]
fn alt_d_does_nothing_where_delete_is_greyed_or_on_macos() {
    for (os, saved) in [(Os::Windows, &["Mine"][..]), (Os::Mac, SAVED)] {
        let (mut fixture, answers) = dialog(os, saved);
        focus_cancel(&mut fixture);
        press(&mut fixture, Key::D, Modifiers::ALT, "d");
        assert!(answers.borrow().is_empty(), "{os:?}");
        assert!(fixture.by_label("Cancel").is_some(), "{os:?}: the dialog stays open");
        press(&mut fixture, Key::W, Modifiers::ALT, "w");
        let reached = if os == Os::Mac { "Cancel" } else { "Workspace" };
        assert_eq!(focused(&fixture).as_deref(), Some(reached), "{os:?}");
    }
}

#[trial]
fn the_letters_are_underlined_while_alt_is_held() {
    let (mut fixture, _) = dialog(Os::Windows, SAVED);
    assert!(underlined(&mut fixture).is_empty(), "no underline without Alt");
    fixture.hold(Modifiers::ALT).idle(10);
    let expected = [("D", "Delete"), ("W", "Workspace")].map(|(letter, label)| (letter.to_owned(), label.to_owned()));
    assert_eq!(underlined(&mut fixture), expected);
    assert!(fixture.by_label("Cancel").is_some(), "Cancel stays, without a letter");
    // The label's rect clips its paint, so the line under the W has to lie inside it to show.
    let shapes = fixture.frame_clipped_shapes();
    let (clip, name) = shapes
        .iter()
        .find_map(|(clip, shape)| match shape {
            egui::Shape::Text(text) if text.galley.text() == "Workspace" => Some((*clip, shape.visual_bounding_rect())),
            _ => None,
        })
        .expect("the list's label");
    let line = shapes
        .iter()
        .filter(|(at, shape)| *at == clip && !matches!(shape, egui::Shape::Text(_)))
        .map(|(_, shape)| shape.visual_bounding_rect())
        .find(|rect| rect.is_finite() && rect.height() <= 2.0 && rect.width() > 2.0)
        .expect("a line under the W");
    assert!(clip.y_range().contains(line.top()) && clip.y_range().contains(line.bottom()), "the line {line:?} lies inside the clip {clip:?}");
    assert!(line.right() < name.center().x && line.center().y > name.center().y, "the line {line:?} lies under the start of {name:?}");
    let (mut mac, _) = dialog(Os::Mac, SAVED);
    mac.hold(Modifiers::ALT).idle(10);
    assert!(underlined(&mut mac).is_empty(), "macOS shows no letters");
}
