//! Pen pressure in the browser. eframe turns the page's pointer events into egui pointer events,
//! which carry no pressure, and only touch events bring a force along. A pen in Chromium or Firefox
//! sends pointer events only, so its pressure is read here from `PointerEvent.pressure` and handed
//! to the app for the frame about to draw, where a touch force arrives too. A stylus that sends both
//! (an Apple Pencil in Safari) is counted once: the app takes the touch force of a frame that has one.
//!
//! [`PenPressure`] is the pure mapping and builds everywhere; `install` and `take`, which listen to a
//! page's pointer events, are wasm32 only (feature `web`).
//!
//! Moved from FigCraft's `apps/figcraft-web/src/pen.rs` and `pen_tests.rs` (storytold/figcraft at
//! `223d487e71feb2664ef42ead50c61cb736cbc668`, MIT OR Apache-2.0).

/// Where a pointer event stands in its press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Phase {
    /// `pointerdown`: a press begins.
    Down,
    /// `pointermove`.
    Move,
    /// `pointerup` or `pointercancel`: the press is over.
    End,
}

/// The pressure of a pen's press, read from its pointer events one at a time, and what is waiting
/// for the next frame. A pen that can't sense pressure reports a constant 0.5 while pressed, so 0.5
/// counts only once the press has reported something else: a pressure-sensitive pen passing
/// through 0.5 keeps that value, and one that has shown its pressure tapers down to 0 while still
/// pressed. A press of any pointer, and any other pointer's event, drop what is waiting, so a mouse
/// press never draws with a pen's pressure; the end of the pen's own press keeps it for the frame
/// that ends the stroke.
#[derive(Debug, Default)]
pub struct PenPressure {
    /// The press under way has reported a pressure other than 0.5.
    sensitive: bool,
    /// The latest pen pressure since the last frame.
    pending: Option<f32>,
}

impl PenPressure {
    /// Read a pointer event: the pressure (0–1) it reports when it is a pen's own, which then waits
    /// for the next frame. A mouse and a finger report none (a finger's force comes with its touch
    /// event), and neither does a pen in the air (0 outside a press), nor one reporting only 0.5 or
    /// 0 since its press began.
    pub fn event(&mut self, pointer_type: &str, phase: Phase, pressure: f32) -> Option<f32> {
        if pointer_type != "pen" || phase == Phase::Down {
            self.sensitive = false;
            self.pending = None;
        }
        if phase == Phase::End {
            // The release's frame still takes the last pressure of the press.
            self.sensitive = false;
            return None;
        }
        if pointer_type != "pen" || !pressure.is_finite() || pressure < 0.0 {
            return None;
        }
        if pressure > 0.0 && pressure != 0.5 {
            self.sensitive = true;
        }
        let p = self.sensitive.then(|| pressure.min(1.0));
        if p.is_some() {
            self.pending = p;
        }
        p
    }

    /// The pen pressure for the frame about to draw: the latest since the last frame, if any.
    pub fn take(&mut self) -> Option<f32> {
        self.pending.take()
    }
}

#[cfg(all(target_arch = "wasm32", feature = "web"))]
pub use page::{install, take};

#[cfg(all(target_arch = "wasm32", feature = "web"))]
mod page {
    use std::cell::RefCell;

    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;

    use super::Phase;

    thread_local! {
        /// The press the pointer events belong to, and the pressure waiting for the next frame.
        static PRESS: RefCell<super::PenPressure> = RefCell::default();
    }

    /// Listen to the pointer presses on the canvas, and to the moves and releases on its page, for the life of the
    /// page. The listeners run in the capture phase, ahead of eframe's own, which can run the app's frame from inside
    /// a press or release; and a pen dragged off the canvas without pointer capture still reports its pressure and
    /// its release there, as eframe, which listens for moves and releases on the document, does.
    pub fn install(canvas: &web_sys::HtmlCanvasElement) -> Result<(), wasm_bindgen::JsValue> {
        let listener = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |e: web_sys::PointerEvent| {
            let phase = match e.type_().as_str() {
                "pointerdown" => Phase::Down,
                "pointermove" => Phase::Move,
                _ => Phase::End,
            };
            PRESS.with_borrow_mut(|press| press.event(&e.pointer_type(), phase, e.pressure()));
        });
        let listener_fn = listener.as_ref().unchecked_ref();
        let canvas_target: &web_sys::EventTarget = canvas;
        let document = canvas.owner_document();
        let page: &web_sys::EventTarget = match &document {
            Some(document) => document,
            None => canvas,
        };
        // Listeners already added keep the closure, so it is forgotten on every path.
        let added = [(canvas_target, "pointerdown"), (page, "pointermove"), (page, "pointerup"), (page, "pointercancel")]
            .into_iter()
            .try_for_each(|(target, kind)| target.add_event_listener_with_callback_and_bool(kind, listener_fn, true));
        listener.forget();
        added
    }

    /// The pen pressure for the frame about to draw: the latest since the last frame, if any.
    pub fn take() -> Option<f32> {
        PRESS.with_borrow_mut(super::PenPressure::take)
    }
}

#[cfg(test)]
mod tests;
