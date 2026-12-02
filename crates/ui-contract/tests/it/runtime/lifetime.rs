//! SDK installation and a UI pass must not extend an egui context's lifetime.

use craft_ui::InstallSpec;
use craft_ui::testing::trial;
use craft_window::system::NoWindows;
use egui::{Context, Plugin};
use std::sync::{Arc, Weak};

// Only the plugin owns this token. The result is a weak observer, not a handle to the context or its data map.
struct Liveness {
    _owner: Arc<()>,
}

impl Plugin for Liveness {
    fn debug_name(&self) -> &'static str {
        "SDK lifetime witness"
    }
}

fn witness(ctx: &Context) -> Weak<()> {
    let owner = Arc::new(());
    let weak = Arc::downgrade(&owner);
    ctx.add_plugin(Liveness { _owner: owner });
    weak
}

fn new_context(install: bool) -> Context {
    let ctx = Context::default();
    if install {
        craft_ui::install(&ctx, InstallSpec::new(Default::default(), Arc::new(NoWindows))).expect("SDK installs into a fresh context");
    }
    ctx
}

fn draw_label(ctx: &Context) {
    ctx.run_ui(Default::default(), |ui| {
        ui.label("Window lifetime witness");
    })
    .drop_without_applying_deltas();
}

fn survives_join(install: bool, frame: bool, on_exit: bool) -> bool {
    let weak = std::thread::spawn(move || {
        let ctx = new_context(install);
        let weak = witness(&ctx);
        if frame {
            draw_label(&ctx);
        }
        if on_exit {
            ctx.on_exit();
        }
        assert!(weak.upgrade().is_some(), "the context still owns its plugin while alive");
        drop(ctx);
        weak
    })
    .join()
    .expect("the context's owning thread exits normally");
    weak.upgrade().is_some()
}

#[trial]
fn unframed_sdk_and_plain_egui_release_their_contexts() {
    assert!(!survives_join(false, true, false), "a plain egui label releases its plugin after thread exit");
    assert!(!survives_join(true, false, false), "installing the SDK alone releases its plugin after thread exit");
}

#[trial]
fn a_framed_sdk_context_releases_its_plugin_after_thread_exit() {
    let without_exit = survives_join(true, true, false);
    let with_exit = survives_join(true, true, true);
    assert!(!without_exit && !with_exit, "a framed SDK context outlived its thread: ordinary drop={without_exit}, on_exit then drop={with_exit}");
}
