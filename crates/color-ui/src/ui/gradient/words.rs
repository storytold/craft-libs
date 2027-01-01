//! The words of the gradient stop bar, its fields and the canvas gradient line's marker texts.

craft_ui::words! {
    /// The gradient editor's words. Templates take `{i}`, `{n}`, `{location}`, `{hex}`, `{opacity}`, `{colors}`,
    /// and `{opacities}`.
    pub struct GradientWords {
        /// A colour stop's accessible name: "Color stop {i} of {n}".
        color_stop: template "gradient.colorStop" = "Color stop {i} of {n}";
        /// A colour stop's accessible value: "{location}, {hex}".
        color_value: template "gradient.colorValue" = "{location}, {hex}";
        /// A colour stop's accessible value under `StopRows::Combined`.
        color_opacity_value: template "gradient.colorOpacityValue" = "{location}, {hex}, opacity {opacity}";
        /// An opacity stop's accessible name: "Opacity stop {i} of {n}".
        opacity_stop: template "gradient.opacityStop" = "Opacity stop {i} of {n}";
        /// An opacity stop's accessible value: "{location}, opacity {opacity}".
        opacity_value: template "gradient.opacityValue" = "{location}, opacity {opacity}";
        /// A colour midpoint's accessible name: "Midpoint {i}".
        midpoint: template "gradient.midpoint" = "Midpoint {i}";
        /// An opacity midpoint's accessible name: "Opacity midpoint {i}".
        opacity_midpoint: template "gradient.opacityMidpoint" = "Opacity midpoint {i}";
        /// The count of colour stops in the bar's value under `StopRows::Split`.
        color_stops: count "gradient.colorStops" = "{n} color stop" | "{n} color stops";
        /// The count of opacity stops in the bar's value under `StopRows::Split`.
        opacity_stops: count "gradient.opacityStops" = "{n} opacity stop" | "{n} opacity stops";
        /// The bar's value under `StopRows::Split`: "{colors}, {opacities}".
        split_value: template "gradient.splitValue" = "{colors}, {opacities}";
        /// The count of stops in the bar's value under `StopRows::Combined`.
        bar_stops: count "gradient.barStops" = "{n} stop" | "{n} stops";
        /// The Color field's label.
        color: "gradient.color" = "Color";
        /// The Opacity field's label.
        opacity: "gradient.opacity" = "Opacity";
        /// The Location field's label.
        location: "gradient.location" = "Location";
        /// The Midpoint field's label.
        midpoint_field: "gradient.midpointField" = "Midpoint";
        /// The Delete button's accessible name and tooltip: "Delete stop".
        delete: "gradient.deleteStop" = "Delete stop";
        /// A colour stop's Location field's accessible name under `stops_group`.
        color_location: "gradient.colorStopLocation" = "Location of color stop";
        /// An opacity stop's Location field's accessible name under `stops_group`.
        opacity_location: "gradient.opacityStopLocation" = "Location of opacity stop";
        /// A colour stop's Delete button's accessible name and tooltip under `stops_group`.
        delete_color: "gradient.deleteColorStop" = "Delete color stop";
        /// An opacity stop's Delete button's accessible name and tooltip under `stops_group`.
        delete_opacity: "gradient.deleteOpacityStop" = "Delete opacity stop";
        /// The location field's label under `StopFields::Transparency`.
        position: "gradient.position" = "Position";
        /// The transparency slider's label under `StopFields::Transparency`.
        transparency: "gradient.transparency" = "Transparency";
        /// The remove button's text under `StopFields::Transparency`.
        remove_stop: "gradient.removeStop" = "Remove stop";
        /// The name of the selected stop's fields.
        stop_fields: "gradient.stopFields" = "Selected stop";
        /// The name of the colour popover.
        popover: "gradient.colorPopover" = "Stop color";
    }
}
