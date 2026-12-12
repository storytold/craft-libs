//! SDK installation and a UI pass must not extend an egui context's lifetime.

use craft_host::target::{WindowKind, WindowState};
use craft_ui::InstallSpec;
use craft_ui::contract::{MemoView, Show as _};
use craft_ui::runtime::env::Env;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{MemoRun, last_frame_memo_runs, trial};
use craft_ui_test_kit::windows::Windows;
use craft_window::system::NoWindows;
use egui::{Context, Plugin, RawInput, Ui, ViewportBuilder, ViewportId, vec2};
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

#[trial]
fn dropping_a_context_with_nested_viewports_leaves_an_independent_context_live() {
    let window = Windows::new();
    let offscreen = new_context(true);
    let window_life = witness(&window.ctx);
    let offscreen_life = witness(&offscreen);
    let child = ViewportId::from_hash_of("context lifetime child");
    for _ in 0..2 {
        window.frame(vec![], vec![], |ui| {
            let root = Env::of(ui);
            let root_kind = root.view().shell().window.kind;
            ui.ctx().show_viewport_immediate(child, ViewportBuilder::default(), |child_ui, _| {
                assert_eq!(child_ui.ctx().viewport_id(), child, "the child runs a real nested pass");
                assert_eq!(Env::of(child_ui).view().shell().window.kind, WindowKind::Tool, "the child sees its own shell");
                draw_label(&offscreen);
            });
            assert_eq!(ui.ctx().viewport_id(), ViewportId::ROOT, "nested passes restore the root");
            assert_eq!(Env::of(ui).view().shell().window.kind, root_kind, "the root keeps its own shell");
        });
    }
    let last_env = Env::of_root(&window.ctx);
    drop(window);
    assert!(window_life.upgrade().is_none(), "even a live environment snapshot does not own its context");
    assert_ne!(last_env.view().shell().window.kind, WindowKind::Tool, "the last root snapshot is still readable");
    assert!(offscreen_life.upgrade().is_some(), "dropping a window does not touch the live offscreen context");
    draw_label(&offscreen);
    drop(offscreen);
    assert!(offscreen_life.upgrade().is_none(), "the independent context also releases its plugin");
}

/// One unchanged memo key whose output distinguishes both tracked inputs from its fixed geometry.
fn read_env(_: &mut (), ui: &mut Ui) -> u8 {
    let env = Env::of(ui);
    let view = env.view();
    Block::new(vec2(32.0, 20.0)).show(ui);
    u8::from(view.shell().window.state == WindowState::Maximized) | (u8::from(view.keyboard_layout().is_latin()) << 1)
}

#[trial]
fn replay_refreshes_when_only_the_shell_or_keyboard_layout_changes() {
    let ctx = new_context(true);
    let frame = |maximized: bool, latin: bool| {
        let mut input = RawInput { keyboard_layout_is_latin: Some(latin), ..RawInput::default() };
        input.viewports.entry(ViewportId::ROOT).or_default().maximized = Some(maximized);
        let mut actual = None;
        ctx.run_ui(input, |ui| {
            actual = MemoView::new("env input witness", (), read_env).show(ui);
        })
        .drop_without_applying_deltas();
        let runs = last_frame_memo_runs(&ctx).into_iter().map(|(_, _, run)| run).collect::<Vec<_>>();
        (actual, runs)
    };
    for _ in 0..8 {
        frame(false, true);
    }
    assert_eq!(frame(false, true), (Some(2), vec![MemoRun::Replayed]), "the unchanged frame replays");
    let (value, runs) = frame(true, true);
    assert_eq!(value, Some(3), "an unrelated shell fact must invalidate the old read");
    assert!(runs.contains(&MemoRun::Ran), "the shell-only change runs the view: {runs:?}");
    assert_eq!(frame(true, true), (Some(3), vec![MemoRun::Replayed]), "the new shell snapshot replays");
    let (value, runs) = frame(true, false);
    assert_eq!(value, Some(1), "the keyboard-layout-only change must invalidate the old read");
    assert!(runs.contains(&MemoRun::Ran), "the keyboard-only change runs the view: {runs:?}");
    assert_eq!(frame(true, false), (Some(1), vec![MemoRun::Replayed]), "the new keyboard snapshot replays");
}
