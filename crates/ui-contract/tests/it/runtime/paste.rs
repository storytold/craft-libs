//! A paste the platform delivers as a clipboard event while no focused component lists Paste fires the app's Paste
//! command with the event's content, so the app pastes what the event held in the pass that runs the command.

use craft_ui::contract::Tracked;
use craft_ui::runtime::commands::{CommandInput, CommandRef, CommandSet as _, CommandState, CommandStates, EditCommands};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Frames, install_spec, trial};
use egui::{Event, Ui};

#[trial]
fn requested_paste_keeps_its_point_until_clipboard_delivery() {
    let mut frames = Frames::new();
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    let point = egui::pos2(120.0, 180.0);
    craft_ui::runtime::commands::request_paste_at(&frames.ctx, point);
    frames.idle(1, &mut show);
    frames.frame(vec![Event::Paste("content".into())], &mut show);
    let mut delivered = Vec::new();
    for _ in 0..3 {
        delivered.extend(take_output(&frames.ctx).fired.into_iter().filter(|fired| fired.pasted.is_some()));
        frames.idle(1, &mut show);
    }
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].paste_at, Some(point));
}

/// The content used to be dropped with the event, and the platform's offer of it lapsed a pass before the command ran,
/// so the app's paste found nothing.
#[trial]
fn an_app_paste_carries_the_content_of_its_clipboard_event() {
    let mut frames = Frames::new();
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    let mut pasted = Vec::new();
    frames.frame(vec![Event::Paste("pasted words".into())], &mut show);
    for _ in 0..2 {
        pasted.extend(take_output(&frames.ctx).fired.into_iter().filter_map(|fired| fired.pasted?.text));
        frames.idle(1, &mut show);
    }
    pasted.extend(take_output(&frames.ctx).fired.into_iter().filter_map(|fired| fired.pasted?.text));
    assert_eq!(pasted.iter().map(|text| &**text).collect::<Vec<_>>(), ["pasted words"], "the Paste command carries the event's text, once");
}

/// An app whose own state disables Paste (nothing of its own to paste) may still answer the key with what the
/// platform's clipboard holds, so the declined command carries the event's content as a fired one does.
#[trial]
fn a_declined_app_paste_carries_the_content_of_its_clipboard_event() {
    let mut frames = Frames::new();
    let mut states = Tracked::new(CommandStates::new());
    states.set(CommandRef::new(EditCommands::Paste.id()), CommandState::new().enabled(false));
    frames.commands(CommandInput::new().states(&states));
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);
    frames.frame(vec![Event::Paste("pasted words".into())], &mut show);
    let (mut fired, mut declined) = (Vec::new(), Vec::new());
    for _ in 0..3 {
        let output = take_output(&frames.ctx);
        fired.extend(output.fired.into_iter().filter(|fired| fired.command.id == EditCommands::Paste.id()));
        declined.extend(output.declined.into_iter().filter_map(|declined| declined.pasted?.text));
        frames.idle(1, &mut show);
    }
    assert!(fired.is_empty(), "the disabled Paste does not run: {fired:?}");
    assert_eq!(declined.iter().map(|text| &**text).collect::<Vec<_>>(), ["pasted words"], "the declined Paste carries the event's text");
}

#[trial]
fn host_clipboard_request_paste_at_delivers_large_image_without_egui_request_paste() {
    use craft_platform::clipboard::{Clipboard, ClipboardBackend as _, ClipboardImage, Flavor, MemoryClipboard};

    let mut memory = MemoryClipboard::default();
    let (width, height) = (3840u32, 2160u32);
    let image = ClipboardImage { width, height, rgba: vec![128u8; (width as usize) * (height as usize) * 4] };
    memory.write(&[Flavor::rgba8(&image)]).expect("write image");

    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(memory))).expect("the runtime installs once");
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    let point = egui::pos2(64.0, 96.0);
    let mut output = frames.ctx.run_ui(Default::default(), |ui| {
        craft_ui::runtime::commands::request_paste_at(ui.ctx(), point);
    });
    output.textures_delta.clear();
    let requested_egui = output.viewport_output.values().any(|vp| vp.commands.contains(&egui::ViewportCommand::RequestPaste));
    assert!(!requested_egui, "host clipboard paste should not emit ViewportCommand::RequestPaste");

    frames.idle(1, &mut show);
    let delivered: Vec<_> = take_output(&frames.ctx).fired.into_iter().filter(|fired| fired.pasted.is_some()).collect();
    assert_eq!(delivered.len(), 1, "expected one delivered paste: {delivered:?}");
    assert_eq!(delivered[0].paste_at, Some(point));
    let pasted_size = delivered[0].pasted.as_ref().and_then(|content| content.image.as_ref()).map(|img| img.size);
    assert_eq!(pasted_size, Some([3840, 2160]));
}

#[trial]
fn host_clipboard_unavailable_falls_back_to_request_paste() {
    use craft_platform::clipboard::{Clipboard, ClipboardBackend, ClipboardError, ClipboardImage, Flavor};
    use std::path::PathBuf;

    struct UnavailableClipboard;
    impl ClipboardBackend for UnavailableClipboard {
        fn write(&mut self, _flavors: &[Flavor]) -> Result<usize, ClipboardError> {
            Err(ClipboardError::Unavailable)
        }
        fn read(&mut self, _mimes: &[&str], _limit: u64) -> Result<Option<Flavor>, ClipboardError> {
            Err(ClipboardError::Unavailable)
        }
        fn read_image(&mut self, _limit: u64) -> Result<Option<ClipboardImage>, ClipboardError> {
            Err(ClipboardError::Unavailable)
        }
        fn read_files(&mut self, _limit: usize) -> Result<Option<Vec<PathBuf>>, ClipboardError> {
            Err(ClipboardError::Unavailable)
        }
        fn has(&mut self, _mimes: &[&str]) -> bool {
            false
        }
    }

    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(UnavailableClipboard))).expect("the runtime installs once");
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    let point = egui::pos2(32.0, 48.0);
    let mut output = frames.ctx.run_ui(Default::default(), |ui| {
        craft_ui::runtime::commands::request_paste_at(ui.ctx(), point);
    });
    output.textures_delta.clear();
    let requested_egui = output.viewport_output.values().any(|vp| vp.commands.contains(&egui::ViewportCommand::RequestPaste));
    assert!(requested_egui, "unavailable host clipboard should fall back to ViewportCommand::RequestPaste");

    frames.frame(vec![Event::Paste("fallback".into())], &mut show);
    let mut delivered = Vec::new();
    for _ in 0..3 {
        delivered.extend(take_output(&frames.ctx).fired.into_iter().filter(|fired| fired.pasted.is_some()));
        frames.idle(1, &mut show);
    }
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].paste_at, Some(point));
    assert_eq!(delivered[0].pasted.as_ref().and_then(|content| content.text.as_deref()), Some("fallback"));
}

#[trial]
fn direct_host_paste_clears_previous_pending_paste_request() {
    use craft_platform::clipboard::{Clipboard, MemoryClipboard};
    use craft_ui::runtime::commands::{ClipItem, ClipboardHandle};

    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(MemoryClipboard::default()))).expect("the runtime installs once");
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    ClipboardHandle::of(&frames.ctx).put(&[ClipItem::Text("".into())]);
    let point_a = egui::pos2(10.0, 20.0);
    let mut output = frames.ctx.run_ui(Default::default(), |ui| {
        craft_ui::runtime::commands::request_paste_at(ui.ctx(), point_a);
    });
    output.textures_delta.clear();
    let requested_egui = output.viewport_output.values().any(|vp| vp.commands.contains(&egui::ViewportCommand::RequestPaste));
    assert!(requested_egui, "empty host clipboard should fall back to ViewportCommand::RequestPaste");

    ClipboardHandle::of(&frames.ctx).put(&[ClipItem::Text("from host".into())]);
    let point_b = egui::pos2(80.0, 120.0);
    let mut output = frames.ctx.run_ui(Default::default(), |ui| {
        craft_ui::runtime::commands::request_paste_at(ui.ctx(), point_b);
    });
    output.textures_delta.clear();
    let requested_egui = output.viewport_output.values().any(|vp| vp.commands.contains(&egui::ViewportCommand::RequestPaste));
    assert!(!requested_egui, "nonempty host clipboard should deliver directly without RequestPaste");

    frames.idle(1, &mut show);
    let delivered: Vec<_> = take_output(&frames.ctx).fired.into_iter().filter(|fired| fired.pasted.is_some()).collect();
    assert_eq!(delivered.len(), 1, "expected one direct delivery: {delivered:?}");
    assert_eq!(delivered[0].paste_at, Some(point_b));
    assert_eq!(delivered[0].pasted.as_ref().and_then(|content| content.text.as_deref()), Some("from host"));

    frames.frame(vec![Event::Paste("delayed".into())], &mut show);
    let mut later = Vec::new();
    for _ in 0..3 {
        later.extend(take_output(&frames.ctx).fired.into_iter().filter(|fired| fired.pasted.is_some()));
        frames.idle(1, &mut show);
    }
    assert!(later.iter().all(|fired| fired.paste_at != Some(point_a)), "delayed paste must not deliver to the superseded point: {later:?}");
}
