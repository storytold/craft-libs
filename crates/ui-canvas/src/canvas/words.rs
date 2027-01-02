//! Built-in words of the canvas family.

craft_ui::words! {
    /// The words of the canvas controls.
    pub struct CanvasWords {
        crop_group: "cropOverlay.group" = "Crop frame";
        crop_whole: "cropOverlay.whole" = "Whole frame";
        crop_top_left: "cropOverlay.topLeft" = "Crop corner, top left";
        crop_top_right: "cropOverlay.topRight" = "Crop corner, top right";
        crop_bottom_right: "cropOverlay.bottomRight" = "Crop corner, bottom right";
        crop_bottom_left: "cropOverlay.bottomLeft" = "Crop corner, bottom left";
        crop_top_edge: "cropOverlay.topEdge" = "Crop edge, top";
        crop_right_edge: "cropOverlay.rightEdge" = "Crop edge, right";
        crop_bottom_edge: "cropOverlay.bottomEdge" = "Crop edge, bottom";
        crop_left_edge: "cropOverlay.leftEdge" = "Crop edge, left";
        crop_width: "cropOverlay.width" = "W:";
        crop_height: "cropOverlay.height" = "H:";
        crop_angle: "cropOverlay.angle" = "Angle:";
        display_part: "canvas.displayPart" = "Picture part";
        // canvas-navigate-a
        rotate_compass: "rotateView.compass" = "Rotation compass";

        ruler_horizontal: "rulers.horizontal" = "Horizontal ruler";
        ruler_vertical: "rulers.vertical" = "Vertical ruler";
        ruler_origin: "rulers.origin" = "Ruler origin";
        ruler_menu: "rulers.menu" = "Ruler units";
        ruler_reset_zero: "rulers.resetZero" = "Reset Zero Point";

        scroll_horizontal: "canvasScrollbars.horizontal" = "Horizontal scroll bar";
        scroll_vertical: "canvasScrollbars.vertical" = "Vertical scroll bar";
        scroll_left: "canvasScrollbars.left" = "Scroll left";
        scroll_right: "canvasScrollbars.right" = "Scroll right";
        scroll_up: "canvasScrollbars.up" = "Scroll up";
        scroll_down: "canvasScrollbars.down" = "Scroll down";

        navigate_zoom: "navigateBar.zoom" = "Zoom";
        navigate_direction: "navigateBar.direction" = "Zoom direction";
        navigate_zoom_in: "navigateBar.zoomIn" = "Zoom In";
        navigate_zoom_out: "navigateBar.zoomOut" = "Zoom Out";
        navigate_resize_windows: "navigateBar.resizeWindows" = "Resize Windows to Fit";
        navigate_zoom_all: "navigateBar.zoomAllWindows" = "Zoom All Windows";
        navigate_zoom_all_tip: "navigateBar.zoomAllWindowsTip" = "Zoom all open document windows when using the Zoom Tool";
        navigate_scrubby_zoom: "navigateBar.scrubbyZoom" = "Scrubby Zoom";
        navigate_scrubby_zoom_tip: "navigateBar.scrubbyZoomTip" = "Click and drag left to zoom out or right to zoom in continuously.";
        navigate_scroll_all: "navigateBar.scrollAllWindows" = "Scroll All Windows";
        navigate_rotate_all: "navigateBar.rotateAllWindows" = "Rotate All Windows";
        navigate_rotate_all_tip: "navigateBar.rotateAllWindowsTip" = "Rotate all open document windows when using the Rotate View tool";
        navigate_scroll_all_tooltip: "navigateBar.scrollAllWindowsTooltip" = "Scroll all open document windows when using the hand tool";
        navigate_angle: "navigateBar.angle" = "Rotation Angle";
        navigate_reset_view: "navigateBar.resetView" = "Reset View";
        navigate_fit_screen: "navigateBar.fitScreen" = "Fit Screen";
        navigate_fill_screen: "navigateBar.fillScreen" = "Fill Screen";
        navigate_rotation_dial: "navigateBar.rotationDial" = "Rotation Angle";

        // canvas-navigator-a
        navigator_horizontal: "navigator.horizontal" = "Visible area horizontal position";
        navigator_vertical: "navigator.vertical" = "Visible area vertical position";
        navigator_zoom: "navigator.zoom" = "Zoom";
        navigator_zoom_slider: "navigator.zoomSlider" = "Zoom slider";
        // l4e-navpanel
        navigator_preview: "navigator.preview" = "Document preview";
    }
}

craft_ui::words! {
    /// The words of the split views.
    pub struct SplitWords {
        /// A pane's accessible name. `{n}` stands for its number, counted from 1 in reading order.
        view: template "splitViews.view" = "View {n}";
        /// The name of a divider between panes.
        resize: "splitViews.resize" = "Resize views";
    }
}
