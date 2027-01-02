//! The words of the Slice tools, their bar and dialogs, English by default.

craft_ui::words! {
    /// What the slice control, the tool and a screen reader read.
    pub struct SliceToolWords {
        group: "sliceTool.group" = "Slices";
        /// A slice part: `{number}` two digits, `{origin}` one of the origin words, `{width}`, `{height}`, `{x}`, `{y}`
        /// in pixels.
        slice: template "sliceTool.slice" = "Slice {number}, {origin}, {width} by {height} at {x}, {y}";
        /// A slice part whose badge carries the image icon: the same fields as `slice`.
        image_slice: template "sliceTool.imageSlice" = "Slice {number}, {origin}, image, {width} by {height} at {x}, {y}";
        /// A slice part whose badge carries the link icon: the same fields as `slice`.
        linked_slice: template "sliceTool.linkedSlice" = "Slice {number}, {origin}, linked, {width} by {height} at {x}, {y}";
        /// A slice part whose badge carries the image icon and the link icon: the same fields as `slice`.
        linked_image_slice: template "sliceTool.linkedImageSlice" = "Slice {number}, {origin}, image, linked, {width} by {height} at {x}, {y}";
        user: "sliceTool.user" = "user slice";
        auto: "sliceTool.auto" = "auto slice";
        layer: "sliceTool.layer" = "layer slice";
        /// The status text of a refused press (PhotoCraft's).
        locked: "sliceTool.locked" = "Slices are locked (View › Lock Slices)";
        /// The undo step names.
        new_slice: "sliceTool.newSlice" = "New Slice";
        move_slice: "sliceTool.moveSlice" = "Move Slice";
        resize_slice: "sliceTool.resizeSlice" = "Resize Slice";
        /// The labels of the readout of a slice being drawn: its width and height.
        readout_width: "sliceTool.readoutWidth" = "W:";
        readout_height: "sliceTool.readoutHeight" = "H:";
        /// The tool's name for assistive technology.
        tool: "sliceTool.tool" = "Slice";
        handle_top_left: "sliceTool.handleTopLeft" = "Top left handle";
        handle_top: "sliceTool.handleTop" = "Top handle";
        handle_top_right: "sliceTool.handleTopRight" = "Top right handle";
        handle_right: "sliceTool.handleRight" = "Right handle";
        handle_bottom_right: "sliceTool.handleBottomRight" = "Bottom right handle";
        handle_bottom: "sliceTool.handleBottom" = "Bottom handle";
        handle_bottom_left: "sliceTool.handleBottomLeft" = "Bottom left handle";
        handle_left: "sliceTool.handleLeft" = "Left handle";
    }
}

craft_ui::words! {
    /// The words of the bar and the dialogs (PhotoCraft's and Photoshop's, no colons; US spelling).
    pub struct SliceWords {
        hide_auto: "slice.hideAuto" = "Hide Auto Slices";
        /// The Hide Auto Slices button's label while auto slices are hidden.
        show_auto: "slice.showAuto" = "Show Auto Slices";
        /// The tooltips of the Select bar's buttons.
        promote_tip: "slice.promoteTip" = "Make the selected auto or layer slice a user slice";
        divide_tip: "slice.divideTip" = "Split the selected slice into equal parts across, down or both";
        hide_auto_tip: "slice.hideAutoTip" = "Show or hide the auto slices";
        options_tip: "slice.optionsTip" = "Set the options of the selected slice";
        /// The name of the bar's command strips.
        commands: "slice.commands" = "Slice commands";
        /// The tooltip of Slices From Guides.
        from_guides_tip: "slice.fromGuidesTip" = "Create slices from guides";
        /// The name of the bar's stacking order strip.
        stacking: "slice.stacking" = "Slice stacking order";
        options_title: "slice.optionsTitle" = "Slice Options";
        kind: "slice.kind" = "Slice Type";
        image: "slice.image" = "Image";
        no_image: "slice.noImage" = "No Image";
        html_text: "slice.htmlText" = "HTML Text";
        name: "slice.name" = "Name";
        url: "slice.url" = "URL";
        target: "slice.target" = "Target";
        message: "slice.message" = "Message Text";
        alt: "slice.alt" = "Alt Tag";
        cell_text: "slice.cellText" = "Text";
        background: "slice.background" = "Background";
        background_none: "slice.backgroundNone" = "None";
        background_color: "slice.backgroundColor" = "Slice Background Color";

        h_align: "slice.hAlign" = "Horizontal";
        v_align: "slice.vAlign" = "Vertical";
        align_default: "slice.alignDefault" = "Default";
        align_left: "slice.alignLeft" = "Left";
        align_center: "slice.alignCenter" = "Center";
        align_right: "slice.alignRight" = "Right";
        valign_default: "slice.valignDefault" = "Default";
        valign_top: "slice.valignTop" = "Top";
        valign_middle: "slice.valignMiddle" = "Middle";
        valign_baseline: "slice.valignBaseline" = "Baseline";
        valign_bottom: "slice.valignBottom" = "Bottom";
        background_matte: "slice.backgroundMatte" = "Matte";
        background_white: "slice.backgroundWhite" = "White";
        background_black: "slice.backgroundBlack" = "Black";
        html_note: "slice.htmlNote" = "The cell's text is the slice's HTML text.";
        /// Slice Options' place and size rows.
        dimensions: "slice.dimensions" = "Dimensions";
        x: "slice.x" = "X";
        y: "slice.y" = "Y";
        width: "slice.width" = "W";
        height: "slice.height" = "H";
        divide_title: "slice.divideTitle" = "Divide Slice";
        horizontally: "slice.horizontally" = "Divide Horizontally Into";
        vertically: "slice.vertically" = "Divide Vertically Into";
        divide_by: "slice.divideBy" = "Divide By";
        count: "slice.count" = "slices, evenly spaced";
        size: "slice.size" = "per slice";
        divide_value: "slice.divideValue" = "Value";
        /// The name a screen reader reads for one axis's Divide By group and value field: `{control}` the row's
        /// visible label, `{axis}` the axis's caption.
        axis_control: template "slice.axisControl" = "{control}, {axis}";
    }
}
