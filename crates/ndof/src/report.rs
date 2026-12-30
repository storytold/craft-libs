/// An owned report in the same coordinates as the other desktop clients.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Report {
    /// Slide, pull, press, tilt, roll and twist.
    Axes([i16; 6]),
    /// A Windows device is present but could not be opened.
    #[cfg(target_os = "windows")]
    OpenFailed,
    /// A Windows client is measuring the resting position.
    #[cfg(target_os = "windows")]
    Calibrating,
    /// Currently held buttons, indexed from zero.
    Buttons(u32),
    /// Invalidate state when a device starts reporting or its connection ends.
    Device {
        /// True on the first report of a new connection.
        connected: bool,
    },
}
