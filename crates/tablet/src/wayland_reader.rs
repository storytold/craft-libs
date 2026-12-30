//! The native Wayland readers: craft-wayland's tablet events on the window's own connection, fed to one
//! [`Tool`](crate::wayland::Tool) per tablet tool ([`spawn`]), or to one [`pointer::Tool`] per tablet tool, whose
//! actions are queued for the app ([`spawn_pointer`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use craft_wayland::{Capability, TabletEvent, ToolType};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::Error;
use crate::wayland::pointer::{self, Action, ReadingAction, ToolEvent};
use crate::wayland::{PenEvent, Tool, ToolAxis, ToolKind};

/// The most actions [`spawn_pointer`] queues before the oldest moves make way (see [`pointer::trim`]).
const MOST_QUEUED: usize = 4096;

/// How far below [`MOST_QUEUED`] a trim cuts the queue.
const TRIM_MARGIN: usize = MOST_QUEUED / 8;

/// The actions queued for the app, each with the protocol id of its tool.
pub(crate) type Queue = Arc<Mutex<Vec<(u32, ReadingAction)>>>;

pub(crate) fn spawn_pointer<W>(
    thread_name: &str,
    window: Arc<W>,
    wake: impl Fn() + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<(craft_wayland::Tablet, Queue), Error>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    let queue = Queue::default();
    let mut tools: HashMap<u32, pointer::Tool> = HashMap::new();
    let pushed = Arc::clone(&queue);
    let on_event = move |event: TabletEvent| {
        let actions = handle_pointer_readings(&mut tools, event);
        if actions.is_empty() {
            return;
        }
        {
            let mut queued = pushed.lock().unwrap_or_else(PoisonError::into_inner);
            queued.extend(actions);
            // Past the cap, trim to a margin below it, so an app that does not drain pays for a trim once per
            // margin of events, not once per event.
            if queued.len() > MOST_QUEUED {
                pointer::trim_by(&mut queued, MOST_QUEUED - TRIM_MARGIN, |&(tool, action)| (tool, matches!(action.action, Action::Move { .. })));
            }
        }
        // A panic in `wake` would stop the reader (craft-wayland ends it on a callback panic); the queue keeps going.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&wake));
    };
    match craft_wayland::spawn_tablet(thread_name, window, on_event, on_closed) {
        Ok(Some(tablet)) => Ok((tablet, queue)),
        Ok(None) => Err(Error::Unavailable("not a Wayland window".to_owned())),
        Err(reason) => Err(Error::Unavailable(reason)),
    }
}

/// Applies one event to its tool; the actions a frame ends with, each with the tool's id.
#[cfg(test)]
fn handle_pointer(tools: &mut HashMap<u32, pointer::Tool>, event: TabletEvent) -> Vec<(u32, Action)> {
    handle_pointer_readings(tools, event).into_iter().map(|(id, reading)| (id, reading.action)).collect()
}

fn handle_pointer_readings(tools: &mut HashMap<u32, pointer::Tool>, event: TabletEvent) -> Vec<(u32, ReadingAction)> {
    let (tool, mapped) = match event {
        TabletEvent::Type { tool, kind } => (tool, ToolEvent::Eraser(kind == ToolType::Eraser)),
        TabletEvent::Capability { tool, capability: Capability::Pressure } => (tool, ToolEvent::HasPressure),
        TabletEvent::Capability { .. } => return Vec::new(),
        TabletEvent::ProximityIn { tool, on_window, .. } => (tool, ToolEvent::ProximityIn { on_window }),
        TabletEvent::ProximityOut { tool } => (tool, ToolEvent::ProximityOut),
        TabletEvent::Down { tool } => (tool, ToolEvent::Down),
        TabletEvent::Up { tool } => (tool, ToolEvent::Up),
        TabletEvent::Motion { tool, x, y } => (tool, ToolEvent::Motion { x, y }),
        TabletEvent::Pressure { tool, value } => (tool, ToolEvent::Pressure(value)),
        TabletEvent::Tilt { tool, x, y } => (tool, ToolEvent::Tilt { x, y }),
        TabletEvent::Rotation { tool, degrees } => (tool, ToolEvent::Rotation(degrees)),
        TabletEvent::Slider { tool, position } => (tool, ToolEvent::Slider(position)),
        TabletEvent::Button { tool, button, pressed } => (tool, ToolEvent::Button { code: button, pressed }),
        TabletEvent::Frame { tool } => (tool, ToolEvent::Frame),
        TabletEvent::Removed { tool } => {
            // The tool sends nothing more: it ends with a last frame of its own.
            let Some(mut removed) = tools.remove(&tool) else { return Vec::new() };
            let mut actions = removed.handle_readings(ToolEvent::Removed);
            actions.extend(removed.handle_readings(ToolEvent::Frame));
            return actions.into_iter().map(|action| (tool, action)).collect();
        }
    };
    tools.entry(tool).or_default().handle_readings(mapped).into_iter().map(|action| (tool, action)).collect()
}

pub(crate) fn spawn<W>(
    thread_name: &str,
    window: Arc<W>,
    mut on_update: impl FnMut(u32, Option<PenEvent>) + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<craft_wayland::Tablet, Error>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    let mut tools: HashMap<u32, Tool> = HashMap::new();
    let on_event = move |event: TabletEvent| {
        if let Some((tool, update)) = handle(&mut tools, event) {
            on_update(tool, update);
        }
    };
    match craft_wayland::spawn_tablet(thread_name, window, on_event, on_closed) {
        Ok(Some(tablet)) => Ok(tablet),
        Ok(None) => Err(Error::Unavailable("not a Wayland window".to_owned())),
        Err(reason) => Err(Error::Unavailable(reason)),
    }
}

/// Applies one event to its tool; `Some` with the tool's id at the end of a frame that has something to report.
fn handle(tools: &mut HashMap<u32, Tool>, event: TabletEvent) -> Option<(u32, Option<PenEvent>)> {
    match event {
        TabletEvent::Type { tool, kind } => {
            tools.entry(tool).or_default().set_kind(if kind == ToolType::Eraser { ToolKind::Eraser } else { ToolKind::Tip });
        }
        TabletEvent::Capability { tool, capability } => {
            let axis = match capability {
                Capability::Pressure => ToolAxis::Pressure,
                Capability::Tilt => ToolAxis::Tilt,
                Capability::Rotation => ToolAxis::Rotation,
                Capability::Slider => ToolAxis::Slider,
                Capability::Distance | Capability::Wheel => return None,
            };
            tools.entry(tool).or_default().add_axis(axis);
        }
        TabletEvent::ProximityIn { tool, surface, on_window } => tools.entry(tool).or_default().proximity_in(surface, on_window),
        TabletEvent::ProximityOut { tool } => tools.entry(tool).or_default().proximity_out(),
        TabletEvent::Down { tool } => tools.entry(tool).or_default().down(),
        TabletEvent::Up { tool } => tools.entry(tool).or_default().up(),
        TabletEvent::Motion { tool, x, y } => tools.entry(tool).or_default().motion(x, y),
        TabletEvent::Pressure { tool, value } => tools.entry(tool).or_default().pressure(value),
        TabletEvent::Tilt { tool, x, y } => tools.entry(tool).or_default().tilt(x, y),
        TabletEvent::Rotation { tool, degrees } => tools.entry(tool).or_default().rotation(degrees),
        TabletEvent::Slider { tool, position } => tools.entry(tool).or_default().slider(position),
        TabletEvent::Button { tool, button, pressed } => tools.entry(tool).or_default().button(button, pressed),
        TabletEvent::Frame { tool } => return tools.entry(tool).or_default().frame().map(|update| (tool, update)),
        TabletEvent::Removed { tool } => {
            // A tool removed while over the window ends the pen.
            let mut removed = tools.remove(&tool)?;
            removed.proximity_out();
            return removed.frame().filter(Option::is_none).map(|update| (tool, update));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tools_events_become_a_pen_event_at_its_frame() {
        let mut tools = HashMap::new();
        let events = [
            TabletEvent::Type { tool: 7, kind: ToolType::Eraser },
            TabletEvent::Capability { tool: 7, capability: Capability::Pressure },
            TabletEvent::ProximityIn { tool: 7, surface: 3, on_window: true },
            TabletEvent::Motion { tool: 7, x: 3.0, y: 4.0 },
            TabletEvent::Pressure { tool: 7, value: crate::wayland::PRESSURE_MAX },
        ];
        for event in events {
            assert_eq!(handle(&mut tools, event), None, "{event:?} is not the end of a frame");
        }
        let Some((7, Some(pen))) = handle(&mut tools, TabletEvent::Frame { tool: 7 }) else { panic!("expected a pen event of tool 7") };
        assert_eq!((pen.sample.eraser, pen.sample.pressure, pen.position), (true, 1.0, Some([3.0, 4.0])));
        assert_eq!(handle(&mut tools, TabletEvent::Frame { tool: 9 }), None, "another tool that is not near reports nothing");
    }

    #[test]
    fn two_tools_report_and_leave_under_their_own_ids() {
        let mut tools = HashMap::new();
        for tool in [7, 8] {
            handle(&mut tools, TabletEvent::ProximityIn { tool, surface: 3, on_window: true });
            handle(&mut tools, TabletEvent::Down { tool });
        }
        let Some((8, Some(pen))) = handle(&mut tools, TabletEvent::Frame { tool: 8 }) else { panic!("expected a pen event of tool 8") };
        assert!(pen.down);
        handle(&mut tools, TabletEvent::ProximityOut { tool: 7 });
        assert_eq!(handle(&mut tools, TabletEvent::Frame { tool: 7 }), Some((7, None)), "the exit names the tool that left");
        let Some((8, Some(still))) = handle(&mut tools, TabletEvent::Frame { tool: 8 }) else { panic!("tool 8 is still near") };
        assert!(still.down, "the other tool keeps its stroke");
    }

    #[test]
    fn removing_a_tool_over_the_window_ends_the_pen() {
        let mut tools = HashMap::new();
        handle(&mut tools, TabletEvent::ProximityIn { tool: 7, surface: 3, on_window: true });
        handle(&mut tools, TabletEvent::Frame { tool: 7 });
        assert_eq!(handle(&mut tools, TabletEvent::Removed { tool: 7 }), Some((7, None)));
        assert!(tools.is_empty());
        assert_eq!(handle(&mut tools, TabletEvent::Removed { tool: 8 }), None, "a tool the reader never saw");
    }

    /// A tap within one frame reaches the app as a press and a release, and a tool removed while touching
    /// releases and leaves.
    #[test]
    fn pointer_actions_keep_the_edges_of_each_tool() {
        use crate::wayland::pointer::Button;
        fn run(tools: &mut HashMap<u32, pointer::Tool>, events: &[TabletEvent]) -> Vec<(u32, Action)> {
            events.iter().flat_map(|&e| handle_pointer(tools, e)).collect()
        }
        let mut tools = HashMap::new();
        run(
            &mut tools,
            &[
                TabletEvent::Type { tool: 7, kind: ToolType::Pen },
                TabletEvent::Capability { tool: 7, capability: Capability::Pressure },
                TabletEvent::ProximityIn { tool: 7, surface: 3, on_window: true },
                TabletEvent::Motion { tool: 7, x: 1.0, y: 2.0 },
                TabletEvent::Frame { tool: 7 },
            ],
        );
        let tap = run(
            &mut tools,
            &[
                TabletEvent::Down { tool: 7 },
                TabletEvent::Pressure { tool: 7, value: 32_768 },
                TabletEvent::Up { tool: 7 },
                TabletEvent::Frame { tool: 7 },
            ],
        );
        let buttons: Vec<_> = tap.iter().filter_map(|(tool, a)| matches!(a, Action::Button { .. }).then_some((*tool, *a))).collect();
        assert_eq!(
            buttons,
            [(7, Action::Button { button: Button::Primary, pressed: true }), (7, Action::Button { button: Button::Primary, pressed: false })],
            "{tap:?}"
        );
        run(&mut tools, &[TabletEvent::Down { tool: 7 }, TabletEvent::Frame { tool: 7 }]);
        let removed = run(&mut tools, &[TabletEvent::Removed { tool: 7 }]);
        assert_eq!(removed, [(7, Action::Button { button: Button::Primary, pressed: false }), (7, Action::Leave)]);
        assert!(tools.is_empty());
        assert!(run(&mut tools, &[TabletEvent::Removed { tool: 8 }]).is_empty(), "a tool the reader never saw");
    }

    #[test]
    fn a_window_that_is_not_wayland_is_refused() {
        use raw_window_handle::{DisplayHandle, HandleError, WindowHandle};
        struct NotWayland;
        impl HasWindowHandle for NotWayland {
            fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
                Err(HandleError::NotSupported)
            }
        }
        impl HasDisplayHandle for NotWayland {
            fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
                Ok(DisplayHandle::web())
            }
        }
        let started = spawn("test-tablet", Arc::new(NotWayland), |_, _| {}, || {});
        assert!(matches!(started, Err(Error::Unavailable(_))), "{started:?}");
        let started = spawn_pointer("test-tablet", Arc::new(NotWayland), || {}, || {});
        assert!(matches!(started, Err(Error::Unavailable(_))), "the pointer reader too");
    }
}
