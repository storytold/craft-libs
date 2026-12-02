//! `PathHandles`: how large the handles on a path's overlay are, app-wide.

/// How large the handles a path overlay draws are, app-wide: a [`BezierOverlay`](crate::ui::BezierOverlay)'s anchors
/// and the [`OffsetHandles`](crate::ui::OffsetHandles) marks on their stems. An app sets it once at its root
/// (`RootEnv::values`); every path overlay reads it. The sibling of
/// [`BoxHandles`](crate::ui::transform::BoxHandles) for a box. The handles' reach is the same in both, so a press finds
/// them as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum PathHandles {
    /// Anchors at `size.handle.sm`, and offset marks `size.handle.sm` across at the end of a stem three standard
    /// handles long.
    #[default]
    Standard,
    /// The handles a video editor's monitor draws on a mask's path (FilmCraft's): anchors and offset marks at
    /// `size.handle.md`, the marks at the end of a stem a standard and a small handle long, close to the outline.
    Fine,
}
