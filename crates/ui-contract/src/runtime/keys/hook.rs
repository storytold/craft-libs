//! What an app's `before_input` hook answers, and what made an edit. The key reader notes both; the hooks themselves are in
//! `contract::hooks`.

use craft_behavior::Intent;

/// Who gets the input.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum InputReply {
    /// The control, as without the hook. What the control leaves goes on to the dialog or panel around it.
    Control,
    /// The control, and nothing after it.
    ControlOnly,
    /// The app: the control never sees it, and [`input_for_app`](crate::contract::input_for_app) reports it.
    App,
    /// The dialog or panel around the control, as if the control had left it. An arrow a slider row takes by its
    /// `ScalarKeyPolicy` has no way around: it reaches nothing.
    Around,
    /// The control, which gets this in its place, in a text too: a key can type a text, and a typed letter can move the
    /// caret or delete. A text acts on what typing or a key of the platform gives (a move's `lead` aside); anything
    /// else reaches the control only.
    Instead(Intent),
}

/// What made an edit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EditCause {
    /// Typed text, applied as typed or on commit.
    Typing,
    /// A key.
    Key,
    /// The wheel.
    Wheel,
    /// A press or a drag.
    Pointer,
    /// A screen reader or another assistive tool.
    Assistive,
    /// Anything else: a reset, a preset, the edit of a control built inside this one.
    #[default]
    Other,
}
