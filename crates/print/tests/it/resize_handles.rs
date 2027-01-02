use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_print::ui::{HostedPrint, PrintCorner, PrintLayout, PrintResize, PrintSheet, State};
use craft_ui::dialog::DialogHost;
use craft_ui::patterns::form_dialogs::DialogFields;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::load::SizedTexture;
use egui::{CursorIcon, Key, Modifiers, Rect, vec2};

const IMAGE: Rect = Rect::from_min_max(egui::Pos2::new(72.0, 72.0), egui::Pos2::new(272.0, 372.0));

const HANDLES: [(PrintCorner, &str, CursorIcon); 4] = [
    (PrintCorner::TopLeft, "Resize from top left", CursorIcon::ResizeNwSe),
    (PrintCorner::TopRight, "Resize from top right", CursorIcon::ResizeNeSw),
    (PrintCorner::BottomRight, "Resize from bottom right", CursorIcon::ResizeNwSe),
    (PrintCorner::BottomLeft, "Resize from bottom left", CursorIcon::ResizeNeSw),
];

struct Preview {
    fixture: Fixture,
    image: Rc<Cell<Rect>>,
    enabled: Rc<Cell<bool>>,
    present: Rc<Cell<bool>>,
    proposals: Rc<RefCell<Vec<PrintResize>>>,
    moves: Rc<Cell<usize>>,
}

fn preview(enabled: bool, initial: Rect) -> Preview {
    preview_in(PrintLayout::Panes, enabled, initial)
}

fn preview_in(layout: PrintLayout, enabled: bool, initial: Rect) -> Preview {
    preview_on_paper(layout, enabled, initial, vec2(612.0, 792.0))
}

fn preview_on_paper(layout: PrintLayout, enabled: bool, initial: Rect, paper: egui::Vec2) -> Preview {
    let image = Rc::new(Cell::new(initial));
    let enabled = Rc::new(Cell::new(enabled));
    let handles = enabled.clone();
    let present = Rc::new(Cell::new(true));
    let show_sheet = present.clone();
    let proposals = Rc::new(RefCell::new(Vec::new()));
    let moves = Rc::new(Cell::new(0));
    let (shown, record, record_moves) = (image.clone(), proposals.clone(), moves.clone());
    let mut host = DialogHost::new();
    host.open(HostedPrint::new(State::default(), DialogFields::default(), vec![]).layout(layout));
    let mut fixture = Fixture::new(move |ui| {
        let texture = SizedTexture::new(egui::TextureId::default(), vec2(10.0, 10.0));
        let sheet = PrintSheet::new(paper, shown.get(), texture, "Image size".into()).resize_handles(handles.get());
        if let Some(dialog) = host.get_mut::<HostedPrint>() {
            dialog.set_sheet(show_sheet.get().then_some(sheet));
        }
        host.run(ui);
        if let Some(dialog) = host.get_mut::<HostedPrint>() {
            record.borrow_mut().extend(dialog.take_resizes());
            record_moves.set(record_moves.get() + dialog.take_moves().into_iter().count());
        }
    });
    fixture.room(vec2(1400.0, 1000.0)).settle();
    Preview { fixture, image, enabled, present, proposals, moves }
}

#[trial]
fn the_opt_in_handles_are_named_and_use_the_diagonal_cursor() {
    for (enabled, image, visible) in [(false, IMAGE, false), (true, Rect::ZERO, false), (true, IMAGE, true)] {
        let mut p = preview(enabled, image);
        for (_, name, cursor) in HANDLES {
            let handle = p.fixture.by_label(name);
            assert_eq!(handle.is_some(), visible, "visibility of {name}");
            if let Some(handle) = handle {
                p.fixture.frame(vec![pointer::moved(handle.center())]).settle();
                assert_eq!(p.fixture.cursor_icon(), cursor, "cursor over {name}");
            }
        }
        if visible {
            let artwork = p.fixture.by_label("Image box").unwrap().center();
            p.fixture.frame(vec![pointer::moved(artwork)]).settle();
            assert_eq!(p.fixture.cursor_icon(), CursorIcon::Move);
        }
    }
}

#[trial]
fn a_resize_keeps_its_initial_anchor_through_feedback_and_off_paper_release() {
    let mut p = preview(true, IMAGE);
    let box_on_screen = p.fixture.by_label("Image box").unwrap().rect;
    let scale = box_on_screen.width() / IMAGE.width();
    let corner = p.fixture.by_label("Resize from bottom right").unwrap();
    let from = corner.center();
    p.fixture.click(&corner).settle();
    assert!(p.proposals.borrow().is_empty(), "a click only focuses the handle");

    let delta = vec2(50.0, 20.0);
    p.fixture.drag_hold_at(from, delta);
    let first = *p.proposals.borrow().last().expect("handle drag reports a proposal");
    assert!(!first.finished);
    assert_eq!(first.corner, PrintCorner::BottomRight);
    assert_eq!(first.corner.anchor(first.image), IMAGE.min);
    assert!((first.delta - delta / scale).length() < 0.1);

    // Simulate the host repainting the proposed larger image with its opposite corner fixed.
    p.image.set(Rect::from_min_size(IMAGE.min, IMAGE.size() * 1.5));
    let off_paper = vec2(500.0, 800.0);
    p.fixture.frame(vec![pointer::moved(from + off_paper)]);
    p.fixture.release_at(from + off_paper);
    let final_proposal = *p.proposals.borrow().last().expect("release reports the last displacement");
    assert!(final_proposal.finished && !final_proposal.cancelled);
    assert_eq!(final_proposal.image, IMAGE);
    assert!((final_proposal.delta - off_paper / scale).length() < 0.1);
    assert_eq!(p.moves.get(), 0, "a resize never also moves the whole image");
}

#[trial]
fn nonfinite_resize_updates_can_recover_but_an_overflowing_release_cancels_once() {
    // A synthetic host is allowed to supply any positive finite paper size. Keep the image
    // wholly inside that paper, yet make an off-paper release overflow in paper coordinates.
    let paper = vec2(f32::MAX / 2.0, f32::MAX / 2.0);
    let image = Rect::from_min_size(egui::Pos2::ZERO + paper * 0.125, paper * 0.375);
    let mut p = preview_on_paper(PrintLayout::Panes, true, image, paper);
    let scale = p.fixture.by_label("Image box").unwrap().rect.width() / image.width();
    let from = p.fixture.by_label("Resize from bottom right").unwrap().center();
    let finite = vec2(30.0, 15.0);
    let invalid = vec2((f32::MAX * scale) * 2.0, 0.0);
    assert!(invalid.is_finite() && !(invalid / scale).is_finite(), "the synthetic screen delta overflows only in paper points");

    p.fixture.drag_hold_at(from, finite);
    assert!(!p.proposals.borrow().last().expect("the gesture began").finished);
    let count = p.proposals.borrow().len();
    p.fixture.frame(vec![pointer::moved(from + invalid)]);
    assert_eq!(p.proposals.borrow().len(), count, "an invalid unfinished update emits no proposal");
    p.fixture.frame(vec![pointer::moved(from + finite * 1.5)]);
    let resumed = *p.proposals.borrow().last().expect("a valid update can resume the same gesture");
    assert!(!resumed.finished && !resumed.cancelled && resumed.delta.is_finite());
    assert!(p.proposals.borrow().len() > count);

    p.fixture.frame(vec![pointer::moved(from + invalid)]);
    p.fixture.release_at(from + invalid);
    let cancelled = *p.proposals.borrow().last().expect("release must end the gesture");
    assert!(cancelled.finished && cancelled.cancelled);
    assert_eq!(cancelled.image, image);
    assert_eq!(cancelled.corner, PrintCorner::BottomRight);
    assert_eq!(cancelled.delta, egui::Vec2::ZERO);
    p.fixture.settle();
    assert_eq!(p.proposals.borrow().iter().filter(|proposal| proposal.finished).count(), 1);

    // The next gesture has its own valid terminal proposal, not another cancellation
    // belonging to the previous one.
    p.fixture.drag_at(from, finite).settle();
    let completed = *p.proposals.borrow().last().expect("the next gesture completes");
    assert!(completed.finished && !completed.cancelled && completed.delta.is_finite());
    assert_eq!(p.proposals.borrow().iter().filter(|proposal| proposal.finished).count(), 2);
}

#[trial]
fn a_focused_corner_supports_proportional_keyboard_steps() {
    let mut p = preview(true, IMAGE);
    let corner = p.fixture.by_label("Resize from top left").unwrap();
    p.fixture.click(&corner).settle();
    assert!(p.fixture.focused().is_some(), "the handle can take keyboard focus");
    p.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let step = *p.proposals.borrow().last().expect("the arrow grows the image around the other corner");
    assert!(step.finished);
    assert_eq!(step.corner, PrintCorner::TopLeft);
    assert_eq!(step.corner.anchor(step.image), IMAGE.max);
    assert!(step.delta.x < 0.0 && step.delta.y < 0.0, "the selected corner moves away from the anchor");

    p.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let step = *p.proposals.borrow().last().unwrap();
    assert!(step.delta.x > 0.0 && step.delta.y > 0.0, "the selected corner moves back toward the anchor");
}

#[trial]
fn resize_labels_do_not_extend_the_public_dialog_word_set() {
    use craft_print::ui::PrintDialogWords;
    use craft_ui::runtime::env::WordSet as _;
    // Downstream exhaustive patterns must keep compiling, including the words! generation field.
    let PrintDialogWords {
        title: _,
        title_document: _,
        print: _,
        done: _,
        preview: _,
        printer_setup: _,
        image_box,
        sections: _,
        preset: _,
        custom: _,
        preset_name: _,
        save_preset: _,
        previous: _,
        next: _,
        sheet_of: _,
        __words: _,
    } = PrintDialogWords::english();
    assert_eq!(image_box.as_str(), "Image box");
}

#[trial]
fn page_down_scrolls_the_dialog_while_a_corner_is_focused() {
    let mut p = preview(true, IMAGE);
    p.fixture.room(vec2(1400.0, 320.0)).settle();
    let name = "Resize from top left";
    let corner = p.fixture.by_label(name).unwrap();
    p.fixture.click(&corner).settle();
    assert!(p.fixture.focused().is_some());
    let before = p.fixture.by_label(name).unwrap().center().y;
    p.fixture.key(Key::PageDown, Modifiers::NONE).settle();
    let after = p.fixture.by_label(name).unwrap().center().y;
    assert!(after < before, "Page Down should scroll the preview: {before} -> {after}");
    assert!(p.proposals.borrow().is_empty());
}

#[trial]
fn escape_ends_a_resize_and_restores_the_starting_box() {
    let mut p = preview(true, IMAGE);
    let from = p.fixture.by_label("Resize from bottom right").unwrap().center();
    p.fixture.drag_hold_at(from, vec2(50.0, 20.0));
    assert!(!p.proposals.borrow().last().unwrap().finished);
    p.fixture.key(Key::Escape, Modifiers::NONE).settle();
    let cancelled = *p.proposals.borrow().last().unwrap();
    assert!(cancelled.finished && cancelled.cancelled);
    assert_eq!(cancelled.image, IMAGE);
    assert_eq!(cancelled.delta, egui::Vec2::ZERO);
    assert_eq!(p.proposals.borrow().iter().filter(|proposal| proposal.finished).count(), 1);
}

#[trial]
fn a_small_image_keeps_a_movable_centre_between_the_handles() {
    let mut p = preview(true, Rect::from_min_size(IMAGE.min, vec2(18.0, 18.0)));
    let from = p.fixture.by_label("Image box").unwrap().center();
    p.fixture.drag_at(from, vec2(32.0, 20.0)).settle();
    assert!(p.moves.get() > 0);
    assert!(p.proposals.borrow().is_empty());
}

#[trial]
fn losing_resize_handles_ends_the_gesture_once() {
    for hide_image in [false, true] {
        let mut p = preview(true, IMAGE);
        let from = p.fixture.by_label("Resize from bottom right").unwrap().center();
        let delta = vec2(50.0, 20.0);
        p.fixture.drag_hold_at(from, delta);
        assert!(!p.proposals.borrow().last().expect("the gesture started").finished);

        if hide_image {
            p.image.set(Rect::ZERO);
        } else {
            p.enabled.set(false);
        }
        p.fixture.settle();
        assert!(
            p.fixture.by_label("Resize from bottom right").is_none(),
            "handle still in accessibility tree after loss: hide_image={hide_image}; proposals={:?}",
            *p.proposals.borrow()
        );
        let cancelled = *p.proposals.borrow().last().unwrap();
        assert!(cancelled.finished && cancelled.cancelled, "handle loss must end the active drag immediately");
        assert_eq!(cancelled.image, IMAGE);
        assert_eq!(cancelled.delta, egui::Vec2::ZERO);

        p.fixture.release_at(from + delta);
        p.image.set(IMAGE);
        p.enabled.set(true);
        p.fixture.settle();
        assert_eq!(p.proposals.borrow().iter().filter(|proposal| proposal.finished).count(), 1);
    }
}
#[trial]
fn removing_the_print_sheet_ends_the_corner_drag_once() {
    for layout in [PrintLayout::Panes, PrintLayout::Sections] {
        let mut p = preview_in(layout, true, IMAGE);
        let from = p.fixture.by_label("Resize from bottom right").expect("a sheet corner").center();
        let travel = vec2(50.0, 20.0);
        p.fixture.drag_hold_at(from, travel);
        assert!(!p.proposals.borrow().last().expect("the original drag began").finished);

        p.present.set(false);
        p.fixture.settle();
        assert!(p.fixture.by_label("Resize from bottom right").is_none(), "a removed sheet has no corner handles");
        let cancel = *p.proposals.borrow().last().unwrap();
        assert!(cancel.finished && cancel.cancelled, "the host receives a terminal cancellation while the sheet is absent");
        assert_eq!(cancel.image, IMAGE);
        assert_eq!(cancel.delta, egui::Vec2::ZERO);
        let after_cancel = p.proposals.borrow().len();

        p.fixture.release_at(from + travel);
        assert_eq!(p.proposals.borrow().len(), after_cancel, "release without a sheet emits nothing");
        let replacement = Rect::from_min_size(IMAGE.min + vec2(24.0, 36.0), IMAGE.size() * 0.8);
        p.image.set(replacement);
        p.present.set(true);
        p.fixture.settle();
        assert_eq!(p.proposals.borrow().len(), after_cancel, "the replacement cannot revive the old drag");

        let next = p.fixture.by_label("Resize from bottom right").expect("replacement corner").center();
        p.fixture.drag_at(next, travel).settle();
        let completed = *p.proposals.borrow().last().expect("a fresh drag completes");
        assert!(completed.finished && !completed.cancelled);
        assert_eq!(completed.image, replacement, "only the new sheet supplies the resize anchor");
    }
}
