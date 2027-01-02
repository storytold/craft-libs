//! Built-in words of the text family.

craft_ui::words! {
    /// The words of text fields.
    pub struct TextWords {
        clear: "textField.clear" = "Clear";
        presets: "textField.presets" = "Presets";
        automatic: "textField.automatic" = "Auto";
        slider: "textField.slider" = "Slider";
        slider_of: template "textField.sliderOf" = "{field} slider";
        mixed: "textField.mixed" = "Mixed";
        range_integer: template "textField.rangeInteger" = "An integer between {low} and {high} is required. Closest value inserted.";
        range_value: template "textField.rangeValue" = "A value between {low} and {high} is required. Closest value inserted.";
        range_number: template "textField.rangeNumber" = "A number between {low} and {high} is required. Closest value inserted.";
        invalid_integer: template "textField.invalidInteger" = "Invalid numeric entry. An integer between {low} and {high} is required. Previous value inserted.";
        invalid_value: template "textField.invalidValue" = "Invalid numeric entry. A value between {low} and {high} is required. Previous value inserted.";
        invalid_number: template "textField.invalidNumber" = "Invalid numeric entry. A number between {low} and {high} is required. Previous value inserted.";
        invalid_closest_integer: template "textField.invalidClosestInteger" = "Invalid numeric entry. An integer between {low} and {high} is required. Closest value inserted.";
        invalid_closest_value: template "textField.invalidClosestValue" = "Invalid numeric entry. A value between {low} and {high} is required. Closest value inserted.";
        invalid_closest_number: template "textField.invalidClosestNumber" = "Invalid numeric entry. A number between {low} and {high} is required. Closest value inserted.";
        restored_number: template "textField.restoredNumber" = "Invalid numeric entry. A number between {low} and {high} is required. Restored last valid value.";
        range_end: template "textField.rangeEnd" = "{n} {unit}";
        copy: "textBlock.copy" = "Copy";
    }
}
