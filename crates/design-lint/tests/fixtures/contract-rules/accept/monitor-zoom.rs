//! Lookups of a window's monitor that `contract/monitor-zoom` accepts.

use craft_behavior::placement::monitor_of;

fn by_the_windows_facts(monitors: &[Monitor], facts: &WindowFacts, scale: f32) -> bool {
    monitor_of(monitors, facts.inner * scale * facts.zoom).is_some()
}

fn by_the_context(ctx: &Context, monitors: &[Monitor], outer: Rect, scale: f32) -> bool {
    let to_px = scale * ctx.zoom_factor();
    monitor_of(monitors, outer * to_px).is_some()
}

fn with_pixels_per_point(monitors: &[Monitor], outer: Rect, pixels_per_point: f32) -> bool {
    monitor_of(monitors, outer * pixels_per_point).is_some()
}

fn by_the_words_in_a_macro(monitors: &[Monitor], outer: Rect) -> bool {
    monitor_of(monitors, scaled!(outer, zoom)).is_some()
}

fn by_the_name_of_a_macro(monitors: &[Monitor], outer: Rect) -> bool {
    monitor_of(monitors, at_zoom!(outer)).is_some()
}

/// Another function of the same name, in a module of its own.
fn by_facts(ctx: &Context, facts: &Facts) -> bool {
    host::monitor_of(ctx, facts).is_some()
}

mod placement {
    pub fn monitor_of(name: &str) -> bool {
        name.is_empty()
    }
}

/// A function of a module of the file's own.
fn by_name(name: &str) -> bool {
    placement::monitor_of(name)
}

mod renames {
    use craft_behavior::placement::monitor_of as locate;

    fn with_zoom(monitors: &[Monitor], outer: Rect, zoom: f32) -> bool {
        locate(monitors, outer * zoom).is_some()
    }
}

/// The name is another function's outside the module that imports the lookup under it.
mod beside {
    fn other(name: &str) -> bool {
        locate(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(monitors: &[Monitor], outer: Rect) -> bool {
        monitor_of(monitors, outer).is_some()
    }
}
