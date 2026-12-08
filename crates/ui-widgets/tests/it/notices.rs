//! Notices: the live region of an announced notice, a card's bullet lines and a centred notice's hosted content.

use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Politeness, Props as _, Show as _};
use craft_ui::notices::{Notice, NoticeAction, NoticeCenter, NoticeEnd, NoticeId, NoticeLayout, PostedNotice, ToastStack};
use craft_ui::runtime::env::WindowKey;
use craft_ui::runtime::memory::set_saved_value;
use craft_ui::runtime::toast::ToastId;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// An announced notice is a live region whose name follows its message, so a message that changes while it shows is
/// announced again.
#[trial]
fn an_announced_notice_is_a_live_region_that_follows_its_message() {
    let message = Rc::new(Cell::new("No matching commands"));
    let id = Rc::new(Cell::new(Id::NULL));
    let (shown, seen) = (message.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Notice::new(Tone::Neutral, shown.get()).announce(Politeness::Polite).id_salt("status").show(ui).response.id);
    });
    fixture.settle();
    assert_eq!(fixture.tree().live(id.get()), Some(Politeness::Polite), "the notice is a polite live region");
    assert!(fixture.by_label("No matching commands").is_some());
    message.set("No matching layers");
    fixture.settle();
    assert_eq!(fixture.tree().live(id.get()), Some(Politeness::Polite));
    assert!(fixture.by_label("No matching layers").is_some(), "the region's name is the new message");
}

/// A card with ten bullet lines shows the first eight, then one line that counts the two left out.
#[trial]
fn a_card_shows_eight_bullet_lines_and_counts_the_rest() {
    let mut fixture = Fixture::new(move |ui| {
        let lines: Vec<String> = (1..=10).map(|n| format!("Warning {n}")).collect();
        let _ = Notice::new(Tone::Warn, "").title("Opened with 10 warnings").layout(NoticeLayout::Card).lines(lines).show(ui);
    });
    fixture.settle();
    let painted = |text: &str| fixture.texts().iter().any(|painted| painted.text == text);
    assert!((1..=8).all(|n| painted(&format!("Warning {n}"))), "the first eight lines show");
    assert!(!painted("Warning 9") && !painted("Warning 10"), "the rest are left out");
    assert!(painted("\u{2026}and 2 more"), "one line counts them");
    assert_eq!(fixture.texts().iter().filter(|painted| painted.text == "\u{2022}").count(), 8, "each shown line has a bullet");
}

/// A click on a notice's action or its dismiss button is reported once, also in a frame that runs twice: the pass
/// that takes the press reports it.
#[trial]
fn a_notice_reports_its_action_and_dismissal_in_a_frame_that_runs_twice() {
    let taken = Rc::new(Cell::new((0_usize, 0_usize)));
    let seen = taken.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = Notice::new(Tone::Info, "This document is secured.").dismiss().action(NoticeAction::new("Security settings")).show(ui);
        let (actions, dismissals) = seen.get();
        seen.set((actions + usize::from(out.action == Some(0)), dismissals + usize::from(out.dismissed)));
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the frame twice");
        }
    });
    fixture.room(Vec2::new(600.0, 200.0));
    fixture.settle();
    let action = fixture.by_label("Security settings").expect("the action");
    fixture.click(&action).settle();
    assert_eq!(taken.get().0, 1, "the action is reported once");
    let dismiss = fixture.by_label("Dismiss").expect("the dismiss button");
    fixture.click(&dismiss).settle();
    assert_eq!(taken.get().1, 1, "the dismissal is reported once");
}

#[trial]
fn disabled_notice_actions_stay_visible_and_cannot_be_taken() {
    for layout in [NoticeLayout::Inline, NoticeLayout::Centred] {
        let taken = Rc::new(Cell::new(None));
        let can_locate = Rc::new(Cell::new(false));
        let (seen, available) = (taken.clone(), can_locate.clone());
        let mut fixture = Fixture::new(move |ui| {
            let out = Notice::new(Tone::Info, "A library file is missing.")
                .layout(layout)
                .action(NoticeAction::new("Locate library").enabled(available.get()))
                .action(NoticeAction::new("Show details"))
                .show(ui);
            if let Some(action) = out.action {
                seen.set(Some(action));
            }
        });
        fixture.room(Vec2::new(600.0, 250.0)).settle();
        let locate = fixture.by_label("Locate library").expect("the disabled action is still visible");
        let tree = fixture.tree();
        assert!(tree.is_disabled_key(locate.node));
        assert!(!tree.declares_key(locate.node, Declared::Click));
        assert!(!tree.declares_key(locate.node, Declared::Focus));

        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
        assert_eq!(fixture.focused_stop().and_then(|(_, part)| part?.index), Some(1), "Tab skips the disabled action");
        fixture.key(egui::Key::Enter, egui::Modifiers::NONE).settle();
        assert_eq!(taken.replace(None), Some(1), "Enter activates the enabled action at its original index");

        fixture.click(&locate).settle();
        fixture.access(AccessActionKind::Click, &locate).settle();
        assert_eq!(taken.get(), None, "pointer and accessibility clicks leave the disabled action inert");

        can_locate.set(true);
        fixture.settle();
        assert!(!fixture.tree().is_disabled_key(locate.node));
        fixture.click(&locate).settle();
        assert_eq!(taken.get(), Some(0), "enabling the action restores activation");
    }
}

/// Why the trial's Bake action is disabled.
const BAKE_RUNNING: &str = "A bake is already running";

/// Guards a disabled notice action losing its reason: the action is disabled and its description says why; enabled,
/// it carries its own hover text instead.
#[trial]
fn a_disabled_notice_action_says_why() {
    let running = Rc::new(Cell::new(true));
    let busy = running.clone();
    let mut fixture = Fixture::new(move |ui| {
        let bake = NoticeAction::new("Bake").tooltip("Bake this map now");
        let bake = if busy.get() { bake.disabled_reason(BAKE_RUNNING) } else { bake };
        let _ = Notice::new(Tone::Warn, "Normal map not baked").action(bake).show(ui);
    });
    fixture.room(Vec2::new(600.0, 200.0)).settle();
    let bake = fixture.by_label("Bake").expect("the action");
    assert!(fixture.tree().is_disabled_key(bake.node), "the reason disables the action");
    assert_eq!(fixture.tree().description_of(bake.node), Some(BAKE_RUNNING), "and the action says why");
    running.set(false);
    fixture.settle();
    let bake = fixture.by_label("Bake").expect("the action");
    assert!(!fixture.tree().is_disabled_key(bake.node), "without the reason the action is enabled");
    let described = fixture.tree().description_of(bake.node).map(str::to_owned);
    assert!(described.is_some_and(|text| text != BAKE_RUNNING), "the enabled action describes itself, not the reason");
}

/// Guards the line layout showing what it keeps in its tooltip: the title and bullet lines are not painted, the
/// message and the action share one line, the line's description holds the title and the lines, and the pointer
/// resting on the message shows them.
#[trial]
fn a_line_notice_keeps_its_title_and_lines_in_its_tooltip() {
    let mut fixture = Fixture::new(move |ui| {
        let _ = Notice::new(Tone::Warn, "Normal map out of date")
            .layout(NoticeLayout::Line)
            .title("Bake needed")
            .lines(["The mesh changed."])
            .action(NoticeAction::new("Bake"))
            .id_salt("line")
            .show(ui);
    });
    fixture.room(Vec2::new(600.0, 200.0)).settle();
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect);
    let message = painted(&fixture, "Normal map out of date").expect("the message shows");
    assert!(painted(&fixture, "Bake needed").is_none() && painted(&fixture, "The mesh changed.").is_none(), "the title and lines stay off");
    let bake = fixture.by_label("Bake").expect("the action");
    assert!(bake.rect.top() < message.bottom() && message.top() < bake.rect.bottom(), "the action sits on the message's line");
    let line = fixture.by_label("Normal map out of date").expect("the line is named by its message");
    let described = fixture.tree().description_of(line.node).map(str::to_owned).unwrap_or_default();
    assert!(described.contains("Bake needed") && described.contains("The mesh changed."), "its description holds the rest: {described:?}");

    fixture.frame(vec![moved(message.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let shown = fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>().join("\n");
    assert!(shown.contains("Bake needed") && shown.contains("The mesh changed."), "resting on the message shows the tooltip: {shown:?}");
}

#[trial]
fn escape_on_a_notice_action_reaches_the_window() {
    let dismissed = Rc::new(Cell::new(false));
    let cancelled = Rc::new(Cell::new(false));
    let (seen, window) = (dismissed.clone(), cancelled.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = Notice::new(Tone::Info, "Document repaired").dismiss().action(NoticeAction::new("Details")).show(ui);
        seen.set(seen.get() || out.dismissed);
        craft_ui::runtime::keys::with_window_intents(ui.ctx(), false, |intents| {
            let took = intents.take_exact(&craft_behavior::Intent::Cancel);
            window.set(window.get() || took);
            took
        });
    });
    fixture.settle();
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE);
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(cancelled.get(), "Escape the notice action leaves reaches the window");
    assert!(!dismissed.get(), "Escape does not press the notice's dismiss button");
}

/// A centred notice hosts the app's own leaf under its actions: the leaf sits centred under them, and a click on it
/// reaches the app through the leaf's output.
#[trial]
fn a_centred_notice_hosts_content_under_its_actions() {
    let clicked = Rc::new(Cell::new(false));
    let seen = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let seen = seen.clone();
        let _ = Notice::new(Tone::Neutral, "Create a new document or open an existing file.")
            .layout(NoticeLayout::Centred)
            .title("No document")
            .action(NoticeAction::new("New Document"))
            .content(Button::new("Browse Samples"), move |out| seen.set(seen.get() || out.clicks > 0))
            .show(ui);
    });
    fixture.room(Vec2::new(500.0, 400.0));
    fixture.settle();
    let action = fixture.by_label("New Document").expect("the action");
    let hosted = fixture.by_label("Browse Samples").expect("the hosted leaf has its node");
    assert!(hosted.rect.top() >= action.rect.bottom(), "the leaf sits under the actions");
    assert!((hosted.rect.center().x - action.rect.center().x).abs() < 1.0, "both are centred in the column");
    fixture.click(&hosted).settle();
    assert!(clicked.get(), "the click reaches the app");
}

/// When a row notice's actions exceed its width, they wrap onto further rows inside the notice's bounds so none is cut
/// off, and clicking a wrapped action at its centre reports it.
#[trial]
fn a_row_notice_wraps_actions_onto_further_rows_inside_its_bounds() {
    for layout in [NoticeLayout::Inline, NoticeLayout::Card] {
        let taken = Rc::new(Cell::new(None));
        let bounds = Rc::new(Cell::new(Rect::NOTHING));
        let (seen, rect) = (taken.clone(), bounds.clone());
        let labels = ["Show details", "Open preferences", "Restore defaults", "Don't show again"];
        let mut fixture = Fixture::new(move |ui| {
            let mut notice = Notice::new(Tone::Info, "Some changes are restricted by this document's settings.").layout(layout).dismiss();
            for label in labels {
                notice = notice.action(NoticeAction::new(label));
            }
            let out = notice.show(ui);
            rect.set(out.response.rect);
            if let Some(action) = out.action {
                seen.set(Some(action));
            }
        });
        fixture.room(Vec2::new(220.0, 240.0)).settle();
        let notice = bounds.get();
        let nodes: Vec<_> = labels.iter().map(|label| fixture.by_label(label).expect("the action node")).collect();
        for (at, node) in nodes.iter().enumerate() {
            assert!(notice.contains_rect(node.rect), "{layout:?}: action {at} ({:?}) lies inside the notice ({notice:?})", node.rect);
            for other in &nodes[at + 1..] {
                assert!(!node.rect.intersects(other.rect), "{layout:?}: actions do not overlap ({:?} vs {:?})", node.rect, other.rect);
            }
        }
        assert!(
            nodes[labels.len() - 1].rect.top() >= nodes[0].rect.bottom(),
            "{layout:?}: later actions wrap onto a row below the first ({:?} vs {:?})",
            nodes[labels.len() - 1].rect,
            nodes[0].rect
        );
        let wrapped = labels.len() - 1;
        fixture.click(&nodes[wrapped]).settle();
        assert_eq!(taken.get(), Some(wrapped), "{layout:?}: clicking the wrapped action at its centre reports it");
    }
}

#[trial]
fn a_wide_notice_wraps_its_message_beside_its_actions() {
    let message = "A long message about the document and the restrictions that apply to its content and editing features.";
    let mut fixture = Fixture::new(move |ui| {
        Notice::new(Tone::Info, message).dismiss().action(NoticeAction::new("Security settings")).action(NoticeAction::new("Unlock")).show(ui);
    });
    fixture.room(Vec2::new(500.0, 200.0)).settle();
    let text = fixture.texts().iter().find(|run| run.text == message).expect("message painted").rect;
    let action = fixture.by_label("Security settings").expect("action").rect;
    assert!(text.right() <= action.left(), "the message leaves room for the actions: {text:?}, {action:?}");
    assert!(text.top() >= action.top(), "the message begins within the action line: {text:?}, {action:?}");
    assert!(text.top() < action.bottom() && action.top() < text.bottom(), "the actions share the message's first line");
}

/// A card with a short message is as wide as its text, not the card width; a long one wraps at the card width.
#[trial]
fn a_card_is_as_wide_as_its_text_up_to_the_card_width() {
    let width = |message: String| {
        let seen = Rc::new(Cell::new(0.0_f32));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            out.set(Notice::new(Tone::Neutral, message.clone()).layout(NoticeLayout::Card).show(ui).response.rect.width());
        });
        fixture.settle();
        seen.get()
    };
    let (short, long) = (width("No recent files".to_owned()), width("Couldn't read the file. ".repeat(20)));
    assert!(short < long, "a short card is narrower than a long one: {short} vs {long}");
    assert!(long < 400.0, "a long card wraps at the card width: {long}");
}

fn luminance(color: egui::Color32) -> f32 {
    f32::from(color.r()) * 0.2126 + f32::from(color.g()) * 0.7152 + f32::from(color.b()) * 0.0722
}

fn rect_fills(shapes: &[egui::Shape], out: &mut Vec<(Rect, egui::Color32)>) {
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => rect_fills(inner, out),
            egui::Shape::Rect(rect) if rect.fill.a() == 255 => out.push((rect.rect, rect.fill)),
            _ => {}
        }
    }
}

/// A toast sits on the inverse surface: light on a dark theme and dark on a light one, with its text the other way.
#[trial]
fn a_toast_is_light_on_a_dark_theme_and_dark_on_a_light_one() {
    use craft_theme::{Contrast, Mode};
    for (mode, light_card) in [(Mode::Dark, true), (Mode::Light, false)] {
        let mut fixture = Fixture::new(|ui| {
            Notice::new(Tone::Neutral, "No recent files").layout(NoticeLayout::Toast).show(ui);
        });
        fixture.theme(mode, Contrast::Standard).settle();
        let shapes = fixture.frame_shapes();
        let mut fills = Vec::new();
        rect_fills(&shapes, &mut fills);
        let text = fixture.texts().iter().find(|run| run.text == "No recent files").expect("the message is painted").rect;
        let card = fills
            .iter()
            .filter(|(rect, _)| rect.contains_rect(text))
            .min_by(|a, b| a.0.area().total_cmp(&b.0.area()))
            .expect("a card under the text");
        assert_eq!(luminance(card.1) > 128.0, light_card, "{mode:?}: the toast's card is {:?}", card.1);
    }
}

/// The color the first vertex of the text run `label` is painted in.
fn text_color(shapes: &[egui::Shape], label: &str) -> Option<egui::Color32> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Vec(inner) => text_color(inner, label),
        egui::Shape::Text(text) if text.galley.job.text == label => {
            text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter()).map(|vertex| vertex.color).next()
        }
        _ => None,
    })
}

/// A toast's action link reads at the 4.5:1 text minimum on the toast's card, in a light and a dark theme at both
/// contrasts.
#[trial]
fn a_toast_action_link_reads_on_the_card() {
    use craft_theme::{Contrast, Mode, Rgba, contrast_ratio};
    for mode in [Mode::Dark, Mode::Light] {
        for contrast in [Contrast::Standard, Contrast::High] {
            let mut fixture = Fixture::new(|ui| {
                Notice::new(Tone::Neutral, "Pasted").layout(NoticeLayout::Toast).action(NoticeAction::new("Undo paste")).show(ui);
            });
            fixture.room(Vec2::new(600.0, 200.0));
            fixture.theme(mode, contrast).settle();
            let shapes = fixture.frame_shapes();
            let mut fills = Vec::new();
            rect_fills(&shapes, &mut fills);
            let text = fixture.texts().iter().find(|run| run.text == "Undo paste").expect("the action is painted").rect;
            let card = fills
                .iter()
                .filter(|(rect, _)| rect.contains_rect(text))
                .min_by(|a, b| a.0.area().total_cmp(&b.0.area()))
                .expect("a card under the action");
            let ink = text_color(&shapes, "Undo paste").expect("the action's text color");
            let ratio = contrast_ratio(Rgba::from(ink), Rgba::from(card.1));
            assert!(ratio >= 4.5, "{mode:?} {contrast:?}: the action reads at {ratio:.2}:1 ({ink:?} on {:?})", card.1);
        }
    }
}

/// A centred notice (an empty state) draws its icon large, above the message: the message starts at least a large
/// icon's height below the top of the notice.
#[trial]
fn a_centred_notice_draws_a_large_icon_above_its_message() {
    let mut fixture = Fixture::new(|ui| {
        let _ = Notice::new(Tone::Neutral, "This document has no bookmarks.")
            .layout(NoticeLayout::Centred)
            .icon(craft_ui::notices::NoticeIcon::Custom(craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("bookmark"))))
            .show(ui);
    });
    fixture.room(Vec2::new(500.0, 300.0));
    fixture.settle();
    let text = fixture.texts().iter().find(|run| run.text.contains("no bookmarks")).map(|run| run.rect).expect("the message is painted");
    assert!(text.min.y >= 30.0, "the icon above the message is large: the message starts at {}", text.min.y);
}

/// A centered notice keeps the stack gap between its icon, title and message, and the section gap above its actions,
/// so an empty state's parts do not touch.
#[trial]
fn a_centred_notice_spaces_its_parts_by_the_stack_and_section_gaps() {
    let gaps = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let seen = gaps.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tokens = &craft_ui::runtime::env::Env::of(ui).tokens;
        seen.set((tokens.space.gap.stack, tokens.space.gap.section));
        let _ = Notice::new(Tone::Neutral, "Keep graphics here to use them in any document.")
            .layout(NoticeLayout::Centred)
            .title("Local Libraries")
            .icon(craft_ui::notices::NoticeIcon::Custom(craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("library"))))
            .action(NoticeAction::new("Create New Library"))
            .show(ui);
    });
    fixture.room(Vec2::new(500.0, 400.0));
    fixture.settle();
    let (stack, section) = gaps.get();
    assert!(stack > 0.0 && section > stack, "the theme gives the gaps: stack {stack}, section {section}");
    let texts = fixture.texts();
    let rect_of = |needle: &str| texts.iter().find(|run| run.text.contains(needle)).map(|run| run.rect).expect("the text is painted");
    let (title, message) = (rect_of("Local Libraries"), rect_of("Keep graphics"));
    let action = fixture.by_label("Create New Library").expect("the action").rect;
    assert!(message.min.y - title.max.y >= stack - 0.5, "title {title:?} and message {message:?} are a stack gap apart");
    assert!(action.min.y - message.max.y >= section - 0.5, "message {message:?} and action {action:?} are a section gap apart");
}

/// Background senders share the shown center, which applies the policy at delivery and consumes each post once. The
/// id `enqueue` returns is reported once with the toast it produced, which is the toast its ends name; a silenced
/// notice produces no toast and is never reported.
#[trial]
fn context_free_notices_wait_for_show_and_use_the_silenced_keys_at_delivery() {
    let center = NoticeCenter::new();
    let sender = center.clone();
    let deliver = Rc::new(Cell::new(false));
    let actions = Rc::new(RefCell::new(Vec::<ToastId>::new()));
    let reported = Rc::new(RefCell::new(Vec::<(NoticeId, ToastId)>::new()));
    let (shown, ended, listed) = (deliver.clone(), actions.clone(), reported.clone());
    let mut fixture = Fixture::new(move |ui| {
        if shown.get() {
            let output = center.clone().show(ui);
            ended.borrow_mut().extend(output.ends.iter().filter_map(|end| match end {
                NoticeEnd::Action(id) => Some(*id),
                _ => None,
            }));
            listed.borrow_mut().extend(output.delivered.iter().copied());
        }
        ToastStack::show(ui, &WindowKey::main(), ui.max_rect());
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("deliver notices across two layout passes");
        }
    });
    fixture.room(Vec2::new(800.0, 600.0)).motion(craft_behavior::MotionMode::Off).settle();

    let delivered = "Background export complete";
    let suppressed = "Background format reminder";
    let action = "Review export";
    let key = "background-format";
    let first = sender.enqueue(PostedNotice::new(delivered).action(action).sticky());
    let second = sender.enqueue(PostedNotice::new(suppressed).dismiss_key(key.to_owned()).sticky());
    assert_ne!(first, second, "each queued notice has its own id");
    fixture.settle();
    assert!(!fixture.texts().iter().any(|text| text.text == delivered || text.text == suppressed));
    assert!(reported.borrow().is_empty(), "nothing is delivered before the center shows");

    // The preference changes after enqueueing, before the center can deliver either notice.
    set_saved_value(fixture.ctx(), &NoticeCenter::SILENCED, vec![key.to_owned()]);
    deliver.set(true);
    fixture.settle();
    assert_eq!(fixture.texts().iter().filter(|text| text.text == delivered).count(), 1);
    assert!(!fixture.texts().iter().any(|text| text.text == suppressed));
    let toast = {
        let reported = reported.borrow();
        let ids: Vec<ToastId> = reported.iter().filter(|(id, _)| *id == first).map(|&(_, toast)| toast).collect();
        assert_eq!(ids.len(), 1, "the delivered notice is reported once across both passes: {reported:?}");
        assert!(!reported.iter().any(|(id, _)| *id == second), "the silenced notice produced no toast: {reported:?}");
        ids[0]
    };
    let review = fixture.by_label(action).expect("the delivered notice's action");
    fixture.click(&review).settle();
    assert_eq!(*actions.borrow(), vec![toast], "the action ends the toast reported for the first notice");
    assert!(!fixture.texts().iter().any(|text| text.text == delivered));

    set_saved_value(fixture.ctx(), &NoticeCenter::SILENCED, Vec::<String>::new());
    fixture.settle();
    assert!(!fixture.texts().iter().any(|text| text.text == delivered || text.text == suppressed));
    assert_eq!(actions.borrow().len(), 1);
    assert!(!reported.borrow().iter().any(|(id, _)| *id == second), "a consumed post is never delivered later");
}

/// A notice posted with its own timeout lasts that long instead of the center's: a shorter one leaves before a notice on
/// the center's timeout, a longer one stays after it.
#[trial]
fn a_notice_with_its_own_timeout_outlasts_or_leaves_before_the_centers() {
    use craft_ui::runtime::toast;
    let center = NoticeCenter::new();
    let sender = center.clone();
    let delivered = Rc::new(RefCell::new(Vec::<(NoticeId, ToastId)>::new()));
    let listed = delivered.clone();
    let mut fixture = Fixture::new(move |ui| {
        listed.borrow_mut().extend(center.clone().show(ui).delivered.iter().copied());
        ToastStack::show(ui, &WindowKey::main(), ui.max_rect());
    });
    fixture.room(Vec2::new(800.0, 600.0)).motion(craft_behavior::MotionMode::Off).settle();

    let default = f64::from(toast::TIMEOUT);
    let short = sender.enqueue(PostedNotice::new("Layer renamed").timeout(Some(toast::TIMEOUT / 3.0)));
    let plain = sender.enqueue(PostedNotice::new("Project saved"));
    let long = sender.enqueue(PostedNotice::new("Resources changed on disk").timeout(Some(toast::TIMEOUT * 3.0)));
    fixture.settle();
    let toast_of = |id: NoticeId| delivered.borrow().iter().find(|(posted, _)| *posted == id).map(|&(_, toast)| toast).expect("delivered");
    let (short, plain, long) = (toast_of(short), toast_of(plain), toast_of(long));
    let expired = |fixture: &Fixture, toast: ToastId| !toast::cards(fixture.ctx(), &WindowKey::main()).iter().any(|card| card.id == toast);

    fixture.advance(default / 2.0).frame(Vec::new()).settle();
    assert!(expired(&fixture, short), "the shorter notice left before the center's timeout");
    assert!(!expired(&fixture, plain) && !expired(&fixture, long), "the others still show");

    fixture.advance(default).frame(Vec::new()).settle();
    assert!(expired(&fixture, plain), "the plain notice left at the center's timeout");
    assert!(!expired(&fixture, long), "the longer notice stays past it");
}
