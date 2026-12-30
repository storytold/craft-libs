//! `WindowWords`: the words of a dialog running away from the window it asked for.

craft_ui::words! {
    /// The words of a container whose own window the host refused, running on its fallback layer instead.
    pub struct WindowWords {
        /// The announcement when a dialog's own window could not be opened and it shows in its opener's window
        /// instead, with a bad-tone edge around it.
        own_window_refused: "window.ownWindowRefused" = "Shown in this window; its own window could not be opened.";
    }
}
