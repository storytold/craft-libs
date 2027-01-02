//! Lookups of a window's monitor without the interface zoom.

use craft_behavior::placement::{capped, monitor_of};
use craft_behavior::placement::monitor_of as showing;
use craft_behavior::placement as geometry;

/// The zoom in this comment does not count.
fn scaled(monitors: &[Monitor], outer: Rect, scale: f32) -> Option<&Monitor> {
    monitor_of(monitors, outer * scale) // reported
}

impl Window {
    fn by_path(&self, monitors: &[Monitor]) -> Option<&Monitor> {
        craft_behavior::placement::monitor_of(monitors, self.outer * self.scale) // reported
    }

    fn renamed(&self, monitors: &[Monitor]) -> Option<&Monitor> {
        showing(monitors, self.outer * self.scale) // reported
    }

    fn by_module(&self, monitors: &[Monitor]) -> Option<&Monitor> {
        geometry::monitor_of_points(monitors, self.outer) // reported
    }
}

fn imported_in_the_function(monitors: &[Monitor], outer: Rect) -> bool {
    use craft_behavior::placement::*;
    let found = || monitor_of_points(monitors, outer); // reported
    found().is_some()
}

mod below {
    use super::*;

    fn through_the_parent(monitors: &[Monitor], outer: Rect) -> bool {
        showing(monitors, outer).is_some() // reported
    }
}

mod named_from_the_parent {
    use super::showing as found;

    fn by_name(monitors: &[Monitor], outer: Rect) -> bool {
        found(monitors, outer).is_some() // reported
    }

    fn by_path(monitors: &[Monitor], outer: Rect) -> bool {
        super::monitor_of(monitors, outer).is_some() // reported
    }
}

/// An import can name another one, in its own module, in a block around it or in the parent module.
mod through_two_imports {
    use craft_behavior::placement as places;
    use places::monitor_of as locate;

    fn by_name(monitors: &[Monitor], outer: Rect) -> bool {
        locate(monitors, outer).is_some() // reported
    }

    fn in_a_block(monitors: &[Monitor], outer: Rect) -> bool {
        use places::*;
        monitor_of_points(monitors, outer).is_some() // reported
    }

    fn by_self(monitors: &[Monitor], outer: Rect) -> bool {
        self::places::monitor_of(monitors, outer).is_some() // reported
    }

    mod below {
        use super::places::monitor_of;

        fn through_the_parent(monitors: &[Monitor], outer: Rect) -> bool {
            monitor_of(monitors, outer).is_some() // reported
        }
    }
}

/// A function does not hide a module of the same name.
fn beside_a_function(monitors: &[Monitor], outer: Rect) -> bool {
    fn geometry() {}
    geometry::monitor_of(monitors, outer).is_some() // reported
}

fn around_another(monitors: &[Monitor], outer: Rect) -> bool {
    fn inside(zoom: f32) {}
    monitor_of(monitors, outer).is_some() // reported
}

fn zoomed_around(zoom: f32) {
    fn inside(monitors: &[Monitor], outer: Rect) -> bool {
        monitor_of(monitors, outer).is_some() // reported
    }
}
