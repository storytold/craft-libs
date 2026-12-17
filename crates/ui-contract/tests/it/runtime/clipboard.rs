//! The clipboard handle: a write is one offer of every flavour, and a late paste reads only in the frame it arrived in.

use craft_platform::clipboard::{Clipboard, ClipboardError, EventClipboard, Flavor, HTML, MemoryClipboard, PNG, RTF, SVG, TEXT, Written};
use craft_ui::runtime::commands::{ClipItem, ClipboardHandle};
use craft_ui::runtime::frame;
use craft_ui::testing::{Frames, install_spec, trial};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The text of the clipboard's `mime` flavour.
fn text_of(handle: &ClipboardHandle, mime: &str) -> Option<String> {
    handle.read(&[mime]).expect("the clipboard reads").map(|flavor| String::from_utf8(flavor.data).expect("the flavour is UTF-8"))
}

/// One frame that puts `items` (once, in its first pass) and reads every text flavour back in each pass.
fn put_frame(frames: &mut Frames, items: Vec<ClipItem>) -> Vec<[Option<String>; 3]> {
    let mut items = Some(items);
    let mut seen = Vec::new();
    frames.frame(Vec::new(), |ui| {
        let handle = ClipboardHandle::of(ui.ctx());
        if let Some(items) = items.take() {
            handle.put(&items);
        }
        seen.push([TEXT, HTML, RTF].map(|mime| text_of(&handle, mime)));
    });
    seen
}

/// One frame, counted as the host counts frames (once per `set_input`), and what each of its passes saw: whether a
/// late paste arrived and the clipboard's text. With `rerun` the frame reruns its first pass.
fn paste_frame(frames: &mut Frames, frame_nr: &AtomicU64, rerun: bool) -> Vec<(bool, Option<String>)> {
    frame_nr.fetch_add(1, Ordering::SeqCst);
    let mut passes = Vec::new();
    let mut reran = false;
    frames.frame(Vec::new(), |ui| {
        let handle = ClipboardHandle::of(ui.ctx());
        passes.push((handle.arrived(), handle.read_text().expect("the clipboard reads")));
        if rerun && !reran && frame::discardable(ui.ctx()) {
            reran = true;
            frame::discard_pass(ui.ctx(), "clipboard trial: a rerun pass");
        }
    });
    passes
}

#[trial]
fn a_clipboard_handle_writes_one_offer_and_a_late_paste_reads_only_in_its_frame() {
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(MemoryClipboard::default()))).expect("the runtime installs once");
    let rich = [ClipItem::Text("plain".into()), ClipItem::Html("<b>rich</b>".into()), ClipItem::Rtf("{\\rtf1 rich}".into())];
    let seen = put_frame(&mut frames, rich.to_vec());
    let all = [Some("plain".to_owned()), Some("<b>rich</b>".to_owned()), Some("{\\rtf1 rich}".to_owned())];
    assert_eq!(seen.last(), Some(&all), "one put offers text, HTML and RTF together");
    let handle = ClipboardHandle::of(&frames.ctx);
    assert!(handle.has(&[RTF]), "the clipboard holds the RTF flavour of the offer");
    assert!(handle.holds_ours(), "the clipboard holds what the app offered");

    let seen = put_frame(&mut frames, vec![ClipItem::Text("again".into())]);
    assert_eq!(seen.last(), Some(&[Some("again".to_owned()), None, None]), "a later put replaces every flavour of the earlier one");

    let frame_nr = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&frame_nr);
    let event = EventClipboard::new(move || counter.load(Ordering::SeqCst), |_: &[Flavor]| Ok(0));
    let late = event.late_offers();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(event))).expect("the runtime installs once");
    assert_eq!(paste_frame(&mut frames, &frame_nr, false), [(false, None)], "nothing arrived before the offer");

    late.offer(vec![Flavor::text("late"), Flavor::new(HTML, b"<i>late</i>".to_vec())]);
    let passes = paste_frame(&mut frames, &frame_nr, true);
    assert_eq!(passes.len(), 2, "the frame reran its pass");
    assert!(
        passes.iter().all(|pass| *pass == (true, Some("late".to_owned()))),
        "the late paste arrived and reads in every pass of its frame, the rerun one included: {passes:?}"
    );

    assert_eq!(paste_frame(&mut frames, &frame_nr, false), [(false, None)], "the arrival and its flavours stay with the frame it came in");
}

/// What the copy trial copies as its snapshot.
#[derive(Debug, PartialEq)]
struct Shapes(u32);

#[trial]
fn a_clipboard_copy_renders_its_later_items_and_gives_its_snapshot_back() {
    let frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().clipboard(Clipboard::new(MemoryClipboard::default()))).expect("the runtime installs once");
    let handle = ClipboardHandle::of(&frames.ctx);
    let ctx = frames.ctx.clone();
    // A render that uses the clipboard handle runs before the copy takes the installed clipboard.
    let uses_the_clipboard = ClipItem::later(RTF, move || Some(format!("{{\\rtf1 {}}}", ClipboardHandle::of(&ctx).has(&[TEXT])).into_bytes()));
    let items =
        [ClipItem::Text("2 shapes".into()), ClipItem::later(SVG, || Some(b"<svg/>".to_vec())), ClipItem::later(PNG, || None), uses_the_clipboard];
    assert_eq!(handle.copy(Some(Arc::new(Shapes(2))), &items), Ok(Written::Written));
    assert_eq!(text_of(&handle, SVG).as_deref(), Some("<svg/>"), "a later item is rendered when the copy is written");
    assert_eq!(text_of(&handle, RTF).as_deref(), Some("{\\rtf1 false}"), "a render may use the clipboard handle");
    assert!(!handle.has(&[PNG]), "an item that renders nothing is left out");
    assert_eq!(handle.own_copy::<Shapes>().as_deref(), Some(&Shapes(2)), "the snapshot comes back while the clipboard holds the copy");
    assert_eq!(handle.copy(Some(Arc::new(Shapes(3))), &[ClipItem::later(PNG, || None)]), Err(ClipboardError::NoFormat));
    assert_eq!(handle.own_copy::<Shapes>().as_deref(), Some(&Shapes(2)), "a copy that rendered nothing leaves the clipboard alone");

    handle.put(&[ClipItem::Text("plain".into())]);
    assert_eq!(handle.own_copy::<Shapes>(), None, "an offer without a snapshot drops the earlier one");
}

#[trial]
fn a_copy_in_a_synthetic_frame_renders_nothing() {
    let frames = Frames::uninstalled();
    let mut clipboard = Clipboard::new(MemoryClipboard::default());
    clipboard.set_synthetic(true);
    craft_ui::install(&frames.ctx, install_spec().clipboard(clipboard)).expect("the runtime installs once");
    let rendered = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&rendered);
    let items = [ClipItem::later(SVG, move || {
        flag.store(true, Ordering::SeqCst);
        Some(b"<svg/>".to_vec())
    })];
    assert_eq!(ClipboardHandle::of(&frames.ctx).copy(None, &items), Ok(Written::Fenced));
    assert!(!rendered.load(Ordering::SeqCst), "a fenced copy runs no render");
}
