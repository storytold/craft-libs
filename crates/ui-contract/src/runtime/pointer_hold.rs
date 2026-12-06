//! A running primary press that holds the pointer: hidden, with endless motion, put back at the press point.

use craft_host::target::ShellInfo;
use egui::Context;

/// Asks each pass of a running primary press to hold the pointer: hidden at the drag priority, with endless motion, and
/// back at the press point. The request is applied once per frame by the frame's input stage and ends when no press asks
/// for it.
pub fn hold_pointer(ctx: &Context) {
    let _ = ctx;
    todo!("ct.C11")
}

/// How the platform holds the pointer during a hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PointerHold {
    /// The pointer moves freely: no hold.
    Free,
    /// The platform locks the pointer in place and reports motion.
    Locked,
    /// The pointer moves and is put back at the press point.
    PutBack,
    /// As `PutBack`, with the put-back folded into the motion the window reports.
    PutBackFolded,
}

impl PointerHold {
    /// The hold the platform of `shell` takes.
    pub fn of(shell: &ShellInfo) -> PointerHold {
        let _ = shell;
        todo!("ct.C11")
    }
}
