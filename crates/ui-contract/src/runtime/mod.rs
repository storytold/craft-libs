//! Per-pass and per-frame services and the one egui adapter.

pub mod access;
#[cfg(feature = "testing")]
pub(crate) mod audit;
pub mod commands;
pub mod cursor;
pub mod derived;
pub mod drag;
pub mod edit;
pub mod egui;
pub mod env;
pub mod focus;
pub mod frame;
pub mod ime;
pub(crate) mod inputs;
pub mod inspect;
pub mod install;
pub mod keys;
pub mod layout_memory;
pub(crate) mod lazy;
#[doc(hidden)]
pub mod lock_keys;
#[doc(hidden)]
pub mod measure;
pub mod memory;
pub(crate) mod moment;
pub mod motion;
pub mod open;
pub mod overlay;
pub(crate) mod pass_state;
pub mod pen;
pub mod pending;
pub mod pointer;
pub mod pointer_hold;
pub(crate) mod reads;
pub(crate) mod replay;
pub mod requests;
pub mod sampler;
pub(crate) mod shift;
pub(crate) mod text_budget;
pub(crate) mod tip;
pub mod toast;
pub(crate) mod toggle_sweep;
pub mod wheel;
pub mod windows;
pub mod words;

/// A pass of one viewport asked for from outside a pass: a component or tool keeps it instead of a context.
pub use self::egui::repaint::Waker;
pub use ::egui::RecordShift;
pub use install::{InstallError, InstallSpec, LinkOpener, install};
#[doc(hidden)]
pub use replay::{hole as shown_apart, journal, open_depth};
pub use shift::{Clip, Shift};

/// Drops the kept runs, in every viewport, of the memoized views that showed the component `owner`, so each runs again
/// instead of replaying: for a release, from outside its show pass, of what the component keeps, such as its textures.
#[doc(hidden)]
pub fn invalidate_owner(ctx: &::egui::Context, owner: ::egui::Id) {
    lazy::invalidate_owner(ctx, owner);
}

/// Whether the running code is a run of the replay audit (`CRAFT_UI_AUDIT_REPLAY=1`, test builds only): a run of a view
/// that would replay, which state kept across passes treats as that replay. `false` outside test builds.
#[doc(hidden)]
pub fn in_audit_run(ctx: &::egui::Context) -> bool {
    #[cfg(feature = "testing")]
    {
        replay::in_audit_run(ctx)
    }
    #[cfg(not(feature = "testing"))]
    {
        let _ = ctx;
        false
    }
}
