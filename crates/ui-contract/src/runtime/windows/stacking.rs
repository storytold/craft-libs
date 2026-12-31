//! The order the window system tells of the app's windows, while a drag can cross from one of them to another.
//! [`WindowHost::viewports_at`] lists the windows by it.

use super::host::WindowHost;
use super::native::native_in_order;
use super::shared;
use super::shell::base_shell;
use super::viewport::owners_below;
use crate::runtime::drag;
use egui::{Context, ViewportId};

/// Reads the order the window system tells ([`WindowSystem::window_order`]), while a drag can cross from one window of the
/// app to another. A Wayland app does not ask: it has no windows on the X server that may run beside the compositor. Runs
/// from `set_input`, outside every egui lock.
///
/// [`WindowSystem::window_order`]: craft_window::system::WindowSystem::window_order
pub(super) fn read_system(ctx: &Context) {
    shared(ctx, |shared| shared.told_order = None);
    if !drag::crosses_windows(ctx) || !base_shell(ctx).window_positions() {
        return;
    }
    let Some(system) = shared(ctx, |shared| shared.system.clone()) else { return };
    let order = WindowHost::of(ctx).back_to_front();
    let (windows, natives): (Vec<ViewportId>, Vec<_>) = order.iter().filter_map(|window| Some((*window, native_in_order(ctx, *window)?))).unzip();
    if windows.len() < 2 {
        return;
    }
    let Some(told) = system.window_order(&natives) else { return };
    let mut front_to_back: Vec<ViewportId> = Vec::new();
    for window in told.into_iter().filter_map(|at| windows.get(at)) {
        if !front_to_back.contains(window) {
            front_to_back.push(*window);
        }
    }
    front_to_back.reverse();
    let corrected = corrected(&order, &front_to_back, |window| owners_below(ctx, window));
    shared(ctx, |shared| shared.told_order = Some(corrected));
}

/// `order` corrected by `told`, those of its windows the system tells of, from the back to the front. They are in the order
/// told, in the places they hold together. Each other window keeps its place among them, or takes the nearest one that is
/// above its `owners`, the windows it is kept above, and below the windows it owns.
pub(crate) fn corrected(order: &[ViewportId], told: &[ViewportId], owners: impl Fn(ViewportId) -> Vec<ViewportId>) -> Vec<ViewportId> {
    let mut next = told.iter();
    let filled: Vec<ViewportId> = order.iter().filter_map(|window| if told.contains(window) { next.next() } else { Some(window) }).copied().collect();
    let mut placed = told.to_vec();
    for (at, window) in filled.iter().enumerate().filter(|(_, window)| !told.contains(window)) {
        let own = owners(*window);
        let lowest = placed.iter().rposition(|other| own.contains(other)).map_or(0, |owner| owner + 1);
        let highest = placed.iter().position(|other| owners(*other).contains(window)).unwrap_or(placed.len());
        // In front of the untold windows that came to the same gap between told ones before it.
        let told_behind = |windows: &[ViewportId]| windows.iter().filter(|other| told.contains(other)).count();
        let gap = told_behind(&filled[..at]).max(told_behind(&placed[..lowest]));
        let place = told.get(gap).and_then(|next| placed.iter().position(|other| other == next)).unwrap_or(placed.len());
        placed.insert(place.min(highest), *window);
    }
    placed
}
