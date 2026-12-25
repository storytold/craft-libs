//! The file panels of an app with no window.

use craft_dialogs::Answer;
use craft_dialogs::service::FileService;
use craft_host::{Files as _, PickRequest, Picked, Wake};
use craft_ui::testing::trial;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};
use std::path::PathBuf;

struct NoWindow;

impl HasWindowHandle for NoWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl HasDisplayHandle for NoWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

const NONE: Option<&NoWindow> = None;

/// Held panels show nothing for a pick asked inside a pass: it stays pending through the pumps
/// until `answer_next` answers it, with that answer. The scripted panel stands in for the native
/// one, which answers Unavailable with no window: a pick that reached it would take its answer. A
/// held pick that is forgotten stops being pending, and released panels show the next pick.
#[trial]
fn held_panels_keep_a_pick_for_the_next_forced_answer() {
    let (service, panels) = FileService::scripted(Wake::none(), [Answer::Paths(vec![PathBuf::from("/x/panel.png")])]);
    let mut panels = panels.held(true);
    let pick = service.pick(PickRequest::open("texture"));
    for _ in 0..3 {
        panels.pump(NONE);
    }
    assert_eq!(service.take_answer(pick), None, "the held pick waits for an answer");
    assert!(service.pending_pick().is_some(), "automation sees the pick waiting");

    let chosen = PathBuf::from("/x/forced.png");
    assert_eq!(service.answer_next(Picked::Paths(vec![chosen.clone()])), Ok(()));
    panels.pump(NONE);
    assert_eq!(service.take_answer(pick), Some(Picked::Paths(vec![chosen])), "the forced answer answers it, not the panel");

    let forgotten = service.pick(PickRequest::open("texture"));
    panels.pump(NONE);
    service.forget(forgotten);
    panels.pump(NONE);
    assert!(service.pending_pick().is_none(), "a forgotten held pick waits no more");

    panels.set_held(false);
    let shown = service.pick(PickRequest::open("texture"));
    panels.pump(NONE);
    assert_eq!(service.take_answer(shown), Some(Picked::Paths(vec![PathBuf::from("/x/panel.png")])), "released panels show the pick");
}
