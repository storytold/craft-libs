//! Where the monitors are on the desktop, as RandR tells it.

use super::connection;
use crate::system::{MonitorArea, RELIST_AFTER};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;
use x11rb::connection::Connection as _;
use x11rb::protocol::randr::{ConnectionExt as _, MonitorInfo};

/// The areas of the last reading, and when it was.
static LAST: Mutex<Option<(Instant, Vec<MonitorArea>)>> = Mutex::new(None);

/// The area of every active monitor, read again once [`RELIST_AFTER`] has passed. Empty without an X server, or on one
/// older than RandR 1.5.
pub(crate) fn monitor_areas() -> Vec<MonitorArea> {
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    match &*last {
        Some((at, areas)) if at.elapsed() < RELIST_AFTER => areas.clone(),
        _ => last.insert((Instant::now(), read_areas().unwrap_or_default())).1.clone(),
    }
}

fn read_areas() -> Option<Vec<MonitorArea>> {
    let (connection, screen) = connection()?;
    let root = connection.setup().roots.get(screen)?.root;
    let monitors = connection.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
    Some(monitors.iter().map(area).collect())
}

fn area(monitor: &MonitorInfo) -> MonitorArea {
    ([monitor.x.into(), monitor.y.into()], [monitor.width.into(), monitor.height.into()])
}
