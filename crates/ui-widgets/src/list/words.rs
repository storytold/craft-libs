//! Built-in words of the list family.

craft_ui::words! {
    /// The words of the list family's built-in states and parts.
    pub struct ListWords {
        no_findings: "findingsList.noFindings" = "No findings";
        clipped: "listRow.clipped" = "Clipped to the layer below";
        thumb_none: "thumbSize.none" = "None";
        thumb_small: "thumbSize.small" = "Small";
        thumb_medium: "thumbSize.medium" = "Medium";
        thumb_large: "thumbSize.large" = "Large";
        thumb_custom: "thumbSize.custom" = "Custom";
        toggle_visibility: "toggleCell.visibility" = "Visibility {row}";
        toggle_lock: "toggleCell.lock" = "Lock {row}";
        label_none: "list.labelNone" = "None";
        label_red: "list.labelRed" = "Red";
        label_orange: "list.labelOrange" = "Orange";
        label_yellow: "list.labelYellow" = "Yellow";
        label_green: "list.labelGreen" = "Green";
        label_seafoam: "list.labelSeafoam" = "Seafoam";
        label_blue: "list.labelBlue" = "Blue";
        label_indigo: "list.labelIndigo" = "Indigo";
        label_magenta: "list.labelMagenta" = "Magenta";
        label_fuchsia: "list.labelFuchsia" = "Fuchsia";
        label_violet: "list.labelViolet" = "Violet";
        label_gray: "list.labelGray" = "Gray";
        expand: "listRow.expand" = "Expand {row}";
        collapse: "listRow.collapse" = "Collapse {row}";
        expand_tip: "listRow.expandTip" = "Expand (Alt-click: all groups)";
        collapse_tip: "listRow.collapseTip" = "Collapse (Alt-click: all groups)";
        more: "listRow.more" = "More ({row})";
        broken_row: "richList.brokenRow" = "This row cannot be shown";
        scrolls_sideways: "planRow.scrollsSideways" = "Scrolls sideways";
        current_match: "planRow.currentMatch" = "Current match";
        located: "planRow.located" = "Jumped to here";
        cells_value: "listRow.cellsValue" = "{row}: {cells}";
    }
}
