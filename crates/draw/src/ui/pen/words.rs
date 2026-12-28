//! The words of the Pen (`pen.*`).

craft_ui::words! {
    /// The Pen's words, English by default. The anchor template takes `{i}` and `{n}`, the selected one `{at}`.
    pub struct PenWords {
        /// The undo step of a drawn path and the accessible name of the draft.
        path: "pen.path" = "Path";
        /// The accessible name of the draft's anchors as a group.
        group: "pen.group" = "Path being drawn";
        /// An anchor's accessible name: "Anchor 3 of 5".
        anchor: template "pen.anchor" = "Anchor {i} of {n}";
        /// The coordinates of the Curvature Pen's selected anchor, which Backspace and Delete remove.
        selected: template "pen.selected" = "{at}, selected";
        /// What the draft is for assistive technology: the keys that move its anchors afterwards.
        description: "pen.description" = "Open path. Enter or Escape ends it; Direct Selection moves its anchors with the arrow keys.";
        /// The draft has a newly drawn anchor that the arrow keys can move.
        nudge_description: "pen.nudgeDescription" = "Open path. Arrow keys move the newest anchor. Enter or Escape ends the path.";
        /// The Curvature Pen's draft has an anchor that the arrow keys can move and Delete removes.
        nudge_picked_description: "pen.nudgePickedDescription" = "Open path. Arrow keys move the anchor pressed last and Delete removes it. Enter or Escape ends the path.";
    }
}
