//! [`BlurPathsWords`]: the blur paths' words.

craft_ui::words! {
    /// The Blur Gallery paths' words, English by default.
    pub struct BlurPathsWords {
        /// The paths' group on the canvas and in the dialog.
        paths: "blurPaths.paths" = "Blur paths";
        /// A point as a keyboard part: `{path}` its path's number, `{n}` its number in the path, `{count}` the path's
        /// points.
        point_part: template "blurPaths.pointPart" = "Path {path}, point {n} of {count}";
        /// Where a point is: `{x}` and `{y}` in pixels with the unit.
        position: template "blurPaths.position" = "{x}, {y}";
        /// The speed row of the selected path.
        speed: "blurPaths.speed" = "Speed";
        /// The taper row of the selected path.
        taper: "blurPaths.taper" = "Taper";
        /// The panel without a selected path.
        no_path: "blurPaths.noPath" = "No path selected";
        /// The hint.
        hint: "blurPaths.hint" = "Drag on the image to draw a path; drag a point to bend the path, click its line to add a point, and Alt-click a point to remove it. Delete removes the selected path.";
    }
}
