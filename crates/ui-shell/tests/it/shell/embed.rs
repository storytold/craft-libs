//! An app that drives its own frames hosts the runtime through the `embed` hooks alone.

use craft_behavior::Intent;
use craft_ui::contract::{Bind, Props as _, Role, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::fonts::{I18nScripts, UiFonts};
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, FirePhase, Scope};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::FrameInput;
use craft_ui::runtime::keys;
use craft_ui::runtime::open::{self, OpenRequest};
use craft_ui::runtime::{frame as runtime_frame, measure};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::shell::DocumentWindow;
use craft_ui::shell::embed::{self, CloseDecision};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Frames, install_spec, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Key, Modifiers};

/// The app's own state: its dialog's open state and the Escapes it read at window level.
#[derive(Default)]
struct App {
    open: bool,
    window_escapes: u32,
}

/// One frame as an eframe app with its own `App` runs it: `raw_input_hook`, then `logic` and `ui` in the pass.
fn frame(frames: &mut Frames, app: &mut App, events: Vec<Event>) {
    embed::before_input(&frames.ctx, |_| FrameInput::new(RootEnv::default()));
    frames.frame_without_input(events, |ui| {
        embed::logic(ui.ctx(), || CloseDecision::Close);
        Dialog::new("Settings").opened(Bind::bound(&mut app.open)).buttons([FooterButton::new("Done", DialogRole::Accept)]).show(ui, |_, _| {});
        // Last in the UI: what no component took.
        keys::with_window_intents(ui.ctx(), false, |window| {
            let took = window.take(Intent::Cancel);
            app.window_escapes += u32::from(took);
            took
        });
    });
}

fn idle(frames: &mut Frames, app: &mut App, n: usize) {
    for _ in 0..n {
        frame(frames, app, Vec::new());
    }
}

/// An Escape press and release, then frames until the window rests (a closing dialog's fade has ended).
fn escape(frames: &mut Frames, app: &mut App) {
    frame(frames, app, vec![key_press(Key::Escape, Modifiers::NONE)]);
    frame(frames, app, vec![key_release(Key::Escape, Modifiers::NONE)]);
    for _ in 0..60 {
        frame(frames, app, Vec::new());
        if frames.repaint_delay().is_none() {
            break;
        }
    }
}

/// The app opens a framework dialog and Escape closes it; the next Escape, which no component takes, reaches the
/// app's window-level read, which the dialog's Escape never did.
#[trial]
fn an_app_with_its_own_frame_loop_hosts_a_dialog_and_reads_the_escape_no_component_took() {
    let mut frames = Frames::uninstalled();
    embed::install(&frames.ctx, install_spec(), &UiFonts::new(&I18nScripts)).expect("a fresh context takes the runtime");
    let mut app = App::default();
    idle(&mut frames, &mut app, 2);
    app.open = true;
    idle(&mut frames, &mut app, 3);
    assert!(!frames.tree().with_role(Role::DIALOG).is_empty(), "the dialog shows");
    escape(&mut frames, &mut app);
    assert!(!app.open, "Escape closes the dialog");
    assert_eq!(app.window_escapes, 0, "the dialog took its Escape");
    escape(&mut frames, &mut app);
    assert_eq!(app.window_escapes, 1, "the app reads the Escape no component took");
}

/// Requests from both passes survive together, while measuring records the skipped effect.
#[trial]
fn open_requests_from_two_passes_reach_the_output_once_in_order_and_a_measuring_pass_queues_none() {
    let mut frames = Frames::uninstalled();
    embed::install(&frames.ctx, install_spec(), &UiFonts::new(&I18nScripts)).expect("a fresh context takes the runtime");
    embed::before_input(&frames.ctx, |_| FrameInput::new(RootEnv::default()));
    let mut requests = Vec::new();
    let mut effects = Vec::new();
    frames.frame_without_input(Vec::new(), |ui| {
        let ctx = ui.ctx();
        let pass = ctx.current_pass_index();
        open::request_open(ctx, OpenRequest::url(pass.to_string(), true));
        if pass == 0 {
            ctx.request_discard("exercise both passes");
        } else {
            measure::run(ctx, || open::request_open(ctx, OpenRequest::url("measured", true)));
            effects = measure::take_effects(ctx);
            requests = runtime_frame::take_output(ctx).opened;
            assert!(runtime_frame::take_output(ctx).opened.is_empty());
        }
    });
    assert_eq!(requests, [OpenRequest::url("0", true), OpenRequest::url("1", true)]);
    assert!(effects.contains(&"open_url"));
}

/// A host with its own frame loop opens a component's link with no step of its own: `embed::before_input` runs the
/// request through the installed opener, refuses a scheme other than `http`, `https` and `mailto` and hands the
/// refusal to the host in `open_failures`.
#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn a_hand_rolled_host_opens_a_requested_link_and_hears_of_a_refused_scheme() {
    use std::sync::{Arc, Mutex};
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorder = Arc::clone(&seen);
    let spec = install_spec().open_links(move |url| {
        recorder.lock().unwrap().push(url.to_owned());
        Ok(())
    });
    let frames = Frames::uninstalled();
    embed::install(&frames.ctx, spec, &UiFonts::new(&I18nScripts)).expect("a fresh context takes the runtime");
    let mut outputs = Vec::new();
    for urls in [vec!["https://example.com/community", "javascript:alert(1)", "file:///etc/passwd"], Vec::new()] {
        embed::before_input(&frames.ctx, |output| {
            outputs.push(output);
            FrameInput::new(RootEnv::default())
        });
        // The host's own pass, not `Frames`' (whose frames take the open requests for their own record).
        let mut painted = frames.ctx.run_ui(egui::RawInput::default(), |ui| {
            for url in &urls {
                open::request_open(ui.ctx(), OpenRequest::url(*url, true));
            }
        });
        painted.textures_delta.clear();
    }
    embed::before_input(&frames.ctx, |output| {
        outputs.push(output);
        FrameInput::new(RootEnv::default())
    });
    assert_eq!(*seen.lock().unwrap(), ["https://example.com/community"], "the link opens once, and only the https one");
    let output = outputs.get(1).expect("the frame after the request");
    assert!(output.opened.is_empty(), "the requests have run, so the host has none left to run");
    let refused: Vec<_> = output.open_failures.iter().map(|(request, _)| request.clone()).collect();
    assert_eq!(refused, [OpenRequest::url("javascript:alert(1)", true), OpenRequest::url("file:///etc/passwd", true)]);
}

/// A missing path fails before reveal attempts D-Bus or starts an opener; the worker wakes the host.
#[cfg(not(target_arch = "wasm32"))]
#[trial]
fn a_reveal_of_a_missing_path_comes_back_in_open_failures() {
    let mut frames = Frames::uninstalled();
    embed::install(&frames.ctx, install_spec(), &UiFonts::new(&I18nScripts)).expect("a fresh context takes the runtime");
    // Let the host consume egui's initial repaint requests before checking the worker's wake.
    embed::before_input(&frames.ctx, |_| FrameInput::new(RootEnv::default()));
    for _ in 0..3 {
        frames.frame_without_input(Vec::new(), |_| {});
    }
    let path = std::env::temp_dir().join(format!("craft-missing-reveal-{}", std::process::id())).join("missing");
    let request = OpenRequest::Reveal(path);
    let (wake, repaint) = std::sync::mpsc::channel();
    frames.ctx.set_request_repaint_callback(move |_| {
        let _ = wake.send(());
    });
    open::run(&frames.ctx, &request).expect("the worker starts");
    repaint.recv_timeout(std::time::Duration::from_secs(5)).expect("the reveal worker requests a repaint");
    let mut failures = Vec::new();
    embed::before_input(&frames.ctx, |output| {
        failures.extend(output.open_failures);
        FrameInput::new(RootEnv::default())
    });
    assert!(matches!(failures.as_slice(), [(failed, error)] if failed == &request && !error.is_empty()));
}

/// A `FrameInput` installed via `embed::before_input` survives `Windows::frame` and reaches a child viewport pass.
#[trial]
fn before_input_survives_windows_frame_and_reaches_child_viewport() {
    const CLOSE: &str = "trialEmbed.close";
    let catalog = AppCatalog::new(
        vec![CommandDef::new(CLOSE, "Close", Scope::app()).with_default(Binding::parse("Cmd+W").expect("the trial's chord parses"))],
        1,
    )
    .expect("the trial's catalog is valid");
    let windows = Windows::new();
    let frame_input = || FrameInput::new(RootEnv::default()).commands(CommandInput::new().catalog(catalog.clone()));
    let show = |root: Vec<Event>, child: Vec<Event>| {
        windows.frame(root, child, |ui| {
            embed::logic(ui.ctx(), || CloseDecision::Close);
            DocumentWindow::new("Document").id_salt("doc").show(ui, |_, _| {});
        });
    };

    embed::before_input(&windows.ctx, |_| frame_input());
    show(vec![], vec![]);

    embed::before_input(&windows.ctx, |_| frame_input());
    show(vec![], vec![key_press(Key::W, Modifiers::COMMAND)]);

    let mut fired = Vec::new();
    embed::before_input(&windows.ctx, |out| {
        fired = out.fired;
        frame_input()
    });
    show(vec![], vec![key_release(Key::W, Modifiers::COMMAND)]);

    assert!(
        fired.iter().any(|item| item.command.id == CLOSE && item.phase == FirePhase::Press),
        "the shortcut installed by embed::before_input must survive Windows::frame and fire in the child viewport; got {fired:?}",
    );
}
