//! The window's dialog host: one [`DialogHost`] per [`WindowKey`], shared by the shell that runs it and the bodies that
//! open dialogs on it.
//!
//! `Slot` needs `Clone` and belongs to one container id, and the host is neither `Clone` nor per container, so the
//! shell keeps the hosts in a context service keyed by window. [`WindowDialogs`] is the shared handle to one of them.

use crate::contract::BodyCx;
use crate::dialog::DialogHost;
use crate::runtime::egui::memory;
use crate::runtime::env::WindowKey;
use egui::{Context, Ui};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, TryLockError};

/// The hosts of the context's windows.
#[derive(Default)]
struct Hosts(HashMap<WindowKey, WindowDialogs>);

/// A window's dialog host, as a handle that clones cheaply. The `AppShell` of the window runs the host after its body
/// in each pass, so a dialog opened in any pass shows over the window from that pass on and its answer waits for
/// `take` until the app reads it.
///
/// While the host runs its dialogs, or inside a `with` closure, [`ShellDialogsCx::dialogs`] returns `None`: a dialog being run
/// opens children with the host methods of its own (`DialogHost::open_child`).
#[derive(Clone, Default)]
pub struct WindowDialogs {
    host: Arc<Mutex<DialogHost>>,
    /// The context the handle was taken from: `with` reads the layer whose body is running there.
    ctx: Option<Context>,
}

impl WindowDialogs {
    /// The host of `window` that its `AppShell` runs, created on first use: for app code outside a body (the control
    /// channel, command handlers, the per-frame result pump). Never call [`with`](Self::with) from inside a dialog the
    /// host runs: that is its own lock. [`ShellDialogsCx::dialogs`] stays the body path.
    pub fn of(ctx: &Context, window: &WindowKey) -> WindowDialogs {
        let host = memory::with::<Hosts, _>(ctx, |hosts| Arc::clone(&hosts.0.entry(window.clone()).or_default().host));
        WindowDialogs { host, ctx: Some(ctx.clone()) }
    }

    /// The host of `window` when a body has asked for it.
    pub(super) fn existing(ctx: &Context, window: &WindowKey) -> Option<WindowDialogs> {
        let host = memory::with::<Hosts, _>(ctx, |hosts| hosts.0.get(window).map(|dialogs| Arc::clone(&dialogs.host)))?;
        Some(WindowDialogs { host, ctx: Some(ctx.clone()) })
    }

    /// Runs `f` on the host. A dialog `f` opens from inside a layer's body (a flyout's panel) is opened from that layer
    /// (`DialogHost::opened_from`): a popup it shows is a child of the layer while the layer is open.
    pub fn with<R>(&self, f: impl FnOnce(&mut DialogHost) -> R) -> R {
        let from = self.ctx.as_ref().and_then(crate::runtime::overlay::drawing_parent);
        self.host.lock().unwrap_or_else(PoisonError::into_inner).opened_from(from, f)
    }

    /// Runs the open dialogs for this pass.
    pub(super) fn run(&self, ui: &mut Ui) {
        self.host.lock().unwrap_or_else(PoisonError::into_inner).run(ui);
    }
}

/// The window's dialog host, on a body's `BodyCx`.
pub trait ShellDialogsCx {
    /// The dialog host of the window this body is in; `None` where no shell scope is set, and while the host is locked:
    /// a dialog the host is running, or a `with` closure, reaches the host through its own `DialogHost` value
    /// (`open_child`), and this call would wait on a lock its own thread holds. Only an `AppShell` runs the host. Two
    /// windows ([`WindowKey`]s) have two hosts. A dialog opened here shows over the window after the body in the same
    /// pass.
    fn dialogs(&self) -> Option<WindowDialogs>;
}

impl ShellDialogsCx for BodyCx<'_> {
    fn dialogs(&self) -> Option<WindowDialogs> {
        let window = self.shell()?;
        let dialogs = WindowDialogs::of(self.memory.ctx(), window.window());
        let free = !matches!(dialogs.host.try_lock(), Err(TryLockError::WouldBlock));
        free.then_some(dialogs)
    }
}
