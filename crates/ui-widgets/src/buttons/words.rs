//! Built-in words of the buttons family.

craft_ui::words! {
    /// The words of the button components.
    pub struct ButtonWords {
        /// A split button's arrow part without its own `arrow_label`: the main part's label and what the arrow opens.
        split_options: template "splitButton.options" = "{label} options";
    }
}
