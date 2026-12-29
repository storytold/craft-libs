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

#[trial]
fn queued_host_pastes_deliver_between_passes_in_order_and_to_new_focus() {
    use craft_behavior::{PartKey, PlainText, Sense};
    use craft_platform::clipboard::{Clipboard, MemoryClipboard};
    use craft_ui::contract::{Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Input, MeasureCx, PartsCx, Props as _, Role, Show as _};
    use craft_ui::primitives::{TextKey, TextOptions};
    use craft_ui::runtime::commands::{ClipItem, ClipboardHandle, FireSource, fire};
    use craft_ui::style::StyleCx;
    use craft_ui_test_kit::contract::PlainStyle;

    #[derive(craft_ui::contract::Component)]
    struct Field<'a> {
        #[common]
        common: Common,
        value: Bind<'a, String>,
    }
    impl Component for Field<'_> {
        const ROLE: Role = Role::TEXT_INPUT;
        const INPUT: Input = Input::Text;
        type Style = PlainStyle;
        type Output = EditResponse<String>;
        fn style(_: &StyleCx<'_>, _: FieldStyleKey) -> PlainStyle {
            PlainStyle::default()
        }
        fn sense(&self) -> Sense {
            Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
        }
        fn measure(&mut self, _: &MeasureCx<'_, Self>) -> egui::Vec2 {
            egui::vec2(120.0, 24.0)
        }
        fn parts(&mut self, _: egui::Rect, cx: &mut PartsCx<'_, Self>) {
            let shown = cx.value().cloned().unwrap_or_default();
            cx.text(TextKey::<String>::new(PartKey::new("text")), cx.content_rect, &PlainText, &shown, &TextOptions::default());
        }
        fn bind(&mut self) -> Option<BindMut<'_, String>> {
            Some(self.value.reborrow())
        }
        fn finish(self, cx: Cx<'_, Self>) -> EditResponse<String> {
            cx.edit_response()
        }
    }

    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(MemoryClipboard::default()))).expect("install once");
    let (a, b) = (std::cell::RefCell::new(String::new()), std::cell::RefCell::new(String::new()));
    let mut show = |ui: &mut Ui| {
        Field { common: Common::new(), value: Bind::bound(&mut a.borrow_mut()) }.label("A").id_salt("a").show(ui);
        Field { common: Common::new(), value: Bind::bound(&mut b.borrow_mut()) }.label("B").id_salt("b").show(ui);
    };
    frames.idle(2, &mut show);
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);

    ClipboardHandle::of(&frames.ctx).put(&[ClipItem::Text("first".into())]);
    assert!(fire(&frames.ctx, EditCommands::Paste, FireSource::Automation));
    ClipboardHandle::of(&frames.ctx).put(&[ClipItem::Text("second".into())]);
    assert!(fire(&frames.ctx, EditCommands::Paste, FireSource::Automation));
    frames.idle(2, &mut show);
    assert_eq!(*a.borrow(), "firstsecond");

    ClipboardHandle::of(&frames.ctx).put(&[ClipItem::Text("moved".into())]);
    assert!(fire(&frames.ctx, EditCommands::Paste, FireSource::Automation));
    frames.frame(vec![craft_ui::testing::input::key_press(egui::Key::Tab, egui::Modifiers::NONE)], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(*a.borrow(), "firstsecond");
    assert_eq!(*b.borrow(), "moved");
}

/// The direct host read used to hand over the raw platform text, so a CRLF clipboard (Windows) pasted stray '\r'
/// characters by menu that Ctrl+V, through egui_winit's paste event, turned into LF.
#[trial]
fn direct_host_paste_turns_crlf_into_lf_as_the_paste_event_does() {
    use craft_platform::clipboard::{Clipboard, MemoryClipboard};
    use craft_ui::runtime::commands::{ClipItem, ClipboardHandle};

    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(MemoryClipboard::default()))).expect("the runtime installs once");
    let mut show = |_: &mut Ui| {};
    frames.idle(2, &mut show);
    take_output(&frames.ctx);

    ClipboardHandle::of(&frames.ctx).put(&[ClipItem::Text("a\r\nb".into())]);
    let point = egui::pos2(40.0, 60.0);
    let mut output = frames.ctx.run_ui(Default::default(), |ui| {
        craft_ui::runtime::commands::request_paste_at(ui.ctx(), point);
    });
    output.textures_delta.clear();
    frames.idle(1, &mut show);
    let delivered: Vec<_> = take_output(&frames.ctx).fired.into_iter().filter_map(|fired| fired.pasted?.text).collect();
    assert_eq!(delivered.iter().map(|text| &**text).collect::<Vec<_>>(), ["a\nb"], "the direct paste carries LF line endings");
}

/// An editor or grid reads the pass's one paste through its clipboard handle, whichever Paste it handles, so two pastes
/// queued together used to reach it as the first one twice.
#[trial]
fn queued_host_pastes_reach_a_clipboard_handle_reader_one_by_one_and_in_order() {
    use craft_behavior::{EditCommand, EditorInput, PartKey, Sense};
    use craft_platform::clipboard::{Clipboard, MemoryClipboard};
    use craft_ui::contract::{Common, Component, Cx, Input, PartsCx, Props as _, Role, Show as _};
    use craft_ui::primitives::EditorPurpose;
    use craft_ui::runtime::commands::{ClipItem, ClipboardHandle, Commands as _, FireSource, fire};
    use craft_ui::runtime::pending::Pending;
    use craft_ui::style::StyleCx;
    use craft_ui_test_kit::contract::PlainStyle;
    use std::cell::RefCell;

    #[derive(craft_ui::contract::Component)]
    struct Editor<'a> {
        #[common]
        common: Common,
        log: &'a RefCell<Vec<String>>,
    }
    impl Component for Editor<'_> {
        const ROLE: Role = Role::MULTILINE_TEXT_INPUT;
        const INPUT: Input = Input::Editor;
        type Style = PlainStyle;
        type Output = egui::Response;
        fn style(_: &StyleCx<'_>, _: EditorStyleKey) -> PlainStyle {
            PlainStyle::default()
        }
        fn sense(&self) -> Sense {
            Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS
        }
        fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
            cx.editor(PartKey::new("editor"), rect, EditorPurpose::Code);
        }
        fn update(&mut self, cx: &mut Cx<'_, Self>) {
            let inputs: Vec<EditorInput> = cx.editor_input().collect();
            for input in inputs {
                match input {
                    EditorInput::Edit(EditCommand::Paste) => {
                        let text = match cx.clipboard().paste() {
                            Pending::Ready(content) => content.text.as_deref().unwrap_or_default().to_owned(),
                            _ => "nothing".to_owned(),
                        };
                        self.log.borrow_mut().push(text);
                    }
                    EditorInput::Edit(EditCommand::SelectAll) => self.log.borrow_mut().push("<select all>".to_owned()),
                    _ => {}
                }
            }
        }
        fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
            cx.response.clone()
        }
    }

    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(MemoryClipboard::default()))).expect("the runtime installs once");
    let log = RefCell::new(Vec::new());
    let at = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(200.0, 80.0));
    let mut show = |ui: &mut Ui| {
        Editor { common: Common::new(), log: &log }.label("Source").id_salt("source").show_at(ui, at);
    };
    frames.idle(3, &mut show);
    craft_ui::testing::pointer::click(&mut frames, at.center(), &mut show);
    log.take();

    ClipboardHandle::of(&frames.ctx).put(&[ClipItem::Text("first".into())]);
    assert!(fire(&frames.ctx, EditCommands::Paste, FireSource::Automation));
    ClipboardHandle::of(&frames.ctx).put(&[ClipItem::Text("second".into())]);
    assert!(fire(&frames.ctx, EditCommands::Paste, FireSource::Automation));
    assert!(fire(&frames.ctx, EditCommands::SelectAll, FireSource::Automation));
    // The platform's own paste lands in the pass the queue is due in, and an edit fired then waits its turn.
    frames.frame(vec![Event::Paste("event".into())], &mut show);
    assert!(fire(&frames.ctx, EditCommands::SelectAll, FireSource::Automation));
    frames.idle(4, &mut show);
    assert_eq!(log.take(), ["event", "first", "second", "<select all>", "<select all>"]);
}
