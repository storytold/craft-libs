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

/// One canvas's pen contact. Only a press on this canvas claims its pointer ID; document events from any
/// other pointer (including a pen that started on a different canvas) cannot change its pressure.
#[derive(Default)]
#[cfg(any(all(target_arch = "wasm32", feature = "web"), test))]
struct CanvasPressure {
    active: Option<i32>,
    pressure: PenPressure,
}

#[cfg(any(all(target_arch = "wasm32", feature = "web"), test))]
impl CanvasPressure {
    fn event(&mut self, id: i32, kind: &str, phase: Phase, force: f32, on_canvas: bool) {
        if kind != "pen" {
            if on_canvas {
                // The frame belongs to this other pointer now, but a pen that
                // is still down may resume reporting on its next move.
                self.pressure.event(kind, phase, force);
            }
            return;
        }
        if phase == Phase::Down && on_canvas {
            self.active = Some(id);
        } else if phase == Phase::Down || self.active != Some(id) {
            return;
        } else if phase == Phase::End {
            self.active = None;
        }
        self.pressure.event(kind, phase, force);
    }

    fn take(&mut self) -> Option<f32> {
        self.pressure.take()
    }
}

#[cfg(all(target_arch = "wasm32", feature = "egui"))]
pub(crate) use page::CanvasReader;
#[cfg(all(target_arch = "wasm32", feature = "web"))]
pub use page::{install, take};

#[cfg(all(target_arch = "wasm32", feature = "web"))]
mod page {
    use std::cell::RefCell;

    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;

    use super::Phase;

    thread_local! {
        static LEGACY: RefCell<Option<CanvasReader>> = const { RefCell::new(None) };
    }

    /// Install the page's legacy pen reader for one canvas. A successful reinstall replaces the old reader.
    /// The listeners run in capture phase so pressure is ready before eframe handles the corresponding input.
    pub fn install(canvas: &web_sys::HtmlCanvasElement) -> Result<(), wasm_bindgen::JsValue> {
        let reader = CanvasReader::install(canvas)?;
        LEGACY.with_borrow_mut(|current| *current = Some(reader));
        Ok(())
    }

    pub(crate) struct CanvasReader {
        pressure: std::rc::Rc<RefCell<super::CanvasPressure>>,
        listener: Closure<dyn Fn(web_sys::PointerEvent)>,
        targets: Vec<(web_sys::EventTarget, &'static str)>,
    }

    impl CanvasReader {
        pub(crate) fn install(canvas: &web_sys::HtmlCanvasElement) -> Result<Self, wasm_bindgen::JsValue> {
            use std::rc::Rc;
            let pressure: Rc<RefCell<super::CanvasPressure>> = Rc::default();
            let shared = Rc::clone(&pressure);
            let canvas_target: web_sys::EventTarget = canvas.clone().into();
            let own_target = canvas_target.clone();
            let listener = Closure::<dyn Fn(web_sys::PointerEvent)>::new(move |event: web_sys::PointerEvent| {
                let phase = match event.type_().as_str() {
                    "pointerdown" => Phase::Down,
                    "pointermove" => Phase::Move,
                    _ => Phase::End,
                };
                // Document events may be retargeted to a shadow host. The canvas
                // listener is the source of truth for canvas-local takeover.
                let on_canvas = event.current_target().as_ref() == Some(&own_target);
                shared.borrow_mut().event(event.pointer_id(), &event.pointer_type(), phase, event.pressure(), on_canvas);
            });
            let mut reader = Self { pressure, listener, targets: Vec::new() };
            let page = canvas.owner_document().map(Into::into);
            let tracking = ["pointermove", "pointerup", "pointercancel"];
            // Listen on the canvas for local takeover, including closed shadows. The document
            // keeps a held pen alive off-canvas; pen moves seen by both are idempotent.
            let targets = std::iter::once("pointerdown")
                .chain(tracking)
                .map(|kind| (canvas_target.clone(), kind))
                .chain(page.into_iter().flat_map(|page: web_sys::EventTarget| tracking.map(|kind| (page.clone(), kind))));
            for (target, kind) in targets {
                target.add_event_listener_with_callback_and_bool(kind, reader.listener.as_ref().unchecked_ref(), true)?;
                reader.targets.push((target, kind));
            }
            Ok(reader)
        }

        pub(crate) fn take(&mut self) -> Option<f32> {
            self.pressure.borrow_mut().take()
        }
    }

    impl Drop for CanvasReader {
        fn drop(&mut self) {
            // Also removes any listeners installed before a partial install failed.
            for (target, kind) in &self.targets {
                let _ = target.remove_event_listener_with_callback_and_bool(kind, self.listener.as_ref().unchecked_ref(), true);
            }
        }
    }

    /// The pen pressure for the frame about to draw: the latest since the last frame, if any.
    pub fn take() -> Option<f32> {
        LEGACY.with_borrow_mut(|reader| reader.as_mut().and_then(CanvasReader::take))
    }
}

#[cfg(test)]
mod tests;
