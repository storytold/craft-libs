//! Rotate View has a hand with a curved arrow, selected or held, at rest and during the drag (#18743).

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, Cursor, CursorPriority, PaintedCursor};
use craft_host::target::{Backend, Os, ShellInfo};
use craft_theme::{Contrast, Mode};
use craft_ui::canvas::{Canvas, CanvasTool, HandTool, Momentary, MomentaryCommands, NavigationOptions, NoTool, RotateViewTool, ToolHost, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::primitives::{DrawingCursorLook, painted_image};
use craft_ui::runtime::commands::FirePhase;
use craft_ui::runtime::cursor::{self, CursorBitmap};
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, Frames, install_spec, pointer, trial};
use egui::{Pos2, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

struct Rig {
    fixture: Fixture,
    cursor: Rc<RefCell<Option<Cursor>>>,
    room: Rc<Cell<Rect>>,
}

impl Rig {
    fn new(mut tool: impl CanvasTool + 'static, held_rotate: bool) -> Self {
        let cursor = Rc::new(RefCell::new(None));
        let room = Rc::new(Cell::new(Rect::NOTHING));
        let (shown_cursor, shown_room) = (Rc::clone(&cursor), Rc::clone(&room));
        let mut momentary = Momentary::new(NavigationOptions::default());
        if held_rotate {
            momentary.fired(MomentaryCommands::RotateView, FirePhase::Press);
        }
        let mut view = None::<CanvasView>;
        let mut fixture = Fixture::new(move |ui| {
            let current = view.unwrap_or_else(|| CanvasView::new(ui.available_rect_before_wrap(), Point::new(600.0, 450.0), 0.5));
            let mut reply = None;
            let shown = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    shown_room.set(pass.rect);
                    reply = Some(ToolHost::new().momentary(&mut momentary).run(ui, &pass, &mut tool));
                }
            });
            let reply = reply.unwrap_or_default();
            view = Some(reply.view.or(shown.output.view).unwrap_or(current));
            shown_cursor.replace(reply.cursor);
        });
        fixture.settle();
        Self { fixture, cursor, room }
    }

    fn check_gesture(&mut self, expected: PaintedCursor) {
        let at = self.room.get().center();
        let to = at + egui::vec2(50.0, 40.0);
        for (stage, events) in [
            ("idle", vec![pointer::moved(at)]),
            ("pressed", vec![pointer::press(at)]),
            ("dragging", vec![pointer::moved(to)]),
            ("released", vec![pointer::release(to)]),
        ] {
            self.fixture.frame(events);
            assert_eq!(*self.cursor.borrow(), Some(Cursor::Painted(expected.clone())), "the cursor while {stage}");
        }
    }
}

#[trial]
fn selected_and_held_rotate_view_have_their_own_cursor_and_hand_keeps_its_cursor() {
    Rig::new(RotateViewTool::default(), false).check_gesture(PaintedCursor::RotateView);
    Rig::new(NoTool, true).check_gesture(PaintedCursor::RotateView);
    Rig::new(HandTool::new(NavigationOptions::default()), false).check_gesture(PaintedCursor::Hand);
}

fn pixel(image: &CursorBitmap, x: i32, y: i32) -> [u8; 4] {
    let (x, y) = (i32::from(image.hotspot[0]) + x, i32::from(image.hotspot[1]) + y);
    if x < 0 || y < 0 || x >= i32::from(image.size[0]) || y >= i32::from(image.size[1]) {
        return [0; 4];
    }
    let index = (y as usize * usize::from(image.size[0]) + x as usize) * 4;
    image.rgba.get(index..index + 4).expect("one cursor pixel").try_into().expect("four channels")
}

fn vertical_reach(image: &CursorBitmap) -> (i32, i32) {
    image.rgba.as_chunks::<4>().0.iter().enumerate().filter(|(_, pixel)| pixel[3] > 128).fold((0, 0), |(top, bottom), (index, _)| {
        let y = (index / usize::from(image.size[0])) as i32 - i32::from(image.hotspot[1]);
        (top.min(y), bottom.max(y))
    })
}

#[trial]
fn rotate_view_art_adds_an_arrow_above_the_hand_and_keeps_the_hotspot_in_the_hand() {
    for mode in [Mode::Light, Mode::Dark] {
        for look in [DrawingCursorLook::Themed, DrawingCursorLook::Monochrome] {
            let mut fixture = Fixture::new(|_| {});
            fixture.theme(mode, Contrast::Standard).root_value(look).settle();
            let env = Env::of_root(fixture.ctx());
            for scale in [1.0, 1.25, 2.0] {
                let hand = painted_image(&env, &PaintedCursor::Hand, scale).expect("the hand image");
                let rotate = painted_image(&env, &PaintedCursor::RotateView, scale).expect("the Rotate View image");
                let (hand_top, hand_bottom) = vertical_reach(&hand);
                let (rotate_top, rotate_bottom) = vertical_reach(&rotate);
                assert!((hand_top - rotate_top) as f32 > 5.0 * scale, "the arrow is above the fingertips at scale {scale}");
                assert_eq!(rotate_bottom, hand_bottom, "the palm ends at the same point");
                assert!(pixel(&rotate, 0, 0)[3] > 128, "the hotspot is on the hand");
                let reach = (12.0 * scale) as i32;
                for y in 0..=reach {
                    for x in -reach..=reach {
                        assert_eq!(pixel(&rotate, x, y), pixel(&hand, x, y), "the existing hand at {x},{y}, scale {scale}");
                    }
                }
            }
        }
    }
}

#[trial]
fn the_rotate_view_cursor_image_is_identical_while_idle_and_pressed() {
    for scale in [1.0, 2.0] {
        let mut frames = Frames::uninstalled();
        let mut spec = install_spec();
        spec.shell_info = ShellInfo::default().os(Os::Linux).backend(Backend::X11);
        craft_ui::install(&frames.ctx, spec).expect("install the cursor runtime");
        frames.pixels_per_point(scale);
        let at = Pos2::new(100.0, 100.0);
        let show = |ui: &mut egui::Ui| cursor::request(ui.ctx(), PaintedCursor::RotateView.into(), CursorPriority::Tool);
        frames.frame(vec![pointer::moved(at)], show);
        let idle = frames.cursor_image().expect("the idle cursor image").clone();
        frames.frame(vec![pointer::press(at)], show);
        let pressed = frames.cursor_image().expect("the pressed cursor image");
        assert_eq!(pressed.size, idle.size);
        assert_eq!(pressed.hotspot, idle.hotspot);
        assert_eq!(pressed.rgba, idle.rgba, "the hand and arrow keep the same image while dragging");
    }
}
