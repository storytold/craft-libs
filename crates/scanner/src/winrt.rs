//! The Windows Runtime on threads that browse or watch scanners. Windows asks that a thread belong to an apartment
//! before it uses Windows Runtime objects.

use windows::Foundation::Uri;
use windows::core::IInspectable;

/// Make the Windows Runtime ready on this thread, or say why Windows would not. A thread already in an apartment,
/// the caller's own included, stays in it. A thread in none joins the process's multithreaded apartment, which
/// `windows-core` keeps for the rest of the process when an activation factory is asked for from such a thread. This
/// asks for one outright, since a factory an earlier call cached is handed back without asking Windows.
pub(crate) fn ready() -> windows::core::Result<()> {
    windows::core::factory::<Uri, IInspectable>().map(drop)
}
