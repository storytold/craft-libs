//! `Wrap`, how a run of text fits its room: a plain enum the runtime's text editor reads too.

/// How a run fits its room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Wrap {
    /// One line at its natural width.
    #[default]
    Line,
    /// Wraps at the room's width.
    Wrap,
    /// One line, cut at the room's edge with no ellipsis, as many characters as fit: tabs that shrink to their first
    /// letters. The full text is the tooltip and accessible name, as for an elided run.
    Clip,
    /// One line, cut with an ellipsis at the end: names, titles, labels beside fixed controls.
    Elide,
    /// One line, cut with an ellipsis at the start: anything whose end says the most.
    ElideStart,
    /// One line, cut with an ellipsis in the middle, the end keeping a quarter of what stays: file names, where the
    /// extension and version suffix say as much as the start.
    ElideMiddle,
    /// One line, a folder or file path that drops leading folders first (`…/Pictures/Library`, `…\Pictures`), so the
    /// name at its end stays; a last name too long by itself is cut at its end.
    ElidePath,
    /// Wraps at the room's width and is cut with an ellipsis at the end of the given number of lines (at least 1). A
    /// word wider than the room is cut with the ellipsis at the end of its line, and the lines after it are not shown.
    Clamp(u8),
}

impl Wrap {
    /// Whether the run is one line cut to its room.
    pub const fn cuts(self) -> bool {
        matches!(self, Wrap::Elide | Wrap::ElideStart | Wrap::ElideMiddle | Wrap::ElidePath)
    }
}
