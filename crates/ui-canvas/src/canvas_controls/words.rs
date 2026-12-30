//! Built-in words of the canvas controls family.

craft_ui::words! {
    /// The words of the canvas controls: the guides' accessible names and position labels (`guides`), the
    /// marquee's accessible description (`marquee`) and the row labels of the brush resize readout
    /// (`brushResize`).
    pub struct CanvasControlWords {
        vertical: "guides.vertical" = "Vertical guide";
        horizontal: "guides.horizontal" = "Horizontal guide";
        x: "guides.x" = "X";
        y: "guides.y" = "Y";

        /// A vertical guide left of the bounds' centre.
        left_of_centre: template "guides.leftOfCentre" = "{distance} left of centre";
        /// A vertical guide right of the bounds' centre.
        right_of_centre: template "guides.rightOfCentre" = "{distance} right of centre";
        /// A horizontal guide above the bounds' centre.
        above_centre: template "guides.aboveCentre" = "{distance} above centre";
        /// A horizontal guide below the bounds' centre.
        below_centre: template "guides.belowCentre" = "{distance} below centre";
        /// A guide through the bounds' centre.
        at_centre: "guides.atCentre" = "Centre";

        shape_rect: "marquee.shapeRect" = "Rectangle";
        shape_ellipse: "marquee.shapeEllipse" = "Ellipse";
        shape_polygon: "marquee.shapePolygon" = "Polygon";
        shape_polyline: "marquee.shapePolyline" = "Open path";
        shape_segments: "marquee.shapeSegments" = "Outline edges";
        bounds: template "marquee.bounds" = "{width} × {height} at {x}, {y}";

        diameter: "brushResize.diameter" = "Diameter:";
        hardness: "brushResize.hardness" = "Hardness:";
        opacity: "brushResize.opacity" = "Opacity:";
        density: "brushResize.density" = "Density:";
        flow: "brushResize.flow" = "Flow:";
        angle: "brushResize.angle" = "Angle:";

        task_bar_move: "taskBar.move" = "Move bar";
        task_bar_more: "taskBar.more" = "More options";
        task_bar_hide: "taskBar.hide" = "Hide bar";
        task_bar_reset: "taskBar.reset" = "Reset bar position";
        task_bar_pin: "taskBar.pin" = "Pin bar position";
    }
}
